use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

use anyhow::Result;
use bm_core::{
    account_fingerprint, deterministic_event_id, deterministic_snapshot_id, Account, Agent,
    AttributionConfidence, AuthKind, PricingCatalog, Provider, QuotaSnapshot, QuotaSource,
    TokenCounts, UsageEvent,
};
use bm_storage::{IngestCursor, Storage};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::account_resolver::LocalAccountMap;
use crate::parse_timestamp_ms;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiSpoolEvent {
    pub event_id: Option<String>,
    pub ts: i64,
    pub session_id: String,
    pub provider: String,
    pub auth_kind: Option<String>,
    pub account_seed: Option<String>,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_5m_tokens: Option<u64>,
    pub cache_write_1h_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub speed: Option<String>,
    pub effort: Option<String>,
    pub quota: Option<PiSpoolQuota>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiSpoolQuota {
    pub window_key: String,
    pub window_minutes: Option<i64>,
    pub used_percent: f64,
    pub resets_at: Option<i64>,
    pub credits_balance: Option<f64>,
}

pub fn ingest_pi_event_payload(
    storage: &Storage,
    pricing: &PricingCatalog,
    device_id: &str,
    accounts: &LocalAccountMap,
    payload: &PiSpoolEvent,
) -> Result<(usize, usize)> {
    let provider = Provider::from_str_loose(&payload.provider);
    let auth_kind = payload
        .auth_kind
        .as_deref()
        .map(AuthKind::from_str_loose)
        .unwrap_or(AuthKind::Unknown);

    let account = resolve_pi_account(provider, auth_kind, &payload.provider, payload.account_seed.as_deref(), accounts);
    storage.upsert_account(&account)?;

    let cache_read = payload.cache_read_tokens.unwrap_or(0);
    let cw_5m = payload.cache_write_5m_tokens.unwrap_or(0);
    let cw_1h = payload.cache_write_1h_tokens.unwrap_or(0);
    let reasoning = payload.reasoning_tokens.unwrap_or(0);

    let mut ev_inserted = 0usize;
    if payload.input_tokens + payload.output_tokens + cache_read + cw_5m + cw_1h > 0 {
        let (cost_usd, pricing_snapshot) = pricing.compute_cost(
            &payload.model,
            TokenCounts {
                input: payload.input_tokens,
                output: payload.output_tokens,
                cache_read,
                cache_write_5m: cw_5m,
                cache_write_1h: cw_1h,
                reasoning,
            },
            payload.speed.as_deref(),
        );

        let event_id = payload.event_id.clone().unwrap_or_else(|| {
            deterministic_event_id(
                "pi-hook",
                &format!(
                    "{}:{}:{}:{}:{}",
                    payload.session_id, payload.ts, payload.model, payload.input_tokens, payload.output_tokens
                ),
            )
        });

        let evt = UsageEvent {
            event_id,
            device_id: device_id.to_string(),
            account_id: account.account_id.clone(),
            agent: Agent::Pi,
            provider,
            model: payload.model.clone(),
            session_id: payload.session_id.clone(),
            ts: payload.ts,
            input_tokens: payload.input_tokens,
            output_tokens: payload.output_tokens,
            cache_read_tokens: cache_read,
            cache_write_5m_tokens: cw_5m,
            cache_write_1h_tokens: cw_1h,
            reasoning_tokens: reasoning,
            service_tier: None,
            speed: payload.speed.clone(),
            effort: payload.effort.clone(),
            cost_usd,
            pricing_snapshot,
            attribution_confidence: AttributionConfidence::ExactHook,
        };
        ev_inserted = storage.insert_usage_events(&[evt])?;
    }

    let mut snap_inserted = 0usize;
    if let Some(q) = &payload.quota {
        let snap = QuotaSnapshot {
            snapshot_id: deterministic_snapshot_id(
                &account.account_id,
                &q.window_key,
                QuotaSource::PiHook,
                payload.ts,
            ),
            account_id: account.account_id.clone(),
            device_id: device_id.to_string(),
            provider,
            window_key: q.window_key.clone(),
            window_minutes: q.window_minutes,
            used_percent: q.used_percent,
            credits_balance: q.credits_balance,
            resets_at: q.resets_at,
            source: QuotaSource::PiHook,
            captured_at: payload.ts,
        };
        snap_inserted = storage.insert_quota_snapshots(&[snap])?;
    }

    Ok((ev_inserted, snap_inserted))
}

/// Incrementally tail the offline-safe JSONL spool written by `pi-bloodmagic`.
pub fn ingest_spool_file(
    storage: &Storage,
    pricing: &PricingCatalog,
    device_id: &str,
    spool_file: &Path,
    accounts: &LocalAccountMap,
) -> Result<usize> {
    if !spool_file.exists() {
        return Ok(0);
    }
    let meta = std::fs::metadata(spool_file)?;
    let file_size = meta.len();
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let key = spool_file.to_string_lossy().to_string();
    let prev = storage.get_cursor(&key)?;
    if let Some(c) = &prev {
        if c.file_size == file_size && c.mtime_ms == mtime_ms && c.byte_offset >= file_size {
            return Ok(0);
        }
    }

    let start_offset = prev
        .as_ref()
        .map(|c| if c.byte_offset <= file_size { c.byte_offset } else { 0 })
        .unwrap_or(0);

    let mut file = File::open(spool_file)?;
    if start_offset > 0 {
        file.seek(SeekFrom::Start(start_offset))?;
    }

    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut offset = start_offset;
    let mut inserted = 0usize;

    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        if !line.ends_with('\n') && offset + (n as u64) < file_size {
            break;
        }
        offset += n as u64;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(payload) = serde_json::from_str::<PiSpoolEvent>(trimmed) {
            let (ev, _) = ingest_pi_event_payload(storage, pricing, device_id, accounts, &payload)?;
            inserted += ev;
        }
    }

    storage.set_cursor(&IngestCursor {
        file_path: key,
        byte_offset: offset,
        file_size,
        mtime_ms,
    })?;
    Ok(inserted)
}

/// Optional backfill parser for existing Pi session JSONLs recorded before `pi-bloodmagic` was installed.
pub fn ingest_passive_pi_sessions(
    storage: &Storage,
    pricing: &PricingCatalog,
    device_id: &str,
    sessions_dir: &Path,
    accounts: &LocalAccountMap,
) -> Result<usize> {
    if !sessions_dir.exists() {
        return Ok(0);
    }

    let mut total_inserted = 0usize;
    for entry in WalkDir::new(sessions_dir)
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

        let session_id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("pi-session")
            .to_string();
        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut offset = start_offset;
        let mut batch = Vec::new();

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
            offset += n as u64;

            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(obj) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };
            if obj.get("type").and_then(|v| v.as_str()) != Some("message") {
                continue;
            }
            let Some(msg) = obj.get("message").and_then(|v| v.as_object()) else {
                continue;
            };
            let Some(usage) = msg.get("usage").and_then(|v| v.as_object()) else {
                continue;
            };

            let raw_provider = msg
                .get("provider")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let provider = Provider::from_str_loose(raw_provider);
            let model = msg
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();

            let input = usage.get("input").and_then(|v| v.as_u64()).unwrap_or(0);
            let output = usage.get("output").and_then(|v| v.as_u64()).unwrap_or(0);
            let cache_read = usage.get("cacheRead").and_then(|v| v.as_u64()).unwrap_or(0);
            let cw_5m = usage.get("cacheWrite").and_then(|v| v.as_u64()).unwrap_or(0);
            let cw_1h = usage.get("cacheWrite1h").and_then(|v| v.as_u64()).unwrap_or(0);
            let reasoning = usage.get("reasoning").and_then(|v| v.as_u64()).unwrap_or(0);

            if input + output + cache_read + cw_5m + cw_1h == 0 {
                continue;
            }

            let hint = format!("pi:{raw_provider}");
            let account = accounts.resolve_for_provider(provider, Some(&hint));
            storage.upsert_account(&account)?;

            let ts = obj
                .get("timestamp")
                .and_then(parse_timestamp_ms)
                .unwrap_or(mtime_ms);
            let msg_uid = obj
                .get("id")
                .and_then(|v| v.as_str())
                .map(|s| format!("{session_id}:{s}"))
                .unwrap_or_else(|| format!("{session_id}:{ts}:{input}:{output}"));
            let event_id = deterministic_event_id("pi-passive", &msg_uid);

            let (cost_usd, pricing_snapshot) = pricing.compute_cost(
                &model,
                TokenCounts {
                    input,
                    output,
                    cache_read,
                    cache_write_5m: cw_5m,
                    cache_write_1h: cw_1h,
                    reasoning,
                },
                None,
            );

            batch.push(UsageEvent {
                event_id,
                device_id: device_id.to_string(),
                account_id: account.account_id,
                agent: Agent::Pi,
                provider,
                model,
                session_id: session_id.clone(),
                ts,
                input_tokens: input,
                output_tokens: output,
                cache_read_tokens: cache_read,
                cache_write_5m_tokens: cw_5m,
                cache_write_1h_tokens: cw_1h,
                reasoning_tokens: reasoning,
                service_tier: None,
                speed: None,
                effort: None,
                cost_usd,
                pricing_snapshot,
                attribution_confidence: AttributionConfidence::AuthCorrelated,
            });
        }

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

fn resolve_pi_account(
    provider: Provider,
    auth_kind: AuthKind,
    raw_provider: &str,
    account_seed: Option<&str>,
    accounts: &LocalAccountMap,
) -> Account {
    if let Some(seed) = account_seed.filter(|s| !s.is_empty()) {
        // If this matches a known local account's exact fingerprint (e.g. openai-codex accountId), reuse its label/tier
        let target_id = account_fingerprint(provider, auth_kind, seed);
        if let Some(existing) = accounts
            .all_accounts()
            .into_iter()
            .find(|a| a.account_id == target_id)
        {
            return existing.clone();
        }
        let now = chrono::Utc::now().timestamp_millis();
        return Account {
            account_id: target_id,
            provider,
            auth_kind,
            plan_tier: None,
            display_label: format!("{raw_provider} ({})", auth_kind.as_str()),
            monthly_price_usd: None,
            source_hint: "pi_hook".to_string(),
            created_at: now,
            last_seen_at: now,
        };
    }

    let hint = format!("pi:{raw_provider}");
    accounts.resolve_for_provider(provider, Some(&hint))
}
