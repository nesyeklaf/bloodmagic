use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

use anyhow::Result;
use bm_core::{
    default_monthly_price_for_tier, deterministic_event_id, deterministic_snapshot_id, Agent,
    AttributionConfidence, PricingCatalog, Provider, QuotaSnapshot, QuotaSource, TokenCounts,
    UsageEvent,
};
use bm_storage::{IngestCursor, Storage};
use walkdir::WalkDir;

use crate::account_resolver::LocalAccountMap;
use crate::parse_timestamp_ms;

/// Incrementally parse Codex CLI rollout JSONL logs (`~/.codex/sessions/**/*.jsonl`).
/// Extracts BOTH `last_token_usage` events AND embedded `rate_limits` as exact QuotaSnapshots!
pub fn ingest_codex_sessions(
    storage: &Storage,
    pricing: &PricingCatalog,
    device_id: &str,
    sessions_dir: &Path,
    accounts: &LocalAccountMap,
) -> Result<(usize, usize)> {
    if !sessions_dir.exists() {
        return Ok((0, 0));
    }

    let mut codex_account = accounts.resolve_for_provider(Provider::OpenAi, Some("codex_cli"));
    storage.upsert_account(&codex_account)?;

    let mut total_events = 0usize;
    let mut total_snaps = 0usize;

    for entry in WalkDir::new(sessions_dir)
        .max_depth(5)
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

        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("codex-rollout")
            .to_string();

        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut offset = start_offset;
        let mut current_model = String::from("gpt-5.3-codex");
        let mut current_effort: Option<String> = None;
        let mut last_total_tokens: Option<u64> = None;
        let mut events = Vec::new();
        let mut snaps = Vec::new();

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

            let entry_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if entry_type == "turn_context" || entry_type == "session_meta" {
                if let Some(m) = obj
                    .get("payload")
                    .and_then(|p| p.get("model"))
                    .and_then(|v| v.as_str())
                {
                    current_model = m.to_string();
                }
                if let Some(e) = obj
                    .get("payload")
                    .and_then(|p| p.get("effort"))
                    .and_then(|v| v.as_str())
                {
                    current_effort = Some(e.to_string());
                }
                continue;
            }

            if entry_type != "event_msg" {
                continue;
            }
            let Some(payload) = obj.get("payload").and_then(|v| v.as_object()) else {
                continue;
            };
            if payload.get("type").and_then(|v| v.as_str()) != Some("token_count") {
                continue;
            }

            let ts = obj
                .get("timestamp")
                .and_then(parse_timestamp_ms)
                .unwrap_or(mtime_ms);

            // 1. Extract embedded rate_limits as QuotaSnapshots!
            if let Some(rl) = payload.get("rate_limits").and_then(|v| v.as_object()) {
                if let Some(plan) = rl.get("plan_type").and_then(|v| v.as_str()) {
                    if codex_account.plan_tier.as_deref() != Some(plan) {
                        codex_account.plan_tier = Some(plan.to_string());
                        if codex_account.monthly_price_usd.is_none() {
                            codex_account.monthly_price_usd = default_monthly_price_for_tier(plan);
                        }
                        let _ = storage.upsert_account(&codex_account);
                    }
                }
                let limit_id = rl
                    .get("limit_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("codex");
                let credits_balance = rl
                    .get("credits")
                    .and_then(|c| c.get("balance"))
                    .and_then(|v| {
                        v.as_f64()
                            .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
                    });

                for slot in ["primary", "secondary"] {
                    if let Some(win) = rl.get(slot).and_then(|v| v.as_object()) {
                        if let Some(used_pct) = win.get("used_percent").and_then(|v| v.as_f64()) {
                            let win_mins = win.get("window_minutes").and_then(|v| v.as_i64());
                            let resets_at = win.get("resets_at").and_then(parse_timestamp_ms);
                            let window_key = normalize_codex_window_key(limit_id, slot, win_mins);
                            let snap_id = deterministic_snapshot_id(
                                &codex_account.account_id,
                                &window_key,
                                QuotaSource::CodexLog,
                                ts,
                            );
                            snaps.push(QuotaSnapshot {
                                snapshot_id: snap_id,
                                account_id: codex_account.account_id.clone(),
                                device_id: device_id.to_string(),
                                provider: Provider::OpenAi,
                                window_key,
                                window_minutes: win_mins,
                                used_percent: used_pct,
                                credits_balance,
                                resets_at,
                                source: QuotaSource::CodexLog,
                                captured_at: ts,
                            });
                        }
                    }
                }
            }

            // 2. Extract last_token_usage (deduplicating duplicate consecutive token_count emissions)
            if let Some(info) = payload.get("info").and_then(|v| v.as_object()) {
                let cumulative_total = info
                    .get("total_token_usage")
                    .and_then(|t| t.get("total_tokens"))
                    .and_then(|v| v.as_u64());
                if let (Some(prev_tot), Some(curr_tot)) = (last_total_tokens, cumulative_total) {
                    if curr_tot == prev_tot {
                        continue;
                    }
                }
                if cumulative_total.is_some() {
                    last_total_tokens = cumulative_total;
                }

                let Some(last_u) = info.get("last_token_usage").and_then(|v| v.as_object()) else {
                    continue;
                };
                let raw_input = last_u
                    .get("input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let cached = last_u
                    .get("cached_input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let cache_write = last_u
                    .get("cache_write_input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let output = last_u
                    .get("output_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let reasoning = last_u
                    .get("reasoning_output_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);

                // In OpenAI API, input_tokens includes cached_input_tokens
                let uncached_input = raw_input.saturating_sub(cached);
                if uncached_input + cached + cache_write + output == 0 {
                    continue;
                }

                let (cost_usd, pricing_snapshot) = pricing.compute_cost(
                    &current_model,
                    TokenCounts {
                        input: uncached_input,
                        output,
                        cache_read: cached,
                        cache_write_5m: cache_write,
                        cache_write_1h: 0,
                        reasoning,
                    },
                    None,
                );

                let unique_key = format!(
                    "{}:{}:{}",
                    fname,
                    cumulative_total.unwrap_or(line_offset),
                    ts
                );
                let event_id = deterministic_event_id("codex-cli", &unique_key);
                events.push(UsageEvent {
                    event_id,
                    device_id: device_id.to_string(),
                    account_id: codex_account.account_id.clone(),
                    agent: Agent::CodexCli,
                    provider: Provider::OpenAi,
                    model: current_model.clone(),
                    session_id: fname.clone(),
                    ts,
                    input_tokens: uncached_input,
                    output_tokens: output,
                    cache_read_tokens: cached,
                    cache_write_5m_tokens: cache_write,
                    cache_write_1h_tokens: 0,
                    reasoning_tokens: reasoning,
                    service_tier: None,
                    speed: None,
                    effort: current_effort.clone(),
                    cost_usd,
                    pricing_snapshot,
                    attribution_confidence: AttributionConfidence::AuthCorrelated,
                });
            }
        }

        total_events += storage.insert_usage_events(&events)?;
        total_snaps += storage.insert_quota_snapshots(&snaps)?;

        storage.set_cursor(&IngestCursor {
            file_path: key,
            byte_offset: offset,
            file_size,
            mtime_ms,
        })?;
    }

    Ok((total_events, total_snaps))
}

fn normalize_codex_window_key(limit_id: &str, slot: &str, window_minutes: Option<i64>) -> String {
    let prefix = if limit_id == "codex" || limit_id.is_empty() {
        "codex".to_string()
    } else {
        format!("codex_{}", limit_id.to_ascii_lowercase())
    };
    match window_minutes {
        Some(10080) => format!("{prefix}_weekly_7d"),
        Some(300) => format!("{prefix}_session_5h"),
        Some(1440) => format!("{prefix}_daily_24h"),
        Some(m) => format!("{prefix}_{m}m"),
        None => format!("{prefix}_{slot}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn extracts_codex_usage_and_embedded_rate_limits() {
        let dir = std::env::temp_dir().join(format!("bm_codex_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("rollout-test.jsonl");
        let mut f = std::fs::File::create(&file).unwrap();
        writeln!(
            f,
            r#"{{"timestamp":"2026-12-18T10:00:00Z","type":"turn_context","payload":{{"model":"gpt-5.3-codex"}}}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"timestamp":"2026-12-18T10:01:00Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"total_tokens":50000}},"last_token_usage":{{"input_tokens":50000,"cached_input_tokens":45000,"cache_write_input_tokens":0,"output_tokens":500,"reasoning_output_tokens":100,"total_tokens":50500}}}},"rate_limits":{{"limit_id":"codex","primary":{{"used_percent":42.0,"window_minutes":10080,"resets_at":1797915019}},"plan_type":"prolite"}}}}}}"#
        )
        .unwrap();
        drop(f);

        let store = Storage::open_in_memory().unwrap();
        let pricing = PricingCatalog::builtin();
        let accounts = LocalAccountMap::default();
        let (evs, snaps) =
            ingest_codex_sessions(&store, &pricing, "dev_test", &dir, &accounts).unwrap();
        assert_eq!(evs, 1);
        assert_eq!(snaps, 1);

        let stored_ev = store.list_usage_events(None, None).unwrap();
        assert_eq!(stored_ev[0].input_tokens, 5000); // uncached = 50000 - 45000
        assert_eq!(stored_ev[0].cache_read_tokens, 45000);

        let stored_snaps = store.list_quota_snapshots(None, None).unwrap();
        assert_eq!(stored_snaps[0].window_key, "codex_weekly_7d");
        assert!((stored_snaps[0].used_percent - 42.0).abs() < 1e-6);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
