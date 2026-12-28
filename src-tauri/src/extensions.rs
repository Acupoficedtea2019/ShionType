use crate::domain::WeatherSnapshot;
use chrono::{Datelike, Duration, Local};
use serde::Deserialize;
use std::time::Duration as StdDuration;

#[derive(Debug, Clone, PartialEq)]
enum CalcToken {
    Num(f64),
    Plus,
    Minus,
    Mul,
    Div,
    Percent,
    LParen,
    RParen,
}

fn format_calc_number(val: f64) -> String {
    let rounded = (val * 1_000_000.0).round() / 1_000_000.0;
    let fixed = if (rounded - rounded.round()).abs() < 1e-9 {
        format!("{:.0}", rounded.round())
    } else {
        let s = format!("{rounded:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    if fixed == "-0" {
        "0".to_string()
    } else {
        fixed
    }
}

fn chinese_digit(ch: char) -> Option<u64> {
    match ch {
        '零' | '〇' => Some(0),
        '一' | '壹' => Some(1),
        '二' | '两' | '贰' => Some(2),
        '三' | '叁' => Some(3),
        '四' | '肆' => Some(4),
        '五' | '伍' => Some(5),
        '六' | '陆' => Some(6),
        '七' | '柒' => Some(7),
        '八' | '捌' => Some(8),
        '九' | '玖' => Some(9),
        _ => None,
    }
}

fn parse_chinese_integer(s: &str) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    if s.chars().all(|c| chinese_digit(c).is_some()) && s.chars().count() > 1 {
        // Check if purely digit-by-digit e.g. "一二三" vs positional? Wait: only treat single chars or use positional when units exist.
        // If no unit characters exist in multi-char string like "一二", parse digit-by-digit.
        let mut acc: u64 = 0;
        for ch in s.chars() {
            acc = acc.checked_mul(10)?.checked_add(chinese_digit(ch)?)?;
        }
        return Some(acc as f64);
    }

    let mut total: u64 = 0;
    let mut section: u64 = 0;
    let mut current_digit: Option<u64> = None;

    for ch in s.chars() {
        if let Some(d) = chinese_digit(ch) {
            current_digit = Some(d);
            continue;
        }
        let unit = match ch {
            '十' | '拾' => Some(10_u64),
            '百' | '佰' => Some(100_u64),
            '千' | '仟' => Some(1000_u64),
            '万' => Some(10_000_u64),
            '亿' => Some(100_000_000_u64),
            _ => return None,
        };
        if let Some(u) = unit {
            if u >= 10_000 {
                if let Some(d) = current_digit.take() {
                    section = section.checked_add(d)?;
                }
                let base = if section == 0 { 1 } else { section };
                total = total.checked_add(base.checked_mul(u)?)?;
                section = 0;
            } else {
                let d = current_digit.take().unwrap_or(1);
                section = section.checked_add(d.checked_mul(u)?)?;
            }
        }
    }

    if let Some(d) = current_digit {
        section = section.checked_add(d)?;
    }

    Some((total.checked_add(section)?) as f64)
}

fn parse_operand_chunk(chunk: &str, preceded_by_binary_op: bool) -> Option<(String, CalcToken)> {
    let trimmed = chunk.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (is_negative, unsigned_raw) = if let Some(rest) = trimmed.strip_prefix('负') {
        (true, rest.trim())
    } else {
        (false, trimmed)
    };
    if unsigned_raw.is_empty() {
        return None;
    }

    let mut pct_prefix = false;
    let core = if let Some(rest) = unsigned_raw.strip_prefix("百分之") {
        pct_prefix = true;
        rest.trim()
    } else {
        unsigned_raw
    };

    if core.is_empty() {
        return None;
    }

    let wrap_neg = |piece: String, v: f64| -> (String, CalcToken) {
        if is_negative {
            let formatted = if preceded_by_binary_op {
                format!("(-{piece})")
            } else {
                format!("-{piece}")
            };
            (formatted, CalcToken::Num(-v))
        } else {
            (piece, CalcToken::Num(v))
        }
    };

    if let Ok(v) = core.parse::<f64>() {
        if v.is_finite() {
            let norm = if pct_prefix {
                format!("{core}%")
            } else {
                core.to_string()
            };
            return Some(wrap_neg(norm, v));
        }
    }

    // Handle mixed "0点8" or Chinese "三点五", "十", "二十一"
    let dotted = core.replace('点', ".");
    if let Ok(v) = dotted.parse::<f64>() {
        if v.is_finite() {
            let norm = if pct_prefix {
                format!("{dotted}%")
            } else {
                dotted
            };
            return Some(wrap_neg(norm, v));
        }
    }

    if let Some((int_part, frac_part)) = core.split_once('点') {
        let int_val = if int_part.is_empty() {
            0.0
        } else if let Ok(v) = int_part.parse::<u64>() {
            v as f64
        } else {
            parse_chinese_integer(int_part)?
        };
        let mut frac_digits = String::new();
        for ch in frac_part.chars() {
            if ch.is_ascii_digit() {
                frac_digits.push(ch);
            } else if let Some(d) = chinese_digit(ch) {
                frac_digits.push(char::from_digit(d as u32, 10)?);
            } else {
                return None;
            }
        }
        if frac_digits.is_empty() {
            return None;
        }
        let dec_str = format!("{}.{frac_digits}", int_val.round() as u64);
        let v: f64 = dec_str.parse().ok()?;
        let norm = if pct_prefix {
            format!("{dec_str}%")
        } else {
            dec_str
        };
        return Some(wrap_neg(norm, v));
    }

    let int_val = parse_chinese_integer(core)?;
    let num_str = format_calc_number(int_val);
    let norm = if pct_prefix {
        format!("{num_str}%")
    } else {
        num_str
    };
    Some(wrap_neg(norm, int_val))
}

fn is_calc_char(ch: char) -> bool {
    ch.is_ascii_digit()
        || matches!(
            ch,
            '.' | '+' | '-' | '*' | '/' | '(' | ')' | '%' | ' ' | '\t' | '×' | '÷' | '（' | '）'
        )
        || "加加上减减去乘乘以除除以括号点负百分之零〇一壹二两贰三叁四肆五伍六陆七柒八捌九玖十拾百佰千仟万亿"
            .contains(ch)
}

fn preprocess_operators(raw: &str) -> String {
    raw.replace(['，', ',', '。', '、', '\n', '\r'], " ")
        .replace('×', "*")
        .replace('÷', "/")
        .replace('（', "(")
        .replace('）', ")")
        .replace("左括号", "(")
        .replace("右括号", ")")
        .replace("加上", "+")
        .replace('加', "+")
        .replace("减去", "-")
        .replace('减', "-")
        .replace("乘以", "*")
        .replace('乘', "*")
        .replace("除以", "/")
        .replace('除', "/")
}

fn tokenize_math(expr: &str) -> Option<(String, Vec<CalcToken>)> {
    let pre = preprocess_operators(expr);
    let mut normalized = String::new();
    let mut tokens = Vec::new();
    let mut chunk = String::new();

    let flush_chunk = |chunk: &mut String,
                       norm: &mut String,
                       toks: &mut Vec<CalcToken>|
     -> Option<()> {
        let trimmed = chunk.trim();
        if trimmed.is_empty() {
            chunk.clear();
            return Some(());
        }
        let preceded_by_binary_op = matches!(
            toks.last(),
            Some(CalcToken::Plus | CalcToken::Minus | CalcToken::Mul | CalcToken::Div)
        );
        let had_pct_prefix = trimmed.starts_with("百分之") || trimmed.starts_with("负百分之");
        let (piece, tok) = parse_operand_chunk(trimmed, preceded_by_binary_op)?;
        norm.push_str(&piece);
        toks.push(tok);
        if had_pct_prefix {
            toks.push(CalcToken::Percent);
        }
        chunk.clear();
        Some(())
    };

    for ch in pre.chars() {
        match ch {
            '+' | '-' | '*' | '/' | '(' | ')' | '%' => {
                flush_chunk(&mut chunk, &mut normalized, &mut tokens)?;
                normalized.push(ch);
                tokens.push(match ch {
                    '+' => CalcToken::Plus,
                    '-' => CalcToken::Minus,
                    '*' => CalcToken::Mul,
                    '/' => CalcToken::Div,
                    '(' => CalcToken::LParen,
                    ')' => CalcToken::RParen,
                    '%' => CalcToken::Percent,
                    _ => unreachable!(),
                });
            }
            c if c.is_whitespace() => {
                if !chunk.is_empty() {
                    chunk.push(' ');
                }
            }
            c => chunk.push(c),
        }
    }
    flush_chunk(&mut chunk, &mut normalized, &mut tokens)?;

    if tokens.is_empty() {
        return None;
    }

    let has_op_or_pct = tokens.iter().any(|t| {
        matches!(
            t,
            CalcToken::Plus
                | CalcToken::Minus
                | CalcToken::Mul
                | CalcToken::Div
                | CalcToken::Percent
        )
    });
    if !has_op_or_pct {
        return None;
    }

    // Require at least 2 numbers or 1 number + % so stray "-=" doesn't evaluate.
    let num_count = tokens
        .iter()
        .filter(|t| matches!(t, CalcToken::Num(_)))
        .count();
    let has_pct = tokens.iter().any(|t| matches!(t, CalcToken::Percent));
    if num_count < 2 && !(num_count == 1 && has_pct) {
        return None;
    }

    Some((normalized, tokens))
}

struct Parser<'a> {
    tokens: &'a [CalcToken],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&CalcToken> {
        self.tokens.get(self.pos)
    }

    fn parse_expr(&mut self) -> Option<f64> {
        let mut lhs = self.parse_term()?;
        while let Some(tok) = self.peek() {
            match tok {
                CalcToken::Plus => {
                    self.pos += 1;
                    lhs += self.parse_term()?;
                }
                CalcToken::Minus => {
                    self.pos += 1;
                    lhs -= self.parse_term()?;
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut lhs = self.parse_factor()?;
        while let Some(tok) = self.peek() {
            match tok {
                CalcToken::Mul => {
                    self.pos += 1;
                    lhs *= self.parse_factor()?;
                }
                CalcToken::Div => {
                    self.pos += 1;
                    let rhs = self.parse_factor()?;
                    if rhs.abs() < 1e-12 {
                        return None;
                    }
                    lhs /= rhs;
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_factor(&mut self) -> Option<f64> {
        let mut sign = 1.0_f64;
        while let Some(tok) = self.peek() {
            match tok {
                CalcToken::Plus => self.pos += 1,
                CalcToken::Minus => {
                    sign = -sign;
                    self.pos += 1;
                }
                _ => break,
            }
        }

        let mut val = match self.peek().cloned()? {
            CalcToken::Num(n) => {
                self.pos += 1;
                n
            }
            CalcToken::LParen => {
                self.pos += 1;
                let inner = self.parse_expr()?;
                match self.peek() {
                    Some(CalcToken::RParen) => self.pos += 1,
                    _ => return None,
                }
                inner
            }
            _ => return None,
        };

        while matches!(self.peek(), Some(CalcToken::Percent)) {
            self.pos += 1;
            val /= 100.0;
        }

        Some(sign * val)
    }
}

pub fn try_evaluate_trailing_calc(text: &str) -> Option<String> {
    let trimmed = text
        .trim()
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '？' | '?' | '。' | '！' | '!'));

    let suffix_len = if trimmed.ends_with("等于多少") {
        "等于多少".len()
    } else if trimmed.ends_with("等于几") {
        "等于几".len()
    } else if trimmed.ends_with("等于") {
        "等于".len()
    } else if trimmed.ends_with('＝') {
        '＝'.len_utf8()
    } else if trimmed.ends_with('=') {
        1
    } else {
        return None;
    };

    let before_eq = trimmed[..trimmed.len() - suffix_len].trim_end();
    if before_eq.is_empty() {
        return None;
    }

    let chars: Vec<(usize, char)> = before_eq.char_indices().collect();
    let mut expr_start = before_eq.len();
    let mut pos = chars.len();
    while pos > 0 {
        let (idx, ch) = chars[pos - 1];
        if is_calc_char(ch) {
            expr_start = idx;
            pos -= 1;
        } else if matches!(ch, '，' | ',' | '。' | '、' | '\n' | '\r')
            && pos >= 2
            && is_calc_char(chars[pos - 2].1)
            && !chars[pos - 2].1.is_whitespace()
            && expr_start < before_eq.len()
            && before_eq[expr_start..]
                .trim_start()
                .chars()
                .next()
                .is_some_and(is_calc_char)
        {
            expr_start = idx;
            pos -= 1;
        } else {
            break;
        }
    }

    while expr_start < before_eq.len() {
        let ch = before_eq[expr_start..].chars().next().unwrap();
        if ch.is_whitespace() || matches!(ch, '，' | ',' | '。' | '、') {
            expr_start += ch.len_utf8();
        } else {
            break;
        }
    }

    let prefix = &before_eq[..expr_start];
    let expr_slice = before_eq[expr_start..].trim();
    if expr_slice.is_empty() {
        return None;
    }

    let (normalized_expr, tokens) = tokenize_math(expr_slice)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
    };
    let value = parser.parse_expr()?;
    if parser.pos != tokens.len() || !value.is_finite() {
        return None;
    }

    let formatted = format_calc_number(value);
    Some(format!("{prefix}{normalized_expr}={formatted}"))
}

fn chinese_weekday(now: chrono::DateTime<Local>) -> &'static str {
    match now.weekday() {
        chrono::Weekday::Mon => "星期一",
        chrono::Weekday::Tue => "星期二",
        chrono::Weekday::Wed => "星期三",
        chrono::Weekday::Thu => "星期四",
        chrono::Weekday::Fri => "星期五",
        chrono::Weekday::Sat => "星期六",
        chrono::Weekday::Sun => "星期日",
    }
}

pub fn expand_dynamic_variables(template: &str, weather: Option<&WeatherSnapshot>) -> String {
    let now = Local::now();
    let tomorrow = now + Duration::days(1);
    let yesterday = now - Duration::days(1);

    let weather_str = weather.map(|w| w.summary.as_str()).unwrap_or("");

    let mut out = template
        .replace("{{date}}", &now.format("%Y-%m-%d").to_string())
        .replace(
            "{{date_cn}}",
            &format!("{}年{}月{}日", now.year(), now.month(), now.day()),
        )
        .replace("{{time}}", &now.format("%H:%M").to_string())
        .replace("{{time_sec}}", &now.format("%H:%M:%S").to_string())
        .replace("{{datetime}}", &now.format("%Y-%m-%d %H:%M").to_string())
        .replace("{{weekday}}", chinese_weekday(now))
        .replace("{{tomorrow}}", &tomorrow.format("%Y-%m-%d").to_string())
        .replace(
            "{{tomorrow_cn}}",
            &format!(
                "{}年{}月{}日",
                tomorrow.year(),
                tomorrow.month(),
                tomorrow.day()
            ),
        )
        .replace("{{tomorrow_weekday}}", chinese_weekday(tomorrow))
        .replace("{{yesterday}}", &yesterday.format("%Y-%m-%d").to_string())
        .replace(
            "{{yesterday_cn}}",
            &format!(
                "{}年{}月{}日",
                yesterday.year(),
                yesterday.month(),
                yesterday.day()
            ),
        )
        .replace("{{yesterday_weekday}}", chinese_weekday(yesterday))
        .replace("{{weather}}", weather_str);

    if weather.is_none() {
        while out.contains("  ") {
            out = out.replace("  ", " ");
        }
        out = out.trim().to_string();
    }
    out
}

fn normalize_command_key(text: &str) -> String {
    let mut s: String = text
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !"，。！？、；：,.!?;:\"'“”‘’()（）【】《》…~～".contains(*c)
        })
        .flat_map(|c| c.to_lowercase())
        .collect();

    loop {
        if s.chars().count() <= 2 {
            break;
        }
        if let Some(first) = s.chars().next() {
            if "嗯啊呃额哦噢哎喂唔".contains(first) {
                s = s.chars().skip(1).collect();
                continue;
            }
        }
        if let Some(last) = s.chars().last() {
            if "啊呀呢吗嘛吧哇啦咯".contains(last) {
                let len = s.chars().count();
                s = s.chars().take(len - 1).collect();
                continue;
            }
        }
        break;
    }

    s
}

pub fn try_builtin_dynamic_command(
    text: &str,
    weather_enabled: bool,
    weather: Option<&WeatherSnapshot>,
) -> Option<(String, &'static str)> {
    let norm = normalize_command_key(text);
    let format_day_offset = |days: i64| -> String {
        let target = Local::now() + Duration::days(days);
        format!(
            "{}年{}月{}日（{}）",
            target.year(),
            target.month(),
            target.day(),
            chinese_weekday(target)
        )
    };

    match norm.as_str() {
        "今天日期"
        | "填入日期"
        | "插入日期"
        | "填入今天日期"
        | "今天几号"
        | "今天是几号"
        | "今天多少号"
        | "今天是几月几号"
        | "今天几月几号" => Some((format_day_offset(0), "动态日期")),
        "昨天日期"
        | "插入昨天日期"
        | "昨天几号"
        | "昨天是几号"
        | "昨天多少号"
        | "昨天是几月几号"
        | "昨天几月几号" => Some((format_day_offset(-1), "动态日期")),
        "明天日期"
        | "插入明天日期"
        | "明天几号"
        | "明天是几号"
        | "明天多少号"
        | "明天是几月几号"
        | "明天几月几号" => Some((format_day_offset(1), "动态日期")),
        "前天日期" | "前天几号" | "前天是几号" | "前天多少号" => {
            Some((format_day_offset(-2), "动态日期"))
        }
        "后天日期" | "后天几号" | "后天是几号" | "后天多少号" => {
            Some((format_day_offset(2), "动态日期"))
        }
        "今天星期几" | "今天是星期几" | "今天周几" | "今天是周几" | "今天礼拜几" | "今天是礼拜几" => {
            Some((chinese_weekday(Local::now()).to_string(), "动态星期"))
        }
        "昨天星期几" | "昨天是星期几" | "昨天周几" | "昨天是周几" | "昨天礼拜几" | "昨天是礼拜几" => {
            Some((
                chinese_weekday(Local::now() - Duration::days(1)).to_string(),
                "动态星期",
            ))
        }
        "明天星期几" | "明天是星期几" | "明天周几" | "明天是周几" | "明天礼拜几" | "明天是礼拜几" => {
            Some((
                chinese_weekday(Local::now() + Duration::days(1)).to_string(),
                "动态星期",
            ))
        }
        "现在时间"
        | "现在时间是"
        | "现在的时间"
        | "现在的时间是"
        | "当前时间"
        | "当前时间是"
        | "当前的时间"
        | "当前的时间是"
        | "插入时间"
        | "填入时间"
        | "现在几点"
        | "现在几点了"
        | "现在是几点"
        | "现在几点钟"
        | "现在是几点钟" => {
            Some((expand_dynamic_variables("{{time}}", weather), "动态时间"))
        }
        "插入天气" | "当前天气" | "填入天气" => {
            if !weather_enabled {
                return None;
            }
            weather.map(|w| (w.summary.clone(), "天气缓存"))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceTransformKind {
    Translate { target_lang: &'static str },
    Bidirectional { pair: crate::domain::BidirectionalTranslatePair },
    FormalEmail,
    FormalNotice,
    StrictRigorous { stern: bool },
    BulletList,
    Colloquial,
    NaturalPolish,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceTransformCommand {
    pub kind: VoiceTransformKind,
    pub payload: String,
    pub label: String,
}

fn trim_payload_edges(raw: &str) -> String {
    let mut s = raw
        .trim()
        .trim_end_matches(|c: char| {
            matches!(
                c,
                '。' | '！' | '？' | '；' | '，' | '、' | '：' | '.' | '!' | '?' | ';' | ',' | ':' | ' ' | '\t' | '\n' | '\r'
            )
        })
        .trim()
        .to_string();

    for conn in ["此外", "另外", "顺便", "同时", "然后"] {
        if let Some(prefix) = s.strip_suffix(conn) {
            let trimmed_prefix = prefix.trim_end();
            if !trimmed_prefix.is_empty()
                && trimmed_prefix
                    .chars()
                    .last()
                    .is_some_and(|c| matches!(c, '。' | '！' | '？' | '；' | '，' | '.' | '!' | '?' | ';' | ','))
            {
                s = trimmed_prefix
                    .trim_end_matches(|c: char| {
                        matches!(c, '。' | '！' | '？' | '；' | '，' | '.' | '!' | '?' | ';' | ',' | ' ')
                    })
                    .to_string();
                break;
            }
        }
    }
    s
}

fn has_meaningful_payload(s: &str) -> bool {
    s.chars()
        .filter(|c| c.is_alphanumeric() || ('\u{4E00}'..='\u{9FFF}').contains(c))
        .count()
        >= 2
}

fn detect_target_language(tail: &str) -> Option<&'static str> {
    let mut cleaned = tail
        .trim()
        .trim_end_matches(|c: char| {
            matches!(c, '。' | '！' | '？' | '.' | '!' | '?' | '，' | ',' | ' ')
        })
        .to_string();

    loop {
        let mut changed = false;
        for polite in ["谢谢", "吧", "啊", "呀", "呢", "一下", "表达", "版本", "格式", "文本", "口气", "语气", "风格"] {
            if let Some(rest) = cleaned.strip_suffix(polite) {
                let r = rest.trim_end();
                if r.chars().count() >= 2 {
                    cleaned = r.to_string();
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }

    let lower = cleaned.to_ascii_lowercase();
    let lang_pairs: &[(&[&str], &str)] = &[
        (&["英文", "英语", "english"], "英文"),
        (&["简体中文", "中文", "汉语", "普通话", "chinese"], "简体中文"),
        (&["繁体中文", "繁体"], "繁体中文"),
        (&["日文", "日语", "japanese"], "日语"),
        (&["韩文", "韩语", "korean"], "韩语"),
        (&["法文", "法语", "french"], "法语"),
        (&["德文", "德语", "german"], "德语"),
        (&["波兰文", "波兰语", "polish"], "波兰语"),
        (&["西班牙语", "西语", "spanish"], "西班牙语"),
    ];
    for (keys, canonical) in lang_pairs {
        if keys.iter().any(|k| cleaned.ends_with(k) || lower.ends_with(k)) {
            return Some(*canonical);
        }
    }
    None
}

fn is_continuation_tail(tail: &str) -> bool {
    let t = tail.trim();
    ["使其", "让其", "让它", "使之", "做到", "并且", "而且"]
        .iter()
        .any(|p| t.starts_with(p))
}

fn classify_transform_tail(tail: &str) -> Option<(VoiceTransformKind, String)> {
    let clean = tail
        .trim()
        .trim_matches(|c: char| {
            matches!(
                c,
                '。' | '！' | '？' | '；' | '，' | '：' | '.' | '!' | '?' | ';' | ',' | ':' | ' ' | '\t'
            )
        });
    if clean.is_empty() || clean.chars().count() > 42 {
        return None;
    }

    // Anti-misfire: ignore meta-questions / discussions / statements of intent rather than commands.
    if ["怎么", "如何", "为什么", "为何", "啥叫", "什么是", "是不是", "难不难"]
        .iter()
        .any(|q| clean.contains(q))
        || ["我想", "我打算", "我准备", "他说", "他们说", "讨论"]
            .iter()
            .any(|p| clean.starts_with(p))
    {
        return None;
    }

    let lower = clean.to_ascii_lowercase();

    // 1. Language translation command (highest specificity).
    let has_translate_verb = [
        "翻译成", "翻译为", "翻成", "译成", "译为", "转换成", "转换为", "转成", "转为", "改成", "改为",
    ]
    .iter()
    .any(|v| clean.contains(v))
        || lower.contains("translate to");
    if has_translate_verb {
        if let Some(target_lang) = detect_target_language(clean) {
            return Some((
                VoiceTransformKind::Translate { target_lang },
                format!("翻译为{target_lang}"),
            ));
        }
    }

    let has_rewrite_cue = [
        "改成", "改为", "转成", "转为", "转换成", "转换为", "整理成", "写成", "润色", "优化语气",
        "优化表达", "帮我改", "帮我写", "帮我转", "帮我整理", "请改", "请写", "请转", "语气",
        "口气", "风格", "使其更加", "使其更", "做成",
    ]
    .iter()
    .any(|c| clean.contains(c));

    // 2. Formal email tone.
    if (clean.contains("邮件") || clean.contains("电邮") || lower.contains("email"))
        && has_rewrite_cue
    {
        return Some((VoiceTransformKind::FormalEmail, "正式邮件语气".to_string()));
    }

    // 3. Formal notice / announcement tone.
    if (clean.contains("公告") || clean.contains("通告") || clean.contains("正式通知"))
        && has_rewrite_cue
    {
        return Some((VoiceTransformKind::FormalNotice, "正式公告语气".to_string()));
    }

    // 4. Rigorous / stern tone polish.
    let stern = clean.contains("严厉") || clean.contains("强硬");
    let rigorous = clean.contains("严谨") || clean.contains("严肃");
    if (stern || rigorous) && has_rewrite_cue {
        let label = if stern {
            "严谨严厉语气".to_string()
        } else {
            "严谨正式语气".to_string()
        };
        return Some((VoiceTransformKind::StrictRigorous { stern }, label));
    }

    // 5. Structured bullet list.
    if (clean.contains("要点清单")
        || clean.contains("要点")
        || clean.contains("清单")
        || clean.contains("分点")
        || clean.contains("分条")
        || clean.contains("条理分明")
        || clean.contains("待办列表")
        || lower.contains("bullet"))
        && [
            "整理成",
            "整理为",
            "列成",
            "列出",
            "转成",
            "转为",
            "改成",
            "改为",
            "总结成",
            "拆成",
            "做成",
            "帮我列",
            "帮我整理",
        ]
        .iter()
        .any(|c| clean.contains(c))
    {
        return Some((VoiceTransformKind::BulletList, "要点清单整理".to_string()));
    }

    // 6. Colloquial / casual tone.
    if (clean.contains("口语化")
        || clean.contains("口语")
        || clean.contains("大白话")
        || clean.contains("接地气")
        || clean.contains("通俗")
        || clean.contains("聊天语气"))
        && has_rewrite_cue
    {
        return Some((VoiceTransformKind::Colloquial, "口语化表达".to_string()));
    }

    // 7. General natural tone polish command.
    if ["润色", "优化语气", "优化表达", "更自然", "更流畅", "更得体"]
        .iter()
        .any(|c| clean.contains(c))
        && has_rewrite_cue
    {
        return Some((VoiceTransformKind::NaturalPolish, "自然润色优化".to_string()));
    }

    None
}

fn find_unpunctuated_command_split(segment: &str) -> Option<(usize, VoiceTransformKind, String)> {
    const OPENERS: &[&str] = &[
        "请将此句",
        "将此句",
        "请将这句话",
        "将这句话",
        "请把这句话",
        "把这句话",
        "请把这段话",
        "把这段话",
        "把这句",
        "把上面",
        "把刚才",
        "请帮我改成",
        "帮我改成",
        "帮我改为",
        "帮我润色",
        "帮我整理成",
        "帮我翻译成",
        "帮我转换成",
        "请帮我",
        "帮我",
        "整理成条理分明的",
        "整理成要点清单",
        "整理成要点",
        "整理成清单",
        "转换成更加",
        "改成更加",
        "改成更正式的",
        "润色、优化",
        "润色优化",
        "翻译成",
        "翻译为",
        "翻成",
        "译成",
        "转换成",
        "转换为",
        "转成",
        "转为",
    ];

    let mut best: Option<(usize, VoiceTransformKind, String)> = None;
    for opener in OPENERS {
        for (idx, _) in segment.match_indices(opener) {
            let tail = &segment[idx..];
            if tail.chars().count() > 42 {
                continue;
            }
            if let Some((kind, label)) = classify_transform_tail(tail) {
                if best.as_ref().is_none_or(|(b_idx, _, _)| idx < *b_idx) {
                    best = Some((idx, kind, label));
                }
            }
        }
    }
    best
}

pub fn try_parse_voice_transform_command(text: &str) -> Option<VoiceTransformCommand> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let stripped = trimmed
        .trim_end_matches(|c: char| {
            matches!(c, '。' | '！' | '？' | '；' | '，' | '.' | '!' | '?' | ';' | ',' | ' ')
        })
        .trim();
    if stripped.is_empty() {
        return None;
    }

    let delimiters: Vec<usize> = stripped
        .char_indices()
        .filter_map(|(i, c)| {
            if matches!(
                c,
                '。' | '！' | '？' | '；' | '，' | '\n' | '.' | '!' | '?' | ';' | ',' | '：' | ':'
            ) {
                Some(i + c.len_utf8())
            } else {
                None
            }
        })
        .collect();

    // 1. Check trailing delimited clause (and extend 1 delimiter back if trailing clause is a continuation like "使其更加自然、严谨且严厉").
    if let Some(&last_pos) = delimiters.last() {
        let last_tail = stripped[last_pos..].trim();
        if is_continuation_tail(last_tail) && delimiters.len() >= 2 {
            let prev_pos = delimiters[delimiters.len() - 2];
            let compound_tail = stripped[prev_pos..].trim();
            if let Some((kind, label)) = classify_transform_tail(compound_tail) {
                let payload = trim_payload_edges(&stripped[..prev_pos]);
                if has_meaningful_payload(&payload) {
                    return Some(VoiceTransformCommand {
                        kind,
                        payload,
                        label,
                    });
                }
            }
        }

        if let Some((kind, label)) = classify_transform_tail(last_tail) {
            let mut split_at = last_pos;
            if let Some((rel_idx, _, _)) = find_unpunctuated_command_split(last_tail) {
                if rel_idx > 0 {
                    let prefix_inside_clause = trim_payload_edges(&last_tail[..rel_idx]);
                    if has_meaningful_payload(&prefix_inside_clause) {
                        let tail_offset = stripped[last_pos..].as_ptr() as usize
                            - stripped.as_ptr() as usize;
                        split_at = tail_offset + rel_idx;
                    }
                }
            }
            let payload = trim_payload_edges(&stripped[..split_at]);
            if has_meaningful_payload(&payload) {
                return Some(VoiceTransformCommand {
                    kind,
                    payload,
                    label,
                });
            }
        } else if let Some((rel_idx, kind, label)) = find_unpunctuated_command_split(last_tail) {
            let tail_offset =
                stripped[last_pos..].as_ptr() as usize - stripped.as_ptr() as usize;
            let split_at = tail_offset + rel_idx;
            let payload = trim_payload_edges(&stripped[..split_at]);
            if has_meaningful_payload(&payload) {
                return Some(VoiceTransformCommand {
                    kind,
                    payload,
                    label,
                });
            }
        }
    }

    // 2. Fallback: unpunctuated trailing command inside the full string (or single-clause ASR output).
    if let Some((split_idx, kind, label)) = find_unpunctuated_command_split(stripped) {
        let payload = trim_payload_edges(&stripped[..split_idx]);
        if has_meaningful_payload(&payload) {
            return Some(VoiceTransformCommand {
                kind,
                payload,
                label,
            });
        }
    }

    // 3. Leading command separated by colon or short comma prefix (e.g. "翻译成英文：明天三点开会").
    for sep in ['：', ':'] {
        if let Some((head, body)) = stripped.split_once(sep) {
            if let Some((kind, label)) = classify_transform_tail(head) {
                let payload = trim_payload_edges(body);
                if has_meaningful_payload(&payload) {
                    return Some(VoiceTransformCommand {
                        kind,
                        payload,
                        label,
                    });
                }
            }
        }
    }
    for sep in ['，', ','] {
        if let Some((head, body)) = stripped.split_once(sep) {
            let refers_backward = ["这句话", "此句", "这段话", "这句", "上面", "刚才"]
                .iter()
                .any(|w| head.contains(w));
            if !refers_backward && head.chars().count() <= 22 {
                if let Some((kind, label)) = classify_transform_tail(head) {
                    let payload = trim_payload_edges(body);
                    if has_meaningful_payload(&payload) {
                        return Some(VoiceTransformCommand {
                            kind,
                            payload,
                            label,
                        });
                    }
                }
            }
        }
    }

    None
}

#[derive(Deserialize)]
struct IpWhoResp {
    success: Option<bool>,
    city: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
}

#[derive(Deserialize)]
struct GeocodeResp {
    results: Option<Vec<GeocodeItem>>,
}

#[derive(Deserialize)]
struct GeocodeItem {
    name: String,
    latitude: f64,
    longitude: f64,
}

#[derive(Deserialize)]
struct ForecastResp {
    current: Option<CurrentWeather>,
}

#[derive(Deserialize)]
struct CurrentWeather {
    temperature_2m: f64,
    weather_code: i32,
}

fn wmo_code_to_zh(code: i32) -> &'static str {
    match code {
        0 => "晴",
        1 | 2 => "多云",
        3 => "阴",
        45 | 48 => "雾",
        51 | 53 | 55 | 56 | 57 => "毛毛雨",
        61 | 63 | 65 | 66 | 67 => "雨",
        71 | 73 | 75 | 77 => "雪",
        80 | 81 | 82 => "阵雨",
        85 | 86 => "阵雪",
        95 | 96 | 99 => "雷阵雨",
        _ => "多云",
    }
}

pub async fn fetch_weather_once(city: &str) -> Result<WeatherSnapshot, String> {
    let client = reqwest::Client::builder()
        .timeout(StdDuration::from_secs(3))
        .build()
        .map_err(|e| format!("weather http client error: {e}"))?;

    let trimmed_city = city.trim();
    let (resolved_city, lat, lon) = if !trimmed_city.is_empty() {
        let geo: GeocodeResp = client
            .get("https://geocoding-api.open-meteo.com/v1/search")
            .query(&[
                ("name", trimmed_city),
                ("count", "1"),
                ("language", "zh"),
                ("format", "json"),
            ])
            .send()
            .await
            .map_err(|e| format!("城市定位请求失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("城市定位解析失败: {e}"))?;

        let item = geo
            .results
            .and_then(|mut list| if list.is_empty() { None } else { Some(list.remove(0)) })
            .ok_or_else(|| format!("未找到城市：{trimmed_city}"))?;
        (item.name, item.latitude, item.longitude)
    } else {
        let ip_info: IpWhoResp = client
            .get("https://ipwho.is/")
            .query(&[("fields", "city,latitude,longitude,success")])
            .send()
            .await
            .map_err(|e| format!("IP 自动定位失败: {e}"))?
            .json()
            .await
            .map_err(|e| format!("IP 定位解析失败: {e}"))?;

        if ip_info.success == Some(false) {
            return Err("IP 自动定位不可用".to_string());
        }
        let c = ip_info.city.unwrap_or_else(|| "本地".to_string());
        let lt = ip_info.latitude.ok_or_else(|| "缺少纬度信息".to_string())?;
        let ln = ip_info.longitude.ok_or_else(|| "缺少经度信息".to_string())?;
        (c, lt, ln)
    };

    let lat_str = format!("{lat:.4}");
    let lon_str = format!("{lon:.4}");
    let forecast: ForecastResp = client
        .get("https://api.open-meteo.com/v1/forecast")
        .query(&[
            ("latitude", lat_str.as_str()),
            ("longitude", lon_str.as_str()),
            ("current", "temperature_2m,weather_code"),
            ("timezone", "auto"),
        ])
        .send()
        .await
        .map_err(|e| format!("天气请求失败: {e}"))?
        .json()
        .await
        .map_err(|e| format!("天气解析失败: {e}"))?;

    let current = forecast
        .current
        .ok_or_else(|| "未返回实时天气数据".to_string())?;
    let desc = wmo_code_to_zh(current.weather_code);
    let summary = format!("{resolved_city} {desc} {:.0}°C", current.temperature_2m);
    let updated_at_text = Local::now().format("%H:%M").to_string();

    Ok(WeatherSnapshot {
        city: resolved_city,
        summary,
        updated_at_text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculator_evaluates_ascii_and_chinese_expressions() {
        assert_eq!(try_evaluate_trailing_calc("10+21=").as_deref(), Some("10+21=31"));
        assert_eq!(
            try_evaluate_trailing_calc("10加21等于").as_deref(),
            Some("10+21=31")
        );
        assert_eq!(
            try_evaluate_trailing_calc("十加二十一等于").as_deref(),
            Some("10+21=31")
        );
        assert_eq!(
            try_evaluate_trailing_calc("总价 1250乘以0.8等于多少？").as_deref(),
            Some("总价 1250*0.8=1000")
        );
        assert_eq!(
            try_evaluate_trailing_calc("(10+20)*3=").as_deref(),
            Some("(10+20)*3=90")
        );
        assert_eq!(
            try_evaluate_trailing_calc("200*15%=").as_deref(),
            Some("200*15%=30")
        );
        assert_eq!(
            try_evaluate_trailing_calc("200乘以百分之十五等于").as_deref(),
            Some("200*15%=30")
        );
        assert_eq!(
            try_evaluate_trailing_calc("0.1+0.2=").as_deref(),
            Some("0.1+0.2=0.3")
        );
    }

    #[test]
    fn calculator_ignores_non_calc_and_invalid_expressions() {
        assert_eq!(try_evaluate_trailing_calc("10/0="), None);
        assert_eq!(try_evaluate_trailing_calc("10+21这个方案不错"), None);
        assert_eq!(try_evaluate_trailing_calc("10="), None);
        assert_eq!(try_evaluate_trailing_calc("版本=2"), None);
    }

    #[test]
    fn dynamic_variables_expand_offline_and_weather_safely() {
        let now = Local::now();
        let expected_date = now.format("%Y-%m-%d").to_string();
        let expected_date_cn = format!("{}年{}月{}日", now.year(), now.month(), now.day());
        let expected_tomorrow = (now + Duration::days(1)).format("%Y-%m-%d").to_string();

        let snap = WeatherSnapshot {
            city: "上海".to_string(),
            summary: "上海 晴 14°C".to_string(),
            updated_at_text: "21:55".to_string(),
        };

        let with_weather = expand_dynamic_variables(
            "【日报 {{date}} {{weekday}}】{{weather}} ({{tomorrow}})",
            Some(&snap),
        );
        assert!(with_weather.contains(&expected_date));
        assert!(with_weather.contains("星期"));
        assert!(with_weather.contains("上海 晴 14°C"));
        assert!(with_weather.contains(&expected_tomorrow));

        let no_weather = expand_dynamic_variables("今日 {{date_cn}} {{weather}}", None);
        assert_eq!(no_weather, format!("今日 {expected_date_cn}"));
    }

    #[test]
    fn builtin_commands_avoid_conversational_misfires() {
        let today = Local::now();
        let expected_today = format!("{}年{}月{}日", today.year(), today.month(), today.day());
        let yesterday = today - Duration::days(1);
        let expected_yesterday = format!(
            "{}年{}月{}日",
            yesterday.year(),
            yesterday.month(),
            yesterday.day()
        );
        let tomorrow = today + Duration::days(1);
        let expected_tomorrow_weekday = chinese_weekday(tomorrow);

        assert!(try_builtin_dynamic_command("今天日期", false, None)
            .unwrap()
            .0
            .starts_with(&expected_today));
        assert!(try_builtin_dynamic_command("今天是几号？", false, None)
            .unwrap()
            .0
            .starts_with(&expected_today));
        assert!(try_builtin_dynamic_command("昨天是几号？", false, None)
            .unwrap()
            .0
            .starts_with(&expected_yesterday));
        assert!(try_builtin_dynamic_command("前天几号", false, None).is_some());
        assert!(try_builtin_dynamic_command("后天几号", false, None).is_some());
        assert_eq!(
            try_builtin_dynamic_command("今天星期几", false, None),
            Some((chinese_weekday(today).to_string(), "动态星期"))
        );
        assert_eq!(
            try_builtin_dynamic_command("今天星期几啊？", false, None),
            Some((chinese_weekday(today).to_string(), "动态星期"))
        );
        assert!(try_builtin_dynamic_command("嗯昨天几号", false, None)
            .unwrap()
            .0
            .starts_with(&expected_yesterday));
        assert_eq!(
            try_builtin_dynamic_command("明天周几？", false, None),
            Some((expected_tomorrow_weekday.to_string(), "动态星期"))
        );
        assert!(try_builtin_dynamic_command("现在时间。", false, None).is_some());
        assert!(try_builtin_dynamic_command("现在的时间是。", false, None).is_some());
        assert!(try_builtin_dynamic_command("当前的时间", false, None).is_some());
        assert!(try_builtin_dynamic_command("现在几点？", false, None).is_some());
        assert_eq!(
            try_evaluate_trailing_calc("37加64加59减四减二。加负一等于多少？"),
            Some("37+64+59-4-2+(-1)=153".to_string())
        );
        assert_eq!(
            try_evaluate_trailing_calc("十加负三等于几？"),
            Some("10+(-3)=7".to_string())
        );
        assert_eq!(
            try_evaluate_trailing_calc("今天很开心。一加一等于几？"),
            Some("今天很开心。1+1=2".to_string())
        );
        assert!(try_builtin_dynamic_command("今天天气怎么样？", true, None).is_none());

        let snap = WeatherSnapshot {
            city: "北京".to_string(),
            summary: "北京 多云 8°C".to_string(),
            updated_at_text: "21:55".to_string(),
        };
        assert_eq!(
            try_builtin_dynamic_command("插入天气", true, Some(&snap)),
            Some(("北京 多云 8°C".to_string(), "天气缓存"))
        );
        assert_eq!(try_builtin_dynamic_command("插入天气", false, Some(&snap)), None);
    }

    #[test]
    fn voice_transform_command_parses_all_scenarios_and_guards_against_misfires() {
        let c1 = try_parse_voice_transform_command("明天下午三点开会同步进度，把这句话转换成英文。")
            .expect("translate trailing");
        assert_eq!(
            c1.kind,
            VoiceTransformKind::Translate { target_lang: "英文" }
        );
        assert_eq!(c1.payload, "明天下午三点开会同步进度");

        let c2 = try_parse_voice_transform_command("我明天对接一下客户，帮我改成更正式的邮件语气")
            .expect("formal email");
        assert_eq!(c2.kind, VoiceTransformKind::FormalEmail);
        assert_eq!(c2.payload, "我明天对接一下客户");

        let c3 = try_parse_voice_transform_command("下周一严格执行考勤制度，改成更正式的公告口气。")
            .expect("formal notice");
        assert_eq!(c3.kind, VoiceTransformKind::FormalNotice);
        assert_eq!(c3.payload, "下周一严格执行考勤制度");

        let c4 = try_parse_voice_transform_command(
            "这个问题上周就说要修掉到现在还没上线，润色、优化语气，使其更加自然、严谨且严厉。",
        )
        .expect("strict stern polish");
        assert_eq!(c4.kind, VoiceTransformKind::StrictRigorous { stern: true });
        assert_eq!(c4.payload, "这个问题上周就说要修掉到现在还没上线");

        let c5 = try_parse_voice_transform_command(
            "第一核对库存，第二安排打包，第三联系物流，此外，整理成条理分明的要点清单。",
        )
        .expect("bullet list");
        assert_eq!(c5.kind, VoiceTransformKind::BulletList);
        assert_eq!(c5.payload, "第一核对库存，第二安排打包，第三联系物流");

        let c6 = try_parse_voice_transform_command(
            "请各位同事务必于今日下班前提交审批请将此句转换为英文",
        )
        .expect("unpunctuated translate");
        assert_eq!(
            c6.kind,
            VoiceTransformKind::Translate { target_lang: "英文" }
        );
        assert_eq!(c6.payload, "请各位同事务必于今日下班前提交审批");

        let c7 = try_parse_voice_transform_command("关于上述情况我司予以拒绝，把这句话转换成更加口语化的表达。")
            .expect("colloquial");
        assert_eq!(c7.kind, VoiceTransformKind::Colloquial);
        assert_eq!(c7.payload, "关于上述情况我司予以拒绝");

        let c8 = try_parse_voice_transform_command("翻译成日语：明天见").expect("leading colon");
        assert_eq!(
            c8.kind,
            VoiceTransformKind::Translate { target_lang: "日语" }
        );
        assert_eq!(c8.payload, "明天见");

        // Anti-misfire checks
        assert_eq!(try_parse_voice_transform_command("把这句话转换成英文"), None);
        assert_eq!(
            try_parse_voice_transform_command("把这句话转换成英文是不是很难？"),
            None
        );
        assert_eq!(
            try_parse_voice_transform_command("我想把这句话转换成英文，但是还没想好怎么说"),
            None
        );
        assert_eq!(
            try_parse_voice_transform_command("怎么才能写出更正式的邮件语气"),
            None
        );
    }
}
