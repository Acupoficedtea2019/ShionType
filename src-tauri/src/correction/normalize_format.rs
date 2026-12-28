use std::ops::Range;

use crate::domain::PunctuationStyle;

use super::types::{AppliedEdit, CorrectionInput, EditOpKind, ProtectionMask};

/// Apply Scenario 13 (configurable ITN) and Scenario 14 (spoken punctuation & structured lists)
/// while honoring protection masks, meta-discussion guards, and punctuation styles.
pub fn apply_normalization_and_formatting(
    raw: &str,
    mask: &ProtectionMask,
    input: &CorrectionInput<'_>,
) -> (String, Vec<AppliedEdit>) {
    if raw.is_empty() || mask.is_fully_protected_utterance() {
        return (raw.to_string(), Vec::new());
    }

    let mut current = raw.to_string();
    let mut locked = mask.locked_byte_ranges.clone();
    locked.sort_unstable_by_key(|r| (r.start, r.end));
    let mut edits = Vec::new();

    // 1. Spoken punctuation first so clause breaks ("逗号"/"句号"/"换行") separate adjacent numbers cleanly.
    if input.enable_spoken_punct && input.punctuation_style != PunctuationStyle::RawNoPunct {
        let (next, next_locked, mut punct_edits) = apply_spoken_punctuation(&current, &locked);
        current = next;
        locked = next_locked;
        edits.append(&mut punct_edits);
    }

    // 2. Configurable ITN (Scenario 13).
    if input.enable_itn {
        let (next, next_locked, mut itn_edits) = apply_itn(
            &current,
            &locked,
            input.enable_thousands_sep,
            input.enable_24h_time,
        );
        current = next;
        locked = next_locked;
        edits.append(&mut itn_edits);
    }

    // 3. Structured spoken list formatting (Scenario 14, final utterances only).
    if input.is_final
        && input.enable_structured_list
        && input.punctuation_style != PunctuationStyle::RawNoPunct
    {
        let (next, mut list_edits) =
            apply_structured_list(&current, &locked, input.punctuation_style);
        if !list_edits.is_empty() && next != current {
            locked = super::protection::build_protection_mask(&next).locked_byte_ranges;
            locked.sort_unstable_by_key(|r| (r.start, r.end));
        }
        current = next;
        edits.append(&mut list_edits);
    }

    // 3b. WeChat-style parenthetical aside for `特别是` extensions (final utterances only).
    if input.is_final && input.punctuation_style != PunctuationStyle::RawNoPunct {
        let (next, next_locked, mut aside_edits) = apply_parenthetical_aside(&current, &locked);
        current = next;
        locked = next_locked;
        edits.append(&mut aside_edits);
    }

    // 3c. Clean CJK–Latin spacing between Chinese text and 2+ letter Latin words
    //     (preserving locked identifiers like v0.9.7 / main.rs and digit-unit tokens like 1.7B模型).
    {
        let (next, next_locked, mut space_edits) = apply_cjk_latin_spacing(&current, &locked);
        current = next;
        locked = next_locked;
        edits.append(&mut space_edits);
    }
    let _ = locked;

    // 4. Final punctuation cleanup / style enforcement.
    let tidied = tidy_dictation_punctuation(&current);
    let styled = match input.punctuation_style {
        PunctuationStyle::RawNoPunct => crate::domain::strip_all_punctuation(&tidied),
        PunctuationStyle::CasualNoPeriod => {
            if tidied.contains('\n') {
                tidied
            } else {
                crate::domain::strip_trailing_period(&tidied)
            }
        }
        PunctuationStyle::Smart | PunctuationStyle::CleanOnly => tidied,
    };

    (styled, edits)
}

fn overlaps_any(locked: &[Range<usize>], start: usize, end: usize) -> bool {
    for r in locked {
        if r.start >= end && start != end {
            break;
        }
        if start == end {
            if r.start < start && start < r.end {
                return true;
            }
        } else if r.start < end && start < r.end {
            return true;
        }
    }
    false
}

fn shift_locked_ranges(
    locked: &[Range<usize>],
    replacements: &[(usize, usize, String)],
) -> Vec<Range<usize>> {
    if locked.is_empty() || replacements.is_empty() {
        return locked.to_vec();
    }
    let mut sorted = locked.to_vec();
    sorted.sort_unstable_by_key(|r| (r.start, r.end));
    let mut rep_idx = 0usize;
    let mut cum_delta = 0isize;
    for r in &mut sorted {
        while rep_idx < replacements.len() && replacements[rep_idx].1 <= r.start {
            let (rs, re, ref rt) = replacements[rep_idx];
            cum_delta += rt.len() as isize - (re as isize - rs as isize);
            rep_idx += 1;
        }
        let new_start = (r.start as isize + cum_delta).max(0) as usize;
        let new_end = (r.end as isize + cum_delta).max(new_start as isize) as usize;
        r.start = new_start;
        r.end = new_end;
    }
    sorted
}

fn apply_replacements(
    src: &str,
    locked: &[Range<usize>],
    replacements: Vec<(usize, usize, String, AppliedEdit)>,
) -> (String, Vec<Range<usize>>, Vec<AppliedEdit>) {
    if replacements.is_empty() {
        return (src.to_string(), locked.to_vec(), Vec::new());
    }
    let mut out = String::with_capacity(src.len());
    let mut cursor = 0usize;
    let mut applied_spans = Vec::with_capacity(replacements.len());
    let mut edits = Vec::with_capacity(replacements.len());
    for (start, end, rep, edit) in replacements {
        if start < cursor || end > src.len() || start >= end {
            continue;
        }
        out.push_str(&src[cursor..start]);
        out.push_str(&rep);
        cursor = end;
        applied_spans.push((start, end, rep));
        edits.push(edit);
    }
    out.push_str(&src[cursor..]);
    let next_locked = shift_locked_ranges(locked, &applied_spans);
    (out, next_locked, edits)
}

// ============================================================================
// Scenario 14a: Spoken Punctuation
// ============================================================================

const SPOKEN_PUNCT_CMDS: &[(&str, &str)] = &[
    ("感叹号", "！"),
    ("逗号", "，"),
    ("句号", "。"),
    ("问号", "？"),
    ("冒号", "："),
    ("分号", "；"),
    ("换行", "\n"),
];

fn is_punct_meta_discussion(text: &str, start: usize, end: usize, cmd: &str) -> bool {
    let before = &text[..start];
    let after = &text[end..];
    let before_chars: Vec<char> = before.chars().collect();
    let after_chars: Vec<char> = after.chars().collect();

    // Compound nouns like "换行符", "换行键", "逗号符".
    if matches!(after_chars.first(), Some('符' | '键' | '号' | '法')) {
        return true;
    }

    // Immediate meta-prefix right before the punctuation name (e.g. "这个句号", "加个逗号", "什么是问号").
    const META_PREFIXES: &[&str] = &[
        "这个", "那个", "该", "一个", "加个", "打个", "放个", "输个", "写个", "用个", "缺个",
        "少个", "多个", "少了", "多了", "少了", "去掉", "删除", "删掉", "保留", "换成", "改成",
        "替换", "什么是", "叫做", "叫作", "叫", "称为", "称为", "是指", "意思", "关于", "不是",
        "就是", "也是", "都是", "是", "和", "跟", "与", "或", "或者", "还是", "以及", "还有",
    ];
    if META_PREFIXES.iter().any(|p| before.ends_with(p)) {
        // Distinguish natural dictation like "今天不是周末句号" vs "不是句号".
        let before_prev = before.trim_end();
        if ["不是", "就是", "也是", "都是", "是"].iter().any(|p| before_prev.ends_with(p)) {
            if let Some(clause_tail) = ["有什么区别", "的区别", "怎么用", "怎么写", "怎么打", "是什么", "对不对", "吗"]
                .iter()
                .find(|s| after.starts_with(**s))
            {
                let _ = clause_tail;
                return true;
            }
            // Short meta statement like "这是逗号" / "那个是问号" / "不是句号".
            if before_chars.len() <= 4 && (after.is_empty() || after.starts_with(['。', '？', '！', '，'])) {
                return true;
            }
        } else {
            return true;
        }
    }

    // Immediate meta-suffix right after the punctuation name (e.g. "逗号和句号有什么区别", "问号怎么打").
    const META_SUFFIXES: &[&str] = &[
        "和", "跟", "与", "或", "或者", "还是", "有什么区别", "的区别", "区别", "是什么",
        "是什么意思", "意思", "怎么用", "怎么打", "怎么写", "怎么输", "要不要", "能不能",
        "应该", "需要", "在哪里", "在哪儿", "放在", "后面", "前面", "中间", "之间", "符号",
        "标点", "名称", "键", "符",
    ];
    if META_SUFFIXES.iter().any(|s| after.starts_with(s)) {
        // Guard: "换行" followed by "需要"/"应该" in normal dictation is valid, e.g. "换行需要..." -> skip meta only for punct names.
        if cmd != "换行" || !matches!(after_chars.first(), Some('需' | '应')) {
            // Allow natural dictation like "句号后面..."? No, "句号后面" is usually discussing punctuation!
            return true;
        }
    }

    // Whole-clause check for explicit metalanguage ("逗号和句号有什么区别", "标点符号").
    let clause_start = before
        .rfind(['。', '！', '？', '；', '\n', '!', '?', ';'])
        .map(|i| i + before[i..].chars().next().map(char::len_utf8).unwrap_or(1))
        .unwrap_or(0);
    let clause_end = after
        .find(['。', '！', '？', '；', '\n', '!', '?', ';'])
        .map(|i| end + i)
        .unwrap_or(text.len());
    let clause = &text[clause_start..clause_end];
    const CLAUSE_META_CUES: &[&str] = &[
        "有什么区别",
        "的区别",
        "什么是",
        "是什么意思",
        "标点符号",
        "怎么使用",
        "用法",
        "区别是",
    ];
    if CLAUSE_META_CUES.iter().any(|cue| clause.contains(cue)) {
        return true;
    }

    // Require preceding content for non-newline punctuation commands (don't turn lone "逗号" into "，").
    if cmd != "换行" && before.trim().is_empty() {
        return true;
    }
    if cmd == "换行" && before.trim().is_empty() && after.trim().is_empty() {
        return true;
    }

    // Don't convert standalone "逗号" when followed only by "和" or "、" + another punct name.
    let _ = before_chars;
    false
}

fn apply_spoken_punctuation(
    text: &str,
    locked: &[Range<usize>],
) -> (String, Vec<Range<usize>>, Vec<AppliedEdit>) {
    if text.is_ascii() {
        return (text.to_string(), locked.to_vec(), Vec::new());
    }
    let mut replacements: Vec<(usize, usize, String, AppliedEdit)> = Vec::new();
    let mut i = 0usize;

    while i < text.len() {
        let rest = &text[i..];
        let ch = rest.chars().next().expect("non-empty rest");
        let mut matched: Option<(&str, &str)> = None;
        if matches!(ch, '感' | '逗' | '句' | '问' | '冒' | '分' | '换') {
            for &(cmd, sym) in SPOKEN_PUNCT_CMDS {
                if rest.starts_with(cmd) {
                    matched = Some((cmd, sym));
                    break;
                }
            }
        }
        if let Some((cmd, sym)) = matched {
            let end = i + cmd.len();
            if !overlaps_any(locked, i, end) && !is_punct_meta_discussion(text, i, end, cmd) {
                // Consume a single horizontal space around the command so "你好 逗号 请问" becomes "你好，请问".
                let mut rep_start = i;
                while rep_start > 0 && text.as_bytes()[rep_start - 1] == b' ' {
                    rep_start -= 1;
                }
                let mut rep_end = end;
                if sym == "\n" {
                    while rep_end < text.len() && text.as_bytes()[rep_end] == b' ' {
                        rep_end += 1;
                    }
                } else if sym == "。" || sym == "？" || sym == "！" || sym == "，" || sym == "：" || sym == "；" {
                    while rep_end < text.len() && text.as_bytes()[rep_end] == b' ' {
                        rep_end += 1;
                    }
                }
                if !overlaps_any(locked, rep_start, rep_end) {
                    replacements.push((
                        rep_start,
                        rep_end,
                        sym.to_string(),
                        AppliedEdit {
                            scenario_id: 14,
                            op: EditOpKind::Replace,
                            old_text: cmd.to_string(),
                            new_text: sym.to_string(),
                            reason: "spoken_punctuation".to_string(),
                        },
                    ));
                    i = rep_end;
                    continue;
                }
            }
            i = end;
            continue;
        }
        let ch = rest.chars().next().expect("non-empty rest");
        i += ch.len_utf8();
    }

    apply_replacements(text, locked, replacements)
}

// ============================================================================
// Scenario 13: Configurable ITN
// ============================================================================

fn cn_digit_val(ch: char) -> Option<u64> {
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

fn cn_seq_digit_char(ch: char) -> Option<char> {
    match ch {
        '零' | '〇' => Some('0'),
        '一' | '壹' | '幺' => Some('1'),
        '二' | '贰' => Some('2'),
        '三' | '叁' => Some('3'),
        '四' | '肆' => Some('4'),
        '五' | '伍' => Some('5'),
        '六' | '陆' => Some('6'),
        '七' | '柒' => Some('7'),
        '八' | '捌' => Some('8'),
        '九' | '玖' => Some('9'),
        _ => None,
    }
}

fn is_cn_int_char(ch: char) -> bool {
    cn_digit_val(ch).is_some() || matches!(ch, '十' | '拾' | '百' | '佰' | '千' | '仟' | '万' | '亿')
}

fn parse_cn_int_strict(raw: &str) -> Option<u64> {
    let chars: Vec<char> = raw.chars().collect();
    if chars.is_empty() {
        return None;
    }
    // Reject pure multi-digit sequences without scale chars (e.g. "一三八零").
    if chars.len() >= 2 && chars.iter().all(|c| cn_digit_val(*c).is_some()) {
        return None;
    }
    if chars.len() == 1 {
        return cn_digit_val(chars[0]).or((chars[0] == '十' || chars[0] == '拾').then_some(10));
    }

    let mut total = 0u64;
    let mut section = 0u64;
    let mut current: Option<u64> = None;
    let mut last_unit: Option<u64> = None;
    let mut saw_any = false;

    for ch in chars {
        if let Some(d) = cn_digit_val(ch) {
            saw_any = true;
            current = Some(d);
            last_unit = None;
        } else {
            let unit = match ch {
                '十' | '拾' => 10,
                '百' | '佰' => 100,
                '千' | '仟' => 1000,
                '万' => {
                    saw_any = true;
                    let part = section + current.take().unwrap_or(0);
                    total = total.checked_add(if part == 0 { 1 } else { part }.checked_mul(10_000)?)?;
                    section = 0;
                    last_unit = Some(10_000);
                    continue;
                }
                '亿' => {
                    saw_any = true;
                    let part = section + current.take().unwrap_or(0);
                    total = total
                        .checked_add(if part == 0 { 1 } else { part }.checked_mul(100_000_000)?)?;
                    section = 0;
                    last_unit = Some(100_000_000);
                    continue;
                }
                _ => return None,
            };
            saw_any = true;
            let digit = current.take().unwrap_or(if unit == 10 && section == 0 { 1 } else { 0 });
            section = section.checked_add(digit.checked_mul(unit)?)?;
            last_unit = Some(unit);
        }
    }

    if !saw_any {
        return None;
    }

    // Colloquial shorthand: "两万八" = 28000, "三千五" = 3500, "三百五" = 350.
    if let (Some(d), Some(lu)) = (current, last_unit) {
        if d > 0 && lu >= 100 {
            return total.checked_add(section)?.checked_add(d.checked_mul(lu / 10)?);
        }
    }
    total.checked_add(section)?.checked_add(current.unwrap_or(0))
}

fn parse_cn_version_segment(seg: &str) -> Option<String> {
    if seg.is_empty() {
        return None;
    }
    if seg.chars().all(|c| c.is_ascii_digit()) {
        return Some(seg.to_string());
    }
    if seg.chars().all(|c| cn_seq_digit_char(c).is_some()) {
        return Some(seg.chars().filter_map(cn_seq_digit_char).collect());
    }
    parse_cn_int_strict(seg).map(|v| v.to_string())
}

fn format_u64(val: u64, thousands_sep: bool) -> String {
    let raw = val.to_string();
    if !thousands_sep || val < 1000 {
        return raw;
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(bytes.len() + bytes.len() / 3);
    for (idx, &b) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn collect_protected_idiom_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    for (idx, ch) in text.char_indices() {
        let candidates: &[&str] = match ch {
            '一' => &[
                "一点问题都没有", "一点一滴", "一点都不", "一点都没", "一点也", "一点儿", "一点点",
                "一点问题", "一点感觉", "一点意思", "一点办法", "一点时间", "一点希望", "一点机会",
                "一点关系", "一点变化", "一点区别", "一点帮助", "一点作用", "一点印象", "一石二鸟",
                "一举两得", "一路顺风", "一五一十", "一心一意", "一清二楚", "一干二净", "一刀两断",
                "一马当先", "一帆风顺", "一如既往", "一模一样", "一丝不苟", "一窍不通", "一视同仁",
                "一举一动", "一朝一夕", "一知半解", "一落千丈", "一成不变", "一触即发", "一拍即合",
                "一应俱全", "一拥而上", "一扫而空", "一塌糊涂", "一鸣惊人", "一泻千里", "一针见血",
                "一目了然", "一厢情愿", "一方面", "一半", "一定", "一直", "一起", "一下", "一些",
                "一般", "一致", "一再", "一模", "一并", "一概", "一切", "一向", "一律", "一齐",
                "一边", "一面", "一时", "一度", "一心", "一味", "一贯", "一带", "一生", "一世",
                "一旁", "一侧", "一览", "一流", "一旦", "一成",
            ],
            '二' => &["二话不说", "二话没说", "二次元", "二手"],
            '两' => &["两全其美", "两难", "两端", "两侧", "两旁", "两边", "两面", "两成"],
            '三' => &["三心二意", "三言两语", "三番两次", "三令五申", "三思而行", "三天两头", "三分", "三成"],
            '四' => &["四面八方", "四舍五入", "四平八稳", "四通八达", "四成"],
            '五' => &["五颜六色", "五光十色", "五花八门", "五湖四海", "五体投地", "五成"],
            '六' => &["六神无主", "六亲不认", "六成"],
            '七' => &["七上八下", "七嘴八舌", "七零八落", "七成"],
            '八' => &["八仙过海", "八面玲珑", "八成"],
            '九' => &["九牛一毛", "九死一生", "九霄云外", "九成"],
            '十' => &["十有八九", "十全十美", "十拿九稳", "十万火急", "十分", "十足"],
            '百' => &["百思不得其解", "百发百中", "百折不挠", "百感交集", "百战百胜", "百密一疏", "百般"],
            '千' => &[
                "千方百计", "千钧一发", "千山万水", "千变万化", "千辛万苦", "千奇百怪", "千篇一律",
                "千真万确", "千万不要", "千万不能", "千万记住", "千万小心", "千万注意", "千万别",
                "千万要",
            ],
            '万' => &["万无一失", "万众一心", "万水千山", "万紫千红", "万家灯火", "万丈深渊", "万紫", "万一"],
            '这' => &["这一瞬间", "这一刻", "这一天", "这一周", "这一年", "这一次", "这一段", "这一点"],
            '那' => &["那一点"],
            '有' => &["有一点"],
            '好' => &["好一点"],
            '快' => &["快一点"],
            '慢' => &["慢一点"],
            '早' => &["早一点"],
            '晚' => &["晚一点"],
            '多' => &["多一点"],
            '少' => &["少一点"],
            '大' => &["大一点"],
            '小' => &["小一点"],
            '差' => &["差一点"],
            '举' => &["举一反三"],
            '独' => &["独一无二"],
            '乱' => &["乱七八糟"],
            '丢' => &["丢三落四"],
            '朝' => &["朝三暮四"],
            '颠' => &["颠三倒四"],
            '低' => &["低三下四"],
            '接' => &["接二连三"],
            '说' => &["说一不二"],
            '数' => &["数一数二"],
            '不' => &["不二法门"],
            '成' => &["成千上万"],
            '统' => &["统一"],
            '唯' => &["唯一"],
            '另' => &["另一方面"],
            _ => continue,
        };
        let rest = &text[idx..];
        for phrase in candidates {
            if rest.starts_with(phrase) {
                ranges.push(idx..idx + phrase.len());
                break;
            }
        }
    }
    ranges
}

fn prev_char(s: &str, byte_idx: usize) -> Option<char> {
    s.get(..byte_idx).and_then(|h| h.chars().next_back())
}

fn next_char(s: &str, byte_idx: usize) -> Option<char> {
    s.get(byte_idx..).and_then(|t| t.chars().next())
}

/// Match full spoken year (`二零二六年`) and optional `M月D日`/`M月D号` suffix.
fn try_match_spoken_date(text: &str, start: usize) -> Option<(usize, String)> {
    let rest = &text[start..];
    let chars: Vec<(usize, char)> = rest.char_indices().collect();

    // Case 1: 4-digit spoken year + 年 (+ optional M月 + optional D日/号)
    if chars.len() >= 5 {
        let y_chars = [chars[0].1, chars[1].1, chars[2].1, chars[3].1];
        if (matches!(y_chars[0], '一' | '二'))
            && chars[4].1 == '年'
            && y_chars.iter().all(|c| cn_seq_digit_char(*c).is_some())
        {
            let year: String = y_chars.iter().filter_map(|c| cn_seq_digit_char(*c)).collect();
            let mut end = chars[4].0 + '年'.len_utf8();
            let mut out = format!("{year}年");

            if let Some((m_end, m_val)) = try_match_cn_unit_int(&text[start + end..], '月', 1, 12) {
                end += m_end;
                out.push_str(&format!("{m_val}月"));
                if let Some((d_end, d_val, d_unit)) =
                    try_match_cn_day(&text[start + end..])
                {
                    end += d_end;
                    out.push_str(&format!("{d_val}{d_unit}"));
                }
            }
            return Some((start + end, out));
        }
    }

    // Case 2: M月D日 / M月D号 (must have both month & day to avoid ambiguous "一月" durations).
    if let Some((m_end, m_val)) = try_match_cn_unit_int(rest, '月', 1, 12) {
        if let Some((d_end, d_val, d_unit)) = try_match_cn_day(&rest[m_end..]) {
            let total_end = start + m_end + d_end;
            return Some((total_end, format!("{m_val}月{d_val}{d_unit}")));
        }
    }
    None
}

fn try_match_cn_unit_int(s: &str, unit: char, min_v: u64, max_v: u64) -> Option<(usize, u64)> {
    let mut len = 0usize;
    for ch in s.chars() {
        if is_cn_int_char(ch) {
            len += ch.len_utf8();
        } else {
            break;
        }
    }
    if len == 0 {
        return None;
    }
    let after = &s[len..];
    if !after.starts_with(unit) {
        return None;
    }
    let val = parse_cn_int_strict(&s[..len])?;
    if (min_v..=max_v).contains(&val) {
        Some((len + unit.len_utf8(), val))
    } else {
        None
    }
}

fn try_match_cn_day(s: &str) -> Option<(usize, u64, char)> {
    for unit in ['日', '号'] {
        if let Some((end, val)) = try_match_cn_unit_int(s, unit, 1, 31) {
            return Some((end, val, unit));
        }
    }
    None
}

/// Match `百分之九十三点五` -> `93.5%`, `百分之十` -> `10%`, `百分之30` -> `30%`.
fn try_match_percent(text: &str, start: usize) -> Option<(usize, String)> {
    let rest = &text[start..];
    let after_pct = rest.strip_prefix("百分之")?;
    let prefix_len = "百分之".len();

    // Arabic integer or decimal.
    let ascii_len: usize = after_pct
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .map(char::len_utf8)
        .sum();
    if ascii_len > 0 {
        let num_str = &after_pct[..ascii_len];
        if !num_str.ends_with('.') && num_str.parse::<f64>().is_ok() {
            return Some((start + prefix_len + ascii_len, format!("{num_str}%")));
        }
    }

    // Chinese integer optionally followed by `点<digits>`.
    let int_len: usize = after_pct
        .chars()
        .take_while(|c| is_cn_int_char(*c))
        .map(char::len_utf8)
        .sum();
    if int_len == 0 {
        return None;
    }
    let int_str = &after_pct[..int_len];
    let int_val = parse_cn_int_strict(int_str)?;
    let tail = &after_pct[int_len..];
    if let Some(after_dot) = tail.strip_prefix('点') {
        let frac_len: usize = after_dot
            .chars()
            .take_while(|c| cn_seq_digit_char(*c).is_some())
            .map(char::len_utf8)
            .sum();
        if frac_len > 0 {
            let frac: String = after_dot[..frac_len]
                .chars()
                .filter_map(cn_seq_digit_char)
                .collect();
            return Some((
                start + prefix_len + int_len + '点'.len_utf8() + frac_len,
                format!("{int_val}.{frac}%"),
            ));
        }
    }
    Some((start + prefix_len + int_len, format!("{int_val}%")))
}

/// Match dotted versions like `零点九点七` -> `0.9.7` or `V零点二` -> `V0.2`.
fn try_match_dotted_version(text: &str, start: usize) -> Option<(usize, String)> {
    let rest = &text[start..];
    let prev = prev_char(text, start);
    let has_ver_prefix = prev.is_some_and(|c| matches!(c, 'v' | 'V'))
        || text[..start].ends_with("版本")
        || text[..start].ends_with("版本号");

    // Collect `seg (点 seg)+`.
    let mut parts: Vec<String> = Vec::new();
    let mut pos = 0usize;
    loop {
        let seg_slice = &rest[pos..];
        let seg_len: usize = seg_slice
            .chars()
            .take_while(|c| is_cn_int_char(*c) || c.is_ascii_digit())
            .map(char::len_utf8)
            .sum();
        if seg_len == 0 {
            break;
        }
        let seg_raw = &seg_slice[..seg_len];
        let parsed = parse_cn_version_segment(seg_raw)?;
        parts.push(parsed);
        pos += seg_len;
        if let Some(after_dot) = rest[pos..].strip_prefix('点') {
            let next_ok = after_dot
                .chars()
                .next()
                .is_some_and(|c| is_cn_int_char(c) || c.is_ascii_digit());
            if next_ok {
                pos += '点'.len_utf8();
                continue;
            }
        }
        break;
    }

    // Require >= 3 segments (two dots) unconditionally, or >= 2 segments when explicitly version-prefixed.
    let ok = parts.len() >= 3 || (has_ver_prefix && parts.len() == 2);
    if !ok {
        return None;
    }
    // Avoid matching clock expressions ending in 分/秒/半/刻.
    if rest[pos..].starts_with(['分', '秒', '半', '刻']) {
        return None;
    }
    // Require ASCII/digits not to immediately follow in a way that merges an unrelated token.
    Some((start + pos, parts.join(".")))
}

/// Match explicit-meridiem times (`下午三点半` -> `15:30`, `早上八点半` -> `08:30`, `上午九点` -> `09:00`).
/// Never matches bare times without an explicit meridiem prefix!
fn try_match_explicit_meridiem_time(text: &str, start: usize) -> Option<(usize, String)> {
    const MERIDIEMS: &[(&str, i8)] = &[
        ("下午", 12),
        ("傍晚", 12),
        ("晚上", 12),
        ("晚间", 12),
        ("午后", 12),
        ("中午", 0), // special-cased below: 1..=2 -> +12, 12 -> 12
        ("上午", 0),
        ("早上", 0),
        ("早晨", 0),
        ("清晨", 0),
        ("凌晨", -1), // special-cased: 12 -> 00
    ];

    let rest = &text[start..];
    let (meridiem, offset) = MERIDIEMS
        .iter()
        .copied()
        .find(|(m, _)| rest.starts_with(m))?;
    let after_m = &rest[meridiem.len()..];
    let ws_len: usize = after_m
        .chars()
        .take_while(|c| *c == ' ')
        .map(char::len_utf8)
        .sum();
    let num_slice = &after_m[ws_len..];

    let h_len: usize = num_slice
        .chars()
        .take_while(|c| is_cn_int_char(*c) || c.is_ascii_digit())
        .map(char::len_utf8)
        .sum();
    if h_len == 0 {
        return None;
    }
    let h_raw = &num_slice[..h_len];
    let raw_hour = h_raw
        .parse::<u64>()
        .ok()
        .or_else(|| parse_cn_int_strict(h_raw))?;
    if raw_hour > 23 {
        return None;
    }

    let after_h = &num_slice[h_len..];
    let after_dian = after_h.strip_prefix('点')?;
    let mut consumed = meridiem.len() + ws_len + h_len + '点'.len_utf8();
    let minute: u64;

    if let Some(after_half) = after_dian.strip_prefix('半') {
        minute = 30;
        consumed += '半'.len_utf8();
        let _ = after_half;
    } else if after_dian.starts_with("一刻") {
        minute = 15;
        consumed += "一刻".len();
    } else if after_dian.starts_with("三刻") {
        minute = 45;
        consumed += "三刻".len();
    } else if let Some(after_zheng) = after_dian.strip_prefix('整') {
        minute = 0;
        consumed += '整'.len_utf8();
        let _ = after_zheng;
    } else {
        // Optional minutes (digits or Chinese int 0..=59, with optional trailing `分`).
        let m_len: usize = after_dian
            .chars()
            .take_while(|c| is_cn_int_char(*c) || c.is_ascii_digit())
            .map(char::len_utf8)
            .sum();
        if m_len > 0 {
            let m_raw = &after_dian[..m_len];
            let parsed_m = if m_raw.chars().all(|c| c.is_ascii_digit()) {
                m_raw.parse::<u64>().ok()
            } else if m_raw.chars().all(|c| cn_seq_digit_char(c).is_some()) && m_raw.chars().count() == 2 {
                m_raw
                    .chars()
                    .filter_map(cn_seq_digit_char)
                    .collect::<String>()
                    .parse::<u64>()
                    .ok()
            } else {
                parse_cn_int_strict(m_raw)
            };
            if let Some(m) = parsed_m.filter(|&m| m <= 59) {
                minute = m;
                consumed += m_len;
                if after_dian[m_len..].starts_with('分')
                    && !after_dian[m_len..].starts_with("分钟")
                {
                    consumed += '分'.len_utf8();
                }
            } else {
                return None;
            }
        } else {
            minute = 0;
        }
    }

    let hour24 = match (meridiem, offset) {
        ("中午", _) => {
            if (1..=5).contains(&raw_hour) {
                raw_hour + 12
            } else {
                raw_hour
            }
        }
        ("凌晨", _) => {
            if raw_hour == 12 {
                0
            } else {
                raw_hour
            }
        }
        (_, 12) => {
            if (1..=11).contains(&raw_hour) {
                raw_hour + 12
            } else {
                raw_hour
            }
        }
        _ => raw_hour,
    };
    if hour24 > 23 {
        return None;
    }

    Some((start + consumed, format!("{hour24:02}:{minute:02}")))
}

/// Match model specs like `一点七B` -> `1.7B`, `四 B` -> `4B`, `2b` -> `2B`.
fn try_match_model_spec(text: &str, start: usize) -> Option<(usize, String)> {
    let rest = &text[start..];
    let prev = prev_char(text, start);
    if prev.is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }

    // Lowercase ASCII spec unit: `2b` -> `2B`, `1.7b` -> `1.7B`, `4g` -> `4G`? Keep `b` safe like domain/text.rs.
    let num_ascii_len: usize = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .map(char::len_utf8)
        .sum();
    if num_ascii_len > 0 {
        let num_str = &rest[..num_ascii_len];
        if !num_str.ends_with('.') && num_str.parse::<f64>().is_ok() {
            let tail = &rest[num_ascii_len..];
            if let Some(after_b) = tail.strip_prefix('b') {
                if after_b
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_ascii_alphanumeric())
                {
                    return Some((start + num_ascii_len + 1, format!("{num_str}B")));
                }
            }
        }
        return None;
    }

    // Chinese decimal + spec unit (`一点七B` -> `1.7B`, `零点六B` -> `0.6B`).
    let int_len: usize = rest
        .chars()
        .take_while(|c| is_cn_int_char(*c))
        .map(char::len_utf8)
        .sum();
    if int_len == 0 {
        return None;
    }
    let int_val = parse_cn_int_strict(&rest[..int_len])?;
    let mut pos = int_len;
    let mut num_out = int_val.to_string();
    let mut is_decimal = false;
    if let Some(after_dot) = rest[pos..].strip_prefix('点') {
        let frac_len: usize = after_dot
            .chars()
            .take_while(|c| cn_seq_digit_char(*c).is_some())
            .map(char::len_utf8)
            .sum();
        if frac_len > 0 {
            let frac: String = after_dot[..frac_len]
                .chars()
                .filter_map(cn_seq_digit_char)
                .collect();
            num_out.push('.');
            num_out.push_str(&frac);
            pos += '点'.len_utf8() + frac_len;
            is_decimal = true;
        }
    }

    let after_num = &rest[pos..];
    let ws_len: usize = after_num
        .chars()
        .take_while(|c| *c == ' ')
        .map(char::len_utf8)
        .sum();
    let unit_tail = &after_num[ws_len..];

    for multi in ["GB", "MB", "KB", "TB", "GHz", "MHz", "Hz", "ms"] {
        if let Some(after_u) = unit_tail.strip_prefix(multi) {
            if after_u
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric())
                && (is_decimal || int_val >= 1)
            {
                return Some((start + pos + ws_len + multi.len(), format!("{num_out}{multi}")));
            }
        }
    }

    let unit_ch = unit_tail.chars().next()?;
    if matches!(unit_ch, 'b' | 'B' | 'm' | 'M' | 'g' | 'G' | 'k' | 'K' | 't' | 'T')
        && next_char(unit_tail, unit_ch.len_utf8()).is_none_or(|c| !c.is_ascii_alphanumeric())
        && (is_decimal || int_val >= 2 || matches!(unit_ch, 'b' | 'B' | 'g' | 'G' | 'm' | 'M'))
        && !((unit_ch == 't' || unit_ch == 'T') && ws_len > 0)
    {
        return Some((
            start + pos + ws_len + unit_ch.len_utf8(),
            format!("{num_out}{}", unit_ch.to_ascii_uppercase()),
        ));
    }

    None
}

/// Match spoken digit sequences (phone numbers, verification codes, IDs), preserving leading zeros.
fn try_match_digit_sequence(text: &str, start: usize) -> Option<(usize, String)> {
    let rest = &text[start..];
    let seq_len: usize = rest
        .chars()
        .take_while(|c| cn_seq_digit_char(*c).is_some())
        .map(char::len_utf8)
        .sum();
    if seq_len == 0 {
        return None;
    }
    let seq_str = &rest[..seq_len];
    let char_count = seq_str.chars().count();
    if char_count < 4 {
        return None;
    }
    // Reject if immediately followed by scale chars (`万`/`千`/`百`/`十`/`点`).
    if rest[seq_len..].starts_with(['十', '百', '千', '万', '亿', '点']) {
        return None;
    }

    const SEQ_PREFIXES: &[&str] = &[
        "手机号", "手机", "电话号码", "电话", "号码", "验证码", "编号", "工号", "卡号", "单号",
        "订单号", "学号", "房号", "账号", "密码", "尾号", "分机号", "分机", "座机", "传真",
        "是", "为", "：", ":",
    ];
    let before = text[..start].trim_end();
    let has_prefix = SEQ_PREFIXES.iter().any(|p| before.ends_with(p));
    if char_count >= 6 || (has_prefix && char_count >= 4) {
        let digits: String = seq_str.chars().filter_map(cn_seq_digit_char).collect();
        return Some((start + seq_len, digits));
    }
    None
}

/// Match Chinese decimals like `三点一四一五九` -> `3.14159`, `零点二二` -> `0.22`.
fn try_match_cn_decimal(text: &str, start: usize) -> Option<(usize, String)> {
    let rest = &text[start..];
    let int_len: usize = rest
        .chars()
        .take_while(|c| is_cn_int_char(*c))
        .map(char::len_utf8)
        .sum();
    if int_len == 0 {
        return None;
    }
    let int_str = &rest[..int_len];
    let int_val = parse_cn_int_strict(int_str)?;
    let after_int = &rest[int_len..];
    let after_dot = after_int.strip_prefix('点')?;
    let frac_len: usize = after_dot
        .chars()
        .take_while(|c| cn_seq_digit_char(*c).is_some())
        .map(char::len_utf8)
        .sum();
    if frac_len == 0 {
        return None;
    }
    let after_frac = &after_dot[frac_len..];
    // Never treat clock expressions or dotted versions as plain decimals.
    if after_frac.starts_with(['分', '秒', '半', '刻', '钟', '点']) {
        return None;
    }
    // Guard against bare spoken clock times like "八点零五开会" or "九点十五出发".
    if (1..=23).contains(&int_val) && after_dot[..frac_len].chars().count() == 2 {
        const CLOCK_CUES: &[&str] = &[
            "开会", "出发", "集合", "上班", "下班", "上课", "下课", "起床", "睡觉", "会议",
            "航班", "高铁", "火车", "直播", "到",
        ];
        let starts_zero = after_dot.starts_with('零') || after_dot.starts_with('〇');
        let has_decimal_unit_or_verb = ["下降", "上升", "元", "倍", "%", "B", "G", "M"]
            .iter()
            .any(|p| after_frac.starts_with(p));
        if (starts_zero && !text[..start].ends_with("从") && !has_decimal_unit_or_verb)
            || CLOCK_CUES.iter().any(|cue| after_frac.starts_with(cue))
        {
            return None;
        }
    }
    // Guard against "一点一滴" or "第..." ordinals.
    if prev_char(text, start) == Some('第') {
        return None;
    }
    let frac: String = after_dot[..frac_len]
        .chars()
        .filter_map(cn_seq_digit_char)
        .collect();
    let end = start + int_len + '点'.len_utf8() + frac_len;
    Some((end, format!("{int_val}.{frac}")))
}

/// Match Chinese integer quantities & money (`一千二百五十个人` -> `1,250个人`, `一万二千三百四十五元` -> `12,345元`).
fn try_match_cn_quantity(
    text: &str,
    start: usize,
    thousands_sep: bool,
) -> Option<(usize, String)> {
    let rest = &text[start..];
    let int_len: usize = rest
        .chars()
        .take_while(|c| is_cn_int_char(*c))
        .map(char::len_utf8)
        .sum();
    if int_len == 0 {
        return None;
    }
    let cn_span = &rest[..int_len];
    let after = &rest[int_len..];

    // Never touch ordinals ("第一阶段") or weekdays ("周三", "星期五", "礼拜二").
    let prev = prev_char(text, start);
    if matches!(prev, Some('第' | '周' | '拜'))
        || text[..start].ends_with("星期")
        || text[..start].ends_with("礼拜")
    {
        return None;
    }
    // Never touch numerals immediately attached to `点` (times/decimals/versions) or `月`/`日`/`号` (handled as dates).
    if after.starts_with(['点', '十', '百', '千', '万', '亿']) {
        return None;
    }
    // Never touch bare magnitude idioms without a leading digit ("百万元", "千万元", "亿元", "百人").
    if cn_span.starts_with(['百', '千', '万', '亿']) {
        return None;
    }
    let val = parse_cn_int_strict(cn_span)?;
    // Keep bare single "一" classifier untouched ("一个人", "一朵云", "一个表格").
    if val <= 1 {
        return None;
    }

    // Check explicit multi-char & single-char units.
    const MULTI_UNITS: &[&str] = &[
        "个人", "万元", "亿元", "块钱", "阶段", "分钟", "小时", "毫秒", "美元", "美金", "港币",
        "日元", "厘米", "毫米", "公里", "千克", "毫升", "百分点",
    ];
    const LIST_INTRO_TAILS: &[&str] = &[
        "个问题", "个方案", "个建议", "个原因", "个方面", "个要点", "个步骤", "个需求", "个目标",
        "个任务", "个选项", "个重点", "个条件", "个理由", "个部分", "个环节", "个地方",
    ];
    const SINGLE_UNITS: &[char] = &[
        '位', '种', '步', '级', '层', '页', '行', '字', '秒', '天', '周', '岁', '元', '块', '倍',
        '个', '条', '项', '次', '台', '套', '款', '组', '份', '篇', '张', '人', '件', '箱', '批',
        '单', '米', '克', '升', '斤', '吨', '折', '名', '户', '家', '辆', '架', '艘', '套',
    ];

    // Preserve natural list introducers like "我有三个问题：" for Scenario 14.
    if val <= 9 && LIST_INTRO_TAILS.iter().any(|t| after.starts_with(t)) {
        return None;
    }

    let has_multi_unit = MULTI_UNITS.iter().any(|u| after.starts_with(u));
    let has_single_unit = !has_multi_unit
        && after
            .chars()
            .next()
            .is_some_and(|c| SINGLE_UNITS.contains(&c));

    // Guard against bare adverb "千万" / "百" / "万" without explicit unit when standalone small phrase.
    let has_scale_char = cn_span
        .chars()
        .any(|c| matches!(c, '十' | '百' | '千' | '万' | '亿'));
    if cn_span == "千万" && !has_multi_unit && !has_single_unit {
        return None;
    }
    if val >= 10 && (has_multi_unit || has_single_unit || has_scale_char) {
        // Avoid converting "十几"/"几十"/"几百"/"几千" approximate idioms or "两三" ranges.
        if prev.is_some_and(|c| c == '几') || after.starts_with(['几', '多', '来']) && !has_multi_unit && !has_single_unit {
            return None;
        }
        return Some((start + int_len, format_u64(val, thousands_sep)));
    }
    if (2..=9).contains(&val) && (has_multi_unit || has_single_unit) {
        // Protect "两个月" -> wait, `个` is fine except "三个问题" (handled above).
        // Avoid converting single-char "三" in "三点" (handled above) or "两下" (not in SINGLE_UNITS).
        if after.starts_with("个月") {
            return Some((start + int_len, format_u64(val, thousands_sep)));
        }
        return Some((start + int_len, format_u64(val, thousands_sep)));
    }
    None
}

fn apply_itn(
    text: &str,
    locked: &[Range<usize>],
    thousands_sep: bool,
    enable_24h_time: bool,
) -> (String, Vec<Range<usize>>, Vec<AppliedEdit>) {
    let has_cn_num = text.chars().any(is_cn_int_char);
    let has_ascii_digit = text.bytes().any(|b| b.is_ascii_digit());
    if !has_cn_num && !has_ascii_digit {
        return (text.to_string(), locked.to_vec(), Vec::new());
    }
    let idioms = if has_cn_num {
        collect_protected_idiom_ranges(text)
    } else {
        Vec::new()
    };
    let mut replacements: Vec<(usize, usize, String, AppliedEdit)> = Vec::new();
    let mut i = 0usize;
    let bytes = text.as_bytes();

    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 && !b.is_ascii_digit() {
            i += 1;
            continue;
        }
        let ch = text[i..].chars().next().expect("non-empty slice");
        let is_cn_num = b >= 0x80 && is_cn_int_char(ch);
        let is_meridiem_lead = enable_24h_time
            && b >= 0x80
            && matches!(ch, '下' | '傍' | '晚' | '午' | '中' | '上' | '早' | '清' | '凌');
        let is_digit = b.is_ascii_digit();
        if !is_cn_num && !is_meridiem_lead && !is_digit {
            i += ch.len_utf8();
            continue;
        }
        if overlaps_any(locked, i, i + ch.len_utf8()) || overlaps_any(&idioms, i, i + ch.len_utf8())
        {
            i += ch.len_utf8();
            continue;
        }

        // 1. Percentages (`百分之九十三点五` -> `93.5%`).
        if ch == '百' {
            if let Some((end, rep)) = try_match_percent(text, i) {
                if !overlaps_any(locked, i, end) && !overlaps_any(&idioms, i, end) {
                    replacements.push((
                        i,
                        end,
                        rep.clone(),
                        AppliedEdit {
                            scenario_id: 13,
                            op: EditOpKind::Replace,
                            old_text: text[i..end].to_string(),
                            new_text: rep,
                            reason: "itn_percent".to_string(),
                        },
                    ));
                    i = end;
                    continue;
                }
            }
        }

        // 2. Spoken dates (`二零二六年十二月二十九日` -> `2026年12月29日`).
        if is_cn_num {
            if let Some((end, rep)) = try_match_spoken_date(text, i) {
                if !overlaps_any(locked, i, end) && !overlaps_any(&idioms, i, end) {
                    replacements.push((
                        i,
                        end,
                        rep.clone(),
                        AppliedEdit {
                            scenario_id: 13,
                            op: EditOpKind::Replace,
                            old_text: text[i..end].to_string(),
                            new_text: rep,
                            reason: "itn_date".to_string(),
                        },
                    ));
                    i = end;
                    continue;
                }
            }
        }

        // 3. Explicit-meridiem 24h times (`下午三点半` -> `15:30`). Bare times untouched!
        if is_meridiem_lead {
            if let Some((end, rep)) = try_match_explicit_meridiem_time(text, i) {
                if !overlaps_any(locked, i, end) && !overlaps_any(&idioms, i, end) {
                    replacements.push((
                        i,
                        end,
                        rep.clone(),
                        AppliedEdit {
                            scenario_id: 13,
                            op: EditOpKind::Replace,
                            old_text: text[i..end].to_string(),
                            new_text: rep,
                            reason: "itn_time_24h".to_string(),
                        },
                    ));
                    i = end;
                    continue;
                }
            }
        }

        // 4. Dotted versions (`版本零点九点七` -> `版本0.9.7`, `一点二点三` -> `1.2.3`, `V零点二` -> `V0.2`).
        if is_cn_num {
            if let Some((end, rep)) = try_match_dotted_version(text, i) {
                if !overlaps_any(locked, i, end) && !overlaps_any(&idioms, i, end) {
                    replacements.push((
                        i,
                        end,
                        rep.clone(),
                        AppliedEdit {
                            scenario_id: 13,
                            op: EditOpKind::Replace,
                            old_text: text[i..end].to_string(),
                            new_text: rep,
                            reason: "itn_version".to_string(),
                        },
                    ));
                    i = end;
                    continue;
                }
            }
        }

        // 5. Model specs (`一点七B` -> `1.7B`, `四 B` -> `4B`, `2b` -> `2B`).
        if is_cn_num || is_digit {
            if let Some((end, rep)) = try_match_model_spec(text, i) {
                if !overlaps_any(locked, i, end) && !overlaps_any(&idioms, i, end) {
                    let old = &text[i..end];
                    if old != rep {
                        replacements.push((
                            i,
                            end,
                            rep.clone(),
                            AppliedEdit {
                                scenario_id: 13,
                                op: EditOpKind::Replace,
                                old_text: old.to_string(),
                                new_text: rep,
                                reason: "itn_model_spec".to_string(),
                            },
                        ));
                        i = end;
                        continue;
                    }
                }
            }
        }

        // 6. Digit sequences / phone numbers (`手机号一三八零零零零一二三四` -> `手机号13800001234`).
        if is_cn_num {
            if let Some((end, rep)) = try_match_digit_sequence(text, i) {
                if !overlaps_any(locked, i, end) && !overlaps_any(&idioms, i, end) {
                    replacements.push((
                        i,
                        end,
                        rep.clone(),
                        AppliedEdit {
                            scenario_id: 13,
                            op: EditOpKind::Replace,
                            old_text: text[i..end].to_string(),
                            new_text: rep,
                            reason: "itn_digit_seq".to_string(),
                        },
                    ));
                    i = end;
                    continue;
                }
            }
        }

        // 7. Decimals (`三点一四一五九` -> `3.14159`, `零点二二` -> `0.22`).
        if is_cn_num {
            if let Some((end, rep)) = try_match_cn_decimal(text, i) {
                if !overlaps_any(locked, i, end) && !overlaps_any(&idioms, i, end) {
                    replacements.push((
                        i,
                        end,
                        rep.clone(),
                        AppliedEdit {
                            scenario_id: 13,
                            op: EditOpKind::Replace,
                            old_text: text[i..end].to_string(),
                            new_text: rep,
                            reason: "itn_decimal".to_string(),
                        },
                    ));
                    i = end;
                    continue;
                }
            }
        }

        // 8. Chinese integer quantities & money (`一千二百五十个人` -> `1,250个人`, `一万二千三百四十五元` -> `12,345元`).
        if is_cn_num {
            if let Some((end, rep)) = try_match_cn_quantity(text, i, thousands_sep) {
                if !overlaps_any(locked, i, end) && !overlaps_any(&idioms, i, end) {
                    replacements.push((
                        i,
                        end,
                        rep.clone(),
                        AppliedEdit {
                            scenario_id: 13,
                            op: EditOpKind::Replace,
                            old_text: text[i..end].to_string(),
                            new_text: rep,
                            reason: "itn_quantity".to_string(),
                        },
                    ));
                    i = end;
                    continue;
                }
            }
        }

        i += ch.len_utf8();
    }

    apply_replacements(text, locked, replacements)
}

// ============================================================================
// Scenario 14b: Structured Spoken List Formatting
// ============================================================================

const ORDINAL_NUMS: &[(usize, &[&str])] = &[
    (1, &["一", "1"]),
    (2, &["二", "2"]),
    (3, &["三", "3"]),
    (4, &["四", "4"]),
    (5, &["五", "5"]),
    (6, &["六", "6"]),
];

const LIST_NOUNS: &[&str] = &[
    "个问题", "个建议", "个方案", "个原因", "个方面", "个要点", "个步骤", "个需求", "个目标",
    "个任务", "个条件", "个重点", "个想法", "个选项", "个要求", "个地方", "个部分", "个环节",
    "项", "条", "点", "步",
];

struct ListMarkerHit {
    start: usize,
    end: usize,
    noun: &'static str,
}

fn match_list_marker_at(text: &str, start: usize, expected_ord: usize) -> Option<ListMarkerHit> {
    let rest = &text[start..];
    let after_di = rest.strip_prefix('第')?;
    let &(_, num_forms) = ORDINAL_NUMS.iter().find(|(o, _)| *o == expected_ord)?;
    for &nf in num_forms {
        if let Some(after_num) = after_di.strip_prefix(nf) {
            for &noun in LIST_NOUNS {
                if let Some(after_noun) = after_num.strip_prefix(noun) {
                    let mut consumed = '第'.len_utf8() + nf.len() + noun.len();
                    for link in ["就是", "在于", "是", "为", "：", ":", "，", ",", "、"] {
                        if let Some(rem) = after_noun.strip_prefix(link) {
                            consumed += link.len();
                            let ws_len: usize = rem
                                .chars()
                                .take_while(|c| *c == ' ')
                                .map(char::len_utf8)
                                .sum();
                            consumed += ws_len;
                            break;
                        }
                    }
                    let ws_after: usize = rest[consumed..]
                        .chars()
                        .take_while(|c| *c == ' ')
                        .map(char::len_utf8)
                        .sum();
                    consumed += ws_after;
                    return Some(ListMarkerHit {
                        start,
                        end: start + consumed,
                        noun,
                    });
                }
            }
        }
    }
    None
}

fn split_trailing_prose(last_item: &str) -> (&str, Option<&str>) {
    // Prefer explicit sentence-ending boundary inside the last item.
    for (idx, ch) in last_item.char_indices() {
        if matches!(ch, '。' | '？' | '！' | '?' | '!') {
            let after = last_item[idx + ch.len_utf8()..].trim();
            if !after.is_empty() {
                return (last_item[..idx + ch.len_utf8()].trim(), Some(after));
            }
        }
    }

    // Without explicit punctuation, split on common wrap-up / question openers after >= 2 chars.
    const TAIL_OPENERS: &[&str] = &[
        "你觉得", "你们觉得", "大家觉得", "请问", "你怎么看", "你认为", "你帮我", "麻烦你",
        "麻烦大家", "帮忙", "帮我分析", "帮我看看", "应该怎么", "该怎么", "怎么解决", "怎么办",
        "请给", "请帮",
    ];
    let mut best_pos: Option<usize> = None;
    for opener in TAIL_OPENERS {
        if let Some(pos) = last_item.find(opener) {
            if last_item[..pos].chars().count() >= 2 {
                best_pos = Some(best_pos.map_or(pos, |cur| cur.min(pos)));
            }
        }
    }
    if let Some(pos) = best_pos {
        let head = last_item[..pos].trim_end_matches(['，', ',', '、', '；', ';', ' ']);
        let tail = last_item[pos..].trim();
        if !head.is_empty() && !tail.is_empty() {
            return (head, Some(tail));
        }
    }
    (last_item.trim(), None)
}

fn looks_like_question(s: &str) -> bool {
    if s.ends_with('？') || s.ends_with('?') {
        return true;
    }
    const Q_CUES: &[&str] = &[
        "怎么", "如何", "为什么", "为何", "哪", "多少", "吗", "呢", "能不能", "可以吗",
        "好不好", "对不对", "行不行", "是不是", "有没有", "觉得应该", "你认为", "怎么看",
    ];
    Q_CUES.iter().any(|c| s.contains(c))
}

fn ends_with_terminal_punct(s: &str) -> bool {
    s.chars()
        .last()
        .is_some_and(|c| matches!(c, '。' | '？' | '！' | '?' | '!' | '；' | ';'))
}

fn apply_structured_list(
    text: &str,
    locked: &[Range<usize>],
    style: PunctuationStyle,
) -> (String, Vec<AppliedEdit>) {
    // Fast gate: structured lists always start with ordinal marker `第`.
    if !text.contains('第') {
        return (text.to_string(), Vec::new());
    }

    // Find first `第一<noun>` outside locked ranges.
    let mut markers: Vec<ListMarkerHit> = Vec::new();
    let mut search = 0usize;
    let mut chosen_noun: Option<&'static str> = None;

    while search < text.len() {
        let ch = text[search..].chars().next().expect("non-empty");
        if ch == '第' && !overlaps_any(locked, search, search + ch.len_utf8()) {
            if let Some(hit) = match_list_marker_at(text, search, 1) {
                if !overlaps_any(locked, hit.start, hit.end) {
                    chosen_noun = Some(hit.noun);
                    search = hit.end;
                    markers.push(hit);
                    break;
                }
            }
        }
        search += ch.len_utf8();
    }

    let Some(noun) = chosen_noun else {
        return (text.to_string(), Vec::new());
    };

    // Find consecutive ordinals 2, 3, ... using the same noun family.
    let mut expected = 2usize;
    while search < text.len() && expected <= 6 {
        let ch = text[search..].chars().next().expect("non-empty");
        if ch == '第' && !overlaps_any(locked, search, search + ch.len_utf8()) {
            if let Some(hit) = match_list_marker_at(text, search, expected) {
                if hit.noun == noun && !overlaps_any(locked, hit.start, hit.end) {
                    search = hit.end;
                    markers.push(hit);
                    expected += 1;
                    continue;
                }
            }
        }
        search += ch.len_utf8();
    }

    if markers.len() < 2 {
        return (text.to_string(), Vec::new());
    }

    // Validate each item has non-empty content.
    let mut items: Vec<String> = Vec::with_capacity(markers.len());
    for idx in 0..markers.len() {
        let content_start = markers[idx].end;
        let content_end = markers
            .get(idx + 1)
            .map_or(text.len(), |next| next.start);
        let raw_item = text[content_start..content_end]
            .trim()
            .trim_end_matches(['，', ',', '、', '；', ';']);
        if raw_item.is_empty() {
            return (text.to_string(), Vec::new());
        }
        items.push(raw_item.to_string());
    }

    let intro_raw = text[..markers[0].start]
        .trim()
        .trim_end_matches(['，', ',', '、', '。', '；', ';']);
    let last_item_raw = items.pop().expect("len >= 2");
    let (last_item_core, trailing_opt) = split_trailing_prose(&last_item_raw);
    items.push(last_item_core.to_string());

    let use_sentence_periods = style != PunctuationStyle::CasualNoPeriod
        && (!intro_raw.is_empty() || trailing_opt.is_some() || items.iter().any(|s| s.chars().count() >= 5));

    let mut edits = Vec::with_capacity(markers.len() + 2);
    let mut out = String::with_capacity(text.len() + 16);
    if !intro_raw.is_empty() {
        out.push_str(intro_raw);
        if !intro_raw.ends_with(['：', ':']) {
            out.push('：');
        }
        out.push_str("\n\n");
    }

    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let bullet = format!("{}. ", idx + 1);
        edits.push(AppliedEdit {
            scenario_id: 14,
            op: EditOpKind::Replace,
            old_text: text[markers[idx].start..markers[idx].end].to_string(),
            new_text: bullet.clone(),
            reason: "structured_list_marker".to_string(),
        });
        let cleaned = item.trim().trim_end_matches(['，', ',', '、']);
        out.push_str(&bullet);
        out.push_str(cleaned);
        if use_sentence_periods && !ends_with_terminal_punct(cleaned) {
            out.push('。');
        }
    }

    if let Some(trailing) = trailing_opt {
        let t = trailing.trim();
        if !t.is_empty() {
            if !intro_raw.is_empty() {
                out.push_str("\n\n");
            } else {
                out.push('\n');
            }
            out.push_str(t);
            if !ends_with_terminal_punct(t) {
                if looks_like_question(t) {
                    out.push('？');
                    edits.push(AppliedEdit {
                        scenario_id: 14,
                        op: EditOpKind::Insert,
                        old_text: String::new(),
                        new_text: "？".to_string(),
                        reason: "structured_list_trailing_qmark".to_string(),
                    });
                } else if use_sentence_periods {
                    out.push('。');
                }
            }
        }
    }

    (out, edits)
}

fn needs_punct_tidy(input: &str) -> bool {
    let mut prev = None;
    for ch in input.chars() {
        if matches!(
            (prev, ch),
            (Some('，'), '，' | '。' | '？' | '！' | '：' | '\n')
                | (Some('、'), '、')
                | (Some('。'), '。' | '，' | '：')
                | (Some('？'), '？' | '，')
                | (Some('！'), '！' | '，')
                | (Some(' '), '；' | '，' | '。' | '！' | '？' | '：' | '\n')
                | (Some('《'), '》')
        ) {
            return true;
        }
        prev = Some(ch);
    }
    input.starts_with(['，', ',', '、', '。', '；', ';', ' ']) || input.ends_with(' ')
}

fn is_cjk_ideograph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

/// WeChat-style parenthetical aside formatting for `特别是` extensions:
/// - `前半句，特别是补充内容。` -> `前半句（特别是补充内容）。`
/// - `前半句，特别是补充内容，后半句。` -> `前半句（特别是补充内容），后半句。`
/// Strictly guards quoted/meta mentions (`说“特别是”这3个字`), already-parenthesized text,
/// sentence-initial `特别是`, and overly long multi-sentence spans.
fn apply_parenthetical_aside(
    text: &str,
    locked: &[Range<usize>],
) -> (String, Vec<Range<usize>>, Vec<AppliedEdit>) {
    if !text.contains("特别是") {
        return (text.to_string(), locked.to_vec(), Vec::new());
    }

    let mut replacements: Vec<(usize, usize, String, AppliedEdit)> = Vec::new();
    let mut scan = 0usize;

    while let Some(rel) = text[scan..].find("特别是") {
        let kw_start = scan + rel;
        let kw_end = kw_start + "特别是".len();
        scan = kw_end;

        if overlaps_any(locked, kw_start, kw_end) {
            continue;
        }

        let before = &text[..kw_start];
        let after = &text[kw_end..];

        // Guard: already inside parentheses (`（...` or `(...`).
        let open_cn = before.matches('（').count();
        let close_cn = before.matches('）').count();
        let open_en = before.matches('(').count();
        let close_en = before.matches(')').count();
        if open_cn > close_cn || open_en > close_en {
            continue;
        }

        // Guard: meta-discussion about the phrase itself (`说“特别是”这3个字`, `特别是这个词`).
        const META_AFTER: &[&str] = &[
            "这3个字", "这三个字", "这几个字", "三个字", "3个字", "这个词", "两个字",
            "的时候", "意思", "是什么意思", "怎么用", "怎么写", "这三字",
        ];
        if META_AFTER.iter().any(|m| after.starts_with(m)) {
            continue;
        }

        // Check preceding main clause and optional comma/pause separator.
        let before_trim_ws = before.trim_end_matches(' ');
        let (sep_start, main_before) = if let Some(sep) = before_trim_ws
            .chars()
            .next_back()
            .filter(|c| matches!(c, '，' | ',' | '、'))
        {
            let s = before_trim_ws.len() - sep.len_utf8();
            (Some(s), &before_trim_ws[..s])
        } else {
            (None, before_trim_ws)
        };

        // Must attach to a real preceding clause within the same sentence (>= 4 chars with sep, >= 5 without).
        let main_clause_start = main_before
            .rfind(['。', '！', '？', '!', '?', '；', ';', '\n'])
            .map(|i| i + main_before[i..].chars().next().map(char::len_utf8).unwrap_or(1))
            .unwrap_or(0);
        let main_clause = main_before[main_clause_start..].trim();
        let min_main_len = if sep_start.is_some() { 4 } else { 5 };
        if main_clause.chars().count() < min_main_len {
            continue;
        }
        if main_before.ends_with(['：', ':', '（', '(', '“', '"', '「']) {
            continue;
        }
        if sep_start.is_none()
            && main_before
                .chars()
                .next_back()
                .is_some_and(|c| matches!(c, '不' | '非' | '没' | '说' | '叫' | '打' | '写' | '加' | '删' | '的' | '在' | '对' | '向'))
        {
            continue;
        }

        // Locate end of the `特别是...` aside clause (stop at clause/sentence punctuation or newline).
        let aside_rel_end = after
            .find(['，', ',', '。', '！', '？', '!', '?', '；', ';', '\n', '）', ')'])
            .unwrap_or(after.len());
        let aside_end = kw_end + aside_rel_end;
        let aside_body = after[..aside_rel_end].trim();
        let body_chars = aside_body.chars().count();
        if !(2..=45).contains(&body_chars)
            || aside_body.contains(['（', '）', '(', ')', '“', '”', '"'])
        {
            continue;
        }
        // Guard against overlapping locked spans right across the boundary? Inside locked spans (e.g. a filename or number)
        // is actually fine as long as the span lies wholly inside `kw_start..aside_end`.
        let rep_start = sep_start.unwrap_or(kw_start);
        if locked.iter().any(|r| {
            (r.start < rep_start && rep_start < r.end) || (r.start < aside_end && aside_end < r.end)
        }) {
            continue;
        }

        let inner = text[kw_start..aside_end].trim();
        let rep = format!("（{inner}）");
        let old = text[rep_start..aside_end].to_string();
        replacements.push((
            rep_start,
            aside_end,
            rep.clone(),
            AppliedEdit {
                scenario_id: 14,
                op: EditOpKind::Replace,
                old_text: old,
                new_text: rep,
                reason: "scenario14:parenthetical_aside(特别是)".to_string(),
            },
        ));
        scan = aside_end;
    }

    apply_replacements(text, locked, replacements)
}

/// Inserts a single space between CJK ideographs and multi-letter Latin words (`[A-Za-z]{2,}`),
/// while strictly preserving locked identifiers (`v0.9.7`, `main.rs`, URLs, paths, quotes),
/// digit-unit tokens (`1.7B模型`, `4B模型`, `16G内存`), and single-letter compounds (`A股`, `B站`).
fn apply_cjk_latin_spacing(
    text: &str,
    locked: &[Range<usize>],
) -> (String, Vec<Range<usize>>, Vec<AppliedEdit>) {
    if text.is_ascii() {
        return (text.to_string(), locked.to_vec(), Vec::new());
    }
    let touches_lock = |boundary: usize| -> bool {
        locked
            .iter()
            .any(|r| r.start <= boundary && boundary <= r.end)
    };
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let n = chars.len();
    let mut insert_positions: Vec<usize> = Vec::new();

    let mut i = 0usize;
    while i < n {
        if !chars[i].1.is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let run_start = i;
        while i < n && chars[i].1.is_ascii_alphabetic() {
            i += 1;
        }
        let run_end = i;
        let run_len = run_end - run_start;
        // Require >= 2 contiguous ASCII letters so single-letter units (`1.7B模型`, `A股`, `B站`) stay untouched.
        if run_len < 2 {
            continue;
        }
        let start_byte = chars[run_start].0;
        let end_byte = chars.get(run_end).map(|x| x.0).unwrap_or(text.len());

        // Left boundary: CJK followed immediately by Latin word.
        let prev_is_cjk_numeral = run_start > 0
            && matches!(
                chars[run_start - 1].1,
                '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
            );
        let starts_unit_upper = matches!(chars[run_start].1, 'T' | 'G' | 'M' | 'K' | 'B');
        if run_start > 0
            && is_cjk_ideograph(chars[run_start - 1].1)
            && !(prev_is_cjk_numeral && starts_unit_upper)
            && !touches_lock(start_byte)
        {
            insert_positions.push(start_byte);
        }
        // Right boundary: Latin word (not preceded by digit/dot like `v2.0rc`) followed immediately by CJK.
        let preceded_by_digit_or_dot =
            run_start > 0 && (chars[run_start - 1].1.is_ascii_digit() || chars[run_start - 1].1 == '.');
        if !preceded_by_digit_or_dot
            && run_end < n
            && is_cjk_ideograph(chars[run_end].1)
            && !touches_lock(end_byte)
        {
            insert_positions.push(end_byte);
        }
    }

    if insert_positions.is_empty() {
        return (text.to_string(), locked.to_vec(), Vec::new());
    }

    insert_positions.sort_unstable();
    insert_positions.dedup();

    let mut out = String::with_capacity(text.len() + insert_positions.len());
    let mut cursor = 0usize;
    let mut shifts: Vec<(usize, usize, String)> = Vec::with_capacity(insert_positions.len());
    for pos in insert_positions {
        out.push_str(&text[cursor..pos]);
        out.push(' ');
        cursor = pos;
        shifts.push((pos, pos, " ".to_string()));
    }
    out.push_str(&text[cursor..]);
    let next_locked = shift_locked_ranges(locked, &shifts);
    let edits = vec![AppliedEdit {
        scenario_id: 3,
        op: EditOpKind::Insert,
        old_text: String::new(),
        new_text: " ".to_string(),
        reason: "scenario03:cjk_latin_spacing".to_string(),
    }];
    (out, next_locked, edits)
}

fn tidy_dictation_punctuation(input: &str) -> String {
    if !needs_punct_tidy(input) {
        return input.to_string();
    }
    let mut s = input.to_string();
    for (bad, good) in [
        ("，，", "，"),
        ("、、", "、"),
        ("。。", "。"),
        ("？？", "？"),
        ("！！", "！"),
        ("。，", "。"),
        ("，。", "。"),
        ("？，", "？"),
        ("！，", "！"),
        ("，？", "？"),
        ("，！", "！"),
        ("，：", "："),
        ("。：", "："),
        ("，\n", "\n"),
        (" ；", "；"),
        (" ，", "，"),
        (" 。", "。"),
        (" ！", "！"),
        (" ？", "？"),
        (" ：", "："),
        ("《》", ""),
    ] {
        while s.contains(bad) {
            s = s.replace(bad, good);
        }
    }
    // Preserve intentional newlines while trimming leading stray commas/periods on the first line.
    if s.contains('\n') {
        s.split('\n')
            .map(|line| line.trim_end_matches(' '))
            .collect::<Vec<_>>()
            .join("\n")
            .trim_start_matches(['，', ',', '、', '。', '；', ';'])
            .trim()
            .to_string()
    } else {
        s.trim_start_matches(['，', ',', '、', '。', '；', ';'])
            .trim()
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_input(raw: &str) -> CorrectionInput<'_> {
        CorrectionInput::for_dictation(raw, true, None, &[], None)
    }

    #[test]
    fn scenario_13_normalizes_quantities_money_percent_dates_times_decimals_specs_phones_versions() {
        let cases = [
            ("一千二百五十个人", "1,250个人"),
            ("百分之九十三点五", "93.5%"),
            ("百分之十", "10%"),
            ("下午三点半", "15:30"),
            ("晚上八点一刻", "20:15"),
            ("早上八点半", "08:30"),
            ("上午九点", "09:00"),
            ("二零二六年十二月二十九日", "2026年12月29日"),
            ("二零二五年一月三日", "2025年1月3日"),
            ("三点一四一五九", "3.14159"),
            ("一点七B模型", "1.7B模型"),
            ("四B模型", "4B模型"),
            ("从零点二二下降到零点一八", "从0.22下降到0.18"),
            ("一万二千三百四十五元", "12,345元"),
            ("手机号一三八零零零零一二三四", "手机号13800001234"),
            ("版本零点九点七", "版本0.9.7"),
            ("一点二点三", "1.2.3"),
            ("二零二六年十二月十六日覆盖百分之八十五。", "2026年12月16日覆盖85%。"),
            ("可在2b、四 B、九 B之间切换。", "可在2B、4B、9B之间切换。"),
            ("红、黄、绿三种指示灯，输入六位密码查看历史记录。", "红、黄、绿3种指示灯，输入6位密码查看历史记录。"),
            ("二阶段高精度识别模型切换", "2阶段高精度识别模型切换"),
        ];
        for (raw, expected) in cases {
            let input = full_input(raw);
            let mask = ProtectionMask::default();
            let (out, _) = apply_normalization_and_formatting(raw, &mask, &input);
            assert_eq!(out, expected, "input={raw}");
        }
    }

    #[test]
    fn scenario_13_respects_config_flags_idioms_and_bare_times() {
        // Disable thousands separator.
        let mut no_sep = full_input("一千二百五十个人");
        no_sep.enable_thousands_sep = false;
        assert_eq!(
            apply_normalization_and_formatting(no_sep.raw, &ProtectionMask::default(), &no_sep).0,
            "1250个人"
        );

        // Disable 24h time.
        let mut no_24h = full_input("下午三点半");
        no_24h.enable_24h_time = false;
        assert_eq!(
            apply_normalization_and_formatting(no_24h.raw, &ProtectionMask::default(), &no_24h).0,
            "下午三点半"
        );

        // Disable ITN entirely.
        let mut no_itn = full_input("一千二百五十个人下午三点半");
        no_itn.enable_itn = false;
        assert_eq!(
            apply_normalization_and_formatting(no_itn.raw, &ProtectionMask::default(), &no_itn).0,
            "一千二百五十个人下午三点半"
        );

        // Protected idioms, ordinals, fixed phrases, and bare times.
        let keeps = [
            "三点半",
            "一点问题都没有",
            "第一阶段",
            "三心二意",
            "举一反三",
            "十有八九",
            "一石二鸟",
            "五颜六色",
            "千方百计",
            "万无一失",
            "一路顺风",
            "一起去吃饭",
            "等一下",
            "一定会成功",
            "一直在努力",
            "有一些问题",
            "一般情况",
            "统一格式",
            "唯一方案",
            "十分满意",
            "千万不要删除",
            "先帝创业未半而中道崩殂，今天下三分，益州疲弊。",
            "一朵云朵，一圈阴影，一定要自然。",
        ];
        for raw in keeps {
            let input = full_input(raw);
            let (out, _) = apply_normalization_and_formatting(raw, &ProtectionMask::default(), &input);
            assert_eq!(out, raw, "should keep verbatim: {raw}");
        }
    }

    #[test]
    fn scenario_14_spoken_punctuation_and_meta_protection() {
        let cases = [
            ("你好逗号请问在吗问号", "你好，请问在吗？"),
            ("今天会议结束句号换行明天继续", "今天会议结束。\n明天继续"),
            ("逗号和句号有什么区别", "逗号和句号有什么区别"),
            ("请帮我加个逗号", "请帮我加个逗号"),
            ("这个句号是不是多余的", "这个句号是不是多余的"),
            ("什么是问号", "什么是问号"),
        ];
        for (raw, expected) in cases {
            let input = full_input(raw);
            let (out, _) = apply_normalization_and_formatting(raw, &ProtectionMask::default(), &input);
            assert_eq!(out, expected, "input={raw}");
        }

        // Disabled spoken punct leaves commands untouched.
        let mut disabled = full_input("你好逗号请问在吗问号");
        disabled.enable_spoken_punct = false;
        assert_eq!(
            apply_normalization_and_formatting(disabled.raw, &ProtectionMask::default(), &disabled).0,
            "你好逗号请问在吗问号"
        );
    }

    #[test]
    fn scenario_14_structured_lists_and_raw_no_punct() {
        let raw1 = "我现在有三个问题第一个问题是人效比较低第二个问题是成本比较高第三个问题是人员流失严重你觉得应该怎么解决";
        let input1 = full_input(raw1);
        let (out1, _) = apply_normalization_and_formatting(raw1, &ProtectionMask::default(), &input1);
        assert_eq!(
            out1,
            "我现在有三个问题：\n\n1. 人效比较低。\n2. 成本比较高。\n3. 人员流失严重。\n\n你觉得应该怎么解决？"
        );

        let raw2 = "第一项成本第二项效率";
        let input2 = full_input(raw2);
        let (out2, _) = apply_normalization_and_formatting(raw2, &ProtectionMask::default(), &input2);
        assert_eq!(out2, "1. 成本\n2. 效率");

        // Partial (non-final) streaming frame must not format lists.
        let mut partial = full_input(raw1);
        partial.is_final = false;
        let (out_partial, _) = apply_normalization_and_formatting(raw1, &ProtectionMask::default(), &partial);
        assert!(!out_partial.contains("\n1. "));

        // RawNoPunct skips spoken punct insertion & structured list formatting.
        let mut raw_style = full_input("你好逗号请问在吗问号");
        raw_style.punctuation_style = PunctuationStyle::RawNoPunct;
        assert_eq!(
            apply_normalization_and_formatting(raw_style.raw, &ProtectionMask::default(), &raw_style).0,
            "你好逗号请问在吗问号"
        );
    }

    #[test]
    fn scenario_14_emits_per_marker_edits_for_structured_lists() {
        let raw = "第一项成本第二项效率";
        let (out, edits) = apply_normalization_and_formatting(raw, &ProtectionMask::default(), &full_input(raw));
        assert_eq!(out, "1. 成本\n2. 效率");
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0].scenario_id, 14);
        assert_eq!(edits[0].old_text, "第一项");
        assert_eq!(edits[0].new_text, "1. ");
        assert_eq!(edits[1].old_text, "第二项");
        assert_eq!(edits[1].new_text, "2. ");
    }

    #[test]
    fn scenario_14_raw_no_punct_skips_list_formatting() {
        let raw = "第一项成本第二项效率";
        let mut input = full_input(raw);
        input.punctuation_style = PunctuationStyle::RawNoPunct;
        let (out, edits) = apply_normalization_and_formatting(raw, &ProtectionMask::default(), &input);
        assert_eq!(out, raw);
        assert!(edits.is_empty());
    }

    #[test]
    fn scenario_14_casual_no_period_omits_forced_periods_in_lists() {
        let raw = "第一点先备份数据，第二点再重启服务";
        let mut input = full_input(raw);
        input.punctuation_style = PunctuationStyle::CasualNoPeriod;
        let (out, _) = apply_normalization_and_formatting(raw, &ProtectionMask::default(), &input);
        assert_eq!(out, "1. 先备份数据\n2. 再重启服务");
    }

    #[test]
    fn scenario_14_and_13_compose_spoken_punct_before_itn() {
        let raw = "预算一万二千元逗号利润率百分之十五点五句号换行下午两点三刻开会句号";
        let (out, _) = apply_normalization_and_formatting(raw, &ProtectionMask::default(), &full_input(raw));
        assert_eq!(out, "预算12,000元，利润率15.5%。\n14:45开会。");
    }

    #[test]
    fn scenario_13_locked_range_shift_preserves_later_locked_span_after_expansion() {
        let raw = "预算一万二千元，请看 v0.9.7 版本和上午九点";
        let v_start = raw.find("v0.9.7").unwrap();
        let t_start = raw.find("上午九点").unwrap();
        let mask = ProtectionMask {
            locked_byte_ranges: vec![
                t_start..t_start + "上午九点".len(),
                v_start..v_start + "v0.9.7".len(),
            ],
            is_meta_preserve_utterance: false,
            is_imperative_edit_command: false,
        };
        let (out, _) = apply_normalization_and_formatting(raw, &mask, &full_input(raw));
        assert_eq!(out, "预算12,000元，请看 v0.9.7 版本和上午九点");
    }

    #[test]
    fn scenario_13_ablation_thousands_sep_and_24h_meridiems() {
        let money = "一万二千三百四十五元";
        let mut no_sep = full_input(money);
        no_sep.enable_thousands_sep = false;
        assert_eq!(
            apply_normalization_and_formatting(money, &ProtectionMask::default(), &no_sep).0,
            "12345元"
        );
        assert_eq!(
            apply_normalization_and_formatting(money, &ProtectionMask::default(), &full_input(money)).0,
            "12,345元"
        );

        let noon = "中午十二点半";
        assert_eq!(
            apply_normalization_and_formatting(noon, &ProtectionMask::default(), &full_input(noon)).0,
            "12:30"
        );
        let dawn = "凌晨一点一刻";
        assert_eq!(
            apply_normalization_and_formatting(dawn, &ProtectionMask::default(), &full_input(dawn)).0,
            "01:15"
        );
        let pm_min = "下午两点零五分";
        assert_eq!(
            apply_normalization_and_formatting(pm_min, &ProtectionMask::default(), &full_input(pm_min)).0,
            "14:05"
        );
    }

    #[test]
    fn scenario_13_preserves_leading_zeros_in_codes_and_guards_clock_like_decimals() {
        let code = "验证码零零七八九零";
        assert_eq!(
            apply_normalization_and_formatting(code, &ProtectionMask::default(), &full_input(code)).0,
            "验证码007890"
        );
        let clock_like = "八点零五开会";
        assert_eq!(
            apply_normalization_and_formatting(clock_like, &ProtectionMask::default(), &full_input(clock_like)).0,
            clock_like
        );
    }

    #[test]
    fn scenario_14_tidy_collapses_duplicate_punct_and_keeps_clean_text_untouched() {
        let clean = "今天会议结束。\n明天继续。";
        assert!(!needs_punct_tidy(clean));
        assert_eq!(tidy_dictation_punctuation(clean), clean);
        assert_eq!(tidy_dictation_punctuation("。今天，，开会 ，。"), "今天，开会。");
        assert_eq!(tidy_dictation_punctuation("我想想..."), "我想想...");
    }

    #[test]
    fn scenario_13_keeps_bare_magnitude_phrases_intact() {
        for raw in ["本月目标是实现百万元营收", "吸引千万元投资", "市场规模达到亿元级别"] {
            let (out, edits) =
                apply_normalization_and_formatting(raw, &ProtectionMask::default(), &full_input(raw));
            assert_eq!(out, raw, "input={raw}");
            assert!(edits.is_empty());
        }
        let explicit = "预算一百万元";
        assert_eq!(
            apply_normalization_and_formatting(explicit, &ProtectionMask::default(), &full_input(explicit)).0,
            "预算1,000,000元"
        );
    }
}
