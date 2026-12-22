use serde::{Deserialize, Serialize};

use crate::calibration::CycleMetric;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NerfSeverity {
    Normal,
    Watch,
    NerfDetected,
    BuffDetected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NerfConfig {
    /// Minimum calibrated % consumed in the latest cycle before issuing a nerf verdict.
    pub min_current_calibrated_pct: f64,
    /// Number of prior cycles to include in the rolling baseline.
    pub baseline_cycles: usize,
    /// Relative drop (e.g. 0.15 = -15%) required to trigger NerfDetected when CIs don't overlap.
    pub nerf_drop_threshold: f64,
    /// Relative drop (e.g. 0.12 = -12%) required for Watch status.
    pub watch_drop_threshold: f64,
}

impl Default for NerfConfig {
    fn default() -> Self {
        Self {
            min_current_calibrated_pct: 10.0,
            baseline_cycles: 4,
            nerf_drop_threshold: 0.15,
            watch_drop_threshold: 0.12,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NerfAlert {
    pub account_id: String,
    pub window_key: String,
    pub severity: NerfSeverity,
    pub current_usd_per_pct: f64,
    pub baseline_usd_per_pct: f64,
    pub change_pct: f64,
    pub ci_separated: bool,
    pub mix_shift_note: Option<String>,
    pub summary: String,
}

/// Evaluate whether the latest cycle shows a statistically meaningful drop in `$/1%`
/// relative to prior cycles, while surfacing model-mix / cache-ratio shifts as confounders.
pub fn detect_nerf(
    account_id: &str,
    window_key: &str,
    cycles: &[CycleMetric],
    config: &NerfConfig,
) -> Option<NerfAlert> {
    let calibrated_cycles: Vec<&CycleMetric> = cycles
        .iter()
        .filter(|c| c.calibrated_usd_per_pct.is_some())
        .collect();

    if calibrated_cycles.len() < 2 {
        return None;
    }

    let current = *calibrated_cycles.last()?;
    if current.observed_local_pct < config.min_current_calibrated_pct {
        return None;
    }
    let current_val = current.calibrated_usd_per_pct?;

    let prior_slice = &calibrated_cycles[..calibrated_cycles.len() - 1];
    let baseline_window = if prior_slice.len() > config.baseline_cycles {
        &prior_slice[prior_slice.len() - config.baseline_cycles..]
    } else {
        prior_slice
    };

    let mut base_weight = 0.0;
    let mut base_weighted_val = 0.0;
    let mut base_ci_low_weighted = 0.0;
    let mut base_ci_high_weighted = 0.0;
    let mut base_cache_weighted = 0.0;

    for c in baseline_window {
        let w = c.observed_local_pct.max(1.0);
        let val = c.calibrated_usd_per_pct.unwrap_or(0.0);
        base_weight += w;
        base_weighted_val += val * w;
        base_ci_low_weighted += c.ci90_low.unwrap_or(val) * w;
        base_ci_high_weighted += c.ci90_high.unwrap_or(val) * w;
        base_cache_weighted += c.cache_read_ratio * w;
    }

    if base_weight <= 0.0 || base_weighted_val <= 0.0 {
        return None;
    }

    let baseline_val = base_weighted_val / base_weight;
    let baseline_ci_low = base_ci_low_weighted / base_weight;
    let baseline_ci_high = base_ci_high_weighted / base_weight;
    let baseline_cache = base_cache_weighted / base_weight;

    let rel_change = (current_val - baseline_val) / baseline_val; // negative means drop
    let current_ci_high = current.ci90_high.unwrap_or(current_val);
    let current_ci_low = current.ci90_low.unwrap_or(current_val);

    let ci_below = current_ci_high < baseline_ci_low;
    let ci_above = current_ci_low > baseline_ci_high;

    // Check potential confounders (model mix & cache ratio shift)
    let mut notes = Vec::new();
    let cache_diff = (current.cache_read_ratio - baseline_cache).abs();
    if cache_diff >= 0.15 {
        notes.push(format!(
            "Cache-read ratio shifted ({:.0}% -> {:.0}%)",
            baseline_cache * 100.0,
            current.cache_read_ratio * 100.0
        ));
    }
    let prior_dom = baseline_window
        .last()
        .and_then(|c| c.dominant_model.as_deref());
    if let (Some(prev), Some(curr)) = (prior_dom, current.dominant_model.as_deref()) {
        if prev != curr {
            notes.push(format!("Dominant model changed ({prev} -> {curr})"));
        }
    }
    let mix_shift_note = if notes.is_empty() {
        None
    } else {
        Some(notes.join("; "))
    };

    let (severity, summary) = if rel_change <= -config.nerf_drop_threshold && ci_below {
        (
            NerfSeverity::NerfDetected,
            format!(
                "Quota value dropped {:.1}% (${baseline_val:.2} -> ${current_val:.2} per 1%, 90% CIs do not overlap)",
                rel_change.abs() * 100.0
            ),
        )
    } else if rel_change <= -config.watch_drop_threshold {
        (
            NerfSeverity::Watch,
            format!(
                "Potential quota drift: -{:.1}% vs baseline (${baseline_val:.2} -> ${current_val:.2}/1%)",
                rel_change.abs() * 100.0
            ),
        )
    } else if rel_change >= config.nerf_drop_threshold && ci_above {
        (
            NerfSeverity::BuffDetected,
            format!(
                "Quota value increased +{:.1}% (${baseline_val:.2} -> ${current_val:.2}/1%)",
                rel_change * 100.0
            ),
        )
    } else {
        (
            NerfSeverity::Normal,
            format!(
                "Stable vs baseline ({:+.1}%, ${current_val:.2}/1% vs ${baseline_val:.2}/1%)",
                rel_change * 100.0
            ),
        )
    };

    Some(NerfAlert {
        account_id: account_id.to_string(),
        window_key: window_key.to_string(),
        severity,
        current_usd_per_pct: current_val,
        baseline_usd_per_pct: baseline_val,
        change_pct: rel_change * 100.0,
        ci_separated: ci_below || ci_above,
        mix_shift_note,
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_cycle(epoch: i64, val: f64, lo: f64, hi: f64, pct: f64) -> CycleMetric {
        CycleMetric {
            account_id: "acc_1".to_string(),
            window_key: "weekly_7d".to_string(),
            reset_epoch: epoch,
            start_ts: epoch,
            end_ts: epoch + 1000,
            max_used_percent: pct,
            observed_local_pct: pct,
            external_unattributed_pct: 0.0,
            total_observed_usd: val * pct,
            total_observed_tokens: 1_000_000,
            calibrated_usd_per_pct: Some(val),
            ci90_low: Some(lo),
            ci90_high: Some(hi),
            raw_usd_per_pct: Some(val),
            tokens_per_pct: Some(50_000.0),
            output_tokens_per_pct: Some(5_000.0),
            cache_read_ratio: 0.80,
            dominant_model: Some("claude-opus-5-5".to_string()),
            valid_segments: 5,
        }
    }

    #[test]
    fn flags_statistically_significant_nerf() {
        let cycles = vec![
            mk_cycle(1, 3.00, 2.80, 3.20, 40.0),
            mk_cycle(2, 2.95, 2.75, 3.15, 45.0),
            mk_cycle(3, 2.10, 1.95, 2.25, 30.0),
        ];
        let alert = detect_nerf("acc_1", "weekly_7d", &cycles, &NerfConfig::default()).unwrap();
        assert_eq!(alert.severity, NerfSeverity::NerfDetected);
        assert!(alert.ci_separated);
        assert!(alert.change_pct < -25.0);
    }
}
