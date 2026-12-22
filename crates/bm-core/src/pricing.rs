use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::model::PricingSnapshot;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct TokenCounts {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub reasoning: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PricingRates {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_read_per_mtok: f64,
    pub cache_write_5m_per_mtok: f64,
    pub cache_write_1h_per_mtok: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPricing {
    pub model_id: String,
    pub provider: String,
    pub rates: PricingRates,
    pub source: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct PricingCatalog {
    entries: HashMap<String, ModelPricing>,
    overrides: HashMap<String, ModelPricing>,
}

impl PricingCatalog {
    pub fn builtin() -> Self {
        let mut catalog = Self::default();
        let curated: &[(&str, &str, f64, f64, f64, f64, f64)] = &[
            // Anthropic Claude family ($ per 1M tokens: in, out, cache_read, cache_w5m, cache_w1h)
            ("claude-opus-5-5", "anthropic", 5.0, 25.0, 0.50, 6.25, 10.0),
            ("claude-opus-5", "anthropic", 5.0, 25.0, 0.50, 6.25, 10.0),
            ("claude-opus-4-6", "anthropic", 5.0, 25.0, 0.50, 6.25, 10.0),
            ("claude-opus-4-5", "anthropic", 5.0, 25.0, 0.50, 6.25, 10.0),
            ("claude-opus-4-1", "anthropic", 15.0, 75.0, 1.50, 18.75, 30.0),
            ("claude-opus-4", "anthropic", 15.0, 75.0, 1.50, 18.75, 30.0),
            ("claude-sonnet-5", "anthropic", 3.0, 15.0, 0.30, 3.75, 6.0),
            ("claude-sonnet-4-6", "anthropic", 3.0, 15.0, 0.30, 3.75, 6.0),
            ("claude-sonnet-4-5", "anthropic", 3.0, 15.0, 0.30, 3.75, 6.0),
            ("claude-sonnet-4", "anthropic", 3.0, 15.0, 0.30, 3.75, 6.0),
            ("claude-3-7-sonnet", "anthropic", 3.0, 15.0, 0.30, 3.75, 6.0),
            ("claude-3-5-sonnet", "anthropic", 3.0, 15.0, 0.30, 3.75, 6.0),
            ("claude-haiku-4-5", "anthropic", 1.0, 5.0, 0.10, 1.25, 2.0),
            ("claude-3-5-haiku", "anthropic", 0.80, 4.0, 0.08, 1.0, 1.6),
            // OpenAI / Codex family
            ("gpt-5.4", "openai", 2.50, 15.0, 0.25, 2.50, 2.50),
            ("gpt-5.4-mini", "openai", 0.75, 4.50, 0.075, 0.75, 0.75),
            ("gpt-5.4-nano", "openai", 0.20, 1.25, 0.02, 0.20, 0.20),
            ("gpt-5.3-codex", "openai", 1.75, 14.0, 0.175, 1.75, 1.75),
            ("gpt-5.3-codex-spark", "openai", 1.75, 14.0, 0.175, 1.75, 1.75),
            ("gpt-5.2-codex", "openai", 1.75, 14.0, 0.175, 1.75, 1.75),
            ("gpt-5.2", "openai", 1.75, 14.0, 0.175, 1.75, 1.75),
            ("gpt-5.1-codex", "openai", 1.25, 10.0, 0.125, 1.25, 1.25),
            ("gpt-5.1-codex-mini", "openai", 0.25, 2.0, 0.025, 0.25, 0.25),
            ("gpt-5.1", "openai", 1.25, 10.0, 0.125, 1.25, 1.25),
            ("gpt-5-codex", "openai", 1.25, 10.0, 0.125, 1.25, 1.25),
            ("gpt-5", "openai", 1.25, 10.0, 0.125, 1.25, 1.25),
            ("gpt-5-mini", "openai", 0.25, 2.0, 0.025, 0.25, 0.25),
            ("gpt-5-nano", "openai", 0.05, 0.40, 0.005, 0.05, 0.05),
            ("gpt-4.1", "openai", 2.0, 8.0, 0.50, 2.0, 2.0),
            ("gpt-4.1-mini", "openai", 0.40, 1.60, 0.10, 0.40, 0.40),
            ("gpt-4o", "openai", 2.50, 10.0, 1.25, 2.50, 2.50),
            ("o3", "openai", 2.0, 8.0, 0.50, 2.0, 2.0),
            ("o3-pro", "openai", 20.0, 80.0, 20.0, 20.0, 20.0),
            ("o4-mini", "openai", 1.10, 4.40, 0.275, 1.10, 1.10),
            // Google Gemini / Antigravity family
            ("gemini-3.5-pro", "google", 2.0, 12.0, 0.20, 2.0, 2.0),
            ("gemini-3-pro", "google", 2.0, 12.0, 0.20, 2.0, 2.0),
            ("gemini-3-flash", "google", 0.50, 3.0, 0.05, 0.50, 0.50),
            ("gemini-2.5-pro", "google", 1.25, 10.0, 0.125, 1.25, 1.25),
            ("gemini-2.5-flash", "google", 0.30, 2.50, 0.03, 0.30, 0.30),
            ("gemini-2.5-flash-lite", "google", 0.10, 0.40, 0.01, 0.10, 0.10),
            ("gemini-2.0-flash", "google", 0.10, 0.40, 0.025, 0.10, 0.10),
            ("gemini-4-neon", "google", 2.0, 12.0, 0.20, 2.0, 2.0),
            ("gemini-4-carbon", "google", 1.25, 10.0, 0.125, 1.25, 1.25),
            ("gemini-4-helium", "google", 0.50, 3.0, 0.05, 0.50, 0.50),
            ("gemini-4-hydrogen", "google", 0.25, 1.50, 0.025, 0.25, 0.25),
        ];

        for (model, provider, inp, out, cr, cw5, cw1) in curated {
            catalog.entries.insert(
                normalize_model_key(model),
                ModelPricing {
                    model_id: (*model).to_string(),
                    provider: (*provider).to_string(),
                    rates: PricingRates {
                        input_per_mtok: *inp,
                        output_per_mtok: *out,
                        cache_read_per_mtok: *cr,
                        cache_write_5m_per_mtok: *cw5,
                        cache_write_1h_per_mtok: *cw1,
                    },
                    source: "builtin".to_string(),
                    updated_at: 0,
                },
            );
        }
        catalog
    }

    pub fn upsert_catalog_entry(&mut self, entry: ModelPricing) {
        self.entries.insert(normalize_model_key(&entry.model_id), entry);
    }

    pub fn set_override(&mut self, entry: ModelPricing) {
        self.overrides.insert(normalize_model_key(&entry.model_id), entry);
    }

    pub fn remove_override(&mut self, model_id: &str) {
        self.overrides.remove(&normalize_model_key(model_id));
    }

    pub fn all_entries(&self) -> Vec<ModelPricing> {
        let mut merged = self.entries.clone();
        for (k, v) in &self.overrides {
            merged.insert(k.clone(), v.clone());
        }
        let mut list: Vec<ModelPricing> = merged.into_values().collect();
        list.sort_by(|a, b| a.provider.cmp(&b.provider).then(a.model_id.cmp(&b.model_id)));
        list
    }

    /// Merge entries from LiteLLM's `model_prices_and_context_window.json` format.
    pub fn merge_litellm_json(&mut self, json: &serde_json::Value, updated_at: i64) -> usize {
        let Some(map) = json.as_object() else {
            return 0;
        };
        let mut count = 0usize;
        for (raw_key, val) in map {
            let Some(obj) = val.as_object() else {
                continue;
            };
            let Some(in_per_tok) = obj.get("input_cost_per_token").and_then(|v| v.as_f64()) else {
                continue;
            };
            let Some(out_per_tok) = obj.get("output_cost_per_token").and_then(|v| v.as_f64()) else {
                continue;
            };
            if in_per_tok <= 0.0 && out_per_tok <= 0.0 {
                continue;
            }
            let provider_str = obj
                .get("litellm_provider")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let norm_provider = if provider_str.contains("anthropic") || raw_key.contains("claude") {
                "anthropic"
            } else if provider_str.contains("openai")
                || raw_key.contains("gpt-")
                || raw_key.starts_with("o1")
                || raw_key.starts_with("o3")
                || raw_key.starts_with("o4")
            {
                "openai"
            } else if provider_str.contains("gemini")
                || provider_str.contains("vertex")
                || raw_key.contains("gemini")
            {
                "google"
            } else {
                continue;
            };

            let clean_id = raw_key
                .rsplit('/')
                .next()
                .unwrap_or(raw_key)
                .to_string();
            let in_m = in_per_tok * 1_000_000.0;
            let out_m = out_per_tok * 1_000_000.0;
            let cr_m = obj
                .get("cache_read_input_token_cost")
                .and_then(|v| v.as_f64())
                .map(|v| v * 1_000_000.0)
                .unwrap_or(in_m * 0.1);
            let cw5_m = obj
                .get("cache_creation_input_token_cost")
                .and_then(|v| v.as_f64())
                .map(|v| v * 1_000_000.0)
                .unwrap_or(if norm_provider == "anthropic" {
                    in_m * 1.25
                } else {
                    in_m
                });
            let cw1_m = obj
                .get("cache_creation_input_token_cost_above_1hr")
                .and_then(|v| v.as_f64())
                .map(|v| v * 1_000_000.0)
                .unwrap_or(if norm_provider == "anthropic" {
                    in_m * 2.0
                } else {
                    cw5_m
                });

            let key = normalize_model_key(&clean_id);
            self.entries.insert(
                key,
                ModelPricing {
                    model_id: clean_id,
                    provider: norm_provider.to_string(),
                    rates: PricingRates {
                        input_per_mtok: in_m,
                        output_per_mtok: out_m,
                        cache_read_per_mtok: cr_m,
                        cache_write_5m_per_mtok: cw5_m,
                        cache_write_1h_per_mtok: cw1_m,
                    },
                    source: "litellm".to_string(),
                    updated_at,
                },
            );
            count += 1;
        }
        count
    }

    /// Merge entries from Pi's local `~/.pi/agent/models-store.json` (`{ provider: { models: [{ id, provider, cost: { input, output, cacheRead, cacheWrite } }] } }`).
    pub fn merge_pi_models_store_json(&mut self, json: &serde_json::Value, updated_at: i64) -> usize {
        let Some(root) = json.as_object() else {
            return 0;
        };
        let mut count = 0usize;
        for (prov_key, group) in root {
            let Some(models) = group.get("models").and_then(|v| v.as_array()) else {
                continue;
            };
            let norm_provider = if prov_key.contains("anthropic") || prov_key.contains("claude") {
                "anthropic"
            } else if prov_key.contains("openai") || prov_key.contains("codex") {
                "openai"
            } else if prov_key.contains("google") || prov_key.contains("gemini") || prov_key.contains("antigravity") {
                "google"
            } else {
                prov_key.as_str()
            };
            for m in models {
                let Some(id) = m.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let Some(cost) = m.get("cost").and_then(|v| v.as_object()) else {
                    continue;
                };
                let inp = cost.get("input").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let out = cost.get("output").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if inp <= 0.0 && out <= 0.0 {
                    continue;
                }
                let cr = cost
                    .get("cacheRead")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(inp * 0.1);
                let cw5 = cost
                    .get("cacheWrite")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(if norm_provider == "anthropic" { inp * 1.25 } else { inp });
                let cw1 = cost
                    .get("cacheWrite1h")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(if norm_provider == "anthropic" { inp * 2.0 } else { cw5 });

                self.entries.insert(
                    normalize_model_key(id),
                    ModelPricing {
                        model_id: id.to_string(),
                        provider: norm_provider.to_string(),
                        rates: PricingRates {
                            input_per_mtok: inp,
                            output_per_mtok: out,
                            cache_read_per_mtok: cr,
                            cache_write_5m_per_mtok: cw5,
                            cache_write_1h_per_mtok: cw1,
                        },
                        source: "pi_models_store".to_string(),
                        updated_at,
                    },
                );
                count += 1;
            }
        }
        count
    }

    pub fn resolve(&self, raw_model: &str) -> Option<&ModelPricing> {
        let key = normalize_model_key(raw_model);

        if let Some(ov) = self.overrides.get(&key) {
            return Some(ov);
        }
        if let Some(exact) = self.entries.get(&key) {
            return Some(exact);
        }

        // Strip trailing date stamp like -20251001 or -2026-04-12
        let stripped = strip_date_suffix(&key);
        if let Some(ov) = self.overrides.get(&stripped) {
            return Some(ov);
        }
        if let Some(hit) = self.entries.get(&stripped) {
            return Some(hit);
        }

        // Longest prefix match in overrides first, then entries
        let best_override = self
            .overrides
            .iter()
            .filter(|(k, _)| stripped.starts_with(k.as_str()) || key.starts_with(k.as_str()))
            .max_by_key(|(k, _)| k.len())
            .map(|(_, v)| v);
        if best_override.is_some() {
            return best_override;
        }

        self.entries
            .iter()
            .filter(|(k, _)| stripped.starts_with(k.as_str()) || key.starts_with(k.as_str()))
            .max_by_key(|(k, _)| k.len())
            .map(|(_, v)| v)
    }

    /// Compute API-equivalent USD cost and return a frozen `PricingSnapshot`.
    pub fn compute_cost(
        &self,
        raw_model: &str,
        tokens: TokenCounts,
        speed: Option<&str>,
    ) -> (f64, PricingSnapshot) {
        let speed_mult = match speed.map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("fast") | Some("priority") => 2.0,
            _ => 1.0,
        };

        if let Some(pricing) = self.resolve(raw_model) {
            let r = &pricing.rates;
            let cost = ((tokens.input as f64 * r.input_per_mtok)
                + (tokens.output as f64 * r.output_per_mtok)
                + (tokens.cache_read as f64 * r.cache_read_per_mtok)
                + (tokens.cache_write_5m as f64 * r.cache_write_5m_per_mtok)
                + (tokens.cache_write_1h as f64 * r.cache_write_1h_per_mtok))
                / 1_000_000.0
                * speed_mult;

            let snap = PricingSnapshot {
                matched_model: pricing.model_id.clone(),
                source: pricing.source.clone(),
                input_per_mtok: r.input_per_mtok,
                output_per_mtok: r.output_per_mtok,
                cache_read_per_mtok: r.cache_read_per_mtok,
                cache_write_5m_per_mtok: r.cache_write_5m_per_mtok,
                cache_write_1h_per_mtok: r.cache_write_1h_per_mtok,
                speed_multiplier: speed_mult,
            };
            (cost, snap)
        } else {
            let snap = PricingSnapshot {
                matched_model: "unpriced".to_string(),
                source: "unknown".to_string(),
                input_per_mtok: 0.0,
                output_per_mtok: 0.0,
                cache_read_per_mtok: 0.0,
                cache_write_5m_per_mtok: 0.0,
                cache_write_1h_per_mtok: 0.0,
                speed_multiplier: speed_mult,
            };
            (0.0, snap)
        }
    }
}

pub fn normalize_model_key(raw: &str) -> String {
    let base = raw.trim().to_ascii_lowercase();
    let after_slash = base.rsplit('/').next().unwrap_or(&base);
    // Normalize dots vs hyphens only lightly so claude-4.5-sonnet -> claude-4-5-sonnet if claude
    if after_slash.starts_with("claude-") {
        after_slash.replace('.', "-")
    } else {
        after_slash.to_string()
    }
}

fn strip_date_suffix(s: &str) -> String {
    // Handles `-20251001` or `-2026-04-12` or `-latest` or `-preview`
    let trimmed = s
        .trim_end_matches("-latest")
        .trim_end_matches("-preview");
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() >= 2 {
        let last = parts[parts.len() - 1];
        if last.len() == 8 && last.chars().all(|c| c.is_ascii_digit()) {
            return parts[..parts.len() - 1].join("-");
        }
    }
    if parts.len() >= 4 {
        let n = parts.len();
        if parts[n - 3].len() == 4
            && parts[n - 2].len() == 2
            && parts[n - 1].len() == 2
            && parts[n - 3].chars().all(|c| c.is_ascii_digit())
            && parts[n - 2].chars().all(|c| c.is_ascii_digit())
            && parts[n - 1].chars().all(|c| c.is_ascii_digit())
        {
            return parts[..n - 3].join("-");
        }
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_dated_claude_and_computes_cache_tiers() {
        let catalog = PricingCatalog::builtin();
        let (cost, snap) = catalog.compute_cost(
            "claude-opus-5-5-20260901",
            TokenCounts {
                input: 1_000,
                output: 2_000,
                cache_read: 100_000,
                cache_write_5m: 10_000,
                cache_write_1h: 10_000,
                reasoning: 0,
            },
            None,
        );
        assert_eq!(snap.matched_model, "claude-opus-5-5");
        // 1k*5 + 2k*25 + 100k*0.5 + 10k*6.25 + 10k*10 = (5000 + 50000 + 50000 + 62500 + 100000)/1e6 = 0.2675
        assert!((cost - 0.2675).abs() < 1e-9);
    }

    #[test]
    fn respects_user_overrides() {
        let mut catalog = PricingCatalog::builtin();
        catalog.set_override(ModelPricing {
            model_id: "gpt-5.4".to_string(),
            provider: "openai".to_string(),
            rates: PricingRates {
                input_per_mtok: 10.0,
                output_per_mtok: 40.0,
                cache_read_per_mtok: 1.0,
                cache_write_5m_per_mtok: 10.0,
                cache_write_1h_per_mtok: 10.0,
            },
            source: "override".to_string(),
            updated_at: 123,
        });
        let (cost, snap) = catalog.compute_cost(
            "openai/gpt-5.4",
            TokenCounts {
                input: 1_000_000,
                output: 0,
                ..Default::default()
            },
            None,
        );
        assert_eq!(snap.source, "override");
        assert!((cost - 10.0).abs() < 1e-9);
    }
}
