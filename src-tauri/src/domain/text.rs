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
