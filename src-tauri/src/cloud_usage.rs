use crate::domain::{
    CloudModelUsageStats, CloudUsageBucket, CloudUsagePricing, CloudUsageSummary,
};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const USD_TO_CNY: f64 = 7.25;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedBucket {
    #[serde(default)]
    requests: u64,
    #[serde(default)]
    estimated_requests: u64,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedModelStats {
    provider: String,
    model: String,
    #[serde(default)]
    requests: u64,
    #[serde(default)]
    estimated_requests: u64,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedCloudUsageStore {
    #[serde(default)]
    today_date: String,
    #[serde(default)]
    today: PersistedBucket,
    #[serde(default)]
    total: PersistedBucket,
    #[serde(default)]
    by_model: BTreeMap<String, PersistedModelStats>,
    #[serde(default)]
    custom_input_per_m: Option<f64>,
    #[serde(default)]
    custom_output_per_m: Option<f64>,
    #[serde(default = "default_currency")]
    custom_currency: String,
}

fn default_currency() -> String {
    "CNY".to_string()
}

struct CloudUsageInner {
    path: Option<PathBuf>,
    data: PersistedCloudUsageStore,
}

static USAGE_STORE: OnceLock<Mutex<CloudUsageInner>> = OnceLock::new();

fn store_mutex() -> &'static Mutex<CloudUsageInner> {
    USAGE_STORE.get_or_init(|| {
        Mutex::new(CloudUsageInner {
            path: None,
            data: PersistedCloudUsageStore {
                today_date: today_date_str(),
                custom_currency: default_currency(),
                ..Default::default()
            },
        })
    })
}

fn today_date_str() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn init_cloud_usage_store(data_dir: PathBuf) {
    let path = data_dir.join("cloud_usage.json");
    let loaded = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<PersistedCloudUsageStore>(&s).ok())
        .unwrap_or_else(|| PersistedCloudUsageStore {
            today_date: today_date_str(),
            custom_currency: default_currency(),
            ..Default::default()
        });

    if let Ok(mut guard) = store_mutex().lock() {
        guard.path = Some(path);
        guard.data = loaded;
        rollover_day_if_needed(&mut guard.data);
    }
}

fn rollover_day_if_needed(data: &mut PersistedCloudUsageStore) -> bool {
    let today = today_date_str();
    if data.today_date != today {
        data.today_date = today;
        data.today = PersistedBucket::default();
        return true;
    }
    false
}

fn save_locked(inner: &CloudUsageInner) {
    let Some(ref path) = inner.path else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&inner.data) {
        let _ = fs::write(path, json);
    }
}

/// Estimates token count heuristically when a third-party proxy omits `usage`.
/// CJK characters average ~1.4 tokens/char while ASCII/whitespace average ~0.35 tokens/char.
pub fn estimate_tokens(text: &str) -> u64 {
    let mut cjk_chars = 0_u64;
    let mut other_chars = 0_u64;
    for ch in text.chars() {
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch)
            || ('\u{3000}'..='\u{303F}').contains(&ch)
            || ('\u{FF00}'..='\u{FFEF}').contains(&ch)
        {
            cjk_chars += 1;
        } else {
            other_chars += 1;
        }
    }
    let approx = ((cjk_chars as f64) * 1.4 + (other_chars as f64) * 0.35).ceil() as u64;
    approx.max(1)
}

pub fn lookup_model_pricing(
    provider: &str,
    model: &str,
    custom_in: Option<f64>,
    custom_out: Option<f64>,
    custom_currency: &str,
) -> CloudUsagePricing {
    if let (Some(in_rate), Some(out_rate)) = (custom_in, custom_out) {
        let curr = if custom_currency.eq_ignore_ascii_case("USD") {
            "USD".to_string()
        } else {
            "CNY".to_string()
        };
        return CloudUsagePricing {
            input_per_m: in_rate.max(0.0),
            output_per_m: out_rate.max(0.0),
            currency: curr,
            is_custom: true,
        };
    }

    let m = model.to_ascii_lowercase();
    let p = provider.to_ascii_lowercase();

    let (input_per_m, output_per_m, currency) = if m.contains("deepseek-reasoner")
        || m.contains("deepseek-r1")
    {
        (4.0, 16.0, "CNY")
    } else if m.contains("deepseek") || p.contains("deepseek") {
        (2.0, 8.0, "CNY")
    } else if m.contains("qwen-turbo") || m.contains("qwen-flash") {
        (0.3, 0.6, "CNY")
    } else if m.contains("qwen-max") {
        (2.4, 9.6, "CNY")
    } else if m.contains("qwen") || p.contains("qwen") || p.contains("百炼") {
        (0.8, 2.0, "CNY")
    } else if m.contains("gpt-4o-mini") || m.contains("gpt-4.1-nano") {
        (0.15, 0.60, "USD")
    } else if m.contains("gpt-4.1-mini") {
        (0.40, 1.60, "USD")
    } else if m.contains("gpt-4") || m.contains("gpt-5") || p.contains("openai") {
        (2.50, 10.0, "USD")
    } else if m.contains("claude") && m.contains("haiku") {
        (0.80, 4.0, "USD")
    } else if m.contains("claude") || p.contains("anthropic") {
        (3.0, 15.0, "USD")
    } else if m.contains("gemini") && m.contains("pro") {
        (1.25, 10.0, "USD")
    } else if m.contains("gemini") || p.contains("gemini") {
        (0.15, 0.60, "USD")
    } else if m.contains("moonshot") || m.contains("kimi") || p.contains("kimi") {
        (4.0, 16.0, "CNY")
    } else if m.contains("glm-4-flash") {
        (0.1, 0.1, "CNY")
    } else if m.contains("glm") || p.contains("智谱") {
        (2.0, 6.0, "CNY")
    } else {
        (2.0, 8.0, "CNY")
    };

    CloudUsagePricing {
        input_per_m,
        output_per_m,
        currency: currency.to_string(),
        is_custom: false,
    }
}

pub fn calculate_cost_cny(
    pricing: &CloudUsagePricing,
    input_tokens: u64,
    output_tokens: u64,
) -> f64 {
    let raw = ((input_tokens as f64) * pricing.input_per_m
        + (output_tokens as f64) * pricing.output_per_m)
        / 1_000_000.0;
    if pricing.currency.eq_ignore_ascii_case("USD") {
        raw * USD_TO_CNY
    } else {
        raw
    }
}

pub fn record_cloud_usage(
    provider: &str,
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    is_estimated: bool,
) {
    let clean_provider = if provider.trim().is_empty() {
        "云端接口"
    } else {
        provider.trim()
    };
    let clean_model = if model.trim().is_empty() {
        "unknown"
    } else {
        model.trim()
    };
    let key = format!("{clean_provider}::{clean_model}");

    if let Ok(mut guard) = store_mutex().lock() {
        rollover_day_if_needed(&mut guard.data);
        let d = &mut guard.data;
        d.today.requests = d.today.requests.saturating_add(1);
        d.today.input_tokens = d.today.input_tokens.saturating_add(input_tokens);
        d.today.output_tokens = d.today.output_tokens.saturating_add(output_tokens);
        if is_estimated {
            d.today.estimated_requests = d.today.estimated_requests.saturating_add(1);
        }

        d.total.requests = d.total.requests.saturating_add(1);
        d.total.input_tokens = d.total.input_tokens.saturating_add(input_tokens);
        d.total.output_tokens = d.total.output_tokens.saturating_add(output_tokens);
        if is_estimated {
            d.total.estimated_requests = d.total.estimated_requests.saturating_add(1);
        }

        let entry = d
            .by_model
            .entry(key)
            .or_insert_with(|| PersistedModelStats {
                provider: clean_provider.to_string(),
                model: clean_model.to_string(),
                ..Default::default()
            });
        entry.requests = entry.requests.saturating_add(1);
        entry.input_tokens = entry.input_tokens.saturating_add(input_tokens);
        entry.output_tokens = entry.output_tokens.saturating_add(output_tokens);
        if is_estimated {
            entry.estimated_requests = entry.estimated_requests.saturating_add(1);
        }
        save_locked(&guard);
    }
}

fn build_summary_from_data(
    data: &PersistedCloudUsageStore,
    active_provider: &str,
    active_model: &str,
) -> CloudUsageSummary {
    let custom_in = data.custom_input_per_m;
    let custom_out = data.custom_output_per_m;
    let custom_currency = if data.custom_currency.eq_ignore_ascii_case("USD") {
        "USD".to_string()
    } else {
        "CNY".to_string()
    };

    let active_pricing =
        lookup_model_pricing(active_provider, active_model, custom_in, custom_out, &custom_currency);

    let mut total_cost_cny = 0.0_f64;
    let mut by_model: Vec<CloudModelUsageStats> = data
        .by_model
        .values()
        .map(|m| {
            let pricing =
                lookup_model_pricing(&m.provider, &m.model, custom_in, custom_out, &custom_currency);
            let cost = calculate_cost_cny(&pricing, m.input_tokens, m.output_tokens);
            total_cost_cny += cost;
            CloudModelUsageStats {
                provider: m.provider.clone(),
                model: m.model.clone(),
                requests: m.requests,
                estimated_requests: m.estimated_requests,
                input_tokens: m.input_tokens,
                output_tokens: m.output_tokens,
                total_tokens: m.input_tokens.saturating_add(m.output_tokens),
                cost_cny: cost,
            }
        })
        .collect();
    by_model.sort_by(|a, b| b.total_tokens.cmp(&a.total_tokens));

    let today_cost_cny = calculate_cost_cny(
        &active_pricing,
        data.today.input_tokens,
        data.today.output_tokens,
    );

    CloudUsageSummary {
        today_date: data.today_date.clone(),
        today: CloudUsageBucket {
            requests: data.today.requests,
            estimated_requests: data.today.estimated_requests,
            input_tokens: data.today.input_tokens,
            output_tokens: data.today.output_tokens,
            total_tokens: data.today.input_tokens.saturating_add(data.today.output_tokens),
            cost_cny: today_cost_cny,
        },
        total: CloudUsageBucket {
            requests: data.total.requests,
            estimated_requests: data.total.estimated_requests,
            input_tokens: data.total.input_tokens,
            output_tokens: data.total.output_tokens,
            total_tokens: data.total.input_tokens.saturating_add(data.total.output_tokens),
            cost_cny: total_cost_cny,
        },
        by_model,
        custom_input_per_m: custom_in,
        custom_output_per_m: custom_out,
        custom_currency,
        active_pricing,
    }
}

pub fn get_summary(active_provider: &str, active_model: &str) -> CloudUsageSummary {
    if let Ok(mut guard) = store_mutex().lock() {
        if rollover_day_if_needed(&mut guard.data) {
            save_locked(&guard);
        }
        return build_summary_from_data(&guard.data, active_provider, active_model);
    }
    CloudUsageSummary::default()
}

pub fn reset_usage(active_provider: &str, active_model: &str) -> CloudUsageSummary {
    if let Ok(mut guard) = store_mutex().lock() {
        guard.data.today_date = today_date_str();
        guard.data.today = PersistedBucket::default();
        guard.data.total = PersistedBucket::default();
        guard.data.by_model.clear();
        save_locked(&guard);
        return build_summary_from_data(&guard.data, active_provider, active_model);
    }
    CloudUsageSummary::default()
}

pub fn set_custom_rates(
    input_per_m: Option<f64>,
    output_per_m: Option<f64>,
    currency: String,
    active_provider: &str,
    active_model: &str,
) -> CloudUsageSummary {
    if let Ok(mut guard) = store_mutex().lock() {
        guard.data.custom_input_per_m = input_per_m.filter(|v| v.is_finite() && *v >= 0.0);
        guard.data.custom_output_per_m = output_per_m.filter(|v| v.is_finite() && *v >= 0.0);
        guard.data.custom_currency = if currency.eq_ignore_ascii_case("USD") {
            "USD".to_string()
        } else {
            "CNY".to_string()
        };
        save_locked(&guard);
        return build_summary_from_data(&guard.data, active_provider, active_model);
    }
    CloudUsageSummary::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_tokens_and_pricing_work_accurately() {
        let zh_toks = estimate_tokens("今天下午三点开会，确认一下方案。");
        assert!(zh_toks >= 14 && zh_toks <= 26, "got {zh_toks}");
        let en_toks = estimate_tokens("Check API latency and token usage.");
        assert!(en_toks >= 8 && en_toks <= 20, "got {en_toks}");

        let ds = lookup_model_pricing("DeepSeek", "deepseek-chat", None, None, "CNY");
        assert_eq!(ds.currency, "CNY");
        assert!(!ds.is_custom);
        assert!((ds.input_per_m - 2.0).abs() < 1e-6);
        assert!((ds.output_per_m - 8.0).abs() < 1e-6);

        let cost_ds = calculate_cost_cny(&ds, 500_000, 250_000);
        assert!((cost_ds - 3.0).abs() < 1e-6, "500k*2 + 250k*8 = 3 CNY, got {cost_ds}");

        let custom = lookup_model_pricing(
            "DeepSeek",
            "deepseek-chat",
            Some(1.0),
            Some(4.0),
            "USD",
        );
        assert!(custom.is_custom);
        assert_eq!(custom.currency, "USD");
        let cost_custom = calculate_cost_cny(&custom, 1_000_000, 0);
        assert!((cost_custom - 7.25).abs() < 1e-6);
    }

    #[test]
    fn summary_builder_aggregates_and_persists_cleanly() {
        let mut store = PersistedCloudUsageStore {
            today_date: today_date_str(),
            custom_currency: "CNY".to_string(),
            ..Default::default()
        };
        store.today.requests = 2;
        store.today.input_tokens = 1200;
        store.today.output_tokens = 300;
        store.total.requests = 5;
        store.total.input_tokens = 500_000;
        store.total.output_tokens = 125_000;
        store.by_model.insert(
            "DeepSeek::deepseek-chat".to_string(),
            PersistedModelStats {
                provider: "DeepSeek".to_string(),
                model: "deepseek-chat".to_string(),
                requests: 5,
                estimated_requests: 1,
                input_tokens: 500_000,
                output_tokens: 125_000,
            },
        );

        let sum = build_summary_from_data(&store, "DeepSeek", "deepseek-chat");
        assert_eq!(sum.total.total_tokens, 625_000);
        assert!((sum.total.cost_cny - 2.0).abs() < 1e-6);
        assert_eq!(sum.by_model.len(), 1);
        assert_eq!(sum.by_model[0].estimated_requests, 1);
    }
}
