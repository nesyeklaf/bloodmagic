use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::model::{
    deterministic_segment_id, CalibrationSegment, QuotaSnapshot, SegmentStatus, UsageEvent,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationConfig {
    /// Minimum quota percentage delta to form a calibration macro-segment (mitigates integer % quantization noise).
    pub min_segment_delta_pct: f64,
    /// Minimum total percentage consumed in a window before reporting a raw window $/1% ratio.
    pub min_raw_window_delta_pct: f64,
    /// Minimum delta_pct with zero local cost to classify as external_unattributed.
    pub external_zero_cost_delta_pct: f64,
    /// Ratio below robust median (with low local density) that flags a segment as external_unattributed.
    pub external_low_ratio_factor: f64,
    /// MAD z-score threshold for outlier filtering.
    pub mad_outlier_z: f64,
    /// Number of deterministic bootstrap resamples for the 90% confidence interval.
    pub bootstrap_samples: usize,
}

impl Default for CalibrationConfig {
    fn default() -> Self {
        Self {
            min_segment_delta_pct: 3.0,
            min_raw_window_delta_pct: 5.0,
            external_zero_cost_delta_pct: 1.0,
            external_low_ratio_factor: 0.35,
            mad_outlier_z: 3.5,
            bootstrap_samples: 1000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationResult {
    pub account_id: String,
    pub window_key: String,
    pub valid_segment_count: usize,
    pub total_segment_count: usize,
    pub calibrated_delta_pct: f64,
    pub external_delta_pct: f64,
    pub outlier_delta_pct: f64,
    pub calibrated_usd_per_pct: Option<f64>,
    pub ci90_low_usd_per_pct: Option<f64>,
    pub ci90_high_usd_per_pct: Option<f64>,
    pub calibrated_tokens_per_pct: Option<f64>,
    pub calibrated_output_tokens_per_pct: Option<f64>,
    pub raw_usd_per_pct: Option<f64>,
    pub raw_total_usd: f64,
    pub raw_total_delta_pct: f64,
    pub avg_cache_read_ratio: f64,
    pub dominant_model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CycleMetric {
    pub account_id: String,
    pub window_key: String,
    pub reset_epoch: i64,
    pub start_ts: i64,
    pub end_ts: i64,
    pub max_used_percent: f64,
    pub observed_local_pct: f64,
    pub external_unattributed_pct: f64,
    pub total_observed_usd: f64,
    pub total_observed_tokens: u64,
    pub calibrated_usd_per_pct: Option<f64>,
    pub ci90_low: Option<f64>,
    pub ci90_high: Option<f64>,
    pub raw_usd_per_pct: Option<f64>,
    pub tokens_per_pct: Option<f64>,
    pub output_tokens_per_pct: Option<f64>,
    pub cache_read_ratio: f64,
    pub dominant_model: Option<String>,
    pub valid_segments: usize,
}

/// Group snapshots of a single `(account_id, window_key)` into calibration segments,
/// aligning usage events that occurred strictly inside each `(start_ts, end_ts]` interval.
pub fn segment_window(
    account_id: &str,
    window_key: &str,
    snapshots: &[QuotaSnapshot],
    events: &[UsageEvent],
    overrides: &HashMap<String, SegmentStatus>,
    config: &CalibrationConfig,
) -> Vec<CalibrationSegment> {
    if snapshots.len() < 2 {
        return Vec::new();
    }

    let mut sorted_snaps: Vec<&QuotaSnapshot> = snapshots.iter().collect();
    sorted_snaps.sort_by_key(|s| s.captured_at);

    let mut sorted_events: Vec<&UsageEvent> = events
        .iter()
        .filter(|e| e.account_id == account_id)
        .collect();
    sorted_events.sort_by_key(|e| e.ts);

    let mut segments = Vec::new();
    let mut anchor = sorted_snaps[0];
    let mut current_reset_epoch = derive_reset_epoch(anchor);

    for &snap in &sorted_snaps[1..] {
        let snap_epoch = derive_reset_epoch(snap);
        let reset_jumped = is_reset_boundary(anchor, snap, current_reset_epoch, snap_epoch);

        if reset_jumped {
            // Flush any accumulated partial segment before resetting the anchor
            let partial_delta = snap.used_percent - anchor.used_percent;
            if partial_delta < -0.5 {
                let seg_id = deterministic_segment_id(
                    account_id,
                    window_key,
                    &anchor.snapshot_id,
                    &snap.snapshot_id,
                );
                segments.push(CalibrationSegment {
                    segment_id: seg_id.clone(),
                    account_id: account_id.to_string(),
                    window_key: window_key.to_string(),
                    reset_epoch: current_reset_epoch,
                    start_snapshot_id: anchor.snapshot_id.clone(),
                    end_snapshot_id: snap.snapshot_id.clone(),
                    start_ts: anchor.captured_at,
                    end_ts: snap.captured_at,
                    start_percent: anchor.used_percent,
                    end_percent: snap.used_percent,
                    delta_percent: partial_delta,
                    observed_cost_usd: 0.0,
                    observed_input_tokens: 0,
                    observed_output_tokens: 0,
                    observed_cache_read_tokens: 0,
                    observed_cache_write_tokens: 0,
                    observed_event_count: 0,
                    usd_per_pct: None,
                    tokens_per_pct: None,
                    output_tokens_per_pct: None,
                    cache_read_ratio: 0.0,
                    dominant_model: None,
                    status: SegmentStatus::ResetBoundary,
                    status_reason: "Quota window reset detected".to_string(),
                    user_override: overrides.get(&seg_id).copied(),
                });
            }
            anchor = snap;
            current_reset_epoch = snap_epoch;
            continue;
        }

        let delta_pct = snap.used_percent - anchor.used_percent;
        if delta_pct <= 0.0 {
            continue;
        }

        let slice = slice_events(&sorted_events, anchor.captured_at, snap.captured_at);
        let (cost, inp, out, cr, cw, dom_model) = aggregate_events(slice);

        // Immediately emit an external_unattributed segment if quota moved significantly with zero local usage
        if cost <= 1e-9 && delta_pct >= config.external_zero_cost_delta_pct {
            let seg = build_segment_record(
                account_id,
                window_key,
                current_reset_epoch,
                anchor,
                snap,
                delta_pct,
                0.0,
                0,
                0,
                0,
                0,
                0,
                None,
                SegmentStatus::ExternalUnattributed,
                format!(
                    "Quota increased by +{delta_pct:.1}% with $0.00 local activity (likely web/mobile/other device)"
                ),
                overrides,
            );
            segments.push(seg);
            anchor = snap;
            continue;
        }

        // Wait until macro-segment threshold is reached to dampen ±0.5% integer quantization noise
        if delta_pct < config.min_segment_delta_pct {
            continue;
        }

        let seg = build_segment_record(
            account_id,
            window_key,
            current_reset_epoch,
            anchor,
            snap,
            delta_pct,
            cost,
            inp,
            out,
            cr,
            cw,
            slice.len() as u64,
            dom_model,
            SegmentStatus::Valid,
            format!("Calibrated macro-segment (+{delta_pct:.1}%, {} events)", slice.len()),
            overrides,
        );
        segments.push(seg);
        anchor = snap;
    }

    // Second pass: classify external-contaminated low-ratio segments & MAD statistical outliers
    classify_anomalies(&mut segments, config);
    segments
}

#[allow(clippy::too_many_arguments)]
fn build_segment_record(
    account_id: &str,
    window_key: &str,
    reset_epoch: i64,
    anchor: &QuotaSnapshot,
    snap: &QuotaSnapshot,
    delta_percent: f64,
    cost: f64,
    inp: u64,
    out: u64,
    cr: u64,
    cw: u64,
    event_count: u64,
    dominant_model: Option<String>,
    status: SegmentStatus,
    status_reason: String,
    overrides: &HashMap<String, SegmentStatus>,
) -> CalibrationSegment {
    let seg_id = deterministic_segment_id(
        account_id,
        window_key,
        &anchor.snapshot_id,
        &snap.snapshot_id,
    );
    let total_tok = inp + out + cr + cw;
    let total_input_side = inp + cr + cw;
    let cache_ratio = if total_input_side > 0 {
        cr as f64 / total_input_side as f64
    } else {
        0.0
    };
    let (usd_per_pct, tokens_per_pct, out_per_pct) = if delta_percent > 0.0 && cost > 0.0 {
        (
            Some(cost / delta_percent),
            Some(total_tok as f64 / delta_percent),
            Some(out as f64 / delta_percent),
        )
    } else {
        (None, None, None)
    };

    CalibrationSegment {
        segment_id: seg_id.clone(),
        account_id: account_id.to_string(),
        window_key: window_key.to_string(),
        reset_epoch,
        start_snapshot_id: anchor.snapshot_id.clone(),
        end_snapshot_id: snap.snapshot_id.clone(),
        start_ts: anchor.captured_at,
        end_ts: snap.captured_at,
        start_percent: anchor.used_percent,
        end_percent: snap.used_percent,
        delta_percent,
        observed_cost_usd: cost,
        observed_input_tokens: inp,
        observed_output_tokens: out,
        observed_cache_read_tokens: cr,
        observed_cache_write_tokens: cw,
        observed_event_count: event_count,
        usd_per_pct,
        tokens_per_pct,
        output_tokens_per_pct: out_per_pct,
        cache_read_ratio: cache_ratio,
        dominant_model,
        status,
        status_reason,
        user_override: overrides.get(&seg_id).copied(),
    }
}

fn classify_anomalies(segments: &mut [CalibrationSegment], config: &CalibrationConfig) {
    let candidate_ratios: Vec<f64> = segments
        .iter()
        .filter(|s| s.status == SegmentStatus::Valid)
        .filter_map(|s| s.usd_per_pct)
        .collect();

    if candidate_ratios.len() < 3 {
        return;
    }

    let med = median(&candidate_ratios);
    let abs_devs: Vec<f64> = candidate_ratios.iter().map(|v| (v - med).abs()).collect();
    let mad = median(&abs_devs);
    // Consistent estimator for std dev under normal distribution
    let robust_sigma = 1.4826 * mad;

    for seg in segments.iter_mut() {
        if seg.status != SegmentStatus::Valid {
            continue;
        }
        let Some(ratio) = seg.usd_per_pct else {
            continue;
        };

        // Check for mixed external usage (dramatically depressed $/1% with sparse local events)
        if med > 0.0 && ratio < med * config.external_low_ratio_factor {
            seg.status = SegmentStatus::ExternalUnattributed;
            seg.status_reason = format!(
                "${ratio:.2}/1% is <{:.0}% of median (${med:.2}/1%) — likely mixed with external usage",
                config.external_low_ratio_factor * 100.0
            );
            continue;
        }

        if robust_sigma > 1e-6 {
            let z = (ratio - med).abs() / robust_sigma;
            if z > config.mad_outlier_z {
                seg.status = SegmentStatus::Outlier;
                seg.status_reason = format!(
                    "Statistical outlier (${ratio:.2}/1%, MAD z={z:.2} > {:.1})",
                    config.mad_outlier_z
                );
            }
        }
    }
}

/// Aggregate calibrated statistics (weighted estimate + 90% bootstrap CI) alongside raw window total.
pub fn calibrate_window(
    account_id: &str,
    window_key: &str,
    segments: &[CalibrationSegment],
    config: &CalibrationConfig,
) -> CalibrationResult {
    let valid: Vec<&CalibrationSegment> = segments
        .iter()
        .filter(|s| s.effective_status() == SegmentStatus::Valid && s.delta_percent > 0.0)
        .collect();

    let external_delta_pct: f64 = segments
        .iter()
        .filter(|s| s.effective_status() == SegmentStatus::ExternalUnattributed)
        .map(|s| s.delta_percent.max(0.0))
        .sum();

    let outlier_delta_pct: f64 = segments
        .iter()
        .filter(|s| {
            matches!(
                s.effective_status(),
                SegmentStatus::Outlier | SegmentStatus::UserExcluded
            )
        })
        .map(|s| s.delta_percent.max(0.0))
        .sum();

    let raw_total_usd: f64 = segments
        .iter()
        .filter(|s| s.effective_status() != SegmentStatus::ResetBoundary)
        .map(|s| s.observed_cost_usd)
        .sum();

    let raw_total_delta_pct: f64 = segments
        .iter()
        .filter(|s| s.effective_status() != SegmentStatus::ResetBoundary && s.delta_percent > 0.0)
        .map(|s| s.delta_percent)
        .sum();

    let raw_usd_per_pct = if raw_total_delta_pct >= config.min_raw_window_delta_pct {
        Some(raw_total_usd / raw_total_delta_pct)
    } else {
        None
    };

    let calibrated_delta_pct: f64 = valid.iter().map(|s| s.delta_percent).sum();
    let calibrated_usd: f64 = valid.iter().map(|s| s.observed_cost_usd).sum();
    let calibrated_tokens: u64 = valid.iter().map(|s| s.total_observed_tokens()).sum();
    let calibrated_output: u64 = valid.iter().map(|s| s.observed_output_tokens).sum();

    let calibrated_usd_per_pct = if calibrated_delta_pct > 0.0 {
        Some(calibrated_usd / calibrated_delta_pct)
    } else {
        None
    };
    let calibrated_tokens_per_pct = if calibrated_delta_pct > 0.0 {
        Some(calibrated_tokens as f64 / calibrated_delta_pct)
    } else {
        None
    };
    let calibrated_output_tokens_per_pct = if calibrated_delta_pct > 0.0 {
        Some(calibrated_output as f64 / calibrated_delta_pct)
    } else {
        None
    };

    let (ci90_low, ci90_high) = bootstrap_ci90(&valid, config.bootstrap_samples);

    let total_valid_input_side: u64 = valid
        .iter()
        .map(|s| s.observed_input_tokens + s.observed_cache_read_tokens + s.observed_cache_write_tokens)
        .sum();
    let total_valid_cache_read: u64 = valid.iter().map(|s| s.observed_cache_read_tokens).sum();
    let avg_cache_read_ratio = if total_valid_input_side > 0 {
        total_valid_cache_read as f64 / total_valid_input_side as f64
    } else {
        0.0
    };

    let dominant_model = dominant_model_across(&valid);

    CalibrationResult {
        account_id: account_id.to_string(),
        window_key: window_key.to_string(),
        valid_segment_count: valid.len(),
        total_segment_count: segments.len(),
        calibrated_delta_pct,
        external_delta_pct,
        outlier_delta_pct,
        calibrated_usd_per_pct,
        ci90_low_usd_per_pct: ci90_low,
        ci90_high_usd_per_pct: ci90_high,
        calibrated_tokens_per_pct,
        calibrated_output_tokens_per_pct,
        raw_usd_per_pct,
        raw_total_usd,
        raw_total_delta_pct,
        avg_cache_read_ratio,
        dominant_model,
    }
}

/// Group segments into per-reset-cycle history (e.g. week-over-week trends).
pub fn compute_cycle_history(
    account_id: &str,
    window_key: &str,
    segments: &[CalibrationSegment],
    config: &CalibrationConfig,
) -> Vec<CycleMetric> {
    let mut by_epoch: HashMap<i64, Vec<CalibrationSegment>> = HashMap::new();
    for seg in segments {
        if seg.effective_status() == SegmentStatus::ResetBoundary {
            continue;
        }
        by_epoch.entry(seg.reset_epoch).or_default().push(seg.clone());
    }

    let mut epochs: Vec<i64> = by_epoch.keys().copied().collect();
    epochs.sort_unstable();

    let mut out = Vec::with_capacity(epochs.len());
    for epoch in epochs {
        let segs = &by_epoch[&epoch];
        let cal = calibrate_window(account_id, window_key, segs, config);
        let start_ts = segs.iter().map(|s| s.start_ts).min().unwrap_or(epoch);
        let end_ts = segs.iter().map(|s| s.end_ts).max().unwrap_or(epoch);
        let max_used_percent = segs
            .iter()
            .map(|s| s.end_percent)
            .fold(0.0_f64, f64::max);
        let total_tokens: u64 = segs.iter().map(|s| s.total_observed_tokens()).sum();

        out.push(CycleMetric {
            account_id: account_id.to_string(),
            window_key: window_key.to_string(),
            reset_epoch: epoch,
            start_ts,
            end_ts,
            max_used_percent,
            observed_local_pct: cal.calibrated_delta_pct + cal.outlier_delta_pct,
            external_unattributed_pct: cal.external_delta_pct,
            total_observed_usd: cal.raw_total_usd,
            total_observed_tokens: total_tokens,
            calibrated_usd_per_pct: cal.calibrated_usd_per_pct,
            ci90_low: cal.ci90_low_usd_per_pct,
            ci90_high: cal.ci90_high_usd_per_pct,
            raw_usd_per_pct: cal.raw_usd_per_pct,
            tokens_per_pct: cal.calibrated_tokens_per_pct,
            output_tokens_per_pct: cal.calibrated_output_tokens_per_pct,
            cache_read_ratio: cal.avg_cache_read_ratio,
            dominant_model: cal.dominant_model,
            valid_segments: cal.valid_segment_count,
        });
    }
    out
}

fn derive_reset_epoch(snap: &QuotaSnapshot) -> i64 {
    if let Some(resets) = snap.resets_at {
        // Bucket resets_at to 10-minute resolution to absorb minor clock/API jitter
        const TEN_MIN_MS: i64 = 10 * 60 * 1000;
        (resets / TEN_MIN_MS) * TEN_MIN_MS
    } else {
        // Fallback: weekly ISO bucket by captured_at
        const WEEK_MS: i64 = 7 * 24 * 3600 * 1000;
        (snap.captured_at / WEEK_MS) * WEEK_MS
    }
}

fn is_reset_boundary(
    anchor: &QuotaSnapshot,
    snap: &QuotaSnapshot,
    anchor_epoch: i64,
    snap_epoch: i64,
) -> bool {
    if snap.used_percent + 1.0 < anchor.used_percent {
        return true;
    }
    if anchor.resets_at.is_some() && snap.resets_at.is_some() {
        // Reset timestamp shifted forward by more than 1 hour
        if (snap_epoch - anchor_epoch).abs() > 3_600_000 {
            return true;
        }
    }
    false
}

fn slice_events<'a>(sorted: &'a [&'a UsageEvent], start_ts: i64, end_ts: i64) -> &'a [&'a UsageEvent] {
    let lo = sorted.partition_point(|e| e.ts <= start_ts);
    let hi = sorted.partition_point(|e| e.ts <= end_ts);
    if lo <= hi {
        &sorted[lo..hi]
    } else {
        &[]
    }
}

fn aggregate_events(events: &[&UsageEvent]) -> (f64, u64, u64, u64, u64, Option<String>) {
    let mut cost = 0.0;
    let mut inp = 0u64;
    let mut out = 0u64;
    let mut cr = 0u64;
    let mut cw = 0u64;
    let mut by_model: HashMap<&str, f64> = HashMap::new();

    for e in events {
        cost += e.cost_usd;
        inp += e.input_tokens;
        out += e.output_tokens;
        cr += e.cache_read_tokens;
        cw += e.cache_write_5m_tokens + e.cache_write_1h_tokens;
        *by_model.entry(e.model.as_str()).or_insert(0.0) += e.cost_usd.max(1e-6);
    }

    let dominant = by_model
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(m, _)| m.to_string());

    (cost, inp, out, cr, cw, dominant)
}

fn dominant_model_across(segments: &[&CalibrationSegment]) -> Option<String> {
    let mut by_model: HashMap<&str, f64> = HashMap::new();
    for s in segments {
        if let Some(m) = s.dominant_model.as_deref() {
            *by_model.entry(m).or_insert(0.0) += s.observed_cost_usd;
        }
    }
    by_model
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(m, _)| m.to_string())
}

/// Deterministic XorShift64* bootstrap for a reproducible 90% confidence interval.
fn bootstrap_ci90(valid: &[&CalibrationSegment], samples: usize) -> (Option<f64>, Option<f64>) {
    let n = valid.len();
    if n == 0 {
        return (None, None);
    }
    if n == 1 {
        let s = valid[0];
        let est = s.observed_cost_usd / s.delta_percent;
        // Single segment quantization error bound (±0.5% on start & end -> ±1.0% worst-case)
        let err_frac = (0.7 / s.delta_percent).clamp(0.08, 0.45);
        return (Some((est * (1.0 - err_frac)).max(0.0)), Some(est * (1.0 + err_frac)));
    }

    let mut state: u64 = 0xB100_D4A6_1C5E_ED42;
    let mut estimates = Vec::with_capacity(samples);
    for _ in 0..samples {
        let mut sum_usd = 0.0;
        let mut sum_pct = 0.0;
        for _ in 0..n {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            let rnd = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
            let idx = (rnd as usize) % n;
            sum_usd += valid[idx].observed_cost_usd;
            sum_pct += valid[idx].delta_percent;
        }
        if sum_pct > 0.0 {
            estimates.push(sum_usd / sum_pct);
        }
    }

    if estimates.is_empty() {
        return (None, None);
    }
    estimates.sort_by(|a, b| a.total_cmp(b));
    let lo_idx = ((estimates.len() as f64) * 0.05).floor() as usize;
    let hi_idx = (((estimates.len() as f64) * 0.95).ceil() as usize).min(estimates.len() - 1);
    (Some(estimates[lo_idx]), Some(estimates[hi_idx]))
}

pub fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let mid = v.len() / 2;
    if v.len() % 2 == 1 {
        v[mid]
    } else {
        (v[mid - 1] + v[mid]) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Agent, AttributionConfidence, PricingSnapshot, Provider, QuotaSource};

    fn mk_snap(id: &str, ts: i64, pct: f64, resets_at: i64) -> QuotaSnapshot {
        QuotaSnapshot {
            snapshot_id: id.to_string(),
            account_id: "acc_1".to_string(),
            device_id: "dev_1".to_string(),
            provider: Provider::Anthropic,
            window_key: "weekly_7d".to_string(),
            window_minutes: Some(10080),
            used_percent: pct,
            credits_balance: None,
            resets_at: Some(resets_at),
            source: QuotaSource::ApiPoll,
            captured_at: ts,
        }
    }

    fn mk_evt(id: &str, ts: i64, cost: f64, model: &str) -> UsageEvent {
        UsageEvent {
            event_id: id.to_string(),
            device_id: "dev_1".to_string(),
            account_id: "acc_1".to_string(),
            agent: Agent::Pi,
            provider: Provider::Anthropic,
            model: model.to_string(),
            session_id: "sess_1".to_string(),
            ts,
            input_tokens: 1_000,
            output_tokens: 2_000,
            cache_read_tokens: 50_000,
            cache_write_5m_tokens: 5_000,
            cache_write_1h_tokens: 0,
            reasoning_tokens: 0,
            service_tier: None,
            speed: None,
            effort: None,
            cost_usd: cost,
            pricing_snapshot: PricingSnapshot {
                matched_model: model.to_string(),
                source: "builtin".to_string(),
                input_per_mtok: 5.0,
                output_per_mtok: 25.0,
                cache_read_per_mtok: 0.5,
                cache_write_5m_per_mtok: 6.25,
                cache_write_1h_per_mtok: 10.0,
                speed_multiplier: 1.0,
            },
            attribution_confidence: AttributionConfidence::ExactHook,
        }
    }

    #[test]
    fn excludes_external_usage_from_calibrated_usd_per_pct() {
        let reset = 2_000_000_000_000;
        let snaps = vec![
            mk_snap("s0", 1000, 10.0, reset),
            mk_snap("s1", 2000, 15.0, reset), // +5% with $12.50 local -> $2.50/1%
            mk_snap("s2", 3000, 21.0, reset), // +6% with $0 local -> EXTERNAL!
            mk_snap("s3", 4000, 26.0, reset), // +5% with $12.00 local -> $2.40/1%
            mk_snap("s4", 5000, 31.0, reset), // +5% with $13.00 local -> $2.60/1%
        ];
        let events = vec![
            mk_evt("e1", 1500, 12.50, "claude-opus-5-5"),
            mk_evt("e2", 3500, 12.00, "claude-opus-5-5"),
            mk_evt("e3", 4500, 13.00, "claude-opus-5-5"),
        ];
        let cfg = CalibrationConfig::default();
        let segs = segment_window("acc_1", "weekly_7d", &snaps, &events, &HashMap::new(), &cfg);
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[1].status, SegmentStatus::ExternalUnattributed);

        let res = calibrate_window("acc_1", "weekly_7d", &segs, &cfg);
        assert_eq!(res.valid_segment_count, 3);
        assert!((res.external_delta_pct - 6.0).abs() < 1e-6);
        // Calibrated should be (12.5 + 12 + 13) / 15 = 2.50
        assert!((res.calibrated_usd_per_pct.unwrap() - 2.50).abs() < 1e-6);
        // Raw includes the 6% external -> 37.50 / 21 = 1.7857
        assert!((res.raw_usd_per_pct.unwrap() - (37.50 / 21.0)).abs() < 1e-4);
        assert!(res.ci90_low_usd_per_pct.unwrap() <= 2.50);
        assert!(res.ci90_high_usd_per_pct.unwrap() >= 2.50);
    }

    #[test]
    fn handles_reset_boundaries_cleanly() {
        let r1 = 1_700_000_000_000;
        let r2 = r1 + 7 * 24 * 3600 * 1000;
        let snaps = vec![
            mk_snap("s0", 1000, 40.0, r1),
            mk_snap("s1", 2000, 45.0, r1),
            mk_snap("s2", 3000, 2.0, r2),
            mk_snap("s3", 4000, 7.0, r2),
        ];
        let events = vec![
            mk_evt("e1", 1500, 10.0, "claude-opus-5-5"),
            mk_evt("e2", 3500, 10.5, "claude-opus-5-5"),
        ];
        let cfg = CalibrationConfig::default();
        let segs = segment_window("acc_1", "weekly_7d", &snaps, &events, &HashMap::new(), &cfg);
        let cycles = compute_cycle_history("acc_1", "weekly_7d", &segs, &cfg);
        assert_eq!(cycles.len(), 2);
        assert!((cycles[0].calibrated_usd_per_pct.unwrap() - 2.0).abs() < 1e-6);
        assert!((cycles[1].calibrated_usd_per_pct.unwrap() - 2.1).abs() < 1e-6);
    }
}
