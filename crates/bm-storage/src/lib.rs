use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use bm_core::{
    Account, Agent, AttributionConfidence, AuthKind, Device, ModelPricing, PricingCatalog,
    PricingRates, PricingSnapshot, Provider, QuotaSnapshot, QuotaSource, SegmentStatus, UsageEvent,
};
use rusqlite::{params, Connection, OptionalExtension};

const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

CREATE TABLE IF NOT EXISTS devices (
    device_id TEXT PRIMARY KEY,
    label TEXT NOT NULL,
    os TEXT NOT NULL,
    hostname TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS accounts (
    account_id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    auth_kind TEXT NOT NULL,
    plan_tier TEXT,
    display_label TEXT NOT NULL,
    monthly_price_usd REAL,
    source_hint TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS usage_events (
    event_id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    agent TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    session_id TEXT NOT NULL,
    ts INTEGER NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cache_read_tokens INTEGER NOT NULL,
    cache_write_5m_tokens INTEGER NOT NULL,
    cache_write_1h_tokens INTEGER NOT NULL,
    reasoning_tokens INTEGER NOT NULL,
    service_tier TEXT,
    speed TEXT,
    effort TEXT,
    cost_usd REAL NOT NULL,
    pricing_snapshot_json TEXT NOT NULL,
    attribution_confidence TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_usage_events_acc_ts ON usage_events(account_id, ts);
CREATE INDEX IF NOT EXISTS idx_usage_events_ts ON usage_events(ts);

CREATE TABLE IF NOT EXISTS quota_snapshots (
    snapshot_id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    window_key TEXT NOT NULL,
    window_minutes INTEGER,
    used_percent REAL NOT NULL,
    credits_balance REAL,
    resets_at INTEGER,
    source TEXT NOT NULL,
    captured_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_quota_snaps_acc_win_ts
    ON quota_snapshots(account_id, window_key, captured_at);

CREATE TABLE IF NOT EXISTS segment_overrides (
    segment_id TEXT PRIMARY KEY,
    override_status TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pricing_catalog (
    model_id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    input_per_mtok REAL NOT NULL,
    output_per_mtok REAL NOT NULL,
    cache_read_per_mtok REAL NOT NULL,
    cache_write_5m_per_mtok REAL NOT NULL,
    cache_write_1h_per_mtok REAL NOT NULL,
    source TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pricing_overrides (
    model_id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    input_per_mtok REAL NOT NULL,
    output_per_mtok REAL NOT NULL,
    cache_read_per_mtok REAL NOT NULL,
    cache_write_5m_per_mtok REAL NOT NULL,
    cache_write_1h_per_mtok REAL NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ingest_cursors (
    file_path TEXT PRIMARY KEY,
    byte_offset INTEGER NOT NULL,
    file_size INTEGER NOT NULL,
    mtime_ms INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone)]
pub struct IngestCursor {
    pub file_path: String,
    pub byte_offset: u64,
    pub file_size: u64,
    pub mtime_ms: i64,
}

#[derive(Clone)]
pub struct Storage {
    conn: Arc<Mutex<Connection>>,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create db parent dir {:?}", parent))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("failed to open sqlite db {:?}", path))?;
        conn.execute_batch(SCHEMA_SQL)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA_SQL)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn upsert_device(&self, dev: &Device) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO devices (device_id, label, os, hostname, created_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(device_id) DO UPDATE SET
               label = excluded.label,
               os = excluded.os,
               hostname = excluded.hostname,
               last_seen_at = MAX(devices.last_seen_at, excluded.last_seen_at)",
            params![
                dev.device_id,
                dev.label,
                dev.os,
                dev.hostname,
                dev.created_at,
                dev.last_seen_at
            ],
        )?;
        Ok(())
    }

    pub fn upsert_account(&self, acc: &Account) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO accounts (account_id, provider, auth_kind, plan_tier, display_label, monthly_price_usd, source_hint, created_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(account_id) DO UPDATE SET
               auth_kind = CASE WHEN accounts.auth_kind = 'unknown' THEN excluded.auth_kind ELSE accounts.auth_kind END,
               plan_tier = COALESCE(excluded.plan_tier, accounts.plan_tier),
               monthly_price_usd = COALESCE(accounts.monthly_price_usd, excluded.monthly_price_usd),
               last_seen_at = MAX(accounts.last_seen_at, excluded.last_seen_at)",
            params![
                acc.account_id,
                acc.provider.as_str(),
                acc.auth_kind.as_str(),
                acc.plan_tier,
                acc.display_label,
                acc.monthly_price_usd,
                acc.source_hint,
                acc.created_at,
                acc.last_seen_at
            ],
        )?;
        Ok(())
    }

    pub fn update_account_user_fields(
        &self,
        account_id: &str,
        display_label: Option<&str>,
        plan_tier: Option<&str>,
        monthly_price_usd: Option<f64>,
        auth_kind: Option<AuthKind>,
    ) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "UPDATE accounts SET
               display_label = COALESCE(?2, display_label),
               plan_tier = COALESCE(?3, plan_tier),
               monthly_price_usd = COALESCE(?4, monthly_price_usd),
               auth_kind = COALESCE(?5, auth_kind)
             WHERE account_id = ?1",
            params![
                account_id,
                display_label,
                plan_tier,
                monthly_price_usd,
                auth_kind.map(|k| k.as_str())
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn list_accounts(&self) -> Result<Vec<Account>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT account_id, provider, auth_kind, plan_tier, display_label, monthly_price_usd, source_hint, created_at, last_seen_at
             FROM accounts ORDER BY provider, display_label",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Account {
                account_id: r.get(0)?,
                provider: Provider::from_str_loose(&r.get::<_, String>(1)?),
                auth_kind: AuthKind::from_str_loose(&r.get::<_, String>(2)?),
                plan_tier: r.get(3)?,
                display_label: r.get(4)?,
                monthly_price_usd: r.get(5)?,
                source_hint: r.get(6)?,
                created_at: r.get(7)?,
                last_seen_at: r.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Idempotent batch insert of usage events (deduplicated by `event_id`).
    /// Returns number of newly inserted rows.
    pub fn insert_usage_events(&self, events: &[UsageEvent]) -> Result<usize> {
        if events.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO usage_events (
                    event_id, device_id, account_id, agent, provider, model, session_id, ts,
                    input_tokens, output_tokens, cache_read_tokens, cache_write_5m_tokens,
                    cache_write_1h_tokens, reasoning_tokens, service_tier, speed, effort,
                    cost_usd, pricing_snapshot_json, attribution_confidence
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                    ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                    ?18, ?19, ?20
                )",
            )?;
            for e in events {
                let snap_json = serde_json::to_string(&e.pricing_snapshot)?;
                let n = stmt.execute(params![
                    e.event_id,
                    e.device_id,
                    e.account_id,
                    e.agent.as_str(),
                    e.provider.as_str(),
                    e.model,
                    e.session_id,
                    e.ts,
                    e.input_tokens as i64,
                    e.output_tokens as i64,
                    e.cache_read_tokens as i64,
                    e.cache_write_5m_tokens as i64,
                    e.cache_write_1h_tokens as i64,
                    e.reasoning_tokens as i64,
                    e.service_tier,
                    e.speed,
                    e.effort,
                    e.cost_usd,
                    snap_json,
                    e.attribution_confidence.as_str(),
                ])?;
                inserted += n;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_usage_events(
        &self,
        account_id: Option<&str>,
        since_ts: Option<i64>,
    ) -> Result<Vec<UsageEvent>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from(
            "SELECT event_id, device_id, account_id, agent, provider, model, session_id, ts,
                    input_tokens, output_tokens, cache_read_tokens, cache_write_5m_tokens,
                    cache_write_1h_tokens, reasoning_tokens, service_tier, speed, effort,
                    cost_usd, pricing_snapshot_json, attribution_confidence
             FROM usage_events WHERE 1=1",
        );
        if account_id.is_some() {
            sql.push_str(" AND account_id = ?1");
        }
        if since_ts.is_some() {
            sql.push_str(if account_id.is_some() {
                " AND ts >= ?2"
            } else {
                " AND ts >= ?1"
            });
        }
        sql.push_str(" ORDER BY ts ASC");

        let mut stmt = conn.prepare(&sql)?;
        let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<UsageEvent> {
            let snap_str: String = r.get(18)?;
            let snap: PricingSnapshot = serde_json::from_str(&snap_str).unwrap_or(PricingSnapshot {
                matched_model: "unknown".into(),
                source: "unknown".into(),
                input_per_mtok: 0.0,
                output_per_mtok: 0.0,
                cache_read_per_mtok: 0.0,
                cache_write_5m_per_mtok: 0.0,
                cache_write_1h_per_mtok: 0.0,
                speed_multiplier: 1.0,
            });
            Ok(UsageEvent {
                event_id: r.get(0)?,
                device_id: r.get(1)?,
                account_id: r.get(2)?,
                agent: Agent::from_str_loose(&r.get::<_, String>(3)?),
                provider: Provider::from_str_loose(&r.get::<_, String>(4)?),
                model: r.get(5)?,
                session_id: r.get(6)?,
                ts: r.get(7)?,
                input_tokens: r.get::<_, i64>(8)?.max(0) as u64,
                output_tokens: r.get::<_, i64>(9)?.max(0) as u64,
                cache_read_tokens: r.get::<_, i64>(10)?.max(0) as u64,
                cache_write_5m_tokens: r.get::<_, i64>(11)?.max(0) as u64,
                cache_write_1h_tokens: r.get::<_, i64>(12)?.max(0) as u64,
                reasoning_tokens: r.get::<_, i64>(13)?.max(0) as u64,
                service_tier: r.get(14)?,
                speed: r.get(15)?,
                effort: r.get(16)?,
                cost_usd: r.get(17)?,
                pricing_snapshot: snap,
                attribution_confidence: AttributionConfidence::from_str_loose(
                    &r.get::<_, String>(19)?,
                ),
            })
        };

        let mut out = Vec::new();
        match (account_id, since_ts) {
            (Some(a), Some(t)) => {
                for row in stmt.query_map(params![a, t], mapper)? {
                    out.push(row?);
                }
            }
            (Some(a), None) => {
                for row in stmt.query_map(params![a], mapper)? {
                    out.push(row?);
                }
            }
            (None, Some(t)) => {
                for row in stmt.query_map(params![t], mapper)? {
                    out.push(row?);
                }
            }
            (None, None) => {
                for row in stmt.query_map([], mapper)? {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    pub fn insert_quota_snapshots(&self, snaps: &[QuotaSnapshot]) -> Result<usize> {
        if snaps.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO quota_snapshots (
                    snapshot_id, account_id, device_id, provider, window_key, window_minutes,
                    used_percent, credits_balance, resets_at, source, captured_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            for s in snaps {
                let n = stmt.execute(params![
                    s.snapshot_id,
                    s.account_id,
                    s.device_id,
                    s.provider.as_str(),
                    s.window_key,
                    s.window_minutes,
                    s.used_percent,
                    s.credits_balance,
                    s.resets_at,
                    s.source.as_str(),
                    s.captured_at,
                ])?;
                inserted += n;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_quota_snapshots(
        &self,
        account_id: Option<&str>,
        window_key: Option<&str>,
    ) -> Result<Vec<QuotaSnapshot>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from(
            "SELECT snapshot_id, account_id, device_id, provider, window_key, window_minutes,
                    used_percent, credits_balance, resets_at, source, captured_at
             FROM quota_snapshots WHERE 1=1",
        );
        if account_id.is_some() {
            sql.push_str(" AND account_id = ?1");
        }
        if window_key.is_some() {
            sql.push_str(if account_id.is_some() {
                " AND window_key = ?2"
            } else {
                " AND window_key = ?1"
            });
        }
        sql.push_str(" ORDER BY captured_at ASC");

        let mut stmt = conn.prepare(&sql)?;
        let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<QuotaSnapshot> {
            Ok(QuotaSnapshot {
                snapshot_id: r.get(0)?,
                account_id: r.get(1)?,
                device_id: r.get(2)?,
                provider: Provider::from_str_loose(&r.get::<_, String>(3)?),
                window_key: r.get(4)?,
                window_minutes: r.get(5)?,
                used_percent: r.get(6)?,
                credits_balance: r.get(7)?,
                resets_at: r.get(8)?,
                source: QuotaSource::from_str_loose(&r.get::<_, String>(9)?),
                captured_at: r.get(10)?,
            })
        };

        let mut out = Vec::new();
        match (account_id, window_key) {
            (Some(a), Some(w)) => {
                for row in stmt.query_map(params![a, w], mapper)? {
                    out.push(row?);
                }
            }
            (Some(a), None) => {
                for row in stmt.query_map(params![a], mapper)? {
                    out.push(row?);
                }
            }
            (None, Some(w)) => {
                for row in stmt.query_map(params![w], mapper)? {
                    out.push(row?);
                }
            }
            (None, None) => {
                for row in stmt.query_map([], mapper)? {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    pub fn set_segment_override(&self, segment_id: &str, status: Option<SegmentStatus>) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        if let Some(st) = status {
            let now = chrono::Utc::now().timestamp_millis();
            conn.execute(
                "INSERT INTO segment_overrides (segment_id, override_status, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(segment_id) DO UPDATE SET
                   override_status = excluded.override_status,
                   updated_at = excluded.updated_at",
                params![segment_id, st.as_str(), now],
            )?;
        } else {
            conn.execute(
                "DELETE FROM segment_overrides WHERE segment_id = ?1",
                params![segment_id],
            )?;
        }
        Ok(())
    }

    pub fn load_segment_overrides(&self) -> Result<HashMap<String, SegmentStatus>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT segment_id, override_status FROM segment_overrides")?;
        let mut map = HashMap::new();
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (id, st) = row?;
            map.insert(id, SegmentStatus::from_str_loose(&st));
        }
        Ok(map)
    }

    pub fn load_pricing_catalog(&self) -> Result<PricingCatalog> {
        let mut catalog = PricingCatalog::builtin();
        let conn = self.conn.lock().unwrap();
        {
            let mut stmt = conn.prepare(
                "SELECT model_id, provider, input_per_mtok, output_per_mtok, cache_read_per_mtok,
                        cache_write_5m_per_mtok, cache_write_1h_per_mtok, source, updated_at
                 FROM pricing_catalog",
            )?;
            for row in stmt.query_map([], |r| {
                Ok(ModelPricing {
                    model_id: r.get(0)?,
                    provider: r.get(1)?,
                    rates: PricingRates {
                        input_per_mtok: r.get(2)?,
                        output_per_mtok: r.get(3)?,
                        cache_read_per_mtok: r.get(4)?,
                        cache_write_5m_per_mtok: r.get(5)?,
                        cache_write_1h_per_mtok: r.get(6)?,
                    },
                    source: r.get(7)?,
                    updated_at: r.get(8)?,
                })
            })? {
                catalog.upsert_catalog_entry(row?);
            }
        }
        {
            let mut stmt = conn.prepare(
                "SELECT model_id, provider, input_per_mtok, output_per_mtok, cache_read_per_mtok,
                        cache_write_5m_per_mtok, cache_write_1h_per_mtok, updated_at
                 FROM pricing_overrides",
            )?;
            for row in stmt.query_map([], |r| {
                Ok(ModelPricing {
                    model_id: r.get(0)?,
                    provider: r.get(1)?,
                    rates: PricingRates {
                        input_per_mtok: r.get(2)?,
                        output_per_mtok: r.get(3)?,
                        cache_read_per_mtok: r.get(4)?,
                        cache_write_5m_per_mtok: r.get(5)?,
                        cache_write_1h_per_mtok: r.get(6)?,
                    },
                    source: "override".to_string(),
                    updated_at: r.get(7)?,
                })
            })? {
                catalog.set_override(row?);
            }
        }
        Ok(catalog)
    }

    pub fn save_pricing_catalog_entries(&self, entries: &[ModelPricing]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO pricing_catalog (
                    model_id, provider, input_per_mtok, output_per_mtok, cache_read_per_mtok,
                    cache_write_5m_per_mtok, cache_write_1h_per_mtok, source, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(model_id) DO UPDATE SET
                    provider = excluded.provider,
                    input_per_mtok = excluded.input_per_mtok,
                    output_per_mtok = excluded.output_per_mtok,
                    cache_read_per_mtok = excluded.cache_read_per_mtok,
                    cache_write_5m_per_mtok = excluded.cache_write_5m_per_mtok,
                    cache_write_1h_per_mtok = excluded.cache_write_1h_per_mtok,
                    source = excluded.source,
                    updated_at = excluded.updated_at",
            )?;
            for e in entries {
                if e.source == "override" || e.source == "builtin" {
                    continue;
                }
                stmt.execute(params![
                    e.model_id,
                    e.provider,
                    e.rates.input_per_mtok,
                    e.rates.output_per_mtok,
                    e.rates.cache_read_per_mtok,
                    e.rates.cache_write_5m_per_mtok,
                    e.rates.cache_write_1h_per_mtok,
                    e.source,
                    e.updated_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_pricing_override(&self, entry: &ModelPricing) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO pricing_overrides (
                model_id, provider, input_per_mtok, output_per_mtok, cache_read_per_mtok,
                cache_write_5m_per_mtok, cache_write_1h_per_mtok, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(model_id) DO UPDATE SET
                provider = excluded.provider,
                input_per_mtok = excluded.input_per_mtok,
                output_per_mtok = excluded.output_per_mtok,
                cache_read_per_mtok = excluded.cache_read_per_mtok,
                cache_write_5m_per_mtok = excluded.cache_write_5m_per_mtok,
                cache_write_1h_per_mtok = excluded.cache_write_1h_per_mtok,
                updated_at = excluded.updated_at",
            params![
                entry.model_id,
                entry.provider,
                entry.rates.input_per_mtok,
                entry.rates.output_per_mtok,
                entry.rates.cache_read_per_mtok,
                entry.rates.cache_write_5m_per_mtok,
                entry.rates.cache_write_1h_per_mtok,
                entry.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn delete_pricing_override(&self, model_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM pricing_overrides WHERE model_id = ?1",
            params![model_id],
        )?;
        Ok(())
    }

    pub fn get_cursor(&self, file_path: &str) -> Result<Option<IngestCursor>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT file_path, byte_offset, file_size, mtime_ms FROM ingest_cursors WHERE file_path = ?1",
                params![file_path],
                |r| {
                    Ok(IngestCursor {
                        file_path: r.get(0)?,
                        byte_offset: r.get::<_, i64>(1)?.max(0) as u64,
                        file_size: r.get::<_, i64>(2)?.max(0) as u64,
                        mtime_ms: r.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn set_cursor(&self, cursor: &IngestCursor) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO ingest_cursors (file_path, byte_offset, file_size, mtime_ms, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(file_path) DO UPDATE SET
               byte_offset = excluded.byte_offset,
               file_size = excluded.file_size,
               mtime_ms = excluded.mtime_ms,
               updated_at = excluded.updated_at",
            params![
                cursor.file_path,
                cursor.byte_offset as i64,
                cursor.file_size as i64,
                cursor.mtime_ms,
                now
            ],
        )?;
        Ok(())
    }

    pub fn stats_summary(&self) -> Result<(u64, u64, u64)> {
        let conn = self.conn.lock().unwrap();
        let events: i64 = conn.query_row("SELECT COUNT(*) FROM usage_events", [], |r| r.get(0))?;
        let snaps: i64 =
            conn.query_row("SELECT COUNT(*) FROM quota_snapshots", [], |r| r.get(0))?;
        let accounts: i64 = conn.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))?;
        Ok((events as u64, snaps as u64, accounts as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_events_and_snapshots() {
        let store = Storage::open_in_memory().unwrap();
        let evt = UsageEvent {
            event_id: "evt_abc".into(),
            device_id: "dev_1".into(),
            account_id: "acc_1".into(),
            agent: Agent::Pi,
            provider: Provider::Anthropic,
            model: "claude-opus-5-5".into(),
            session_id: "sess_1".into(),
            ts: 1_700_000_000_000,
            input_tokens: 100,
            output_tokens: 200,
            cache_read_tokens: 1000,
            cache_write_5m_tokens: 50,
            cache_write_1h_tokens: 0,
            reasoning_tokens: 0,
            service_tier: None,
            speed: None,
            effort: None,
            cost_usd: 0.05,
            pricing_snapshot: PricingSnapshot {
                matched_model: "claude-opus-5-5".into(),
                source: "builtin".into(),
                input_per_mtok: 5.0,
                output_per_mtok: 25.0,
                cache_read_per_mtok: 0.5,
                cache_write_5m_per_mtok: 6.25,
                cache_write_1h_per_mtok: 10.0,
                speed_multiplier: 1.0,
            },
            attribution_confidence: AttributionConfidence::ExactHook,
        };
        assert_eq!(store.insert_usage_events(&[evt.clone()]).unwrap(), 1);
        assert_eq!(store.insert_usage_events(&[evt]).unwrap(), 0);
        let list = store.list_usage_events(Some("acc_1"), None).unwrap();
        assert_eq!(list.len(), 1);
    }
}
