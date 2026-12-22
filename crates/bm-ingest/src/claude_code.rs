use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

use anyhow::Result;
use bm_core::{
    deterministic_event_id, Agent, AttributionConfidence, PricingCatalog, Provider, TokenCounts,
    UsageEvent,
};
use bm_storage::{IngestCursor, Storage};
use walkdir::WalkDir;

use crate::account_resolver::LocalAccountMap;
use crate::parse_timestamp_ms;

/// Incrementally ingest Claude Code session logs from `~/.claude/projects/**/*.jsonl`.
/// Deduplicates streaming chunks by `(requestId, message.id)` keeping the final/largest usage record.
pub fn ingest_claude_projects(
    storage: &Storage,
    pricing: &PricingCatalog,
    device_id: &str,
    projects_dir: &Path,
    accounts: &LocalAccountMap,
) -> Result<usize> {
    if !projects_dir.exists() {
        return Ok(0);
    }

    let claude_account = accounts.resolve_for_provider(Provider::Anthropic, Some("claude_code"));
    storage.upsert_account(&claude_account)?;

    let mut total_inserted = 0usize;

    for entry in WalkDir::new(projects_dir)
        .max_depth(4)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }

        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let file_size = meta.len();
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        let key = path.to_string_lossy().to_string();
        let prev = storage.get_cursor(&key)?;
        if let Some(c) = &prev {
            if c.file_size == file_size && c.mtime_ms == mtime_ms && c.byte_offset >= file_size {
                continue;
            }
        }

        let start_offset = prev
            .as_ref()
            .map(|c| if c.byte_offset <= file_size { c.byte_offset } else { 0 })
            .unwrap_or(0);

        let Ok(mut file) = File::open(path) else {
            continue;
        };
        if start_offset > 0 && file.seek(SeekFrom::Start(start_offset)).is_err() {
            continue;
        }

        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut offset = start_offset;
        // Deduplicate multiple streaming chunks for the same requestId/message.id within this read batch
        let mut dedup: HashMap<String, UsageEvent> = HashMap::new();

        loop {
            line.clear();
            let n = match reader.read_line(&mut line) {
                Ok(n) => n,
                Err(_) => break,
            };
            if n == 0 {
                break;
            }
            if !line.ends_with('\n') && offset + (n as u64) < file_size {
                break;
            }
            let line_offset = offset;
            offset += n as u64;

            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(obj) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };
            if obj.get("type").and_then(|v| v.as_str()) != Some("assistant") {
                continue;
            }
            let Some(msg) = obj.get("message").and_then(|v| v.as_object()) else {
                continue;
            };
            let Some(usage) = msg.get("usage").and_then(|v| v.as_object()) else {
                continue;
            };

            let model = msg
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("claude-unknown")
                .to_string();
            if model == "<synthetic>" {
                continue;
            }

            let input_tokens = usage.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            let output_tokens = usage.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            let cache_read_tokens = usage
                .get("cache_read_input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);

            let (cw_5m, cw_1h) = if let Some(cc) = usage.get("cache_creation").and_then(|v| v.as_object()) {
                (
                    cc.get("ephemeral_5m_input_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    cc.get("ephemeral_1h_input_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                )
            } else {
                (
                    usage
                        .get("cache_creation_input_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    0,
                )
            };

            if input_tokens + output_tokens + cache_read_tokens + cw_5m + cw_1h == 0 {
                continue;
            }

            let ts = obj
                .get("timestamp")
                .and_then(parse_timestamp_ms)
                .unwrap_or(mtime_ms);
            let speed = usage
                .get("speed")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let service_tier = usage
                .get("service_tier")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let effort = obj
                .get("effort")
                .or_else(|| obj.get("perTurnEffort"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let session_id = obj
                .get("sessionId")
                .and_then(|v| v.as_str())
                .unwrap_or("claude-session")
                .to_string();

            let req_id = obj.get("requestId").and_then(|v| v.as_str());
            let msg_id = msg.get("id").and_then(|v| v.as_str());
            let dedup_key = match (req_id, msg_id) {
                (Some(r), Some(m)) => format!("{r}:{m}"),
                (Some(r), None) => r.to_string(),
                (None, Some(m)) => m.to_string(),
                (None, None) => format!("{}:{}", path.file_name().and_then(|s| s.to_str()).unwrap_or("f"), line_offset),
            };
            let event_id = deterministic_event_id("claude-code", &dedup_key);

            let (cost_usd, pricing_snapshot) = pricing.compute_cost(
                &model,
                TokenCounts {
                    input: input_tokens,
                    output: output_tokens,
                    cache_read: cache_read_tokens,
                    cache_write_5m: cw_5m,
                    cache_write_1h: cw_1h,
                    reasoning: 0,
                },
                speed.as_deref(),
            );

            let evt = UsageEvent {
                event_id: event_id.clone(),
                device_id: device_id.to_string(),
                account_id: claude_account.account_id.clone(),
                agent: Agent::ClaudeCode,
                provider: Provider::Anthropic,
                model,
                session_id,
                ts,
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_5m_tokens: cw_5m,
                cache_write_1h_tokens: cw_1h,
                reasoning_tokens: 0,
                service_tier,
                speed,
                effort,
                cost_usd,
                pricing_snapshot,
                attribution_confidence: AttributionConfidence::AuthCorrelated,
            };

            // Keep chunk with highest output_tokens / total_tokens
            dedup
                .entry(event_id)
                .and_modify(|existing| {
                    if evt.output_tokens >= existing.output_tokens
                        && evt.total_tokens() >= existing.total_tokens()
                    {
                        *existing = evt.clone();
                    }
                })
                .or_insert(evt);
        }

        let batch: Vec<UsageEvent> = dedup.into_values().collect();
        total_inserted += storage.insert_usage_events(&batch)?;

        storage.set_cursor(&IngestCursor {
            file_path: key,
            byte_offset: offset,
            file_size,
            mtime_ms,
        })?;
    }

    Ok(total_inserted)
}
