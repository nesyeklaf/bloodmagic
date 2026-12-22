use std::collections::HashMap;
use std::path::Path;

use base64::Engine;
use bm_core::{account_fingerprint, default_monthly_price_for_tier, Account, AuthKind, Provider};
use sha2::{Digest, Sha256};

use crate::IngestPaths;

#[derive(Debug, Clone, Default)]
pub struct LocalAccountMap {
    by_key: HashMap<String, Account>,
    default_by_provider: HashMap<Provider, String>,
}

impl LocalAccountMap {
    pub fn insert(&mut self, key: impl Into<String>, account: Account, set_default: bool) {
        let id = account.account_id.clone();
        let prov = account.provider;
        self.by_key.insert(key.into(), account);
        if set_default || !self.default_by_provider.contains_key(&prov) {
            self.default_by_provider.insert(prov, id);
        }
    }

    pub fn all_accounts(&self) -> Vec<&Account> {
        let mut seen = HashMap::new();
        for acc in self.by_key.values() {
            seen.entry(acc.account_id.as_str()).or_insert(acc);
        }
        seen.into_values().collect()
    }

    pub fn resolve_for_provider(&self, provider: Provider, hint_key: Option<&str>) -> Account {
        if let Some(k) = hint_key {
            if let Some(acc) = self.by_key.get(k) {
                return acc.clone();
            }
        }
        if let Some(id) = self.default_by_provider.get(&provider) {
            if let Some(acc) = self.by_key.values().find(|a| &a.account_id == id) {
                return acc.clone();
            }
        }
        let now = chrono::Utc::now().timestamp_millis();
        Account {
            account_id: account_fingerprint(provider, AuthKind::Unknown, "local-default"),
            provider,
            auth_kind: AuthKind::Unknown,
            plan_tier: None,
            display_label: format!("{} (Local Default)", provider_title(provider)),
            monthly_price_usd: None,
            source_hint: "fallback".to_string(),
            created_at: now,
            last_seen_at: now,
        }
    }
}

/// Inspect local credential files strictly read-only to extract non-secret account identities
/// (UUIDs, org IDs, JWT `sub` / `chatgpt_account_id`, plan tier). Raw tokens are never stored.
pub fn discover_local_accounts(paths: &IngestPaths) -> LocalAccountMap {
    let mut map = LocalAccountMap::default();
    let now = chrono::Utc::now().timestamp_millis();

    // 1. Claude Code ~/.claude/.credentials.json
    if let Some(json) = read_json(&paths.claude_credentials_file) {
        if let Some(oauth) = json.get("claudeAiOauth").and_then(|v| v.as_object()) {
            let acc_uuid = oauth
                .get("accountUuid")
                .and_then(|v| v.as_str())
                .unwrap_or("claude-oauth-default");
            let org_uuid = oauth
                .get("organizationUuid")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let tier = oauth
                .get("rateLimitTier")
                .and_then(|v| v.as_str())
                .or_else(|| oauth.get("subscriptionType").and_then(|v| v.as_str()))
                .map(|s| s.to_string());

            let ext_id = if org_uuid.is_empty() {
                acc_uuid.to_string()
            } else {
                format!("{acc_uuid}:{org_uuid}")
            };
            let account_id = account_fingerprint(Provider::Anthropic, AuthKind::Subscription, &ext_id);
            let label = match tier.as_deref() {
                Some(t) if t.contains("max_20x") => "Claude Max 20x".to_string(),
                Some(t) if t.contains("max_5x") => "Claude Max 5x".to_string(),
                Some(t) if t.contains("max") => "Claude Max".to_string(),
                Some(t) if t.contains("pro") => "Claude Pro".to_string(),
                _ => "Claude Subscription".to_string(),
            };
            let price = tier.as_deref().and_then(default_monthly_price_for_tier);

            map.insert(
                "claude_code",
                Account {
                    account_id,
                    provider: Provider::Anthropic,
                    auth_kind: AuthKind::Subscription,
                    plan_tier: tier,
                    display_label: label,
                    monthly_price_usd: price,
                    source_hint: "claude_credentials".to_string(),
                    created_at: now,
                    last_seen_at: now,
                },
                true,
            );
        }
    }

    // 2. Codex CLI ~/.codex/auth.json
    if let Some(json) = read_json(&paths.codex_auth_file) {
        let auth_mode = json
            .get("auth_mode")
            .and_then(|v| v.as_str())
            .unwrap_or("chatgpt");
        let tokens = json.get("tokens").and_then(|v| v.as_object());
        let account_uuid = tokens
            .and_then(|t| t.get("account_id"))
            .and_then(|v| v.as_str());
        let jwt_plan = tokens
            .and_then(|t| t.get("id_token"))
            .and_then(|v| v.as_str())
            .and_then(extract_jwt_plan);

        if auth_mode == "chatgpt" || account_uuid.is_some() {
            let ext_id = account_uuid.unwrap_or("codex-chatgpt-default");
            let account_id = account_fingerprint(Provider::OpenAi, AuthKind::Subscription, ext_id);
            let tier = jwt_plan.clone().or_else(|| Some("codex_chatgpt".to_string()));
            let label = match tier.as_deref() {
                Some(t) if t.contains("prolite") => "Codex Pro Lite".to_string(),
                Some(t) if t.contains("pro") => "Codex Pro".to_string(),
                Some(t) if t.contains("plus") => "Codex Plus".to_string(),
                Some(t) if t.contains("team") || t.contains("business") => "Codex Business".to_string(),
                _ => "Codex Subscription".to_string(),
            };
            let price = tier.as_deref().and_then(default_monthly_price_for_tier);
            map.insert(
                "codex_cli",
                Account {
                    account_id,
                    provider: Provider::OpenAi,
                    auth_kind: AuthKind::Subscription,
                    plan_tier: tier,
                    display_label: label,
                    monthly_price_usd: price,
                    source_hint: "codex_auth".to_string(),
                    created_at: now,
                    last_seen_at: now,
                },
                true,
            );
        } else if json
            .get("OPENAI_API_KEY")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
        {
            let key_hash = hash_secret(json["OPENAI_API_KEY"].as_str().unwrap_or(""));
            let account_id = account_fingerprint(Provider::OpenAi, AuthKind::ApiKey, &key_hash);
            map.insert(
                "codex_cli_apikey",
                Account {
                    account_id,
                    provider: Provider::OpenAi,
                    auth_kind: AuthKind::ApiKey,
                    plan_tier: Some("api_payg".to_string()),
                    display_label: "OpenAI API Key".to_string(),
                    monthly_price_usd: None,
                    source_hint: "codex_auth".to_string(),
                    created_at: now,
                    last_seen_at: now,
                },
                false,
            );
        }
    }

    // 3. Pi ~/.pi/agent/auth.json
    if let Some(json) = read_json(&paths.pi_auth_file) {
        if let Some(obj) = json.as_object() {
            for (prov_key, val) in obj {
                let Some(entry) = val.as_object() else {
                    continue;
                };
                let auth_type = entry.get("type").and_then(|v| v.as_str()).unwrap_or("unknown");
                let auth_kind = AuthKind::from_str_loose(auth_type);
                let provider = Provider::from_str_loose(prov_key);

                if provider == Provider::OpenAi && auth_kind == AuthKind::Subscription {
                    if let Some(acc_id) = entry.get("accountId").and_then(|v| v.as_str()) {
                        // Uses the exact same account_id seed as ~/.codex/auth.json -> automatic merge!
                        let account_id =
                            account_fingerprint(Provider::OpenAi, AuthKind::Subscription, acc_id);
                        let existing_tier = map
                            .by_key
                            .values()
                            .find(|a| a.account_id == account_id)
                            .and_then(|a| a.plan_tier.clone());
                        let existing_label = map
                            .by_key
                            .values()
                            .find(|a| a.account_id == account_id)
                            .map(|a| a.display_label.clone())
                            .unwrap_or_else(|| "Codex Subscription (Pi)".to_string());
                        let price = existing_tier
                            .as_deref()
                            .and_then(default_monthly_price_for_tier);
                        map.insert(
                            format!("pi:{prov_key}"),
                            Account {
                                account_id,
                                provider: Provider::OpenAi,
                                auth_kind: AuthKind::Subscription,
                                plan_tier: existing_tier,
                                display_label: existing_label,
                                monthly_price_usd: price,
                                source_hint: "pi_auth".to_string(),
                                created_at: now,
                                last_seen_at: now,
                            },
                            false,
                        );
                    }
                } else if provider == Provider::Anthropic && auth_kind == AuthKind::Subscription {
                    // If Claude Code OAuth exists locally, link to it by default unless Pi has a distinct accountId
                    let existing_claude = map.by_key.get("claude_code").cloned();
                    if let Some(claude_acc) = existing_claude {
                        map.insert(format!("pi:{prov_key}"), claude_acc, false);
                    } else {
                        let seed = entry
                            .get("accountId")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| {
                                hash_secret(
                                    entry.get("refresh").and_then(|v| v.as_str()).unwrap_or("pi-anthropic"),
                                )
                            });
                        let account_id =
                            account_fingerprint(Provider::Anthropic, AuthKind::Subscription, &seed);
                        map.insert(
                            format!("pi:{prov_key}"),
                            Account {
                                account_id,
                                provider: Provider::Anthropic,
                                auth_kind: AuthKind::Subscription,
                                plan_tier: None,
                                display_label: "Claude Subscription (Pi)".to_string(),
                                monthly_price_usd: None,
                                source_hint: "pi_auth".to_string(),
                                created_at: now,
                                last_seen_at: now,
                            },
                            true,
                        );
                    }
                } else if provider == Provider::Google {
                    let seed = entry
                        .get("projectId")
                        .or_else(|| entry.get("accountId"))
                        .or_else(|| entry.get("email"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            hash_secret(
                                entry
                                    .get("refresh")
                                    .or_else(|| entry.get("key"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(prov_key),
                            )
                        });
                    let account_id = account_fingerprint(Provider::Google, auth_kind, &seed);
                    let label = if prov_key.contains("antigravity") {
                        "Google Antigravity".to_string()
                    } else if auth_kind == AuthKind::ApiKey {
                        "Google Gemini API Key".to_string()
                    } else {
                        "Google Gemini Subscription".to_string()
                    };
                    map.insert(
                        format!("pi:{prov_key}"),
                        Account {
                            account_id,
                            provider: Provider::Google,
                            auth_kind,
                            plan_tier: Some(prov_key.clone()),
                            display_label: label,
                            monthly_price_usd: default_monthly_price_for_tier(prov_key),
                            source_hint: "pi_auth".to_string(),
                            created_at: now,
                            last_seen_at: now,
                        },
                        auth_kind == AuthKind::Subscription,
                    );
                } else if auth_kind == AuthKind::ApiKey {
                    let seed = hash_secret(
                        entry
                            .get("key")
                            .or_else(|| entry.get("apiKey"))
                            .and_then(|v| v.as_str())
                            .unwrap_or(prov_key),
                    );
                    let account_id = account_fingerprint(provider, AuthKind::ApiKey, &seed);
                    map.insert(
                        format!("pi:{prov_key}"),
                        Account {
                            account_id,
                            provider,
                            auth_kind: AuthKind::ApiKey,
                            plan_tier: Some("api_payg".to_string()),
                            display_label: format!("{} API Key ({})", provider_title(provider), prov_key),
                            monthly_price_usd: None,
                            source_hint: "pi_auth".to_string(),
                            created_at: now,
                            last_seen_at: now,
                        },
                        false,
                    );
                }
            }
        }
    }

    // 4. Google Gemini / Antigravity (~/.gemini/oauth_creds.json or antigravity-cli/cache/default_project_id.txt)
    let gemini_oauth = paths.gemini_dir.join("oauth_creds.json");
    let ag_project = paths
        .gemini_dir
        .join("antigravity-cli")
        .join("cache")
        .join("default_project_id.txt");

    if let Some(json) = read_json(&gemini_oauth) {
        let seed = json
            .get("id_token")
            .and_then(|v| v.as_str())
            .and_then(extract_jwt_sub)
            .unwrap_or_else(|| {
                hash_secret(
                    json.get("refresh_token")
                        .and_then(|v| v.as_str())
                        .unwrap_or("gemini-oauth"),
                )
            });
        let account_id = account_fingerprint(Provider::Google, AuthKind::Subscription, &seed);
        map.insert(
            "gemini_cli",
            Account {
                account_id,
                provider: Provider::Google,
                auth_kind: AuthKind::Subscription,
                plan_tier: Some("google_ai_pro".to_string()),
                display_label: "Google Gemini CLI".to_string(),
                monthly_price_usd: Some(19.99),
                source_hint: "gemini_oauth".to_string(),
                created_at: now,
                last_seen_at: now,
            },
            true,
        );
    } else if let Ok(project_id) = std::fs::read_to_string(&ag_project) {
        let trimmed = project_id.trim();
        if !trimmed.is_empty() {
            let account_id =
                account_fingerprint(Provider::Google, AuthKind::Subscription, trimmed);
            map.insert(
                "antigravity_cli",
                Account {
                    account_id,
                    provider: Provider::Google,
                    auth_kind: AuthKind::Subscription,
                    plan_tier: Some("antigravity".to_string()),
                    display_label: "Google Antigravity".to_string(),
                    monthly_price_usd: Some(19.99),
                    source_hint: "antigravity_cache".to_string(),
                    created_at: now,
                    last_seen_at: now,
                },
                true,
            );
        }
    }

    map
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

fn extract_jwt_payload(jwt: &str) -> Option<serde_json::Value> {
    let part = jwt.split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(part)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(part))
        .ok()?;
    serde_json::from_slice(&decoded).ok()
}

fn extract_jwt_plan(jwt: &str) -> Option<String> {
    let payload = extract_jwt_payload(jwt)?;
    payload
        .get("https://api.openai.com/auth")
        .and_then(|v| v.get("chatgpt_plan_type"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn extract_jwt_sub(jwt: &str) -> Option<String> {
    let payload = extract_jwt_payload(jwt)?;
    payload
        .get("sub")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn provider_title(p: Provider) -> &'static str {
    match p {
        Provider::Anthropic => "Anthropic",
        Provider::OpenAi => "OpenAI",
        Provider::Google => "Google",
        Provider::Other => "Other",
    }
}
