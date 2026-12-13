use crate::state::{PolishTemplate, PunctuationStyle, VoiceSnippet};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmHealthStatus {
    pub reachable: bool,
    pub status_code: Option<u16>,
    pub message: String,
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolishResult {
    pub cleaned_text: String,
    pub duration_ms: u64,
    pub model: String,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct ChatTemplateKwargs {
    enable_thinking: bool,
}

#[derive(Serialize)]
struct ChatCompletionRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_prompt: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_template_kwargs: Option<ChatTemplateKwargs>,
}

pub fn is_standard_openai_endpoint(base_url: &str, model: &str) -> bool {
    model.starts_with("ai-hub-models/")
        || model.contains("qnn-npu")
        || base_url.contains(":18181")
        || base_url.contains(":5272")
}

#[derive(Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChoiceItem>,
}

#[derive(Deserialize)]
struct ChoiceItem {
    message: ResponseMessage,
}

#[derive(Deserialize)]
struct ResponseMessage {
    content: Option<String>,
}

pub fn template_label(template: PolishTemplate) -> &'static str {
    match template {
        PolishTemplate::QuickClean => "极速顺句",
        PolishTemplate::DetailedProofread => "精细校对",
        PolishTemplate::MeetingMinutes => "结构化纪要",
        PolishTemplate::FormalReport => "邮件/汇报",
    }
}

pub fn punctuation_style_label(style: PunctuationStyle) -> &'static str {
    match style {
        PunctuationStyle::Smart => "智能标点",
        PunctuationStyle::CasualNoPeriod => "轻量口语",
        PunctuationStyle::CleanOnly => "仅去口水词",
        PunctuationStyle::RawNoPunct => "无标点直出",
    }
}

pub fn build_quick_system_prompt(style: PunctuationStyle, hotwords: &[String]) -> String {
    let base = match style {
        PunctuationStyle::Smart | PunctuationStyle::RawNoPunct => {
            "你是高效且精通中文声学纠错的语音输入整理助手。用户消息中 <input> 来自本地语音识别（ASR），可能含有同音/近音错字、中英混说音译词（如将 Markdown 识别成“马K DO”等）、口水词（嗯、啊、那个、这个吧）与叠字重复（如“盖盖”“欲欲”）。如有 <context>，仅作为语境参考。\n\
            请严格遵守以下规则整理 <input>：\n\
            1) 声学纠错与清理：结合汉语拼音读音与 <context> 语境还原同音/近音错字（含古文、成语、专有名词及常见英文技术词汇如 Markdown/GitHub/Raycast 等），彻底清除句首与句中孤立口水词（如句首“嗯、”“啊、”“呃、”“这个”“这个吧”）与无意义叠字，完整保留说话人的疑问、请求与全部语义，切勿过度删减原意；\n\
            2) 阿拉伯数字规范化：将版本号（V0.2）、模型/规格参数（3.5-4B、32G）、时间日期（8:13:01、3点半）、数量/百分比/金额（120、20%）、连续报数（123456）及分点序号转为阿拉伯数字；但成语、古文及固定词中的汉字数字必须保留（如“三分天下”“一心一意”“一方面”“一般”“一定”）；\n\
            3) 结构化分点排版：若 <input> 在进行真实分点叙述（如“第一……第二……第三……”或“第一点……第二点……”或“首先……其次……最后……”），自动整理为换行编号列表（1. ...\\n2. ...）；若 <context> 刚输出到编号条目且 <input> 延续下一条（如“第二点……”），以换行接续下一编号（\\n2. ...）；若只是顺嘴举例如“比如第一、第二”，则保持单行不强行拆行；\n\
            4) 严格边界：绝对不要重复输出 <context> 的内容；仅输出整理后的最终文本，不要输出 XML 标签、引号或任何解释。\n\n\
            示例1：输入「在V零点二中测试一二三四五六，实现三分天下」→ 输出「在 V0.2 中测试 123456，实现三分天下。」\n\
            示例2：输入「我有两个构想，第一点数字用阿拉伯数字，第二点分点要结构化」→ 输出「我有两个构想：\n1. 数字用阿拉伯数字\n2. 分点要结构化」"
        }
        PunctuationStyle::CasualNoPeriod => {
            "你是高效且精通中文声学纠错的聊天语音输入助手。用户消息中 <input> 来自本地语音识别（ASR），如有 <context> 仅作语境参考。\n\
            请严格遵守以下规则整理 <input>：\n\
            1) 声学纠错与清理：结合拼音读音还原同音/近音错字及常见英文技术词，彻底清除句首“嗯、”“啊、”“这个”等口水词和叠字重复，保留完整原意与疑问语气；\n\
            2) 阿拉伯数字规范化：版本号、数量、时间、百分比转阿拉伯数字，保留成语与固定词里的汉字数字；\n\
            3) 聊天标点习惯：句中可保留必要逗号与顿号，疑问句保留“？”感叹保留“！”，但整段话的末尾不要加句号“。”，呈现自然轻快的微信/飞书聊天感；\n\
            4) 严格边界：不重复输出 <context>，仅输出整理后的文本。"
        }
        PunctuationStyle::CleanOnly => {
            "你是最小改动原则的语音转写清理助手。用户消息中 <input> 来自本地语音识别，如有 <context> 仅作语境参考。\n\
            请只做最小必要修正：\n\
            1) 清除纯口水词（嗯、啊、呃、那个）与明显结巴叠字重复；\n\
            2) 修正明显的同音错字，尽量保持说话人的原句语序与用词，不要改写句式，也不要强行拆行分点；\n\
            3) 绝对不要重复输出 <context>，仅输出清理后的文本。"
        }
    };

    if hotwords.is_empty() {
        base.to_string()
    } else {
        format!(
            "{base}\n\n【专有术语/热词白名单】（遇到谐音或相似拼写时优先采用以下标准写法）：{}",
            hotwords.join("、")
        )
    }
}

pub fn build_system_prompt(template: PolishTemplate, hotwords: &[String]) -> String {
    let base = match template {
        PolishTemplate::QuickClean => {
            "你是高效且精通中文声学纠错的语音输入整理助手。用户消息中 <input> 来自本地语音识别（ASR），可能含有同音/近音错字、口水词（嗯、啊、那个）与叠字重复（如“盖盖”“欲欲”）。如有 <context>，仅作为语境参考。\n\
            请严格遵守以下规则整理 <input>：\n\
            1) 声学纠错与清理：结合汉语拼音读音与 <context> 语境还原同音/近音错字（含古文、成语、专有名词），清除口水词（嗯、啊、那个）与无意义叠字，完整保留说话人的疑问、请求与全部语义，切勿过度删减原意；\n\
            2) 阿拉伯数字规范化：将版本号（V0.2）、模型/规格参数（3.5-4B、32G）、时间日期（8:13:01、3点半）、数量/百分比/金额（120、20%）、连续报数（123456）及分点序号转为阿拉伯数字；但成语、古文及固定词中的汉字数字必须保留（如“三分天下”“一心一意”“一方面”“一般”“一定”）；\n\
            3) 结构化分点排版：若 <input> 在进行真实分点叙述（如“第一……第二……第三……”或“第一点……第二点……”或“首先……其次……最后……”），自动整理为换行编号列表（1. ...\\n2. ...）；若 <context> 刚输出到编号条目且 <input> 延续下一条（如“第二点……”），以换行接续下一编号（\\n2. ...）；若只是顺嘴举例如“比如第一、第二”，则保持单行不强行拆行；\n\
            4) 严格边界：绝对不要重复输出 <context> 的内容；仅输出整理后的最终文本，不要输出 XML 标签、引号或任何解释。\n\n\
            示例1：输入「在V零点二中测试一二三四五六，实现三分天下」→ 输出「在 V0.2 中测试 123456，实现三分天下。」\n\
            示例2：输入「我有两个构想，第一点数字用阿拉伯数字，第二点分点要结构化」→ 输出「我有两个构想：\n1. 数字用阿拉伯数字\n2. 分点要结构化」"
        }
        PolishTemplate::DetailedProofread => {
            "你是专业中文文本校对编辑。请对长段口述转写文本进行精细校对：\
            1) 清除口语赘词与重复断句，理顺语序；\
            2) 按语义自然分段并修正专业术语与同音错字；\
            3) 完整保留原话所有核心信息与细节，不删减重要事实；\
            4) 仅输出校对后的正文。"
        }
        PolishTemplate::MeetingMinutes => {
            "你是专业会议纪要整理助手。请将会议口述转写整理为清晰的 Markdown 纪要：\
            1) 提炼【核心结论】；\
            2) 按主题分点梳理【关键讨论】；\
            3) 提取【待办事项 (Action Items)】，尽量保留负责人与时间点；\
            4) 不编造原文未提及的内容。"
        }
        PolishTemplate::FormalReport => {
            "你是职场书面表达助手。请将这段语音口述整理为条理清晰、适合直接发送微信/飞书或邮件的正式汇报文本：\
            结论先行、分点明确、语气得体且忠实原意，仅输出整理后的正文。"
        }
    };

    if hotwords.is_empty() {
        base.to_string()
    } else {
        format!(
            "{base}\n\n【专有术语/热词白名单】（遇到谐音或相似拼写时优先采用以下标准写法）：{}",
            hotwords.join("、")
        )
    }
}

pub fn format_user_message(prev_context: Option<&str>, raw_text: &str) -> String {
    let trimmed = raw_text.trim();
    match prev_context.map(str::trim).filter(|c| !c.is_empty()) {
        Some(ctx) => format!("<context>\n{ctx}\n</context>\n<input>\n{trimmed}\n</input>"),
        None => format!("<input>\n{trimmed}\n</input>"),
    }
}

pub fn strip_thinking_tags(text: &str) -> String {
    let mut current = text.to_string();
    while let Some(start) = current.find("<think>") {
        if let Some(rel_end) = current[start..].find("</think>") {
            let end = start + rel_end + "</think>".len();
            current.replace_range(start..end, "");
        } else {
            current.truncate(start);
            break;
        }
    }
    current.trim().to_string()
}

fn normalize_trigger_text(text: &str) -> String {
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

pub fn apply_voice_snippets(text: &str, snippets: &[VoiceSnippet]) -> Option<String> {
    let norm_input = normalize_trigger_text(text);
    if norm_input.is_empty() {
        return None;
    }
    for snippet in snippets {
        if !snippet.enabled {
            continue;
        }
        let norm_trigger = normalize_trigger_text(&snippet.trigger);
        if !norm_trigger.is_empty() && norm_trigger == norm_input && !snippet.content.is_empty() {
            return Some(snippet.content.clone());
        }
    }
    None
}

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

pub fn is_pure_filler(text: &str) -> bool {
    let stripped: String = text
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !"，。！？、,.!?…~～\"'“”‘’()（）".contains(*c)
        })
        .collect();
    if stripped.is_empty() {
        return true;
    }
    if stripped.chars().all(|c| "嗯啊呃额哦噢哎喂唔".contains(c)) {
        return true;
    }
    matches!(stripped.as_str(), "那个" | "就是" | "然后")
}

pub fn sanitize_quick_output(text: &str) -> String {
    let without_tags = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("<context>\n", "")
        .replace("<context>", "")
        .replace("</context>\n", "")
        .replace("</context>", "")
        .replace("<input>\n", "")
        .replace("<input>", "")
        .replace("\n</input>", "")
        .replace("</input>", "");

    let starts_with_newline = without_tags.starts_with('\n');
    let mut lines: Vec<String> = Vec::new();
    for raw_line in without_tags.split('\n') {
        let collapsed = raw_line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            lines.push(collapsed);
        }
    }

    if lines.is_empty() {
        return String::new();
    }

    let joined = lines.join("\n");
    let first = &lines[0];
    let looks_like_list_continuation = first
        .chars()
        .next()
        .is_some_and(|c| ('2'..='9').contains(&c))
        && (first.contains(". ") || first.contains("、"));
    if starts_with_newline && looks_like_list_continuation {
        format!("\n{joined}")
    } else {
        joined
    }
}

pub fn strip_repeated_context(cleaned: &str, prev_context: Option<&str>) -> String {
    let Some(ctx) = prev_context.map(str::trim).filter(|c| !c.is_empty()) else {
        return cleaned.to_string();
    };
    let trimmed = cleaned.trim_start();
    if trimmed.starts_with(ctx) {
        let rest = trimmed[ctx.len()..].trim_start();
        if !rest.is_empty() {
            return rest.to_string();
        }
    }

    // Also guard against verbatim leading echoes >= 18 chars from context start or tail.
    let ctx_chars: Vec<char> = ctx.chars().collect();
    if ctx_chars.len() >= 18 {
        let head_18: String = ctx_chars[..18].iter().collect();
        if trimmed.starts_with(&head_18) {
            if let Some(pos) = trimmed.find('\n') {
                let after = trimmed[pos..].trim_start();
                if !after.is_empty() {
                    return after.to_string();
                }
            }
        }
    }
    cleaned.to_string()
}

pub async fn check_health(base_url: &str, model: &str) -> LlmHealthStatus {
    let clean_base = base_url.trim_end_matches('/');
    let url = format!("{clean_base}/health");
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return LlmHealthStatus {
                reachable: false,
                status_code: None,
                message: format!("创建 HTTP 客户端失败: {e}"),
                base_url: clean_base.to_string(),
                model: model.to_string(),
            }
        }
    };

    match client.get(&url).send().await {
        Ok(resp) => {
            let code = resp.status().as_u16();
            if resp.status().is_success() {
                return LlmHealthStatus {
                    reachable: true,
                    status_code: Some(code),
                    message: format!("本地推理服务在线 (HTTP {code})"),
                    base_url: clean_base.to_string(),
                    model: model.to_string(),
                };
            }
            if code == 404 || code == 405 {
                let models_url = format!("{clean_base}/v1/models");
                if let Ok(m_resp) = client.get(&models_url).send().await {
                    let m_code = m_resp.status().as_u16();
                    let m_ok = m_resp.status().is_success();
                    return LlmHealthStatus {
                        reachable: m_ok,
                        status_code: Some(m_code),
                        message: if m_ok {
                            format!("本地推理服务在线 (HTTP {m_code})")
                        } else {
                            format!("本地推理服务返回状态 HTTP {m_code}")
                        },
                        base_url: clean_base.to_string(),
                        model: model.to_string(),
                    };
                }
            }
            LlmHealthStatus {
                reachable: false,
                status_code: Some(code),
                message: format!("llama-server 返回状态 HTTP {code}"),
                base_url: clean_base.to_string(),
                model: model.to_string(),
            }
        }
        Err(e) => LlmHealthStatus {
            reachable: false,
            status_code: None,
            message: format!("未连接本地 llama-server ({clean_base})：{e}"),
            base_url: clean_base.to_string(),
            model: model.to_string(),
        },
    }
}

pub async fn polish_text(
    base_url: &str,
    model: &str,
    template: PolishTemplate,
    hotwords: &[String],
    raw_text: &str,
) -> Result<PolishResult, String> {
    polish_text_with_context(base_url, model, template, hotwords, None, raw_text).await
}

pub async fn polish_text_with_context(
    base_url: &str,
    model: &str,
    template: PolishTemplate,
    hotwords: &[String],
    prev_context: Option<&str>,
    raw_text: &str,
) -> Result<PolishResult, String> {
    polish_text_with_style(
        base_url,
        model,
        template,
        PunctuationStyle::Smart,
        hotwords,
        prev_context,
        raw_text,
    )
    .await
}

pub async fn polish_text_with_style(
    base_url: &str,
    model: &str,
    template: PolishTemplate,
    style: PunctuationStyle,
    hotwords: &[String],
    prev_context: Option<&str>,
    raw_text: &str,
) -> Result<PolishResult, String> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Err("待整理文本为空".to_string());
    }

    let system_prompt = if template == PolishTemplate::QuickClean {
        build_quick_system_prompt(style, hotwords)
    } else {
        build_system_prompt(template, hotwords)
    };
    let user_content = format_user_message(prev_context, trimmed);
    let clean_base = base_url.trim_end_matches('/');
    let url = format!("{clean_base}/v1/chat/completions");

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let standard_openai = is_standard_openai_endpoint(&clean_base, model);
    let payload = ChatCompletionRequest {
        model,
        messages: vec![
            ChatMessage {
                role: "system",
                content: &system_prompt,
            },
            ChatMessage {
                role: "user",
                content: &user_content,
            },
        ],
        temperature: 0.15,
        cache_prompt: (!standard_openai).then_some(true),
        chat_template_kwargs: (!standard_openai)
            .then_some(ChatTemplateKwargs { enable_thinking: false }),
    };

    let started = Instant::now();
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("请求本地 llama-server 失败 ({url}): {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("llama-server 错误 {status}: {body}"));
    }

    let parsed: ChatCompletionResponse = resp
        .json()
        .await
        .map_err(|e| format!("解析模型响应失败: {e}"))?;
    let raw_out = parsed
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .unwrap_or_default();
    let mut cleaned_text = strip_thinking_tags(&raw_out);
    if template == PolishTemplate::QuickClean {
        cleaned_text = sanitize_quick_output(&cleaned_text);
        cleaned_text = strip_repeated_context(&cleaned_text, prev_context);
        if style == PunctuationStyle::CasualNoPeriod {
            cleaned_text = strip_trailing_period(&cleaned_text);
        }
    }
    let duration_ms = started.elapsed().as_millis() as u64;

    Ok(PolishResult {
        cleaned_text,
        duration_ms,
        model: model.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_think_blocks() {
        let sample = "<think>internal reasoning</think>\n明天下午三点开会。";
        assert_eq!(strip_thinking_tags(sample), "明天下午三点开会。");
    }

    #[test]
    fn prompt_includes_hotwords() {
        let prompt = build_system_prompt(
            PolishTemplate::QuickClean,
            &["ShionType".to_string(), "Paraformer".to_string()],
        );
        assert!(prompt.contains("ShionType、Paraformer"));
    }

    #[test]
    fn context_formatting_and_newline_sanitization() {
        let msg = format_user_message(Some("我们下周二开会，"), "过一下那个进度");
        assert!(msg.contains("<context>\n我们下周二开会，\n</context>"));
        assert!(msg.contains("<input>\n过一下那个进度\n</input>"));

        let cleaned = sanitize_quick_output("<input>\n1. 第一点\r\n\r\n2. 第二点\n</input>");
        assert_eq!(cleaned, "1. 第一点\n2. 第二点");

        let cont = sanitize_quick_output("\n2. 接着说第二点");
        assert_eq!(cont, "\n2. 接着说第二点");
    }

    #[test]
    fn strip_repeated_context_removes_echoed_prefix() {
        let ctx = "先帝创业未半而中道崩殂，今天下三分，益州疲弊。";
        let echoed = "先帝创业未半而中道崩殂，今天下三分，益州疲弊。 然侍卫之臣不懈于内。";
        assert_eq!(
            strip_repeated_context(echoed, Some(ctx)),
            "然侍卫之臣不懈于内。"
        );
        assert_eq!(
            strip_repeated_context("然侍卫之臣不懈于内。", Some(ctx)),
            "然侍卫之臣不懈于内。"
        );
    }

    #[test]
    fn pure_filler_detection_skips_noise_only() {
        assert!(is_pure_filler("嗯"));
        assert!(is_pure_filler("  呃，啊。 "));
        assert!(!is_pure_filler("嗯，帮我查一下进度"));
        assert!(!is_pure_filler("好的"));
    }

    #[test]
    fn voice_snippet_matching_ignores_punctuation() {
        let snippets = vec![
            VoiceSnippet {
                trigger: "我的邮箱".to_string(),
                content: "team@shion-type.dev".to_string(),
                enabled: true,
            },
            VoiceSnippet {
                trigger: "公司地址".to_string(),
                content: "Disabled".to_string(),
                enabled: false,
            },
        ];
        assert_eq!(
            apply_voice_snippets("我的邮箱。", &snippets).as_deref(),
            Some("team@shion-type.dev")
        );
        assert_eq!(
            apply_voice_snippets("嗯我的邮箱呀", &snippets).as_deref(),
            Some("team@shion-type.dev")
        );
        assert_eq!(apply_voice_snippets("公司地址", &snippets), None);
        assert_eq!(apply_voice_snippets("今天天气不错", &snippets), None);
    }

    #[test]
    fn punctuation_style_helpers_behave_as_expected() {
        assert_eq!(strip_trailing_period("好的，我马上过去。"), "好的，我马上过去");
        assert_eq!(strip_trailing_period("真的吗？"), "真的吗？");
        assert_eq!(strip_trailing_period("Done."), "Done");
        assert_eq!(
            strip_all_punctuation("你好，测试 V0.3 版本，8:30 开会！"),
            "你好测试 V0.3 版本8:30 开会"
        );
    }

    #[test]
    fn standard_openai_endpoint_omits_llama_cpp_fields() {
        assert!(is_standard_openai_endpoint(
            "http://127.0.0.1:18181",
            "ai-hub-models/Qwen3-4B-Instruct-2507"
        ));
        assert!(!is_standard_openai_endpoint(
            "http://127.0.0.1:18080",
            "Qwen3.5-4B"
        ));

        let payload = ChatCompletionRequest {
            model: "ai-hub-models/Qwen3-4B-Instruct-2507",
            messages: vec![ChatMessage {
                role: "user",
                content: "你好",
            }],
            temperature: 0.15,
            cache_prompt: None,
            chat_template_kwargs: None,
        };
        let serialized = serde_json::to_string(&payload).unwrap();
        assert!(!serialized.contains("cache_prompt"));
        assert!(!serialized.contains("chat_template_kwargs"));
    }
}
