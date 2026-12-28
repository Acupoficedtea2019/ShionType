use std::ops::Range;

use crate::correction::types::{AppliedEdit, EditOpKind, ProtectionMask};

/// Relational integrity snapshot captured from the raw ASR utterance before rewriting.
#[derive(Debug, Clone, PartialEq)]
pub struct RelationalSnapshot {
    pub raw: String,
    pub fact_bindings: Vec<FactBinding>,
    pub numeric_sequence: Vec<f64>,
    pub direction_pairs: Vec<DirectionPair>,
    pub polarity_and_bounds: Vec<String>,
    pub question_marks: usize,
    pub question_phrases: Vec<String>,
    pub locked_identifiers: Vec<String>,
    pub raw_non_empty: bool,
    pub has_self_eval_budui: bool,
    pub has_neg_intensity_repeat: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactBinding {
    pub anchor: Option<String>,
    pub canonical_num: String,
    pub raw_num: String,
    pub unit: String,
    pub value: f64,
    pub byte_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DirectionPair {
    pub cue: String,
    pub from_num: String,
    pub to_num: String,
}

const KNOWN_UNITS: &[&str] = &[
    "个工位", "个人", "小时", "分钟", "毫秒", "公里", "千米", "厘米", "毫米", "平方米", "公斤",
    "万元", "亿元", "块钱", "人次", "人", "箱", "件", "台", "套", "口", "场", "个", "条", "张",
    "份", "单", "元", "块", "万", "千", "亿", "百", "米", "克", "吨", "升", "秒", "天", "周",
    "月", "年", "次", "倍", "批", "组", "班", "页", "行", "列", "项", "款", "笔", "家", "名",
    "位", "辆", "架", "艘", "本", "支", "瓶", "袋", "盒", "包", "桶", "罐", "棵", "只", "头",
    "匹", "间", "栋", "层", "户", "度", "%", "％", "B", "b", "M", "K", "G", "T",
];

const SHIFT_AND_ROLE_ANCHORS: &[&str] = &[
    "大夜班", "白班", "夜班", "早班", "晚班", "中班", "上午", "下午", "晚上", "早上", "凌晨",
    "中午", "傍晚", "明天", "后天", "大后天", "今天", "昨天", "前天", "东莞", "广州", "深圳",
    "北京", "上海", "杭州", "成都", "重庆", "武汉", "西安", "苏州", "南京", "天津", "厦门",
    "青岛", "长沙", "郑州", "宁波", "无锡", "佛山", "合肥", "福州", "济南", "大连", "沈阳",
    "哈尔滨", "昆明", "南宁", "贵阳", "南昌", "太原", "石家庄", "长春", "兰州", "海口", "三亚",
    "香港", "澳门", "台北", "一厂", "二厂", "三厂", "一仓", "二仓", "三仓", "A区", "B区", "C区",
    "D区", "东区", "西区", "南区", "北区", "总部", "分部", "上限", "下限", "目标", "预算",
];

const POLARITY_AND_BOUND_CUES: &[&str] = &[
    "不超过", "不低于", "不大于", "不小于", "不少于", "不多于", "不要", "禁止", "严禁", "不能",
    "不得", "不会", "不可", "至少", "最多", "最少", "上限", "下限", "除非", "除了", "以上",
    "以下", "以内", "之外", "暂缓", "必须", "别", "勿", "不是",
];

const DIRECTION_CUES: &[&str] = &[
    "下降到", "上升到", "增长到", "增加到", "减少到", "降低到", "提升到", "提高到", "压缩到",
    "扩大到", "涨到", "跌到", "降到", "升到", "增到", "减到", "回到", "调到",
];

const QUESTION_PHRASES: &[&str] = &[
    "对不对", "是不是", "能不能", "会不会", "好不好", "行不行", "有没有", "可不可以",
];

const META_PRESERVE_CUES: &[&str] = &[
    "请原样保留",
    "原样保留",
    "这条写的是",
    "这段写的是",
    "上面写的是",
    "记录写的是",
    "原文是",
    "原话",
    "他说",
    "她说",
    "它说",
    "他问",
    "她问",
    "有人说",
    "别人说",
    "客户说",
    "老板说",
    "以为",
    "写着",
];

const EXAMPLE_PRESERVE_CUES: &[&str] = &["例如", "比如", "举例", "譬如", "示例"];

fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    if ranges.is_empty() {
        return ranges;
    }
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if r.start >= r.end {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if r.start <= last.end {
                if r.end > last.end {
                    last.end = r.end;
                }
                continue;
            }
        }
        merged.push(r);
    }
    merged
}

fn find_paired_quote_ranges(raw: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let pairs: &[(char, char, bool)] = &[
        ('“', '”', true),
        ('「', '」', true),
        ('『', '』', true),
        ('‘', '’', true),
        ('《', '》', true),
        ('"', '"', false),
        ('`', '`', false),
    ];

    for &(open, close, lock_unclosed_to_end) in pairs {
        if open == close {
            let mut open_pos: Option<usize> = None;
            for (idx, ch) in raw.char_indices() {
                if ch == open {
                    if let Some(start) = open_pos.take() {
                        ranges.push(start..(idx + ch.len_utf8()));
                    } else {
                        open_pos = Some(idx);
                    }
                }
            }
        } else {
            let mut stack: Vec<usize> = Vec::new();
            for (idx, ch) in raw.char_indices() {
                if ch == open {
                    stack.push(idx);
                } else if ch == close {
                    if let Some(start) = stack.pop() {
                        if stack.is_empty() {
                            ranges.push(start..(idx + ch.len_utf8()));
                        }
                    }
                }
            }
            if lock_unclosed_to_end {
                if let Some(start) = stack.first().copied() {
                    ranges.push(start..raw.len());
                }
            }
        }
    }
    ranges
}

fn is_url_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || matches!(
            ch,
            '-' | '_' | '.' | '/' | ':' | '?' | '&' | '=' | '#' | '%' | '+' | '~' | '@'
        )
}

fn find_url_ranges(raw: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    for prefix in ["https://", "http://", "www."] {
        let mut cursor = 0;
        while let Some(rel) = raw[cursor..].find(prefix) {
            let start = cursor + rel;
            let mut end = start + prefix.len();
            for (off, ch) in raw[end..].char_indices() {
                if is_url_char(ch) {
                    end = start + prefix.len() + off + ch.len_utf8();
                } else {
                    break;
                }
            }
            while end > start {
                if let Some(last) = raw[start..end].chars().next_back() {
                    if matches!(last, '.' | ',' | ';' | ':' | ')' | ']' | '}') {
                        end -= last.len_utf8();
                        continue;
                    }
                }
                break;
            }
            if end > start + prefix.len() {
                ranges.push(start..end);
            }
            cursor = end.max(start + prefix.len());
        }
    }
    ranges
}

fn is_code_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | '\\')
}

fn is_file_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "cs"
            | "rb"
            | "php"
            | "sh"
            | "zsh"
            | "bat"
            | "ps1"
            | "json"
            | "jsonl"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "html"
            | "css"
            | "scss"
            | "sql"
            | "md"
            | "txt"
            | "csv"
            | "xlsx"
            | "xls"
            | "pdf"
            | "zip"
            | "tar"
            | "gz"
            | "bz2"
            | "png"
            | "jpg"
            | "jpeg"
            | "svg"
            | "wav"
            | "mp3"
            | "wasm"
            | "onnx"
            | "gguf"
            | "exe"
            | "dll"
            | "dylib"
            | "so"
            | "dmg"
            | "app"
    )
}

fn find_code_version_id_ranges(raw: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let Some(ch) = raw[i..].chars().next() else {
            break;
        };
        if !is_code_token_char(ch) {
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        let mut end = i;
        while end < bytes.len() {
            let Some(c) = raw[end..].chars().next() else {
                break;
            };
            if is_code_token_char(c) {
                end += c.len_utf8();
            } else {
                break;
            }
        }
        let tok = &raw[start..end];
        let trimmed = tok.trim_matches(|c: char| matches!(c, '.' | '-' | '/' | '\\'));
        let trim_lead = tok.find(trimmed).unwrap_or(0);
        let t_start = start + trim_lead;
        let t_end = t_start + trimmed.len();

        let should_lock = if trimmed.is_empty() {
            false
        } else {
            let has_alpha = trimmed.chars().any(|c| c.is_ascii_alphabetic());
            let has_digit = trimmed.chars().any(|c| c.is_ascii_digit());
            let has_underscore = trimmed.contains('_');
            let has_slash = trimmed.contains('/') || trimmed.contains('\\');
            let is_version = (trimmed.starts_with('v') || trimmed.starts_with('V'))
                && has_digit
                && trimmed.contains('.')
                && trimmed[1..]
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.');
            let is_dotted_version = trimmed.matches('.').count() >= 2
                && trimmed.chars().all(|c| c.is_ascii_digit() || c == '.');
            let is_filename = trimmed
                .rsplit_once('.')
                .map(|(stem, ext)| !stem.is_empty() && is_file_extension(ext))
                .unwrap_or(false);
            let is_model_spec = {
                // Keep numeric specs & SI/data units (e.g. 1.7B, 4B, 8GB, 50ms, 15kg) editable,
                // while locking alphanumeric IDs like A12, A17, SKU-01, B2B.
                let unit_suffix = ["GB", "MB", "TB", "KB", "GHz", "MHz", "kHz", "Hz", "ms", "kg", "km", "cm", "mm", "ml", "px", "dB", "B", "b", "K", "M", "G", "T"]
                    .iter()
                    .copied()
                    .find(|u| trimmed.ends_with(u));
                unit_suffix
                    .and_then(|u| trimmed.strip_suffix(u))
                    .map(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit() || c == '.'))
                    .unwrap_or(false)
            };
            let is_alpha_digit_id = has_alpha
                && has_digit
                && !is_model_spec
                && !trimmed.ends_with('%')
                && (trimmed.contains('-')
                    || has_underscore
                    || trimmed
                        .chars()
                        .next()
                        .map(|c| c.is_ascii_alphabetic())
                        .unwrap_or(false)
                    || trimmed
                        .chars()
                        .zip(trimmed.chars().skip(1))
                        .any(|(a, b)| a.is_ascii_digit() && b.is_ascii_alphabetic()));
            let is_snake_or_path = (has_underscore && trimmed.len() >= 3)
                || (has_slash && trimmed.len() >= 3 && has_alpha);

            is_version || is_dotted_version || is_filename || is_alpha_digit_id || is_snake_or_path
        };

        if should_lock {
            let mut lock_end = t_end;
            // For alphanumeric IDs starting with a letter like A12 followed immediately by a unit (e.g., A12件),
            // lock the attached unit too so self-repair cannot peel "12件" off the ID.
            let starts_with_letter = trimmed
                .chars()
                .next()
                .map(|c| c.is_ascii_alphabetic())
                .unwrap_or(false);
            let ends_with_digit = trimmed
                .chars()
                .next_back()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false);
            if starts_with_letter && ends_with_digit {
                for &u in KNOWN_UNITS {
                    if u.chars().any(|c| !c.is_ascii()) && raw[lock_end..].starts_with(u) {
                        lock_end += u.len();
                        break;
                    }
                }
            }
            ranges.push(t_start..lock_end);
        } else if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
            // Lock room numbers like "302室" while keeping normal counters like "4101口" or "150人" unlocked.
            for suffix in ["室", "号楼", "单元"] {
                if raw[t_end..].starts_with(suffix) {
                    ranges.push(t_start..(t_end + suffix.len()));
                    break;
                }
            }
        }

        i = end;
    }
    ranges
}

fn is_meta_preserve(raw: &str) -> bool {
    if META_PRESERVE_CUES.iter().any(|cue| raw.contains(cue)) {
        return true;
    }
    let is_short = raw.chars().count() <= 64;
    for &cue in EXAMPLE_PRESERVE_CUES {
        let mut cursor = 0;
        while let Some(rel) = raw[cursor..].find(cue) {
            let pos = cursor + rel;
            let after_pos = pos + cue.len();
            if is_short {
                return true;
            }
            let after_head: String = raw[after_pos..].chars().take(6).collect();
            if after_head.contains('：')
                || after_head.contains(':')
                || after_head.contains('“')
                || after_head.contains('"')
                || after_head.contains('「')
                || after_head.contains('『')
            {
                return true;
            }
            let sent_start = raw[..pos]
                .rfind(['。', '！', '？', '!', '?', '\n'])
                .map(|i| i + raw[i..].chars().next().map(char::len_utf8).unwrap_or(1))
                .unwrap_or(0);
            let sent_end = raw[after_pos..]
                .find(['。', '！', '？', '!', '?', '\n'])
                .map(|r| after_pos + r)
                .unwrap_or(raw.len());
            let sent = &raw[sent_start..sent_end];
            if ["不对", "说错了", "口误", "改为", "改成", "换成", "原样", "保留"]
                .iter()
                .any(|m| sent.contains(m))
            {
                return true;
            }
            cursor = after_pos;
        }
    }
    false
}

fn is_imperative_edit_cmd(raw: &str) -> bool {
    // Reject only genuine editing instructions, NOT normal back-reference repairs ("刚刚说的X改成Y")
    // or plain chained repairs ("预算3000元，改成4000元").
    let edit_verbs = ["改成", "改为", "换成", "替换为", "改为"];

    // Pattern 1: 请把...改成/改为/换成, 请不要把...改为, 不要把...改成, 别把...改成, 请将...改成
    for prefix in ["请不要把", "请别把", "不要把", "别把", "请把", "请不要将", "请将"] {
        if let Some(p_idx) = raw.find(prefix) {
            let tail = &raw[p_idx + prefix.len()..];
            let tail_chars: String = tail.chars().take(28).collect();
            if edit_verbs.iter().any(|v| tail_chars.contains(v)) {
                return true;
            }
        }
    }

    // Pattern 2: 把...从...改成/改为/换成 (e.g. "把按钮文字从今天改成明天")
    if let Some(ba_idx) = raw.find('把') {
        let tail = &raw[ba_idx + '把'.len_utf8()..];
        let window: String = tail.chars().take(28).collect();
        if window.contains('从') {
            if let Some(cong_idx) = window.find('从') {
                let after_cong = &window[cong_idx + '从'.len_utf8()..];
                if edit_verbs.iter().any(|v| after_cong.contains(v)) {
                    return true;
                }
            }
        }
        // Also "把 <target> 改成 <new>" when it has edit-UI cues or no self-repair context
        let before_ba = &raw[..ba_idx];
        let has_ui_noun = ["按钮", "文字", "文本", "标题", "字段", "变量", "配置", "标签", "文件名"]
            .iter()
            .any(|n| window.contains(n));
        if has_ui_noun
            && edit_verbs.iter().any(|v| window.contains(v))
            && !before_ba.contains("刚刚说")
            && !before_ba.contains("刚才说")
        {
            return true;
        }
    }

    // Pattern 3: 保留...改成/改为/换成 (e.g. "保留周三，改成周五")
    if let Some(keep_idx) = raw.find("保留") {
        let tail = &raw[keep_idx + "保留".len()..];
        let window: String = tail.chars().take(20).collect();
        // Make sure it's not "其他保留。" followed by nothing.
        if edit_verbs.iter().any(|v| window.contains(v)) {
            return true;
        }
    }

    false
}

/// Computes byte-range locks and utterance-level protection flags before any rewriting runs.
pub fn build_protection_mask(raw: &str) -> ProtectionMask {
    let mut locked = Vec::new();
    locked.extend(find_paired_quote_ranges(raw));
    locked.extend(find_url_ranges(raw));
    locked.extend(find_code_version_id_ranges(raw));
    let locked_byte_ranges = merge_ranges(locked);

    ProtectionMask {
        locked_byte_ranges,
        is_meta_preserve_utterance: is_meta_preserve(raw),
        is_imperative_edit_command: is_imperative_edit_cmd(raw),
    }
}

pub fn zh_digit_value(ch: char) -> Option<u64> {
    match ch {
        '零' | '〇' => Some(0),
        '一' => Some(1),
        '二' | '两' => Some(2),
        '三' => Some(3),
        '四' => Some(4),
        '五' => Some(5),
        '六' => Some(6),
        '七' => Some(7),
        '八' => Some(8),
        '九' => Some(9),
        _ => None,
    }
}

pub fn is_zh_num_char(ch: char) -> bool {
    matches!(
        ch,
        '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
            | '百' | '千' | '万' | '亿'
    )
}

/// Parses a Chinese or Arabic numeric string (without thousands separators) into `f64`.
pub fn parse_numeric_str(raw: &str) -> Option<f64> {
    let cleaned = raw.trim().replace([',', '，'], "");
    if cleaned.is_empty() {
        return None;
    }
    if cleaned
        .chars()
        .all(|c| c.is_ascii_digit() || c == '.')
        && cleaned.chars().any(|c| c.is_ascii_digit())
    {
        return cleaned.parse::<f64>().ok();
    }

    // Chinese numeral parser (handles integer + optional 点 decimal + digit-by-digit sequence).
    if let Some((int_part, frac_part)) = cleaned.split_once('点') {
        if int_part.is_empty() || frac_part.is_empty() || frac_part.contains('点') {
            return None;
        }
        let int_val = parse_zh_integer(int_part)?;
        let mut frac_str = String::with_capacity(frac_part.len());
        for ch in frac_part.chars() {
            let d = zh_digit_value(ch)?;
            frac_str.push((b'0' + d as u8) as char);
        }
        format!("{int_val}.{frac_str}").parse::<f64>().ok()
    } else {
        parse_zh_integer(&cleaned).map(|v| v as f64)
    }
}

fn parse_zh_integer(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    // Check pure digit sequence like 一三八零零零零一二三四 (phone / year 二零二六 / code 一零一).
    // Never treat 两 (used in quantities/approximations, never digit-by-digit strings) or
    // short approximate ranges like 两三/三四/七八 or stuttered 两两三 as 23/34/78/223.
    let char_count = s.chars().count();
    if char_count >= 2 && s.chars().all(|c| zh_digit_value(c).is_some()) {
        if s.contains('两') || (char_count < 4 && !s.contains('零') && !s.contains('〇')) {
            return None;
        }
        let mut acc: u64 = 0;
        for ch in s.chars() {
            acc = acc.checked_mul(10)?.checked_add(zh_digit_value(ch)?)?;
        }
        return Some(acc);
    }

    let mut total: u64 = 0;
    let mut section: u64 = 0;
    let mut current: u64 = 0;
    let mut saw_any = false;
    let mut saw_unit = false;

    for ch in s.chars() {
        if let Some(d) = zh_digit_value(ch) {
            current = d;
            saw_any = true;
        } else {
            let unit = match ch {
                '十' => 10,
                '百' => 100,
                '千' => 1000,
                '万' => 10_000,
                '亿' => 100_000_000,
                _ => return None,
            };
            saw_any = true;
            saw_unit = true;
            if unit >= 10_000 {
                section = section.checked_add(current)?;
                if section == 0 {
                    section = 1;
                }
                total = total.checked_add(section.checked_mul(unit)?)?;
                section = 0;
                current = 0;
            } else {
                let mult = if current == 0 && section == 0 {
                    1
                } else {
                    current
                };
                section = section.checked_add(mult.checked_mul(unit)?)?;
                current = 0;
            }
        }
    }
    if !saw_any {
        return None;
    }
    if saw_unit {
        Some(total + section + current)
    } else {
        Some(current)
    }
}

pub fn format_canonical_num(val: f64) -> String {
    if !val.is_finite() {
        return String::new();
    }
    if (val - val.round()).abs() < 1e-9 && val.abs() < 1e15 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.8}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        trimmed.to_string()
    }
}

fn canonicalize_unit(unit: &str) -> String {
    match unit {
        "个人" => "人".to_string(),
        "％" => "%".to_string(),
        "块钱" => "元".to_string(),
        "块" => "元".to_string(),
        "个工位" => "工位".to_string(),
        other => other.to_string(),
    }
}

fn find_anchor_in_clause(text: &str, num_start: usize, num_end: usize) -> Option<String> {
    let before = &text[..num_start];
    let clause_start = before
        .rfind(['，', ',', '。', '！', '？', '；', ';', '\n'])
        .map(|i| i + before[i..].chars().next().map(char::len_utf8).unwrap_or(1))
        .unwrap_or(0);
    let local_before = &text[clause_start..num_start];

    // Check explicit shift/location/label anchor immediately before the number in this clause.
    let mut best_before: Option<(usize, &str)> = None;
    for &anc in SHIFT_AND_ROLE_ANCHORS {
        if let Some(pos) = local_before.rfind(anc) {
            // Skip pure relative day when another shift/location anchor exists in the same clause.
            let is_day = matches!(anc, "明天" | "后天" | "大后天" | "今天" | "昨天" | "前天");
            if is_day && best_before.is_some() {
                continue;
            }
            if best_before
                .map(|(p, prev)| {
                    let prev_is_day =
                        matches!(prev, "明天" | "后天" | "大后天" | "今天" | "昨天" | "前天");
                    pos > p || (prev_is_day && !is_day)
                })
                .unwrap_or(true)
            {
                best_before = Some((pos, anc));
            }
        }
    }

    if let Some((_, anc)) = best_before {
        // Prefer location/shift over bare relative day if both appear before the number.
        if !matches!(anc, "明天" | "后天" | "大后天" | "今天" | "昨天" | "前天") {
            return Some(anc.to_string());
        }
    }

    // Check post-verbal destination anchor (e.g., "上午9点到广州").
    let after = &text[num_end..];
    let clause_end = after
        .find(['，', ',', '。', '！', '？', '；', ';', '\n'])
        .unwrap_or(after.len());
    let local_after = &after[..clause_end];
    for &anc in SHIFT_AND_ROLE_ANCHORS {
        if !matches!(
            anc,
            "明天" | "后天" | "大后天" | "今天" | "昨天" | "前天" | "上午" | "下午" | "晚上"
                | "早上" | "凌晨" | "中午" | "傍晚"
        ) && local_after.contains(anc)
        {
            return Some(anc.to_string());
        }
    }

    None
}

fn should_skip_zh_idiom_num(text: &str, start: usize, end: usize) -> bool {
    let tok = &text[start..end];
    let before = &text[..start];
    let after = &text[end..];
    if before.ends_with('第')
        && !tok.is_empty()
        && tok.chars().all(is_zh_num_char)
    {
        return true;
    }
    if matches!(tok, "一" | "两" | "二" | "三" | "四" | "五" | "六" | "七" | "八" | "九" | "十" | "百" | "千" | "万") {
        if tok == "一"
            && (after.starts_with("点问题")
                || after.starts_with("点都")
                || after.starts_with("点儿")
                || after.starts_with("下")
                || after.starts_with("起")
                || after.starts_with("直")
                || after.starts_with("定")
                || after.starts_with("些")
                || after.starts_with("般")
                || before.ends_with('统')
                || before.ends_with('唯'))
        {
            return true;
        }
        if tok == "十" && after.starts_with('分') {
            return true;
        }
    }
    false
}

/// Extracts `(anchor_opt, canonical_num, unit)` bindings from a Chinese/mixed utterance.
pub fn extract_fact_bindings(text: &str) -> Vec<FactBinding> {
    let mut bindings = Vec::new();
    let mut i = 0;

    while i < text.len() {
        let Some(ch) = text[i..].chars().next() else {
            break;
        };

        // Case 1: 百分之<num>
        if text[i..].starts_with("百分之") {
            let num_start = i + "百分之".len();
            let mut end = num_start;
            while end < text.len() {
                let Some(c) = text[end..].chars().next() else {
                    break;
                };
                if is_zh_num_char(c) || c == '点' || c.is_ascii_digit() || c == '.' {
                    end += c.len_utf8();
                } else {
                    break;
                }
            }
            if end > num_start {
                let num_raw = text[num_start..end].trim_end_matches('点');
                // Guard stuttered "百分之百分之七" so it is not misread as "100%".
                if num_raw == "百" && text[end..].starts_with("分之") {
                    i = num_start;
                    continue;
                }
                if let Some(val) = parse_numeric_str(num_raw) {
                    bindings.push(FactBinding {
                        anchor: find_anchor_in_clause(text, i, end),
                        canonical_num: format_canonical_num(val),
                        raw_num: text[i..end].to_string(),
                        unit: "%".to_string(),
                        value: val,
                        byte_range: i..end,
                    });
                    i = end;
                    continue;
                }
            }
        }

        // Case 2: Arabic number (with optional commas / decimals)
        if ch.is_ascii_digit() {
            let start = i;
            let mut end = i;
            while end < text.len() {
                let Some(c) = text[end..].chars().next() else {
                    break;
                };
                if c.is_ascii_digit() || c == '.' || c == ',' {
                    end += c.len_utf8();
                } else {
                    break;
                }
            }
            while end > start && matches!(text[start..end].chars().next_back(), Some('.' | ',')) {
                end -= 1;
            }
            let num_raw = &text[start..end];
            if let Some(val) = parse_numeric_str(num_raw) {
                // Skip time tokens like 15:30 being split awkwardly; capture unit if present.
                let mut unit = String::new();
                let mut full_end = end;
                if text[end..].starts_with(':') {
                    // Time HH:MM — skip unit binding here or treat as time unit.
                    let mut t_end = end + 1;
                    while t_end < text.len()
                        && text[t_end..]
                            .chars()
                            .next()
                            .map(|c| c.is_ascii_digit())
                            .unwrap_or(false)
                    {
                        t_end += 1;
                    }
                    i = t_end;
                    continue;
                }
                for &u in KNOWN_UNITS {
                    if text[end..].starts_with(u) {
                        unit = canonicalize_unit(u);
                        full_end = end + u.len();
                        break;
                    }
                }
                // Ignore bare single digits inside identifiers like A12 or v0.9.7
                let prev_ch = text[..start].chars().next_back();
                let next_ch = text[end..].chars().next();
                let in_ident = prev_ch
                    .map(|c| c.is_ascii_alphabetic() || c == '_' || c == '.')
                    .unwrap_or(false)
                    || next_ch
                        .map(|c| {
                            c.is_ascii_alphabetic()
                                && !matches!(c, 'B' | 'b' | 'M' | 'K' | 'G' | 'T')
                        })
                        .unwrap_or(false);
                if !in_ident && (!unit.is_empty() || num_raw.contains('.') || num_raw.len() <= 11) {
                    // Keep bare numbers when they have a decimal (e.g. 0.22 -> 0.18) or unit.
                    if !unit.is_empty() || num_raw.contains('.') {
                        bindings.push(FactBinding {
                            anchor: find_anchor_in_clause(text, start, full_end),
                            canonical_num: format_canonical_num(val),
                            raw_num: num_raw.to_string(),
                            unit,
                            value: val,
                            byte_range: start..full_end,
                        });
                    }
                }
                i = full_end.max(end);
                continue;
            }
        }

        // Case 3: Chinese number
        if is_zh_num_char(ch) {
            let start = i;
            let mut end = i;
            while end < text.len() {
                let Some(c) = text[end..].chars().next() else {
                    break;
                };
                if is_zh_num_char(c) || c == '点' {
                    end += c.len_utf8();
                } else {
                    break;
                }
            }
            while end > start && text[start..end].ends_with('点') {
                end -= '点'.len_utf8();
            }
            let num_raw = &text[start..end];
            if num_raw.contains('点') && text[end..].starts_with('半') {
                // Skip time expression like 三点半 for bare numeric binding
                i = end + '半'.len_utf8();
                continue;
            }
            if !should_skip_zh_idiom_num(text, start, end) {
                if let Some(val) = parse_numeric_str(num_raw) {
                    let mut unit = String::new();
                    let mut full_end = end;
                    for &u in KNOWN_UNITS {
                        if text[end..].starts_with(u) {
                            unit = canonicalize_unit(u);
                            full_end = end + u.len();
                            break;
                        }
                    }
                    // Include only Chinese numbers with a recognized unit or decimal point
                    // to avoid matching idioms like 三心二意 or 一下.
                    if !unit.is_empty() || (num_raw.contains('点') && !num_raw.ends_with('点')) {
                        // Also ignore standalone "点" time readings like 九点 (not a decimal)
                        let is_clock_time =
                            num_raw.contains('点') && !num_raw.starts_with("零点") && {
                                let parts: Vec<&str> = num_raw.split('点').collect();
                                parts.len() == 2 && parts[1].is_empty()
                            };
                        if !is_clock_time {
                            bindings.push(FactBinding {
                                anchor: find_anchor_in_clause(text, start, full_end),
                                canonical_num: format_canonical_num(val),
                                raw_num: num_raw.to_string(),
                                unit,
                                value: val,
                                byte_range: start..full_end,
                            });
                        }
                    }
                    i = full_end.max(end);
                    continue;
                }
            }
            i = end;
            continue;
        }

        i += ch.len_utf8();
    }

    bindings
}

fn extract_ordered_numbers(text: &str) -> Vec<(usize, String, f64)> {
    let mut nums = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if ch.is_ascii_digit() {
            let start = i;
            let mut end = i;
            while end < text.len() {
                let Some(c) = text[end..].chars().next() else {
                    break;
                };
                if c.is_ascii_digit() || c == '.' || c == ',' {
                    end += c.len_utf8();
                } else {
                    break;
                }
            }
            while end > start && matches!(text[start..end].chars().next_back(), Some('.' | ',')) {
                end -= 1;
            }
            if let Some(val) = parse_numeric_str(&text[start..end]) {
                nums.push((start, format_canonical_num(val), val));
            }
            i = end;
            continue;
        }
        if is_zh_num_char(ch) {
            let start = i;
            let mut end = i;
            while end < text.len() {
                let Some(c) = text[end..].chars().next() else {
                    break;
                };
                if is_zh_num_char(c) || c == '点' {
                    end += c.len_utf8();
                } else {
                    break;
                }
            }
            while end > start && text[start..end].ends_with('点') {
                end -= '点'.len_utf8();
            }
            if let Some(val) = parse_numeric_str(&text[start..end]) {
                nums.push((start, format_canonical_num(val), val));
            }
            i = end;
            continue;
        }
        i += ch.len_utf8();
    }
    nums
}

fn extract_direction_pairs(text: &str) -> Vec<DirectionPair> {
    let mut pairs = Vec::new();
    let nums = extract_ordered_numbers(text);
    for &cue in DIRECTION_CUES {
        let mut cursor = 0;
        while let Some(rel) = text[cursor..].find(cue) {
            let pos = cursor + rel;
            let before_num = nums.iter().rev().find(|(start, _, _)| *start < pos);
            let after_num = nums.iter().find(|(start, _, _)| *start >= pos + cue.len());
            if let (Some((_, from_num, _)), Some((_, to_num, _))) = (before_num, after_num) {
                pairs.push(DirectionPair {
                    cue: cue.to_string(),
                    from_num: from_num.clone(),
                    to_num: to_num.clone(),
                });
            }
            cursor = pos + cue.len();
        }
    }
    pairs
}

fn count_non_overlapping(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    haystack.matches(needle).count()
}

fn extract_polarity_cues(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    // Use greedy longest-first masking so "不超过" isn't double-counted as "不".
    let mut occupied = vec![false; text.len()];
    for &cue in POLARITY_AND_BOUND_CUES {
        let mut cursor = 0;
        while let Some(rel) = text[cursor..].find(cue) {
            let start = cursor + rel;
            let end = start + cue.len();
            if !occupied[start..end].iter().any(|&b| b) {
                for b in &mut occupied[start..end] {
                    *b = true;
                }
                found.push(cue.to_string());
            }
            cursor = end;
        }
    }
    found
}

/// Captures facts, anchors, directional numeric order, polarity/bounds, questions, and locked IDs.
pub fn capture_relational_snapshot(raw: &str) -> RelationalSnapshot {
    let mask = build_protection_mask(raw);
    let fact_bindings = extract_fact_bindings(raw);
    let numeric_sequence = extract_ordered_numbers(raw)
        .into_iter()
        .map(|(_, _, v)| v)
        .collect();
    let direction_pairs = extract_direction_pairs(raw);
    let polarity_and_bounds = extract_polarity_cues(raw);
    let question_marks = raw.chars().filter(|&c| c == '？' || c == '?').count();
    let question_phrases = QUESTION_PHRASES
        .iter()
        .filter(|p| raw.contains(**p))
        .map(|p| (*p).to_string())
        .collect();
    let locked_identifiers = mask
        .locked_byte_ranges
        .iter()
        .filter_map(|r| raw.get(r.clone()).map(|s| s.to_string()))
        .collect();

    RelationalSnapshot {
        raw: raw.to_string(),
        fact_bindings,
        numeric_sequence,
        direction_pairs,
        polarity_and_bounds,
        question_marks,
        question_phrases,
        locked_identifiers,
        raw_non_empty: !raw.trim().is_empty(),
        has_self_eval_budui: raw.contains("不对"),
        has_neg_intensity_repeat: raw.contains("不不不"),
    }
}

fn binding_matches(a: &FactBinding, b: &FactBinding) -> bool {
    a.canonical_num == b.canonical_num && a.unit == b.unit && a.anchor == b.anchor
}

fn binding_matches_relaxed_anchor(a: &FactBinding, b: &FactBinding) -> bool {
    a.canonical_num == b.canonical_num
        && a.unit == b.unit
        && (a.anchor == b.anchor || a.anchor.is_none() || b.anchor.is_none())
}

/// Checks whether `raw[..num_start]` ends with `百分之` separated only by
/// punctuation, whitespace, or common spoken hesitation fillers (e.g. `百分之，呃，二十二点三`).
fn has_split_percent_prefix(raw: &str, num_start: usize) -> bool {
    let before = &raw[..num_start];
    let c_start = before
        .rfind(['。', '！', '？', '；', ';', '\n'])
        .map(|i| i + before[i..].chars().next().map(char::len_utf8).unwrap_or(1))
        .unwrap_or(0);
    let local = &before[c_start..];
    let Some(pct_pos) = local.rfind("百分之") else {
        return false;
    };
    let mut gap = local[pct_pos + "百分之".len()..].trim();
    if gap.chars().count() > 16 {
        return false;
    }
    loop {
        let prev_len = gap.len();
        gap = gap.trim_matches(|c: char| {
            matches!(c, '，' | ',' | '、' | ' ' | '\t' | '…' | '.')
        });
        for filler in ["呃", "嗯", "啊", "额", "哦", "噢", "那个", "就是说", "就是", "这个"] {
            if let Some(rest) = gap.strip_prefix(filler) {
                gap = rest;
            }
        }
        if gap.len() == prev_len {
            break;
        }
    }
    gap.is_empty()
}

/// Validates that `candidate` preserves every un-edited fact binding, anchor association,
/// directional numeric order, polarity/bound cue, question marker, and locked identifier.
pub fn verify_relational_integrity(
    snapshot: &RelationalSnapshot,
    candidate: &str,
    applied_edits: &[AppliedEdit],
) -> Result<(), String> {
    if !snapshot.raw_non_empty {
        return Ok(());
    }
    if candidate.trim().is_empty() {
        return Err("candidate became empty".to_string());
    }

    // Determine whether an explicit self-repair or clause-revocation edit occurred.
    let has_repair_edit = applied_edits.iter().any(|e| {
        matches!(
            e.op,
            EditOpKind::Replace | EditOpKind::Revoke | EditOpKind::Delete
        ) && (8..=12).contains(&e.scenario_id)
    });

    // 1. Locked identifiers must remain intact unless inside a Scenario 12 full-clause Revoke.
    let revoked_texts: Vec<&str> = applied_edits
        .iter()
        .filter(|e| e.scenario_id == 12 && e.op == EditOpKind::Revoke)
        .map(|e| e.old_text.as_str())
        .collect();
    for id in &snapshot.locked_identifiers {
        if !candidate.contains(id.as_str())
            && !revoked_texts.iter().any(|rt| rt.contains(id.as_str()))
        {
            return Err(format!("locked identifier lost: {id}"));
        }
    }

    // 2. Preserve negation / intensity repeats ("不不不") and standalone evaluative "不对".
    if snapshot.has_neg_intensity_repeat && !candidate.contains("不不不") {
        return Err("negation intensity repeat lost: 不不不".to_string());
    }
    if snapshot.has_self_eval_budui && !has_repair_edit && !candidate.contains("不对") {
        return Err("evaluative negation lost without repair edit: 不对".to_string());
    }

    // 3. Polarity & bound cues must not be stripped unless inside an explicit Scenario 12 revoke/replace.
    let expected_cues = snapshot.polarity_and_bounds.clone();
    let candidate_cues = extract_polarity_cues(candidate);
    let mut allowed_cue_removals: Vec<String> = Vec::new();
    for edit in applied_edits {
        if matches!(edit.op, EditOpKind::Revoke | EditOpKind::Replace | EditOpKind::Delete)
            && (7..=12).contains(&edit.scenario_id)
        {
            let old_c = extract_polarity_cues(&edit.old_text);
            let mut new_c = extract_polarity_cues(&edit.new_text);
            for cue in old_c {
                if let Some(pos) = new_c.iter().position(|x| x == &cue) {
                    new_c.remove(pos);
                } else {
                    allowed_cue_removals.push(cue);
                }
            }
        }
    }
    let mut remaining_expected_cues = expected_cues;
    for rem in allowed_cue_removals {
        if let Some(pos) = remaining_expected_cues.iter().position(|c| c == &rem) {
            remaining_expected_cues.remove(pos);
        }
    }
    let mut cand_cue_pool = candidate_cues;
    for cue in &remaining_expected_cues {
        if let Some(pos) = cand_cue_pool.iter().position(|c| c == cue) {
            cand_cue_pool.remove(pos);
        } else {
            return Err(format!("polarity or bound cue lost: {cue}"));
        }
    }

    // 4. Question markers & phrases must not be dropped (adding '？' from spoken punct is allowed).
    let cand_qmarks = candidate.chars().filter(|&c| c == '？' || c == '?').count();
    let revoked_qmarks: usize = revoked_texts
        .iter()
        .map(|rt| rt.chars().filter(|&c| c == '？' || c == '?').count())
        .sum();
    if cand_qmarks + revoked_qmarks < snapshot.question_marks {
        return Err(format!(
            "question mark lost: raw={} cand={cand_qmarks}",
            snapshot.question_marks
        ));
    }
    for qp in &snapshot.question_phrases {
        if !candidate.contains(qp.as_str())
            && !revoked_texts.iter().any(|rt| rt.contains(qp.as_str()))
        {
            return Err(format!("question phrase lost: {qp}"));
        }
    }

    // 5. Directional numeric order check (catches 0.22 -> 0.18 swapped to 0.18 -> 0.22).
    if !has_repair_edit && !snapshot.direction_pairs.is_empty() {
        let cand_pairs = extract_direction_pairs(candidate);
        for dp in &snapshot.direction_pairs {
            let ok = cand_pairs.iter().any(|cp| {
                cp.cue == dp.cue && cp.from_num == dp.from_num && cp.to_num == dp.to_num
            });
            if !ok {
                return Err(format!(
                    "directional comparison altered: {} {} -> {}",
                    dp.cue, dp.from_num, dp.to_num
                ));
            }
        }
    }

    // 6. Relational (anchor, canonical_number, unit) binding conservation.
    let mut expected_bindings = snapshot.fact_bindings.clone();
    let mut has_itn_time_or_version = false;

    for edit in applied_edits {
        if edit.scenario_id == 13
            && (edit.new_text.contains(':')
                || edit.old_text.contains("点") && edit.new_text.matches('.').count() >= 2)
        {
            has_itn_time_or_version = true;
        }
        if !matches!(
            edit.op,
            EditOpKind::Replace | EditOpKind::Revoke | EditOpKind::Delete
        ) {
            continue;
        }
        // Only authorized semantic/norm stages (or explicit S14 ordinal list-marker rewrites)
        // may modify numeric/ordinal tokens.
        let is_s14_list_marker = edit.scenario_id == 14
            && (edit.old_text.starts_with('第')
                || edit.old_text.ends_with("项")
                || edit.old_text.ends_with("点")
                || edit.new_text.trim_end().ends_with('.'));
        if !(1..=13).contains(&edit.scenario_id) && !is_s14_list_marker {
            continue;
        }

        let old_b = extract_fact_bindings(&edit.old_text);
        let new_b = extract_fact_bindings(&edit.new_text);

        if edit.op == EditOpKind::Replace && old_b.len() == 1 && new_b.len() == 1 {
            // Preserve the original slot's anchor when old_text itself omits the anchor word.
            let slot_idx = expected_bindings
                .iter()
                .position(|eb| binding_matches_relaxed_anchor(eb, &old_b[0]))
                .or_else(|| {
                    if edit.scenario_id == 13 && old_b[0].unit == "%" {
                        expected_bindings.iter().position(|eb| {
                            eb.unit.is_empty()
                                && eb.canonical_num == old_b[0].canonical_num
                                && has_split_percent_prefix(&snapshot.raw, eb.byte_range.start)
                        })
                    } else {
                        None
                    }
                });
            if let Some(idx) = slot_idx {
                let slot = &mut expected_bindings[idx];
                slot.canonical_num = new_b[0].canonical_num.clone();
                slot.unit = new_b[0].unit.clone();
                slot.value = new_b[0].value;
                if new_b[0].anchor.is_some() {
                    slot.anchor = new_b[0].anchor.clone();
                }
                continue;
            }
        }

        for ob in &old_b {
            if let Some(pos) = expected_bindings
                .iter()
                .position(|eb| binding_matches(eb, ob))
                .or_else(|| {
                    expected_bindings
                        .iter()
                        .position(|eb| binding_matches_relaxed_anchor(eb, ob))
                })
            {
                expected_bindings.remove(pos);
            }
        }
        if edit.op == EditOpKind::Replace {
            for nb in new_b {
                expected_bindings.push(nb);
            }
        }
    }

    if !has_itn_time_or_version {
        let mut actual_bindings = extract_fact_bindings(candidate);
        for exp in &expected_bindings {
            if let Some(pos) = actual_bindings
                .iter()
                .position(|ab| binding_matches(ab, exp))
            {
                actual_bindings.remove(pos);
            } else if exp.anchor.is_none() {
                if let Some(pos) = actual_bindings
                    .iter()
                    .position(|ab| {
                        (ab.canonical_num == exp.canonical_num && ab.unit == exp.unit)
                            || (exp.unit.is_empty()
                                && ab.unit == "%"
                                && ab.canonical_num == exp.canonical_num
                                && has_split_percent_prefix(&snapshot.raw, exp.byte_range.start))
                    })
                {
                    actual_bindings.remove(pos);
                } else {
                    return Err(format!(
                        "fact binding lost or mutated: {:?} {}{}",
                        exp.anchor, exp.canonical_num, exp.unit
                    ));
                }
            } else if exp.unit.is_empty()
                && has_split_percent_prefix(&snapshot.raw, exp.byte_range.start)
            {
                if let Some(pos) = actual_bindings.iter().position(|ab| {
                    ab.unit == "%"
                        && ab.canonical_num == exp.canonical_num
                        && (ab.anchor == exp.anchor || ab.anchor.is_none())
                }) {
                    actual_bindings.remove(pos);
                } else {
                    return Err(format!(
                        "anchored fact binding lost or swapped: {:?} {}{}",
                        exp.anchor, exp.canonical_num, exp.unit
                    ));
                }
            } else {
                // Anchor was present in snapshot; require matching anchor + value + unit in candidate!
                return Err(format!(
                    "anchored fact binding lost or swapped: {:?} {}{}",
                    exp.anchor, exp.canonical_num, exp.unit
                ));
            }
        }
    }

    // Ensure non-empty duplicate count check didn't hallucinate extra bound loss for literal counts
    let _ = count_non_overlapping;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_quotes_versions_filenames_urls_and_alphanum_ids() {
        let quote = build_protection_mask("他说“明天开会，不对，后天”");
        assert_eq!(quote.locked_byte_ranges.len(), 1);
        assert!(quote.is_meta_preserve_utterance);
        let q_start = "他说“明天开会，不对，后天”".find("明天").unwrap();
        assert!(quote.overlaps(&(q_start..q_start + 6)));

        let code = build_protection_mask("别修改v0.9.7里的main.rs，编号A12件和A17以及302室。");
        let s = "别修改v0.9.7里的main.rs，编号A12件和A17以及302室。";
        for tok in ["v0.9.7", "main.rs", "A12件", "A17", "302室"] {
            let p = s.find(tok).unwrap();
            assert!(
                code.overlaps(&(p..p + tok.len())),
                "expected {tok} to be locked in {:?}",
                code.locked_byte_ranges
            );
        }

        let url = build_protection_mask("访问 https://example.com/a/b?x=1 查看结果");
        assert!(!url.locked_byte_ranges.is_empty());
    }

    #[test]
    fn detects_meta_preserve_and_imperative_edit_commands() {
        assert!(build_protection_mask("请原样保留：明天上班，不对，后天").is_meta_preserve_utterance);
        assert!(build_protection_mask("例如周三上线，不对，周五").is_meta_preserve_utterance);
        assert!(build_protection_mask("这条写的是：今天排8人，不对，10人").is_meta_preserve_utterance);
        assert!(build_protection_mask("他说周三不对，周四").is_meta_preserve_utterance);

        assert!(build_protection_mask("请把明天改成后天").is_imperative_edit_command);
        assert!(build_protection_mask("把按钮文字从今天改成明天").is_imperative_edit_command);
        assert!(build_protection_mask("请不要把周三改为周五").is_imperative_edit_command);
        assert!(build_protection_mask("保留周三，改成周五").is_imperative_edit_command);

        // Non-command cases must stay unlocked.
        assert!(!build_protection_mask("明天安排150人处理800件，不对，改成180人").is_imperative_edit_command);
        assert!(!build_protection_mask("刚刚说的 HTML 工具改成 Python 桌面工具").is_imperative_edit_command);
        assert!(!build_protection_mask("饼图不要了，其他保留。").is_imperative_edit_command);
    }

    #[test]
    fn fact_guard_catches_all_scenario_16_violations() {
        // Evaluative negation dropped
        let s1 = capture_relational_snapshot("这个数据不对，重新计算");
        assert!(verify_relational_integrity(&s1, "这个数据，重新计算", &[]).is_err());
        assert!(verify_relational_integrity(&s1, "这个数据不对，重新计算", &[]).is_ok());

        // Negation word dropped
        let s2 = capture_relational_snapshot("不要关闭自动更新");
        assert!(verify_relational_integrity(&s2, "关闭自动更新", &[]).is_err());

        // Bound condition dropped
        let s3 = capture_relational_snapshot("不超过150人");
        assert!(verify_relational_integrity(&s3, "150人", &[]).is_err());

        // Directional swap
        let s4 = capture_relational_snapshot("成本从0.22下降到0.18");
        assert!(verify_relational_integrity(&s4, "成本从0.18下降到0.22", &[]).is_err());
        assert!(verify_relational_integrity(&s4, "成本从0.22下降到0.18", &[]).is_ok());

        // ITN Chinese -> Arabic preserves direction and canonical number
        let s4_zh = capture_relational_snapshot("从零点二二下降到零点一八");
        assert!(verify_relational_integrity(&s4_zh, "从0.22下降到0.18", &[]).is_ok());
        assert!(verify_relational_integrity(&s4_zh, "从0.18下降到0.22", &[]).is_err());

        // Shift anchor swap (same digits present, wrong objects!)
        let s5 = capture_relational_snapshot("白班150人，夜班80人");
        assert!(verify_relational_integrity(&s5, "白班80人，夜班150人", &[]).is_err());
        assert!(verify_relational_integrity(&s5, "白班150人，夜班80人", &[]).is_ok());

        // Unit contrast dropped
        let s6 = capture_relational_snapshot("不是150人，是150件");
        assert!(verify_relational_integrity(&s6, "150人", &[]).is_err());

        // Question dropped
        let s7 = capture_relational_snapshot("你说的对不对");
        assert!(verify_relational_integrity(&s7, "你说的对", &[]).is_err());

        // Quoted span corrupted
        let s8 = capture_relational_snapshot("他说“明天开会，不对，后天”");
        assert!(verify_relational_integrity(&s8, "他说后天开会", &[]).is_err());

        // Locked identifiers lost
        let s9 = capture_relational_snapshot("别修改v0.9.7里的main.rs。");
        assert!(verify_relational_integrity(&s9, "修改main.rs。", &[]).is_err());
    }

    #[test]
    fn fact_guard_allows_authorized_self_repair_and_revoke() {
        let s = capture_relational_snapshot("明天白班150人，夜班80人，不对，白班180人");
        let edits = vec![
            AppliedEdit {
                scenario_id: 9,
                op: EditOpKind::Replace,
                old_text: "白班150人".to_string(),
                new_text: "白班180人".to_string(),
                reason: "unit and shift matched".to_string(),
            },
            AppliedEdit {
                scenario_id: 9,
                op: EditOpKind::Delete,
                old_text: "，不对，白班180人".to_string(),
                new_text: String::new(),
                reason: "consume repair clause".to_string(),
            },
        ];
        assert!(verify_relational_integrity(&s, "明天白班180人，夜班80人", &edits).is_ok());
        // If Night shift were accidentally changed too, verifier MUST still catch it!
        assert!(verify_relational_integrity(&s, "明天白班180人，夜班150人", &edits).is_err());

        let sr = capture_relational_snapshot("帮我生成一份 Excel 表格。算了，这个要求取消，直接做 HTML 看板。");
        let rev = vec![AppliedEdit {
            scenario_id: 12,
            op: EditOpKind::Revoke,
            old_text: "帮我生成一份 Excel 表格。算了，这个要求取消，".to_string(),
            new_text: String::new(),
            reason: "whole-clause cancel".to_string(),
        }];
        assert!(verify_relational_integrity(&sr, "直接做 HTML 看板。", &rev).is_ok());
    }

    #[test]
    fn skips_all_chinese_ordinals_preceded_by_di() {
        let bindings = extract_fact_bindings("我有三个问题第一个问题是延迟第二个问题是成本第三个问题是人效");
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].canonical_num, "3");
        assert_eq!(bindings[0].unit, "个");

        let list_bindings = extract_fact_bindings("第一项成本第二项效率第三项安全");
        assert!(list_bindings.is_empty());
    }

    #[test]
    fn s14_list_marker_edits_pass_while_item_quantities_stay_guarded() {
        let raw = "我现在有三个问题第一个问题是人效比较低第二个问题是成本超过500元第三个问题是人员流失严重";
        let snap = capture_relational_snapshot(raw);
        let edits = vec![
            AppliedEdit {
                scenario_id: 14,
                op: EditOpKind::Replace,
                old_text: "第一个问题是".to_string(),
                new_text: "1. ".to_string(),
                reason: "structured list marker".to_string(),
            },
            AppliedEdit {
                scenario_id: 14,
                op: EditOpKind::Replace,
                old_text: "第二个问题是".to_string(),
                new_text: "2. ".to_string(),
                reason: "structured list marker".to_string(),
            },
            AppliedEdit {
                scenario_id: 14,
                op: EditOpKind::Replace,
                old_text: "第三个问题是".to_string(),
                new_text: "3. ".to_string(),
                reason: "structured list marker".to_string(),
            },
        ];
        let good = "我现在有三个问题：\n\n1. 人效比较低。\n2. 成本超过500元。\n3. 人员流失严重。";
        assert!(verify_relational_integrity(&snap, good, &edits).is_ok());

        // Dropping 500元 inside item 2 must still be rejected.
        let bad = "我现在有三个问题：\n\n1. 人效比较低。\n2. 成本过高。\n3. 人员流失严重。";
        assert!(verify_relational_integrity(&snap, bad, &edits).is_err());
    }

    #[test]
    fn fact_guard_catches_time_of_day_anchor_swap() {
        let raw = "上午准备50箱水果，下午准备30箱饮料";
        let snap = capture_relational_snapshot(raw);
        assert!(verify_relational_integrity(&snap, "上午准备50箱水果，下午准备30箱饮料", &[]).is_ok());
        assert!(verify_relational_integrity(&snap, "上午准备30箱水果，下午准备50箱饮料", &[]).is_err());
    }

    #[test]
    fn fact_guard_catches_bound_loss_and_preserves_question_marks() {
        let snap = capture_relational_snapshot("至少保留120人，最多不超过180人，这样可以吗？");
        assert!(verify_relational_integrity(&snap, "保留120人，180人，这样可以吗？", &[]).is_err());
        assert!(verify_relational_integrity(&snap, "至少保留120人，最多不超过180人，这样可以吗。", &[]).is_err());
        assert!(verify_relational_integrity(&snap, "至少保留120人，最多不超过180人，这样可以吗？", &[]).is_ok());
    }

    #[test]
    fn percent_stutter_filler_split_and_data_units_handled_cleanly() {
        // Stuttered 百分之百分之七 must not fabricate 100%.
        let b = extract_fact_bindings("降低的是百分之百分之七");
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].canonical_num, "7");
        assert_eq!(b[0].unit, "%");

        // Filler-split 百分之，呃，二十二点三 -> 22.3% passes FactGuard even with S13 Replace edit.
        let s_split = capture_relational_snapshot("突发的事故。 占了百分之，呃，二十二点三。");
        let s13_edits = vec![AppliedEdit {
            scenario_id: 13,
            op: EditOpKind::Replace,
            old_text: "百分之二十二点三".to_string(),
            new_text: "22.3%".to_string(),
            reason: "itn percent".to_string(),
        }];
        assert!(verify_relational_integrity(&s_split, "突发的事故。 占了22.3%。", &s13_edits).is_ok());
        assert!(verify_relational_integrity(&s_split, "突发的事故。 占了23.3%。", &s13_edits).is_err());

        // Data/SI units like 8GB are not locked as alphanumeric IDs.
        let m = build_protection_mask("模型显存8GB，改为12GB，编号A17");
        let raw = "模型显存8GB，改为12GB，编号A17";
        let gb_pos = raw.find("8GB").unwrap();
        let id_pos = raw.find("A17").unwrap();
        assert!(!m.overlaps(&(gb_pos..gb_pos + 3)));
        assert!(m.overlaps(&(id_pos..id_pos + 3)));
    }

    #[test]
    fn example_cue_locks_short_or_quoted_but_allows_long_narrative() {
        // Short meta examples remain strictly protected.
        assert!(build_protection_mask("例如周三上线，不对，周五").is_meta_preserve_utterance);
        assert!(build_protection_mask("比如明天开会，呃，后天").is_meta_preserve_utterance);

        // Long transcript with colon/quote/repair next to 例如/比如 stays protected.
        let long_pad = "今天我们在会议上详细同步了仓储规划、物流调度、波次优化、人力排班以及设备巡检的全部进展，大家对整体方向达成一致。";
        let with_colon = format!("{long_pad} 比如：“明天开会，不对，后天”。");
        assert!(build_protection_mask(&with_colon).is_meta_preserve_utterance);

        let with_repair_same_sent = format!("{long_pad} 例如周三上线，不对，周五。");
        assert!(build_protection_mask(&with_repair_same_sent).is_meta_preserve_utterance);

        // Long conversational transcript with casual 比如 (no colon/quote/repair) stays unlocked for filler cleanup.
        let casual = format!("{long_pad} 比如呃你家附近停车场高峰期比较紧张，大家尽量提前出发。");
        assert!(!build_protection_mask(&casual).is_meta_preserve_utterance);
    }

    #[test]
    fn approximate_chinese_ranges_and_stutters_not_misread_as_digit_sequences() {
        assert!(extract_fact_bindings("每家都是两两三辆车，两三辆。").is_empty());
        assert!(extract_fact_bindings("大概三四个人，五六天完成，七八箱货").is_empty());
        assert_eq!(parse_numeric_str("两两三"), None);
        assert_eq!(parse_numeric_str("两三"), None);
        assert_eq!(parse_numeric_str("三四"), None);

        // Real digit-by-digit sequences (years, phones, zero-containing codes) stay valid.
        assert_eq!(parse_numeric_str("二零二六"), Some(2026.0));
        assert_eq!(parse_numeric_str("一三八零零零零一二三四"), Some(13800001234.0));
        assert_eq!(parse_numeric_str("一零一"), Some(101.0));
    }
}



