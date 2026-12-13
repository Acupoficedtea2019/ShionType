use crate::llm::{
    compose_system_prompt, default_system_prompts, send_completion_via_endpoint,
    strip_thinking_tags, LlmEndpoint,
};
use crate::vault::StoredLogEntry;
use chrono::Local;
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

#[derive(Debug, Deserialize)]
struct RawLlmAction {
    #[serde(default)]
    detail: String,
    #[serde(default)]
    timestamps: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawLlmProject {
    #[serde(default)]
    name: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    actions: Vec<RawLlmAction>,
}

#[derive(Debug, Deserialize)]
struct RawLlmMisc {
    #[serde(default)]
    detail: String,
    #[serde(default)]
    timestamps: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawLlmDailySummary {
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    overview: String,
    #[serde(default)]
    projects: Vec<RawLlmProject>,
    #[serde(default)]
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

fn extract_json_object(raw: &str) -> &str {
    let trimmed = raw.trim();
    let unfenced = if let Some(start) = trimmed.find("```") {
        let after = &trimmed[start + 3..];
        let body_start = after.find('\n').map(|i| i + 1).unwrap_or(0);
        let rest = &after[body_start..];
        if let Some(end) = rest.find("```") {
            rest[..end].trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    if let (Some(l), Some(r)) = (unfenced.find('{'), unfenced.rfind('}')) {
        if r >= l {
            return &unfenced[l..=r];
        }
    }
    unfenced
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
    let clean = strip_thinking_tags(raw_llm_output);
    let json_slice = extract_json_object(&clean);
    let parsed: RawLlmDailySummary = serde_json::from_str(json_slice)
        .map_err(|e| format!("解析历史项目总结 JSON 失败: {e}"))?;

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
    let mut lines = Vec::with_capacity(entries.len() + 2);
    lines.push(format!("日期：{date}（共 {} 条语音转换记录）", entries.len()));
    let mut total_chars = 0usize;
    for e in entries {
        let body = if e.polished_text.trim().is_empty() {
            e.raw_text.trim()
        } else {
            e.polished_text.trim()
        };
        let normalized = body.replace('\n', " ");
        let clipped: String = normalized.chars().take(420).collect();
        let line = format!("[{}] ({}) {}", e.time.trim(), e.mode_label.trim(), clipped);
        total_chars += line.chars().count();
        lines.push(line);
        if total_chars >= 9000 {
            break;
        }
    }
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
4. 严禁脑补：每条结论都必须完全忠实于原文；每条 action 与 misc_item 的 timestamps 必须原样复制输入里存在的 [HH:MM:SS]，禁止编造时间点。";

    let system_prompt = compose_system_prompt(
        custom_prompt,
        &defaults.history_projects,
        &[],
        None,
        Some(guardrail_suffix),
    );
    let user_prompt = format_entries_for_prompt(date, entries);

    let (content, _, _) = send_completion_via_endpoint(
        endpoint,
        &system_prompt,
        &user_prompt,
        0.1,
        Some(1400),
        90,
        cancel_notify,
    )
    .await?;

    parse_and_validate_summary(&content, date, entries)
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
}
