use crate::domain::{AppConfig, DraftSegment, VoiceSnippet};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("config.json")
}

pub fn drafts_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("drafts")
}

fn resolve_workspace_subdir(name: &str, app_data_dir: Option<&Path>) -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("package.json").is_file() || cwd.join("docs").is_dir() {
            return cwd.join(name);
        }
        if let Some(parent) = cwd.parent() {
            if parent.join("package.json").is_file() || parent.join("docs").is_dir() {
                return parent.join(name);
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            for ancestor in exe_dir.ancestors().take(5) {
                if ancestor.join("package.json").is_file() || ancestor.join("docs").is_dir() {
                    return ancestor.join(name);
                }
            }
            if cfg!(target_os = "macos")
                || exe_dir.to_string_lossy().contains(".app/Contents/MacOS")
            {
                if let Some(data_dir) = app_data_dir {
                    return data_dir.join(name);
                }
            }
            return exe_dir.join(name);
        }
    }

    if let Some(data_dir) = app_data_dir {
        return data_dir.join(name);
    }

    PathBuf::from(name)
}

/// Resolve `<project_root>/logs` (or writable `app_data_dir/logs` inside packaged macOS `.app`).
pub fn resolve_logs_dir(app_data_dir: &Path) -> PathBuf {
    resolve_workspace_subdir("logs", Some(app_data_dir))
}

/// Resolve `<project_root>/meetings` (or writable `app_data_dir/meetings` inside packaged macOS `.app`).
pub fn resolve_meetings_dir(app_data_dir: &Path) -> PathBuf {
    resolve_workspace_subdir("meetings", Some(app_data_dir))
}

pub fn today_log_file_path(logs_dir: &Path) -> PathBuf {
    let date_str = Local::now().format("%Y-%m-%d").to_string();
    logs_dir.join(format!("{date_str}.md"))
}

#[derive(Debug, Clone, Default)]
pub struct ConversionLogEntry {
    pub mode_label: String,
    pub template_label: String,
    pub model: String,
    pub duration_ms: Option<u64>,
    pub raw_text: String,
    pub polished_text: String,
    pub delivery_status: String,
    pub app_context: String,
}

pub fn append_daily_markdown_log(
    logs_dir: &Path,
    entry: &ConversionLogEntry,
) -> Result<PathBuf, String> {
    fs::create_dir_all(logs_dir).map_err(|e| format!("create logs dir failed: {e}"))?;
    let date_str = Local::now().format("%Y-%m-%d").to_string();
    let time_str = Local::now().format("%H:%M:%S").to_string();
    let file_path = logs_dir.join(format!("{date_str}.md"));

    let needs_header = match fs::metadata(&file_path) {
        Ok(meta) => meta.len() == 0,
        Err(_) => true,
    };

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file_path)
        .map_err(|e| format!("open daily log file failed: {e}"))?;

    if needs_header {
        writeln!(file, "# ShionType 语音转换日志 ({date_str})\n")
            .map_err(|e| format!("write daily log header failed: {e}"))?;
    }

    let timing = entry
        .duration_ms
        .map(|ms| format!("{ms} ms"))
        .unwrap_or_else(|| "-".to_string());

    let app_line = if entry.app_context.trim().is_empty() {
        String::new()
    } else {
        format!("- **应用上下文**：{}\n", entry.app_context.replace('\n', " "))
    };

    writeln!(
        file,
        "## {time_str} · {} ({} · {} · {})\n- **原始转写**：{}\n- **整理结果**：{}\n{app_line}- **状态**：{}\n\n---",
        entry.mode_label,
        entry.template_label,
        entry.model,
        timing,
        entry.raw_text.replace('\n', " "),
        entry.polished_text.replace('\n', "  \n  "),
        entry.delivery_status
    )
    .map_err(|e| format!("write daily log entry failed: {e}"))?;

    Ok(file_path)
}

pub fn read_today_log(logs_dir: &Path) -> String {
    let path = today_log_file_path(logs_dir);
    fs::read_to_string(path).unwrap_or_default()
}

pub fn load_config(data_dir: &Path) -> AppConfig {
    let path = config_path(data_dir);
    let mut cfg = match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<AppConfig>(&raw).unwrap_or_default(),
        Err(_) => return AppConfig::default(),
    };
    let stored_key = cfg.cloud_api.api_key.trim().to_string();
    if !stored_key.is_empty() {
        if crate::secrets::is_encrypted_secret(&stored_key) {
            match crate::secrets::decrypt_cloud_api_key(&stored_key) {
                Ok(plain) => cfg.cloud_api.api_key = plain,
                Err(_) => cfg.cloud_api.api_key.clear(),
            }
        } else {
            // Migrate legacy plaintext API key on disk immediately to encrypted form.
            cfg.cloud_api.api_key = stored_key;
            let _ = save_config(data_dir, &cfg);
        }
    }
    cfg
}

pub fn save_config(data_dir: &Path, config: &AppConfig) -> Result<(), String> {
    fs::create_dir_all(data_dir).map_err(|e| format!("create data dir failed: {e}"))?;
    let path = config_path(data_dir);
    let mut to_store = config.clone();
    let raw_key = to_store.cloud_api.api_key.trim().to_string();
    if raw_key.is_empty() {
        crate::secrets::clear_stored_cloud_api_key();
        to_store.cloud_api.api_key.clear();
    } else {
        to_store.cloud_api.api_key = crate::secrets::encrypt_cloud_api_key(&raw_key)?;
    }
    let json = serde_json::to_string_pretty(&to_store)
        .map_err(|e| format!("serialize config failed: {e}"))?;
    fs::write(path, json).map_err(|e| format!("write config failed: {e}"))
}

pub fn append_draft_segment(
    data_dir: &Path,
    session_id: &str,
    segment: &DraftSegment,
) -> Result<(), String> {
    let dir = drafts_dir(data_dir);
    fs::create_dir_all(&dir).map_err(|e| format!("create drafts dir failed: {e}"))?;
    let safe_id: String = session_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let file_path = dir.join(format!("{safe_id}.jsonl"));
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(file_path)
        .map_err(|e| format!("open draft file failed: {e}"))?;
    let line = serde_json::to_string(segment).map_err(|e| format!("serialize segment failed: {e}"))?;
    writeln!(file, "{line}").map_err(|e| format!("write draft segment failed: {e}"))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GlossaryImportTarget {
    Auto,
    Hotwords,
    Snippets,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GlossaryImportResult {
    pub added_hotwords: usize,
    pub skipped_hotwords: usize,
    pub added_snippets: usize,
    pub updated_snippets: usize,
    pub ignored_lines: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedGlossary {
    pub hotwords: Vec<String>,
    pub snippets: Vec<VoiceSnippet>,
    pub ignored_lines: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveSection {
    Unknown,
    Hotwords,
    Snippets,
}

fn strip_inline_md(s: &str) -> String {
    let mut cur = s.trim();
    loop {
        let next = if cur.len() >= 4 && cur.starts_with("**") && cur.ends_with("**") {
            cur[2..cur.len() - 2].trim()
        } else if cur.len() >= 4 && cur.starts_with("__") && cur.ends_with("__") {
            cur[2..cur.len() - 2].trim()
        } else if cur.len() >= 2 && cur.starts_with('`') && cur.ends_with('`') {
            cur[1..cur.len() - 1].trim()
        } else {
            break;
        };
        cur = next;
    }
    cur.to_string()
}

fn unescape_snippet_content(raw: &str) -> String {
    raw.trim()
        .replace("\\n", "\n")
        .replace("\\|", "|")
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let no_spaces: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if no_spaces.len() < 3 {
        return false;
    }
    no_spaces.chars().all(|c| c == '-')
        || no_spaces.chars().all(|c| c == '*')
        || no_spaces.chars().all(|c| c == '_')
}

fn strip_list_prefix(trimmed: &str) -> (&str, Option<bool>) {
    for prefix in ["- [x] ", "- [X] ", "* [x] ", "* [X] "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return (rest.trim_start(), Some(true));
        }
    }
    for prefix in ["- [ ] ", "* [ ] "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return (rest.trim_start(), Some(false));
        }
    }
    for prefix in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return (rest.trim_start(), None);
        }
    }

    let bytes = trimmed.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx > 0 {
        let rest = &trimmed[idx..];
        if let Some(after) = rest
            .strip_prefix(". ")
            .or_else(|| rest.strip_prefix(") "))
            .or_else(|| rest.strip_prefix('、'))
        {
            return (after.trim_start(), None);
        }
    }

    (trimmed, None)
}

fn split_table_cells(line: &str) -> Option<Vec<String>> {
    let mut inner = line.trim();
    if !inner.contains('|') {
        return None;
    }
    if let Some(stripped) = inner.strip_prefix('|') {
        inner = stripped;
    }
    if let Some(stripped) = inner.strip_suffix('|') {
        inner = stripped;
    }

    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            current.push('|');
        } else if ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    cells.push(current.trim().to_string());

    if cells.len() >= 2 {
        Some(cells)
    } else {
        None
    }
}

fn is_table_separator(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|c| {
            let t = c.trim();
            !t.is_empty() && t.chars().all(|ch| ch == '-' || ch == ':' || ch.is_whitespace())
        })
}

fn is_table_header(cells: &[String]) -> bool {
    let c0 = strip_inline_md(cells.first().map(String::as_str).unwrap_or(""))
        .to_ascii_lowercase();
    let c1 = strip_inline_md(cells.get(1).map(String::as_str).unwrap_or(""))
        .to_ascii_lowercase();
    matches!(
        c0.as_str(),
        "触发口令" | "口令" | "触发词" | "关键词" | "trigger" | "key" | "专有热词" | "热词"
    ) || matches!(
        c1.as_str(),
        "展开内容" | "替换内容" | "内容" | "content" | "value"
    )
}

fn try_split_snippet(line: &str, allow_colon: bool, enabled_opt: Option<bool>) -> Option<VoiceSnippet> {
    if line.contains("<=") || line.contains("<-") || line.contains('←') {
        return None;
    }
    let strong_delims = [" => ", "=>", " -> ", "->", " → ", "→", "::", "\t"];
    for delim in strong_delims {
        if let Some((left, right)) = line.split_once(delim) {
            let trigger = strip_inline_md(left);
            let content = unescape_snippet_content(right);
            if !trigger.is_empty() && !content.is_empty() {
                return Some(VoiceSnippet {
                    trigger,
                    content,
                    enabled: enabled_opt.unwrap_or(true),
                });
            }
        }
    }

    if allow_colon {
        for delim in ['：', ':'] {
            if let Some((left, right)) = line.split_once(delim) {
                let lower_left = left.trim().to_ascii_lowercase();
                if delim == ':' && matches!(lower_left.as_str(), "http" | "https" | "ftp" | "file") {
                    continue;
                }
                let trigger = strip_inline_md(left);
                let content = unescape_snippet_content(right);
                if !trigger.is_empty() && !content.is_empty() {
                    return Some(VoiceSnippet {
                        trigger,
                        content,
                        enabled: enabled_opt.unwrap_or(true),
                    });
                }
            }
        }
    }

    None
}

fn extract_hotwords(line: &str) -> Vec<String> {
    for delim in ["<=", "<-", "←"] {
        if let Some((left, right)) = line.split_once(delim) {
            let canonical = strip_inline_md(left);
            if canonical.is_empty() {
                return Vec::new();
            }
            let aliases: Vec<String> = right
                .split(['、', '，', ',', '；', ';'])
                .map(strip_inline_md)
                .filter(|w| !w.is_empty())
                .collect();
            if aliases.is_empty() {
                return vec![canonical];
            }
            return vec![format!("{canonical} <= {}", aliases.join(", "))];
        }
    }
    line.split(['、', '，', ',', '；', ';'])
        .map(strip_inline_md)
        .filter(|w| !w.is_empty())
        .collect()
}

pub fn parse_glossary_content(content: &str, target: GlossaryImportTarget) -> ParsedGlossary {
    let clean = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut out = ParsedGlossary::default();
    let mut section = ActiveSection::Unknown;
    let mut in_code_block = false;
    let mut in_html_comment = false;

    for raw_line in clean.lines() {
        let mut trimmed = raw_line.trim();

        if in_html_comment {
            if let Some(end_idx) = trimmed.find("-->") {
                trimmed = trimmed[end_idx + 3..].trim();
                in_html_comment = false;
            } else {
                continue;
            }
        }

        if let Some(after_open) = trimmed.strip_prefix("<!--") {
            if let Some(end_idx) = after_open.find("-->") {
                trimmed = after_open[end_idx + 3..].trim();
            } else {
                in_html_comment = true;
                continue;
            }
        }

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code_block = !in_code_block;
            continue;
        }
        if in_code_block || trimmed.is_empty() {
            continue;
        }

        if let Some(heading) = trimmed.strip_prefix('#') {
            let h_text = heading.trim_start_matches('#').trim().to_ascii_lowercase();
            if h_text.contains("口令")
                || h_text.contains("常用语")
                || h_text.contains("短语")
                || h_text.contains("snippet")
                || h_text.contains("phrase")
            {
                section = ActiveSection::Snippets;
            } else if h_text.contains("热词")
                || h_text.contains("词库")
                || h_text.contains("术语")
                || h_text.contains("名词")
                || h_text.contains("hotword")
                || h_text.contains("glossary")
            {
                section = ActiveSection::Hotwords;
            }
            continue;
        }

        if is_horizontal_rule(trimmed) || trimmed.starts_with("//") || trimmed.starts_with('>') {
            continue;
        }

        if let Some(cells) = split_table_cells(trimmed) {
            if is_table_separator(&cells) || is_table_header(&cells) {
                continue;
            }
            if target == GlossaryImportTarget::Hotwords {
                if let Some(first) = cells.first() {
                    out.hotwords.extend(extract_hotwords(first));
                }
            } else {
                let trigger = strip_inline_md(&cells[0]);
                let content = unescape_snippet_content(&cells[1]);
                let enabled = cells
                    .get(2)
                    .map(|c| {
                        let flag = strip_inline_md(c).to_ascii_lowercase();
                        !matches!(flag.as_str(), "否" | "禁用" | "关闭" | "false" | "0" | "disabled" | "off")
                    })
                    .unwrap_or(true);
                if !trigger.is_empty() && !content.is_empty() {
                    out.snippets.push(VoiceSnippet {
                        trigger,
                        content,
                        enabled,
                    });
                } else {
                    out.ignored_lines += 1;
                }
            }
            continue;
        }

        let (item, checkbox_state) = strip_list_prefix(trimmed);
        if item.is_empty() {
            continue;
        }

        match target {
            GlossaryImportTarget::Hotwords => {
                let words = extract_hotwords(item);
                if words.is_empty() {
                    out.ignored_lines += 1;
                } else {
                    out.hotwords.extend(words);
                }
            }
            GlossaryImportTarget::Snippets => {
                if let Some(snip) = try_split_snippet(item, true, checkbox_state) {
                    out.snippets.push(snip);
                } else {
                    out.ignored_lines += 1;
                }
            }
            GlossaryImportTarget::Auto => match section {
                ActiveSection::Snippets => {
                    if let Some(snip) = try_split_snippet(item, true, checkbox_state) {
                        out.snippets.push(snip);
                    } else {
                        out.ignored_lines += 1;
                    }
                }
                ActiveSection::Hotwords => {
                    let words = extract_hotwords(item);
                    if words.is_empty() {
                        out.ignored_lines += 1;
                    } else {
                        out.hotwords.extend(words);
                    }
                }
                ActiveSection::Unknown => {
                    if let Some(snip) = try_split_snippet(item, false, checkbox_state) {
                        out.snippets.push(snip);
                    } else {
                        let words = extract_hotwords(item);
                        if words.is_empty() {
                            out.ignored_lines += 1;
                        } else {
                            out.hotwords.extend(words);
                        }
                    }
                }
            },
        }
    }

    out
}

pub fn export_glossary_markdown(hotwords: &[String], snippets: &[VoiceSnippet]) -> String {
    let mut md = String::from("# ShionType 词库与常用语\n\n## 专有热词\n");
    if hotwords.is_empty() {
        md.push_str("- ShionType\n- SenseVoice\n");
    } else {
        for word in hotwords {
            md.push_str(&format!("- {word}\n"));
        }
    }

    md.push_str("\n## 常用语口令\n\n| 触发口令 | 展开内容 | 状态 |\n| --- | --- | --- |\n");
    if snippets.is_empty() {
        md.push_str("| 我的邮箱 | name@example.com | 启用 |\n");
    } else {
        for s in snippets {
            let escaped_trigger = s.trigger.replace('|', "\\|");
            let escaped_content = s
                .content
                .replace('\r', "")
                .replace('\n', "\\n")
                .replace('|', "\\|");
            let status = if s.enabled { "启用" } else { "禁用" };
            md.push_str(&format!("| {escaped_trigger} | {escaped_content} | {status} |\n"));
        }
    }

    md
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::InputMode;

    #[test]
    fn config_round_trip() {
        let tmp = std::env::temp_dir().join(format!(
            "shion_type_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let cfg = AppConfig {
            mode: InputMode::Review,
            hotwords: vec!["Qwen3.5-4B".to_string(), "Paraformer".to_string()],
            ..AppConfig::default()
        };
        save_config(&tmp, &cfg).expect("save_config");
        let loaded = load_config(&tmp);
        assert_eq!(loaded, cfg);

        let seg = DraftSegment {
            seq: 1,
            start_ms: 0,
            end_ms: 2500,
            raw_text: "测试会议记录落盘".to_string(),
        };
        append_draft_segment(&tmp, "session-01", &seg).expect("append_draft_segment");
        let content = fs::read_to_string(drafts_dir(&tmp).join("session-01.jsonl")).unwrap();
        assert!(content.contains("测试会议记录落盘"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn daily_markdown_log_writes_single_header_and_multiple_entries() {
        let tmp = std::env::temp_dir().join(format!(
            "shion_type_log_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);

        let e1 = ConversionLogEntry {
            mode_label: "极速悬浮球".to_string(),
            template_label: "极速顺句".to_string(),
            model: "Qwen3.5-4B".to_string(),
            duration_ms: Some(312),
            raw_text: "那个明天开会".to_string(),
            polished_text: "明天开会。".to_string(),
            delivery_status: "Unicode 流式直打".to_string(),
            app_context: String::new(),
        };
        let e2 = ConversionLogEntry {
            mode_label: "极速悬浮球".to_string(),
            template_label: "极速顺句".to_string(),
            model: "Qwen3.5-4B".to_string(),
            duration_ms: Some(295),
            raw_text: "下午三点".to_string(),
            polished_text: "下午三点。".to_string(),
            delivery_status: "Unicode 流式直打".to_string(),
            app_context: String::new(),
        };

        let p1 = append_daily_markdown_log(&tmp, &e1).expect("first log");
        let p2 = append_daily_markdown_log(&tmp, &e2).expect("second log");
        assert_eq!(p1, p2);

        let text = read_today_log(&tmp);
        assert_eq!(text.matches("# ShionType 语音转换日志").count(), 1);
        assert!(text.contains("明天开会。"));
        assert!(text.contains("下午三点。"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_glossary_markdown_and_txt_works() {
        let md = "\u{feff}# 我的词库\n\n\
## 专有热词\n\
- **ShionType**\n\
- SenseVoice、Paraformer, Qwen3.5-4B\n\
```txt\n忽略代码块内示例\n```\n\n\
## 常用语口令\n\
| 触发口令 | 展开内容 | 状态 |\n\
| --- | --- | --- |\n\
| 我的邮箱 | `team@example.com` | 启用 |\n\
| 公司地址 | 上海市浦东新区\\n100号 | 否 |\n\
- **会议链接**：https://meet.example.com/123\n\
- [ ] 请假模板 -> 明天因私请假一天，请审批。\n";

        let parsed = parse_glossary_content(md, GlossaryImportTarget::Auto);
        assert_eq!(
            parsed.hotwords,
            vec!["ShionType", "SenseVoice", "Paraformer", "Qwen3.5-4B"]
        );
        assert_eq!(parsed.snippets.len(), 4);
        assert_eq!(parsed.snippets[0].trigger, "我的邮箱");
        assert_eq!(parsed.snippets[0].content, "`team@example.com`");
        assert!(parsed.snippets[0].enabled);
        assert_eq!(parsed.snippets[1].content, "上海市浦东新区\n100号");
        assert!(!parsed.snippets[1].enabled);
        assert_eq!(parsed.snippets[2].trigger, "会议链接");
        assert_eq!(parsed.snippets[2].content, "https://meet.example.com/123");
        assert!(!parsed.snippets[3].enabled);

        let txt = "# 注释行跳过\nClaude Code\n我的签名 => 祝好，张三\n工号\tE1024\n";
        let txt_parsed = parse_glossary_content(txt, GlossaryImportTarget::Auto);
        assert_eq!(txt_parsed.hotwords, vec!["Claude Code"]);
        assert_eq!(txt_parsed.snippets.len(), 2);
        assert_eq!(txt_parsed.snippets[0].trigger, "我的签名");
        assert_eq!(txt_parsed.snippets[1].content, "E1024");
    }

    #[test]
    fn glossary_markdown_export_round_trips() {
        let hotwords = vec!["ShionType".to_string(), "骁龙X Elite".to_string()];
        let snippets = vec![
            VoiceSnippet {
                trigger: "我的邮箱".to_string(),
                content: "a|b\nc".to_string(),
                enabled: true,
            },
            VoiceSnippet {
                trigger: "旧地址".to_string(),
                content: "旧大楼".to_string(),
                enabled: false,
            },
        ];
        let exported = export_glossary_markdown(&hotwords, &snippets);
        let parsed = parse_glossary_content(&exported, GlossaryImportTarget::Auto);
        assert_eq!(parsed.hotwords, hotwords);
        assert_eq!(parsed.snippets, snippets);
    }

    #[test]
    fn parse_glossary_preserves_hotword_alias_rules() {
        let md = "\
## 专有热词
- **Claude** <= 克劳德, 可劳德
- Kimi <- 基米、奇米
";
        let auto_parsed = parse_glossary_content(md, GlossaryImportTarget::Auto);
        assert_eq!(
            auto_parsed.hotwords,
            vec!["Claude <= 克劳德, 可劳德", "Kimi <= 基米, 奇米"]
        );
        assert!(auto_parsed.snippets.is_empty());

        let hw_only = parse_glossary_content("- `ShionType` <= 时音输入法\n", GlossaryImportTarget::Hotwords);
        assert_eq!(hw_only.hotwords, vec!["ShionType <= 时音输入法"]);
    }

    #[test]
    fn cloud_api_key_is_encrypted_on_save_and_migrated_on_load() {
        let tmp = std::env::temp_dir().join(format!(
            "shion_type_cfg_secret_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let secret = "sk-deepseek-v096-ultra-secret-token";
        let mut cfg = AppConfig::default();
        cfg.cloud_api.api_key = secret.to_string();
        save_config(&tmp, &cfg).unwrap();

        let disk_json = fs::read_to_string(config_path(&tmp)).unwrap();
        assert!(!disk_json.contains(secret), "plaintext API key must never be on disk");

        let loaded = load_config(&tmp);
        assert_eq!(loaded.cloud_api.api_key, secret);

        // Write legacy plaintext config and verify load_config auto-migrates it.
        let mut legacy = AppConfig::default();
        legacy.cloud_api.api_key = secret.to_string();
        let legacy_json = serde_json::to_string_pretty(&legacy).unwrap();
        fs::write(config_path(&tmp), legacy_json).unwrap();

        let migrated = load_config(&tmp);
        assert_eq!(migrated.cloud_api.api_key, secret);
        let disk_after = fs::read_to_string(config_path(&tmp)).unwrap();
        assert!(!disk_after.contains(secret), "legacy plaintext must be encrypted on load");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_logs_and_meetings_dir_returns_non_empty_paths() {
        let fallback = PathBuf::from("shion_data_fallback");
        let logs = resolve_logs_dir(&fallback);
        let meetings = resolve_meetings_dir(&fallback);
        assert!(logs.ends_with("logs"));
        assert!(meetings.ends_with("meetings"));
    }
}
