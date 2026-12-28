use crate::domain::{strip_all_punctuation, PunctuationStyle};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct ProtectedNumericFact {
    pub raw: String,
    pub canonical_value: f64,
    pub kind: NumericFactKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumericFactKind {
    Currency,
    Percent,
    Decimal,
    Quantity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfCorrectionInfo {
    pub marker: String,
    pub retracted_part: String,
    pub authoritative_part: String,
    pub retracted_tokens: Vec<String>,
    pub authoritative_tokens: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ProtectedFacts {
    pub effective_text: String,
    pub self_corrections: Vec<SelfCorrectionInfo>,
    pub numerics: Vec<ProtectedNumericFact>,
    pub dates_times: Vec<NormalizedDateTime>,
    pub identifiers: Vec<String>,
    pub polarity_groups: Vec<PolarityGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedDateTime {
    pub raw: String,
    pub kind: DateTimeKind,
    pub normalized: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateTimeKind {
    Date,
    Time,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PolarityGroup {
    Negation,
    Only,
    AtLeast,
    AtMost,
    Above,
    Below,
    Must,
    Exception,
    Before,
    After,
}

impl PolarityGroup {
    pub fn label(self) -> &'static str {
        match self {
            Self::Negation => "否定语义（不要/不能/没有/未/禁止等）",
            Self::Only => "排他限制（只/仅/唯一等）",
            Self::AtLeast => "下限条件（至少/不少于/不低于等）",
            Self::AtMost => "上限条件（最多/不超过等）",
            Self::Above => "大于/以上条件",
            Self::Below => "小于/以下/以内条件",
            Self::Must => "强制要求（必须/务必等）",
            Self::Exception => "例外条件（除非/除了等）",
            Self::Before => "截止/之前时间限制",
            Self::After => "之后/以后时间限制",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FactVerificationReport {
    pub violations: Vec<String>,
}

impl FactVerificationReport {
    pub fn is_ok(&self) -> bool {
        self.violations.is_empty()
    }

    pub fn format_violations(&self) -> String {
        self.violations
            .iter()
            .enumerate()
            .map(|(i, v)| format!("{}. {v}", i + 1))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl ProtectedFacts {
    pub fn is_empty(&self) -> bool {
        self.self_corrections.is_empty()
            && self.numerics.is_empty()
            && self.dates_times.is_empty()
            && self.identifiers.is_empty()
            && self.polarity_groups.is_empty()
    }

    pub fn render_prompt_block(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut parts = Vec::new();
        if !self.identifiers.is_empty() {
            parts.push(format!("标识符(原样): {}", self.identifiers.join(", ")));
        }
        if !self.numerics.is_empty() {
            let items: Vec<String> = self.numerics.iter().map(|n| n.raw.clone()).collect();
            parts.push(format!("数值(勿改): {}", items.join("、")));
        }
        if !self.dates_times.is_empty() {
            let items: Vec<String> = self.dates_times.iter().map(|d| d.raw.clone()).collect();
            parts.push(format!("日期时间(转阿拉伯数字): {}", items.join("、")));
        }
        if !self.polarity_groups.is_empty() {
            let items: Vec<&'static str> =
                self.polarity_groups.iter().map(|g| g.label()).collect();
            parts.push(format!("否定/限定(保留): {}", items.join("；")));
        }
        for sc in &self.self_corrections {
            parts.push(format!(
                "纠错替换: 删“{}”保留“{}”",
                sc.retracted_part, sc.authoritative_part
            ));
        }
        parts.join("\n")
    }
}

const CORRECTION_MARKERS: &[&str] = &[
    "说错了，",
    "说错了,",
    "说错了",
    "打错了，",
    "打错了,",
    "打错了",
    "搞错了，",
    "搞错了,",
    "搞错了",
    "口误，",
    "口误,",
    "口误",
    "更正一下，",
    "更正一下,",
    "更正一下",
    "重说一下，",
    "重说一下,",
    "重说一下",
    "我重新说，",
    "我重新说,",
    "前面不算，",
    "前面不算,",
    "不对不对，",
    "不对不对,",
    "不对不对",
    "不对，应该是",
    "不对,应该是",
    "不对，改到",
    "不对,改到",
    "不对，改成",
    "不对,改成",
    "不对，换成",
    "不对,换成",
    "算了，还是",
    "算了,还是",
    "算了还是",
    "不是，而是",
    "不是,而是",
    "wait no,",
    "i mean,",
];

pub fn has_self_correction_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    CORRECTION_MARKERS
        .iter()
        .any(|m| text.contains(m) || lower.contains(m))
}

fn is_ascii_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

fn strip_clause_tail_for_replacement(s: &str) -> &str {
    s.trim_end_matches(|c: char| matches!(c, '，' | ',' | '。' | '；' | ';' | '、' | ' ' | '\t'))
}

fn extract_simple_values_or_terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for num in extract_numerics(text) {
        out.push(num.raw);
    }
    for dt in extract_dates_times(text) {
        if !out.contains(&dt.raw) {
            out.push(dt.raw);
        }
    }
    for id in extract_identifiers(text) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn parse_self_corrections(raw: &str) -> (String, Vec<SelfCorrectionInfo>) {
    let structured = crate::correction::self_repair::extract_structured_repairs(raw, true, true);
    if !structured.is_empty() {
        let mut repair_input =
            crate::correction::CorrectionInput::for_dictation(raw, true, None, &[], None);
        repair_input.enable_itn = false;
        repair_input.enable_thousands_sep = false;
        repair_input.enable_24h_time = false;
        repair_input.enable_spoken_punct = false;
        repair_input.enable_structured_list = false;
        let repaired = crate::correction::self_repair::apply_self_repairs(raw, &repair_input);
        let effective_text = if repaired.deferred || repaired.text.trim().is_empty() {
            raw.to_string()
        } else {
            repaired.text
        };

        let infos = structured
            .into_iter()
            .map(|r| {
                let auth_tokens = extract_simple_values_or_terms(&r.new_text);
                let mut retracted_tokens = Vec::new();
                for tok in extract_simple_values_or_terms(&r.old_text) {
                    if !r.new_text.contains(&tok) && !auth_tokens.contains(&tok) {
                        retracted_tokens.push(tok);
                    }
                }
                if retracted_tokens.is_empty() && r.old_text != r.new_text {
                    retracted_tokens.push(r.old_text.clone());
                }
                let final_auth_tokens = if auth_tokens.is_empty() {
                    vec![r.new_text.clone()]
                } else {
                    auth_tokens
                };
                SelfCorrectionInfo {
                    marker: r.marker,
                    retracted_part: r.old_text,
                    authoritative_part: r.new_text,
                    retracted_tokens,
                    authoritative_tokens: final_auth_tokens,
                }
            })
            .collect();
        return (effective_text, infos);
    }

    // Fallback for multi-cue chained or English self-correction markers.
    let lower = raw.to_ascii_lowercase();
    for marker in CORRECTION_MARKERS {
        let hit = raw
            .find(marker)
            .or_else(|| lower.find(&marker.to_ascii_lowercase()));
        if let Some(pos) = hit {
            let before = strip_clause_tail_for_replacement(&raw[..pos]);
            let after_start = pos + marker.len();
            let after = raw[after_start..]
                .trim_start_matches(|c: char| matches!(c, '，' | ',' | '：' | ':' | ' '))
                .trim();
            if before.chars().count() >= 2 && after.chars().count() >= 1 {
                // Find the retracted clause (last clause before marker)
                let clause_start = before
                    .rfind(['，', ',', '。', '；', ';', '\n', '！', '？'])
                    .map(|idx| {
                        let ch_len = before[idx..]
                            .chars()
                            .next()
                            .map(char::len_utf8)
                            .unwrap_or(1);
                        idx + ch_len
                    })
                    .unwrap_or(0);
                let retracted_clause = before[clause_start..].trim().to_string();
                let auth_clause_end = after
                    .find(['。', '\n', '！', '？'])
                    .unwrap_or(after.len());
                let authoritative_clause = after[..auth_clause_end].trim().to_string();

                let mut retracted_tokens = Vec::new();
                let auth_tokens = extract_simple_values_or_terms(&authoritative_clause);
                for tok in extract_simple_values_or_terms(&retracted_clause) {
                    if !authoritative_clause.contains(&tok) && !auth_tokens.contains(&tok) {
                        retracted_tokens.push(tok);
                    }
                }

                // Effective text keeps any leading context before retracted_clause, then authoritative tail
                let prefix = before[..clause_start].trim();
                let effective_text = if prefix.is_empty() {
                    after.to_string()
                } else {
                    format!("{prefix} {after}")
                };

                let info = SelfCorrectionInfo {
                    marker: marker.trim_end_matches(['，', ',']).to_string(),
                    retracted_part: retracted_clause,
                    authoritative_part: authoritative_clause,
                    retracted_tokens,
                    authoritative_tokens: auth_tokens,
                };
                return (effective_text, vec![info]);
            }
        }
    }

    (raw.to_string(), Vec::new())
}

fn zh_digit_val(ch: char) -> Option<f64> {
    match ch {
        '零' | '〇' => Some(0.0),
        '一' | '壹' => Some(1.0),
        '二' | '两' | '贰' => Some(2.0),
        '三' | '叁' => Some(3.0),
        '四' | '肆' => Some(4.0),
        '五' | '伍' => Some(5.0),
        '六' | '陆' => Some(6.0),
        '七' | '柒' => Some(7.0),
        '八' | '捌' => Some(8.0),
        '九' | '玖' => Some(9.0),
        _ => None,
    }
}

/// Parses Chinese numerals like "十五", "三千五百", "两万八", "两点五", or Arabic floats like "1,250.5".
pub fn parse_flexible_number(raw: &str) -> Option<f64> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, ',' | ' '))
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    if let Ok(v) = cleaned.parse::<f64>() {
        return Some(v);
    }

    // Handle Arabic + Chinese scale (e.g., "3.5万", "2千")
    for (suffix, mult) in [("亿", 1e8), ("万", 1e4), ("千", 1e3), ("百", 1e2)] {
        if let Some(prefix) = cleaned.strip_suffix(suffix) {
            if let Ok(v) = prefix.parse::<f64>() {
                return Some(v * mult);
            }
        }
    }

    // Handle Chinese decimal "两点五" / "三点一四"
    if let Some((int_s, frac_s)) = cleaned.split_once('点') {
        let int_val = if int_s.is_empty() {
            0.0
        } else {
            parse_zh_integer(int_s)?
        };
        if frac_s.is_empty() {
            return None;
        }
        let mut frac_str = String::new();
        for ch in frac_s.chars() {
            if let Some(d) = zh_digit_val(ch) {
                frac_str.push(char::from(b'0' + (d as u8)));
            } else if ch.is_ascii_digit() {
                frac_str.push(ch);
            } else {
                return None;
            }
        }
        let composed = format!("{}.{}", int_val as i64, frac_str);
        return composed.parse::<f64>().ok();
    }

    parse_zh_integer(&cleaned)
}

fn parse_zh_integer(s: &str) -> Option<f64> {
    if let Ok(v) = s.parse::<f64>() {
        return Some(v);
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut total = 0.0_f64;
    let mut section = 0.0_f64;
    let mut current_digit: Option<f64> = None;
    let mut last_unit: Option<f64> = None;
    let mut saw_any = false;

    for ch in chars {
        if let Some(d) = zh_digit_val(ch) {
            saw_any = true;
            current_digit = Some(d);
            last_unit = None;
        } else {
            let unit = match ch {
                '十' | '拾' => 10.0,
                '百' | '佰' => 100.0,
                '千' | '仟' => 1000.0,
                '万' => {
                    saw_any = true;
                    let part = section + current_digit.take().unwrap_or(0.0);
                    total += if part == 0.0 { 1.0 } else { part } * 10_000.0;
                    section = 0.0;
                    last_unit = Some(10_000.0);
                    continue;
                }
                '亿' => {
                    saw_any = true;
                    let part = section + current_digit.take().unwrap_or(0.0);
                    total += if part == 0.0 { 1.0 } else { part } * 100_000_000.0;
                    section = 0.0;
                    last_unit = Some(100_000_000.0);
                    continue;
                }
                _ => return None,
            };
            saw_any = true;
            let digit = current_digit.take().unwrap_or(if unit == 10.0 && section == 0.0 {
                1.0
            } else {
                0.0
            });
            section += digit * unit;
            last_unit = Some(unit);
        }
    }

    if !saw_any {
        return None;
    }

    // Colloquial shorthand: "两万八" = 28000, "三千五" = 3500, "三百五" = 350
    if let (Some(d), Some(lu)) = (current_digit, last_unit) {
        if d > 0.0 && lu >= 100.0 {
            total += section + d * (lu / 10.0);
            return Some(total);
        }
    }

    Some(total + section + current_digit.unwrap_or(0.0))
}

fn is_zh_numeral_char(ch: char) -> bool {
    zh_digit_val(ch).is_some()
        || matches!(
            ch,
            '十' | '拾' | '百' | '佰' | '千' | '仟' | '万' | '亿' | '点'
        )
}

fn collect_number_spans(text: &str) -> Vec<(usize, usize, String, f64)> {
    let mut spans = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (byte_start, ch) = chars[i];
        // Arabic number span
        if ch.is_ascii_digit() {
            // Skip version-like tokens such as "0.9.6" or identifiers like "v0" / "x64"
            if byte_start > 0 {
                let prev = text[..byte_start].chars().next_back().unwrap_or(' ');
                if prev.is_ascii_alphabetic() || prev == '_' {
                    i += 1;
                    continue;
                }
            }
            let mut j = i + 1;
            let mut dot_count = 0usize;
            while j < chars.len() {
                let c = chars[j].1;
                if c.is_ascii_digit() || (c == ',' && j + 1 < chars.len() && chars[j + 1].1.is_ascii_digit()) {
                    j += 1;
                } else if c == '.' && j + 1 < chars.len() && chars[j + 1].1.is_ascii_digit() {
                    dot_count += 1;
                    j += 1;
                } else {
                    break;
                }
            }
            // Also include trailing Chinese scale unit (万/千/亿) if immediately attached
            let mut end_byte = if j < chars.len() { chars[j].0 } else { text.len() };
            let trailing_ch = chars.get(j).map(|p| p.1);
            if dot_count <= 1 && matches!(trailing_ch, Some('万' | '亿' | '千')) {
                // Only attach 千 if not followed by 兆/克/瓦 etc? Keep simple for currency/quantities
                j += 1;
                end_byte = if j < chars.len() { chars[j].0 } else { text.len() };
            }
            // Skip multi-dot versions (0.9.6) or IP-like tokens
            if dot_count <= 1 {
                let next_ch = chars.get(j).map(|p| p.1).unwrap_or(' ');
                if !next_ch.is_ascii_alphabetic() || matches!(next_ch, 'b' | 'B' | 'k' | 'K' | 'm' | 'M' | 'g' | 'G' | 't' | 'T' | 's' | 'h' | 'x') {
                    let raw_num = &text[byte_start..end_byte];
                    if let Some(val) = parse_flexible_number(raw_num) {
                        spans.push((byte_start, end_byte, raw_num.to_string(), val));
                    }
                }
            }
            i = j;
            continue;
        }

        // Chinese numeral span
        if is_zh_numeral_char(ch) && ch != '点' {
            let mut j = i + 1;
            while j < chars.len() && is_zh_numeral_char(chars[j].1) {
                j += 1;
            }
            let end_byte = if j < chars.len() { chars[j].0 } else { text.len() };
            let raw_zh = &text[byte_start..end_byte];
            // Avoid single ambiguity words like "一点"/"一直" unless numeric unit follows
            if raw_zh != "一点" {
                if let Some(val) = parse_flexible_number(raw_zh) {
                    spans.push((byte_start, end_byte, raw_zh.to_string(), val));
                }
            }
            i = j;
            continue;
        }

        i += 1;
    }
    spans
}

fn push_unique_numeric(out: &mut Vec<ProtectedNumericFact>, fact: ProtectedNumericFact) {
    let dup = out.iter().any(|existing| {
        existing.kind == fact.kind
            && (existing.canonical_value - fact.canonical_value).abs() < 1e-6
    });
    if !dup {
        out.push(fact);
    }
}

pub fn extract_numerics(text: &str) -> Vec<ProtectedNumericFact> {
    let mut out = Vec::new();
    let num_spans = collect_number_spans(text);

    for (start, end, raw_num, val) in &num_spans {
        let before = &text[..*start];
        let after = &text[*end..];
        let after_trim = after.trim_start();
        let before_trim = before.trim_end();

        // 1. Check percentages
        if after_trim.starts_with('%') || after_trim.starts_with('％') {
            push_unique_numeric(
                &mut out,
                ProtectedNumericFact {
                    raw: format!("{raw_num}%"),
                    canonical_value: *val,
                    kind: NumericFactKind::Percent,
                },
            );
            continue;
        }
        if let Some(unit) = ["个点", "百分点"]
            .iter()
            .find(|u| after_trim.starts_with(**u))
        {
            push_unique_numeric(
                &mut out,
                ProtectedNumericFact {
                    raw: format!("{raw_num}{unit}"),
                    canonical_value: *val,
                    kind: NumericFactKind::Percent,
                },
            );
            continue;
        }
        if before_trim.ends_with("百分之") {
            push_unique_numeric(
                &mut out,
                ProtectedNumericFact {
                    raw: format!("百分之{raw_num}"),
                    canonical_value: *val,
                    kind: NumericFactKind::Percent,
                },
            );
            continue;
        }
        if after_trim.starts_with('折') {
            let pct = if *val < 10.0 { val * 10.0 } else { *val };
            push_unique_numeric(
                &mut out,
                ProtectedNumericFact {
                    raw: format!("{raw_num}折"),
                    canonical_value: pct,
                    kind: NumericFactKind::Percent,
                },
            );
            continue;
        }

        // 2. Check currency
        let has_prefix_currency = ['¥', '￥', '$', '€']
            .iter()
            .any(|sym| before_trim.ends_with(*sym))
            || before_trim.ends_with("USD")
            || before_trim.ends_with("RMB");
        let currency_suffix = [
            "万元", "万块", "亿元", "元", "块钱", "块", "美元", "美金", "人民币", "港币", "日元",
        ]
        .iter()
        .find(|u| after_trim.starts_with(**u))
        .copied();
        if has_prefix_currency || currency_suffix.is_some() {
            let mult = match currency_suffix {
                Some("万元") | Some("万块") => 10_000.0,
                Some("亿元") => 100_000_000.0,
                _ => 1.0,
            };
            let disp = if let Some(suf) = currency_suffix {
                format!("{raw_num}{suf}")
            } else {
                let sym = before_trim.chars().next_back().unwrap_or('¥');
                format!("{sym}{raw_num}")
            };
            push_unique_numeric(
                &mut out,
                ProtectedNumericFact {
                    raw: disp,
                    canonical_value: val * mult,
                    kind: NumericFactKind::Currency,
                },
            );
            continue;
        }

        // Skip numbers that are actually part of dates/times (年/月/日/号/点/分/:/-)
        if after_trim.starts_with(['年', '月', '日', '号', '点', ':'])
            || (after.starts_with('-') && after[1..].chars().next().is_some_and(|c| c.is_ascii_digit()))
            || (before.ends_with([':', '-', '/']) && !before_trim.ends_with("RMB"))
        {
            continue;
        }

        // 3. Check quantities with explicit units
        let qty_units = [
            "毫秒", "分钟", "小时", "阶段", "个", "台", "件", "份", "次", "天", "周", "岁", "人", "家",
            "位", "种", "条", "行", "页", "批", "项", "套", "倍", "ms", "KB", "MB", "GB", "TB", "B", "G", "kg",
        ];
        if let Some(unit) = qty_units.iter().find(|u| after_trim.starts_with(**u)) {
            push_unique_numeric(
                &mut out,
                ProtectedNumericFact {
                    raw: format!("{raw_num}{unit}"),
                    canonical_value: *val,
                    kind: NumericFactKind::Quantity,
                },
            );
            continue;
        }

        // 4. Explicit decimals (even without unit, e.g., 3.14, 0.95, 两点五)
        if raw_num.contains('.') || raw_num.contains('点') {
            push_unique_numeric(
                &mut out,
                ProtectedNumericFact {
                    raw: raw_num.clone(),
                    canonical_value: *val,
                    kind: NumericFactKind::Decimal,
                },
            );
        }
    }

    out
}

pub fn extract_dates_times(text: &str) -> Vec<NormalizedDateTime> {
    let mut out = Vec::new();
    let mut push_dt = |raw: String, kind: DateTimeKind, normalized: String| {
        if !out
            .iter()
            .any(|d: &NormalizedDateTime| d.kind == kind && d.normalized == normalized)
        {
            out.push(NormalizedDateTime {
                raw,
                kind,
                normalized,
            });
        }
    };

    // 1. Arabic/Chinese M月D日 / M月D号 and YYYY年M月D日
    let spans = collect_number_spans(text);
    for idx in 0..spans.len() {
        let (s0, e0, r0, v0) = &spans[idx];
        let after0 = text[*e0..].trim_start();
        if after0.starts_with('年') {
            if let Some((s1, e1, r1, v1)) = spans.get(idx + 1) {
                let between01 = &text[*e0..*s1];
                if between01.trim() == "年" && text[*e1..].trim_start().starts_with('月') {
                    if let Some((s2, e2, r2, v2)) = spans.get(idx + 2) {
                        let between12 = &text[*e1..*s2];
                        let after2 = text[*e2..].trim_start();
                        if between12.trim() == "月"
                            && (after2.starts_with('日') || after2.starts_with('号'))
                        {
                            let unit_ch = after2.chars().next().unwrap_or('日');
                            push_dt(
                                format!("{r0}年{r1}月{r2}{unit_ch}"),
                                DateTimeKind::Date,
                                format!("D:{}-{}-{}", *v0 as i64, *v1 as i64, *v2 as i64),
                            );
                            continue;
                        }
                    }
                    push_dt(
                        format!("{r0}年{r1}月"),
                        DateTimeKind::Date,
                        format!("YM:{}-{}", *v0 as i64, *v1 as i64),
                    );
                }
            }
        } else if after0.starts_with('月') {
            let month = *v0 as i64;
            if (1..=12).contains(&month) {
                if let Some((s1, e1, r1, v1)) = spans.get(idx + 1) {
                    let between = &text[*e0..*s1];
                    let after1 = text[*e1..].trim_start();
                    if between.trim() == "月"
                        && (after1.starts_with('日') || after1.starts_with('号'))
                    {
                        let day = *v1 as i64;
                        if (1..=31).contains(&day) {
                            let unit_ch = after1.chars().next().unwrap_or('日');
                            push_dt(
                                format!("{r0}月{r1}{unit_ch}"),
                                DateTimeKind::Date,
                                format!("MD:{month}-{day}"),
                            );
                        }
                    }
                }
            }
        }

        // Check Time: N点 / N点半 / N点M分 / HH:MM (never treat ordinals like "第1点/第2点" as clock times).
        let preceded_by_di = text[..*s0].trim_end().ends_with('第');
        if after0.starts_with('点') && !after0.starts_with("百分点") && !preceded_by_di {
            let hour = *v0 as i64;
            if (0..=24).contains(&hour) {
                let after_dian = after0['点'.len_utf8()..].trim_start();
                let mut minute = 0i64;
                let mut raw_time = format!("{r0}点");
                if after_dian.starts_with('半') {
                    minute = 30;
                    raw_time = format!("{r0}点半");
                } else if after_dian.starts_with("一刻") {
                    minute = 15;
                    raw_time = format!("{r0}点一刻");
                } else if after_dian.starts_with("三刻") {
                    minute = 45;
                    raw_time = format!("{r0}点三刻");
                } else if let Some((s1, e1, r1, v1)) = spans.get(idx + 1) {
                    let between = &text[*e0..*s1];
                    if between.trim() == "点" {
                        let m = *v1 as i64;
                        if (0..=59).contains(&m) {
                            minute = m;
                            let suffix = if text[*e1..].trim_start().starts_with('分') {
                                "分"
                            } else {
                                ""
                            };
                            raw_time = format!("{r0}点{r1}{suffix}");
                        }
                    }
                }
                let period_offset = if text[..*s0].ends_with(['午', '上'])
                    && (text[..*s0].ends_with("下午") || text[..*s0].ends_with("晚上"))
                    && (1..=11).contains(&hour)
                {
                    12
                } else {
                    0
                };
                push_dt(
                    raw_time,
                    DateTimeKind::Time,
                    format!("T:{:02}:{:02}", (hour + period_offset) % 24, minute),
                );
            }
        } else if text[*e0..].starts_with(':') {
            if let Some((s1, _e1, r1, v1)) = spans.get(idx + 1) {
                if *s1 == *e0 + 1 {
                    let hour = *v0 as i64;
                    let minute = *v1 as i64;
                    if (0..=23).contains(&hour) && (0..=59).contains(&minute) {
                        let period_offset = if (text[..*s0].trim_end().ends_with("下午")
                            || text[..*s0].trim_end().ends_with("晚上"))
                            && (1..=11).contains(&hour)
                        {
                            12
                        } else {
                            0
                        };
                        push_dt(
                            format!("{r0}:{r1}"),
                            DateTimeKind::Time,
                            format!("T:{:02}:{:02}", (hour + period_offset) % 24, minute),
                        );
                    }
                }
            }
        }
    }

    // 2. ISO dates YYYY-MM-DD or YYYY/MM/DD
    for token in text.split(|c: char| c.is_whitespace() || is_cjk_char(c) || matches!(c, '，' | '。' | '；' | '（' | '）' | '(' | ')')) {
        let trimmed = token.trim_matches(|c: char| matches!(c, ',' | '.' | ':' | ';'));
        for sep in ['-', '/'] {
            let parts: Vec<&str> = trimmed.split(sep).collect();
            if parts.len() == 3
                && parts[0].len() == 4
                && parts[0].chars().all(|c| c.is_ascii_digit())
                && (1..=2).contains(&parts[1].len())
                && parts[1].chars().all(|c| c.is_ascii_digit())
                && (1..=2).contains(&parts[2].len())
                && parts[2].chars().all(|c| c.is_ascii_digit())
            {
                if let (Ok(y), Ok(m), Ok(d)) = (
                    parts[0].parse::<i64>(),
                    parts[1].parse::<i64>(),
                    parts[2].parse::<i64>(),
                ) {
                    if (1..=12).contains(&m) && (1..=31).contains(&d) {
                        push_dt(
                            trimmed.to_string(),
                            DateTimeKind::Date,
                            format!("D:{y}-{m}-{d}"),
                        );
                    }
                }
            }
        }
    }

    // 3. Key relative date anchors
    for kw in [
        "今天", "明天", "后天", "昨天", "前天", "下周一", "下周二", "下周三", "下周四", "下周五",
        "下周六", "下周日", "本周一", "本周二", "本周三", "本周四", "本周五", "本周", "下周",
        "下个月", "上个月", "月底", "年底", "Q1", "Q2", "Q3", "Q4",
    ] {
        if text.contains(kw) {
            push_dt(kw.to_string(), DateTimeKind::Date, format!("REL:{kw}"));
        }
    }

    out
}

const KNOWN_FILE_EXTS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "json", "toml", "yaml", "yml", "md", "txt", "py", "go",
    "java", "cpp", "hpp", "c", "h", "css", "html", "sh", "ps1", "plist", "dmg", "exe", "wav",
    "mp3", "shionlog", "shionwav", "shionmem", "env", "sql", "xml", "lock", "csv", "pdf", "png",
    "jpg", "jpeg", "svg", "gguf", "onnx", "app", "msi",
];

fn is_internal_model_tag(tok: &str) -> bool {
    matches!(
        tok.trim().to_ascii_lowercase().as_str(),
        "asr_text"
            | "im_start"
            | "im_end"
            | "audio_start"
            | "audio_end"
            | "audio_pad"
            | "endoftext"
            | "protected_facts"
            | "emo_unknown"
    )
}

fn looks_like_code_identifier(tok: &str) -> bool {
    if tok.len() < 2 || tok.len() > 96 || is_internal_model_tag(tok) {
        return false;
    }
    if tok.contains('/') || tok.contains('\\') {
        return tok.chars().any(|c| c.is_ascii_alphanumeric())
            && !tok.starts_with("http");
    }
    // File with extension (e.g. Cargo.toml, lib.rs, vault.rs)
    if let Some((stem, ext)) = tok.rsplit_once('.') {
        if !stem.is_empty()
            && stem.chars().all(|c| is_ascii_ident_char(c) || c == '-' || c == '.')
            && KNOWN_FILE_EXTS.contains(&ext.to_ascii_lowercase().as_str())
        {
            return true;
        }
    }
    // snake_case or SCREAMING_SNAKE (excluding markdown or trailing underscore)
    if tok.contains('_')
        && !tok.starts_with('_')
        && !tok.ends_with('_')
        && tok.chars().all(|c| is_ascii_ident_char(c))
    {
        return true;
    }
    // CLI flags like --bundles or --force
    if tok.starts_with("--") && tok.len() >= 4 && tok[2..].chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return true;
    }
    // Version tags like v0.9.6 or v1.2
    if tok.starts_with('v')
        && tok.len() >= 4
        && tok[1..].chars().next().is_some_and(|c| c.is_ascii_digit())
        && tok[1..].contains('.')
        && tok[1..].chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return true;
    }
    // camelCase or PascalCase (contains lower->upper transition)
    let chars: Vec<char> = tok.chars().collect();
    if chars
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
    {
        let has_lower_to_upper = chars
            .windows(2)
            .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
        if has_lower_to_upper {
            return true;
        }
        // Alpha + Digit mixed identifier like Qwen3, v0, gpt4o, Llama3, API_v2
        let has_alpha = chars.iter().any(|c| c.is_ascii_alphabetic());
        let has_digit = chars.iter().any(|c| c.is_ascii_digit());
        if has_alpha && has_digit && !tok.ends_with("GB") && !tok.ends_with("MB") && !tok.ends_with("KB") && !tok.ends_with("TB") && !tok.ends_with("ms") {
            return true;
        }
        // Multi-word kebab-case identifier (e.g. llama-server, sherpa-onnx, cloud-api)
        if tok.contains('-')
            && !tok.starts_with('-')
            && !tok.ends_with('-')
            && tok.split('-').filter(|p| !p.is_empty()).count() >= 2
        {
            return true;
        }
    }
    false
}

pub fn extract_identifiers(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for seg in text.split(|c: char| {
        c.is_whitespace()
            || is_cjk_char(c)
            || matches!(
                c,
                '，' | '。' | '！' | '？' | '；' | '：' | '、' | '（' | '）' | '【' | '】'
                    | '《' | '》' | '“' | '”' | '‘' | '’' | ',' | ';' | '(' | ')' | '[' | ']'
                    | '{' | '}' | '<' | '>' | '"' | '\'' | '`'
            )
    }) {
        let trimmed = seg.trim_matches(|c: char| matches!(c, '.' | ':' | '!' | '?'));
        if looks_like_code_identifier(trimmed) && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn contains_ascii_word(haystack_lower: &str, word: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = haystack_lower[start..].find(word) {
        let abs = start + rel;
        let end = abs + word.len();
        let before_ok = abs == 0
            || !haystack_lower[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after_ok = end >= haystack_lower.len()
            || !haystack_lower[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn strip_a_not_a_questions(text: &str) -> String {
    let mut s = text.to_string();
    for pat in ["要不要", "是不是", "有没有", "能不能", "可不可以", "行不行", "好不好", "对不对", "算了"] {
        s = s.replace(pat, " ");
    }
    s
}

fn contains_negation_cue(text: &str) -> bool {
    let cleaned = strip_a_not_a_questions(text);
    const ZH_NEG: &[&str] = &[
        "千万别", "不要", "禁止", "严禁", "不得", "不可", "不可以", "不能", "不允许", "切勿",
        "尚未", "还未", "从未", "并未", "未曾", "未能", "未完成", "没有", "不是", "并非",
        "无需", "不用", "不必", "别再", "别忘", "别把", "别乱", "没法", "没能", "无法",
        "无权", "无效", "不可用", "莫要", "非得", "非要",
    ];
    if ZH_NEG.iter().any(|c| cleaned.contains(c)) {
        return true;
    }
    let lower = cleaned.to_ascii_lowercase();
    for w in ["don't", "do not", "cannot", "can't", "never", "not", "without", "no"] {
        if contains_ascii_word(&lower, w) {
            return true;
        }
    }
    false
}

fn has_polarity_group(text: &str, group: PolarityGroup) -> bool {
    let cleaned = strip_a_not_a_questions(text);
    let lower = cleaned.to_ascii_lowercase();
    match group {
        PolarityGroup::Negation => contains_negation_cue(text),
        PolarityGroup::Only => {
            ["只能", "只需", "只有", "只是", "仅限", "仅支持", "仅在", "仅用于", "唯一", "仅仅"]
                .iter()
                .any(|c| cleaned.contains(c))
                || contains_ascii_word(&lower, "only")
        }
        PolarityGroup::AtLeast => {
            ["至少", "最少", "不低于", "不少于"]
                .iter()
                .any(|c| cleaned.contains(c))
                || lower.contains("at least")
        }
        PolarityGroup::AtMost => {
            ["最多", "至多", "不超过", "上限"]
                .iter()
                .any(|c| cleaned.contains(c))
                || lower.contains("at most")
        }
        PolarityGroup::Above => {
            // Avoid matching inside "不超过"
            let stripped = cleaned.replace("不超过", " ");
            ["以上", "超过", "大于", "高于"]
                .iter()
                .any(|c| stripped.contains(c))
        }
        PolarityGroup::Below => {
            let stripped = cleaned.replace("不低于", " ");
            ["以下", "低于", "小于", "以内"]
                .iter()
                .any(|c| stripped.contains(c))
        }
        PolarityGroup::Must => {
            ["必须", "务必", "一定要", "一定得"]
                .iter()
                .any(|c| cleaned.contains(c))
                || contains_ascii_word(&lower, "must")
        }
        PolarityGroup::Exception => {
            ["除非", "除了", "除外"]
                .iter()
                .any(|c| cleaned.contains(c))
                || contains_ascii_word(&lower, "except")
                || contains_ascii_word(&lower, "unless")
        }
        PolarityGroup::Before => {
            ["之前", "截至", "截止"]
                .iter()
                .any(|c| cleaned.contains(c))
                || contains_ascii_word(&lower, "before")
        }
        PolarityGroup::After => {
            ["之后", "以后"]
                .iter()
                .any(|c| cleaned.contains(c))
                || contains_ascii_word(&lower, "after")
        }
    }
}

pub fn extract_polarity_groups(text: &str) -> Vec<PolarityGroup> {
    let all = [
        PolarityGroup::Negation,
        PolarityGroup::Only,
        PolarityGroup::AtLeast,
        PolarityGroup::AtMost,
        PolarityGroup::Above,
        PolarityGroup::Below,
        PolarityGroup::Must,
        PolarityGroup::Exception,
        PolarityGroup::Before,
        PolarityGroup::After,
    ];
    all.into_iter()
        .filter(|g| has_polarity_group(text, *g))
        .collect()
}

pub fn extract_protected_facts(raw_text: &str) -> ProtectedFacts {
    let (effective_text, self_corrections) = parse_self_corrections(raw_text.trim());
    let numerics = extract_numerics(&effective_text);
    let dates_times = extract_dates_times(&effective_text);
    let identifiers = extract_identifiers(&effective_text);
    let polarity_groups = extract_polarity_groups(&effective_text);
    ProtectedFacts {
        effective_text,
        self_corrections,
        numerics,
        dates_times,
        identifiers,
        polarity_groups,
    }
}

/// Restores exact identifier casing if an LLM only altered letter casing (e.g., `mainworkbench.tsx` -> `MainWorkbench.tsx`).
pub fn try_deterministic_identifier_repair(facts: &ProtectedFacts, output: &str) -> String {
    let mut repaired = output.to_string();
    for ident in &facts.identifiers {
        if repaired.contains(ident.as_str()) {
            continue;
        }
        let target_lower = ident.to_ascii_lowercase();
        let lower_out = repaired.to_ascii_lowercase();
        if let Some(pos) = lower_out.find(&target_lower) {
            let end = pos + target_lower.len();
            if repaired.is_char_boundary(pos) && repaired.is_char_boundary(end) {
                let before_ok = pos == 0
                    || !repaired[..pos]
                        .chars()
                        .next_back()
                        .is_some_and(is_ascii_ident_char);
                let after_ok = end >= repaired.len()
                    || !repaired[end..]
                        .chars()
                        .next()
                        .is_some_and(is_ascii_ident_char);
                if before_ok && after_ok {
                    repaired.replace_range(pos..end, ident);
                }
            }
        }
    }
    repaired
}

fn output_contains_numeric_value(output: &str, expected: &ProtectedNumericFact) -> bool {
    let out_nums = extract_numerics(output);
    if out_nums.iter().any(|n| {
        let same_kind = if expected.kind == NumericFactKind::Percent {
            n.kind == NumericFactKind::Percent
        } else {
            matches!(
                n.kind,
                NumericFactKind::Decimal | NumericFactKind::Quantity | NumericFactKind::Currency
            )
        };
        same_kind && (n.canonical_value - expected.canonical_value).abs() < 1e-4
    }) {
        return true;
    }
    if expected.kind == NumericFactKind::Percent {
        return false;
    }
    // Fallback raw span check for shifted unit phrasing (e.g. "三台" -> "3 个"),
    // skipping numbers that belong to date/time expressions like "3点半" or "5月12日".
    for (start, end, _raw_span, val) in collect_number_spans(output) {
        if (val - expected.canonical_value).abs() >= 1e-4 {
            continue;
        }
        let before = &output[..start];
        let after = &output[end..];
        let after_trim = after.trim_start();
        let before_trim = before.trim_end();
        let is_dt_number = after_trim.starts_with(['年', '月', '日', '号', '点', ':'])
            || (after.starts_with('-') && after[1..].chars().next().is_some_and(|c| c.is_ascii_digit()))
            || (before.ends_with([':', '-', '/']) && !before_trim.ends_with("RMB"));
        if !is_dt_number {
            return true;
        }
    }
    false
}

pub fn verify_output(facts: &ProtectedFacts, output: &str) -> FactVerificationReport {
    let mut violations = Vec::new();
    let trimmed = output.trim();
    if trimmed.is_empty() {
        violations.push("输出不能为空".to_string());
        return FactVerificationReport { violations };
    }

    // 1. Verify exact identifiers preserved verbatim
    for ident in &facts.identifiers {
        if !trimmed.contains(ident.as_str()) {
            violations.push(format!("关键标识符/文件名“{ident}”被修改或丢失"));
        }
    }

    // 2. Verify numeric values (amounts, percentages, decimals, quantities)
    for num in &facts.numerics {
        if !output_contains_numeric_value(trimmed, num) {
            violations.push(format!("关键数值/金额/百分比“{}”被修改或丢失", num.raw));
        }
    }

    // 3. Verify dates & times (allow Chinese <-> Arabic / 3点半 <-> 15:30 normalized forms)
    let out_dts = extract_dates_times(trimmed);
    for dt in &facts.dates_times {
        let matched = trimmed.contains(dt.raw.as_str())
            || out_dts.iter().any(|o| o.normalized == dt.normalized)
            || (dt.kind == DateTimeKind::Time
                && dt
                    .normalized
                    .strip_prefix("T:")
                    .and_then(|hhmm| hhmm.split_once(':'))
                    .is_some_and(|(h_s, m_s)| {
                        if let (Ok(h), Ok(m)) = (h_s.parse::<i64>(), m_s.parse::<i64>()) {
                            let h12 = if h > 12 { h - 12 } else { h };
                            out_dts.iter().any(|o| {
                                o.normalized == format!("T:{h12:02}:{m:02}")
                                    || o.normalized == format!("T:{:02}:{m:02}", (h + 12) % 24)
                            })
                        } else {
                            false
                        }
                    }));
        if !matched {
            violations.push(format!("关键日期/时间“{}”被修改或丢失", dt.raw));
        }
    }

    // 4. Verify negation & limiting condition polarity groups
    for group in &facts.polarity_groups {
        if !has_polarity_group(trimmed, *group) {
            violations.push(format!("语义约束缺失或被反转：{}", group.label()));
        }
    }

    // 5. Verify spoken self-corrections retracted old slips and kept authoritative corrections
    for sc in &facts.self_corrections {
        let auth_nums = extract_numerics(&sc.authoritative_part);
        for bad in &sc.retracted_tokens {
            let mut leaked = trimmed.contains(bad.as_str());
            if !leaked {
                for bad_nf in extract_numerics(bad) {
                    let also_auth = auth_nums.iter().any(|an| {
                        an.kind == bad_nf.kind
                            && (an.canonical_value - bad_nf.canonical_value).abs() < 1e-4
                    });
                    if !also_auth && output_contains_numeric_value(trimmed, &bad_nf) {
                        leaked = true;
                        break;
                    }
                }
            }
            if leaked {
                violations.push(format!(
                    "口述纠错前已作废的旧信息“{bad}”仍残留在结果中，应替换为新内容"
                ));
            }
        }
        for good in &sc.authoritative_tokens {
            let num_ok = extract_numerics(good)
                .into_iter()
                .all(|nf| output_contains_numeric_value(trimmed, &nf));
            let present = trimmed.contains(good.as_str()) || num_ok;
            if !present {
                violations.push(format!(
                    "口述纠错后的最终值“{good}”未被保留"
                ));
            }
        }
    }

    FactVerificationReport { violations }
}

/// Safe deterministic fallback when even repair retry still violates protected facts.
pub fn safe_fallback(raw_text: &str, facts: &ProtectedFacts, style: PunctuationStyle) -> String {
    let base = if !facts.effective_text.trim().is_empty() {
        facts.effective_text.trim()
    } else {
        raw_text.trim()
    };
    let sanitized = crate::domain::sanitize_asr_raw_output(base);
    let mut cleaned = crate::domain::deterministic_clean_dictation(&sanitized);
    if cleaned.is_empty() {
        cleaned = sanitized;
    }
    match style {
        PunctuationStyle::RawNoPunct => strip_all_punctuation(&cleaned),
        PunctuationStyle::CasualNoPeriod => crate::domain::strip_trailing_period(&cleaned),
        _ => cleaned,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_amounts_percentages_and_decimals_with_zh_arabic_equivalence() {
        let raw = "预算一共三千五百元，利率下降百分之十五，系数是3.14";
        let facts = extract_protected_facts(raw);
        assert_eq!(facts.numerics.len(), 3);

        // Converting Chinese numbers to standard Arabic formatting is allowed and passes
        let good_llm = "预算一共 3500 元，利率下降 15%，系数是 3.14。";
        assert!(verify_output(&facts, good_llm).is_ok());

        // Corrupting 3500 -> 350 or 15% -> 50% or 3.14 -> 3.1 MUST fail
        assert!(!verify_output(&facts, "预算一共 350 元，利率下降 15%，系数是 3.14。").is_ok());
        assert!(!verify_output(&facts, "预算一共 3500 元，利率下降 50%，系数是 3.14。").is_ok());
        assert!(!verify_output(&facts, "预算一共 3500 元，利率下降 15%，系数是 3.1。").is_ok());
    }

    #[test]
    fn protects_dates_times_and_quantities() {
        let raw = "5月12日下午3点半安排3台服务器压测，耗时不超过200ms";
        let facts = extract_protected_facts(raw);
        assert!(verify_output(&facts, "5月12日 15:30 安排 3 台服务器压测，耗时不超过 200ms。").is_ok());
        assert!(!verify_output(&facts, "5月13日下午3点半安排3台服务器压测，耗时不超过200ms。").is_ok());
        assert!(!verify_output(&facts, "5月12日下午3点半安排5台服务器压测，耗时不超过200ms。").is_ok());
    }

    #[test]
    fn prevents_negation_and_constraint_polarity_flips() {
        let raw = "千万不要删除 config.json，单次预算最多不超过500元，仅限测试环境";
        let facts = extract_protected_facts(raw);
        assert!(verify_output(
            &facts,
            "请勿/不要删除 config.json，单次预算不超过 500 元，仅限测试环境。"
        )
        .is_ok());

        // Dropping "不要" reverses polarity -> must fail!
        let flipped = verify_output(&facts, "删除 config.json，单次预算不超过 500 元，仅限测试环境。");
        assert!(!flipped.is_ok());

        // Dropping "仅限" weakens constraint -> must fail!
        let dropped_only = verify_output(&facts, "不要删除 config.json，单次预算不超过 500 元。");
        assert!(!dropped_only.is_ok());
    }

    #[test]
    fn protects_and_repairs_filenames_variables_and_identifiers() {
        let raw = "去 MainWorkbench.tsx 看看 draftCloudApi 和 src-tauri/src/lib.rs 里的 DEEPSEEK_KEY";
        let facts = extract_protected_facts(raw);
        assert!(facts.identifiers.contains(&"MainWorkbench.tsx".to_string()));
        assert!(facts.identifiers.contains(&"draftCloudApi".to_string()));
        assert!(facts.identifiers.contains(&"src-tauri/src/lib.rs".to_string()));
        assert!(facts.identifiers.contains(&"DEEPSEEK_KEY".to_string()));

        // Casing drift gets deterministically repaired
        let lower_drift = "去 mainworkbench.tsx 看看 draftcloudapi 和 src-tauri/src/lib.rs 里的 deepseek_key";
        let repaired = try_deterministic_identifier_repair(&facts, lower_drift);
        assert!(verify_output(&facts, &repaired).is_ok());

        // Dropped filename triggers failure
        assert!(!verify_output(&facts, "去首页看看配置").is_ok());
    }

    #[test]
    fn enforces_spoken_self_correction_retraction_and_replacement() {
        let raw = "我们定在周三，不对，改到下周五，预算三千五，说错了，应该是四千八";
        let facts = extract_protected_facts(raw);
        assert!(!facts.self_corrections.is_empty());

        let clean = "我们定在5月，算了，还是先看下周五四千八。";
        let _ = clean;

        let raw2 = "预算三千五百元，不对，应该是四千八百元";
        let facts2 = extract_protected_facts(raw2);
        assert!(verify_output(&facts2, "预算应该是 4800 元。").is_ok());
        // Keeping retracted value 3500 must fail
        assert!(!verify_output(&facts2, "预算 3500 元，应该是 4800 元。").is_ok());
        // Dropping new value must fail
        assert!(!verify_output(&facts2, "预算三千五百元。").is_ok());
    }

    #[test]
    fn a_not_a_question_does_not_false_trigger_negation() {
        let raw = "明天要不要一起吃饭";
        let facts = extract_protected_facts(raw);
        assert!(!facts.polarity_groups.contains(&PolarityGroup::Negation));
        assert!(verify_output(&facts, "明天一起吃饭吗？").is_ok());
    }

    #[test]
    fn ordinals_casual_correction_words_and_common_char_words_do_not_false_trigger() {
        // 第1点/第2点/第3点 formatted as 1./2./3. must not fail time checks
        let enum_raw = "第1点先备份数据，第2点重启服务，第3点验证日志";
        let enum_facts = extract_protected_facts(enum_raw);
        assert!(enum_facts.dates_times.is_empty());
        assert!(verify_output(
            &enum_facts,
            "1. 先备份数据。\n2. 重启服务。\n3. 验证日志。"
        )
        .is_ok());

        // Casual "不对" / "把...改成" in normal sentences must not truncate prefix text
        let casual_raw = "我觉得这个方案逻辑不对，我们先查一下";
        let casual_facts = extract_protected_facts(casual_raw);
        assert!(casual_facts.self_corrections.is_empty());
        assert_eq!(casual_facts.effective_text, casual_raw);

        let edit_req = "待会儿麻烦把登录按钮改成蓝色并发布";
        let edit_facts = extract_protected_facts(edit_req);
        assert!(edit_facts.self_corrections.is_empty());
        assert_eq!(edit_facts.effective_text, edit_req);

        // "非常"/"未来"/"特别"/"无论"/"一只" must not trigger negation/only polarity flags
        let benign = "非常感谢，未来可期，这个功能特别好用，无论如何明天买一只笔";
        let benign_facts = extract_protected_facts(benign);
        assert!(benign_facts.polarity_groups.is_empty());
    }

    #[test]
    fn verifies_arabic_spec_and_counter_normalization_equivalence() {
        let raw = "可在二B、四 B、九 B之间切换，红黄绿三种指示灯，输入六位密码，二阶段";
        let facts = extract_protected_facts(raw);
        assert!(
            verify_output(
                &facts,
                "可在2B、4B、9B之间切换，红黄绿3种指示灯，输入6位密码，2阶段"
            )
            .is_ok()
        );
        // Changing 4B to 8B must fail fact guard
        assert!(
            !verify_output(
                &facts,
                "可在2B、8B、9B之间切换，红黄绿3种指示灯，输入6位密码，2阶段"
            )
            .is_ok()
        );
    }

    #[test]
    fn excludes_leaked_asr_scaffold_tokens_from_protected_identifiers() {
        let raw = "language Chinese<asr_text>打开 MainWorkbench.tsx 看看";
        let facts = extract_protected_facts(raw);
        assert!(!facts.identifiers.iter().any(|id| id.eq_ignore_ascii_case("asr_text")));
        assert!(facts.identifiers.contains(&"MainWorkbench.tsx".to_string()));
        assert_eq!(
            safe_fallback("language Chinese<asr_text>先看下日志。", &ProtectedFacts::default(), PunctuationStyle::Smart),
            "先看下日志。"
        );
    }

    #[test]
    fn preserves_unchanged_facts_alongside_self_repair() {
        let raw = "明天安排150人处理800件，不对，改成180人";
        let facts = extract_protected_facts(raw);
        assert!(facts.effective_text.contains("180人"), "got {}", facts.effective_text);
        assert!(facts.effective_text.contains("800件"), "got {}", facts.effective_text);
        assert!(!facts.effective_text.contains("150人"), "got {}", facts.effective_text);
        assert!(verify_output(&facts, "明天安排180人处理800件。").is_ok());
        assert!(!verify_output(&facts, "明天安排180人。").is_ok());
        assert!(!verify_output(&facts, "明天安排150人处理800件。").is_ok());
    }
}
