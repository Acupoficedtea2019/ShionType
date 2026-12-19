use serde::{Deserialize, Serialize};
use shion_type_lib::domain::{self, count_content_units, is_dictation_output_truncated};
use shion_type_lib::fact_guard::extract_protected_facts;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffOp {
    pub op: String, // "eq" | "sub" | "del" | "ins"
    pub r#ref: String,
    pub hyp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlignmentMetrics {
    pub ref_tokens: usize,
    pub hyp_tokens: usize,
    pub substitutions: usize,
    pub deletions: usize,
    pub insertions: usize,
    pub mer: f64,
    pub accuracy: f64,
    pub diff_ops: Vec<DiffOp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tier1Metrics {
    pub alignment: AlignmentMetrics,
    pub tail_recall: f64,
    pub tag_leak_count: usize,
    pub tag_leak_examples: Vec<String>,
    pub repetition_loop_detected: bool,
    pub elapsed_ms: u64,
    pub rtf: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tier2Metrics {
    pub enabled: bool,
    pub alignment: Option<AlignmentMetrics>,
    pub filler_before: usize,
    pub filler_after: usize,
    pub filler_removal_rate: Option<f64>,
    pub fact_total: usize,
    pub fact_preserved: usize,
    pub fact_retention_rate: f64,
    pub truncation_guard_passed: bool,
    pub elapsed_ms: u64,
    pub model_used: String,
    pub local_fallback_used: bool,
    pub composite_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SampleScore {
    pub tier1: Tier1Metrics,
    pub tier2: Tier2Metrics,
}

fn trad_to_simp(ch: char) -> char {
    match ch {
        '說' => '说',
        '話' => '话',
        '開' => '开',
        '關' => '关',
        '會' => '会',
        '議' => '议',
        '認' => '认',
        '識' => '识',
        '這' => '这',
        '個' => '个',
        '們' => '们',
        '為' => '为',
        '與' => '与',
        '產' => '产',
        '體' => '体',
        '學' => '学',
        '國' => '国',
        '電' => '电',
        '腦' => '脑',
        '網' => '网',
        '機' => '机',
        '時' => '时',
        '間' => '间',
        '動' => '动',
        '經' => '经',
        '過' => '过',
        '進' => '进',
        '發' => '发',
        '現' => '现',
        '實' => '实',
        '對' => '对',
        '請' => '请',
        '讓' => '让',
        '從' => '从',
        '問' => '问',
        '題' => '题',
        '點' => '点',
        '結' => '结',
        '論' => '论',
        '應' => '应',
        '該' => '该',
        '還' => '还',
        '沒' => '没',
        '無' => '无',
        '業' => '业',
        '務' => '务',
        '區' => '区',
        '條' => '条',
        '線' => '线',
        '計' => '计',
        '劃' => '划',
        '轉' => '转',
        '換' => '换',
        '專' => '专',
        '將' => '将',
        '裡' => '里',
        '後' => '后',
        '麼' => '么',
        '兩' => '两',
        '來' => '来',
        '到' => '到',
        '見' => '见',
        '看' => '看',
        '覺' => '觉',
        '得' => '得',
        '變' => '变',
        '化' => '化',
        '樣' => '样',
        '種' => '种',
        '類' => '类',
        '場' => '场',
        '景' => '景',
        '記' => '记',
        '錄' => '录',
        '內' => '内',
        '容' => '容',
        '寫' => '写',
        '讀' => '读',
        '聽' => '听',
        '講' => '讲',
        '語' => '语',
        '調' => '调',
        '整' => '整',
        '優' => '优',
        '準' => '准',
        '確' => '确',
        '率' => '率',
        '數' => '数',
        '據' => '据',
        '資' => '资',
        '訊' => '讯',
        '系' => '系',
        '統' => '统',
        '軟' => '软',
        '硬' => '硬',
        '件' => '件',
        '圖' => '图',
        '表' => '表',
        '示' => '示',
        '組' => '组',
        '織' => '织',
        '員' => '员',
        '工' => '工',
        '作' => '作',
        '處' => '处',
        '理' => '理',
        '報' => '报',
        '告' => '告',
        '總' => '总',
        '單' => '单',
        '雙' => '双',
        '複' => '复',
        '雜' => '杂',
        '簡' => '简',
        '難' => '难',
        '易' => '易',
        '長' => '长',
        '短' => '短',
        '高' => '高',
        '低' => '低',
        '新' => '新',
        '舊' => '旧',
        '買' => '买',
        '賣' => '卖',
        '錢' => '钱',
        '價' => '价',
        '值' => '值',
        '萬' => '万',
        '億' => '亿',
        '歲' => '岁',
        '號' => '号',
        '東' => '东',
        '西' => '西',
        '南' => '南',
        '北' => '北',
        '邊' => '边',
        '當' => '当',
        '然' => '然',
        '雖' => '虽',
        '但' => '但',
        '因' => '因',
        '所' => '所',
        '以' => '以',
        '如' => '如',
        '果' => '果',
        '給' => '给',
        '幫' => '帮',
        '助' => '助',
        '極' => '极',
        '飛' => '飞',
        '車' => '车',
        '門' => '门',
        '樓' => '楼',
        '房' => '房',
        '醫' => '医',
        '院' => '院',
        '銀' => '银',
        '行' => '行',
        '股' => '股',
        '跌' => '跌',
        '漲' => '涨',
        '斷' => '断',
        '續' => '续',
        '連' => '连',
        '壞' => '坏',
        '錯' => '错',
        '誤' => '误',
        '選' => '选',
        '擇' => '择',
        '決' => '决',
        '定' => '定',
        '試' => '试',
        '驗' => '验',
        '測' => '测',
        '標' => '标',
        _ => ch,
    }
}

fn is_cjk(ch: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch)
}

fn zh_digit_val(ch: char) -> Option<u64> {
    match ch {
        '零' | '〇' => Some(0),
        '一' | '壹' => Some(1),
        '二' | '两' | '貳' | '贰' => Some(2),
        '三' | '參' | '叁' => Some(3),
        '四' | '肆' => Some(4),
        '五' | '伍' => Some(5),
        '六' | '陸' | '陆' => Some(6),
        '七' | '柒' => Some(7),
        '八' | '捌' => Some(8),
        '九' | '玖' => Some(9),
        _ => None,
    }
}

fn parse_zh_compound_number(chars: &[char]) -> Option<u64> {
    if chars.is_empty() {
        return None;
    }
    // Check pure digit sequence like 二零一九 / 零零六
    if chars.len() >= 2 && chars.iter().all(|c| zh_digit_val(*c).is_some()) {
        // Year-like (e.g. 二零一九 -> 2019, 二零二六 -> 2026, 一九九一 -> 1991, 零零六 -> 6)
        // Return None here so caller formats preserving leading zero only when needed; wait: handle below.
        return None;
    }
    let mut total: u64 = 0;
    let mut section: u64 = 0;
    let mut current: u64 = 0;
    let mut has_any = false;
    for &c in chars {
        if let Some(d) = zh_digit_val(c) {
            current = d;
            has_any = true;
        } else {
            let unit = match c {
                '十' | '拾' => 10,
                '百' | '佰' => 100,
                '千' | '仟' => 1000,
                '万' => {
                    section = (section + current) * 10_000;
                    total += section;
                    section = 0;
                    current = 0;
                    has_any = true;
                    continue;
                }
                '亿' => {
                    section = (section + current) * 100_000_000;
                    total += section;
                    section = 0;
                    current = 0;
                    has_any = true;
                    continue;
                }
                _ => return None,
            };
            has_any = true;
            if unit == 10 && current == 0 && section == 0 {
                current = 1;
            }
            section += current * unit;
            current = 0;
        }
    }
    if !has_any {
        return None;
    }
    Some(total + section + current)
}

fn is_zh_num_char(c: char) -> bool {
    zh_digit_val(c).is_some() || matches!(c, '十' | '拾' | '百' | '佰' | '千' | '仟' | '万' | '亿')
}

/// Convert spoken Chinese numbers (years, percentages, unit-bound quantities, compound >=10)
/// into Arabic numerals symmetrically for fair ASR evaluation.
pub fn normalize_spoken_chinese_numbers(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        // Handle "百分之<num>"
        if i + 3 < chars.len() && chars[i] == '百' && chars[i + 1] == '分' && chars[i + 2] == '之' {
            let mut j = i + 3;
            let mut ascii_num = String::new();
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.') {
                ascii_num.push(chars[j]);
                j += 1;
            }
            if !ascii_num.is_empty() {
                out.push_str(&ascii_num);
                out.push('%');
                i = j;
                continue;
            }
            let num_start = i + 3;
            let mut num_end = num_start;
            while num_end < chars.len() && is_zh_num_char(chars[num_end]) {
                num_end += 1;
            }
            if num_end > num_start {
                if let Some(val) = parse_zh_compound_number(&chars[num_start..num_end]) {
                    out.push_str(&val.to_string());
                    out.push('%');
                    i = num_end;
                    continue;
                }
                if num_end - num_start == 1 {
                    if let Some(d) = zh_digit_val(chars[num_start]) {
                        out.push_str(&d.to_string());
                        out.push('%');
                        i = num_end;
                        continue;
                    }
                }
            }
        }

        if is_zh_num_char(chars[i]) {
            let mut j = i;
            while j < chars.len() && is_zh_num_char(chars[j]) {
                j += 1;
            }
            let span = &chars[i..j];
            let prev = i.checked_sub(1).map(|k| chars[k]);
            let next = chars.get(j).copied();

            // Case 1: Pure digit string like 二零一九 / 二〇二六 / 零零六
            if span.len() >= 2 && span.iter().all(|c| zh_digit_val(*c).is_some()) {
                let digits: String = span
                    .iter()
                    .filter_map(|c| zh_digit_val(*c))
                    .map(|d| char::from_digit(d as u32, 10).unwrap_or('0'))
                    .collect();
                // 4-digit year followed by 年 or exact 3+ digit code like 零零六
                if (span.len() == 4 && (digits.starts_with("19") || digits.starts_with("20")))
                    || (span.len() >= 3 && (digits.starts_with('0') || next == Some('号')))
                {
                    out.push_str(&digits);
                    i = j;
                    continue;
                }
            }

            // Case 2: Compound number with 十/百/千/万/亿 (e.g. 三十六, 七十, 一百二十, 两千)
            let has_multiplier = span
                .iter()
                .any(|c| matches!(c, '十' | '拾' | '百' | '佰' | '千' | '仟' | '万' | '亿'));
            if has_multiplier {
                // Guard against idiomatic expressions like "十分", "百分百", "千方百计", "万一"
                let is_idiom = (span == ['十'] && next == Some('分'))
                    || (span == ['一', '百'] && next == Some('分'))
                    || (span == ['万', '一']);
                if !is_idiom {
                    if let Some(val) = parse_zh_compound_number(span) {
                        out.push_str(&val.to_string());
                        i = j;
                        continue;
                    }
                }
            }

            // Case 3: Single Chinese digit immediately preceding ASCII letter or explicit numeric counter
            // e.g. 五A五B -> 5A5B, 第一 -> 第1, 四次 -> 4次, 八个 -> 8个, 三月 -> 3月, 九号 -> 9号
            if span.len() == 1 {
                if let Some(d) = zh_digit_val(span[0]) {
                    let is_ordinal = prev == Some('第') && d >= 1;
                    let before_ascii_id = next.is_some_and(|c| c.is_ascii_alphabetic());
                    let before_counter = d >= 2
                        && next.is_some_and(|c| {
                            matches!(
                                c,
                                '年' | '月' | '日' | '号' | '天' | '周' | '次' | '个' | '米' | '岁' | '点' | '元' | '块' | '秒' | '分' | '倍' | '亿' | '万'
                            )
                        });
                    if is_ordinal || before_ascii_id || before_counter {
                        out.push_str(&d.to_string());
                        i = j;
                        continue;
                    }
                }
            }

            for &c in span {
                out.push(c);
            }
            i = j;
            continue;
        }

        out.push(chars[i]);
        i += 1;
    }
    out
}

fn strip_stage_and_markup(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        // Strip <...> tags
        if ch == '<' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '>') {
                i += rel_end + 2;
                out.push(' ');
                continue;
            }
        }
        // Strip [...] stage tags like [音乐] or [Applause]
        if ch == '[' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == ']') {
                if rel_end <= 24 {
                    i += rel_end + 2;
                    out.push(' ');
                    continue;
                }
            }
        }
        // Strip (Applause) / (Laughter) / (Music)
        if ch == '(' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == ')') {
                let inside: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                let lower = inside.to_ascii_lowercase();
                if matches!(
                    lower.trim(),
                    "applause" | "laughter" | "music" | "cheers" | "sighs" | "笑声" | "掌声" | "音乐"
                ) {
                    i += rel_end + 2;
                    out.push(' ');
                    continue;
                }
            }
        }
        // Normalize full-width ASCII
        let norm = match ch {
            '\u{3000}' => ' ',
            'ａ'..='ｚ' | 'Ａ'..='Ｚ' | '０'..='９' => {
                char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
            }
            '％' => '%',
            '．' => '.',
            _ => trad_to_simp(ch),
        };
        out.push(norm);
        i += 1;
    }
    out
}

pub fn normalize_for_eval(raw: &str, strip_fillers: bool) -> String {
    let stage_clean = strip_stage_and_markup(raw);
    let num_norm = normalize_spoken_chinese_numbers(&stage_clean);
    let mut cleaned = String::with_capacity(num_norm.len());
    for ch in num_norm.chars() {
        if ch.is_ascii_alphanumeric() || is_cjk(ch) || ch == '%' || ch == '.' || ch == '\'' {
            cleaned.push(ch.to_ascii_lowercase());
        } else {
            cleaned.push(' ');
        }
    }
    if strip_fillers {
        strip_chinese_fillers_for_eval(&cleaned)
    } else {
        cleaned
    }
}

fn strip_isolated_en_hesitations(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (b, ch) = chars[i];
        let rest = &input[b..];
        if (rest.starts_with("um") || rest.starts_with("uh") || rest.starts_with("UM") || rest.starts_with("UH") || rest.starts_with("Um") || rest.starts_with("Uh"))
            && rest.len() >= 2
        {
            let prev_ok = i == 0
                || !chars[i - 1].1.is_ascii_alphanumeric() && chars[i - 1].1 != '\'';
            let after = chars.get(i + 2).map(|x| x.1);
            let next_ok = after.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '\'');
            if prev_ok && next_ok {
                count += 1;
                out.push(' ');
                i += 2;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    (out, count)
}

fn strip_chinese_fillers_for_eval(norm: &str) -> String {
    // Strip multi-char spoken fillers first, then isolated English um/uh, then CJK interjection chars
    let mut s = norm.to_string();
    for phrase in ["就是说", "然后呢", "那那个", "这这个", "嗯哼", "呢个", "那个", "这个"] {
        s = s.replace(phrase, " ");
    }
    let (s, _) = strip_isolated_en_hesitations(&s);
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '呃' | '啊' | '嗯' | '哦' | '唉' | '哎' | '诶' | '嘛' | '哈' | '呢') {
            continue;
        }
        out.push(ch);
    }
    out
}

pub fn count_spoken_fillers(raw: &str) -> usize {
    let stage_clean = strip_stage_and_markup(raw);
    let (no_en, en_cnt) = strip_isolated_en_hesitations(&stage_clean);
    let mut count = en_cnt;
    for phrase in ["嗯哼", "呢个", "那个", "这个", "就是说", "然后呢"] {
        count += no_en.matches(phrase).count();
    }
    for ch in no_en.chars() {
        if matches!(ch, '呃' | '啊' | '嗯' | '哦' | '唉' | '哎' | '诶' | '嘛' | '哈') {
            count += 1;
        }
    }
    count
}

/// Tokenize normalized text into mixed CJK characters and contiguous ASCII words/numbers.
pub fn tokenize_mixed(norm: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut ascii_buf = String::new();
    let chars: Vec<char> = norm.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        let is_ascii_word = ch.is_ascii_alphanumeric()
            || ch == '%'
            || (ch == '\'' && !ascii_buf.is_empty() && chars.get(idx + 1).is_some_and(|c| c.is_ascii_alphabetic()))
            || (ch == '.'
                && !ascii_buf.is_empty()
                && ascii_buf.chars().all(|c| c.is_ascii_digit())
                && chars.get(idx + 1).is_some_and(|c| c.is_ascii_digit()));
        if is_ascii_word {
            ascii_buf.push(ch.to_ascii_lowercase());
            continue;
        }
        if !ascii_buf.is_empty() {
            tokens.push(std::mem::take(&mut ascii_buf));
        }
        if is_cjk(ch) {
            tokens.push(ch.to_string());
        }
    }
    if !ascii_buf.is_empty() {
        tokens.push(ascii_buf);
    }
    tokens
}

pub fn align_tokens(ref_tokens: &[String], hyp_tokens: &[String]) -> AlignmentMetrics {
    let n = ref_tokens.len();
    let m = hyp_tokens.len();

    if n == 0 && m == 0 {
        return AlignmentMetrics {
            ref_tokens: 0,
            hyp_tokens: 0,
            substitutions: 0,
            deletions: 0,
            insertions: 0,
            mer: 0.0,
            accuracy: 1.0,
            diff_ops: Vec::new(),
        };
    }
    if n == 0 {
        return AlignmentMetrics {
            ref_tokens: 0,
            hyp_tokens: m,
            substitutions: 0,
            deletions: 0,
            insertions: m,
            mer: 1.0,
            accuracy: 0.0,
            diff_ops: vec![DiffOp {
                op: "ins".to_string(),
                r#ref: String::new(),
                hyp: join_eval_tokens(hyp_tokens),
            }],
        };
    }
    if m == 0 {
        return AlignmentMetrics {
            ref_tokens: n,
            hyp_tokens: 0,
            substitutions: 0,
            deletions: n,
            insertions: 0,
            mer: 1.0,
            accuracy: 0.0,
            diff_ops: vec![DiffOp {
                op: "del".to_string(),
                r#ref: join_eval_tokens(ref_tokens),
                hyp: String::new(),
            }],
        };
    }

    // Exact full-matrix DP + backtrace when matrix <= 360k cells
    if n.saturating_mul(m) <= 360_000 {
        let cols = m + 1;
        let mut dp = vec![0u32; (n + 1) * cols];
        for i in 0..=n {
            dp[i * cols] = i as u32;
        }
        for j in 0..=m {
            dp[j] = j as u32;
        }
        for i in 1..=n {
            let row = i * cols;
            let prev = (i - 1) * cols;
            for j in 1..=m {
                if ref_tokens[i - 1] == hyp_tokens[j - 1] {
                    dp[row + j] = dp[prev + j - 1];
                } else {
                    let sub = dp[prev + j - 1];
                    let del = dp[prev + j];
                    let ins = dp[row + j - 1];
                    dp[row + j] = 1 + sub.min(del).min(ins);
                }
            }
        }

        // Backtrace
        let mut rev_ops: Vec<(u8, String, String)> = Vec::with_capacity(n + m);
        let mut i = n;
        let mut j = m;
        let mut subs = 0usize;
        let mut dels = 0usize;
        let mut ins = 0usize;
        while i > 0 || j > 0 {
            if i > 0 && j > 0 && ref_tokens[i - 1] == hyp_tokens[j - 1] {
                rev_ops.push((0, ref_tokens[i - 1].clone(), hyp_tokens[j - 1].clone()));
                i -= 1;
                j -= 1;
            } else {
                let cur = dp[i * cols + j];
                if i > 0 && j > 0 && dp[(i - 1) * cols + (j - 1)] + 1 == cur {
                    subs += 1;
                    rev_ops.push((1, ref_tokens[i - 1].clone(), hyp_tokens[j - 1].clone()));
                    i -= 1;
                    j -= 1;
                } else if i > 0 && dp[(i - 1) * cols + j] + 1 == cur {
                    dels += 1;
                    rev_ops.push((2, ref_tokens[i - 1].clone(), String::new()));
                    i -= 1;
                } else {
                    ins += 1;
                    rev_ops.push((3, String::new(), hyp_tokens[j - 1].clone()));
                    j -= 1;
                }
            }
        }
        rev_ops.reverse();
        let diff_ops = coalesce_diff_ops(&rev_ops);
        let mer = (subs + dels + ins) as f64 / n as f64;
        return AlignmentMetrics {
            ref_tokens: n,
            hyp_tokens: m,
            substitutions: subs,
            deletions: dels,
            insertions: ins,
            mer,
            accuracy: (1.0 - mer).clamp(0.0, 1.0),
            diff_ops,
        };
    }

    // Long transcript fast two-row exact edit distance + windowed head/tail diff
    let (subs, dels, ins) = two_row_edit_counts(ref_tokens, hyp_tokens);
    let head_r = &ref_tokens[..n.min(180)];
    let head_h = &hyp_tokens[..m.min(180)];
    let mut diff_ops = align_tokens(head_r, head_h).diff_ops;
    if n > 180 || m > 180 {
        diff_ops.push(DiffOp {
            op: "eq".to_string(),
            r#ref: format!(" …（中间省略 {} tokens）… ", n.saturating_sub(320)),
            hyp: format!(" …（中间省略 {} tokens）… ", m.saturating_sub(320)),
        });
        let tail_r = &ref_tokens[n.saturating_sub(140)..];
        let tail_h = &hyp_tokens[m.saturating_sub(140)..];
        diff_ops.extend(align_tokens(tail_r, tail_h).diff_ops);
    }
    let mer = (subs + dels + ins) as f64 / n as f64;
    AlignmentMetrics {
        ref_tokens: n,
        hyp_tokens: m,
        substitutions: subs,
        deletions: dels,
        insertions: ins,
        mer,
        accuracy: (1.0 - mer).clamp(0.0, 1.0),
        diff_ops,
    }
}

fn two_row_edit_counts(ref_tokens: &[String], hyp_tokens: &[String]) -> (usize, usize, usize) {
    let n = ref_tokens.len();
    let m = hyp_tokens.len();
    // Track tuple (cost, subs, dels, ins) in O(m) space
    let mut prev: Vec<(u32, u32, u32, u32)> = (0..=m).map(|j| (j as u32, 0, 0, j as u32)).collect();
    let mut curr = vec![(0u32, 0u32, 0u32, 0u32); m + 1];
    for i in 1..=n {
        curr[0] = (i as u32, 0, i as u32, 0);
        for j in 1..=m {
            if ref_tokens[i - 1] == hyp_tokens[j - 1] {
                curr[j] = prev[j - 1];
            } else {
                let sub = prev[j - 1];
                let del = prev[j];
                let ins = curr[j - 1];
                if sub.0 <= del.0 && sub.0 <= ins.0 {
                    curr[j] = (sub.0 + 1, sub.1 + 1, sub.2, sub.3);
                } else if del.0 <= ins.0 {
                    curr[j] = (del.0 + 1, del.1, del.2 + 1, del.3);
                } else {
                    curr[j] = (ins.0 + 1, ins.1, ins.2, ins.3 + 1);
                }
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    let (_, s, d, ins) = prev[m];
    (s as usize, d as usize, ins as usize)
}

fn push_tok(buf: &mut String, tok: &str) {
    if !buf.is_empty() {
        let prev_ascii = buf.chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
        let next_ascii = tok.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
        if prev_ascii && next_ascii {
            buf.push(' ');
        }
    }
    buf.push_str(tok);
}

fn join_eval_tokens(tokens: &[String]) -> String {
    let mut out = String::new();
    for t in tokens {
        push_tok(&mut out, t);
    }
    out
}

fn coalesce_diff_ops(ops: &[(u8, String, String)]) -> Vec<DiffOp> {
    let mut out: Vec<DiffOp> = Vec::new();
    for (kind, r, h) in ops {
        let op_name = match kind {
            0 => "eq",
            1 => "sub",
            2 => "del",
            _ => "ins",
        };
        if let Some(last) = out.last_mut() {
            if last.op == op_name {
                if !r.is_empty() {
                    push_tok(&mut last.r#ref, r);
                }
                if !h.is_empty() {
                    push_tok(&mut last.hyp, h);
                }
                continue;
            }
        }
        out.push(DiffOp {
            op: op_name.to_string(),
            r#ref: r.clone(),
            hyp: h.clone(),
        });
    }
    out
}

/// Tail recall explicitly detects whether final sentences of the utterance were dropped.
pub fn compute_tail_recall(ref_tokens: &[String], hyp_tokens: &[String]) -> f64 {
    if ref_tokens.is_empty() {
        return 1.0;
    }
    if hyp_tokens.is_empty() {
        return 0.0;
    }
    let tail_r_len = (ref_tokens.len() / 6).clamp(6, 28).min(ref_tokens.len());
    let tail_h_len = (hyp_tokens.len() / 3).clamp(24, 96).min(hyp_tokens.len());
    let ref_tail = &ref_tokens[ref_tokens.len() - tail_r_len..];
    let hyp_tail = &hyp_tokens[hyp_tokens.len() - tail_h_len..];

    // Longest common subsequence ratio of ref_tail inside hyp_tail
    let n = ref_tail.len();
    let m = hyp_tail.len();
    let mut dp = vec![0usize; m + 1];
    for i in 1..=n {
        let mut prev_diag = 0;
        for j in 1..=m {
            let saved = dp[j];
            if ref_tail[i - 1] == hyp_tail[j - 1] {
                dp[j] = prev_diag + 1;
            } else {
                dp[j] = dp[j].max(dp[j - 1]);
            }
            prev_diag = saved;
        }
    }
    dp[m] as f64 / n as f64
}

pub fn detect_asr_tag_leaks(raw: &str) -> Vec<String> {
    let lower = raw.to_ascii_lowercase();
    let mut hits = Vec::new();
    for pat in [
        "<asr_text>",
        "language chinese<asr",
        "language english<asr",
        "language cantonese<asr",
        "<|im_start|>",
        "<|im_end|>",
        "<|endoftext|>",
        "<|audio_start|>",
        "<|audio_end|>",
        "<|zh|>",
        "<|en|>",
        "<unk>",
    ] {
        if lower.contains(pat) {
            hits.push(pat.to_string());
        }
    }
    // Check standalone "language chinese" / "language english" when followed by <asr or bare scaffold
    if lower.starts_with("language chinese")
        || lower.starts_with("language english")
        || lower.starts_with("language cantonese")
    {
        hits.push("leading language scaffold".to_string());
    }
    hits
}

pub fn detect_repetition_loop(tokens: &[String]) -> bool {
    if tokens.len() < 16 {
        return false;
    }
    for gram_len in [4usize, 6, 8, 12] {
        if tokens.len() < gram_len * 4 {
            continue;
        }
        let mut i = 0;
        while i + gram_len * 4 <= tokens.len() {
            let pat = &tokens[i..i + gram_len];
            let mut reps = 1usize;
            let mut pos = i + gram_len;
            while pos + gram_len <= tokens.len() && &tokens[pos..pos + gram_len] == pat {
                reps += 1;
                pos += gram_len;
            }
            if reps >= 4 {
                return true;
            }
            i += 1;
        }
    }
    false
}

pub fn evaluate_sample(
    reference_text: &str,
    asr_raw_text: &str,
    asr_elapsed_ms: u64,
    duration_sec: f64,
    polished_text: Option<&str>,
    llm_elapsed_ms: u64,
    llm_model_used: &str,
    local_fallback_used: bool,
) -> SampleScore {
    let ref_norm_t1 = normalize_for_eval(reference_text, false);
    let hyp_norm_t1 = normalize_for_eval(asr_raw_text, false);
    let ref_toks_t1 = tokenize_mixed(&ref_norm_t1);
    let hyp_toks_t1 = tokenize_mixed(&hyp_norm_t1);

    let align_t1 = align_tokens(&ref_toks_t1, &hyp_toks_t1);
    let tail_recall = compute_tail_recall(&ref_toks_t1, &hyp_toks_t1);
    let tag_leaks = detect_asr_tag_leaks(asr_raw_text);
    let rep_loop = detect_repetition_loop(&hyp_toks_t1);
    let dur_ms = duration_sec.max(0.1) * 1000.0;
    let rtf = asr_elapsed_ms as f64 / dur_ms;

    let tier1 = Tier1Metrics {
        alignment: align_t1.clone(),
        tail_recall,
        tag_leak_count: tag_leaks.len(),
        tag_leak_examples: tag_leaks,
        repetition_loop_detected: rep_loop,
        elapsed_ms: asr_elapsed_ms,
        rtf,
    };

    let tier2 = if let Some(polished) = polished_text {
        let ref_norm_t2 = normalize_for_eval(reference_text, true);
        let hyp_norm_t2 = normalize_for_eval(polished, true);
        let ref_toks_t2 = tokenize_mixed(&ref_norm_t2);
        let hyp_toks_t2 = tokenize_mixed(&hyp_norm_t2);
        let align_t2 = align_tokens(&ref_toks_t2, &hyp_toks_t2);

        let f_before = count_spoken_fillers(asr_raw_text);
        let f_after = count_spoken_fillers(polished);
        let f_rate = if f_before > 0 {
            Some(((f_before.saturating_sub(f_after)) as f64 / f_before as f64).clamp(0.0, 1.0))
        } else {
            None
        };

        // Fact retention against raw ASR protected facts (numbers + identifiers)
        let facts = extract_protected_facts(asr_raw_text);
        let mut fact_items: Vec<String> = facts
            .numerics
            .iter()
            .map(|n| n.canonical_value.to_string())
            .collect();
        for id in &facts.identifiers {
            fact_items.push(id.to_ascii_lowercase());
        }
        let unique_facts: HashSet<String> = fact_items.into_iter().collect();
        let pol_norm = normalize_for_eval(polished, false);
        let fact_total = unique_facts.len();
        let fact_preserved = unique_facts
            .iter()
            .filter(|f| {
                if pol_norm.contains(f.as_str()) {
                    return true;
                }
                if let Some(stem) = f.strip_suffix(".0") {
                    return pol_norm.contains(stem);
                }
                false
            })
            .count();
        let fact_rate = if fact_total > 0 {
            fact_preserved as f64 / fact_total as f64
        } else {
            1.0
        };

        let non_empty_raw = count_content_units(asr_raw_text) > 0;
        let non_empty_pol = count_content_units(polished) > 0;
        let trunc_ok = (!non_empty_raw || non_empty_pol)
            && !is_dictation_output_truncated(asr_raw_text, polished)
            && detect_asr_tag_leaks(polished).is_empty();

        let filler_component = f_rate.unwrap_or(1.0);
        let trunc_component = if trunc_ok { 1.0 } else { 0.0 };
        let clean_component = if tier1.tag_leak_count == 0 && !tier1.repetition_loop_detected {
            1.0
        } else {
            0.0
        };
        let composite = 100.0
            * (0.35 * align_t1.accuracy
                + 0.25 * align_t2.accuracy
                + 0.15 * tier1.tail_recall
                + 0.10 * fact_rate
                + 0.05 * filler_component
                + 0.05 * trunc_component
                + 0.05 * clean_component);

        Tier2Metrics {
            enabled: true,
            alignment: Some(align_t2),
            filler_before: f_before,
            filler_after: f_after,
            filler_removal_rate: f_rate,
            fact_total,
            fact_preserved,
            fact_retention_rate: fact_rate,
            truncation_guard_passed: trunc_ok,
            elapsed_ms: llm_elapsed_ms,
            model_used: llm_model_used.to_string(),
            local_fallback_used,
            composite_score: composite,
        }
    } else {
        let clean_component = if tier1.tag_leak_count == 0 && !tier1.repetition_loop_detected {
            1.0
        } else {
            0.0
        };
        let composite = 100.0 * (0.65 * tier1.alignment.accuracy + 0.25 * tier1.tail_recall + 0.10 * clean_component);
        let _ = domain::sanitize_asr_raw_output("");
        Tier2Metrics {
            enabled: false,
            alignment: None,
            filler_before: 0,
            filler_after: 0,
            filler_removal_rate: None,
            fact_total: 0,
            fact_preserved: 0,
            fact_retention_rate: 1.0,
            truncation_guard_passed: true,
            elapsed_ms: 0,
            model_used: String::new(),
            local_fallback_used: false,
            composite_score: composite,
        }
    };

    SampleScore { tier1, tier2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetric_chinese_number_normalization_matches_spoken_and_arabic() {
        let a = normalize_for_eval("二零一九年下跌百分之三十六，净空15米，五A五B。", false);
        let b = normalize_for_eval("2019年下跌36% 净空十五米 5A5B", false);
        assert_eq!(tokenize_mixed(&a), tokenize_mixed(&b));
    }

    #[test]
    fn filler_stripped_tier2_rewards_filler_cleanup() {
        let score = evaluate_sample(
            "嗯那个鼓励一下这个这个咱们员工积极性",
            "嗯那个鼓励一下这个咱们员工积极性",
            800,
            6.0,
            Some("鼓励一下咱们员工积极性。"),
            300,
            "local",
            false,
        );
        let t2 = score.tier2.alignment.expect("tier2 alignment");
        assert!(t2.accuracy > 0.99, "expected filler removal not penalized: {t2:?}");
        assert!(score.tier2.filler_before >= 3);
        assert_eq!(score.tier2.filler_after, 0);
        assert!(score.tier2.truncation_guard_passed);
    }

    #[test]
    fn detects_tag_leak_and_tail_drop() {
        let score = evaluate_sample(
            "第一句话说明背景情况，第二句话讲核心方案，最后一句总结今天的结论。",
            "language Chinese<asr_text>第一句话说明背景情况",
            1200,
            10.0,
            None,
            0,
            "",
            false,
        );
        assert!(score.tier1.tag_leak_count >= 1);
        assert!(score.tier1.tail_recall < 0.25);
        assert!(score.tier1.alignment.accuracy < 0.5);
    }

    #[test]
    fn detects_repetition_loop_and_long_alignment() {
        let toks: Vec<String> = std::iter::repeat(["重", "复", "循", "环"].map(str::to_string))
            .take(5)
            .flatten()
            .collect();
        assert!(detect_repetition_loop(&toks));

        // Ensure > 600 tokens hits fast two-row exact DP without OOM
        let long_r: Vec<String> = (0..700).map(|i| format!("w{}", i % 20)).collect();
        let mut long_h = long_r.clone();
        long_h[699] = "changed".to_string();
        let aligned = align_tokens(&long_r, &long_h);
        assert_eq!(aligned.substitutions, 1);
        assert_eq!(aligned.deletions, 0);
        assert_eq!(aligned.insertions, 0);
    }
}
