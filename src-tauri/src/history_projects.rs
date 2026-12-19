use crate::llm::{
    compose_system_prompt, default_system_prompts, is_legacy_or_default_history_prompt,
    send_json_completion_via_endpoint, strip_thinking_tags, LlmEndpoint,
};
use crate::vault::StoredLogEntry;
use chrono::Local;
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::Notify;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectActionItem {
    pub detail: String,
    pub timestamps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectHighlight {
    pub name: String,
    pub summary: String,
    pub actions: Vec<ProjectActionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MiscHighlight {
    pub detail: String,
    pub timestamps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyProjectSummary {
    pub date: String,
    pub source_entry_count: usize,
    pub source_fingerprint: String,
    pub generated_at: String,
    pub keywords: Vec<String>,
    pub overview: String,
    pub projects: Vec<ProjectHighlight>,
    pub misc_items: Vec<MiscHighlight>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineDayNode {
    pub date: String,
    pub entry_count: usize,
    pub summarized: bool,
    pub keywords: Vec<String>,
    pub overview: String,
    pub project_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayReviewDetail {
    pub date: String,
    pub summary: Option<DailyProjectSummary>,
    pub entries: Vec<StoredLogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryWorkerStatus {
    /// `"idle" | "running" | "paused_busy" | "waiting_llm"`
    pub state: String,
    pub active_date: Option<String>,
    pub message: String,
}

impl HistoryWorkerStatus {
    pub fn idle(msg: impl Into<String>) -> Self {
        Self {
            state: "idle".to_string(),
            active_date: None,
            message: msg.into(),
        }
    }

    pub fn running(date: &str) -> Self {
        Self {
            state: "running".to_string(),
            active_date: Some(date.to_string()),
            message: format!("后台静默整理中 ({date})"),
        }
    }

    pub fn paused_busy() -> Self {
        Self {
            state: "paused_busy".to_string(),
            active_date: None,
            message: "检测到前景语音/会议使用，后台整理已暂停让路".to_string(),
        }
    }
}

fn value_to_lossy_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn de_string_or_null<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(val.as_ref().map(value_to_lossy_string).unwrap_or_default())
}

fn de_string_vec_lenient<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(v) = val else {
        return Ok(Vec::new());
    };
    match v {
        serde_json::Value::Array(arr) => Ok(arr
            .iter()
            .filter_map(|item| {
                if item.is_null() {
                    None
                } else {
                    let s = value_to_lossy_string(item).trim().to_string();
                    (!s.is_empty()).then_some(s)
                }
            })
            .collect()),
        serde_json::Value::String(s) => Ok(s
            .split(['，', ',', '、', ';', '；'])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()),
        _ => Ok(Vec::new()),
    }
}

fn de_vec_or_null<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(v) = val else {
        return Ok(Vec::new());
    };
    match v {
        serde_json::Value::Array(arr) => Ok(arr
            .into_iter()
            .filter(|item| !item.is_null())
            .filter_map(|item| serde_json::from_value::<T>(item).ok())
            .collect()),
        serde_json::Value::Object(_) => Ok(serde_json::from_value::<T>(v).into_iter().collect()),
        _ => Ok(Vec::new()),
    }
}

#[derive(Debug, Deserialize)]
struct RawLlmAction {
    #[serde(default, deserialize_with = "de_string_or_null")]
    detail: String,
    #[serde(default, deserialize_with = "de_string_vec_lenient")]
    timestamps: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawLlmProject {
    #[serde(default, deserialize_with = "de_string_or_null")]
    name: String,
    #[serde(default, deserialize_with = "de_string_or_null")]
    summary: String,
    #[serde(default, deserialize_with = "de_vec_or_null")]
    actions: Vec<RawLlmAction>,
}

#[derive(Debug, Deserialize)]
struct RawLlmMisc {
    #[serde(default, deserialize_with = "de_string_or_null")]
    detail: String,
    #[serde(default, deserialize_with = "de_string_vec_lenient")]
    timestamps: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawLlmDailySummary {
    #[serde(default, deserialize_with = "de_string_vec_lenient")]
    keywords: Vec<String>,
    #[serde(default, deserialize_with = "de_string_or_null")]
    overview: String,
    #[serde(default, deserialize_with = "de_vec_or_null")]
    projects: Vec<RawLlmProject>,
    #[serde(default, deserialize_with = "de_vec_or_null")]
    misc_items: Vec<RawLlmMisc>,
}

pub fn compute_entries_fingerprint(entries: &[StoredLogEntry]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(entries.len().to_le_bytes());
    for e in entries {
        hasher.update(e.id.as_bytes());
        hasher.update(b"|");
        hasher.update(e.time.as_bytes());
        hasher.update(b"|");
        hasher.update(e.polished_text.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JsonContainer {
    ObjectExpectKeyOrEnd,
    ObjectAfterKey,
    ObjectExpectValue,
    ObjectAfterValue,
    ArrayExpectValOrEnd,
    ArrayAfterValue,
}

fn next_non_ws(chars: &[char], mut idx: usize) -> Option<usize> {
    while idx < chars.len() && chars[idx].is_whitespace() {
        idx += 1;
    }
    (idx < chars.len()).then_some(idx)
}

fn looks_like_json_key_colon(chars: &[char], quote_pos: usize) -> bool {
    if !matches!(chars.get(quote_pos), Some('"' | '“')) {
        return false;
    }
    let limit = chars.len().min(quote_pos + 56);
    let mut j = quote_pos + 1;
    while j < limit {
        let ch = chars[j];
        if matches!(ch, '\r' | '\n' | '{' | '}' | '[' | ']') {
            return false;
        }
        if ch == '\\' {
            j += 2;
            continue;
        }
        if matches!(ch, '"' | '”') {
            let key_len = j - (quote_pos + 1);
            if !(1..=48).contains(&key_len) {
                return false;
            }
            return next_non_ws(chars, j + 1)
                .map(|ni| matches!(chars[ni], ':' | '：'))
                .unwrap_or(false);
        }
        j += 1;
    }
    false
}

fn looks_like_closing_quote(
    chars: &[char],
    quote_pos: usize,
    top: Option<JsonContainer>,
) -> bool {
    let Some(ni) = next_non_ws(chars, quote_pos + 1) else {
        return true;
    };
    let next_ch = chars[ni];
    match top {
        Some(JsonContainer::ObjectExpectKeyOrEnd) => {
            matches!(next_ch, ':' | '：' | '}' | ',' | '，')
        }
        Some(JsonContainer::ArrayExpectValOrEnd) => match next_ch {
            ']' => next_non_ws(chars, ni + 1)
                .map(|after| {
                    matches!(chars[after], ',' | '，' | '}' | ']')
                        || (matches!(chars[after], '"' | '“')
                            && looks_like_json_key_colon(chars, after))
                })
                .unwrap_or(true),
            ',' | '，' => next_non_ws(chars, ni + 1)
                .map(|after| {
                    matches!(
                        chars[after],
                        '"' | '“' | ']' | '{' | '[' | '-' | '0'..='9' | 't' | 'f' | 'n'
                    )
                })
                .unwrap_or(true),
            _ => false,
        },
        Some(JsonContainer::ObjectExpectValue) | _ => match next_ch {
            '}' => next_non_ws(chars, ni + 1)
                .map(|after| {
                    matches!(chars[after], ',' | '，' | '}' | ']')
                        || (matches!(chars[after], '"' | '“')
                            && looks_like_json_key_colon(chars, after))
                })
                .unwrap_or(true),
            ',' | '，' => next_non_ws(chars, ni + 1)
                .map(|after| {
                    chars[after] == '}'
                        || (matches!(chars[after], '"' | '“')
                            && looks_like_json_key_colon(chars, after))
                })
                .unwrap_or(true),
            '"' | '“' => looks_like_json_key_colon(chars, ni),
            _ => false,
        },
    }
}

fn advance_container_after_value(stack: &mut Vec<JsonContainer>) {
    if let Some(top) = stack.last_mut() {
        *top = match *top {
            JsonContainer::ObjectExpectKeyOrEnd => JsonContainer::ObjectAfterKey,
            JsonContainer::ObjectExpectValue => JsonContainer::ObjectAfterValue,
            JsonContainer::ArrayExpectValOrEnd => JsonContainer::ArrayAfterValue,
            other => other,
        };
    }
}

fn trim_trailing_commas_and_ws(out: &mut String) {
    loop {
        while out.ends_with(|c: char| c.is_ascii_whitespace()) {
            out.pop();
        }
        if out.ends_with(',') {
            out.pop();
        } else {
            break;
        }
    }
}

/// Deterministic repair for common LLM JSON formatting mistakes:
/// unescaped inner ASCII double quotes, unescaped Windows backslashes,
/// raw control/newline chars in strings, trailing or missing commas,
/// full-width Chinese punctuation outside strings, and truncated tails.
fn repair_llm_json(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() + 32);
    let mut stack: Vec<JsonContainer> = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];
        if in_string {
            if escaped {
                escaped = false;
                if c == '"' && looks_like_closing_quote(&chars, i, stack.last().copied()) {
                    out.push_str(r#"\\""#);
                    in_string = false;
                    advance_container_after_value(&mut stack);
                } else if matches!(c, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') {
                    out.push('\\');
                    out.push(c);
                } else if c == 'u'
                    && i + 4 < chars.len()
                    && chars[i + 1..=i + 4].iter().all(|h| h.is_ascii_hexdigit())
                {
                    out.push('\\');
                    out.push('u');
                } else {
                    out.push_str(r"\\");
                    out.push(c);
                }
                i += 1;
                continue;
            }

            match c {
                '\\' => {
                    escaped = true;
                    i += 1;
                }
                '\n' => {
                    out.push_str(r"\n");
                    i += 1;
                }
                '\r' => {
                    out.push_str(r"\r");
                    i += 1;
                }
                '\t' => {
                    out.push_str(r"\t");
                    i += 1;
                }
                c if (c as u32) < 0x20 => {
                    out.push(' ');
                    i += 1;
                }
                '"' => {
                    if looks_like_closing_quote(&chars, i, stack.last().copied()) {
                        out.push('"');
                        in_string = false;
                        advance_container_after_value(&mut stack);
                    } else {
                        out.push_str(r#"\""#);
                    }
                    i += 1;
                }
                '”' if looks_like_closing_quote(&chars, i, stack.last().copied()) => {
                    out.push('"');
                    in_string = false;
                    advance_container_after_value(&mut stack);
                    i += 1;
                }
                other => {
                    out.push(other);
                    i += 1;
                }
            }
            continue;
        }

        // Outside string
        if c == '/' && i + 1 < chars.len() {
            if chars[i + 1] == '/' {
                i += 2;
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            if chars[i + 1] == '*' {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
                continue;
            }
        }

        if c.is_whitespace() {
            out.push(c);
            i += 1;
            continue;
        }

        match c {
            '"' | '“' | '”' => {
                match stack.last().copied() {
                    Some(JsonContainer::ObjectAfterValue) => {
                        out.push(',');
                        if let Some(top) = stack.last_mut() {
                            *top = JsonContainer::ObjectExpectKeyOrEnd;
                        }
                    }
                    Some(JsonContainer::ArrayAfterValue) => {
                        out.push(',');
                        if let Some(top) = stack.last_mut() {
                            *top = JsonContainer::ArrayExpectValOrEnd;
                        }
                    }
                    _ => {}
                }
                out.push('"');
                in_string = true;
                escaped = false;
                i += 1;
            }
            ':' | '：' => {
                if stack.last().copied() == Some(JsonContainer::ObjectAfterKey) {
                    if let Some(top) = stack.last_mut() {
                        *top = JsonContainer::ObjectExpectValue;
                    }
                    out.push(':');
                }
                i += 1;
            }
            ',' | '，' => {
                match stack.last_mut() {
                    Some(top @ JsonContainer::ObjectAfterValue) => {
                        *top = JsonContainer::ObjectExpectKeyOrEnd;
                        out.push(',');
                    }
                    Some(top @ JsonContainer::ArrayAfterValue) => {
                        *top = JsonContainer::ArrayExpectValOrEnd;
                        out.push(',');
                    }
                    _ => {}
                }
                i += 1;
            }
            '{' => {
                if matches!(
                    stack.last().copied(),
                    Some(JsonContainer::ObjectAfterValue | JsonContainer::ArrayAfterValue)
                ) {
                    out.push(',');
                }
                out.push('{');
                stack.push(JsonContainer::ObjectExpectKeyOrEnd);
                i += 1;
            }
            '[' => {
                if matches!(
                    stack.last().copied(),
                    Some(JsonContainer::ObjectAfterValue | JsonContainer::ArrayAfterValue)
                ) {
                    out.push(',');
                }
                out.push('[');
                stack.push(JsonContainer::ArrayExpectValOrEnd);
                i += 1;
            }
            '}' => {
                trim_trailing_commas_and_ws(&mut out);
                match stack.last().copied() {
                    Some(JsonContainer::ObjectAfterKey) => {
                        out.push_str(":null");
                    }
                    Some(JsonContainer::ObjectExpectValue)
                        if out.trim_end().ends_with(':') =>
                    {
                        out.push_str("null");
                    }
                    _ => {}
                }
                while let Some(top) = stack.pop() {
                    if matches!(
                        top,
                        JsonContainer::ObjectExpectKeyOrEnd
                            | JsonContainer::ObjectAfterKey
                            | JsonContainer::ObjectExpectValue
                            | JsonContainer::ObjectAfterValue
                    ) {
                        break;
                    }
                }
                out.push('}');
                advance_container_after_value(&mut stack);
                if stack.is_empty() {
                    break;
                }
                i += 1;
            }
            ']' => {
                trim_trailing_commas_and_ws(&mut out);
                if matches!(
                    stack.last().copied(),
                    Some(JsonContainer::ArrayExpectValOrEnd | JsonContainer::ArrayAfterValue)
                ) {
                    stack.pop();
                }
                out.push(']');
                advance_container_after_value(&mut stack);
                if stack.is_empty() {
                    break;
                }
                i += 1;
            }
            't' | 'f' | 'n' | '-' | '0'..='9' => {
                if matches!(
                    stack.last().copied(),
                    Some(JsonContainer::ObjectAfterValue | JsonContainer::ArrayAfterValue)
                ) {
                    out.push(',');
                }
                out.push(c);
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '+' | '-') {
                        out.push(ch);
                        i += 1;
                    } else {
                        break;
                    }
                }
                advance_container_after_value(&mut stack);
            }
            _ => {
                i += 1;
            }
        }
    }

    if in_string {
        out.push('"');
        advance_container_after_value(&mut stack);
    }

    trim_trailing_commas_and_ws(&mut out);
    match stack.last().copied() {
        Some(JsonContainer::ObjectAfterKey) => {
            out.push_str(":null");
            if let Some(top) = stack.last_mut() {
                *top = JsonContainer::ObjectAfterValue;
            }
        }
        Some(JsonContainer::ObjectExpectValue) if out.trim_end().ends_with(':') => {
            out.push_str("null");
            if let Some(top) = stack.last_mut() {
                *top = JsonContainer::ObjectAfterValue;
            }
        }
        _ => {}
    }

    while let Some(container) = stack.pop() {
        trim_trailing_commas_and_ws(&mut out);
        match container {
            JsonContainer::ObjectExpectKeyOrEnd
            | JsonContainer::ObjectAfterKey
            | JsonContainer::ObjectExpectValue
            | JsonContainer::ObjectAfterValue => out.push('}'),
            JsonContainer::ArrayExpectValOrEnd | JsonContainer::ArrayAfterValue => out.push(']'),
        }
    }

    out
}

fn extract_json_candidates(raw: &str) -> Vec<&str> {
    let trimmed = raw.trim();
    let after_think = if let Some(end) = trimmed.rfind("</think>") {
        trimmed[end + "</think>".len()..].trim()
    } else {
        trimmed
    };

    let unfenced = if let Some(start) = after_think.find("```") {
        let after = &after_think[start + 3..];
        let body_start = match (after.find('\n'), after.find('{')) {
            (Some(nl), Some(br)) if nl < br => nl + 1,
            (Some(nl), None) => nl + 1,
            _ => 0,
        };
        let rest = &after[body_start..];
        if let Some(end) = rest.find("```") {
            rest[..end].trim()
        } else {
            rest.trim()
        }
    } else {
        after_think
    };

    let mut out = Vec::new();

    if let Some(first_l) = unfenced.find('{') {
        if let Some(last_r) = unfenced.rfind('}') {
            if last_r >= first_l {
                let s = &unfenced[first_l..=last_r];
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        let open_tail = &unfenced[first_l..];
        if !out.contains(&open_tail) {
            out.push(open_tail);
        }
        for (idx, ch) in unfenced.char_indices() {
            if ch != '{' || idx == first_l {
                continue;
            }
            let tail = &unfenced[idx..];
            if tail.contains("\"keywords\"")
                || tail.contains("\"overview\"")
                || tail.contains("\"projects\"")
            {
                if let Some(last_r) = unfenced.rfind('}') {
                    if last_r >= idx {
                        let s = &unfenced[idx..=last_r];
                        if !out.contains(&s) {
                            out.push(s);
                        }
                    }
                }
                if !out.contains(&tail) {
                    out.push(tail);
                }
            }
        }
    }

    if out.is_empty() && !unfenced.is_empty() {
        out.push(unfenced);
    }
    out
}

fn parsed_summary_has_content(p: &RawLlmDailySummary) -> bool {
    !p.keywords.is_empty()
        || !p.overview.trim().is_empty()
        || !p.projects.is_empty()
        || !p.misc_items.is_empty()
}

fn parse_raw_summary_resilient(raw_llm_output: &str) -> Result<RawLlmDailySummary, String> {
    let clean = strip_thinking_tags(raw_llm_output);
    let candidates = extract_json_candidates(&clean);
    let mut first_err: Option<String> = None;
    let mut empty_fallback: Option<RawLlmDailySummary> = None;

    for cand in &candidates {
        match serde_json::from_str::<RawLlmDailySummary>(cand) {
            Ok(p) => {
                if parsed_summary_has_content(&p) {
                    return Ok(p);
                }
                if empty_fallback.is_none() {
                    empty_fallback = Some(p);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e.to_string());
                }
            }
        }
    }

    for cand in &candidates {
        let repaired = repair_llm_json(cand);
        if let Ok(p) = serde_json::from_str::<RawLlmDailySummary>(&repaired) {
            if parsed_summary_has_content(&p) {
                return Ok(p);
            }
            if empty_fallback.is_none() {
                empty_fallback = Some(p);
            }
        }
    }

    if let Some(empty) = empty_fallback {
        return Ok(empty);
    }

    Err(format!(
        "解析历史项目总结 JSON 失败: {}",
        first_err.unwrap_or_else(|| "未找到有效 JSON 对象".to_string())
    ))
}

fn filter_valid_timestamps(raw_ts: &[String], valid_ts: &HashSet<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for ts in raw_ts {
        let norm = ts.trim().trim_matches(|c| c == '[' || c == ']').to_string();
        if valid_ts.contains(&norm) && seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    out
}

pub fn parse_and_validate_summary(
    raw_llm_output: &str,
    date: &str,
    entries: &[StoredLogEntry],
) -> Result<DailyProjectSummary, String> {
    let parsed = parse_raw_summary_resilient(raw_llm_output)?;

    let valid_ts: HashSet<String> = entries.iter().map(|e| e.time.trim().to_string()).collect();

    let mut kw_seen = HashSet::new();
    let mut keywords = Vec::new();
    for kw in parsed.keywords {
        let trimmed = kw.trim().chars().take(14).collect::<String>();
        if !trimmed.is_empty() && kw_seen.insert(trimmed.clone()) {
            keywords.push(trimmed);
            if keywords.len() >= 6 {
                break;
            }
        }
    }

    let mut projects = Vec::new();
    for p in parsed.projects {
        let name = p.name.trim().to_string();
        let summary = p.summary.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let mut actions = Vec::new();
        for a in p.actions {
            let detail = a.detail.trim().to_string();
            if detail.is_empty() {
                continue;
            }
            let timestamps = filter_valid_timestamps(&a.timestamps, &valid_ts);
            if !valid_ts.is_empty() && timestamps.is_empty() {
                continue;
            }
            actions.push(ProjectActionItem { detail, timestamps });
        }
        if actions.is_empty() && summary.is_empty() {
            continue;
        }
        if !valid_ts.is_empty() && actions.is_empty() {
            continue;
        }
        projects.push(ProjectHighlight {
            name,
            summary,
            actions,
        });
    }

    let mut misc_items = Vec::new();
    for m in parsed.misc_items {
        let detail = m.detail.trim().to_string();
        if detail.is_empty() {
            continue;
        }
        let timestamps = filter_valid_timestamps(&m.timestamps, &valid_ts);
        if !valid_ts.is_empty() && timestamps.is_empty() {
            continue;
        }
        misc_items.push(MiscHighlight { detail, timestamps });
    }

    let overview = {
        let o = parsed.overview.trim();
        if o.is_empty() {
            if projects.is_empty() {
                "当天主要为日常零碎口述或短口令记录，未形成明确独立项目进展。".to_string()
            } else {
                format!("当天共提炼 {} 个主要推进事项。", projects.len())
            }
        } else {
            o.to_string()
        }
    };

    Ok(DailyProjectSummary {
        date: date.to_string(),
        source_entry_count: entries.len(),
        source_fingerprint: compute_entries_fingerprint(entries),
        generated_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        keywords,
        overview,
        projects,
        misc_items,
    })
}

fn format_entries_for_prompt(date: &str, entries: &[StoredLogEntry]) -> String {
    let mut lines = Vec::with_capacity(entries.len() + 4);
    lines.push(format!("日期：{date}（共 {} 条语音转换记录）", entries.len()));
    lines.push("<entries>".to_string());
    let mut total_chars = 0usize;
    for e in entries {
        let body = if e.polished_text.trim().is_empty() {
            e.raw_text.trim()
        } else {
            e.polished_text.trim()
        };
        let normalized = body.replace('\n', " ");
        let clipped: String = normalized.chars().take(420).collect();
        let app_ctx: String = e.app_context.trim().chars().take(24).collect();
        let label = if app_ctx.is_empty() {
            e.mode_label.trim().to_string()
        } else {
            format!("{} · {}", e.mode_label.trim(), app_ctx)
        };
        let line = format!("[{}] ({}) {}", e.time.trim(), label, clipped);
        total_chars += line.chars().count();
        lines.push(line);
        if total_chars >= 7600 {
            break;
        }
    }
    lines.push("</entries>".to_string());
    lines.join("\n")
}

pub async fn summarize_day_entries(
    endpoint: &LlmEndpoint,
    custom_prompt: &str,
    date: &str,
    entries: &[StoredLogEntry],
    cancel_notify: Option<Arc<Notify>>,
) -> Result<DailyProjectSummary, String> {
    if entries.is_empty() {
        return Err("当天暂无可整理的转换记录".to_string());
    }

    let defaults = default_system_prompts();
    let guardrail_suffix = "\
【强约束输出格式（不可违背）】\n\
1. 只能输出合法的 JSON 对象，不要输出任何额外说明或 Markdown 以外文字：\n\
{\"keywords\":[\"关键词1\",\"关键词2\"],\"overview\":\"1到3句当天总览\",\"projects\":[{\"name\":\"项目或事项名称\",\"summary\":\"一句进展概括\",\"actions\":[{\"detail\":\"具体做了什么\",\"timestamps\":[\"HH:MM:SS\"]}]}],\"misc_items\":[{\"detail\":\"闲聊/计算口令/测试语等零碎记录\",\"timestamps\":[\"HH:MM:SS\"]}]}\n\
2. keywords 提取 3 到 6 个极简短词（每个不超过 10 个字），适合悬停气泡展示。\n\
3. 若整天都没有实际工作项目，projects 返回空数组 []，绝不强行凑项目。\n\
4. 严禁脑补：每条结论都必须完全忠实于原文；每条 action 与 misc_item 的 timestamps 必须原样复制输入里存在的 [HH:MM:SS]，禁止编造时间点。\n\
5. 严格 JSON 语法：字符串内容中如需引号请用「」或“”代替，严禁出现未转义的英文双引号 \" 或反斜杠 \\，描述精炼简洁避免超长截断。";

    let effective_custom = if is_legacy_or_default_history_prompt(custom_prompt) {
        ""
    } else {
        custom_prompt
    };
    let system_prompt = compose_system_prompt(
        effective_custom,
        &defaults.history_projects,
        &[],
        None,
        Some(guardrail_suffix),
    );
    let user_prompt = format_entries_for_prompt(date, entries);

    let (content, _, _) = send_json_completion_via_endpoint(
        endpoint,
        &system_prompt,
        &user_prompt,
        0.1,
        Some(2048),
        90,
        cancel_notify.clone(),
    )
    .await?;

    match parse_and_validate_summary(&content, date, entries) {
        Ok(summary) => Ok(summary),
        Err(_) => {
            let retry_user_prompt = format!(
                "{user_prompt}\n\n【格式纠偏重试】上一次输出的 JSON 存在语法错误或被截断，请仅返回一个精简且严格合法的 JSON 对象，字段值内严禁出现未转义英文双引号 \" 或反斜杠 \\。"
            );
            let (retry_content, _, _) = send_json_completion_via_endpoint(
                endpoint,
                &system_prompt,
                &retry_user_prompt,
                0.2,
                Some(2048),
                90,
                cancel_notify,
            )
            .await?;
            parse_and_validate_summary(&retry_content, date, entries)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries() -> Vec<StoredLogEntry> {
        vec![
            StoredLogEntry {
                id: "1".to_string(),
                date: "2026-12-12".to_string(),
                time: "09:15:30".to_string(),
                mode_label: "极速模式".to_string(),
                template_label: "极速顺句".to_string(),
                model: "Qwen3.5-4B".to_string(),
                duration_ms: Some(410),
                raw_text: "发货仓盘点今天核对完高周转区".to_string(),
                polished_text: "发货仓盘点今天核对完高周转区。".to_string(),
                delivery_status: "选区覆盖".to_string(),
                app_context: String::new(),
                edited: false,
            },
            StoredLogEntry {
                id: "2".to_string(),
                date: "2026-12-12".to_string(),
                time: "14:20:05".to_string(),
                mode_label: "极速模式".to_string(),
                template_label: "算式扩展".to_string(),
                model: "本地计算".to_string(),
                duration_ms: Some(10),
                raw_text: "10加21等于".to_string(),
                polished_text: "10 + 21 = 31".to_string(),
                delivery_status: "选区覆盖".to_string(),
                app_context: String::new(),
                edited: false,
            },
        ]
    }

    #[test]
    fn fingerprint_changes_only_when_entries_change() {
        let a = sample_entries();
        let mut b = sample_entries();
        assert_eq!(compute_entries_fingerprint(&a), compute_entries_fingerprint(&b));
        b[0].polished_text.push('!');
        assert_ne!(compute_entries_fingerprint(&a), compute_entries_fingerprint(&b));
    }

    #[test]
    fn parse_summary_strips_think_fences_and_rejects_hallucinated_timestamps() {
        let entries = sample_entries();
        let llm_out = r#"<think>internal reasoning</think>
```json
{
  "keywords": ["发货仓盘点", "发货仓盘点", "高周转区", "日常算式"],
  "overview": "上午核对发货仓高周转区，下午做了简短算式口令。",
  "projects": [
    {
      "name": "发货仓盘点",
      "summary": "完成高周转区盘点核对",
      "actions": [
        {"detail": "核对完成高周转区库存", "timestamps": ["[09:15:30]", "23:59:59"]},
        {"detail": "编造的未发生事项", "timestamps": ["11:11:11"]}
      ]
    },
    {
      "name": "幻觉项目",
      "summary": "完全不存在的事情",
      "actions": [{"detail": "捏造结论", "timestamps": ["22:00:00"]}]
    }
  ],
  "misc_items": [
    {"detail": "快捷算式计算 10+21", "timestamps": ["14:20:05"]},
    {"detail": "假日常条", "timestamps": ["08:00:00"]}
  ]
}
```"#;

        let summary = parse_and_validate_summary(llm_out, "2026-12-12", &entries).unwrap();
        assert_eq!(summary.keywords, vec!["发货仓盘点", "高周转区", "日常算式"]);
        assert_eq!(summary.projects.len(), 1);
        assert_eq!(summary.projects[0].actions.len(), 1);
        assert_eq!(summary.projects[0].actions[0].timestamps, vec!["09:15:30"]);
        assert_eq!(summary.misc_items.len(), 1);
        assert_eq!(summary.misc_items[0].timestamps, vec!["14:20:05"]);
    }

    #[test]
    fn parse_summary_repairs_unescaped_quotes_backslashes_and_punctuation() {
        let entries = sample_entries();
        let malformed = r#"{"keywords":["同步输入中"，"盘点核对"],"overview":"修复 "同步输入中", 改为实时文字与路径 C:\Users\demo\Desktop\ShionType-Archive-Backup\ 问题。","projects":[{"name":"发货仓盘点","summary":"处理 "A", "B" 两个问题","actions":[{"detail":"打开 C:\Users\Desktop\", "timestamps":["09:15:30"],},]}],"misc_items":[{"detail":"日常算式记录" "timestamps":["14:20:05"]}]}"#;

        let summary = parse_and_validate_summary(malformed, "2026-12-12", &entries).unwrap();
        assert_eq!(summary.keywords, vec!["同步输入中", "盘点核对"]);
        assert!(summary.overview.contains("\"同步输入中\""));
        assert!(summary.overview.contains(r"C:\Users\demo\Desktop\ShionType-Archive-Backup\ 问题"));
        assert_eq!(summary.projects.len(), 1);
        assert!(summary.projects[0].summary.contains(r#""A", "B""#));
        assert_eq!(summary.projects[0].actions.len(), 1);
        assert!(summary.projects[0].actions[0].detail.contains("C:\\Users\\Desktop\\"));
        assert_eq!(summary.misc_items.len(), 1);
        assert_eq!(summary.misc_items[0].timestamps, vec!["14:20:05"]);
    }

    #[test]
    fn parse_summary_recovers_truncated_json_and_unclosed_fences() {
        let entries = sample_entries();

        let truncated_mid_string = r#"```json
{"keywords":["盘点","测试"],"overview":"上午完成高周转区核对。","projects":[{"name":"发货仓盘点","summary":"进行中","actions":[{"detail":"核对完高周转区","timestamps":["09:15:30"]}]}],"misc_items":[{"detail":"未说完的内容"#;
        let s1 = parse_and_validate_summary(truncated_mid_string, "2026-12-12", &entries).unwrap();
        assert_eq!(s1.projects.len(), 1);
        assert_eq!(s1.projects[0].actions[0].timestamps, vec!["09:15:30"]);

        let truncated_after_colon = r#"{"keywords":["盘点"],"overview":"总览。","projects":[{"name":"发货仓盘点","summary":"推进中","actions":[{"detail":"完成盘点","timestamps":["09:15:30"]}]}],"misc_items":[{"detail":"#;
        let s2 = parse_and_validate_summary(truncated_after_colon, "2026-12-12", &entries).unwrap();
        assert_eq!(s2.projects.len(), 1);

        let with_residual_think_and_prose = r#"这里是思考过程 {"ignore": true} </think>
下面给出结果：
{"keywords":["盘点"],"overview":"完成。","projects":[{"name":"发货仓盘点","summary":"完成","actions":[{"detail":"核对","timestamps":["09:15:30"]}]}],"misc_items":null}
以上是全部内容。"#;
        let s3 = parse_and_validate_summary(
            with_residual_think_and_prose,
            "2026-12-12",
            &entries,
        )
        .unwrap();
        assert_eq!(s3.projects.len(), 1);
        assert!(s3.misc_items.is_empty());
    }

    #[test]
    fn parse_summary_accepts_nulls_and_string_timestamps() {
        let entries = sample_entries();
        let lenient = r#"{"keywords":null,"overview":null,"projects":[{"name":"发货仓盘点","summary":null,"actions":[{"detail":"核对高周转区","timestamps":"09:15:30"}]}],"misc_items":null}"#;
        let summary = parse_and_validate_summary(lenient, "2026-12-12", &entries).unwrap();
        assert!(summary.keywords.is_empty());
        assert_eq!(summary.projects.len(), 1);
        assert_eq!(summary.projects[0].actions[0].timestamps, vec!["09:15:30"]);
    }

    #[test]
    fn format_entries_for_prompt_wraps_in_entries_tag_and_includes_app_context() {
        let mut entries = sample_entries();
        entries[0].app_context = "Cursor - ShionType 项目设置超长名称截断验证测试".to_string();
        let formatted = format_entries_for_prompt("2026-12-12", &entries);
        assert!(formatted.contains("日期：2026-12-12（共 2 条语音转换记录）"));
        assert!(formatted.contains("<entries>\n[09:15:30] (极速模式 · "));
        assert!(formatted.contains("[14:20:05] (极速模式) 10 + 21 = 31"));
        assert!(formatted.ends_with("\n</entries>"));
        let first_entry_line = formatted.lines().nth(2).unwrap();
        let app_prefix_start = first_entry_line.find(" · ").unwrap() + " · ".len();
        let app_prefix_end = first_entry_line[app_prefix_start..].find(')').unwrap() + app_prefix_start;
        assert_eq!(first_entry_line[app_prefix_start..app_prefix_end].chars().count(), 24);
    }
}
