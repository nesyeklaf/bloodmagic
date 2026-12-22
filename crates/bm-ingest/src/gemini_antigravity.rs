use std::path::{Path, PathBuf};

use anyhow::Result;
use bm_core::{
    deterministic_event_id, Agent, AttributionConfidence, PricingCatalog, Provider, TokenCounts,
    UsageEvent,
};
use bm_storage::{IngestCursor, Storage};
use walkdir::WalkDir;

use crate::account_resolver::LocalAccountMap;
use crate::parse_timestamp_ms;

/// Ingest Gemini CLI session JSONs (`~/.gemini/tmp/*/chats/session-*.json`)
/// and Antigravity transcript JSONLs across `~/.gemini/antigravity-{acp,cli}/brain`,
/// `~/.gemini/antigravity/brain`, and T3 Code Antigravity provider dirs.
pub fn ingest_gemini_and_antigravity(
    storage: &Storage,
    pricing: &PricingCatalog,
    device_id: &str,
    gemini_dir: &Path,
    accounts: &LocalAccountMap,
) -> Result<usize> {
    let mut total_inserted = 0usize;

    // 1. Gemini CLI chat session files (~/.gemini/tmp/*/chats/session-*.json)
    let tmp_dir = gemini_dir.join("tmp");
    if tmp_dir.exists() {
        let google_acc = accounts.resolve_for_provider(Provider::Google, Some("gemini_cli"));
        storage.upsert_account(&google_acc)?;

        for entry in WalkDir::new(&tmp_dir)
            .max_depth(4)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if !fname.starts_with("session-") {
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
            if let Some(c) = storage.get_cursor(&key)? {
                if c.file_size == file_size && c.mtime_ms == mtime_ms {
                    continue;
                }
            }

            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            let session_id = json
                .get("sessionId")
                .and_then(|v| v.as_str())
                .unwrap_or(fname)
                .to_string();

            let mut events = Vec::new();
            if let Some(msgs) = json.get("messages").and_then(|v| v.as_array()) {
                for (idx, msg) in msgs.iter().enumerate() {
                    let Some(tokens) = msg.get("tokens").and_then(|v| v.as_object()) else {
                        continue;
                    };
                    let raw_input = tokens.get("input").and_then(|v| v.as_u64()).unwrap_or(0);
                    let cached = tokens.get("cached").and_then(|v| v.as_u64()).unwrap_or(0);
                    let output = tokens.get("output").and_then(|v| v.as_u64()).unwrap_or(0);
                    let thoughts = tokens.get("thoughts").and_then(|v| v.as_u64()).unwrap_or(0);
                    let uncached_input = raw_input.saturating_sub(cached);
                    let total_out = output + thoughts;
                    if uncached_input + cached + total_out == 0 {
                        continue;
                    }

                    let model = msg
                        .get("model")
                        .and_then(|v| v.as_str())
                        .unwrap_or("gemini-2.5-pro")
                        .to_string();
                    let ts = msg
                        .get("timestamp")
                        .and_then(parse_timestamp_ms)
                        .unwrap_or(mtime_ms);
                    let msg_id = msg
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("{idx}"));

                    let (cost_usd, pricing_snapshot) = pricing.compute_cost(
                        &model,
                        TokenCounts {
                            input: uncached_input,
                            output: total_out,
                            cache_read: cached,
                            cache_write_5m: 0,
                            cache_write_1h: 0,
                            reasoning: thoughts,
                        },
                        None,
                    );

                    events.push(UsageEvent {
                        event_id: deterministic_event_id(
                            "gemini-cli",
                            &format!("{session_id}:{msg_id}"),
                        ),
                        device_id: device_id.to_string(),
                        account_id: google_acc.account_id.clone(),
                        agent: Agent::GeminiCli,
                        provider: Provider::Google,
                        model,
                        session_id: session_id.clone(),
                        ts,
                        input_tokens: uncached_input,
                        output_tokens: total_out,
                        cache_read_tokens: cached,
                        cache_write_5m_tokens: 0,
                        cache_write_1h_tokens: 0,
                        reasoning_tokens: thoughts,
                        service_tier: None,
                        speed: None,
                        effort: None,
                        cost_usd,
                        pricing_snapshot,
                        attribution_confidence: AttributionConfidence::AuthCorrelated,
                    });
                }
            }

            total_inserted += storage.insert_usage_events(&events)?;
            storage.set_cursor(&IngestCursor {
                file_path: key,
                byte_offset: file_size,
                file_size,
                mtime_ms,
            })?;
        }
    }

    // 2. Antigravity transcript JSONLs across all known brain directories
    let brain_dirs = collect_antigravity_brain_dirs(gemini_dir);
    if !brain_dirs.is_empty() {
        let ag_acc = accounts.resolve_for_provider(Provider::Google, Some("antigravity_cli"));
        storage.upsert_account(&ag_acc)?;

        for brain_dir in brain_dirs {
            total_inserted += ingest_antigravity_brain_dir(
                storage,
                pricing,
                device_id,
                &brain_dir,
                &ag_acc.account_id,
            )?;
        }
    }

    Ok(total_inserted)
}

fn collect_antigravity_brain_dirs(gemini_dir: &Path) -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    for sub in ["antigravity-acp", "antigravity-cli", "antigravity"] {
        let p = gemini_dir.join(sub).join("brain");
        if p.exists() {
            dirs_out.push(p);
        }
    }

    // Also pick up T3 Code Antigravity provider brains if present (~/.t3-elephant/userdata/providers/antigravity/*/antigravity-acp/brain)
    if let Some(home) = dirs::home_dir() {
        let t3_ag = home
            .join(".t3-elephant")
            .join("userdata")
            .join("providers")
            .join("antigravity");
        if let Ok(entries) = std::fs::read_dir(&t3_ag) {
            for ent in entries.flatten() {
                let p = ent.path().join("antigravity-acp").join("brain");
                if p.exists() {
                    dirs_out.push(p);
                }
            }
        }
    }
    dirs_out
}

fn ingest_antigravity_brain_dir(
    storage: &Storage,
    pricing: &PricingCatalog,
    device_id: &str,
    brain_dir: &Path,
    account_id: &str,
) -> Result<usize> {
    let mut inserted = 0usize;

    for entry in WalkDir::new(brain_dir)
        .max_depth(5)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.file_name().and_then(|s| s.to_str()) != Some("transcript.jsonl") {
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
        let cursor_key = path.to_string_lossy().to_string();
        if let Some(c) = storage.get_cursor(&cursor_key)? {
            if c.file_size == file_size && c.mtime_ms == mtime_ms {
                continue;
            }
        }

        // Extract conversation UUID from `<brain_dir>/<conv_id>/.system_generated/logs/transcript.jsonl`
        // so identical conversations mirrored across ~/.gemini/antigravity-acp and T3 Code deduplicate cleanly!
        let conv_id = path
            .strip_prefix(brain_dir)
            .ok()
            .and_then(|rel| rel.components().next())
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .unwrap_or_else(|| bm_core::short_hash(&cursor_key));

        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };

        let mut events = Vec::new();
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(obj) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };

            // Antigravity transcript.jsonl stores token fields at top-level (PLANNER_RESPONSE),
            // while other formats may nest under `usage`. Support both cleanly!
            let (input, output, cached) = if obj.get("input_tokens").is_some()
                || obj.get("output_tokens").is_some()
                || obj.get("cache_read_tokens").is_some()
            {
                let inp = obj.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                let out = obj.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                let cr = obj
                    .get("cache_read_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                // In Antigravity transcripts, input_tokens and cache_read_tokens are already disjoint
                (inp, out, cr)
            } else if let Some(usage) = obj.get("usage").and_then(|v| v.as_object()) {
                let raw_in = usage
                    .get("input_tokens")
                    .or_else(|| usage.get("promptTokenCount"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let out = usage
                    .get("output_tokens")
                    .or_else(|| usage.get("candidatesTokenCount"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let cr = usage
                    .get("cached_tokens")
                    .or_else(|| usage.get("cache_read_tokens"))
                    .or_else(|| usage.get("cachedContentTokenCount"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                (raw_in.saturating_sub(cr), out, cr)
            } else {
                continue;
            };

            if input + output + cached == 0 {
                continue;
            }

            let model = obj
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("gemini-4-neon")
                .to_string();
            let ts = obj
                .get("created_at")
                .or_else(|| obj.get("timestamp"))
                .and_then(parse_timestamp_ms)
                .unwrap_or(mtime_ms);
            let step_key = obj
                .get("step_index")
                .and_then(|v| v.as_u64())
                .map(|s| s.to_string())
                .unwrap_or_else(|| idx.to_string());

            let (cost_usd, pricing_snapshot) = pricing.compute_cost(
                &model,
                TokenCounts {
                    input,
                    output,
                    cache_read: cached,
                    cache_write_5m: 0,
                    cache_write_1h: 0,
                    reasoning: 0,
                },
                None,
            );

            events.push(UsageEvent {
                event_id: deterministic_event_id(
                    "antigravity",
                    &format!("{conv_id}:{step_key}:{model}:{input}:{output}"),
                ),
                device_id: device_id.to_string(),
                account_id: account_id.to_string(),
                agent: Agent::Antigravity,
                provider: Provider::Google,
                model,
                session_id: conv_id.clone(),
                ts,
                input_tokens: input,
                output_tokens: output,
                cache_read_tokens: cached,
                cache_write_5m_tokens: 0,
                cache_write_1h_tokens: 0,
                reasoning_tokens: 0,
                service_tier: None,
                speed: None,
                effort: None,
                cost_usd,
                pricing_snapshot,
                attribution_confidence: AttributionConfidence::AuthCorrelated,
            });
        }

        inserted += storage.insert_usage_events(&events)?;
        storage.set_cursor(&IngestCursor {
            file_path: cursor_key,
            byte_offset: file_size,
            file_size,
            mtime_ms,
        })?;
    }

    Ok(inserted)
}
