use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::Result;
use bm_core::{
    calibrate_window, compute_cycle_history, compute_roi, detect_nerf, segment_window, Account,
    AccountRoi, CalibrationConfig, CalibrationResult, CalibrationSegment, CycleMetric, Device,
    ModelPricing, NerfAlert, NerfConfig, PricingCatalog, QuotaSnapshot,
};
use bm_ingest::{IngestPaths, IngestReport};
use bm_quota::{PollSummary, ProviderPollHealth, QuotaPoller};
use bm_storage::Storage;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowDashboard {
    pub window_key: String,
    pub window_minutes: Option<i64>,
    pub latest_snapshot: QuotaSnapshot,
    pub burn_rate_pct_per_hour: Option<f64>,
    pub eta_to_full_ms: Option<i64>,
    pub calibration: CalibrationResult,
    pub cycles: Vec<CycleMetric>,
    pub nerf: Option<NerfAlert>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountDashboard {
    pub account: Account,
    pub roi_30d: AccountRoi,
    pub agents_seen: Vec<String>,
    pub windows: Vec<WindowDashboard>,
    pub recent_cost_24h: f64,
    pub recent_events_24h: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceStatus {
    pub name: String,
    pub path: String,
    pub detected: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardPayload {
    pub generated_at: i64,
    pub device_id: String,
    pub total_events: u64,
    pub total_snapshots: u64,
    pub accounts: Vec<AccountDashboard>,
    pub segments: Vec<CalibrationSegment>,
    pub poller_health: Vec<ProviderPollHealth>,
    pub sources: Vec<SourceStatus>,
    pub pricing: Vec<ModelPricing>,
}

pub struct AppState {
    pub storage: Storage,
    pub paths: IngestPaths,
    pub poller: QuotaPoller,
    pub device_id: String,
    pub pricing: RwLock<PricingCatalog>,
    pub poller_health: RwLock<Vec<ProviderPollHealth>>,
    pub updates_tx: broadcast::Sender<String>,
}

impl AppState {
    pub fn initialize(db_path: Option<PathBuf>) -> Result<Arc<Self>> {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let bm_dir = home.join(".bloodmagic");
        std::fs::create_dir_all(&bm_dir)?;

        let db = db_path.unwrap_or_else(|| bm_dir.join("bloodmagic.db"));
        let storage = Storage::open(&db)?;
        let device_id = load_or_create_device_id(&bm_dir.join("device.json"))?;
        let now = chrono::Utc::now().timestamp_millis();

        let hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "local-host".to_string());
        storage.upsert_device(&Device {
            device_id: device_id.clone(),
            label: hostname.clone(),
            os: std::env::consts::OS.to_string(),
            hostname,
            created_at: now,
            last_seen_at: now,
        })?;

        let mut pricing = storage.load_pricing_catalog()?;
        let paths = IngestPaths::discover_default();
        merge_local_pi_models_store(&mut pricing, &paths);
        let poller = QuotaPoller::new()?;
        let (updates_tx, _) = broadcast::channel(64);

        Ok(Arc::new(Self {
            storage,
            paths,
            poller,
            device_id,
            pricing: RwLock::new(pricing),
            poller_health: RwLock::new(Vec::new()),
            updates_tx,
        }))
    }

    pub fn notify_update(&self, kind: &str) {
        let _ = self.updates_tx.send(kind.to_string());
    }

    pub fn reload_pricing(&self) -> Result<()> {
        let mut cat = self.storage.load_pricing_catalog()?;
        merge_local_pi_models_store(&mut cat, &self.paths);
        *self.pricing.write().unwrap() = cat;
        Ok(())
    }

    pub fn scan_local_logs(&self) -> Result<IngestReport> {
        let cat = self.pricing.read().unwrap().clone();
        let report = bm_ingest::run_full_scan(
            &self.storage,
            &cat,
            &self.device_id,
            &self.paths,
            true,
        )?;
        let changed = report.pi_spool_events
            + report.pi_history_events
            + report.claude_code_events
            + report.codex_events
            + report.codex_snapshots
            + report.gemini_events;
        if changed > 0 {
            self.notify_update("ingest");
        }
        Ok(report)
    }

    pub async fn poll_quotas(&self) -> PollSummary {
        let summary = self
            .poller
            .poll_all(&self.storage, &self.device_id, &self.paths)
            .await;
        *self.poller_health.write().unwrap() = summary.providers.clone();
        if summary.total_snapshots > 0 {
            self.notify_update("quota");
        }
        summary
    }

    pub fn build_dashboard(&self) -> Result<DashboardPayload> {
        let now = chrono::Utc::now().timestamp_millis();
        let accounts = self.storage.list_accounts()?;
        let all_events = self.storage.list_usage_events(None, None)?;
        let all_snaps = self.storage.list_quota_snapshots(None, None)?;
        let overrides = self.storage.load_segment_overrides()?;
        let cal_cfg = CalibrationConfig::default();
        let nerf_cfg = NerfConfig::default();

        let cutoff_30d = now - 30 * 24 * 3600 * 1000;
        let cutoff_24h = now - 24 * 3600 * 1000;

        let mut account_dashboards = Vec::with_capacity(accounts.len());
        let mut all_segments = Vec::new();

        for acc in accounts {
            let acc_events_30d: Vec<_> = all_events
                .iter()
                .filter(|e| e.account_id == acc.account_id && e.ts >= cutoff_30d)
                .cloned()
                .collect();
            let roi_30d = compute_roi(&acc, &acc_events_30d, 30.0);

            let mut recent_cost_24h = 0.0;
            let mut recent_events_24h = 0u64;
            let mut agents_set = BTreeSet::new();
            for e in all_events.iter().filter(|e| e.account_id == acc.account_id) {
                agents_set.insert(e.agent.as_str().to_string());
                if e.ts >= cutoff_24h {
                    recent_cost_24h += e.cost_usd;
                    recent_events_24h += 1;
                }
            }

            // Group snapshots for this account by window_key
            let mut by_window: BTreeMap<String, Vec<QuotaSnapshot>> = BTreeMap::new();
            for s in all_snaps.iter().filter(|s| s.account_id == acc.account_id) {
                by_window
                    .entry(s.window_key.clone())
                    .or_default()
                    .push(s.clone());
            }

            let mut windows = Vec::new();
            for (win_key, mut win_snaps) in by_window {
                win_snaps.sort_by_key(|s| s.captured_at);
                let Some(latest) = win_snaps.last().cloned() else {
                    continue;
                };

                let segs = segment_window(
                    &acc.account_id,
                    &win_key,
                    &win_snaps,
                    &all_events,
                    &overrides,
                    &cal_cfg,
                );
                let cal = calibrate_window(&acc.account_id, &win_key, &segs, &cal_cfg);
                let cycles = compute_cycle_history(&acc.account_id, &win_key, &segs, &cal_cfg);
                let nerf = detect_nerf(&acc.account_id, &win_key, &cycles, &nerf_cfg);

                let (burn_rate, eta_full) = estimate_burn_and_eta(&win_snaps, &latest);

                all_segments.extend(segs);
                windows.push(WindowDashboard {
                    window_key: win_key,
                    window_minutes: latest.window_minutes,
                    latest_snapshot: latest,
                    burn_rate_pct_per_hour: burn_rate,
                    eta_to_full_ms: eta_full,
                    calibration: cal,
                    cycles,
                    nerf,
                });
            }

            account_dashboards.push(AccountDashboard {
                account: acc,
                roi_30d,
                agents_seen: agents_set.into_iter().collect(),
                windows,
                recent_cost_24h,
                recent_events_24h,
            });
        }

        all_segments.sort_by_key(|s| s.end_ts);

        let pricing_list = self.pricing.read().unwrap().all_entries();
        let poller_health = self.poller_health.read().unwrap().clone();
        let sources = detect_sources(&self.paths);

        Ok(DashboardPayload {
            generated_at: now,
            device_id: self.device_id.clone(),
            total_events: all_events.len() as u64,
            total_snapshots: all_snaps.len() as u64,
            accounts: account_dashboards,
            segments: all_segments,
            poller_health,
            sources,
            pricing: pricing_list,
        })
    }
}

fn estimate_burn_and_eta(
    snaps: &[QuotaSnapshot],
    latest: &QuotaSnapshot,
) -> (Option<f64>, Option<i64>) {
    if snaps.len() < 2 || latest.used_percent >= 100.0 {
        return (None, None);
    }
    // Look back up to 6 hours within the same monotonic cycle
    let cutoff = latest.captured_at - 6 * 3600 * 1000;
    let anchor = snaps
        .iter()
        .rev()
        .skip(1)
        .take_while(|s| s.captured_at >= cutoff && s.used_percent <= latest.used_percent)
        .last();
    let Some(first) = anchor else {
        return (None, None);
    };
    let dt_hours = (latest.captured_at - first.captured_at) as f64 / 3_600_000.0;
    let dpct = latest.used_percent - first.used_percent;
    if dt_hours < 0.05 || dpct <= 0.1 {
        return (None, None);
    }
    let rate = dpct / dt_hours;
    let remaining = (100.0 - latest.used_percent).max(0.0);
    let eta_ms = ((remaining / rate) * 3_600_000.0) as i64;
    (Some(rate), Some(eta_ms))
}

fn detect_sources(paths: &IngestPaths) -> Vec<SourceStatus> {
    let pi_ext_installed = dirs::home_dir()
        .map(|h| h.join(".pi").join("agent").join("extensions").join("bloodmagic.ts").exists())
        .unwrap_or(false);

    vec![
        SourceStatus {
            name: "Pi Extension (pi-bloodmagic)".into(),
            path: paths.pi_spool_file.to_string_lossy().to_string(),
            detected: pi_ext_installed || paths.pi_spool_file.exists(),
            detail: if pi_ext_installed {
                "Installed in ~/.pi/agent/extensions/bloodmagic.ts (exact hook attribution)".into()
            } else {
                "Not installed yet — run `bloodmagic install-pi` for exact Pi attribution".into()
            },
        },
        SourceStatus {
            name: "Pi Passive Sessions".into(),
            path: paths.pi_sessions_dir.to_string_lossy().to_string(),
            detected: paths.pi_sessions_dir.exists(),
            detail: "Historical & fallback Pi JSONL sessions".into(),
        },
        SourceStatus {
            name: "Claude Code Logs".into(),
            path: paths.claude_projects_dir.to_string_lossy().to_string(),
            detected: paths.claude_projects_dir.exists(),
            detail: "Reads ~/.claude/projects/**/*.jsonl + ~/.claude/.credentials.json (read-only)".into(),
        },
        SourceStatus {
            name: "Codex CLI Logs & Rate Limits".into(),
            path: paths.codex_sessions_dir.to_string_lossy().to_string(),
            detected: paths.codex_sessions_dir.exists(),
            detail: "Extracts token_count usage + embedded rate_limits snapshots".into(),
        },
        SourceStatus {
            name: "Gemini CLI & Antigravity".into(),
            path: paths.gemini_dir.to_string_lossy().to_string(),
            detected: paths.gemini_dir.exists(),
            detail: "Reads ~/.gemini logs, Antigravity cache, and Cloud Code quota API".into(),
        },
    ]
}

fn merge_local_pi_models_store(catalog: &mut PricingCatalog, paths: &IngestPaths) {
    if let Some(agent_dir) = paths.pi_auth_file.parent() {
        let store_path = agent_dir.join("models-store.json");
        if let Ok(text) = std::fs::read_to_string(&store_path) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                let now = chrono::Utc::now().timestamp_millis();
                catalog.merge_pi_models_store_json(&json, now);
            }
        }
    }
}

fn load_or_create_device_id(path: &Path) -> Result<String> {
    if let Ok(text) = std::fs::read_to_string(path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(id) = val.get("device_id").and_then(|v| v.as_str()) {
                return Ok(id.to_string());
            }
        }
    }
    let id = format!("dev_{}", uuid::Uuid::new_v4().simple());
    let payload = serde_json::json!({ "device_id": id });
    std::fs::write(path, serde_json::to_string_pretty(&payload)?)?;
    Ok(id)
}
