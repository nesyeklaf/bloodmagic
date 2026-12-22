use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Anthropic,
    #[serde(rename = "openai")]
    OpenAi,
    Google,
    Other,
}

impl Provider {
    pub fn as_str(&self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::OpenAi => "openai",
            Provider::Google => "google",
            Provider::Other => "other",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        let low = s.to_ascii_lowercase();
        if low.contains("anthropic") || low.contains("claude") {
            Provider::Anthropic
        } else if low.contains("openai") || low.contains("codex") || low.contains("chatgpt") {
            Provider::OpenAi
        } else if low.contains("google") || low.contains("gemini") || low.contains("antigravity") {
            Provider::Google
        } else {
            Provider::Other
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Agent {
    Pi,
    ClaudeCode,
    CodexCli,
    GeminiCli,
    Antigravity,
    Unknown,
}

impl Agent {
    pub fn as_str(&self) -> &'static str {
        match self {
            Agent::Pi => "pi",
            Agent::ClaudeCode => "claude-code",
            Agent::CodexCli => "codex-cli",
            Agent::GeminiCli => "gemini-cli",
            Agent::Antigravity => "antigravity",
            Agent::Unknown => "unknown",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "pi" | "pi-coding-agent" | "omp" => Agent::Pi,
            "claude-code" | "claude_code" | "claude" => Agent::ClaudeCode,
            "codex-cli" | "codex_cli" | "codex" => Agent::CodexCli,
            "gemini-cli" | "gemini_cli" | "gemini" => Agent::GeminiCli,
            "antigravity" | "antigravity-cli" => Agent::Antigravity,
            _ => Agent::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    Subscription,
    ApiKey,
    Enterprise,
    Unknown,
}

impl AuthKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            AuthKind::Subscription => "subscription",
            AuthKind::ApiKey => "api_key",
            AuthKind::Enterprise => "enterprise",
            AuthKind::Unknown => "unknown",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "subscription" | "oauth" | "chatgpt" => AuthKind::Subscription,
            "api_key" | "apikey" | "api-key" => AuthKind::ApiKey,
            "enterprise" => AuthKind::Enterprise,
            _ => AuthKind::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionConfidence {
    ExactHook,
    AuthCorrelated,
    Inferred,
}

impl AttributionConfidence {
    pub fn as_str(&self) -> &'static str {
        match self {
            AttributionConfidence::ExactHook => "exact_hook",
            AttributionConfidence::AuthCorrelated => "auth_correlated",
            AttributionConfidence::Inferred => "inferred",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s {
            "exact_hook" => AttributionConfidence::ExactHook,
            "auth_correlated" => AttributionConfidence::AuthCorrelated,
            _ => AttributionConfidence::Inferred,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaSource {
    ApiPoll,
    CodexLog,
    PiHook,
    Manual,
}

impl QuotaSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            QuotaSource::ApiPoll => "api_poll",
            QuotaSource::CodexLog => "codex_log",
            QuotaSource::PiHook => "pi_hook",
            QuotaSource::Manual => "manual",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s {
            "api_poll" => QuotaSource::ApiPoll,
            "codex_log" => QuotaSource::CodexLog,
            "pi_hook" => QuotaSource::PiHook,
            _ => QuotaSource::Manual,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentStatus {
    Valid,
    ExternalUnattributed,
    LowDeltaNoise,
    Outlier,
    ResetBoundary,
    UserExcluded,
}

impl SegmentStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            SegmentStatus::Valid => "valid",
            SegmentStatus::ExternalUnattributed => "external_unattributed",
            SegmentStatus::LowDeltaNoise => "low_delta_noise",
            SegmentStatus::Outlier => "outlier",
            SegmentStatus::ResetBoundary => "reset_boundary",
            SegmentStatus::UserExcluded => "user_excluded",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s {
            "valid" => SegmentStatus::Valid,
            "external_unattributed" => SegmentStatus::ExternalUnattributed,
            "low_delta_noise" => SegmentStatus::LowDeltaNoise,
            "outlier" => SegmentStatus::Outlier,
            "reset_boundary" => SegmentStatus::ResetBoundary,
            "user_excluded" => SegmentStatus::UserExcluded,
            _ => SegmentStatus::Valid,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub device_id: String,
    pub label: String,
    pub os: String,
    pub hostname: String,
    pub created_at: i64,
    pub last_seen_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub account_id: String,
    pub provider: Provider,
    pub auth_kind: AuthKind,
    pub plan_tier: Option<String>,
    pub display_label: String,
    pub monthly_price_usd: Option<f64>,
    pub source_hint: String,
    pub created_at: i64,
    pub last_seen_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PricingSnapshot {
    pub matched_model: String,
    pub source: String,
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_read_per_mtok: f64,
    pub cache_write_5m_per_mtok: f64,
    pub cache_write_1h_per_mtok: f64,
    pub speed_multiplier: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageEvent {
    pub event_id: String,
    pub device_id: String,
    pub account_id: String,
    pub agent: Agent,
    pub provider: Provider,
    pub model: String,
    pub session_id: String,
    pub ts: i64, // Epoch milliseconds UTC
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_5m_tokens: u64,
    pub cache_write_1h_tokens: u64,
    pub reasoning_tokens: u64,
    pub service_tier: Option<String>,
    pub speed: Option<String>,
    pub effort: Option<String>,
    pub cost_usd: f64,
    pub pricing_snapshot: PricingSnapshot,
    pub attribution_confidence: AttributionConfidence,
}

impl UsageEvent {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens
            + self.output_tokens
            + self.cache_read_tokens
            + self.cache_write_5m_tokens
            + self.cache_write_1h_tokens
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    pub snapshot_id: String,
    pub account_id: String,
    pub device_id: String,
    pub provider: Provider,
    pub window_key: String,
    pub window_minutes: Option<i64>,
    pub used_percent: f64,
    pub credits_balance: Option<f64>,
    pub resets_at: Option<i64>, // Epoch milliseconds UTC
    pub source: QuotaSource,
    pub captured_at: i64, // Epoch milliseconds UTC
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationSegment {
    pub segment_id: String,
    pub account_id: String,
    pub window_key: String,
    pub reset_epoch: i64,
    pub start_snapshot_id: String,
    pub end_snapshot_id: String,
    pub start_ts: i64,
    pub end_ts: i64,
    pub start_percent: f64,
    pub end_percent: f64,
    pub delta_percent: f64,
    pub observed_cost_usd: f64,
    pub observed_input_tokens: u64,
    pub observed_output_tokens: u64,
    pub observed_cache_read_tokens: u64,
    pub observed_cache_write_tokens: u64,
    pub observed_event_count: u64,
    pub usd_per_pct: Option<f64>,
    pub tokens_per_pct: Option<f64>,
    pub output_tokens_per_pct: Option<f64>,
    pub cache_read_ratio: f64,
    pub dominant_model: Option<String>,
    pub status: SegmentStatus,
    pub status_reason: String,
    pub user_override: Option<SegmentStatus>,
}

impl CalibrationSegment {
    pub fn effective_status(&self) -> SegmentStatus {
        self.user_override.unwrap_or(self.status)
    }

    pub fn total_observed_tokens(&self) -> u64 {
        self.observed_input_tokens
            + self.observed_output_tokens
            + self.observed_cache_read_tokens
            + self.observed_cache_write_tokens
    }
}

/// Stable, privacy-preserving account ID from provider + external identifier.
/// Never stores raw emails, tokens, or UUIDs in plaintext.
pub fn account_fingerprint(provider: Provider, auth_kind: AuthKind, external_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"bloodmagic:account:v1:");
    hasher.update(provider.as_str().as_bytes());
    hasher.update(b":");
    hasher.update(auth_kind.as_str().as_bytes());
    hasher.update(b":");
    hasher.update(external_id.trim().as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("acc_{}_{}", provider.as_str(), &digest[..16])
}

/// Deterministic event ID for idempotent multi-device deduplication.
pub fn deterministic_event_id(source: &str, unique_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"bloodmagic:event:v1:");
    hasher.update(source.as_bytes());
    hasher.update(b":");
    hasher.update(unique_key.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("evt_{}", &digest[..24])
}

/// Deterministic snapshot ID so repeated log scans never duplicate snapshots.
pub fn deterministic_snapshot_id(
    account_id: &str,
    window_key: &str,
    source: QuotaSource,
    captured_at: i64,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"bloodmagic:snap:v1:");
    hasher.update(account_id.as_bytes());
    hasher.update(b":");
    hasher.update(window_key.as_bytes());
    hasher.update(b":");
    hasher.update(source.as_str().as_bytes());
    hasher.update(b":");
    hasher.update(captured_at.to_string().as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("snap_{}", &digest[..24])
}

/// Deterministic segment ID derived from start/end snapshots.
pub fn deterministic_segment_id(
    account_id: &str,
    window_key: &str,
    start_snapshot_id: &str,
    end_snapshot_id: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"bloodmagic:seg:v1:");
    hasher.update(account_id.as_bytes());
    hasher.update(b":");
    hasher.update(window_key.as_bytes());
    hasher.update(b":");
    hasher.update(start_snapshot_id.as_bytes());
    hasher.update(b":");
    hasher.update(end_snapshot_id.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("seg_{}", &digest[..24])
}

/// Hash a session ID to avoid leaking file paths or raw identifiers if desired.
pub fn short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())[..16].to_string()
}

/// Default monthly subscription price hint by plan_tier.
pub fn default_monthly_price_for_tier(tier: &str) -> Option<f64> {
    let t = tier.to_ascii_lowercase();
    if t.contains("max_20x") || t.contains("max-20x") || t.contains("20x") {
        Some(200.0)
    } else if t.contains("max_5x") || t.contains("max-5x") || t.contains("5x") {
        Some(100.0)
    } else if t.contains("claude_pro") || t == "pro" {
        Some(20.0)
    } else if t.contains("prolite") || t.contains("pro_lite") || t.contains("pro-lite") {
        Some(100.0)
    } else if t.contains("codex_pro") || t.contains("chatgpt_pro") {
        Some(200.0)
    } else if t.contains("plus") {
        Some(20.0)
    } else if t.contains("ultra") {
        Some(249.99)
    } else if t.contains("ai_pro") || t.contains("gemini_pro") {
        Some(19.99)
    } else {
        None
    }
}
