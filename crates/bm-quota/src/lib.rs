use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use bm_core::{
    account_fingerprint, deterministic_snapshot_id, AuthKind, PricingCatalog, Provider,
    QuotaSnapshot, QuotaSource,
};
use bm_ingest::IngestPaths;
use bm_storage::Storage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{debug, warn};

const LITELLM_PRICING_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderPollHealth {
    pub provider: Provider,
    pub status: String, // "ok" | "no_credentials" | "auth_expired" | "rate_limited" | "error"
    pub last_attempt_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub snapshots_captured: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollSummary {
    pub total_snapshots: usize,
    pub providers: Vec<ProviderPollHealth>,
}

pub struct QuotaPoller {
    client: reqwest::Client,
}

impl QuotaPoller {
    pub fn new() -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("bloodmagic/0.1.0")
            .build()?;
        Ok(Self { client })
    }

    pub async fn poll_all(
        &self,
        storage: &Storage,
        device_id: &str,
        paths: &IngestPaths,
    ) -> PollSummary {
        let (a_snaps, a_health) = self.poll_anthropic(device_id, paths).await;
        let (o_snaps, o_health) = self.poll_openai_codex(device_id, paths).await;
        let (g_snaps, g_health) = self.poll_google(device_id, paths).await;

        let mut all_snaps = Vec::new();
        all_snaps.extend(a_snaps);
        all_snaps.extend(o_snaps);
        all_snaps.extend(g_snaps);

        let inserted = storage.insert_quota_snapshots(&all_snaps).unwrap_or(0);
        debug!(inserted, total = all_snaps.len(), "quota poll completed");

        PollSummary {
            total_snapshots: all_snaps.len(),
            providers: vec![a_health, o_health, g_health],
        }
    }

    /// Refresh pricing catalog from LiteLLM JSON and persist to SQLite.
    pub async fn refresh_pricing_catalog(&self, storage: &Storage) -> Result<usize> {
        let resp = self
            .client
            .get(LITELLM_PRICING_URL)
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("LiteLLM pricing fetch HTTP {}", resp.status());
        }
        let json: serde_json::Value = resp.json().await?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut catalog = PricingCatalog::builtin();
        let count = catalog.merge_litellm_json(&json, now);
        storage.save_pricing_catalog_entries(&catalog.all_entries())?;
        Ok(count)
    }

    async fn poll_anthropic(
        &self,
        device_id: &str,
        paths: &IngestPaths,
    ) -> (Vec<QuotaSnapshot>, ProviderPollHealth) {
        let now = chrono::Utc::now().timestamp_millis();
        let creds = read_anthropic_token(paths);
        let Some((token, account_id)) = creds else {
            return (
                Vec::new(),
                ProviderPollHealth {
                    provider: Provider::Anthropic,
                    status: "no_credentials".into(),
                    last_attempt_at: Some(now),
                    last_success_at: None,
                    snapshots_captured: 0,
                    message: "No local Claude OAuth credentials found".into(),
                },
            );
        };

        let resp = self
            .client
            .get("https://api.anthropic.com/api/oauth/usage")
            .header("Authorization", format!("Bearer {token}"))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("Accept", "application/json")
            .header("User-Agent", "claude-code/2.1.0")
            .send()
            .await;

        match resp {
            Ok(r) if r.status().is_success() => match r.json::<serde_json::Value>().await {
                Ok(body) => {
                    let snaps = parse_anthropic_usage(&body, &account_id, device_id, now);
                    let count = snaps.len();
                    (
                        snaps,
                        ProviderPollHealth {
                            provider: Provider::Anthropic,
                            status: "ok".into(),
                            last_attempt_at: Some(now),
                            last_success_at: Some(now),
                            snapshots_captured: count,
                            message: format!("Captured {count} Anthropic quota window(s)"),
                        },
                    )
                }
                Err(e) => (
                    Vec::new(),
                    ProviderPollHealth {
                        provider: Provider::Anthropic,
                        status: "error".into(),
                        last_attempt_at: Some(now),
                        last_success_at: None,
                        snapshots_captured: 0,
                        message: format!("Failed to parse Anthropic usage response: {e}"),
                    },
                ),
            },
            Ok(r) => {
                let code = r.status().as_u16();
                let status = if code == 401 || code == 403 {
                    "auth_expired"
                } else if code == 429 {
                    "rate_limited"
                } else {
                    "error"
                };
                warn!(code, "Anthropic quota poll returned non-success status");
                (
                    Vec::new(),
                    ProviderPollHealth {
                        provider: Provider::Anthropic,
                        status: status.into(),
                        last_attempt_at: Some(now),
                        last_success_at: None,
                        snapshots_captured: 0,
                        message: format!("Anthropic usage endpoint HTTP {code}"),
                    },
                )
            }
            Err(e) => (
                Vec::new(),
                ProviderPollHealth {
                    provider: Provider::Anthropic,
                    status: "error".into(),
                    last_attempt_at: Some(now),
                    last_success_at: None,
                    snapshots_captured: 0,
                    message: format!("Network error polling Anthropic: {e}"),
                },
            ),
        }
    }

    async fn poll_openai_codex(
        &self,
        device_id: &str,
        paths: &IngestPaths,
    ) -> (Vec<QuotaSnapshot>, ProviderPollHealth) {
        let now = chrono::Utc::now().timestamp_millis();
        let Some((token, raw_acc_id, account_id)) = read_codex_token(paths) else {
            return (
                Vec::new(),
                ProviderPollHealth {
                    provider: Provider::OpenAi,
                    status: "no_credentials".into(),
                    last_attempt_at: Some(now),
                    last_success_at: None,
                    snapshots_captured: 0,
                    message: "No local Codex/ChatGPT OAuth credentials found".into(),
                },
            );
        };

        let mut req = self
            .client
            .get("https://chatgpt.com/backend-api/wham/usage")
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json");
        if let Some(aid) = raw_acc_id {
            req = req.header("ChatGPT-Account-Id", aid);
        }

        match req.send().await {
            Ok(r) if r.status().is_success() => match r.json::<serde_json::Value>().await {
                Ok(body) => {
                    let snaps = parse_codex_wham_usage(&body, &account_id, device_id, now);
                    let count = snaps.len();
                    (
                        snaps,
                        ProviderPollHealth {
                            provider: Provider::OpenAi,
                            status: "ok".into(),
                            last_attempt_at: Some(now),
                            last_success_at: Some(now),
                            snapshots_captured: count,
                            message: format!("Captured {count} Codex quota window(s)"),
                        },
                    )
                }
                Err(e) => (
                    Vec::new(),
                    ProviderPollHealth {
                        provider: Provider::OpenAi,
                        status: "error".into(),
                        last_attempt_at: Some(now),
                        last_success_at: None,
                        snapshots_captured: 0,
                        message: format!("Failed to parse Codex usage response: {e}"),
                    },
                ),
            },
            Ok(r) => {
                let code = r.status().as_u16();
                let status = if code == 401 || code == 403 {
                    "auth_expired"
                } else if code == 429 {
                    "rate_limited"
                } else {
                    "error"
                };
                warn!(code, "Codex quota poll returned non-success status");
                (
                    Vec::new(),
                    ProviderPollHealth {
                        provider: Provider::OpenAi,
                        status: status.into(),
                        last_attempt_at: Some(now),
                        last_success_at: None,
                        snapshots_captured: 0,
                        message: format!("Codex usage endpoint HTTP {code} (embedded Codex logs remain active)"),
                    },
                )
            }
            Err(e) => (
                Vec::new(),
                ProviderPollHealth {
                    provider: Provider::OpenAi,
                    status: "error".into(),
                    last_attempt_at: Some(now),
                    last_success_at: None,
                    snapshots_captured: 0,
                    message: format!("Network error polling Codex: {e}"),
                },
            ),
        }
    }

    async fn poll_google(
        &self,
        device_id: &str,
        paths: &IngestPaths,
    ) -> (Vec<QuotaSnapshot>, ProviderPollHealth) {
        let now = chrono::Utc::now().timestamp_millis();

        // 1. Official documented `agy usage --json` CLI path (Antigravity)
        if let Some((snaps, cli_msg)) = try_poll_agy_cli(device_id, paths, now).await {
            if !snaps.is_empty() {
                let count = snaps.len();
                return (
                    snaps,
                    ProviderPollHealth {
                        provider: Provider::Google,
                        status: "ok".into(),
                        last_attempt_at: Some(now),
                        last_success_at: Some(now),
                        snapshots_captured: count,
                        message: format!("Captured {count} Antigravity quota window(s) via `agy usage --json`"),
                    },
                );
            }
            // If `agy` is installed but not logged in yet, fall through to OAuth check, keeping the hint
            if let Some((token, project_id, account_id)) = read_google_token(paths) {
                return self
                    .poll_google_cloudcode(&token, project_id, &account_id, device_id, now)
                    .await;
            }
            return (
                Vec::new(),
                ProviderPollHealth {
                    provider: Provider::Google,
                    status: "no_credentials".into(),
                    last_attempt_at: Some(now),
                    last_success_at: None,
                    snapshots_captured: 0,
                    message: cli_msg,
                },
            );
        }

        // 2. Fallback: Gemini CLI / Pi OAuth credentials -> Cloud Code quota endpoint
        let Some((token, project_id, account_id)) = read_google_token(paths) else {
            return (
                Vec::new(),
                ProviderPollHealth {
                    provider: Provider::Google,
                    status: "no_credentials".into(),
                    last_attempt_at: Some(now),
                    last_success_at: None,
                    snapshots_captured: 0,
                    message: "No Google/Antigravity quota session found — run `agy login` or add manual snapshots".into(),
                },
            );
        };

        self.poll_google_cloudcode(&token, project_id, &account_id, device_id, now)
            .await
    }

    async fn poll_google_cloudcode(
        &self,
        token: &str,
        project_id: Option<String>,
        account_id: &str,
        device_id: &str,
        now: i64,
    ) -> (Vec<QuotaSnapshot>, ProviderPollHealth) {
        let body = if let Some(proj) = project_id {
            serde_json::json!({ "project": proj })
        } else {
            serde_json::json!({})
        };

        let resp = self
            .client
            .post("https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota")
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await;

        match resp {
            Ok(r) if r.status().is_success() => match r.json::<serde_json::Value>().await {
                Ok(val) => {
                    let snaps = parse_google_quota(&val, account_id, device_id, now);
                    let count = snaps.len();
                    (
                        snaps,
                        ProviderPollHealth {
                            provider: Provider::Google,
                            status: "ok".into(),
                            last_attempt_at: Some(now),
                            last_success_at: Some(now),
                            snapshots_captured: count,
                            message: format!("Captured {count} Google/Antigravity quota bucket(s)"),
                        },
                    )
                }
                Err(e) => (
                    Vec::new(),
                    ProviderPollHealth {
                        provider: Provider::Google,
                        status: "error".into(),
                        last_attempt_at: Some(now),
                        last_success_at: None,
                        snapshots_captured: 0,
                        message: format!("Failed to parse Google quota response: {e}"),
                    },
                ),
            },
            Ok(r) => {
                let code = r.status().as_u16();
                let status = if code == 401 || code == 403 {
                    "auth_expired"
                } else if code == 429 {
                    "rate_limited"
                } else {
                    "error"
                };
                (
                    Vec::new(),
                    ProviderPollHealth {
                        provider: Provider::Google,
                        status: status.into(),
                        last_attempt_at: Some(now),
                        last_success_at: None,
                        snapshots_captured: 0,
                        message: format!("Google Cloud Code quota endpoint HTTP {code}"),
                    },
                )
            }
            Err(e) => (
                Vec::new(),
                ProviderPollHealth {
                    provider: Provider::Google,
                    status: "error".into(),
                    last_attempt_at: Some(now),
                    last_success_at: None,
                    snapshots_captured: 0,
                    message: format!("Network error polling Google: {e}"),
                },
            ),
        }
    }
}

pub fn parse_anthropic_usage(
    body: &serde_json::Value,
    account_id: &str,
    device_id: &str,
    now_ms: i64,
) -> Vec<QuotaSnapshot> {
    let mapping = [
        ("five_hour", "session_5h", Some(300i64)),
        ("seven_day", "weekly_7d", Some(10080i64)),
        ("seven_day_sonnet", "weekly_sonnet", Some(10080i64)),
        ("seven_day_opus", "weekly_opus", Some(10080i64)),
        ("seven_day_oauth_apps", "weekly_oauth_apps", Some(10080i64)),
    ];

    let mut snaps = Vec::new();
    for (field, window_key, win_mins) in mapping {
        let Some(obj) = body.get(field).and_then(|v| v.as_object()) else {
            continue;
        };
        let Some(util) = obj.get("utilization").and_then(|v| v.as_f64()) else {
            continue;
        };
        let resets_at = obj
            .get("resets_at")
            .and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp_millis());

        snaps.push(QuotaSnapshot {
            snapshot_id: deterministic_snapshot_id(
                account_id,
                window_key,
                QuotaSource::ApiPoll,
                now_ms,
            ),
            account_id: account_id.to_string(),
            device_id: device_id.to_string(),
            provider: Provider::Anthropic,
            window_key: window_key.to_string(),
            window_minutes: win_mins,
            used_percent: util,
            credits_balance: None,
            resets_at,
            source: QuotaSource::ApiPoll,
            captured_at: now_ms,
        });
    }
    snaps
}

pub fn parse_codex_wham_usage(
    body: &serde_json::Value,
    account_id: &str,
    device_id: &str,
    now_ms: i64,
) -> Vec<QuotaSnapshot> {
    let mut snaps = Vec::new();
    let credits_balance = body
        .get("credits")
        .and_then(|c| c.get("balance"))
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
        });

    let mut parse_rl = |limit_prefix: &str, rl: &serde_json::Value| {
        for (slot_key, fallback_slot) in [
            ("primary_window", "primary"),
            ("secondary_window", "secondary"),
        ] {
            let Some(win) = rl.get(slot_key).and_then(|v| v.as_object()) else {
                continue;
            };
            let Some(used_pct) = win.get("used_percent").and_then(|v| v.as_f64()) else {
                continue;
            };
            let win_mins = win
                .get("limit_window_seconds")
                .and_then(|v| v.as_i64())
                .map(|s| s / 60);
            let resets_at = win.get("reset_at").and_then(|v| v.as_i64()).map(|ts| {
                if ts > 10_000_000_000 {
                    ts
                } else {
                    ts * 1000
                }
            });

            let window_key = match win_mins {
                Some(10080) => format!("{limit_prefix}_weekly_7d"),
                Some(300) => format!("{limit_prefix}_session_5h"),
                Some(1440) => format!("{limit_prefix}_daily_24h"),
                Some(m) => format!("{limit_prefix}_{m}m"),
                None => format!("{limit_prefix}_{fallback_slot}"),
            };

            snaps.push(QuotaSnapshot {
                snapshot_id: deterministic_snapshot_id(
                    account_id,
                    &window_key,
                    QuotaSource::ApiPoll,
                    now_ms,
                ),
                account_id: account_id.to_string(),
                device_id: device_id.to_string(),
                provider: Provider::OpenAi,
                window_key,
                window_minutes: win_mins,
                used_percent: used_pct,
                credits_balance,
                resets_at,
                source: QuotaSource::ApiPoll,
                captured_at: now_ms,
            });
        }
    };

    if let Some(rl) = body.get("rate_limit") {
        parse_rl("codex", rl);
    }
    if let Some(extras) = body.get("additional_rate_limits").and_then(|v| v.as_array()) {
        for item in extras {
            let name = item
                .get("limit_name")
                .and_then(|v| v.as_str())
                .unwrap_or("extra")
                .to_ascii_lowercase()
                .replace([' ', '-'], "_");
            if let Some(rl) = item.get("rate_limit") {
                parse_rl(&format!("codex_{name}"), rl);
            }
        }
    }
    snaps
}

pub fn parse_google_quota(
    body: &serde_json::Value,
    account_id: &str,
    device_id: &str,
    now_ms: i64,
) -> Vec<QuotaSnapshot> {
    let mut snaps = Vec::new();
    let Some(buckets) = body.get("buckets").and_then(|v| v.as_array()) else {
        return snaps;
    };
    for b in buckets {
        let Some(rem) = b.get("remainingFraction").and_then(|v| v.as_f64()) else {
            continue;
        };
        let model = b
            .get("modelId")
            .and_then(|v| v.as_str())
            .unwrap_or("gemini")
            .to_ascii_lowercase()
            .replace(['/', '.', '-'], "_");
        let used_pct = ((1.0 - rem).clamp(0.0, 1.0)) * 100.0;
        let resets_at = b
            .get("resetTime")
            .and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp_millis());
        let window_key = format!("google_{model}");

        snaps.push(QuotaSnapshot {
            snapshot_id: deterministic_snapshot_id(
                account_id,
                &window_key,
                QuotaSource::ApiPoll,
                now_ms,
            ),
            account_id: account_id.to_string(),
            device_id: device_id.to_string(),
            provider: Provider::Google,
            window_key,
            window_minutes: Some(1440),
            used_percent: used_pct,
            credits_balance: None,
            resets_at,
            source: QuotaSource::ApiPoll,
            captured_at: now_ms,
        });
    }
    snaps
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn hash_secret(secret: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"bloodmagic:secret_fp:v1:");
    h.update(secret.as_bytes());
    hex::encode(h.finalize())[..20].to_string()
}

fn read_anthropic_token(paths: &IngestPaths) -> Option<(String, String)> {
    if let Some(json) = read_json(&paths.claude_credentials_file) {
        if let Some(oauth) = json.get("claudeAiOauth").and_then(|v| v.as_object()) {
            if let Some(tok) = oauth.get("accessToken").and_then(|v| v.as_str()) {
                let acc_uuid = oauth
                    .get("accountUuid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("claude-oauth-default");
                let org_uuid = oauth
                    .get("organizationUuid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let ext = if org_uuid.is_empty() {
                    acc_uuid.to_string()
                } else {
                    format!("{acc_uuid}:{org_uuid}")
                };
                let aid = account_fingerprint(Provider::Anthropic, AuthKind::Subscription, &ext);
                return Some((tok.to_string(), aid));
            }
        }
    }
    if let Some(json) = read_json(&paths.pi_auth_file) {
        if let Some(entry) = json.get("anthropic").and_then(|v| v.as_object()) {
            if entry.get("type").and_then(|v| v.as_str()) == Some("oauth") {
                if let Some(tok) = entry.get("access").and_then(|v| v.as_str()) {
                    let seed = entry
                        .get("accountId")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            hash_secret(
                                entry
                                    .get("refresh")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("pi-anthropic"),
                            )
                        });
                    let aid =
                        account_fingerprint(Provider::Anthropic, AuthKind::Subscription, &seed);
                    return Some((tok.to_string(), aid));
                }
            }
        }
    }
    None
}

fn read_codex_token(paths: &IngestPaths) -> Option<(String, Option<String>, String)> {
    if let Some(json) = read_json(&paths.codex_auth_file) {
        if let Some(tokens) = json.get("tokens").and_then(|v| v.as_object()) {
            if let Some(tok) = tokens.get("access_token").and_then(|v| v.as_str()) {
                let raw_acc = tokens
                    .get("account_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let seed = raw_acc.as_deref().unwrap_or("codex-chatgpt-default");
                let aid = account_fingerprint(Provider::OpenAi, AuthKind::Subscription, seed);
                return Some((tok.to_string(), raw_acc, aid));
            }
        }
    }
    if let Some(json) = read_json(&paths.pi_auth_file) {
        if let Some(entry) = json.get("openai-codex").and_then(|v| v.as_object()) {
            if let Some(tok) = entry.get("access").and_then(|v| v.as_str()) {
                let raw_acc = entry
                    .get("accountId")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let seed = raw_acc.as_deref().unwrap_or("codex-chatgpt-default");
                let aid = account_fingerprint(Provider::OpenAi, AuthKind::Subscription, seed);
                return Some((tok.to_string(), raw_acc, aid));
            }
        }
    }
    None
}

async fn try_poll_agy_cli(
    device_id: &str,
    paths: &IngestPaths,
    now_ms: i64,
) -> Option<(Vec<QuotaSnapshot>, String)> {
    let fut = tokio::process::Command::new("agy")
        .args(["usage", "--json"])
        .output();

    let output = match tokio::time::timeout(Duration::from_secs(8), fut).await {
        Ok(Ok(out)) => out,
        Ok(Err(_)) => return None, // `agy` not installed in PATH
        Err(_) => {
            return Some((
                Vec::new(),
                "`agy usage --json` timed out after 8s".to_string(),
            ));
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let hint = if stderr.to_ascii_lowercase().contains("sign in") {
            "Antigravity transcripts tracked. Run `agy login` to enable live quota polling via `agy usage --json`.".to_string()
        } else if stderr.is_empty() {
            format!("`agy usage --json` exited with status {}", output.status)
        } else {
            format!("`agy usage --json`: {stderr}")
        };
        return Some((Vec::new(), hint));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim()) else {
        return Some((
            Vec::new(),
            "Failed to parse JSON from `agy usage --json`".to_string(),
        ));
    };

    let account_id = resolve_antigravity_account_id(paths);
    let snaps = parse_agy_usage_json(&val, &account_id, device_id, now_ms);
    Some((
        snaps,
        "`agy usage --json` returned no recognized quota buckets".to_string(),
    ))
}

fn resolve_antigravity_account_id(paths: &IngestPaths) -> String {
    let ag_project = paths
        .gemini_dir
        .join("antigravity-cli")
        .join("cache")
        .join("default_project_id.txt");
    if let Ok(proj) = std::fs::read_to_string(&ag_project) {
        let trimmed = proj.trim();
        if !trimmed.is_empty() {
            return account_fingerprint(Provider::Google, AuthKind::Subscription, trimmed);
        }
    }
    account_fingerprint(Provider::Google, AuthKind::Subscription, "antigravity-local")
}

/// Parser for `agy usage --json` output:
/// Primary format: `{ command: { data: { groups: [{ name, buckets: [{ id, window, remaining_fraction, reset_time }] }] } } }`
/// Also supports flat `buckets`, `models`, `quotas`, or `windows` arrays as fallback.
pub fn parse_agy_usage_json(
    val: &serde_json::Value,
    account_id: &str,
    device_id: &str,
    now_ms: i64,
) -> Vec<QuotaSnapshot> {
    let mut snaps = Vec::new();

    // 1. Official `agy usage --json` nested `command.data.groups[].buckets[]` format
    if let Some(groups) = val
        .pointer("/command/data/groups")
        .and_then(|v| v.as_array())
    {
        for group in groups {
            let Some(buckets) = group.get("buckets").and_then(|v| v.as_array()) else {
                continue;
            };
            for b in buckets {
                let Some(rem) = b
                    .get("remaining_fraction")
                    .or_else(|| b.get("remainingFraction"))
                    .and_then(|v| v.as_f64())
                else {
                    continue;
                };
                let raw_id = b
                    .get("id")
                    .or_else(|| b.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("antigravity");
                let slug = raw_id
                    .to_ascii_lowercase()
                    .replace([' ', '/', '.', '-'], "_");
                let window_key = format!("ag_{slug}");

                let window_minutes = match b.get("window").and_then(|v| v.as_str()) {
                    Some("weekly") | Some("7d") => Some(10080),
                    Some("5h") => Some(300),
                    Some("daily") | Some("24h") => Some(1440),
                    _ if slug.contains("weekly") => Some(10080),
                    _ if slug.contains("5h") => Some(300),
                    _ => Some(1440),
                };

                let resets_at = b
                    .get("reset_time")
                    .or_else(|| b.get("resetTime"))
                    .and_then(|v| v.as_str())
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.timestamp_millis());

                let used_pct = ((1.0 - rem).clamp(0.0, 1.0)) * 100.0;
                snaps.push(QuotaSnapshot {
                    snapshot_id: deterministic_snapshot_id(
                        account_id,
                        &window_key,
                        QuotaSource::ApiPoll,
                        now_ms,
                    ),
                    account_id: account_id.to_string(),
                    device_id: device_id.to_string(),
                    provider: Provider::Google,
                    window_key,
                    window_minutes,
                    used_percent: used_pct,
                    credits_balance: None,
                    resets_at,
                    source: QuotaSource::ApiPoll,
                    captured_at: now_ms,
                });
            }
        }
        if !snaps.is_empty() {
            return snaps;
        }
    }

    if val.get("buckets").is_some() {
        return parse_google_quota(val, account_id, device_id, now_ms);
    }

    let arr = val
        .get("models")
        .or_else(|| val.get("quotas"))
        .or_else(|| val.get("windows"))
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array());
    if let Some(items) = arr {
        for item in items {
            let name = item
                .get("model")
                .or_else(|| item.get("modelId"))
                .or_else(|| item.get("id"))
                .or_else(|| item.get("name"))
                .or_else(|| item.get("bucket"))
                .and_then(|v| v.as_str())
                .unwrap_or("antigravity")
                .to_ascii_lowercase()
                .replace([' ', '/', '.', '-'], "_");

            let used_pct = if let Some(u) = item
                .get("usedPercent")
                .or_else(|| item.get("used_percent"))
                .or_else(|| item.get("utilization"))
                .and_then(|v| v.as_f64())
            {
                if u <= 1.0
                    && item.get("usedPercent").is_none()
                    && item.get("used_percent").is_none()
                {
                    u * 100.0
                } else {
                    u
                }
            } else if let Some(rem) = item
                .get("remainingFraction")
                .or_else(|| item.get("remaining_fraction"))
                .and_then(|v| v.as_f64())
            {
                (1.0 - rem).clamp(0.0, 1.0) * 100.0
            } else if let Some(rem_pct) = item
                .get("remainingPercent")
                .or_else(|| item.get("remaining_percent"))
                .and_then(|v| v.as_f64())
            {
                (100.0 - rem_pct).clamp(0.0, 100.0)
            } else {
                continue;
            };

            let resets_at = item
                .get("reset_time")
                .or_else(|| item.get("resetTime"))
                .or_else(|| item.get("resetsAt"))
                .or_else(|| item.get("resets_at"))
                .and_then(|v| v.as_str())
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp_millis());

            let window_key = format!("ag_{name}");
            snaps.push(QuotaSnapshot {
                snapshot_id: deterministic_snapshot_id(
                    account_id,
                    &window_key,
                    QuotaSource::ApiPoll,
                    now_ms,
                ),
                account_id: account_id.to_string(),
                device_id: device_id.to_string(),
                provider: Provider::Google,
                window_key,
                window_minutes: Some(1440),
                used_percent: used_pct.clamp(0.0, 100.0),
                credits_balance: None,
                resets_at,
                source: QuotaSource::ApiPoll,
                captured_at: now_ms,
            });
        }
    }
    snaps
}

fn read_google_token(paths: &IngestPaths) -> Option<(String, Option<String>, String)> {
    let default_proj = std::fs::read_to_string(
        paths
            .gemini_dir
            .join("antigravity-cli")
            .join("cache")
            .join("default_project_id.txt"),
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty());

    if let Some(json) = read_json(&paths.gemini_dir.join("oauth_creds.json")) {
        if let Some(tok) = json.get("access_token").and_then(|v| v.as_str()) {
            let seed = hash_secret(
                json.get("refresh_token")
                    .and_then(|v| v.as_str())
                    .unwrap_or("gemini-oauth"),
            );
            let aid = account_fingerprint(Provider::Google, AuthKind::Subscription, &seed);
            return Some((tok.to_string(), default_proj, aid));
        }
    }
    if let Some(json) = read_json(&paths.pi_auth_file) {
        for key in ["google-antigravity", "google-gemini-cli"] {
            if let Some(entry) = json.get(key).and_then(|v| v.as_object()) {
                if let Some(tok) = entry.get("access").and_then(|v| v.as_str()) {
                    let proj = entry
                        .get("projectId")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .or_else(|| default_proj.clone());
                    let seed = proj.clone().unwrap_or_else(|| {
                        hash_secret(entry.get("refresh").and_then(|v| v.as_str()).unwrap_or(key))
                    });
                    let aid = account_fingerprint(Provider::Google, AuthKind::Subscription, &seed);
                    return Some((tok.to_string(), proj, aid));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_anthropic_usage_payload() {
        let sample = serde_json::json!({
            "five_hour": { "utilization": 22.0, "resets_at": "2026-12-19T10:00:00Z" },
            "seven_day": { "utilization": 64.5, "resets_at": "2026-12-24T00:00:00Z" },
            "seven_day_sonnet": { "utilization": 15.0, "resets_at": "2026-12-24T00:00:00Z" }
        });
        let snaps = parse_anthropic_usage(&sample, "acc_a", "dev_1", 1_700_000_000_000);
        assert_eq!(snaps.len(), 3);
        assert_eq!(snaps[1].window_key, "weekly_7d");
        assert!((snaps[1].used_percent - 64.5).abs() < 1e-6);
    }

    #[test]
    fn parses_google_buckets_payload() {
        let sample = serde_json::json!({
            "buckets": [
                { "modelId": "gemini-3-pro", "remainingFraction": 0.72, "resetTime": "2026-12-20T00:00:00Z" }
            ]
        });
        let snaps = parse_google_quota(&sample, "acc_g", "dev_1", 1_700_000_000_000);
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].window_key, "google_gemini_3_pro");
        assert!((snaps[0].used_percent - 28.0).abs() < 1e-6);
    }

    #[test]
    fn parses_agy_cli_usage_groups_payload() {
        let sample = serde_json::json!({
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {
                                    "id": "gemini-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 0.9123318,
                                    "reset_time": "2026-12-24T10:52:23Z"
                                },
                                {
                                    "id": "gemini-5h",
                                    "window": "5h",
                                    "remaining_fraction": 0.6580232,
                                    "reset_time": "2026-12-19T10:42:58Z"
                                }
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {
                                    "id": "3p-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 0.5,
                                    "reset_time": "2026-12-26T07:38:15Z"
                                },
                                {
                                    "id": "3p-5h",
                                    "window": "5h",
                                    "remaining_fraction": 0.0,
                                    "reset_time": "2026-12-19T12:38:15Z"
                                }
                            ]
                        }
                    ]
                }
            }
        });
        let snaps = parse_agy_usage_json(&sample, "acc_ag", "dev_1", 1_700_000_000_000);
        assert_eq!(snaps.len(), 4);
        assert_eq!(snaps[0].window_key, "ag_gemini_weekly");
        assert_eq!(snaps[0].window_minutes, Some(10080));
        assert!((snaps[0].used_percent - 8.76682).abs() < 1e-3);
        assert_eq!(snaps[1].window_key, "ag_gemini_5h");
        assert_eq!(snaps[1].window_minutes, Some(300));
        assert_eq!(snaps[2].window_key, "ag_3p_weekly");
        assert!((snaps[2].used_percent - 50.0).abs() < 1e-6);
        assert_eq!(snaps[3].window_key, "ag_3p_5h");
        assert!((snaps[3].used_percent - 100.0).abs() < 1e-6);
    }
}
