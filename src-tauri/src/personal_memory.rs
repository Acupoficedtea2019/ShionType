use crate::history_projects::DailyProjectSummary;
use crate::vault::StoredLogEntry;
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryItemStatus {
    Active,
    Pending,
    Dismissed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LearnedCorrectionRule {
    pub id: String,
    pub wrong: String,
    pub right: String,
    pub occurrences: u32,
    pub confidence: f32,
    pub status: MemoryItemStatus,
    pub source: String,
    pub app_context_hint: Option<String>,
    pub updated_at: String,
    #[serde(default)]
    pub captured_date: Option<String>,
    #[serde(default)]
    pub auto_approve_eligible: bool,
    #[serde(default)]
    pub auto_approved: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternalCorrectionCandidate {
    pub wrong: String,
    pub right: String,
    pub confidence: f32,
    pub auto_approve_eligible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiscoveredTerm {
    pub id: String,
    pub term: String,
    pub category: String,
    pub frequency: u32,
    pub days_seen: Vec<String>,
    pub confidence: f32,
    pub status: MemoryItemStatus,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppStyleProfile {
    pub app_key: String,
    pub display_name: String,
    pub tone_hint: String,
    pub punctuation_pref: String,
    pub formatting_pref: String,
    pub custom_instruction: String,
    pub sample_count: u32,
    pub edit_signals: u32,
    pub enabled: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectMemory {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub glossary: Vec<String>,
    pub recent_context: String,
    pub active_dates: Vec<String>,
    pub enabled: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonalStyleProfile {
    pub tone_summary: String,
    pub formatting_summary: String,
    pub avoid_trailing_period_in_chat: bool,
    pub prefer_bullet_lists_for_long: bool,
    pub prefer_arabic_numbers: bool,
    pub prefer_cjk_latin_spacing: bool,
    pub custom_notes: String,
    pub total_edits_learned: u32,
    pub total_entries_analyzed: u32,
    pub auto_learn_enabled: bool,
    pub updated_at: String,
}

impl Default for PersonalStyleProfile {
    fn default() -> Self {
        Self {
            tone_summary: "自然流畅、直奔主题".to_string(),
            formatting_summary: "短句轻快自然，长句或步骤清晰分点".to_string(),
            avoid_trailing_period_in_chat: false,
            prefer_bullet_lists_for_long: false,
            prefer_arabic_numbers: false,
            prefer_cjk_latin_spacing: false,
            custom_notes: String::new(),
            total_edits_learned: 0,
            total_entries_analyzed: 0,
            auto_learn_enabled: true,
            updated_at: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PersonalMemoryStore {
    pub schema_version: u32,
    pub active_focus_project: Option<String>,
    pub correction_rules: Vec<LearnedCorrectionRule>,
    pub discovered_terms: Vec<DiscoveredTerm>,
    pub app_profiles: Vec<AppStyleProfile>,
    pub project_memories: Vec<ProjectMemory>,
    pub style_profile: PersonalStyleProfile,
}

impl Default for PersonalMemoryStore {
    fn default() -> Self {
        Self {
            schema_version: 1,
            active_focus_project: None,
            correction_rules: Vec::new(),
            discovered_terms: Vec::new(),
            app_profiles: Vec::new(),
            project_memories: Vec::new(),
            style_profile: PersonalStyleProfile::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EditLearnSummary {
    pub learned_rules: Vec<LearnedCorrectionRule>,
    pub learned_terms: Vec<DiscoveredTerm>,
    pub updated_app_key: Option<String>,
    pub style_notes: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DictationMemoryContext {
    pub extra_hotwords: Vec<String>,
    pub memory_prompt_hint: Option<String>,
}

fn now_ts() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn slug_id(prefix: &str, seed: &str) -> String {
    let clean: String = seed
        .chars()
        .filter(|c| c.is_alphanumeric() || is_cjk_char(*c) || *c == '_' || *c == '-')
        .take(36)
        .collect();
    if clean.is_empty() {
        format!("{prefix}_{}", Local::now().timestamp_millis())
    } else {
        format!("{prefix}_{}", clean.to_ascii_lowercase())
    }
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

fn is_only_punct_or_ws(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed.chars().all(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '，' | '。' | '！' | '？' | '；' | '：' | '、' | ',' | '.' | '!' | '?' | ';'
                    | ':' | '（' | '）' | '(' | ')' | '“' | '”' | '"' | '\'' | '-' | '_'
            )
    })
}

fn looks_like_proper_or_tech_term(s: &str) -> bool {
    let t = s.trim();
    if t.chars().count() < 2 || t.chars().count() > 40 {
        return false;
    }
    let has_ascii_alpha = t.chars().any(|c| c.is_ascii_alphabetic());
    let has_upper = t.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = t.chars().any(|c| c.is_ascii_digit());
    let has_lower_to_upper = t
        .chars()
        .collect::<Vec<_>>()
        .windows(2)
        .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
    let has_sep = t.contains('_') || t.contains('-') || t.contains('.');
    (has_ascii_alpha && (has_lower_to_upper || (has_upper && t.len() >= 2) || has_digit || has_sep))
        || t.contains("模型")
        || t.contains("输入法")
}

/// Normalizes a window context string (e.g. `WeChat · ZhangSan` or `lib.rs - Visual Studio Code`)
/// into a canonical `(app_key, display_name, default_tone, default_punct, default_fmt)` profile descriptor.
pub fn classify_app_context(raw_ctx: &str) -> Option<(String, String, String, String, String)> {
    let trimmed = raw_ctx.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("wechat") || lower.contains("weixin") || trimmed.contains("微信") {
        return Some((
            "wechat".to_string(),
            "微信 WeChat".to_string(),
            "口语轻快".to_string(),
            "少句号".to_string(),
            "自然整段".to_string(),
        ));
    }
    if lower.contains("feishu") || lower.contains("lark") || trimmed.contains("飞书") {
        return Some((
            "feishu".to_string(),
            "飞书 Feishu".to_string(),
            "高效清晰".to_string(),
            "标准标点".to_string(),
            "长文分点".to_string(),
        ));
    }
    if lower.contains("dingtalk") || trimmed.contains("钉钉") {
        return Some((
            "dingtalk".to_string(),
            "钉钉 DingTalk".to_string(),
            "职场务实".to_string(),
            "标准标点".to_string(),
            "多事分点".to_string(),
        ));
    }
    if lower.contains("cursor") {
        return Some((
            "cursor".to_string(),
            "Cursor IDE".to_string(),
            "技术精准".to_string(),
            "保留标识符".to_string(),
            "结构清晰".to_string(),
        ));
    }
    if lower.contains("visual studio code") || lower.starts_with("code") || lower.contains("vscode") {
        return Some((
            "vscode".to_string(),
            "VS Code".to_string(),
            "工程精准".to_string(),
            "保留标识符".to_string(),
            "简洁工程风".to_string(),
        ));
    }
    if lower.contains("antigravity") || lower.contains("windsurf") || lower.contains("trae") || lower.contains("zed") {
        return Some((
            "ai_ide".to_string(),
            "AI 编程工作台".to_string(),
            "技术严谨".to_string(),
            "半角技术符号".to_string(),
            "指令分点".to_string(),
        ));
    }
    if lower.contains("outlook")
        || lower.contains("thunderbird")
        || lower.contains("foxmail")
        || lower.contains("gmail")
        || lower.contains("mail")
        || trimmed.contains("邮箱")
        || trimmed.contains("邮件")
    {
        return Some((
            "mail".to_string(),
            "邮件客户端".to_string(),
            "正式得体".to_string(),
            "规范标点".to_string(),
            "分段排版".to_string(),
        ));
    }
    if lower.contains("notion") || lower.contains("obsidian") || lower.contains("typora") || lower.contains("wps") || lower.contains("winword") || lower.contains("word") {
        return Some((
            "docs".to_string(),
            "文档与笔记".to_string(),
            "书面沉淀".to_string(),
            "规范标点".to_string(),
            "层级清晰".to_string(),
        ));
    }
    if lower.contains("powershell") || lower.contains("windowsterminal") || lower.contains("terminal") || lower.contains("iterm") || lower.contains("cmd") {
        return Some((
            "terminal".to_string(),
            "终端命令行".to_string(),
            "精炼指令".to_string(),
            "参数原样".to_string(),
            "单行直出".to_string(),
        ));
    }

    // Fallback: extract leading app segment before " · "
    let head = trimmed
        .split(" · ")
        .next()
        .unwrap_or(trimmed)
        .trim();
    if head.is_empty() {
        return None;
    }
    let key: String = head
        .chars()
        .filter(|c| c.is_alphanumeric() || is_cjk_char(*c) || *c == '_')
        .take(24)
        .collect::<String>()
        .to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    Some((
        key,
        head.chars().take(28).collect(),
        "自然流畅".to_string(),
        "智能标点".to_string(),
        "自然排版".to_string(),
    ))
}

fn trim_common_edges<'a>(a: &str, b: &str) -> (String, String, usize, usize) {
    let ca: Vec<char> = a.chars().collect();
    let cb: Vec<char> = b.chars().collect();

    let mut prefix = 0usize;
    while prefix < ca.len() && prefix < cb.len() && ca[prefix] == cb[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while prefix + suffix < ca.len()
        && prefix + suffix < cb.len()
        && ca[ca.len() - 1 - suffix] == cb[cb.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let wrong: String = ca[prefix..ca.len() - suffix].iter().collect();
    let right: String = cb[prefix..cb.len() - suffix].iter().collect();
    (wrong.trim().to_string(), right.trim().to_string(), prefix, suffix)
}

fn split_clauses_for_diff(s: &str) -> Vec<&str> {
    s.split(['，', '。', '！', '？', '；', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

/// Extracts concise `(wrong, right, confidence)` replacement pairs between model output and user manual edit.
pub fn extract_correction_diffs(before: &str, after: &str) -> Vec<(String, String, f32)> {
    let b_trim = before.trim();
    let a_trim = after.trim();
    if b_trim.is_empty() || a_trim.is_empty() || b_trim == a_trim {
        return Vec::new();
    }

    let b_clauses = split_clauses_for_diff(b_trim);
    let a_clauses = split_clauses_for_diff(a_trim);

    let pairs: Vec<(&str, &str)> = if b_clauses.len() > 1 && b_clauses.len() == a_clauses.len() {
        b_clauses.into_iter().zip(a_clauses).collect()
    } else {
        vec![(b_trim, a_trim)]
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for (cb, ca) in pairs {
        let cb_clean = cb.trim_end_matches(|c: char| matches!(c, '。' | '！' | '？' | '.' | '!' | '?' | '；' | ';'));
        let ca_clean = ca.trim_end_matches(|c: char| matches!(c, '。' | '！' | '？' | '.' | '!' | '?' | '；' | ';'));
        if cb_clean.trim() == ca_clean.trim() {
            continue;
        }
        let (wrong, right, prefix_len, suffix_len) = trim_common_edges(cb_clean, ca_clean);
        let w_chars = wrong.chars().count();
        let r_chars = right.chars().count();
        if w_chars == 0
            || r_chars == 0
            || w_chars > 20
            || r_chars > 24
            || is_only_punct_or_ws(&wrong)
            || is_only_punct_or_ws(&right)
            || wrong == right
        {
            continue;
        }
        // Require at least some stable context OR clean proper-noun replacement
        let ctx_chars = prefix_len + suffix_len;
        if ctx_chars == 0 && w_chars > 8 {
            continue;
        }
        let high_conf = looks_like_proper_or_tech_term(&right);
        let conf = if high_conf { 0.88 } else { 0.75 };
        let key = format!("{}->{}", wrong.to_ascii_lowercase(), right.to_ascii_lowercase());
        if seen.insert(key) {
            out.push((wrong, right, conf));
        }
    }

    out
}

fn is_chat_app_key(app_key: &str) -> bool {
    matches!(app_key, "wechat" | "feishu" | "dingtalk")
}

fn extract_ascii_proper_terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for seg in text.split(|c: char| {
        c.is_whitespace()
            || is_cjk_char(c)
            || matches!(
                c,
                '，' | '。' | '！' | '？' | '；' | '：' | '、' | '（' | '）' | '【' | '】'
                    | '《' | '》' | '“' | '”' | ',' | ';' | '(' | ')' | '[' | ']' | '"'
                    | '\'' | '`'
            )
    }) {
        let tok = seg.trim_matches(|c: char| matches!(c, '.' | ':' | '!' | '?' | '-'));
        let len = tok.chars().count();
        if !(2..=36).contains(&len) || tok.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if tok.starts_with("http") {
            continue;
        }
        let all_upper = tok.len() >= 2
            && tok.len() <= 12
            && tok
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        let has_mixed_or_tech = looks_like_proper_or_tech_term(tok);
        if (all_upper || has_mixed_or_tech) && seen.insert(tok.to_ascii_lowercase()) {
            out.push(tok.to_string());
        }
    }
    out
}

fn contains_cjk_latin_spaced(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(3).any(|w| {
        (is_cjk_char(w[0]) && w[1] == ' ' && w[2].is_ascii_alphanumeric())
            || (w[0].is_ascii_alphanumeric() && w[1] == ' ' && is_cjk_char(w[2]))
    })
}

fn contains_bullet_structure(text: &str) -> bool {
    text.lines().count() >= 2
        && text.lines().any(|l| {
            let t = l.trim_start();
            t.starts_with("- ")
                || t.starts_with("* ")
                || (t.chars().next().is_some_and(|c| c.is_ascii_digit())
                    && (t.contains(". ") || t.contains("、")))
        })
}

fn has_arabic_digits_vs_zh(before: &str, after: &str) -> bool {
    let b_digits = before.chars().filter(|c| c.is_ascii_digit()).count();
    let a_digits = after.chars().filter(|c| c.is_ascii_digit()).count();
    a_digits > b_digits
        && before
            .chars()
            .any(|c| matches!(c, '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万'))
}

fn refresh_style_summaries(style: &mut PersonalStyleProfile) {
    let mut fmt_parts = Vec::new();
    if style.avoid_trailing_period_in_chat {
        fmt_parts.push("聊天窗口句末不加句号");
    }
    if style.prefer_bullet_lists_for_long {
        fmt_parts.push("长内容偏好多条编号列表");
    }
    if style.prefer_arabic_numbers {
        fmt_parts.push("数字偏好阿拉伯数字格式");
    }
    if style.prefer_cjk_latin_spacing {
        fmt_parts.push("中英文之间习惯留一个空格");
    }
    if fmt_parts.is_empty() {
        style.formatting_summary = "短句轻快自然，长句或步骤清晰分点".to_string();
    } else {
        style.formatting_summary = fmt_parts.join("；");
    }
    if !style.custom_notes.trim().is_empty() {
        style.tone_summary = style.custom_notes.trim().chars().take(80).collect();
    }
    style.updated_at = now_ts();
}

pub fn upsert_correction_rule(
    store: &mut PersonalMemoryStore,
    wrong: &str,
    right: &str,
    confidence: f32,
    source: &str,
    app_hint: Option<&str>,
    force_active: bool,
) -> LearnedCorrectionRule {
    let w_trim = wrong.trim().to_string();
    let r_trim = right.trim().to_string();
    let now = now_ts();

    if let Some(existing) = store.correction_rules.iter_mut().find(|r| {
        r.wrong.eq_ignore_ascii_case(&w_trim)
    }) {
        if existing.status == MemoryItemStatus::Dismissed && !force_active {
            return existing.clone();
        }
        existing.right = r_trim;
        existing.occurrences = existing.occurrences.saturating_add(1);
        existing.confidence = existing.confidence.max(confidence);
        if force_active || existing.occurrences >= 2 || existing.confidence >= 0.85 {
            existing.status = MemoryItemStatus::Active;
            existing.confidence = existing.confidence.max(0.90);
        }
        if app_hint.is_some_and(|h| !h.trim().is_empty()) {
            existing.app_context_hint = app_hint.map(str::to_string);
        }
        existing.updated_at = now;
        return existing.clone();
    }

    let status = if force_active || confidence >= 0.85 {
        MemoryItemStatus::Active
    } else {
        MemoryItemStatus::Pending
    };
    let today_date = Local::now().format("%Y-%m-%d").to_string();
    let rule = LearnedCorrectionRule {
        id: slug_id("corr", &format!("{w_trim}_{r_trim}")),
        wrong: w_trim,
        right: r_trim,
        occurrences: 1,
        confidence,
        status,
        source: source.to_string(),
        app_context_hint: app_hint.map(str::to_string),
        updated_at: now,
        captured_date: Some(today_date),
        auto_approve_eligible: false,
        auto_approved: false,
    };
    store.correction_rules.insert(0, rule.clone());
    if store.correction_rules.len() > 200 {
        store.correction_rules.truncate(200);
    }
    rule
}

pub fn record_external_edit_candidates(
    store: &mut PersonalMemoryStore,
    candidates: &[ExternalCorrectionCandidate],
    app_context: Option<&str>,
    captured_date: &str,
) -> Vec<LearnedCorrectionRule> {
    if !store.style_profile.auto_learn_enabled || candidates.is_empty() {
        return Vec::new();
    }

    let app_hint = app_context.and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            classify_app_context(trimmed)
                .map(|x| x.1)
                .or_else(|| Some(trimmed.chars().take(36).collect()))
        }
    });
    let now = now_ts();
    let mut recorded = Vec::new();

    for cand in candidates {
        let w_trim = cand.wrong.trim();
        let r_trim = cand.right.trim();
        if w_trim.is_empty() || r_trim.is_empty() || w_trim == r_trim {
            continue;
        }

        if let Some(existing) = store
            .correction_rules
            .iter_mut()
            .find(|r| r.wrong.eq_ignore_ascii_case(w_trim))
        {
            if existing.status == MemoryItemStatus::Dismissed {
                continue;
            }
            existing.right = r_trim.to_string();
            existing.occurrences = existing.occurrences.saturating_add(1);
            existing.confidence = existing.confidence.max(cand.confidence);
            existing.captured_date = Some(captured_date.to_string());
            existing.updated_at = now.clone();
            if let Some(ref hint) = app_hint {
                existing.app_context_hint = Some(hint.clone());
            }
            if existing.status == MemoryItemStatus::Pending
                && (cand.auto_approve_eligible || existing.occurrences >= 2)
            {
                existing.auto_approve_eligible = true;
            }
            recorded.push(existing.clone());
            continue;
        }

        let rule = LearnedCorrectionRule {
            id: slug_id("corr", &format!("{w_trim}_{r_trim}")),
            wrong: w_trim.to_string(),
            right: r_trim.to_string(),
            occurrences: 1,
            confidence: cand.confidence,
            status: MemoryItemStatus::Pending,
            source: "external_edit".to_string(),
            app_context_hint: app_hint.clone(),
            updated_at: now.clone(),
            captured_date: Some(captured_date.to_string()),
            auto_approve_eligible: cand.auto_approve_eligible,
            auto_approved: false,
        };
        store.correction_rules.insert(0, rule.clone());
        recorded.push(rule);
    }

    if store.correction_rules.len() > 200 {
        store.correction_rules.truncate(200);
    }
    if !recorded.is_empty() {
        store.style_profile.total_edits_learned = store
            .style_profile
            .total_edits_learned
            .saturating_add(recorded.len() as u32);
        store.style_profile.updated_at = now;
    }
    recorded
}

pub fn auto_promote_expired_pending_rules(
    store: &mut PersonalMemoryStore,
    today_date: &str,
) -> usize {
    if !store.style_profile.auto_learn_enabled || today_date.trim().is_empty() {
        return 0;
    }
    let now = now_ts();
    let mut promoted = 0usize;
    for rule in &mut store.correction_rules {
        if rule.status == MemoryItemStatus::Pending
            && rule.source == "external_edit"
            && rule.auto_approve_eligible
            && rule
                .captured_date
                .as_deref()
                .is_some_and(|d| !d.is_empty() && d < today_date)
        {
            rule.status = MemoryItemStatus::Active;
            rule.auto_approved = true;
            rule.confidence = rule.confidence.max(0.90);
            rule.updated_at = now.clone();
            promoted += 1;
        }
    }
    promoted
}

fn upsert_discovered_term(
    store: &mut PersonalMemoryStore,
    term: &str,
    category: &str,
    date_opt: Option<&str>,
    freq_delta: u32,
    confidence: f32,
    force_active: bool,
) -> Option<DiscoveredTerm> {
    let t_trim = term.trim();
    if t_trim.chars().count() < 2 || t_trim.chars().count() > 40 {
        return None;
    }
    let now = now_ts();

    if let Some(existing) = store
        .discovered_terms
        .iter_mut()
        .find(|d| d.term.eq_ignore_ascii_case(t_trim))
    {
        if existing.status == MemoryItemStatus::Dismissed && !force_active {
            return None;
        }
        existing.frequency = existing.frequency.saturating_add(freq_delta);
        if let Some(date) = date_opt {
            if !date.trim().is_empty() && !existing.days_seen.iter().any(|x| x == date) {
                existing.days_seen.push(date.to_string());
            }
        }
        existing.confidence = existing.confidence.max(confidence);
        // Prefer mixed/capitalized casing over pure lowercase
        if t_trim.chars().any(|c| c.is_ascii_uppercase())
            && !existing.term.chars().any(|c| c.is_ascii_uppercase())
        {
            existing.term = t_trim.to_string();
        }
        // High-frequency proper nouns activate autonomously (never sit in pending confirmation)
        existing.status = MemoryItemStatus::Active;
        existing.confidence = existing.confidence.max(0.90);
        existing.updated_at = now;
        return Some(existing.clone());
    }

    let status = MemoryItemStatus::Active;
    let effective_conf = confidence.max(0.90);
    let days_seen = date_opt
        .filter(|d| !d.trim().is_empty())
        .map(|d| vec![d.to_string()])
        .unwrap_or_default();
    let item = DiscoveredTerm {
        id: slug_id("term", t_trim),
        term: t_trim.to_string(),
        category: category.to_string(),
        frequency: freq_delta.max(1),
        days_seen,
        confidence: effective_conf,
        status,
        updated_at: now,
    };
    store.discovered_terms.push(item.clone());
    if store.discovered_terms.len() > 250 {
        store.discovered_terms.sort_by(|a, b| b.frequency.cmp(&a.frequency));
        store.discovered_terms.truncate(250);
    }
    Some(item)
}

fn ensure_app_profile<'a>(
    store: &'a mut PersonalMemoryStore,
    raw_app_ctx: &str,
) -> Option<&'a mut AppStyleProfile> {
    let (key, display, tone, punct, fmt) = classify_app_context(raw_app_ctx)?;
    let pos = if let Some(idx) = store.app_profiles.iter().position(|p| p.app_key == key) {
        idx
    } else {
        store.app_profiles.push(AppStyleProfile {
            app_key: key,
            display_name: display,
            tone_hint: tone,
            punctuation_pref: punct,
            formatting_pref: fmt,
            custom_instruction: String::new(),
            sample_count: 0,
            edit_signals: 0,
            enabled: true,
            updated_at: now_ts(),
        });
        store.app_profiles.len() - 1
    };
    Some(&mut store.app_profiles[pos])
}

/// Learns correction rules, new proper nouns, per-app style signals, and global formatting habits
/// immediately when a user manually edits a conversion entry in History.
pub fn learn_from_manual_edit(
    store: &mut PersonalMemoryStore,
    entry_before: &StoredLogEntry,
    edited_text: &str,
) -> EditLearnSummary {
    let mut summary = EditLearnSummary::default();
    if !store.style_profile.auto_learn_enabled {
        return summary;
    }

    let before_text = entry_before.polished_text.trim();
    let after_text = edited_text.trim();
    if after_text.is_empty() || before_text == after_text {
        return summary;
    }

    // 1. Learn correction pairs from polished_text -> edited_text
    let app_key_opt = classify_app_context(&entry_before.app_context).map(|x| x.0);
    for (wrong, right, conf) in extract_correction_diffs(before_text, after_text) {
        let rule = upsert_correction_rule(
            store,
            &wrong,
            &right,
            conf,
            "manual_edit",
            app_key_opt.as_deref(),
            false,
        );
        summary.learned_rules.push(rule);
    }

    // Also catch ASR raw error if diff between raw_text and after_text gives a clean proper-noun alias
    if !entry_before.raw_text.trim().is_empty() && entry_before.raw_text.trim() != before_text {
        for (wrong, right, _conf) in extract_correction_diffs(&entry_before.raw_text, after_text) {
            if looks_like_proper_or_tech_term(&right)
                && !summary
                    .learned_rules
                    .iter()
                    .any(|r| r.wrong.eq_ignore_ascii_case(&wrong))
            {
                let rule = upsert_correction_rule(
                    store,
                    &wrong,
                    &right,
                    0.88,
                    "manual_edit_asr",
                    app_key_opt.as_deref(),
                    false,
                );
                summary.learned_rules.push(rule);
            }
        }
    }

    // 2. Discover newly introduced proper nouns / technical identifiers -> immediately Active!
    let before_terms: HashSet<String> = extract_ascii_proper_terms(before_text)
        .into_iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    for term in extract_ascii_proper_terms(after_text) {
        if !before_terms.contains(&term.to_ascii_lowercase()) {
            if let Some(dt) = upsert_discovered_term(
                store,
                &term,
                "手动校对专词",
                Some(&entry_before.date),
                1,
                0.92,
                true,
            ) {
                summary.learned_terms.push(dt);
            }
        }
    }

    // 3. Detect formatting & per-app style signals
    let removed_trailing_period = before_text.ends_with('。') && !after_text.ends_with('。');
    let added_bullets =
        !contains_bullet_structure(before_text) && contains_bullet_structure(after_text);
    let arabic_digits_pref = has_arabic_digits_vs_zh(before_text, after_text);
    let cjk_latin_spaced =
        !contains_cjk_latin_spaced(before_text) && contains_cjk_latin_spaced(after_text);

    let mut set_no_period_in_chat = false;
    if let Some(profile) = ensure_app_profile(store, &entry_before.app_context) {
        profile.edit_signals = profile.edit_signals.saturating_add(1);
        profile.updated_at = now_ts();
        if removed_trailing_period {
            profile.punctuation_pref = "句末少句号".to_string();
            summary.style_notes.push(format!("{} 句末少句号", profile.display_name));
            if is_chat_app_key(&profile.app_key) {
                set_no_period_in_chat = true;
            }
        }
        if added_bullets {
            profile.formatting_pref = "长文分点".to_string();
            summary.style_notes.push(format!("{} 偏好分点", profile.display_name));
        }
        summary.updated_app_key = Some(profile.app_key.clone());
    } else if removed_trailing_period {
        set_no_period_in_chat = true;
        summary.style_notes.push("聊天短句偏好句末不加句号".to_string());
    }
    if set_no_period_in_chat {
        store.style_profile.avoid_trailing_period_in_chat = true;
    }

    if added_bullets {
        store.style_profile.prefer_bullet_lists_for_long = true;
        if summary.style_notes.is_empty() {
            summary.style_notes.push("长句偏好分点列表排版".to_string());
        }
    }
    if arabic_digits_pref {
        store.style_profile.prefer_arabic_numbers = true;
        summary.style_notes.push("数字偏好阿拉伯数字写法".to_string());
    }
    if cjk_latin_spaced {
        store.style_profile.prefer_cjk_latin_spacing = true;
        summary.style_notes.push("中英文混排偏好保留空格".to_string());
    }

    store.style_profile.total_edits_learned =
        store.style_profile.total_edits_learned.saturating_add(1);
    refresh_style_summaries(&mut store.style_profile);

    summary
}

/// Ingests one summarized day and its entries to update project glossaries, high-frequency proper
/// nouns, and per-app expression profiles cleanly.
pub fn ingest_daily_summary(
    store: &mut PersonalMemoryStore,
    summary: Option<&DailyProjectSummary>,
    entries: &[StoredLogEntry],
) {
    if !store.style_profile.auto_learn_enabled {
        return;
    }

    let now = now_ts();
    let date_str = summary
        .map(|s| s.date.as_str())
        .or_else(|| entries.first().map(|e| e.date.as_str()))
        .unwrap_or("");

    // 1. Update per-app usage counts & baseline signals from recorded entries
    let mut app_counts: HashMap<String, (String, u32, usize, usize)> = HashMap::new();
    let mut term_counts_today: HashMap<String, (String, u32)> = HashMap::new();

    for e in entries {
        store.style_profile.total_entries_analyzed =
            store.style_profile.total_entries_analyzed.saturating_add(1);
        if !e.app_context.trim().is_empty() {
            if let Some((key, _disp, _tone, _p, _f)) = classify_app_context(&e.app_context) {
                let rec = app_counts.entry(key).or_insert_with(|| {
                    (e.app_context.clone(), 0, 0, 0)
                });
                rec.1 += 1;
                if contains_bullet_structure(&e.polished_text) {
                    rec.2 += 1;
                }
                if !e.polished_text.trim().is_empty() && !e.polished_text.trim().ends_with('。') {
                    rec.3 += 1;
                }
            }
        }
        for term in extract_ascii_proper_terms(&e.polished_text) {
            let entry = term_counts_today
                .entry(term.to_ascii_lowercase())
                .or_insert_with(|| (term, 0));
            entry.1 += 1;
        }
    }

    for (_key, (raw_ctx, count, bullets, no_period)) in app_counts {
        if let Some(profile) = ensure_app_profile(store, &raw_ctx) {
            profile.sample_count = profile.sample_count.saturating_add(count);
            if count >= 3 && no_period * 2 > count as usize && is_chat_app_key(&profile.app_key) {
                profile.punctuation_pref = "句末少句号".to_string();
            }
            if count >= 3 && bullets * 2 > count as usize {
                profile.formatting_pref = "多要点分点".to_string();
            }
            profile.updated_at = now.clone();
        }
    }

    // 2. Update per-project memory & glossaries from DailyProjectSummary
    if let Some(sum) = summary {
        for kw in &sum.keywords {
            let kw_trim = kw.trim();
            if kw_trim.chars().count() >= 2 && kw_trim.chars().count() <= 24 {
                let entry = term_counts_today
                    .entry(kw_trim.to_ascii_lowercase())
                    .or_insert_with(|| (kw_trim.to_string(), 1));
                entry.1 = entry.1.max(2);
            }
        }

        for proj in &sum.projects {
            let pname = proj.name.trim();
            if pname.is_empty() {
                continue;
            }
            let mut proj_terms = extract_ascii_proper_terms(&proj.name);
            proj_terms.extend(extract_ascii_proper_terms(&proj.summary));
            for act in &proj.actions {
                proj_terms.extend(extract_ascii_proper_terms(&act.detail));
            }
            for kw in &sum.keywords {
                if proj.summary.contains(kw.as_str())
                    || proj.name.contains(kw.as_str())
                    || proj.actions.iter().any(|a| a.detail.contains(kw.as_str()))
                {
                    proj_terms.push(kw.clone());
                }
            }

            let target = if let Some(existing) = store
                .project_memories
                .iter_mut()
                .find(|p| p.name.eq_ignore_ascii_case(pname))
            {
                existing
            } else {
                store.project_memories.push(ProjectMemory {
                    id: slug_id("proj", pname),
                    name: pname.to_string(),
                    aliases: Vec::new(),
                    glossary: Vec::new(),
                    recent_context: String::new(),
                    active_dates: Vec::new(),
                    enabled: true,
                    updated_at: now.clone(),
                });
                store.project_memories.last_mut().unwrap()
            };

            let summary_clip: String = proj.summary.trim().chars().take(200).collect();
            if !summary_clip.is_empty() {
                target.recent_context = summary_clip;
            }
            if !date_str.is_empty() && !target.active_dates.iter().any(|d| d == date_str) {
                target.active_dates.push(date_str.to_string());
                target.active_dates.sort();
            }
            for t in proj_terms {
                let tt = t.trim();
                if tt.chars().count() >= 2
                    && !target.glossary.iter().any(|g| g.eq_ignore_ascii_case(tt))
                    && target.glossary.len() < 32
                {
                    target.glossary.push(tt.to_string());
                }
            }
            target.updated_at = now.clone();
        }
    }

    // 3. Upsert high-frequency discovered terms (multi-day or >= 4 frequency auto-activates!)
    for (_low, (term, count)) in term_counts_today {
        if count >= 2 {
            let category = if term.chars().any(|c| is_cjk_char(c)) {
                "高频项目/领域词".to_string()
            } else {
                "高频专有名词/英文词".to_string()
            };
            let conf = if count >= 4 { 0.88 } else { 0.72 };
            upsert_discovered_term(
                store,
                &term,
                &category,
                Some(date_str),
                count,
                conf,
                false,
            );
        }
    }

    refresh_style_summaries(&mut store.style_profile);
}

/// Promotes any legacy pending discovered terms to Active and refreshes concise preset labels.
pub fn normalize_loaded_memory(store: &mut PersonalMemoryStore) {
    for term in &mut store.discovered_terms {
        if term.status == MemoryItemStatus::Pending {
            term.status = MemoryItemStatus::Active;
            term.confidence = term.confidence.max(0.90);
        }
    }
    for prof in &mut store.app_profiles {
        if prof.edit_signals == 0 {
            if let Some((_, _, tone, punct, fmt)) = classify_app_context(&prof.display_name) {
                if prof.tone_hint.chars().count() > 12 {
                    prof.tone_hint = tone;
                }
                if prof.punctuation_pref.chars().count() > 10 {
                    prof.punctuation_pref = punct;
                }
                if prof.formatting_pref.chars().count() > 10 {
                    prof.formatting_pref = fmt;
                }
            }
        }
    }
}

/// Lightweight real-time learner called after each completed dictation to autonomously track
/// per-app samples and activate discovered proper nouns without waiting for manual action.
pub fn observe_dictation_entry(store: &mut PersonalMemoryStore, entry: &StoredLogEntry) -> bool {
    if !store.style_profile.auto_learn_enabled {
        return false;
    }

    let mut changed = false;
    let now = now_ts();

    if !entry.app_context.trim().is_empty() {
        if let Some(profile) = ensure_app_profile(store, &entry.app_context) {
            profile.sample_count = profile.sample_count.saturating_add(1);
            profile.updated_at = now;
            changed = true;
        }
    }

    let text = if !entry.polished_text.trim().is_empty() {
        entry.polished_text.trim()
    } else {
        entry.raw_text.trim()
    };
    for term in extract_ascii_proper_terms(text) {
        if upsert_discovered_term(
            store,
            &term,
            "自动发现专有名词",
            Some(&entry.date),
            1,
            0.90,
            false,
        )
        .is_some()
        {
            changed = true;
        }
    }

    changed
}

/// Scans all available history days + summaries into memory while preserving user-confirmed rules,
/// custom instructions, dismissals, and pinned projects.
pub fn rebuild_from_history(
    store: &mut PersonalMemoryStore,
    days: &[(String, Vec<StoredLogEntry>, Option<DailyProjectSummary>)],
) {
    store.style_profile.total_entries_analyzed = 0;
    for p in &mut store.app_profiles {
        p.sample_count = 0;
    }
    for (_date, entries, sum_opt) in days {
        ingest_daily_summary(store, sum_opt.as_ref(), entries);
    }
}

/// Builds hotwords & compact `<memory>` hint for real-time dictation in the matching isolation scope.
pub fn build_dictation_memory_context(
    store: &PersonalMemoryStore,
    app_context: Option<&str>,
    raw_text: &str,
) -> DictationMemoryContext {
    let mut extra_hotwords: Vec<String> = Vec::new();
    let mut seen_hw: HashSet<String> = HashSet::new();

    let mut push_hw = |item: String| {
        let trimmed = item.trim();
        if !trimmed.is_empty() && seen_hw.insert(trimmed.to_ascii_lowercase()) {
            extra_hotwords.push(trimmed.to_string());
        }
    };

    // 1. Active learned correction rules become explicit hotword alias rules `right <= wrong`!
    for rule in &store.correction_rules {
        if rule.status != MemoryItemStatus::Active {
            continue;
        }
        if rule.wrong.trim().is_empty() || rule.right.trim().is_empty() {
            continue;
        }
        push_hw(format!("{} <= {}", rule.right.trim(), rule.wrong.trim()));
    }

    // 2. Active discovered high-frequency terms
    let mut active_terms: Vec<&DiscoveredTerm> = store
        .discovered_terms
        .iter()
        .filter(|t| t.status == MemoryItemStatus::Active)
        .collect();
    active_terms.sort_by(|a, b| b.frequency.cmp(&a.frequency));
    for term in active_terms.into_iter().take(40) {
        push_hw(term.term.clone());
    }

    // 3. Matched / active focus project glossary & recent context
    let lower_raw = raw_text.to_ascii_lowercase();
    let matched_project = store
        .active_focus_project
        .as_deref()
        .and_then(|focus| {
            store
                .project_memories
                .iter()
                .find(|p| p.enabled && p.name.eq_ignore_ascii_case(focus))
        })
        .or_else(|| {
            store.project_memories.iter().find(|p| {
                p.enabled
                    && (lower_raw.contains(&p.name.to_ascii_lowercase())
                        || p.aliases
                            .iter()
                            .any(|a| !a.is_empty() && lower_raw.contains(&a.to_ascii_lowercase()))
                        || p.glossary
                            .iter()
                            .any(|g| g.len() >= 3 && lower_raw.contains(&g.to_ascii_lowercase())))
            })
        });

    if let Some(proj) = matched_project {
        push_hw(proj.name.clone());
        for term in proj.glossary.iter().take(24) {
            push_hw(term.clone());
        }
    }

    // 4. Compact personal style + app profile + active project context hint
    let mut hint_parts: Vec<String> = Vec::new();
    if let Some(ctx) = app_context {
        if let Some((app_key, _disp, _, _, _)) = classify_app_context(ctx) {
            if let Some(prof) = store
                .app_profiles
                .iter()
                .find(|p| p.enabled && p.app_key == app_key)
            {
                let mut app_bits = vec![
                    prof.tone_hint.as_str(),
                    prof.punctuation_pref.as_str(),
                    prof.formatting_pref.as_str(),
                ];
                if !prof.custom_instruction.trim().is_empty() {
                    app_bits.push(prof.custom_instruction.trim());
                }
                hint_parts.push(format!(
                    "应用({})偏好: {}",
                    prof.display_name,
                    app_bits
                        .into_iter()
                        .filter(|s| !s.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join("；")
                ));
            }
        }
    }

    if let Some(proj) = matched_project {
        if !proj.recent_context.trim().is_empty() {
            let clip: String = proj.recent_context.trim().chars().take(100).collect();
            hint_parts.push(format!("项目「{}」上下文: {}", proj.name, clip));
        }
    }

    let mut global_bits = Vec::new();
    if store.style_profile.avoid_trailing_period_in_chat {
        global_bits.push("聊天句末省略句号");
    }
    if store.style_profile.prefer_bullet_lists_for_long {
        global_bits.push("长句优选编号列表");
    }
    if store.style_profile.prefer_arabic_numbers {
        global_bits.push("数字用阿拉伯数字");
    }
    if store.style_profile.prefer_cjk_latin_spacing {
        global_bits.push("中英文间留空格");
    }
    if !store.style_profile.custom_notes.trim().is_empty() {
        global_bits.push(store.style_profile.custom_notes.trim());
    }
    if !global_bits.is_empty() {
        hint_parts.push(format!("个人习惯: {}", global_bits.join("、")));
    }

    let memory_prompt_hint = if hint_parts.is_empty() {
        None
    } else {
        let joined = hint_parts.join("\n");
        Some(joined.chars().take(360).collect())
    };

    DictationMemoryContext {
        extra_hotwords,
        memory_prompt_hint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_projects::{ProjectActionItem, ProjectHighlight};

    fn make_entry(date: &str, polished: &str, app_context: &str) -> StoredLogEntry {
        StoredLogEntry {
            id: format!("id_{date}_{}", polished.len()),
            date: date.to_string(),
            time: "10:00:00".to_string(),
            mode_label: "极速".to_string(),
            template_label: "智能".to_string(),
            model: "Qwen3.5-4B".to_string(),
            duration_ms: Some(150),
            raw_text: polished.to_string(),
            polished_text: polished.to_string(),
            delivery_status: "已粘贴".to_string(),
            app_context: app_context.to_string(),
            edited: false,
        }
    }

    #[test]
    fn manual_edit_learns_correction_rule_style_and_proper_noun() {
        let mut store = PersonalMemoryStore::default();
        let entry = make_entry("2026-12-13", "今天测试时音输入法的表现。", "WeChat · 产品群");
        let sum = learn_from_manual_edit(
            &mut store,
            &entry,
            "今天测试 ShionType 的表现",
        );

        assert!(!sum.learned_rules.is_empty());
        assert!(store
            .correction_rules
            .iter()
            .any(|r| r.wrong == "时音输入法" && r.right == "ShionType" && r.status == MemoryItemStatus::Active));
        assert!(store
            .discovered_terms
            .iter()
            .any(|t| t.term == "ShionType" && t.status == MemoryItemStatus::Active));
        assert!(store.style_profile.avoid_trailing_period_in_chat);
        assert!(store.style_profile.prefer_cjk_latin_spacing);
        assert!(store.app_profiles.iter().any(|a| a.app_key == "wechat"));
    }

    #[test]
    fn lower_confidence_correction_starts_pending_and_promotes_on_repeat() {
        let mut store = PersonalMemoryStore::default();
        let e1 = make_entry("2026-12-13", "我们决定本周五推出这个新方案吧。", "");
        let _ = learn_from_manual_edit(&mut store, &e1, "我们决定本周五发布上线这个新方案吧。");
        let pending_rule = store
            .correction_rules
            .iter()
            .find(|r| r.wrong == "推出" && r.right == "发布上线")
            .unwrap();
        assert_eq!(pending_rule.status, MemoryItemStatus::Pending);

        // Repeat same manual correction -> auto-promotes to Active (Option A)
        let e2 = make_entry("2026-12-13", "明天准备推出新版。", "");
        let _ = learn_from_manual_edit(&mut store, &e2, "明天准备发布上线新版。");
        let active_rule = store
            .correction_rules
            .iter()
            .find(|r| r.wrong == "推出" && r.right == "发布上线")
            .unwrap();
        assert_eq!(active_rule.status, MemoryItemStatus::Active);
        assert_eq!(active_rule.occurrences, 2);
    }

    #[test]
    fn ingests_project_glossary_multi_day_terms_and_builds_dictation_context() {
        let mut store = PersonalMemoryStore::default();
        let day1_sum = DailyProjectSummary {
            date: "2026-12-12".to_string(),
            source_entry_count: 2,
            source_fingerprint: "fp1".to_string(),
            generated_at: "2026-12-12 20:00:00".to_string(),
            keywords: vec!["ShionType".to_string(), "DPAPI".to_string()],
            overview: "完成密钥加密".to_string(),
            projects: vec![ProjectHighlight {
                name: "ShionType v0.9.6".to_string(),
                summary: "推进 DPAPI 加密与 FactGuard 模块".to_string(),
                actions: vec![ProjectActionItem {
                    detail: "实现 FactGuard 与 PersonalMemory".to_string(),
                    timestamps: vec!["10:00".to_string()],
                }],
            }],
            misc_items: vec![],
        };
        let day1_entries = vec![
            make_entry("2026-12-12", "继续完善 ShionType 的 FactGuard 模块", "Cursor · fact_guard.rs"),
            make_entry("2026-12-12", "调试 DPAPI 加密逻辑", "Cursor · secrets.rs"),
        ];
        ingest_daily_summary(&mut store, Some(&day1_sum), &day1_entries);

        // Day 2 reinforces multi-day term & updates project memory
        let day2_sum = DailyProjectSummary {
            date: "2026-12-13".to_string(),
            source_entry_count: 1,
            source_fingerprint: "fp2".to_string(),
            generated_at: "2026-12-13 20:00:00".to_string(),
            keywords: vec!["DPAPI".to_string()],
            overview: "联调验证".to_string(),
            projects: vec![ProjectHighlight {
                name: "ShionType v0.9.6".to_string(),
                summary: "完成 PersonalMemory 联调".to_string(),
                actions: vec![],
            }],
            misc_items: vec![],
        };
        let day2_entries = vec![make_entry("2026-12-13", "DPAPI 验证通过", "Cursor · lib.rs")];
        ingest_daily_summary(&mut store, Some(&day2_sum), &day2_entries);

        assert!(store
            .discovered_terms
            .iter()
            .any(|t| t.term == "DPAPI" && t.days_seen.len() == 2 && t.status == MemoryItemStatus::Active));
        let proj = store
            .project_memories
            .iter()
            .find(|p| p.name == "ShionType v0.9.6")
            .unwrap();
        assert!(proj.glossary.iter().any(|g| g == "FactGuard"));

        store.active_focus_project = Some("ShionType v0.9.6".to_string());
        upsert_correction_rule(&mut store, "石音", "ShionType", 0.9, "manual", None, true);

        let ctx = build_dictation_memory_context(
            &store,
            Some("Cursor · main.rs"),
            "测试石音的 FactGuard",
        );
        assert!(ctx.extra_hotwords.iter().any(|h| h == "ShionType <= 石音"));
        assert!(ctx.extra_hotwords.iter().any(|h| h == "FactGuard"));
        let hint = ctx.memory_prompt_hint.unwrap();
        assert!(hint.contains("Cursor IDE"));
        assert!(hint.contains("ShionType v0.9.6"));
    }

    #[test]
    fn high_frequency_terms_auto_activate_without_manual_adoption() {
        let mut store = PersonalMemoryStore::default();
        let e1 = make_entry("2026-12-14", "使用 FactGuard 校验 WhisperTurbo 的参数", "Cursor · lib.rs");
        assert!(observe_dictation_entry(&mut store, &e1));
        assert!(store
            .discovered_terms
            .iter()
            .any(|t| t.term == "FactGuard" && t.status == MemoryItemStatus::Active));
        assert!(store
            .discovered_terms
            .iter()
            .any(|t| t.term == "WhisperTurbo" && t.status == MemoryItemStatus::Active));

        // Legacy pending items normalize automatically on load
        store.discovered_terms.push(DiscoveredTerm {
            id: "legacy_pending".to_string(),
            term: "LegacyTerm".to_string(),
            category: "专有名词".to_string(),
            frequency: 2,
            days_seen: vec!["2026-12-10".to_string()],
            confidence: 0.72,
            status: MemoryItemStatus::Pending,
            updated_at: "2026-12-10 10:00:00".to_string(),
        });
        normalize_loaded_memory(&mut store);
        assert_eq!(
            store
                .discovered_terms
                .iter()
                .find(|t| t.id == "legacy_pending")
                .unwrap()
                .status,
            MemoryItemStatus::Active
        );
    }

    #[test]
    fn external_candidates_respect_dismissed_and_promote_next_day_by_tier() {
        let mut store = PersonalMemoryStore::default();
        let cands = vec![
            ExternalCorrectionCandidate {
                wrong: "时英".to_string(),
                right: "时音".to_string(),
                confidence: 0.88,
                auto_approve_eligible: true,
            },
            ExternalCorrectionCandidate {
                wrong: "接口调整".to_string(),
                right: "界面微调".to_string(),
                confidence: 0.72,
                auto_approve_eligible: false,
            },
            ExternalCorrectionCandidate {
                wrong: "克劳德".to_string(),
                right: "Claude".to_string(),
                confidence: 0.91,
                auto_approve_eligible: true,
            },
        ];

        let added = record_external_edit_candidates(
            &mut store,
            &cands[..2],
            Some("WeChat · ZhangSan"),
            "2026-12-14",
        );
        assert_eq!(added.len(), 2);
        assert!(store
            .correction_rules
            .iter()
            .all(|r| r.status == MemoryItemStatus::Pending));

        // Dismissed rule stays suppressed even if captured again
        store
            .correction_rules
            .iter_mut()
            .find(|r| r.wrong == "接口调整")
            .unwrap()
            .status = MemoryItemStatus::Dismissed;
        let retry = record_external_edit_candidates(
            &mut store,
            &cands[1..2],
            Some("WeChat · ZhangSan"),
            "2026-12-14",
        );
        assert!(retry.is_empty());

        // Same-day candidate stays Pending; yesterday's high-confidence promotes on rollover
        let today_added = record_external_edit_candidates(
            &mut store,
            &cands[2..3],
            Some("Cursor · main.rs"),
            "2026-12-15",
        );
        assert_eq!(today_added.len(), 1);

        let low_yesterday = vec![ExternalCorrectionCandidate {
            wrong: "梳理".to_string(),
            right: "整理".to_string(),
            confidence: 0.72,
            auto_approve_eligible: false,
        }];
        record_external_edit_candidates(&mut store, &low_yesterday, None, "2026-12-14");

        let promoted = auto_promote_expired_pending_rules(&mut store, "2026-12-15");
        assert_eq!(promoted, 1);

        let shion = store
            .correction_rules
            .iter()
            .find(|r| r.wrong == "时英")
            .unwrap();
        assert_eq!(shion.status, MemoryItemStatus::Active);
        assert!(shion.auto_approved);

        let claude = store
            .correction_rules
            .iter()
            .find(|r| r.wrong == "克劳德")
            .unwrap();
        assert_eq!(claude.status, MemoryItemStatus::Pending);
        assert!(!claude.auto_approved);

        let low = store
            .correction_rules
            .iter()
            .find(|r| r.wrong == "梳理")
            .unwrap();
        assert_eq!(low.status, MemoryItemStatus::Pending);

        // Second occurrence upgrades low-confidence candidate to auto_approve_eligible
        record_external_edit_candidates(&mut store, &low_yesterday, None, "2026-12-15");
        assert!(store
            .correction_rules
            .iter()
            .find(|r| r.wrong == "梳理")
            .unwrap()
            .auto_approve_eligible);

        // Disabled auto_learn blocks both ingestion and auto-promotion
        store.style_profile.auto_learn_enabled = false;
        assert!(record_external_edit_candidates(&mut store, &cands[2..3], None, "2026-12-14").is_empty());
        assert_eq!(auto_promote_expired_pending_rules(&mut store, "2026-12-16"), 0);
    }
}
