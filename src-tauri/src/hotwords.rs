use pinyin::{ToPinyin, ToPinyinMulti};
use std::collections::HashSet;

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

fn char_pinyins(ch: char) -> Vec<&'static str> {
    if !is_cjk_char(ch) {
        return Vec::new();
    }
    if let Some(multi) = ch.to_pinyin_multi() {
        let list: Vec<&'static str> = multi.into_iter().map(|p| p.plain()).collect();
        if !list.is_empty() {
            return list;
        }
    }
    if let Some(single) = ch.to_pinyin() {
        return vec![single.plain()];
    }
    Vec::new()
}

fn fuzzy_syllable(s: &str) -> String {
    let mut out = s.to_ascii_lowercase();
    if let Some(rest) = out.strip_prefix("zh") {
        out = format!("z{rest}");
    } else if let Some(rest) = out.strip_prefix("ch") {
        out = format!("c{rest}");
    } else if let Some(rest) = out.strip_prefix("sh") {
        out = format!("s{rest}");
    } else if let Some(rest) = out.strip_prefix('l') {
        out = format!("n{rest}");
    }
    if let Some(stem) = out.strip_suffix("ing") {
        out = format!("{stem}in");
    } else if let Some(stem) = out.strip_suffix("eng") {
        out = format!("{stem}en");
    } else if let Some(stem) = out.strip_suffix("ang") {
        out = format!("{stem}an");
    }
    out
}

fn loose_consonant_syllable(s: &str) -> String {
    let base = fuzzy_syllable(s);
    if let Some(rest) = base.strip_prefix('p') {
        format!("b{rest}")
    } else if let Some(rest) = base.strip_prefix('t') {
        format!("d{rest}")
    } else if let Some(rest) = base.strip_prefix('k') {
        format!("g{rest}")
    } else if let Some(rest) = base.strip_prefix('q') {
        format!("j{rest}")
    } else if let Some(rest) = base.strip_prefix('x') {
        format!("s{rest}")
    } else if let Some(rest) = base.strip_prefix('f') {
        format!("h{rest}")
    } else {
        base
    }
}

fn chars_exact_match(a: &[&'static str], b: &[&'static str]) -> bool {
    a.iter().any(|pa| b.contains(pa))
}

fn chars_fuzzy_match(a: &[&'static str], b: &[&'static str]) -> bool {
    for pa in a {
        let fa = fuzzy_syllable(pa);
        if b.iter().any(|pb| fuzzy_syllable(pb) == fa) {
            return true;
        }
    }
    false
}

fn chars_loose_match(a: &[&'static str], b: &[&'static str]) -> bool {
    for pa in a {
        let la = loose_consonant_syllable(pa);
        if b.iter().any(|pb| loose_consonant_syllable(pb) == la) {
            return true;
        }
    }
    false
}

#[derive(Clone)]
struct CjkHotword {
    chars: Vec<char>,
    pinyins: Vec<Vec<&'static str>>,
}

#[derive(Clone)]
struct AsciiHotword {
    canonical: String,
    compact_lower: String,
}

#[derive(Clone)]
struct AliasRule {
    alias_chars: Vec<char>,
    canonical: String,
    pure_cjk: bool,
    cjk_pinyins: Vec<Vec<&'static str>>,
    allow_pinyin: bool,
    exclude_cloud_infra_or_weather: bool,
}

/// Parses either a plain hotword (`"DeepSeek"`) or an explicit alias rule
/// (`"Claude <= 克劳德, 可劳德"` / `"Claude <- 克劳德"` / `"Claude ← 克劳德"`).
pub fn parse_hotword_entry(raw: &str) -> Option<(String, Vec<String>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    for delim in ["<=", "<-", "←"] {
        if let Some((left, right)) = trimmed.split_once(delim) {
            let canonical = left.trim();
            if canonical.is_empty() {
                return None;
            }
            let aliases = right
                .split(['、', '，', ',', '；', ';', '|', '/'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            return Some((canonical.to_string(), aliases));
        }
    }

    Some((trimmed.to_string(), Vec::new()))
}

/// Strips `Target <= alias1, alias2` suffixes so LLM system prompts receive clean canonical terms.
pub fn extract_canonical_hotwords(hotwords: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in hotwords {
        if let Some((canonical, _)) = parse_hotword_entry(raw) {
            if seen.insert(canonical.to_ascii_lowercase()) {
                out.push(canonical);
            }
        }
    }
    out
}

fn is_ai_tech_context(text: &str, app_context: Option<&str>) -> bool {
    let lower_text = text.to_ascii_lowercase();
    const TEXT_CUES: &[&str] = &[
        "模型",
        "大模型",
        "ai",
        "gpt",
        "chatgpt",
        "claude",
        "kimi",
        "deepseek",
        "gemini",
        "openai",
        "anthropic",
        "qwen",
        "千问",
        "豆包",
        "提示词",
        "prompt",
        "api",
        "sdk",
        "token",
        "agent",
        "代码",
        "编程",
        "接口",
        "插件",
        "cursor",
        "github",
        "vscode",
        "vs code",
        "mcp",
        "rag",
        "推理",
        "量化",
        "部署",
        "微调",
        "脚本",
        "函数",
        "终端",
        "开源",
    ];
    if TEXT_CUES.iter().any(|cue| lower_text.contains(cue)) {
        return true;
    }

    if let Some(ctx) = app_context {
        let lower_ctx = ctx.to_ascii_lowercase();
        const APP_CUES: &[&str] = &[
            "code",
            "cursor",
            "antigravity",
            "trae",
            "windsurf",
            "idea",
            "pycharm",
            "webstorm",
            "terminal",
            "powershell",
            "cmd",
            "github",
            "chatgpt",
            "claude",
            "kimi",
            "deepseek",
            "gemini",
            "openai",
            "anthropic",
            "notion",
            "obsidian",
            "typora",
            "zed",
            "nvim",
            "neovim",
        ];
        if APP_CUES.iter().any(|cue| lower_ctx.contains(cue)) {
            return true;
        }
    }

    false
}

fn is_cloud_infra_or_weather_context(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const GUARD_CUES: &[&str] = &[
        "阿里云",
        "腾讯云",
        "华为云",
        "百度云",
        "金山云",
        "icloud",
        "cloudflare",
        "cloud drive",
        "nextcloud",
        "owncloud",
        "cloud computing",
        "云盘",
        "云端",
        "云计算",
        "天气",
        "云朵",
        "乌云",
        "白云",
        "多云",
    ];
    GUARD_CUES.iter().any(|cue| lower.contains(cue))
}

fn build_alias_rule(
    alias: &str,
    canonical: &str,
    allow_pinyin_for_cjk: bool,
    exclude_cloud_infra_or_weather: bool,
) -> Option<AliasRule> {
    let alias_trimmed = alias.trim();
    let canonical_trimmed = canonical.trim();
    if alias_trimmed.is_empty() || canonical_trimmed.is_empty() {
        return None;
    }
    let alias_chars: Vec<char> = alias_trimmed.chars().map(|c| c.to_ascii_lowercase()).collect();
    let pure_cjk = alias_chars.len() >= 2 && alias_chars.iter().all(|&c| is_cjk_char(c));
    let cjk_pinyins = if pure_cjk {
        let pys: Vec<Vec<&'static str>> = alias_chars.iter().map(|&c| char_pinyins(c)).collect();
        if pys.iter().all(|p| !p.is_empty()) {
            pys
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    Some(AliasRule {
        alias_chars,
        canonical: canonical_trimmed.to_string(),
        pure_cjk,
        cjk_pinyins,
        allow_pinyin: pure_cjk && allow_pinyin_for_cjk,
        exclude_cloud_infra_or_weather,
    })
}

fn matches_alias_non_cjk_at(chars: &[char], idx: usize, pattern_chars: &[char]) -> bool {
    let plen = pattern_chars.len();
    if plen == 0 || idx + plen > chars.len() {
        return false;
    }
    if pattern_chars[0].is_ascii_alphanumeric() && idx > 0 && chars[idx - 1].is_ascii_alphanumeric() {
        return false;
    }
    if pattern_chars[plen - 1].is_ascii_alphanumeric()
        && idx + plen < chars.len()
        && chars[idx + plen].is_ascii_alphanumeric()
    {
        return false;
    }
    for j in 0..plen {
        if chars[idx + j].to_ascii_lowercase() != pattern_chars[j] {
            return false;
        }
    }
    true
}

fn pinyin_window_matches(window_pinyins: &[Vec<&'static str>], target_pinyins: &[Vec<&'static str>]) -> bool {
    let len = target_pinyins.len();
    if window_pinyins.len() != len {
        return false;
    }
    if len == 2 {
        return chars_exact_match(&window_pinyins[0], &target_pinyins[0])
            && chars_exact_match(&window_pinyins[1], &target_pinyins[1]);
    }
    if len < 3 {
        return false;
    }

    let mut loose_only_count = 0usize;
    for idx in 0..len {
        if chars_fuzzy_match(&window_pinyins[idx], &target_pinyins[idx]) {
            continue;
        }
        if chars_loose_match(&window_pinyins[idx], &target_pinyins[idx]) {
            loose_only_count += 1;
            if loose_only_count > 1 {
                return false;
            }
            continue;
        }
        return false;
    }
    true
}

fn apply_alias_rules(text: &str, rules: &[AliasRule], skip_cloud_guard: bool) -> String {
    if text.is_empty() || rules.is_empty() {
        return text.to_string();
    }

    let mut sorted: Vec<&AliasRule> = rules.iter().collect();
    sorted.sort_by(|a, b| b.alias_chars.len().cmp(&a.alias_chars.len()));

    let src_chars: Vec<char> = text.chars().collect();
    let need_pinyins = sorted.iter().any(|r| r.allow_pinyin && !r.cjk_pinyins.is_empty());
    let src_pinyins: Vec<Vec<&'static str>> = if need_pinyins {
        src_chars.iter().map(|&c| char_pinyins(c)).collect()
    } else {
        Vec::new()
    };

    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0usize;
    while i < src_chars.len() {
        let mut matched: Option<(usize, &str)> = None;
        for rule in &sorted {
            if skip_cloud_guard && rule.exclude_cloud_infra_or_weather {
                continue;
            }
            let rlen = rule.alias_chars.len();
            if rlen == 0 || i + rlen > src_chars.len() {
                continue;
            }
            if rule.pure_cjk {
                if !src_chars[i..i + rlen].iter().all(|&c| is_cjk_char(c)) {
                    continue;
                }
                if src_chars[i..i + rlen] == rule.alias_chars[..] {
                    matched = Some((rlen, rule.canonical.as_str()));
                    break;
                }
                if rule.allow_pinyin
                    && !rule.cjk_pinyins.is_empty()
                    && pinyin_window_matches(&src_pinyins[i..i + rlen], &rule.cjk_pinyins)
                {
                    matched = Some((rlen, rule.canonical.as_str()));
                    break;
                }
            } else if matches_alias_non_cjk_at(&src_chars, i, &rule.alias_chars) {
                matched = Some((rlen, rule.canonical.as_str()));
                break;
            }
        }

        if let Some((len, canonical)) = matched {
            out.push_str(canonical);
            i += len;
        } else {
            out.push(src_chars[i]);
            i += 1;
        }
    }
    out
}

fn builtin_tier1_rules() -> Vec<AliasRule> {
    const SPECS: &[(&str, &[&str])] = &[
        (
            "ChatGPT",
            &[
                "恰特gpt",
                "恰特 gpt",
                "插的gpt",
                "插的 gpt",
                "查特gpt",
                "查特 gpt",
                "茶特gpt",
                "茶特 gpt",
                "拆特gpt",
                "差特gpt",
                "恰特鸡皮提",
                "chat gpt",
                "chat-gpt",
                "chat gbt",
                "chatgpt",
            ],
        ),
        (
            "Claude",
            &[
                "克劳德",
                "克洛德",
                "可劳德",
                "客劳德",
                "克老德",
                "克劳的",
                "克劳得",
                "claud",
                "claudy",
                "claude",
            ],
        ),
        ("Kimi", &["kimmy", "kimi"]),
        (
            "DeepSeek",
            &[
                "地普西克",
                "蒂普西克",
                "迪普西克",
                "底普西克",
                "deep seek",
                "deep-seek",
                "deep sick",
                "deepsick",
                "deepseek",
            ],
        ),
        ("Anthropic", &["安索皮克", "安斯罗皮克", "anthropic"]),
        ("OpenAI", &["open ai", "open-ai", "openai"]),
        ("Gemini", &["杰米尼", "杰米奈", "gemini"]),
        ("Cursor", &["科瑟", "cursor"]),
        ("GitHub", &["git hub", "git-hub", "吉特哈布", "github"]),
        ("Markdown", &["mark down", "mark-down", "玛克当", "markdown"]),
        ("TypeScript", &["type script", "typescript"]),
        ("JavaScript", &["java script", "javascript"]),
        ("PowerShell", &["power shell", "powershell"]),
        ("Python", &["派森", "python"]),
        ("Docker", &["道客", "docker"]),
        ("Ollama", &["奥拉马", "ollama"]),
        ("Whisper", &["威斯珀", "whisper"]),
        ("Raycast", &["ray cast", "raycast"]),
        ("DirectML", &["direct ml", "directml"]),
        ("VS Code", &["vs code", "vscode"]),
        ("macOS", &["mac os", "macos"]),
        ("Notion", &["notion"]),
        ("Figma", &["figma"]),
        ("Tauri", &["tauri"]),
        ("CUDA", &["cuda"]),
        ("Vulkan", &["vulkan"]),
        ("Qwen", &["qwen"]),
        ("iOS", &["ios"]),
        ("JSON", &["json"]),
        ("SQL", &["sql"]),
        ("API", &["api"]),
        ("SDK", &["sdk"]),
        ("MCP", &["mcp"]),
        ("RAG", &["rag"]),
        ("LLM", &["llm"]),
    ];

    let mut rules = Vec::new();
    for &(canonical, aliases) in SPECS {
        for &alias in aliases {
            let cjk_len = if alias.chars().all(is_cjk_char) {
                alias.chars().count()
            } else {
                0
            };
            // Enable pinyin fuzzy matching only for >=3-char Tier-1 CJK transliterations
            // so 2-char words like "科瑟"/"派森"/"道客" never mis-fire on homophones.
            if let Some(rule) = build_alias_rule(alias, canonical, cjk_len >= 3, false) {
                rules.push(rule);
            }
        }
    }
    rules
}

fn builtin_tier2_rules(text_lower: &str) -> Vec<AliasRule> {
    let mut rules = Vec::new();
    for &(alias, canonical, cloud_guard) in &[
        ("cloud", "Claude", true),
        ("clouds", "Claude", true),
        ("crowd", "Claude", true),
        ("基米", "Kimi", false),
        ("奇米", "Kimi", false),
        ("吉米", "Kimi", false),
        ("凯米", "Kimi", false),
        ("启米", "Kimi", false),
        ("起米", "Kimi", false),
        ("give me", "Kimi", false),
        ("key me", "Kimi", false),
        ("ki mi", "Kimi", false),
        ("k me", "Kimi", false),
        ("机密模型", "Kimi 模型", false),
        ("gpt4o", "GPT-4o", false),
        ("gpt 4o", "GPT-4o", false),
        ("gpt4", "GPT-4", false),
        ("gpt 4", "GPT-4", false),
        ("gpt", "GPT", false),
        ("普朗普特", "Prompt", false),
        ("prompt", "Prompt", false),
        ("agent", "Agent", false),
    ] {
        if let Some(rule) = build_alias_rule(alias, canonical, false, cloud_guard) {
            rules.push(rule);
        }
    }

    if text_lower.contains("模型") || text_lower.contains("api") || text_lower.contains("ai") {
        for alias in ["deep seat", "deep sea"] {
            if let Some(rule) = build_alias_rule(alias, "DeepSeek", false, false) {
                rules.push(rule);
            }
        }
    }

    rules
}

fn build_ascii_variants(term: &str) -> Vec<String> {
    let lower = term.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Vec::new();
    }
    let mut variants = Vec::new();
    variants.push(lower.clone());
    if lower.contains('-') || lower.contains('_') {
        let spaced = lower.replace(['-', '_'], " ");
        if !variants.contains(&spaced) {
            variants.push(spaced);
        }
        let compact = lower.replace(['-', '_', ' '], "");
        if compact.len() >= 4 && !variants.contains(&compact) {
            variants.push(compact);
        }
    } else if !lower.contains(' ') {
        // Also support split camel/compound words only if multi-part uppercase exists (e.g. DeepSeek -> "deep seek").
        let mut spaced = String::new();
        let trimmed = term.trim();
        for (i, ch) in trimmed.chars().enumerate() {
            if i > 0 && ch.is_ascii_uppercase() {
                let prev = trimmed.chars().nth(i - 1).unwrap_or(' ');
                if prev.is_ascii_lowercase() {
                    spaced.push(' ');
                }
            }
            spaced.push(ch.to_ascii_lowercase());
        }
        if spaced != lower && spaced.contains(' ') && !variants.contains(&spaced) {
            variants.push(spaced);
        }
    }
    variants
}

fn matches_ascii_at(chars: &[char], idx: usize, pattern_chars: &[char]) -> bool {
    let plen = pattern_chars.len();
    if plen == 0 || idx + plen > chars.len() {
        return false;
    }
    if idx > 0 && chars[idx - 1].is_ascii_alphanumeric() {
        return false;
    }
    if idx + plen < chars.len() && chars[idx + plen].is_ascii_alphanumeric() {
        return false;
    }
    for j in 0..plen {
        if chars[idx + j].to_ascii_lowercase() != pattern_chars[j] {
            return false;
        }
    }
    true
}

fn replace_ascii_hotwords(text: &str, ascii_terms: &[AsciiHotword]) -> String {
    if ascii_terms.is_empty() {
        return text.to_string();
    }
    let mut rules: Vec<(Vec<char>, &str)> = Vec::new();
    for term in ascii_terms {
        for v in build_ascii_variants(&term.canonical) {
            rules.push((v.chars().collect(), term.canonical.as_str()));
        }
        if !rules
            .iter()
            .any(|(pat, _)| pat.iter().collect::<String>() == term.compact_lower)
        {
            rules.push((term.compact_lower.chars().collect(), term.canonical.as_str()));
        }
    }
    rules.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

    let src_chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0usize;
    while i < src_chars.len() {
        let mut matched: Option<(usize, &str)> = None;
        for (pat, canonical) in &rules {
            if matches_ascii_at(&src_chars, i, pat) {
                matched = Some((pat.len(), *canonical));
                break;
            }
        }
        if let Some((len, canonical)) = matched {
            out.push_str(canonical);
            i += len;
        } else {
            out.push(src_chars[i]);
            i += 1;
        }
    }
    out
}

fn cjk_window_matches(window_pinyins: &[Vec<&'static str>], hw: &CjkHotword) -> bool {
    if window_pinyins.len() != hw.chars.len() {
        return false;
    }
    pinyin_window_matches(window_pinyins, &hw.pinyins)
}

fn replace_cjk_hotwords(text: &str, cjk_terms: &[CjkHotword]) -> String {
    if cjk_terms.is_empty() {
        return text.to_string();
    }
    let src_chars: Vec<char> = text.chars().collect();
    let src_pinyins: Vec<Vec<&'static str>> = src_chars.iter().map(|&c| char_pinyins(c)).collect();

    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0usize;
    while i < src_chars.len() {
        if !is_cjk_char(src_chars[i]) {
            out.push(src_chars[i]);
            i += 1;
            continue;
        }

        let mut replaced_len = 0usize;
        for hw in cjk_terms {
            let hlen = hw.chars.len();
            if i + hlen > src_chars.len() {
                continue;
            }
            if !src_chars[i..i + hlen].iter().all(|&c| is_cjk_char(c)) {
                continue;
            }
            if src_chars[i..i + hlen] == hw.chars[..] {
                replaced_len = hlen;
                for &ch in &hw.chars {
                    out.push(ch);
                }
                break;
            }
            if cjk_window_matches(&src_pinyins[i..i + hlen], hw) {
                replaced_len = hlen;
                for &ch in &hw.chars {
                    out.push(ch);
                }
                break;
            }
        }

        if replaced_len > 0 {
            i += replaced_len;
        } else {
            out.push(src_chars[i]);
            i += 1;
        }
    }
    out
}

/// Applies zero-latency Rust phonetic (pinyin + fuzzy Mandarin), cross-script AI/tech
/// transliteration rules, explicit `Target <= alias1, alias2` custom aliases, and boundary-safe
/// ASCII hotword pre-correction before fast-path or LLM polishing.
pub fn apply_pinyin_hotwords_with_context(
    text: &str,
    hotwords: &[String],
    app_context: Option<&str>,
) -> String {
    if text.trim().is_empty() {
        return text.to_string();
    }

    let mut seen_canonical = HashSet::new();
    let mut user_alias_rules: Vec<AliasRule> = Vec::new();
    let mut cjk_terms: Vec<CjkHotword> = Vec::new();
    let mut ascii_terms: Vec<AsciiHotword> = Vec::new();

    for raw_hw in hotwords {
        let Some((canonical, aliases)) = parse_hotword_entry(raw_hw) else {
            continue;
        };

        for alias in aliases {
            if let Some(rule) = build_alias_rule(&alias, &canonical, true, false) {
                user_alias_rules.push(rule);
            }
        }

        if !seen_canonical.insert(canonical.to_ascii_lowercase()) {
            continue;
        }

        let chars: Vec<char> = canonical.chars().collect();
        let cjk_count = chars.iter().filter(|&&c| is_cjk_char(c)).count();

        if cjk_count == chars.len() && chars.len() >= 2 {
            let pinyins: Vec<Vec<&'static str>> = chars.iter().map(|&c| char_pinyins(c)).collect();
            if pinyins.iter().all(|p| !p.is_empty()) {
                cjk_terms.push(CjkHotword { chars, pinyins });
            }
        } else if chars.iter().any(|c| c.is_ascii_alphanumeric()) && chars.len() >= 2 {
            ascii_terms.push(AsciiHotword {
                compact_lower: canonical.to_ascii_lowercase(),
                canonical,
            });
        }
    }

    // 1. User explicit alias rules (`Target <= alias1, alias2`) run first.
    let after_user_aliases = apply_alias_rules(text, &user_alias_rules, false);

    // 2. Built-in Tier-1 unconditional cross-script transliterations.
    let tier1 = builtin_tier1_rules();
    let after_tier1 = apply_alias_rules(&after_user_aliases, &tier1, false);

    // 3. Built-in Tier-2 context-gated disambiguation (re-evaluated after Tier 1).
    let after_tier2 = if is_ai_tech_context(&after_tier1, app_context) {
        let skip_cloud_guard = is_cloud_infra_or_weather_context(&after_tier1);
        let tier2 = builtin_tier2_rules(&after_tier1.to_ascii_lowercase());
        apply_alias_rules(&after_tier1, &tier2, skip_cloud_guard)
    } else {
        after_tier1
    };

    // 4. Plain user hotwords (longer terms win first so multi-word phrases aren't partially shadowed).
    cjk_terms.sort_by(|a, b| b.chars.len().cmp(&a.chars.len()));
    ascii_terms.sort_by(|a, b| b.canonical.chars().count().cmp(&a.canonical.chars().count()));

    let step4 = replace_ascii_hotwords(&after_tier2, &ascii_terms);
    replace_cjk_hotwords(&step4, &cjk_terms)
}

/// Backward-compatible hotword pre-corrector without active window metadata.
pub fn apply_pinyin_hotwords(text: &str, hotwords: &[String]) -> String {
    apply_pinyin_hotwords_with_context(text, hotwords, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_exact_two_char_homophones() {
        let hw = vec!["热词".to_string(), "时音".to_string()];
        assert_eq!(
            apply_pinyin_hotwords("我感觉热刺和时因识别效果还可以", &hw),
            "我感觉热词和时音识别效果还可以"
        );
    }

    #[test]
    fn replaces_fuzzy_three_plus_char_terms() {
        let hw = vec![
            "拣备仓".to_string(),
            "发货仓".to_string(),
            "高周转区".to_string(),
        ];
        assert_eq!(
            apply_pinyin_hotwords("帮我查一下减配仓和发货苍以及高周转去的库存", &hw),
            "帮我查一下拣备仓和发货仓以及高周转区的库存"
        );
    }

    #[test]
    fn replaces_ascii_terms_with_word_boundaries() {
        let hw = vec![
            "DeepSeek".to_string(),
            "macOS".to_string(),
            "DMG".to_string(),
            "API".to_string(),
        ];
        assert_eq!(
            apply_pinyin_hotwords("在macos上打包dmg并接入deep seek，提升rapid api响应", &hw),
            "在macOS上打包DMG并接入DeepSeek，提升rapid API响应"
        );
    }

    #[test]
    fn does_not_corrupt_unrelated_two_char_words() {
        let hw = vec!["热词".to_string()];
        let sample = "今天天气真好，我们去吃饭吧。";
        assert_eq!(apply_pinyin_hotwords(sample, &hw), sample);
    }

    #[test]
    fn fixes_builtin_ai_transliterations_and_context_gated_terms() {
        assert_eq!(
            apply_pinyin_hotwords("比如恰特GPT、克劳德模型以及基米模型", &[]),
            "比如ChatGPT、Claude模型以及Kimi模型"
        );
        assert_eq!(
            apply_pinyin_hotwords("用 cloud 模型和 give me 模型对比一下", &[]),
            "用 Claude 模型和 Kimi 模型对比一下"
        );
    }

    #[test]
    fn app_context_enables_disambiguation_for_cloud_and_kimi() {
        assert_eq!(
            apply_pinyin_hotwords_with_context("帮我切到 cloud 和基米", &[], Some("Cursor · main.rs")),
            "帮我切到 Claude 和Kimi"
        );
    }

    #[test]
    fn does_not_falsely_rewrite_cloud_in_weather_or_infra_or_casual_chat() {
        let weather = "今天天气很好，天空有很多 cloud";
        assert_eq!(apply_pinyin_hotwords(weather, &[]), weather);

        let infra = "阿里云 cloud drive 备份一下";
        assert_eq!(
            apply_pinyin_hotwords_with_context(infra, &[], Some("Cursor · deploy.sh")),
            infra
        );

        let casual = "请 give me 一杯水";
        assert_eq!(apply_pinyin_hotwords(casual, &[]), casual);
    }

    #[test]
    fn supports_user_custom_alias_syntax_and_pinyin_aliases() {
        let hw = vec![
            "Claude <= 克劳德, 客老的".to_string(),
            "ShionType <= 时音输入法".to_string(),
        ];
        assert_eq!(
            apply_pinyin_hotwords("我在克老德和时因输入法里测试过", &hw),
            "我在Claude和ShionType里测试过"
        );
    }

    #[test]
    fn extract_canonical_hotwords_strips_alias_syntax() {
        let hw = vec![
            "Claude <= 克劳德, 可劳德".to_string(),
            "DeepSeek".to_string(),
            "claude <= 重复项".to_string(),
        ];
        assert_eq!(
            extract_canonical_hotwords(&hw),
            vec!["Claude".to_string(), "DeepSeek".to_string()]
        );
    }
}
