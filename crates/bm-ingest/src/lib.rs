pub mod account_resolver;
pub mod claude_code;
pub mod codex_cli;
pub mod gemini_antigravity;
pub mod pi_spool;

use std::path::PathBuf;

use anyhow::Result;
use bm_core::PricingCatalog;
use bm_storage::Storage;
use serde::{Deserialize, Serialize};
use tracing::debug;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IngestReport {
    pub pi_spool_events: usize,
    pub pi_history_events: usize,
    pub claude_code_events: usize,
    pub codex_events: usize,
    pub codex_snapshots: usize,
    pub gemini_events: usize,
    pub accounts_discovered: usize,
}

#[derive(Debug, Clone)]
pub struct IngestPaths {
    pub pi_spool_file: PathBuf,
    pub pi_sessions_dir: PathBuf,
    pub pi_auth_file: PathBuf,
    pub claude_projects_dir: PathBuf,
    pub claude_credentials_file: PathBuf,
    pub codex_sessions_dir: PathBuf,
    pub codex_auth_file: PathBuf,
    pub gemini_dir: PathBuf,
}

impl IngestPaths {
    pub fn discover_default() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let bm_dir = home.join(".bloodmagic");
        Self {
            pi_spool_file: bm_dir.join("spool").join("pi-events.jsonl"),
            pi_sessions_dir: home.join(".pi").join("agent").join("sessions"),
            pi_auth_file: home.join(".pi").join("agent").join("auth.json"),
            claude_projects_dir: home.join(".claude").join("projects"),
            claude_credentials_file: home.join(".claude").join(".credentials.json"),
            codex_sessions_dir: home.join(".codex").join("sessions"),
            codex_auth_file: home.join(".codex").join("auth.json"),
            gemini_dir: home.join(".gemini"),
        }
    }
}

pub fn run_full_scan(
    storage: &Storage,
    pricing: &PricingCatalog,
    device_id: &str,
    paths: &IngestPaths,
    include_pi_passive_history: bool,
) -> Result<IngestReport> {
    let mut report = IngestReport::default();

    let account_map = account_resolver::discover_local_accounts(paths);
    for acc in account_map.all_accounts() {
        storage.upsert_account(acc)?;
        report.accounts_discovered += 1;
    }

    report.pi_spool_events =
        pi_spool::ingest_spool_file(storage, pricing, device_id, &paths.pi_spool_file, &account_map)?;

    if include_pi_passive_history {
        report.pi_history_events = pi_spool::ingest_passive_pi_sessions(
            storage,
            pricing,
            device_id,
            &paths.pi_sessions_dir,
            &account_map,
        )?;
    }

    report.claude_code_events = claude_code::ingest_claude_projects(
        storage,
        pricing,
        device_id,
        &paths.claude_projects_dir,
        &account_map,
    )?;

    let (cx_ev, cx_snaps) = codex_cli::ingest_codex_sessions(
        storage,
        pricing,
        device_id,
        &paths.codex_sessions_dir,
        &account_map,
    )?;
    report.codex_events = cx_ev;
    report.codex_snapshots = cx_snaps;

    report.gemini_events = gemini_antigravity::ingest_gemini_and_antigravity(
        storage,
        pricing,
        device_id,
        &paths.gemini_dir,
        &account_map,
    )?;

    debug!(?report, "ingest scan complete");
    Ok(report)
}

pub(crate) fn parse_timestamp_ms(val: &serde_json::Value) -> Option<i64> {
    if let Some(n) = val.as_i64() {
        // Distinguish seconds vs milliseconds
        if n > 10_000_000_000 {
            return Some(n);
        } else if n > 1_000_000_000 {
            return Some(n * 1000);
        }
    }
    if let Some(s) = val.as_str() {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
            return Some(dt.timestamp_millis());
        }
    }
    None
}
