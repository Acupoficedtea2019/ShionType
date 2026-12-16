pub fn strip_trailing_period(text: &str) -> String {
    let trimmed = text.trim_end();
    if let Some(stripped) = trimmed.strip_suffix('。') {
        return stripped.to_string();
    }
    if let Some(stripped) = trimmed.strip_suffix('.') {
        if !stripped.chars().last().is_some_and(|c| c.is_ascii_digit()) {
            return stripped.to_string();
        }
    }
    trimmed.to_string()
}

pub fn strip_all_punctuation(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (idx, &ch) in chars.iter().enumerate() {
        if "，。！？、；：“”‘’（）【】《》,;!?'\"()…~～".contains(ch) {
            continue;
        }
        if ch == '.' || ch == ':' {
            let prev_digit = idx > 0 && chars[idx - 1].is_ascii_digit();
            let next_digit = idx + 1 < chars.len() && chars[idx + 1].is_ascii_digit();
            if prev_digit && next_digit {
                out.push(ch);
            }
            continue;
        }
        if ch == '：' {
            continue;
        }
        out.push(ch);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_urls_and_json_blobs(input: &str) -> String {
    let mut cleaned = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        let rest = &input[idx..];
        if rest.starts_with("http://") || rest.starts_with("https://") {
            while let Some(&(_, c)) = chars.peek() {
                if c.is_whitespace() || matches!(c, ')' | '）' | ']' | '>' | ',' | '，') {
                    break;
                }
                chars.next();
            }
            continue;
        }
        if ch == '{' {
            let mut depth = 1_usize;
            for (_, c) in chars.by_ref() {
                if c == '{' {
                    depth += 1;
                } else if c == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            continue;
        }
        if ch == '\r' || ch == '\n' {
            cleaned.push(' ');
            continue;
        }
        cleaned.push(ch);
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars_with_ellipsis(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        return s.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let prefix: String = s.chars().take(max_chars - 1).collect();
    format!("{prefix}…")
}

/// Convert raw technical backend/HTTP/JSON/sidecar errors into a concise, user-friendly Chinese message.
pub fn summarize_user_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "整理失败，请稍后重试".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();

    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("invalid_api_key")
        || lower.contains("invalid api key")
        || lower.contains("authentication")
        || trimmed.contains("认证失败")
        || trimmed.contains("API Key")
    {
        return "API Key 无效或无权限，请检查云端配置".to_string();
    }

    if lower.contains("402")
        || lower.contains("insufficient")
        || lower.contains("balance")
        || lower.contains("quota")
        || lower.contains("billing")
        || trimmed.contains("余额")
        || trimmed.contains("额度")
    {
        return "云端账户余额不足或额度已耗尽".to_string();
    }

    if lower.contains("429") || lower.contains("rate limit") || lower.contains("too many requests") {
        return "请求过于频繁，请稍后再试".to_string();
    }

    if lower.contains("404") || lower.contains("model_not_found") || lower.contains("not found") {
        return "模型名称或接口地址无效，请检查配置".to_string();
    }

    if lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("deadline")
        || trimmed.contains("超时")
    {
        return "模型响应超时，已自动跳过整理".to_string();
    }

    let is_local_target = lower.contains("127.0.0.1")
        || lower.contains("localhost")
        || trimmed.contains("本地")
        || lower.contains("llama-server");
    if is_local_target
        && (lower.contains("connection refused")
            || lower.contains("error sending request")
            || lower.contains("connect")
            || trimmed.contains("未连接")
            || trimmed.contains("未就绪"))
    {
        return "本地模型未启动或连接失败，请检查引擎状态".to_string();
    }

    if lower.contains("connection refused")
        || lower.contains("error sending request")
        || lower.contains("dns error")
        || lower.contains("tls")
        || lower.contains("certificate")
        || lower.contains("connection reset")
        || trimmed.contains("请求云端")
    {
        return "云端服务连接失败，请检查网络或接口地址".to_string();
    }

    if lower.contains("500")
        || lower.contains("502")
        || lower.contains("503")
        || lower.contains("504")
        || lower.contains("bad gateway")
        || lower.contains("service unavailable")
    {
        return "推理服务暂时不可用，请稍后重试".to_string();
    }

    if lower.contains("serde")
        || lower.contains("json")
        || lower.contains("expected `")
        || trimmed.contains("解析历史项目总结")
        || trimmed.contains("解析")
    {
        return "模型返回格式异常，已跳过本次整理".to_string();
    }

    if trimmed.contains("启动后立即退出") || trimmed.contains("退出码") {
        return "本地推理服务启动失败，请检查模型文件或切换后端".to_string();
    }

    let stripped = strip_urls_and_json_blobs(trimmed);
    let compact = stripped.trim();
    if compact.is_empty() {
        return "整理失败，请稍后重试".to_string();
    }
    truncate_chars_with_ellipsis(compact, 48)
}

/// Produce a short status badge label (<= 16 chars, never containing ` · `) for history storage/display.
pub fn short_history_status_tag(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("invalid_api_key")
        || trimmed.contains("认证")
    {
        return "云端认证失败".to_string();
    }
    if lower.contains("402")
        || lower.contains("insufficient")
        || lower.contains("balance")
        || lower.contains("quota")
        || trimmed.contains("余额")
    {
        return "云端余额不足".to_string();
    }
    if lower.contains("429") || lower.contains("rate limit") {
        return "请求限流".to_string();
    }
    if lower.contains("404") || lower.contains("model_not_found") {
        return "模型配置无效".to_string();
    }
    if lower.contains("timed out") || lower.contains("timeout") || trimmed.contains("超时") {
        return "整理超时".to_string();
    }
    if lower.contains("connection refused")
        || lower.contains("error sending request")
        || lower.contains("127.0.0.1")
        || lower.contains("localhost")
        || trimmed.contains("未连接")
        || trimmed.contains("未就绪")
        || trimmed.contains("连接失败")
    {
        return "模型未连接".to_string();
    }
    if lower.contains("500")
        || lower.contains("502")
        || lower.contains("503")
        || lower.contains("504")
        || lower.contains("serde")
        || lower.contains("json")
        || trimmed.contains("启动后立即退出")
    {
        return "服务异常".to_string();
    }
    if trimmed.contains("上屏") {
        return "上屏受阻".to_string();
    }
    "整理失败".to_string()
}

fn prev_char_before(s: &str, byte_idx: usize) -> Option<char> {
    s.get(..byte_idx).and_then(|head| head.chars().next_back())
}

fn next_char_after(s: &str, byte_idx: usize) -> Option<char> {
    s.get(byte_idx..).and_then(|tail| tail.chars().next())
}

#[derive(Clone, Copy)]
struct LoopCoreChar {
    norm: char,
    byte_end: usize,
}

fn is_loop_separator(
    chars: &[(usize, char)],
    idx: usize,
) -> bool {
    let ch = chars[idx].1;
    if ch.is_whitespace()
        || matches!(
            ch,
            '，' | ',' | '、' | '。' | '；' | ';' | '！' | '!' | '？' | '?'
        )
    {
        return true;
    }
    if ch == '.' {
        let prev_alnum = idx > 0 && chars[idx - 1].1.is_ascii_alphanumeric();
        let next_alnum = idx + 1 < chars.len() && chars[idx + 1].1.is_ascii_alphanumeric();
        return !(prev_alnum && next_alnum);
    }
    false
}

/// Collapses consecutive autoregressive ASR/LLM phrase repetition loops while preserving
/// numbers, decimal specs, filenames, laughter, natural 2x emphasis, and non-adjacent repeats.
pub fn collapse_repetition_loops(text: &str) -> String {
    let mut current = text.to_string();
    for _pass in 0..4 {
        let next = collapse_repetition_loops_pass(&current);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

fn collapse_repetition_loops_pass(s: &str) -> String {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    if chars.len() < 4 {
        return s.to_string();
    }

    let mut core = Vec::with_capacity(chars.len());
    for (idx, &(b_start, ch)) in chars.iter().enumerate() {
        if !is_loop_separator(&chars, idx) {
            core.push(LoopCoreChar {
                norm: ch.to_ascii_lowercase(),
                byte_end: b_start + ch.len_utf8(),
            });
        }
    }

    if core.len() < 4 {
        return s.to_string();
    }

    let mut out = String::with_capacity(s.len());
    let mut cursor = 0_usize;
    let mut i = 0_usize;
    let mut changed = false;

    while i < core.len() {
        let max_p = ((core.len() - i) / 2).min(64);
        let mut matched: Option<(usize, usize)> = None;

        for p in 1..=max_p {
            let unit = &core[i..i + p];
            let has_letter = unit.iter().any(|c| c.norm.is_alphabetic());
            if !has_letter {
                continue;
            }
            if unit
                .iter()
                .all(|c| matches!(c.norm, '哈' | '呵' | '嘿' | '嘻'))
            {
                continue;
            }

            let mut repeats = 1_usize;
            while i + (repeats + 1) * p <= core.len() {
                let next_slice = &core[i + repeats * p..i + (repeats + 1) * p];
                if unit
                    .iter()
                    .zip(next_slice.iter())
                    .all(|(a, b)| a.norm == b.norm)
                {
                    repeats += 1;
                } else {
                    break;
                }
            }

            let has_cjk = unit
                .iter()
                .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c.norm));
            let min_repeats = if p == 1 {
                4
            } else if (p >= 5 && has_cjk) || p >= 8 {
                2
            } else {
                3
            };

            if repeats >= min_repeats {
                matched = Some((p, repeats));
                break;
            }
        }

        if let Some((p, repeats)) = matched {
            changed = true;
            let keep_end = core[i + p - 1].byte_end;
            out.push_str(&s[cursor..keep_end]);

            let mut end_core_idx = i + repeats * p;
            let mut skip_to_byte = core[end_core_idx - 1].byte_end;

            if repeats >= 3 && p >= 4 && end_core_idx < core.len() {
                let rem = core.len() - end_core_idx;
                if rem >= 2
                    && rem < p
                    && core[i..i + rem]
                        .iter()
                        .zip(core[end_core_idx..core.len()].iter())
                        .all(|(a, b)| a.norm == b.norm)
                {
                    end_core_idx = core.len();
                    skip_to_byte = core[core.len() - 1].byte_end;
                }
            }

            cursor = skip_to_byte;
            i = end_core_idx;
        } else {
            i += 1;
        }
    }

    if !changed {
        return s.to_string();
    }
    if cursor < s.len() {
        out.push_str(&s[cursor..]);
    }
    out
}

fn strip_redundant_clause_fillers(text: &str) -> String {
    let mut s = collapse_repetition_loops(&text.replace("\r\n", "\n").replace('\r', "\n"));

    // 1. Collapse immediate spoken stutters.
    for (bad, good) in [
        ("但但是", "但是"),
        ("就就是", "就是"),
        ("这这个", "这个"),
        ("那那个", "那个"),
        ("然然后", "然后"),
        ("因因为", "因为"),
        ("所所以", "所以"),
        ("如如果", "如果"),
        ("可可以", "可以"),
        ("需需要", "需要"),
        ("目目前", "目前"),
        ("然后就是说", "然后"),
    ] {
        s = s.replace(bad, good);
    }

    for word in [
        "目前", "这里", "那里", "多少", "什么", "大概", "可能", "应该", "已经", "然后", "但是",
        "如果", "就是", "这个", "那个", "现在", "或者", "其实", "并且", "以及",
    ] {
        loop {
            let mut changed = false;
            let bytes = s.as_str();
            let mut search_from = 0;
            while let Some(rel) = bytes[search_from..].find(word) {
                let first_start = search_from + rel;
                let first_end = first_start + word.len();
                let tail = &bytes[first_end..];
                let sep_len: usize = tail
                    .chars()
                    .take_while(|c| c.is_whitespace() || matches!(c, '，' | ',' | '、'))
                    .map(|c| c.len_utf8())
                    .sum();
                if tail[sep_len..].starts_with(word) {
                    let mut next = String::with_capacity(s.len());
                    next.push_str(&s[..first_end]);
                    next.push_str(&s[first_end + sep_len + word.len()..]);
                    s = next;
                    changed = true;
                    break;
                }
                search_from = first_end;
            }
            if !changed {
                break;
            }
        }
    }

    // 2. Strip isolated hesitation markers ("呃" / non-compound "额") everywhere,
    // and clause-start conversational fillers ("嗯"/"啊"/"哦"/"哎"/"就是说"/"然后呢"/"怎么说呢").
    let mut out = String::with_capacity(s.len());
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut i = 0_usize;
    while i < chars.len() {
        let (b_start, ch) = chars[i];
        let rest = &s[b_start..];

        let at_clause_start = b_start == 0
            || prev_char_before(&s, b_start).is_some_and(|p| {
                p.is_whitespace()
                    || matches!(p, '，' | ',' | '。' | '.' | '！' | '？' | '!' | '?' | '；' | ';' | '：' | ':' | '、' | '\n')
            });

        // Strip "呃" (unless part of rare "打呃") and isolated "额" (not "额度/额外/金额...").
        if ch == '呃' && prev_char_before(&s, b_start) != Some('打') {
            let mut j = i + 1;
            while j < chars.len()
                && (chars[j].1.is_whitespace() || matches!(chars[j].1, '，' | ',' | '、' | '。'))
            {
                if chars[j].1 == '。' && !at_clause_start {
                    break;
                }
                j += 1;
            }
            if out.chars().next_back().is_some_and(|p| ('\u{4E00}'..='\u{9FFF}').contains(&p))
                && chars.get(j).is_some_and(|(_, n)| n.is_ascii_alphanumeric())
            {
                out.push(' ');
            }
            i = j;
            continue;
        }
        if ch == '额' {
            let prev = prev_char_before(&s, b_start);
            let next = next_char_after(&s, b_start + ch.len_utf8());
            let prev_compound = prev.is_some_and(|p| {
                matches!(p, '金' | '余' | '限' | '名' | '全' | '足' | '差' | '总' | '份' | '定' | '超' | '巨' | '小' | '大')
            });
            let next_compound = next.is_some_and(|n| {
                matches!(n, '度' | '定' | '外' | '头' | '角' | '娘')
            });
            if !prev_compound && !next_compound {
                let mut j = i + 1;
                while j < chars.len()
                    && (chars[j].1.is_whitespace() || matches!(chars[j].1, '，' | ',' | '、'))
                {
                    j += 1;
                }
                if out.chars().next_back().is_some_and(|p| ('\u{4E00}'..='\u{9FFF}').contains(&p))
                    && chars.get(j).is_some_and(|(_, n)| n.is_ascii_alphanumeric())
                {
                    out.push(' ');
                }
                i = j;
                continue;
            }
        }

        // Strip filler "的话" when NOT a conditional ("如果/要是/假如...的话") and NOT literal "说的话".
        if rest.starts_with("的话") {
            let after_byte = b_start + "的话".len();
            let after_ch = next_char_after(&s, after_byte);
            let literal_speech = prev_char_before(&s, b_start).is_some_and(|p| {
                matches!(p, '说' | '写' | '听' | '讲' | '真' | '假' | '实' | '废' | '好' | '坏' | '原' | '大' | '笑' | '鬼')
            });
            let boundary_after = after_ch.is_none()
                || after_ch.is_some_and(|c| {
                    c.is_whitespace() || matches!(c, '，' | ',' | '。' | '；' | '、')
                });
            if boundary_after && !literal_speech {
                let clause_start_b = s[..b_start]
                    .rfind(|c: char| matches!(c, '，' | ',' | '。' | '！' | '？' | ';' | '；' | '\n'))
                    .map(|idx| idx + s[idx..].chars().next().map(|c| c.len_utf8()).unwrap_or(1))
                    .unwrap_or(0);
                let clause = &s[clause_start_b..b_start];
                let is_conditional = ["如果", "要是", "假如", "倘若", "只要", "一旦", "哪怕", "就算", "若"]
                    .iter()
                    .any(|cue| clause.contains(cue));
                if !is_conditional {
                    i += 2;
                    continue;
                }
            }
        }

        if at_clause_start {
            let mut matched_bytes = 0_usize;
            for filler in ["就是说", "怎么说呢", "然后呢", "嗯", "啊", "哦", "哎"] {
                if let Some(after) = rest.strip_prefix(filler) {
                    let first_after = after.chars().next();
                    if first_after.is_none()
                        || first_after.is_some_and(|c| {
                            c.is_whitespace() || matches!(c, '，' | ',' | '、' | '。' | '！' | '？')
                        })
                    {
                        let skip_punct: usize = after
                            .chars()
                            .take_while(|c| c.is_whitespace() || matches!(c, '，' | ',' | '、'))
                            .map(|c| c.len_utf8())
                            .sum();
                        matched_bytes = filler.len() + skip_punct;
                        break;
                    }
                }
            }
            if matched_bytes > 0 {
                let target_byte = b_start + matched_bytes;
                while i < chars.len() && chars[i].0 < target_byte {
                    i += 1;
                }
                continue;
            }
        }

        out.push(ch);
        i += 1;
    }

    out
}

fn cn_digit_val(ch: char) -> Option<u64> {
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

fn is_cn_num_token_char(ch: char) -> bool {
    matches!(
        ch,
        '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
            | '百' | '千' | '万'
    )
}

fn parse_cn_int(raw: &str) -> Option<u64> {
    let chars: Vec<char> = raw.chars().collect();
    if chars.is_empty() {
        return None;
    }
    // Spoken digit sequence like "一二三"
    if chars.len() >= 2 && chars.iter().all(|c| cn_digit_val(*c).is_some()) {
        return None;
    }
    if chars.len() == 1 {
        return cn_digit_val(chars[0]).or((chars[0] == '十').then_some(10));
    }

    let mut total = 0_u64;
    let mut section = 0_u64;
    let mut current = 0_u64;
    let mut has_digit = false;

    for &ch in &chars {
        if let Some(d) = cn_digit_val(ch) {
            current = d;
            has_digit = true;
        } else {
            let unit = match ch {
                '十' => 10,
                '百' => 100,
                '千' => 1000,
                '万' => {
                    section += current;
                    if section == 0 && !has_digit {
                        section = 1;
                    }
                    total += section * 10_000;
                    section = 0;
                    current = 0;
                    has_digit = false;
                    continue;
                }
                _ => return None,
            };
            let mult = if current == 0 && !has_digit { 1 } else { current };
            section += mult * unit;
            current = 0;
            has_digit = false;
        }
    }
    Some(total + section + current)
}

fn span_hits_protected_idiom(full: &str, span_start: usize, span_end: usize) -> bool {
    const PROTECTED_PHRASES: &[&str] = &[
        "三分", "十分", "十足", "一半", "一定", "一直", "一起", "一下", "一点", "一些", "一般",
        "一致", "一再", "一模", "一并", "一概", "一五一十", "独一无二", "万无一失", "千方百计",
        "四面八方", "五湖四海", "六神无主", "七上八下", "八仙过海", "九牛一毛", "十全十美",
        "三心二意", "两全其美", "四舍五入", "二手", "二次元",
    ];
    let win_start = full[..span_start]
        .char_indices()
        .rev()
        .nth(3)
        .map(|(i, _)| i)
        .unwrap_or(0);
    let win_end = full[span_end..]
        .char_indices()
        .nth(3)
        .map(|(i, _)| span_end + i)
        .unwrap_or(full.len());
    let window = &full[win_start..win_end];
    PROTECTED_PHRASES.iter().any(|p| window.contains(p))
}

fn normalize_cn_numbers_to_arabic(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut i = 0_usize;

    while i < chars.len() {
        let (b_start, ch) = chars[i];
        let rest = &input[b_start..];

        // 1. Spoken 4-digit year ("二零二六年" / "二〇二六年")
        if (rest.starts_with("二零") || rest.starts_with("二〇")) && i + 4 < chars.len() {
            if let (Some(d3), Some(d4), '年') = (
                cn_digit_val(chars[i + 2].1),
                cn_digit_val(chars[i + 3].1),
                chars[i + 4].1,
            ) {
                out.push_str(&format!("20{d3}{d4}年"));
                i += 5;
                continue;
            }
        }

        // 2. Spoken percentage ("百分之八十五")
        if let Some(after_pct) = rest.strip_prefix("百分之") {
            let after_chars: Vec<(usize, char)> = after_pct.char_indices().collect();
            let mut k = 0;
            while k < after_chars.len() && is_cn_num_token_char(after_chars[k].1) {
                k += 1;
            }
            if k > 0 {
                let num_end = after_chars
                    .get(k)
                    .map(|p| p.0)
                    .unwrap_or(after_pct.len());
                if let Some(val) = parse_cn_int(&after_pct[..num_end]) {
                    out.push_str(&format!("{val}%"));
                    let target_byte = b_start + "百分之".len() + num_end;
                    while i < chars.len() && chars[i].0 < target_byte {
                        i += 1;
                    }
                    continue;
                }
            }
        }

        // 3. Model size with lowercase 'b' ("2b" -> "2B", "4b" -> "4B")
        if ch.is_ascii_digit()
            && prev_char_before(input, b_start).is_none_or(|p| !p.is_ascii_alphanumeric())
            && chars.get(i + 1).is_some_and(|p| p.1 == 'b')
            && chars.get(i + 2).is_none_or(|p| !p.1.is_ascii_alphanumeric())
        {
            out.push(ch);
            out.push('B');
            i += 2;
            continue;
        }

        // 4. Chinese numeral followed by model spec ("四 B" -> "4B", "九 B" -> "9B")
        // or explicit quantitative/calendar unit ("六位" -> "6位", "三种" -> "3种", "二阶段" -> "2阶段").
        if is_cn_num_token_char(ch) {
            let mut j = i + 1;
            while j < chars.len() && is_cn_num_token_char(chars[j].1) {
                j += 1;
            }
            let span_end = chars.get(j).map(|p| p.0).unwrap_or(input.len());
            let cn_span = &input[b_start..span_end];
            let is_ordinal = prev_char_before(input, b_start) == Some('第');

            if !is_ordinal && !span_hits_protected_idiom(input, b_start, span_end) {
                if let Some(val) = parse_cn_int(cn_span) {
                    let after_span = &input[span_end..];
                    let ws_bytes: usize = after_span
                        .chars()
                        .take_while(|c| *c == ' ')
                        .map(|c| c.len_utf8())
                        .sum();
                    let unit_tail = &after_span[ws_bytes..];

                    // 4a. Spec unit B / M / G / K / T (e.g. "四 B" -> "4B", "二b" -> "2B")
                    if let Some(u) = unit_tail.chars().next() {
                        if matches!(u, 'b' | 'B' | 'm' | 'M' | 'g' | 'G' | 'k' | 'K' | 't' | 'T')
                            && val >= 1
                            && next_char_after(unit_tail, u.len_utf8())
                                .is_none_or(|n| !n.is_ascii_alphanumeric())
                            && !(u == 't' || u == 'T' && ws_bytes > 0)
                        {
                            // Avoid single "一" unless paired cleanly with space+B/G or val>=2
                            if val >= 2 || matches!(u, 'b' | 'B' | 'g' | 'G' | 'm' | 'M') {
                                out.push_str(&format!("{val}{}", u.to_ascii_uppercase()));
                                let target_byte = span_end + ws_bytes + u.len_utf8();
                                while i < chars.len() && chars[i].0 < target_byte {
                                    i += 1;
                                }
                                continue;
                            }
                        }
                    }

                    // 4b. Multi-char & single-char explicit units (respect A3: keep single "一" classifier untouched)
                    let allow_val = val >= 2;
                    if allow_val {
                        let multi_unit = ["阶段", "分钟", "小时"]
                            .iter()
                            .find(|u| unit_tail.starts_with(**u))
                            .copied();
                        let single_unit = if multi_unit.is_none() {
                            unit_tail.chars().next().filter(|c| {
                                matches!(
                                    c,
                                    '位' | '种' | '步' | '级' | '层' | '页' | '行' | '字' | '秒'
                                        | '天' | '周' | '月' | '日' | '号' | '元' | '块' | '倍'
                                        | '个' | '条' | '项' | '次' | '台' | '套' | '款' | '组'
                                        | '份' | '篇' | '张' | '岁' | '年' | '点'
                                )
                            })
                        } else {
                            None
                        };

                        if let Some(u) = multi_unit {
                            out.push_str(&format!("{val}{u}"));
                            let target_byte = span_end + ws_bytes + u.len();
                            while i < chars.len() && chars[i].0 < target_byte {
                                i += 1;
                            }
                            continue;
                        }
                        if let Some(uc) = single_unit {
                            // Never convert ambiguous words like "大一点" or "早点" (val == 1 already skipped).
                            out.push_str(&format!("{val}{uc}"));
                            let target_byte = span_end + ws_bytes + uc.len_utf8();
                            while i < chars.len() && chars[i].0 < target_byte {
                                i += 1;
                            }
                            continue;
                        }
                    }
                }
            }
        }

        out.push(ch);
        i += 1;
    }

    out
}

fn tidy_chinese_punctuation(input: &str) -> String {
    let mut s = input.to_string();
    for (bad, good) in [
        ("，，", "，"),
        ("、、", "、"),
        ("。，", "。"),
        ("，。", "。"),
        ("？，", "？"),
        ("！，", "！"),
        (" ；", "；"),
        (" ，", "，"),
        (" 。", "。"),
        (" ！", "！"),
        (" ？", "？"),
    ] {
        while s.contains(bad) {
            s = s.replace(bad, good);
        }
    }
    s.trim_start_matches(['，', ',', '、'])
        .trim()
        .to_string()
}

/// Deterministic post-cleaner applied after quick dictation LLM output (and local fallback)
/// to catch residual hesitation fillers, stutters, and un-normalized explicit numbers/specs.
pub fn post_clean_dictation_output(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let cleaned_fillers = strip_redundant_clause_fillers(trimmed);
    let converted_nums = normalize_cn_numbers_to_arabic(&cleaned_fillers);
    tidy_chinese_punctuation(&converted_nums)
}

/// Deterministic lightweight dictation cleanup used as a safe fallback when LLM polishing fails.
pub fn deterministic_clean_dictation(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return s;
    }
    const LEADING_FILLERS: &[&str] = &[
        "就是说",
        "然后呢",
        "怎么说呢",
        "这个吧",
        "那个",
        "这个",
        "就是",
        "嗯",
        "啊",
        "呃",
        "额",
        "哦",
        "哎",
    ];
    loop {
        let mut stripped_any = false;
        let trimmed = s.trim_start();
        for filler in LEADING_FILLERS {
            if let Some(rest) = trimmed.strip_prefix(filler) {
                let next_ch = rest.chars().next();
                if next_ch.is_none()
                    || next_ch.is_some_and(|c| {
                        c.is_whitespace() || matches!(c, '，' | ',' | '。' | '、' | '！' | '？')
                    })
                {
                    let rest_clean = rest
                        .trim_start_matches(|c: char| {
                            c.is_whitespace() || matches!(c, '，' | ',' | '、')
                        })
                        .to_string();
                    s = rest_clean;
                    stripped_any = true;
                    break;
                }
            }
        }
        if !stripped_any {
            break;
        }
    }
    post_clean_dictation_output(s.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_user_error_maps_all_common_failures() {
        assert_eq!(
            summarize_user_error(
                "请求本地推理服务失败 (http://127.0.0.1:18080/v1/chat/completions): tcp connect error: connection refused"
            ),
            "本地模型未启动或连接失败，请检查引擎状态"
        );
        assert_eq!(
            summarize_user_error(
                "云端推理服务错误 402 Payment Required: {\"error\":{\"message\":\"Insufficient Balance\"}}"
            ),
            "云端账户余额不足或额度已耗尽"
        );
        assert_eq!(
            summarize_user_error(
                "云端推理服务错误 401 Unauthorized: {\"error\":\"invalid_api_key\"}"
            ),
            "API Key 无效或无权限，请检查云端配置"
        );
        assert_eq!(
            summarize_user_error(
                "请求云端推理服务失败 (https://api.deepseek.com/v1/chat/completions): operation timed out"
            ),
            "模型响应超时，已自动跳过整理"
        );
        assert_eq!(
            summarize_user_error("解析历史项目总结 JSON 失败: expected `,` or `}` at line 1"),
            "模型返回格式异常，已跳过本次整理"
        );
        assert_eq!(
            summarize_user_error("llama-server 启动后立即退出，退出码: 1\n详情: cuda error"),
            "本地推理服务启动失败，请检查模型文件或切换后端"
        );
    }

    #[test]
    fn short_history_status_tag_has_no_middle_dot_and_stays_compact() {
        for raw in [
            "请求本地推理服务失败 (http://127.0.0.1:18080): connection refused",
            "云端推理服务错误 402 Payment Required: {}",
            "云端推理服务错误 401 Unauthorized",
            "operation timed out",
            "HTTP 502 Bad Gateway",
        ] {
            let tag = short_history_status_tag(raw);
            assert!(!tag.contains(" · "), "tag must not contain middle dot: {tag}");
            assert!(tag.chars().count() <= 16);
        }
    }

    #[test]
    fn post_clean_dictation_output_removes_fillers_and_converts_specs_preserving_idioms() {
        assert_eq!(
            post_clean_dictation_output("可在2b、四 B、九 B之间切换。"),
            "可在2B、4B、9B之间切换。"
        );
        assert_eq!(
            post_clean_dictation_output("红、黄、绿三种指示灯，输入六位密码查看历史记录。"),
            "红、黄、绿3种指示灯，输入6位密码查看历史记录。"
        );
        assert_eq!(
            post_clean_dictation_output("二阶段高精度识别模型切换"),
            "2阶段高精度识别模型切换"
        );
        assert_eq!(
            post_clean_dictation_output("一朵云朵，一圈阴影，一定要自然。"),
            "一朵云朵，一圈阴影，一定要自然。"
        );
        assert_eq!(
            post_clean_dictation_output("但但是。呃，这里这里点击启动停止，目前，目前的状态。"),
            "但是。这里点击启动停止，目前的状态。"
        );
        assert_eq!(
            post_clean_dictation_output(
                "第二点的话，我觉得如果是使用云端大模型的话，应该加入一个呃，token 计数。"
            ),
            "第二点，我觉得如果是使用云端大模型的话，应该加入一个 token 计数。"
        );
        assert_eq!(
            post_clean_dictation_output("二零二六年十二月十六日覆盖百分之八十五。"),
            "2026年12月16日覆盖85%。"
        );
        assert_eq!(
            post_clean_dictation_output("先帝创业未半而中道崩殂，今天下三分，益州疲弊。"),
            "先帝创业未半而中道崩殂，今天下三分，益州疲弊。"
        );
        assert_eq!(post_clean_dictation_output("我想想..."), "我想想...");
    }

    #[test]
    fn collapse_repetition_loops_fixes_asr_loops_while_preserving_valid_repeats() {
        let user_bug = format!(
            "{}如果在他那个下载界面，始终都写的是“千问3.5大模型”，不论你选哪个模型。它都是写的是千问3.5大模型，所以说这里需要修改。",
            "如果在第一次使用的时候，".repeat(14)
        );
        assert_eq!(
            collapse_repetition_loops(&user_bug),
            "如果在第一次使用的时候，如果在他那个下载界面，始终都写的是“千问3.5大模型”，不论你选哪个模型。它都是写的是千问3.5大模型，所以说这里需要修改。"
        );

        let eof_truncated = format!(
            "{}如果在第一",
            "如果在第一次使用的时候，".repeat(4)
        );
        assert_eq!(
            collapse_repetition_loops(&eof_truncated),
            "如果在第一次使用的时候"
        );

        assert_eq!(
            collapse_repetition_loops("in the first place, in the first place, in the first place, we fix it."),
            "in the first place, we fix it."
        );

        // Protect digits, specs, filenames, laughter, and natural 2-char / 2x emphasis.
        assert_eq!(collapse_repetition_loops("1000000 2026 2026 v0.9.6 3.5"), "1000000 2026 2026 v0.9.6 3.5");
        assert_eq!(collapse_repetition_loops("哈哈哈哈哈太好笑了"), "哈哈哈哈哈太好笑了");
        assert_eq!(collapse_repetition_loops("这个界面非常非常好看"), "这个界面非常非常好看");
        assert_eq!(collapse_repetition_loops("请打开 main.rs 检查 test test"), "请打开 main.rs 检查 test test");
    }
}
