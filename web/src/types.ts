export type Provider = "anthropic" | "openai" | "google" | "other";
export type AuthKind = "subscription" | "api_key" | "enterprise" | "unknown";
export type SegmentStatus =
  | "valid"
  | "external_unattributed"
  | "low_delta_noise"
  | "outlier"
  | "reset_boundary"
  | "user_excluded";
export type NerfSeverity = "normal" | "watch" | "nerf_detected" | "buff_detected";

export interface Account {
  account_id: string;
  provider: Provider;
  auth_kind: AuthKind;
  plan_tier: string | null;
  display_label: string;
  monthly_price_usd: number | null;
  source_hint: string;
  created_at: number;
  last_seen_at: number;
}

export interface QuotaSnapshot {
  snapshot_id: string;
  account_id: string;
  device_id: string;
  provider: Provider;
  window_key: string;
  window_minutes: number | null;
  used_percent: number;
  credits_balance: number | null;
  resets_at: number | null;
  source: string;
  captured_at: number;
}

export interface CalibrationSegment {
  segment_id: string;
  account_id: string;
  window_key: string;
  reset_epoch: number;
  start_snapshot_id: string;
  end_snapshot_id: string;
  start_ts: number;
  end_ts: number;
  start_percent: number;
  end_percent: number;
  delta_percent: number;
  observed_cost_usd: number;
  observed_input_tokens: number;
  observed_output_tokens: number;
  observed_cache_read_tokens: number;
  observed_cache_write_tokens: number;
  observed_event_count: number;
  usd_per_pct: number | null;
  tokens_per_pct: number | null;
  output_tokens_per_pct: number | null;
  cache_read_ratio: number;
  dominant_model: string | null;
  status: SegmentStatus;
  status_reason: string;
  user_override: SegmentStatus | null;
}

export interface CalibrationResult {
  account_id: string;
  window_key: string;
  valid_segment_count: number;
  total_segment_count: number;
  calibrated_delta_pct: number;
  external_delta_pct: number;
  outlier_delta_pct: number;
  calibrated_usd_per_pct: number | null;
  ci90_low_usd_per_pct: number | null;
  ci90_high_usd_per_pct: number | null;
  calibrated_tokens_per_pct: number | null;
  calibrated_output_tokens_per_pct: number | null;
  raw_usd_per_pct: number | null;
  raw_total_usd: number;
  raw_total_delta_pct: number;
  avg_cache_read_ratio: number;
  dominant_model: string | null;
}

export interface CycleMetric {
  account_id: string;
  window_key: string;
  reset_epoch: number;
  start_ts: number;
  end_ts: number;
  max_used_percent: number;
  observed_local_pct: number;
  external_unattributed_pct: number;
  total_observed_usd: number;
  total_observed_tokens: number;
  calibrated_usd_per_pct: number | null;
  ci90_low: number | null;
  ci90_high: number | null;
  raw_usd_per_pct: number | null;
  tokens_per_pct: number | null;
  output_tokens_per_pct: number | null;
  cache_read_ratio: number;
  dominant_model: string | null;
  valid_segments: number;
}

export interface NerfAlert {
  account_id: string;
  window_key: string;
  severity: NerfSeverity;
  current_usd_per_pct: number;
  baseline_usd_per_pct: number;
  change_pct: number;
  ci_separated: boolean;
  mix_shift_note: string | null;
  summary: string;
}

export interface AccountRoi {
  account_id: string;
  display_label: string;
  monthly_price_usd: number | null;
  period_days: number;
  observed_api_value_usd: number;
  projected_30d_api_value_usd: number;
  roi_multiplier: number | null;
  projected_roi_multiplier: number | null;
  break_even_progress_pct: number | null;
  event_count: number;
  total_tokens: number;
}

export interface WindowDashboard {
  window_key: string;
  window_minutes: number | null;
  latest_snapshot: QuotaSnapshot;
  burn_rate_pct_per_hour: number | null;
  eta_to_full_ms: number | null;
  calibration: CalibrationResult;
  cycles: CycleMetric[];
  nerf: NerfAlert | null;
}

export interface AccountDashboard {
  account: Account;
  roi_30d: AccountRoi;
  agents_seen: string[];
  windows: WindowDashboard[];
  recent_cost_24h: number;
  recent_events_24h: number;
}

export interface ProviderPollHealth {
  provider: Provider;
  status: string;
  last_attempt_at: number | null;
  last_success_at: number | null;
  snapshots_captured: number;
  message: string;
}

export interface ModelPricing {
  model_id: string;
  provider: string;
  rates: {
    input_per_mtok: number;
    output_per_mtok: number;
    cache_read_per_mtok: number;
    cache_write_5m_per_mtok: number;
    cache_write_1h_per_mtok: number;
  };
  source: string;
  updated_at: number;
}

export interface SourceStatus {
  name: string;
  path: string;
  detected: boolean;
  detail: string;
}

export interface DashboardPayload {
  generated_at: number;
  device_id: string;
  total_events: number;
  total_snapshots: number;
  accounts: AccountDashboard[];
  segments: CalibrationSegment[];
  poller_health: ProviderPollHealth[];
  sources: SourceStatus[];
  pricing: ModelPricing[];
}
