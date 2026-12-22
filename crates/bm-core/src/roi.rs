use serde::{Deserialize, Serialize};

use crate::model::{Account, UsageEvent};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountRoi {
    pub account_id: String,
    pub display_label: String,
    pub monthly_price_usd: Option<f64>,
    pub period_days: f64,
    pub observed_api_value_usd: f64,
    pub projected_30d_api_value_usd: f64,
    pub roi_multiplier: Option<f64>,
    pub projected_roi_multiplier: Option<f64>,
    pub break_even_progress_pct: Option<f64>,
    pub event_count: u64,
    pub total_tokens: u64,
}

pub fn compute_roi(account: &Account, events: &[UsageEvent], period_days: f64) -> AccountRoi {
    let mut value = 0.0;
    let mut tokens = 0u64;
    let mut count = 0u64;

    for e in events {
        if e.account_id == account.account_id {
            value += e.cost_usd;
            tokens += e.total_tokens();
            count += 1;
        }
    }

    let safe_days = period_days.max(1.0);
    let projected_30d = (value / safe_days) * 30.0;

    let (roi_multiplier, projected_roi_multiplier, break_even_progress_pct) =
        match account.monthly_price_usd {
            Some(price) if price > 0.0 => (
                Some(value / price),
                Some(projected_30d / price),
                Some(((value / price) * 100.0).min(9999.0)),
            ),
            _ => (None, None, None),
        };

    AccountRoi {
        account_id: account.account_id.clone(),
        display_label: account.display_label.clone(),
        monthly_price_usd: account.monthly_price_usd,
        period_days: safe_days,
        observed_api_value_usd: value,
        projected_30d_api_value_usd: projected_30d,
        roi_multiplier,
        projected_roi_multiplier,
        break_even_progress_pct,
        event_count: count,
        total_tokens: tokens,
    }
}
