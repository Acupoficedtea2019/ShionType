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
        ("呢那个", "那个"),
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

    for (hesitation, repl) in [
        ("那个呃", ""),
        ("这个呃", ""),
        ("呢个呃", ""),
        ("嗯那个", ""),
        ("呃那个", ""),
        ("嗯这个", ""),
        ("呃这个", ""),
    ] {
        s = s.replace(hesitation, repl);
    }

    for word in [
        "目前", "这里", "那里", "多少", "什么", "大概", "可能", "应该", "已经", "然后", "但是",
        "如果", "就是", "这个", "那个", "呢个", "现在", "或者", "其实", "并且", "以及",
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
            for filler in ["就是说", "怎么说呢", "然后呢", "嗯哼", "嗯", "啊", "哦", "哎", "诶"] {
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
        ("。。", "。"),
        ("《》", ""),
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
    s.trim_start_matches(['，', ',', '、', '。', '；', ';'])
        .trim()
        .to_string()
}

fn fold_for_bigram_anchor(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn fold_ascii_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            let w = std::mem::take(&mut cur);
            if w.len() >= 2 {
                words.push(w);
            }
        }
    }
    if cur.len() >= 2 {
        words.push(cur);
    }
    words
}

fn is_cjk_ideograph_for_anchor(ch: char) -> bool {
    ('\u{3400}'..='\u{9FFF}').contains(&ch) || ('\u{F900}'..='\u{FAFF}').contains(&ch)
}

fn contains_str_subslice(haystack: &[String], needle: &[String]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn collect_bigrams(chars: &[char]) -> std::collections::HashSet<(char, char)> {
    let mut set = std::collections::HashSet::with_capacity(chars.len());
    for w in chars.windows(2) {
        set.insert((w[0], w[1]));
    }
    set
}

fn split_commentary_sentences(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut seg_start = 0_usize;

    let push_trimmed = |spans: &mut Vec<(usize, usize)>, s: usize, e: usize| {
        if s >= e {
            return;
        }
        let slice = &text[s..e];
        let lead = slice.len() - slice.trim_start().len();
        let trail = slice.len() - slice.trim_end().len();
        let ts = s + lead;
        let te = e.saturating_sub(trail);
        if ts < te {
            spans.push((ts, te));
        }
    };

    for (idx, &(b_pos, ch)) in chars.iter().enumerate() {
        let is_break = if matches!(ch, '。' | '！' | '？' | '!' | '?' | '\n') {
            true
        } else if ch == '.' {
            let next_is_boundary = chars
                .get(idx + 1)
                .is_none_or(|&(_, n)| n.is_whitespace());
            let prefix = text[seg_start..b_pos].trim_start();
            let is_list_marker = !prefix.is_empty()
                && prefix.len() <= 3
                && prefix.bytes().all(|b| b.is_ascii_digit());
            next_is_boundary && !is_list_marker
        } else {
            false
        };

        if is_break {
            let seg_end = if ch == '\n' {
                b_pos
            } else {
                b_pos + ch.len_utf8()
            };
            push_trimmed(&mut spans, seg_start, seg_end);
            seg_start = b_pos + ch.len_utf8();
        }
    }
    push_trimmed(&mut spans, seg_start, text.len());
    spans
}

fn contains_char_subslice(haystack: &[char], needle: &[char]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Trims leading/trailing LLM commentary sentences outside the span of sentences anchored to
/// `raw_input` via folded character bigram overlap (Voxt `cleanedSpan` heuristic).
/// Fails open (returns `output` unchanged) for short inputs, single-sentence outputs,
/// or wholesale rewrites where no sentence anchors.
pub fn strip_llm_commentary_span(output: &str, raw_input: &str) -> String {
    let raw_folded = fold_for_bigram_anchor(raw_input);
    if raw_folded.len() < 2 {
        return output.to_string();
    }
    let spans = split_commentary_sentences(output);
    if spans.len() <= 1 {
        return output.to_string();
    }

    let raw_arabic = normalize_cn_numbers_to_arabic(raw_input);
    let raw_arabic_folded = fold_for_bigram_anchor(&raw_arabic);
    let mut raw_bigrams = collect_bigrams(&raw_folded);
    if raw_arabic_folded != raw_folded {
        raw_bigrams.extend(collect_bigrams(&raw_arabic_folded));
    }
    if raw_bigrams.is_empty() {
        return output.to_string();
    }

    let raw_has_time_or_num_cue = raw_input.chars().any(|c| {
        c.is_ascii_digit()
            || matches!(
                c,
                '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九'
                    | '十' | '百' | '千' | '万' | '点' | '半'
            )
    });

    let raw_words = fold_ascii_words(raw_input);
    let raw_word_set: std::collections::HashSet<&str> =
        raw_words.iter().map(String::as_str).collect();
    let mut first_anchor: Option<usize> = None;
    let mut last_anchor: Option<usize> = None;

    for (idx, &(s, e)) in spans.iter().enumerate() {
        let sent_text = &output[s..e];
        let sent_folded = fold_for_bigram_anchor(sent_text);
        if sent_folded.len() < 2 {
            continue;
        }
        let sent_cjk = sent_folded
            .iter()
            .filter(|c| is_cjk_ideograph_for_anchor(**c))
            .count();
        let sent_words = fold_ascii_words(sent_text);
        let use_ascii_word_anchor =
            !sent_words.is_empty() && (sent_cjk < 2 || (sent_words.len() >= 3 && sent_cjk * 2 < sent_words.len()));

        let anchored = if use_ascii_word_anchor {
            if sent_words.len() < 2 {
                false
            } else if contains_str_subslice(&raw_words, &sent_words) {
                true
            } else {
                let matched = sent_words
                    .iter()
                    .filter(|w| raw_word_set.contains(w.as_str()))
                    .count();
                let threshold = if sent_words.len() >= 4 { 0.45 } else { 0.60 };
                (matched as f64) / (sent_words.len() as f64) >= threshold
            }
        } else {
            let exact_sub = contains_char_subslice(&raw_folded, &sent_folded)
                || (raw_arabic_folded != raw_folded
                    && contains_char_subslice(&raw_arabic_folded, &sent_folded));
            if exact_sub {
                true
            } else {
                let total_bg = sent_folded.len() - 1;
                let matched = sent_folded
                    .windows(2)
                    .filter(|w| raw_bigrams.contains(&(w[0], w[1])))
                    .count();
                let threshold = if sent_folded.len() >= 4 { 0.45 } else { 0.60 };
                let full_ok = (matched as f64) / (total_bg as f64) >= threshold;
                if full_ok {
                    true
                } else if raw_has_time_or_num_cue && sent_folded.iter().any(|c| c.is_ascii_digit()) {
                    let non_digit: Vec<char> = sent_folded
                        .iter()
                        .copied()
                        .filter(|c| !c.is_ascii_digit())
                        .collect();
                    if non_digit.len() >= 4 {
                        let nd_total = non_digit.len() - 1;
                        let nd_matched = non_digit
                            .windows(2)
                            .filter(|w| raw_bigrams.contains(&(w[0], w[1])))
                            .count();
                        (nd_matched as f64) / (nd_total as f64) >= 0.55
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
        };
        if anchored {
            if first_anchor.is_none() {
                first_anchor = Some(idx);
            }
            last_anchor = Some(idx);
        }
    }

    let (Some(first), Some(last)) = (first_anchor, last_anchor) else {
        return output.to_string();
    };
    if first == 0 && last == spans.len() - 1 {
        return output.to_string();
    }
    output[spans[first].0..spans[last].1].to_string()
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

pub fn sanitize_asr_raw_output(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }

    // 1. Strip special tokens like <|im_start|>, <|im_end|>, <|endoftext|>, <|zh|>, etc.,
    //    and standalone Reson8 / tokenizer control tags.
    let mut no_special = String::with_capacity(raw.len());
    let mut i = 0_usize;
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with("<|") {
            if let Some(rel_end) = rest[2..].find("|>") {
                let inner = &rest[2..2 + rel_end];
                if !inner.is_empty()
                    && inner.len() <= 32
                    && inner
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    i += 2 + rel_end + 2;
                    continue;
                }
            }
        }

        if rest.starts_with('<') {
            let mut matched_control = false;
            for tag in ["<unk>", "<digits>", "<nodigits>", "<nofiller>", "<verbatim>"] {
                if rest
                    .as_bytes()
                    .get(..tag.len())
                    .is_some_and(|b| b.eq_ignore_ascii_case(tag.as_bytes()))
                {
                    i += tag.len();
                    matched_control = true;
                    break;
                }
            }
            if matched_control {
                continue;
            }
        }

        let ch = rest.chars().next().expect("non-empty rest");
        no_special.push(ch);
        i += ch.len_utf8();
    }

    // 2. Strip Qwen3-ASR `language <Lang><asr_text>` scaffolds (including spaced, repeated, or EOF-truncated forms).
    let mut stripped = String::with_capacity(no_special.len());
    let mut pos = 0_usize;
    while pos < no_special.len() {
        let rest = &no_special[pos..];
        if rest.starts_with('<') {
            let tag_end_opt = match_asr_scaffold_tag(rest);
            if let Some(tag_len) = tag_end_opt {
                trim_trailing_language_prefix(&mut stripped);
                pos += tag_len;
                continue;
            }
        }
        let ch = rest.chars().next().expect("non-empty rest");
        stripped.push(ch);
        pos += ch.len_utf8();
    }

    let trimmed = stripped.trim();
    if is_bare_language_scaffold(trimmed) {
        return String::new();
    }

    let collapsed = collapse_repetition_loops(trimmed).trim().to_string();
    strip_leaked_asr_glossary_dump(&collapsed)
        .replace("《》", "")
        .trim()
        .to_string()
}

fn strip_leaked_asr_glossary_dump(text: &str) -> String {
    const LEGACY_TERMS: &[&str] = &[
        "chatgpt",
        "claude",
        "kimi",
        "deepseek",
        "openai",
        "anthropic",
        "gemini",
        "cursor",
        "github",
        "markdown",
        "qwen",
    ];
    let lower = text.to_ascii_lowercase();
    let total_hits = LEGACY_TERMS.iter().filter(|t| lower.contains(**t)).count();
    if total_hits < 5 {
        return text.to_string();
    }

    let mut kept_clauses = Vec::new();
    let mut start = 0usize;
    let mut removed_any = false;
    for (idx, ch) in text.char_indices() {
        if matches!(ch, '。' | '！' | '？' | '\n') {
            let end = idx + ch.len_utf8();
            let clause = &text[start..end];
            if is_glossary_dump_clause(clause, LEGACY_TERMS) {
                removed_any = true;
            } else {
                kept_clauses.push(clause);
            }
            start = end;
        }
    }
    if start < text.len() {
        let clause = &text[start..];
        if is_glossary_dump_clause(clause, LEGACY_TERMS) {
            removed_any = true;
        } else {
            kept_clauses.push(clause);
        }
    }

    if removed_any {
        kept_clauses.concat().trim().to_string()
    } else {
        text.to_string()
    }
}

fn is_glossary_dump_clause(clause: &str, legacy_terms: &[&str]) -> bool {
    let mut lower = clause.to_ascii_lowercase();
    let mut hits = 0usize;
    for &term in legacy_terms {
        if lower.contains(term) {
            hits += 1;
            lower = lower.replace(term, " ");
        }
    }
    if hits < 5 {
        return false;
    }
    let residual_content = lower
        .chars()
        .filter(|c| {
            c.is_ascii_alphanumeric()
                || ('\u{3400}'..='\u{9FFF}').contains(c)
                || ('\u{F900}'..='\u{FAFF}').contains(c)
        })
        .count();
    residual_content <= 14
}

fn match_asr_scaffold_tag(rest: &str) -> Option<usize> {
    if !rest.starts_with('<') {
        return None;
    }
    if let Some(close_rel) = rest[1..].find('>') {
        if close_rel <= 24 {
            let inner = rest[1..1 + close_rel].trim();
            if inner.eq_ignore_ascii_case("asr_text") || inner.eq_ignore_ascii_case("asr") {
                return Some(close_rel + 2);
            }
        }
    }
    // Handle EOF-truncated `<asr_text` or `<asr_` right at the end of a stream.
    let lower = rest.trim_end().to_ascii_lowercase();
    if rest.len() <= 16
        && (lower == "<asr_text"
            || lower == "<asr_"
            || lower == "<asr"
            || lower.starts_with("<asr_tex"))
    {
        return Some(rest.len());
    }
    None
}

fn trim_trailing_language_prefix(buf: &mut String) {
    // Trim trailing horizontal spaces before inspecting `language <lang...>`.
    let trimmed_end_len = buf.trim_end_matches(|c: char| c == ' ' || c == '\t').len();
    let probe_start = trimmed_end_len.saturating_sub(48);
    // Align probe_start to a valid UTF-8 char boundary.
    let mut scan = probe_start;
    while scan < trimmed_end_len && !buf.is_char_boundary(scan) {
        scan += 1;
    }
    let slice = &buf[scan..trimmed_end_len];
    let lower = slice.to_ascii_lowercase();

    let mut candidate_rel: Option<usize> = None;
    let mut search_from = 0_usize;
    while let Some(rel) = lower[search_from..].find("language") {
        let abs_rel = search_from + rel;
        let before_ok = abs_rel == 0
            || !slice[..abs_rel]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after_idx = abs_rel + "language".len();
        let after = &slice[after_idx..];
        let after_ws_ok = after.starts_with(char::is_whitespace);
        let tail_words: Vec<&str> = after.split_whitespace().collect();
        let tail_ascii_ok = !tail_words.is_empty()
            && tail_words.len() <= 3
            && tail_words
                .iter()
                .all(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphabetic() || c == '-'));
        if before_ok && after_ws_ok && tail_ascii_ok {
            candidate_rel = Some(abs_rel);
        }
        search_from = abs_rel + 1;
    }

    if let Some(rel) = candidate_rel {
        buf.truncate(scan + rel);
        while buf.ends_with([' ', '\t']) {
            buf.pop();
        }
    }
}

fn is_bare_language_scaffold(trimmed: &str) -> bool {
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() < 2 || words.len() > 4 || !words[0].eq_ignore_ascii_case("language") {
        return false;
    }
    if !words[1..]
        .iter()
        .all(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
    {
        return false;
    }
    matches!(
        words[1].to_ascii_lowercase().as_str(),
        "chinese"
            | "english"
            | "cantonese"
            | "japanese"
            | "korean"
            | "french"
            | "german"
            | "spanish"
            | "russian"
            | "arabic"
            | "portuguese"
            | "italian"
            | "thai"
            | "vietnamese"
            | "indonesian"
            | "malay"
            | "turkish"
            | "hindi"
            | "dutch"
            | "polish"
            | "czech"
            | "swedish"
            | "danish"
            | "finnish"
            | "norwegian"
            | "greek"
            | "hungarian"
            | "romanian"
            | "filipino"
            | "persian"
            | "none"
            | "unknown"
            | "auto"
    )
}

pub fn count_content_units(text: &str) -> usize {
    let mut units = 0_usize;
    let mut in_ascii = false;
    for ch in text.chars() {
        if ('\u{3400}'..='\u{9FFF}').contains(&ch) || ('\u{F900}'..='\u{FAFF}').contains(&ch) {
            if in_ascii {
                in_ascii = false;
            }
            units += 1;
        } else if ch.is_ascii_alphanumeric() {
            if !in_ascii {
                units += 2;
                in_ascii = true;
            }
        } else {
            in_ascii = false;
        }
    }
    units
}

fn is_cjk_tail_stopword(ch: char) -> bool {
    matches!(
        ch,
        '的' | '了'
            | '呢'
            | '吗'
            | '吧'
            | '啊'
            | '哦'
            | '嗯'
            | '呃'
            | '额'
            | '这'
            | '个'
            | '那'
            | '也'
            | '就'
            | '说'
            | '下'
            | '点'
            | '是'
            | '在'
            | '有'
            | '和'
    )
}

/// Detects empty, severely shrunken, or head/tail-truncated dictation outputs relative to the
/// deterministic cleaned ASR transcript.
pub fn is_dictation_output_truncated(raw_effective: &str, polished: &str) -> bool {
    let baseline = deterministic_clean_dictation(raw_effective);
    let base_units = count_content_units(&baseline);
    if base_units == 0 {
        return false;
    }
    if polished.trim().is_empty() {
        return true;
    }
    let out_units = count_content_units(polished);
    if base_units >= 16 && out_units.saturating_mul(100) < base_units.saturating_mul(72) {
        return true;
    }

    let base_cjk: Vec<char> = baseline
        .chars()
        .filter(|&c| ('\u{4E00}'..='\u{9FFF}').contains(&c) && !is_cjk_tail_stopword(c))
        .collect();
    if base_cjk.len() >= 14 {
        let out_cjk: Vec<char> = polished
            .chars()
            .filter(|&c| ('\u{4E00}'..='\u{9FFF}').contains(&c) && !is_cjk_tail_stopword(c))
            .collect();
        let probe_len = (base_cjk.len() / 4).clamp(5, 8);
        let min_hits = (probe_len / 2).max(2);
        let window_cap = (probe_len * 4).max(20);

        let tail_probe = &base_cjk[base_cjk.len() - probe_len..];
        let out_tail: Vec<char> = out_cjk.iter().copied().rev().take(window_cap).collect();
        if tail_probe.iter().filter(|c| out_tail.contains(c)).count() < min_hits {
            return true;
        }

        let head_probe = &base_cjk[..probe_len];
        let out_head: Vec<char> = out_cjk.iter().copied().take(window_cap).collect();
        if head_probe.iter().filter(|c| out_head.contains(c)).count() < min_hits {
            return true;
        }
    } else if base_cjk.is_empty() {
        let base_words = extract_distinct_ascii_words(&baseline, 3);
        let pol_words_seq = extract_ordered_ascii_words(polished, 3);
        if base_words.len() >= 10 {
            let base_seq = extract_ordered_ascii_words(&baseline, 3);
            if base_seq.len() >= 10 && !pol_words_seq.is_empty() {
                let head_probe = &base_seq[..4];
                let out_head = &pol_words_seq[..pol_words_seq.len().min(12)];
                if head_probe.iter().filter(|w| out_head.contains(w)).count() < 2 {
                    return true;
                }
                let tail_probe = &base_seq[base_seq.len() - 4..];
                let out_tail_start = pol_words_seq.len().saturating_sub(12);
                let out_tail = &pol_words_seq[out_tail_start..];
                if tail_probe.iter().filter(|w| out_tail.contains(w)).count() < 2 {
                    return true;
                }
            }
        }
    }
    false
}

fn extract_ordered_ascii_words(text: &str, min_len: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            let w = std::mem::take(&mut cur);
            if w.len() >= min_len && !matches!(w.as_str(), "unk" | "sil") {
                out.push(w);
            }
        }
    }
    if !cur.is_empty() && cur.len() >= min_len && !matches!(cur.as_str(), "unk" | "sil") {
        out.push(cur);
    }
    out
}

/// Deterministic lightweight dictation cleanup used as a safe fallback when LLM polishing fails.
pub fn deterministic_clean_dictation(raw: &str) -> String {
    let mut s = sanitize_asr_raw_output(raw);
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

fn is_faithfulness_filler_char(ch: char) -> bool {
    matches!(ch, '呃' | '额' | '嗯' | '啊' | '哦' | '哎' | '诶' | '嘛' | '哈' | '呢')
}

fn tokenize_for_faithfulness(input: &str, normalize_list_cues: bool) -> (Vec<String>, bool) {
    let mut cleaned = strip_redundant_clause_fillers(input);
    for phrase in ["就是说", "然后呢", "怎么说呢", "那个", "这个", "呢个"] {
        cleaned = cleaned.replace(phrase, " ");
    }
    if normalize_list_cues {
        for (cue, rep) in [
            ("第一点", " 1 "),
            ("第1点", " 1 "),
            ("第二点", " 2 "),
            ("第2点", " 2 "),
            ("第三点", " 3 "),
            ("第3点", " 3 "),
            ("第四点", " 4 "),
            ("第4点", " 4 "),
            ("第一", " 1 "),
            ("第二", " 2 "),
            ("第三", " 3 "),
            ("第四", " 4 "),
            ("一、", " 1 "),
            ("二、", " 2 "),
            ("三、", " 3 "),
            ("四、", " 4 "),
        ] {
            cleaned = cleaned.replace(cue, rep);
        }
    }
    let mut tokens = Vec::new();
    let mut ascii_buf = String::new();
    let mut has_cjk = false;
    for ch in cleaned.chars() {
        if ch.is_ascii_alphanumeric() || ch == '%' {
            ascii_buf.push(ch.to_ascii_lowercase());
            continue;
        }
        if !ascii_buf.is_empty() {
            let tok = std::mem::take(&mut ascii_buf);
            if !matches!(tok.as_str(), "um" | "uh") {
                tokens.push(tok);
            }
        }
        if ('\u{3400}'..='\u{9FFF}').contains(&ch) || ('\u{F900}'..='\u{FAFF}').contains(&ch) {
            has_cjk = true;
            if !is_faithfulness_filler_char(ch) {
                tokens.push(ch.to_string());
            }
        }
    }
    if !ascii_buf.is_empty() && !matches!(ascii_buf.as_str(), "um" | "uh") {
        tokens.push(ascii_buf);
    }
    (tokens, has_cjk)
}

fn lcs_len<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let mut prev = vec![0usize; b.len() + 1];
    let mut curr = vec![0usize; b.len() + 1];
    for item_a in a {
        for (j, item_b) in b.iter().enumerate() {
            curr[j + 1] = if item_a == item_b {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
        curr.fill(0);
    }
    prev[b.len()]
}

fn extract_distinct_ascii_words(text: &str, min_len: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            let w = std::mem::take(&mut cur);
            if w.len() >= min_len && !matches!(w.as_str(), "unk" | "sil") && !out.contains(&w) {
                out.push(w);
            }
        }
    }
    if !cur.is_empty()
        && cur.len() >= min_len
        && !matches!(cur.as_str(), "unk" | "sil")
        && !out.contains(&cur)
    {
        out.push(cur);
    }
    out
}

fn has_unauthorized_list_format(raw_effective: &str, polished: &str) -> bool {
    let list_lines = polished
        .lines()
        .filter(|line| {
            let t = line.trim_start();
            t.starts_with("- ")
                || t.starts_with("* ")
                || t.starts_with("• ")
                || t.starts_with("1. ")
                || t.starts_with("2. ")
                || t.starts_with("3. ")
                || t.starts_with("4. ")
                || t.starts_with("5. ")
                || t.starts_with("1、")
                || t.starts_with("2、")
                || t.starts_with("3、")
        })
        .count();
    if list_lines < 2 {
        return false;
    }
    let raw_lower = raw_effective.to_ascii_lowercase();
    let has_first = ["第一", "首先", "一、", "1.", "first"]
        .iter()
        .any(|c| raw_lower.contains(c));
    let has_next = ["第二", "第三", "第四", "其次", "最后", "二、", "三、", "2.", "3.", "second", "third"]
        .iter()
        .any(|c| raw_lower.contains(c));
    !(has_first && has_next)
}

fn has_hallucinated_year_or_time(raw_effective: &str, baseline: &str, polished: &str) -> bool {
    let chars: Vec<char> = polished.chars().collect();
    let raw_lower = raw_effective.to_ascii_lowercase();

    // 1. Check 4-digit years 19xx / 20xx
    let mut i = 0;
    while i + 4 <= chars.len() {
        if chars[i].is_ascii_digit()
            && chars[i + 1].is_ascii_digit()
            && chars[i + 2].is_ascii_digit()
            && chars[i + 3].is_ascii_digit()
        {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            let next_digit = i + 4 < chars.len() && chars[i + 4].is_ascii_digit();
            if !prev_digit && !next_digit {
                let yr: String = chars[i..i + 4].iter().collect();
                if (yr.starts_with("19") || yr.starts_with("20")) && !baseline.contains(&yr) {
                    if yr.starts_with("20")
                        && !raw_lower.contains("twenty")
                        && !raw_lower.contains("two thousand")
                        && !raw_effective.contains("二零")
                        && !raw_effective.contains("二〇")
                    {
                        return true;
                    }
                    if yr.starts_with("19")
                        && !raw_lower.contains("nineteen")
                        && !raw_effective.contains("一九")
                    {
                        return true;
                    }
                }
                i += 4;
                continue;
            }
        }
        i += 1;
    }

    // 2. Check HH:MM hallucinated minutes
    let mut k = 0;
    while k < chars.len() {
        if chars[k].is_ascii_digit() {
            let mut end_h = k;
            while end_h < chars.len() && chars[end_h].is_ascii_digit() {
                end_h += 1;
            }
            let h_len = end_h - k;
            if (h_len == 1 || h_len == 2)
                && end_h + 2 < chars.len()
                && chars[end_h] == ':'
                && chars[end_h + 1].is_ascii_digit()
                && chars[end_h + 2].is_ascii_digit()
                && !chars.get(end_h + 3).is_some_and(|c| c.is_ascii_digit())
                && !(k > 0 && chars[k - 1].is_ascii_digit())
            {
                let mm: String = chars[end_h + 1..end_h + 3].iter().collect();
                if mm != "00" && mm != "30" && !baseline.contains(&mm) {
                    let has_num_cue = raw_effective.chars().any(|c| {
                        matches!(
                            c,
                            '十' | '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '零'
                        )
                    }) || [
                        "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "twenty",
                        "thirty", "forty", "fifty", "one", "two", "three", "four", "five",
                        "six", "seven", "eight", "nine",
                    ]
                    .iter()
                    .any(|w| raw_lower.contains(w));
                    if !has_num_cue {
                        return true;
                    }
                }
            }
            k = end_h;
            continue;
        }
        k += 1;
    }

    false
}

fn collect_authorized_hotword_targets(raw_effective: &str, allowed_hotwords: &[String]) -> Vec<String> {
    let raw_lower = raw_effective.to_ascii_lowercase();
    let mut authorized = Vec::new();
    for entry in allowed_hotwords {
        let Some((canon, aliases)) = crate::hotwords::parse_hotword_entry(entry) else {
            continue;
        };
        let canon_lower = canon.to_ascii_lowercase();
        let mentioned = (!canon_lower.is_empty() && raw_lower.contains(&canon_lower))
            || aliases
                .iter()
                .any(|a| !a.trim().is_empty() && raw_lower.contains(&a.trim().to_ascii_lowercase()))
            || extract_distinct_ascii_words(&canon, 4).iter().any(|cw| {
                raw_lower
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|rw| rw.len() >= 3 && (cw.starts_with(rw) || rw.starts_with(&cw[..4])))
            });
        if mentioned {
            for w in extract_distinct_ascii_words(&canon, 2) {
                if !authorized.contains(&w) {
                    authorized.push(w);
                }
            }
        }
    }
    authorized
}

/// Detects unfaithful LLM dictation rewrites (unauthorized lists, dropped/translated English terms,
/// hallucinated years/times, glossary leaks, unseen fabrication, or high-drift paraphrasing) so
/// `FactGuardVerifyStage` can restore faithful deterministic cleanup instead of degrading accuracy.
pub fn detect_unfaithful_dictation_polish(
    raw_effective: &str,
    polished: &str,
    allowed_hotwords: &[String],
) -> Option<&'static str> {
    if raw_effective.trim().is_empty() || polished.trim().is_empty() {
        return None;
    }

    if has_unauthorized_list_format(raw_effective, polished) {
        return Some("unauthorized_list");
    }

    let baseline = deterministic_clean_dictation(raw_effective);
    let polished_lower = polished.to_ascii_lowercase();
    let polished_has_cjk = polished
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    let auth_hw_ascii = collect_authorized_hotword_targets(raw_effective, allowed_hotwords);

    let base_ascii_all = extract_distinct_ascii_words(&baseline, 3);
    let pol_ascii_check = extract_distinct_ascii_words(polished, 3);
    let mut unmentioned_ascii_count = 0_usize;
    for pw in &pol_ascii_check {
        let is_short_non_acronym = pw.len() < 4 && !polished.contains(&pw.to_ascii_uppercase());
        if is_short_non_acronym
            || matches!(
                pw.as_str(),
                "and" | "the" | "for" | "with" | "that" | "this" | "from" | "cannot" | "will" | "have" | "been"
            )
        {
            continue;
        }
        let matches_base = base_ascii_all.iter().any(|bw| {
            bw == pw
                || (bw.len() >= 4 && pw.len() >= 4 && bw[..4] == pw[..4])
                || (bw.len() >= 4 && bw.starts_with(pw.as_str()))
        });
        let matches_auth_hw = auth_hw_ascii.iter().any(|hw| hw == pw);
        if !matches_base && !matches_auth_hw {
            unmentioned_ascii_count += 1;
        }
    }
    if unmentioned_ascii_count >= 2 {
        return Some("hallucinated_glossary_leak");
    }

    if polished_has_cjk {
        let base_has_cjk = baseline
            .chars()
            .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
        if !base_has_cjk {
            return Some("spontaneous_translation");
        }
        let eng_words = extract_distinct_ascii_words(&baseline, 3);
        if !eng_words.is_empty() && eng_words.len() <= 24 {
            let mut hw_targets = auth_hw_ascii.clone();
            for rule in allowed_hotwords {
                let target = rule.split("<=").next().unwrap_or(rule).trim();
                for w in extract_distinct_ascii_words(target, 2) {
                    if !hw_targets.contains(&w) {
                        hw_targets.push(w);
                    }
                }
            }
            let kept = eng_words
                .iter()
                .filter(|w| {
                    polished_lower.contains(w.as_str())
                        || (w.len() >= 5 && polished_lower.contains(&w[..4]))
                        || hw_targets.iter().any(|hw| polished_lower.contains(hw.as_str()))
                })
                .count();
            let ok = if eng_words.len() <= 4 {
                kept == eng_words.len()
            } else {
                kept * 100 >= eng_words.len() * 80
            };
            if !ok {
                return Some("english_word_dropped");
            }
        }
    }

    if raw_effective.contains("不都") && polished.contains('不') && !polished.contains("不都") {
        return Some("rhetorical_polarity_flip");
    }

    if has_hallucinated_year_or_time(raw_effective, &baseline, polished) {
        return Some("hallucinated_year_or_time");
    }

    let has_list = polished
        .lines()
        .filter(|line| {
            let t = line.trim_start();
            t.starts_with("- ")
                || t.starts_with("* ")
                || t.starts_with("• ")
                || t.starts_with("1. ")
                || t.starts_with("2. ")
                || t.starts_with("3. ")
                || t.starts_with("4. ")
                || t.starts_with("5. ")
                || t.starts_with("1、")
                || t.starts_with("2、")
                || t.starts_with("3、")
        })
        .count()
        >= 2;
    let (base_toks, has_cjk) = tokenize_for_faithfulness(&baseline, has_list);
    let (pol_toks, _) = tokenize_for_faithfulness(polished, has_list);
    if base_toks.len() >= 6 && !pol_toks.is_empty() {
        if pol_toks.len() > base_toks.len() + 5 && pol_toks.len() * 100 > base_toks.len() * 114 {
            return Some("hallucinated_expansion");
        }

        let mut cjk_unseen_run = 0_usize;
        let mut ascii_unseen_run = 0_usize;
        for tok in &pol_toks {
            let is_cjk_tok = tok.chars().count() == 1
                && tok
                    .chars()
                    .next()
                    .is_some_and(|c| ('\u{3400}'..='\u{9FFF}').contains(&c) || ('\u{F900}'..='\u{FAFF}').contains(&c));
            if is_cjk_tok {
                ascii_unseen_run = 0;
                if base_toks.contains(tok) {
                    cjk_unseen_run = 0;
                } else {
                    cjk_unseen_run += 1;
                    if cjk_unseen_run >= 5 {
                        return Some("hallucinated_fabrication");
                    }
                }
            } else if tok.len() >= 3 && tok.chars().all(|c| c.is_ascii_alphabetic()) {
                cjk_unseen_run = 0;
                let stop = matches!(
                    tok.as_str(),
                    "and" | "the" | "for" | "with" | "that" | "this" | "from" | "are" | "was" | "were"
                        | "have" | "has" | "will" | "can" | "not"
                );
                let matched_base = stop
                    || base_toks.iter().any(|bt| {
                        bt == tok || (bt.len() >= 4 && tok.len() >= 4 && bt[..4] == tok[..4])
                    })
                    || auth_hw_ascii.iter().any(|hw| hw == tok);
                if matched_base {
                    ascii_unseen_run = 0;
                } else {
                    ascii_unseen_run += 1;
                    if ascii_unseen_run >= 4 {
                        return Some("hallucinated_fabrication");
                    }
                }
            } else {
                cjk_unseen_run = 0;
                ascii_unseen_run = 0;
            }
        }
    }

    if base_toks.len() >= 10 && !pol_toks.is_empty() {
        if has_cjk {
            let hw_credit = if unmentioned_ascii_count <= 1 {
                let mut hw_extra_pool = Vec::new();
                for w in &auth_hw_ascii {
                    hw_extra_pool.push(w.clone());
                }
                pol_toks
                    .iter()
                    .filter(|t| hw_extra_pool.contains(t) && !base_toks.contains(t))
                    .count()
                    .min(4)
            } else {
                0
            };
            let eff_pol_len = pol_toks.len().saturating_sub(hw_credit).max(1);
            let lcs = lcs_len(&base_toks, &pol_toks);
            let recall = lcs as f64 / base_toks.len() as f64;
            let precision = lcs as f64 / eff_pol_len as f64;
            let (min_r, min_p) = if base_toks.len() <= 18 {
                (0.85, 0.78)
            } else if base_toks.len() >= 45 {
                (0.78, 0.79)
            } else {
                (0.75, 0.77)
            };
            if recall < min_r || precision < min_p {
                return Some("excessive_content_drift");
            }
        } else {
            let base_chars: Vec<char> = baseline
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            let pol_chars: Vec<char> = polished
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            if base_chars.len() >= 30 {
                if pol_chars.is_empty() {
                    return Some("spontaneous_translation");
                }
                let clcs = lcs_len(&base_chars, &pol_chars);
                let recall = clcs as f64 / base_chars.len() as f64;
                let precision = clcs as f64 / pol_chars.len() as f64;
                if recall < 0.78 || precision < 0.78 {
                    return Some("excessive_content_drift");
                }
            }
        }
    }

    None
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

    #[test]
    fn sanitize_asr_raw_output_strips_qwen3_language_and_control_tags() {
        assert_eq!(sanitize_asr_raw_output("language Chinese<asr_text>"), "");
        assert_eq!(sanitize_asr_raw_output("  language Chinese chaoshan<asr_text> "), "");
        assert_eq!(sanitize_asr_raw_output("language Chinese"), "");
        assert_eq!(
            sanitize_asr_raw_output("language Chinese<asr_text>今天先把语音识别生命周期彻底修好。"),
            "今天先把语音识别生命周期彻底修好。"
        );
        assert_eq!(
            sanitize_asr_raw_output("前面一句正常，language Chinese<asr_text>后面一句继续。<|im_end|>"),
            "前面一句正常，后面一句继续。"
        );
        assert_eq!(
            sanitize_asr_raw_output("测试收尾截断 language English<asr_tex"),
            "测试收尾截断"
        );
        assert_eq!(
            sanitize_asr_raw_output("<|audio_start|>你好<|endoftext|><asr_text>世界"),
            "你好世界"
        );
        assert_eq!(
            sanitize_asr_raw_output("我们在讨论 language model 的性能问题"),
            "我们在讨论 language model 的性能问题"
        );
    }

    #[test]
    fn is_dictation_output_truncated_catches_empty_shortened_and_tail_dropped_outputs() {
        let long_speech = "今天我们在公司开会讨论了新版本的上线计划，首先第一点要先把语音识别的稳定性修好，其次第二点要补充自动化测试覆盖所有边界情况，最后第三点大家分头检查各自模块的日志并准时发布。";
        assert!(is_dictation_output_truncated(long_speech, ""));
        assert!(is_dictation_output_truncated(
            long_speech,
            "今天我们在公司开会讨论了新版本的上线计划。"
        ));
        // Tail sentences dropped (>= 24 content units missing and end probe absent)
        assert!(is_dictation_output_truncated(
            long_speech,
            "今天我们在公司开会讨论了新版本的上线计划，首先第一点要先把语音识别的稳定性修好，其次第二点。"
        ));
        // Good polish keeping full meaning + trailing sentences must pass
        assert!(!is_dictation_output_truncated(
            long_speech,
            "今天我们在公司开会讨论了新版本的上线计划：\n1. 先把语音识别的稳定性修好。\n2. 补充自动化测试覆盖边界情况。\n3. 大家分头检查模块日志并准时发布。"
        ));
    }

    #[test]
    fn faithfulness_guard_catches_hallucinations_translations_and_lists_while_allowing_clean_edits() {
        // S03 paraphrase hallucination
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "学学家们可以得出结论暗物质对其他暗物质的影响方式与普通物质相同",
                "天文学家们可以得出结论：暗物质与其他暗物质之间的相互作用方式与普通物质相同。",
                &[]
            ),
            Some("excessive_content_drift")
        );
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "科学家们可以得出结论暗物质对其他暗物质的影响方式与普通物质相同",
                "科学家们可以得出结论，暗物质对其他暗物质的影响方式与普通物质相同。",
                &[]
            ),
            None
        );

        // Unauthorized list vs explicit enumerated list
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "今天把各位都叫过来啊主要咱讨论一下小区环境包括居住安全和业主意见",
                "今天把各位都叫过来，讨论以下问题：\n1. 小区整体环境。\n2. 居住安全。",
                &[]
            ),
            Some("unauthorized_list")
        );
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "第一点先把语音修好，第二点补充测试并准时发布。",
                "1. 先把语音修好。\n2. 补充测试并准时发布。",
                &[]
            ),
            None
        );

        // S05 English code-switch translated to Chinese
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "我的 PARENTS 我的妈妈是 CHEMISTRY 老师我的爸爸是 HISTORY 老师",
                "我对我的父母：我妈妈是化学老师，我爸爸是历史老师。",
                &[]
            ),
            Some("english_word_dropped")
        );
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "我的 PARENTS 我的妈妈是 CHEMISTRY 老师我的爸爸是 HISTORY 老师",
                "我的 parents，我妈妈是 Chemistry 老师，我爸爸是 History 老师。",
                &[]
            ),
            None
        );

        // M07 hallucinated year / time
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "IT WAS ELVEN O'CLOCK DECEMBER SIXTETH NI九ENINTY ONE",
                "It was 10:06 on December 9th, 2023.",
                &[]
            ),
            Some("hallucinated_year_or_time")
        );

        // Spontaneous English->Chinese translation on pure English dictation
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "WE ALSO FELT LUCKY TO WITNESS THE TRANSFORMATION OF THE WHOLE COUNTRY",
                "我们也很幸运地见证了整个国家的转型。",
                &[]
            ),
            Some("spontaneous_translation")
        );

        // Short-sentence rhetorical polarity flip
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "嗯运动啊男生一般不都喜欢运动",
                "男生一般不喜欢运动。",
                &[]
            ),
            Some("rhetorical_polarity_flip")
        );

        // Live glossary-leak & fabrication hallucination case
        assert!(
            detect_unfaithful_dictation_polish(
                "看看能不能在 macOS 上面跑 Metal 加速？或者在 PC 端的 GPU 上跑。",
                "首先：\n1. 可以看看 ASR 模型能不能在 Mac OS 上跑。\n2. 或者看看 DMG 文件夹里有什么内容？\n3. 还有 ChatGPT、Claude、Kimi、DeepSeek、OpenAI、Anthropic、Gemini、Cursor、GitHub、Markdown、Qwen 等这些术语，可以再查一下",
                &[
                    "ChatGPT".to_string(),
                    "Claude".to_string(),
                    "DeepSeek".to_string(),
                ]
            )
            .is_some()
        );

        // M02 tail-sentence drop must trigger truncation guard
        assert!(is_dictation_output_truncated(
            "有些人认为他是对的，但也有很多人持相反意见；他们认为太阳系是围绕着地球运转的，太阳也是。甚至其他恒星也是。",
            "有些人认为他是对的，但也有很多人持反对意见。\n他们认为太阳系是围绕着地球运转的，太阳也是。"
        ));

        // M07 trailing English continuation fabrication must trigger faithfulness guard
        assert!(
            detect_unfaithful_dictation_polish(
                "I'm going to talk about how AI and mankind can coexist. But first, we have to rethink about our human values. I knew that if in one hour.",
                "I'm going to talk about how AI and mankind can coexist. But first, we have to rethink about our human values. I knew that if I can get to the airport on time, I'll be able to catch the flight.",
                &[]
            )
            .is_some()
        );

        // Clean homophone + Arabic numeral + filler strip must still pass cleanly
        assert_eq!(
            detect_unfaithful_dictation_polish(
                "呃我们在二零二六年测试一下加南地区的数据",
                "我们在2026年测试一下迦南地区的数据。",
                &[]
            ),
            None
        );

        // Raw ASR glossary dump sanitization
        assert_eq!(
            sanitize_asr_raw_output(
                "ChatGPT、Claude、Kimi、DeepSeek、OpenAI、Anthropic、Gemini、Cursor、GitHub、Markdown、Qwen。看看能不能在 macOS 上跑 Metal。"
            ),
            "看看能不能在 macOS 上跑 Metal。"
        );

        // Leading/duplicate sentence-end punctuation and empty book-title quotes
        assert_eq!(
            post_clean_dictation_output("。桥下垂直净空15米。。"),
            "桥下垂直净空15米。"
        );
        assert_eq!(sanitize_asr_raw_output("《》桥下"), "桥下");
    }

    #[test]
    fn strip_llm_commentary_span_trims_chatter_and_preserves_valid_outputs() {
        assert_eq!(
            strip_llm_commentary_span(
                "好的，已为您整理如下：\n明天上午 9 点开会。\n（已删除口水词）",
                "呃明天上午九点开会"
            ),
            "明天上午 9 点开会。"
        );
        assert_eq!(
            strip_llm_commentary_span(
                "Sure, here is the cleaned text:\nLet's ship the release tomorrow morning.\nHope this helps!",
                "um let's ship the release tomorrow morning"
            ),
            "Let's ship the release tomorrow morning."
        );
        assert_eq!(
            strip_llm_commentary_span(
                "已整理：\n2026年12月18日开会。\n（完）",
                "二零二六年十二月十八日开会"
            ),
            "2026年12月18日开会。"
        );
        assert_eq!(
            strip_llm_commentary_span(
                "明天 14:30 开会。\n顺便带上电脑。\n（已优化格式）",
                "呃明天下午两点半开会，顺便带上电脑"
            ),
            "明天 14:30 开会。\n顺便带上电脑。"
        );
        // Preserve multi-item numbered list outputs intact.
        let list_out = "我姓章，有 6 位密码：\n1. 先修一下热键。\n2. 去掉那个笔记本。\n3. 重新测试一遍。";
        assert_eq!(
            strip_llm_commentary_span(
                list_out,
                "嗯我姓章立早章有六位密码第一点先修一下热键第二点去掉那个笔记本第三点重新测试一遍"
            ),
            list_out
        );
        // Preserve single-sentence outputs, short inputs, and unanchored wholesale rewrites.
        assert_eq!(strip_llm_commentary_span("我姓章。", "我姓章立早章"), "我姓章。");
        assert_eq!(strip_llm_commentary_span("2026年12月18日", "二零二六年十二月十八日"), "2026年12月18日");
        assert_eq!(strip_llm_commentary_span("说明。\n好的。", "a"), "说明。\n好的。");
        let rewrite = "Completely different phrasing.\nAnother unrelated sentence.";
        assert_eq!(strip_llm_commentary_span(rewrite, "今天天气真不错"), rewrite);
        // Preserve interior short connectors between anchored sentences.
        assert_eq!(
            strip_llm_commentary_span(
                "好的，已整理：\n明天开会。\n嗯。\n后天发布。\n以上。",
                "明天开会后天发布"
            ),
            "明天开会。\n嗯。\n后天发布。"
        );
        // Preserve leading newline when all sentences anchor (list continuation).
        assert_eq!(
            strip_llm_commentary_span("\n2. 接着说第二点。\n3. 最后补充第三点。", "接着说第二点最后补充第三点"),
            "\n2. 接着说第二点。\n3. 最后补充第三点。"
        );
    }
}
