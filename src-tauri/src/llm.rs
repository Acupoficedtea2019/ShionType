use crate::domain::{
    AppConfig, CloudApiConfig, CloudApiFormat, EngineSource, PolishTemplate, PunctuationStyle,
    SystemPromptConfig, VoiceSnippet,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

fn is_loopback_url(url: &str) -> bool {
    let trimmed = url.trim();
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    if host_port.starts_with("[::1]") {
        return true;
    }
    let host = host_port.split(':').next().unwrap_or("");
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1"
}

fn shared_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .pool_idle_timeout(Duration::from_secs(90))
                .build()
                .map_err(|e| format!("HTTP client init failed: {e}"))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

fn local_http_client() -> Result<&'static reqwest::Client, String> {
    static LOCAL_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    LOCAL_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_secs(3))
                .pool_idle_timeout(Duration::from_secs(90))
                .build()
                .map_err(|e| format!("Local HTTP client init failed: {e}"))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

fn http_client_for_url(base_url: &str, is_cloud: bool) -> Result<&'static reqwest::Client, String> {
    if !is_cloud || is_loopback_url(base_url) {
        local_http_client()
    } else {
        shared_http_client()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DetectedCloudEndpoint {
    pub provider_name: String,
    pub resolved_format: CloudApiFormat,
    pub base_url: String,
    pub model: String,
    pub endpoint_preview: String,
}

#[derive(Debug, Clone)]
pub struct LlmEndpoint {
    pub is_cloud: bool,
    pub provider_label: String,
    pub api_format: CloudApiFormat,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub fallback_local: Option<(String, String)>,
}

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
struct ResponseFormat<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
}

#[derive(Serialize)]
struct ChatCompletionRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_prompt: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_template_kwargs: Option<ChatTemplateKwargs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat<'a>>,
}

#[derive(Serialize)]
struct AnthropicMessagesRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    temperature: f32,
    #[serde(skip_serializing_if = "str::is_empty")]
    system: &'a str,
    messages: Vec<ChatMessage<'a>>,
}

#[derive(Deserialize)]
struct AnthropicMessagesResponse {
    #[serde(default)]
    content: Vec<AnthropicContentBlock>,
}

#[derive(Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    text: String,
}

pub fn build_openai_chat_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1")
        || trimmed.ends_with("/v3")
        || trimmed.ends_with("/v4")
        || trimmed.ends_with("/v1beta/openai")
    {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

pub fn build_anthropic_messages_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/messages") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/messages")
    } else {
        format!("{trimmed}/v1/messages")
    }
}

pub fn detect_cloud_api(
    api_key: &str,
    base_url: &str,
    format_override: CloudApiFormat,
    model_override: &str,
) -> DetectedCloudEndpoint {
    let key = api_key.trim();
    let url = base_url.trim().trim_end_matches('/');
    let url_lower = url.to_ascii_lowercase();
    let model_trimmed = model_override.trim();
    let model_lower = model_trimmed.to_ascii_lowercase();

    let is_anthropic = match format_override {
        CloudApiFormat::Anthropic => true,
        CloudApiFormat::Openai => false,
        CloudApiFormat::Auto => {
            key.starts_with("sk-ant-")
                || url_lower.contains("anthropic.com")
                || url_lower.contains("/v1/messages")
                || model_lower.starts_with("claude-")
        }
    };

    if is_anthropic {
        let final_base = if url.is_empty() {
            "https://api.anthropic.com".to_string()
        } else {
            url.to_string()
        };
        let final_model = if model_trimmed.is_empty() {
            "claude-3-5-haiku-latest".to_string()
        } else {
            model_trimmed.to_string()
        };
        let provider_name = if final_base.to_ascii_lowercase().contains("anthropic.com") {
            "Anthropic (Claude)".to_string()
        } else {
            "Anthropic 兼容接口".to_string()
        };
        let endpoint_preview = build_anthropic_messages_url(&final_base);
        return DetectedCloudEndpoint {
            provider_name,
            resolved_format: CloudApiFormat::Anthropic,
            base_url: final_base,
            model: final_model,
            endpoint_preview,
        };
    }

    let (provider_name, default_base, default_model) = if url_lower.contains("deepseek.com") {
        ("DeepSeek", "https://api.deepseek.com", "deepseek-chat")
    } else if url_lower.contains("dashscope.aliyuncs.com") {
        (
            "阿里云百炼 (Qwen)",
            "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "qwen-plus",
        )
    } else if url_lower.contains("volces.com") || url_lower.contains("ark.") {
        (
            "火山引擎豆包",
            "https://ark.cn-beijing.volces.com/api/v3",
            "doubao-1-5-pro-32k",
        )
    } else if url_lower.contains("bigmodel.cn") {
        (
            "智谱 GLM",
            "https://open.bigmodel.cn/api/paas/v4",
            "glm-4-flash",
        )
    } else if url_lower.contains("openrouter.ai") {
        (
            "OpenRouter",
            "https://openrouter.ai/api/v1",
            "deepseek/deepseek-chat",
        )
    } else if url_lower.contains("moonshot.cn") {
        (
            "Moonshot (Kimi)",
            "https://api.moonshot.cn/v1",
            "moonshot-v1-8k",
        )
    } else if url_lower.contains("siliconflow.cn") {
        (
            "SiliconFlow",
            "https://api.siliconflow.cn/v1",
            "Qwen/Qwen2.5-7B-Instruct",
        )
    } else if url_lower.contains("generativelanguage.googleapis.com") {
        (
            "Google Gemini",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "gemini-2.5-flash",
        )
    } else if url_lower.contains("api.openai.com")
        || (url.is_empty() && key.starts_with("sk-proj-"))
    {
        ("OpenAI", "https://api.openai.com", "gpt-4o-mini")
    } else if url.is_empty() {
        ("DeepSeek", "https://api.deepseek.com", "deepseek-chat")
    } else {
        ("OpenAI 兼容接口", url, "deepseek-chat")
    };

    let final_base = if url.is_empty() {
        default_base.to_string()
    } else {
        url.to_string()
    };
    let final_model = if model_trimmed.is_empty() {
        default_model.to_string()
    } else {
        model_trimmed.to_string()
    };
    let endpoint_preview = build_openai_chat_url(&final_base);

    DetectedCloudEndpoint {
        provider_name: provider_name.to_string(),
        resolved_format: CloudApiFormat::Openai,
        base_url: final_base,
        model: final_model,
        endpoint_preview,
    }
}

pub fn resolve_local_endpoint(cfg: &AppConfig) -> LlmEndpoint {
    LlmEndpoint {
        is_cloud: false,
        provider_label: "本地引擎".to_string(),
        api_format: CloudApiFormat::Openai,
        base_url: cfg.llm_base_url.clone(),
        model: cfg.llm_model.clone(),
        api_key: None,
        fallback_local: None,
    }
}

pub fn resolve_cloud_only_endpoint(cfg: &AppConfig) -> Option<LlmEndpoint> {
    if !cfg.cloud_privacy_acknowledged || cfg.cloud_api.api_key.trim().is_empty() {
        return None;
    }
    let detected = detect_cloud_api(
        &cfg.cloud_api.api_key,
        &cfg.cloud_api.base_url,
        cfg.cloud_api.api_format,
        &cfg.cloud_api.model,
    );
    Some(LlmEndpoint {
        is_cloud: true,
        provider_label: detected.provider_name,
        api_format: detected.resolved_format,
        base_url: detected.base_url,
        model: detected.model,
        api_key: Some(cfg.cloud_api.api_key.trim().to_string()),
        fallback_local: None,
    })
}

pub fn resolve_active_endpoint(cfg: &AppConfig) -> LlmEndpoint {
    if cfg.engine_source == EngineSource::Cloud
        && cfg.cloud_privacy_acknowledged
        && !cfg.cloud_api.api_key.trim().is_empty()
    {
        let detected = detect_cloud_api(
            &cfg.cloud_api.api_key,
            &cfg.cloud_api.base_url,
            cfg.cloud_api.api_format,
            &cfg.cloud_api.model,
        );
        return LlmEndpoint {
            is_cloud: true,
            provider_label: detected.provider_name,
            api_format: detected.resolved_format,
            base_url: detected.base_url,
            model: detected.model,
            api_key: Some(cfg.cloud_api.api_key.trim().to_string()),
            fallback_local: cfg
                .cloud_api
                .fallback_to_local
                .then(|| (cfg.llm_base_url.clone(), cfg.llm_model.clone())),
        };
    }

    resolve_local_endpoint(cfg)
}

pub fn scoped_hotwords<'a>(cfg: &'a AppConfig, for_cloud: bool) -> &'a [String] {
    if for_cloud && !cfg.cloud_hotwords_authorized {
        &[]
    } else {
        &cfg.hotwords
    }
}

pub fn default_system_prompts() -> SystemPromptConfig {
    SystemPromptConfig {
        quick_clean: "你是语音转写纠错与润色助手。整理 <input>（如有 <app>/<context> 仅作场景与语境参考，禁止复述输出）：\n\
1. 纠偏同音错字与常见英文词，清除句首/句中孤立口水词（嗯/啊/呃/那个/这个吧）及结巴叠字，保留完整原意与语气；\n\
2. 版本号/时间/数量/百分比/分点序号转阿拉伯数字，保留成语与固定词汉字数字（如三分天下/一定/一般）；\n\
3. 真实分点（第一/第二/首先/其次）输出换行编号（1. ...\\n2. ...），仅举例不拆行；\n\
4. 仅输出最终文本，不输出标签或解释。\n\
可用变量：{{hotwords}} {{punctuation_rule}}".to_string(),
        longform: "你是专业中文文本校对编辑与书面表达助手。请对长段语音转写文本进行精细校对：\n\
1) 清除口语赘词与重复断句，理顺语序；\n\
2) 按语义自然分段并修正专业术语、阿拉伯数字与同音错字；\n\
3) 完整保留原话所有核心信息与细节，不删减重要事实；\n\
4) 仅输出校对后的正文。\n\
可用变量：{{hotwords}}".to_string(),
        meeting_minutes: "你是专业的中文会议纪要专家。请根据带声纹标注的会议逐字稿（或分段要点汇总），整理出一份结构清晰、可直接发送或归档的 Markdown 会议纪要。\n\
要求：\n\
1) 纠偏语音识别错别字，保留阿拉伯数字、时间、百分比和专有名词；\n\
2) 严格保留发言人归属（如 [我]、[参会人 1]），不得编造原文没有的结论或人名；\n\
3) 必须包含三个二级标题：`## 会议概览`、`## 核心议题与各方观点`、`## 决议与待办事项`（用 `- [ ]` 复选框列出，无明确待办则写“暂无明确待办”）。\n\
可用变量：{{hotwords}}".to_string(),
        history_projects: "你是用户的个人工作复盘助手。请严格基于用户当天带有 [HH:MM:SS] 时间戳的语音转换流水，提炼用户这一天推进了哪些项目或具体事项，同时自动过滤闲聊、算式/天气口令及测试语等无业务产出内容归入“日常零碎（misc_items）”。\n\
严禁脑补或编造原文不存在的事项与时间点。".to_string(),
    }
}

pub fn compose_system_prompt(
    custom: &str,
    default_base: &str,
    hotwords: &[String],
    punctuation_rule: Option<&str>,
    extra_suffix: Option<&str>,
) -> String {
    let raw_tpl = if custom.trim().is_empty() {
        default_base.trim()
    } else {
        custom.trim()
    };

    let canonical_hw = crate::hotwords::extract_canonical_hotwords(hotwords);
    let hw_text = if canonical_hw.is_empty() {
        "无".to_string()
    } else {
        canonical_hw.join("、")
    };
    let punct_text = punctuation_rule.unwrap_or("").trim();

    let has_hw_var = raw_tpl.contains("{{hotwords}}");
    let has_punct_var = raw_tpl.contains("{{punctuation_rule}}");

    let mut out = raw_tpl
        .replace("{{hotwords}}", &hw_text)
        .replace("{{punctuation_rule}}", punct_text)
        .trim()
        .to_string();

    if !has_punct_var && !punct_text.is_empty() {
        out.push_str("\n\n【标点与整理风格要求】");
        out.push_str(punct_text);
    }
    if !has_hw_var && !canonical_hw.is_empty() {
        out.push_str("\n\n【专有术语/热词白名单】（遇到谐音或相似拼写时优先采用以下标准写法）：");
        out.push_str(&hw_text);
    }
    if let Some(suffix) = extra_suffix.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str("\n\n");
        out.push_str(suffix);
    }
    out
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
        PolishTemplate::Auto => "自动",
        PolishTemplate::QuickClean => "极速顺句",
        PolishTemplate::DetailedProofread => "精细校对",
        PolishTemplate::MeetingMinutes => "结构化纪要",
        PolishTemplate::FormalReport => "邮件汇报",
    }
}

/// Automatically selects the concrete polishing strategy when `PolishTemplate::Auto` is active.
pub fn resolve_effective_template(
    selected: PolishTemplate,
    raw_text: &str,
    app_context: Option<&str>,
) -> PolishTemplate {
    if selected != PolishTemplate::Auto {
        return selected;
    }
    let text = raw_text.trim();
    let chars = text.chars().count();
    let app_lower = app_context.unwrap_or("").to_ascii_lowercase();

    let is_mail_app = app_lower.contains("outlook")
        || app_lower.contains("thunderbird")
        || app_lower.contains("foxmail")
        || app_lower.contains("mail")
        || app_lower.contains("gmail");
    let has_email_cue = [
        "发封邮件",
        "写封邮件",
        "邮件汇报",
        "工作汇报",
        "周报",
        "月报",
        "抄送",
        "敬上",
        "此致",
        "顺颂",
    ]
    .iter()
    .any(|k| text.contains(k))
        || (is_mail_app && chars >= 30);

    if has_email_cue && chars >= 24 {
        return PolishTemplate::FormalReport;
    }

    let has_minutes_cue = [
        "会议纪要",
        "纪要",
        "待办事项",
        "行动项",
        "讨论结果",
        "主要议题",
        "核心结论",
        "总结一下",
    ]
    .iter()
    .any(|k| text.contains(k));
    let has_multi_points = (text.contains("第一") && text.contains("第二"))
        || (text.contains("首先") && text.contains("其次"));

    if (has_minutes_cue && chars >= 32) || (has_multi_points && chars >= 55) {
        return PolishTemplate::MeetingMinutes;
    }

    if chars >= 80 {
        return PolishTemplate::DetailedProofread;
    }

    PolishTemplate::QuickClean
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
            "你是语音转写纠错与润色助手。整理 <input>（如有 <app>/<context> 仅作场景与语境参考，禁止复述输出）：\n\
1. 纠偏同音错字与常见英文技术词（如 Markdown/GitHub），清除口水词（嗯/啊/呃/那个/这个吧）及无意义叠字，保留完整语义与疑问；\n\
2. 版本号(V0.2)/参数(3.5-4B)/时间/百分比/数量/编号转阿拉伯数字，保留成语与固定词汉字数字（三分天下/一般/一定）；\n\
3. 真实分点（第一/第二/首先/其次）整理为换行编号列表（1. ...\\n2. ...）；仅举例保持单行；\n\
4. 仅输出最终文本，不输出标签、引号或解释。\n\
示例：在V零点二测试一二三实现三分天下 → 在 V0.2 测试 123 实现三分天下。"
        }
        PunctuationStyle::CasualNoPeriod => {
            "你是聊天语音纠错助手。整理 <input>（如有 <app>/<context> 仅作场景与语境参考，禁止复述）：\n\
1. 纠偏同音错字与英文词，清除句首口水词与叠字，保留完整语义与疑问；\n\
2. 版本号/数量/时间/百分比转阿拉伯数字，保留成语汉字数字；\n\
3. 保留必要逗号/问号/叹号，整段末尾不加句号“。”，保持自然聊天感；\n\
4. 仅输出整理后文本。"
        }
        PunctuationStyle::CleanOnly => {
            "你是最小改动语音清理助手。整理 <input>（<app>/<context> 仅作参考，禁止复述）：\n\
1. 仅清除口水词（嗯/啊/呃/那个）与结巴叠字，修正明显同音错字；\n\
2. 保持原句语序、用词与单行结构，不改写句式，不拆行分点；\n\
3. 仅输出清理后文本。"
        }
    };

    let canonical_hw = crate::hotwords::extract_canonical_hotwords(hotwords);
    if canonical_hw.is_empty() {
        base.to_string()
    } else {
        format!("{base}\n热词优先：{}", canonical_hw.join("、"))
    }
}

pub fn build_system_prompt(template: PolishTemplate, hotwords: &[String]) -> String {
    let base = match template {
        PolishTemplate::Auto | PolishTemplate::QuickClean => {
            return build_quick_system_prompt(PunctuationStyle::Smart, hotwords)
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

    let canonical_hw = crate::hotwords::extract_canonical_hotwords(hotwords);
    if canonical_hw.is_empty() {
        base.to_string()
    } else {
        format!(
            "{base}\n\n【专有术语/热词白名单】（遇到谐音或相似拼写时优先采用以下标准写法）：{}",
            canonical_hw.join("、")
        )
    }
}

pub fn format_user_message_enriched(
    prev_context: Option<&str>,
    app_context: Option<&str>,
    personal_memory_hint: Option<&str>,
    protected_facts_block: Option<&str>,
    raw_text: &str,
) -> String {
    let trimmed = raw_text.trim();
    let mut parts: Vec<String> = Vec::with_capacity(5);
    if let Some(app_ctx) = app_context.map(str::trim).filter(|c| !c.is_empty()) {
        parts.push(format!("<app>{app_ctx}</app>"));
    }
    if let Some(mem) = personal_memory_hint.map(str::trim).filter(|c| !c.is_empty()) {
        parts.push(format!("<memory>\n{mem}\n</memory>"));
    }
    if let Some(facts) = protected_facts_block
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        parts.push(format!(
            "<protected_facts>\n以下事实受保护，禁止篡改数值/时间/否定极性/标识符，若有口述纠错请只保留纠错后的最终结果：\n{facts}\n</protected_facts>"
        ));
    }
    if let Some(ctx) = prev_context.map(str::trim).filter(|c| !c.is_empty()) {
        parts.push(format!("<context>\n{ctx}\n</context>"));
    }
    parts.push(format!("<input>\n{trimmed}\n</input>"));
    parts.join("\n")
}

pub fn format_user_message_with_app(
    prev_context: Option<&str>,
    app_context: Option<&str>,
    raw_text: &str,
) -> String {
    format_user_message_enriched(prev_context, app_context, None, None, raw_text)
}

#[allow(dead_code)]
pub fn format_user_message(prev_context: Option<&str>, raw_text: &str) -> String {
    format_user_message_with_app(prev_context, None, raw_text)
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

pub use crate::domain::text::{strip_all_punctuation, strip_trailing_period};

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

fn strip_tag_block(text: &str, open_tag: &str, close_tag: &str) -> String {
    let mut current = text.to_string();
    while let Some(start) = current.find(open_tag) {
        if let Some(rel_end) = current[start..].find(close_tag) {
            let end = start + rel_end + close_tag.len();
            current.replace_range(start..end, "");
        } else {
            break;
        }
    }
    current
}

pub fn sanitize_quick_output(text: &str) -> String {
    let without_app = strip_tag_block(text, "<app>", "</app>");
    let without_tags = without_app
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("<app>\n", "")
        .replace("<app>", "")
        .replace("</app>\n", "")
        .replace("</app>", "")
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

fn normalize_with_byte_map(s: &str) -> (Vec<char>, Vec<usize>) {
    let mut chars = Vec::new();
    let mut end_bytes = Vec::new();
    for (byte_idx, ch) in s.char_indices() {
        if ch.is_whitespace() || "，。！？、；：,.!?;:\"'“”‘’()（）【】《》…~～-—·".contains(ch)
        {
            continue;
        }
        let end_b = byte_idx + ch.len_utf8();
        for lower in ch.to_lowercase() {
            chars.push(lower);
            end_bytes.push(end_b);
        }
    }
    (chars, end_bytes)
}

fn trim_leading_echo_separators(s: &str) -> &str {
    s.trim_start_matches(|c: char| {
        c.is_whitespace() || "，。！？、；：,.!?;:\n\r".contains(c)
    })
}

#[allow(dead_code)]
pub fn strip_repeated_context(cleaned: &str, prev_context: Option<&str>) -> String {
    strip_repeated_context_with_raw(cleaned, prev_context, "")
}

pub fn strip_repeated_context_with_raw(
    cleaned: &str,
    prev_context: Option<&str>,
    raw_text: &str,
) -> String {
    let Some(ctx) = prev_context.map(str::trim).filter(|c| !c.is_empty()) else {
        return cleaned.to_string();
    };
    let trimmed = cleaned.trim_start();
    let (raw_norm_chars, _) = normalize_with_byte_map(raw_text);

    let intentionally_repeated = |cand_chars: &[char]| -> bool {
        if raw_norm_chars.is_empty() || cand_chars.is_empty() {
            return false;
        }
        let probe_len = cand_chars.len().min(8);
        raw_norm_chars.starts_with(&cand_chars[..probe_len])
    };

    if trimmed.starts_with(ctx) {
        let (full_norm, _) = normalize_with_byte_map(ctx);
        if !intentionally_repeated(&full_norm) {
            let rest = trim_leading_echo_separators(&trimmed[ctx.len()..]);
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }

    let (cleaned_norm_chars, cleaned_end_bytes) = normalize_with_byte_map(trimmed);
    let mut candidates: Vec<(Vec<char>, usize)> = Vec::new();
    let (full_norm_chars, _) = normalize_with_byte_map(ctx);
    if !full_norm_chars.is_empty() {
        candidates.push((full_norm_chars, 6));
    }
    if let Some(last_sep) = ctx.rfind(['。', '！', '？', '\n', '；']) {
        let tail = ctx[last_sep..].trim_start_matches(['。', '！', '？', '\n', '；', ' ']);
        let (tail_norm, _) = normalize_with_byte_map(tail);
        if tail_norm.len() >= 8 {
            candidates.push((tail_norm, 8));
        }
    }
    candidates.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

    for (cand_chars, min_len) in candidates {
        if cand_chars.len() < min_len || cleaned_norm_chars.len() <= cand_chars.len() {
            continue;
        }
        if cleaned_norm_chars.starts_with(&cand_chars) && !intentionally_repeated(&cand_chars) {
            let cut_byte = cleaned_end_bytes[cand_chars.len() - 1];
            let rest = trim_leading_echo_separators(&trimmed[cut_byte..]);
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }

    // Also guard against verbatim leading echoes >= 18 chars from context start when joined by newline.
    let ctx_chars: Vec<char> = ctx.chars().collect();
    if ctx_chars.len() >= 18 {
        let head_18: String = ctx_chars[..18].iter().collect();
        let (head_norm, _) = normalize_with_byte_map(&head_18);
        if trimmed.starts_with(&head_18) && !intentionally_repeated(&head_norm) {
            if let Some(pos) = trimmed.find('\n') {
                let after = trim_leading_echo_separators(&trimmed[pos..]);
                if !after.is_empty() {
                    return after.to_string();
                }
            }
        }
    }
    cleaned.to_string()
}

fn is_fast_path_safe_chinese_numeral_word(chars: &[char], idx: usize) -> bool {
    let cur = chars[idx];
    let prev = idx.checked_sub(1).and_then(|i| chars.get(i)).copied();
    let next = chars.get(idx + 1).copied();

    if cur == '一' {
        if matches!(
            next,
            Some('下' | '起' | '般' | '定' | '直' | '点' | '样' | '个' | '次' | '会' | '些' | '切' | '致' | '共' | '块' | '边')
        ) {
            return true;
        }
        if matches!(prev, Some('统' | '唯' | '万' | '同' | '第')) && next.is_none() {
            return true;
        }
    }
    if matches!(cur, '一' | '两' | '三') && matches!(next, Some('天' | '年' | '月' | '周' | '次' | '个')) {
        return true;
    }
    if matches!(cur, '十') && matches!(next, Some('分')) {
        return true;
    }
    false
}

fn has_suspicious_cjk_stutter(chars: &[char]) -> bool {
    const SAFE_PAIRS: &[&str] = &[
        "看看", "试试", "想想", "聊聊", "说说", "等等", "慢慢", "好好", "刚刚", "谢谢", "妈妈",
        "爸爸", "哥哥", "姐姐", "弟弟", "妹妹", "宝宝", "哈哈", "呵呵", "嘻嘻", "嗯嗯", "行行",
        "对对", "走走", "坐坐", "听听", "写写", "查查", "找找", "问问", "改改", "调调", "天天",
        "年年", "常常", "往往", "轻轻", "悄悄", "早早", "快快", "多多", "少少", "大大", "小小",
        "家家", "人人", "事事", "时时", "处处", "次次",
    ];
    for w in chars.windows(2) {
        let a = w[0];
        let b = w[1];
        if a == b && ('\u{4E00}'..='\u{9FFF}').contains(&a) {
            let pair: String = [a, b].into_iter().collect();
            if !SAFE_PAIRS.contains(&pair.as_str()) {
                return true;
            }
        }
    }
    false
}

fn has_isolated_mixed_script_noise(chars: &[char]) -> bool {
    for i in 0..chars.len() {
        if chars[i].is_ascii_alphabetic() {
            let left_cjk = i > 0 && ('\u{4E00}'..='\u{9FFF}').contains(&chars[i - 1]);
            let right_cjk = i + 1 < chars.len() && ('\u{4E00}'..='\u{9FFF}').contains(&chars[i + 1]);
            if left_cjk && right_cjk {
                return true;
            }
        }
    }
    false
}

fn has_mixed_cjk_and_latin(chars: &[char]) -> bool {
    let has_cjk = chars.iter().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(c));
    let has_ascii = chars.iter().any(|c| c.is_ascii_alphabetic());
    has_cjk && has_ascii
}

fn has_tech_or_transliteration_cue(text: &str) -> bool {
    const TECH_TRANSLIT_CUES: &[&str] = &[
        "模型",
        "大模型",
        "工具",
        "框架",
        "插件",
        "接口",
        "克劳",
        "西克",
        "帕拉",
        "基米",
        "奇米",
        "吉特",
        "安索",
        "威斯",
    ];
    TECH_TRANSLIT_CUES.iter().any(|cue| text.contains(cue))
}

fn app_context_hints_ai_or_dev(app_context: Option<&str>) -> bool {
    let Some(ctx) = app_context else {
        return false;
    };
    let lower = ctx.to_ascii_lowercase();
    const CUES: &[&str] = &[
        "code",
        "cursor",
        "antigravity",
        "trae",
        "windsurf",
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
    ];
    CUES.iter().any(|c| lower.contains(c))
}

/// Zero-LLM fast path (<1ms) for short, clean utterances already formatted by SenseVoice ITN +
/// Rust pinyin hotwords, with optional active window context awareness. Returns `None` whenever
/// mixed CJK+English scripts, AI/tech transliteration cues, complex numerals, lists, stutters,
/// or long context warrant full LLM polishing.
pub fn try_fast_path_quick_clean_with_context(
    pre_corrected: &str,
    style: PunctuationStyle,
    prev_context: Option<&str>,
    app_context: Option<&str>,
) -> Option<String> {
    if style == PunctuationStyle::RawNoPunct {
        return None;
    }
    if crate::fact_guard::has_self_correction_marker(pre_corrected) {
        return None;
    }

    let mut text = pre_corrected.trim();
    if text.is_empty() {
        return None;
    }

    // Strip leading isolated spoken fillers cleanly.
    const LEADING_FILLERS: &[&str] = &["就是说", "这个吧", "那个", "这个", "嗯", "啊", "呃", "哦"];
    loop {
        let mut stripped = false;
        for &filler in LEADING_FILLERS {
            if let Some(after) = text.strip_prefix(filler) {
                let first_after = after.chars().next();
                if first_after.is_some_and(|c| c.is_whitespace() || "，,、。.".contains(c)) {
                    let next = after
                        .trim_start_matches(|c: char| c.is_whitespace() || "，,、。.".contains(c))
                        .trim_start();
                    if !next.is_empty() {
                        text = next;
                        stripped = true;
                        break;
                    }
                }
            }
        }
        if !stripped {
            break;
        }
    }

    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || chars.len() > 24 {
        return None;
    }

    if prev_context.map(str::trim).is_some_and(|c| !c.is_empty()) {
        const CONT_PREFIXES: &[&str] = &[
            "第一", "第二", "第三", "首先", "其次", "最后", "还有", "另外", "然后", "但是", "不过",
        ];
        if CONT_PREFIXES.iter().any(|p| text.starts_with(p)) {
            return None;
        }
    }

    const LIST_CUES: &[&str] = &["第一", "第二", "第三", "首先", "其次", "最后"];
    if LIST_CUES.iter().any(|cue| text.contains(cue)) {
        return None;
    }

    const NUMERAL_CUES: &[&str] = &["零点", "点半", "百分之", "万", "千", "百"];
    if NUMERAL_CUES.iter().any(|cue| text.contains(cue)) {
        return None;
    }

    let cn_digits = ['一', '二', '三', '四', '五', '六', '七', '八', '九', '十', '零', '两'];
    for (i, &ch) in chars.iter().enumerate() {
        if cn_digits.contains(&ch) && !is_fast_path_safe_chinese_numeral_word(&chars, i) {
            return None;
        }
    }

    if has_suspicious_cjk_stutter(&chars) || has_isolated_mixed_script_noise(&chars) {
        return None;
    }

    if has_mixed_cjk_and_latin(&chars)
        || has_tech_or_transliteration_cue(text)
        || (app_context_hints_ai_or_dev(app_context)
            && chars.iter().any(|c| c.is_ascii_alphabetic()))
    {
        return None;
    }

    let final_text = match style {
        PunctuationStyle::CasualNoPeriod => strip_trailing_period(text),
        PunctuationStyle::Smart | PunctuationStyle::CleanOnly | PunctuationStyle::RawNoPunct => {
            text.to_string()
        }
    };
    if final_text.trim().is_empty() {
        None
    } else {
        Some(final_text)
    }
}

#[allow(dead_code)]
pub fn try_fast_path_quick_clean(
    pre_corrected: &str,
    style: PunctuationStyle,
    prev_context: Option<&str>,
) -> Option<String> {
    try_fast_path_quick_clean_with_context(pre_corrected, style, prev_context, None)
}

pub async fn is_local_server_ready_fast(base_url: &str, timeout: Duration) -> bool {
    let clean_base = base_url.trim_end_matches('/');
    let Ok(client) = http_client_for_url(base_url, false) else {
        return false;
    };
    let health_url = format!("{clean_base}/health");
    match client.get(&health_url).timeout(timeout).send().await {
        Ok(resp) => {
            let code = resp.status().as_u16();
            if resp.status().is_success() {
                return true;
            }
            if code == 404 || code == 405 {
                let models_url = format!("{clean_base}/v1/models");
                if let Ok(m_resp) = client.get(&models_url).timeout(timeout).send().await {
                    return m_resp.status().is_success();
                }
            }
            false
        }
        Err(_) => false,
    }
}

pub async fn check_health(base_url: &str, model: &str) -> LlmHealthStatus {
    let clean_base = base_url.trim_end_matches('/');
    let url = format!("{clean_base}/health");
    let client = match http_client_for_url(base_url, false) {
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

    match client.get(&url).timeout(Duration::from_secs(2)).send().await {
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
                if let Ok(m_resp) = client
                    .get(&models_url)
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await
                {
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

#[allow(dead_code)]
pub async fn polish_text(
    base_url: &str,
    model: &str,
    template: PolishTemplate,
    hotwords: &[String],
    raw_text: &str,
) -> Result<PolishResult, String> {
    polish_text_with_context(base_url, model, template, hotwords, None, raw_text).await
}

#[allow(dead_code)]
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

async fn send_single_endpoint_completion(
    base_url: &str,
    model: &str,
    api_format: CloudApiFormat,
    api_key: Option<&str>,
    is_cloud: bool,
    system_prompt: &str,
    user_content: &str,
    temperature: f32,
    max_tokens: Option<u32>,
    timeout_secs: u64,
    cancel_notify: Option<&Arc<Notify>>,
    json_object_mode: bool,
) -> Result<(String, u64), String> {
    let client = http_client_for_url(base_url, is_cloud)?;
    let started = Instant::now();

    let svc_label = if is_cloud {
        "云端推理服务"
    } else {
        "本地推理服务"
    };

    let mut json_mode_attempts = Vec::new();
    if matches!(api_format, CloudApiFormat::Auto | CloudApiFormat::Openai) && json_object_mode {
        json_mode_attempts.push(true);
    }
    json_mode_attempts.push(false);

    let mut success_resp = None;
    for use_json_mode in json_mode_attempts {
        let (url, req_builder) = match api_format {
            CloudApiFormat::Anthropic => {
                let url = build_anthropic_messages_url(base_url);
                let payload = AnthropicMessagesRequest {
                    model,
                    max_tokens: max_tokens.unwrap_or(2048),
                    temperature,
                    system: system_prompt,
                    messages: vec![ChatMessage {
                        role: "user",
                        content: user_content,
                    }],
                };
                let mut rb = client
                    .post(&url)
                    .timeout(Duration::from_secs(timeout_secs))
                    .header("anthropic-version", "2023-06-01")
                    .header("content-type", "application/json");
                if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
                    rb = rb.header("x-api-key", key);
                }
                (url, rb.json(&payload))
            }
            CloudApiFormat::Auto | CloudApiFormat::Openai => {
                let url = build_openai_chat_url(base_url);
                let standard_openai = is_cloud || is_standard_openai_endpoint(base_url, model);
                let payload = ChatCompletionRequest {
                    model,
                    messages: vec![
                        ChatMessage {
                            role: "system",
                            content: system_prompt,
                        },
                        ChatMessage {
                            role: "user",
                            content: user_content,
                        },
                    ],
                    temperature,
                    max_tokens,
                    cache_prompt: (!standard_openai).then_some(true),
                    chat_template_kwargs: (!standard_openai)
                        .then_some(ChatTemplateKwargs { enable_thinking: false }),
                    response_format: use_json_mode.then_some(ResponseFormat { kind: "json_object" }),
                };
                let mut rb = client
                    .post(&url)
                    .timeout(Duration::from_secs(timeout_secs));
                if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
                    rb = rb.bearer_auth(key);
                }
                (url, rb.json(&payload))
            }
        };

        let send_fut = req_builder.send();
        let resp = if let Some(notify) = cancel_notify {
            tokio::select! {
                _ = notify.notified() => return Err("后台整理已让位给前台语音使用".to_string()),
                r = send_fut => r.map_err(|e| crate::secrets::redact_secret_in_text(&format!("请求{svc_label}失败 ({url}): {e}"), api_key))?,
            }
        } else {
            send_fut
                .await
                .map_err(|e| crate::secrets::redact_secret_in_text(&format!("请求{svc_label}失败 ({url}): {e}"), api_key))?
        };

        if !resp.status().is_success() {
            let status = resp.status();
            if use_json_mode && matches!(status.as_u16(), 400 | 422 | 501) {
                continue;
            }
            let body = tokio::time::timeout(Duration::from_secs(3), resp.text())
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            let clipped_body: String = body.chars().take(280).collect();
            let msg = crate::secrets::redact_secret_in_text(&format!("{svc_label}错误 {status}: {clipped_body}"), api_key);
            return Err(msg);
        }

        success_resp = Some(resp);
        break;
    }

    let resp = success_resp.ok_or_else(|| format!("{svc_label}未返回有效响应"))?;

    let body_read_timeout = Duration::from_secs(timeout_secs.max(5));
    let body_text = if let Some(notify) = cancel_notify {
        tokio::select! {
            _ = notify.notified() => return Err("后台整理已让位给前台语音使用".to_string()),
            b = tokio::time::timeout(body_read_timeout, resp.text()) => b
                .map_err(|_| format!("读取{svc_label}响应超时 ({}s)", body_read_timeout.as_secs()))?
                .map_err(|e| format!("读取模型响应失败: {e}"))?,
        }
    } else {
        tokio::time::timeout(body_read_timeout, resp.text())
            .await
            .map_err(|_| format!("读取{svc_label}响应超时 ({}s)", body_read_timeout.as_secs()))?
            .map_err(|e| format!("读取模型响应失败: {e}"))?
    };

    let raw_out = match api_format {
        CloudApiFormat::Anthropic => {
            let parsed: AnthropicMessagesResponse = serde_json::from_str(&body_text)
                .map_err(|e| format!("解析 Anthropic 响应失败: {e}"))?;
            parsed
                .content
                .into_iter()
                .filter(|b| b.kind.is_empty() || b.kind == "text")
                .map(|b| b.text)
                .collect::<Vec<_>>()
                .join("")
        }
        CloudApiFormat::Auto | CloudApiFormat::Openai => {
            let parsed: ChatCompletionResponse = serde_json::from_str(&body_text)
                .map_err(|e| format!("解析模型响应失败: {e}"))?;
            parsed
                .choices
                .into_iter()
                .next()
                .and_then(|c| c.message.content)
                .unwrap_or_default()
        }
    };

    let duration_ms = started.elapsed().as_millis() as u64;
    Ok((strip_thinking_tags(&raw_out), duration_ms))
}

async fn send_completion_via_endpoint_inner(
    endpoint: &LlmEndpoint,
    system_prompt: &str,
    user_content: &str,
    temperature: f32,
    max_tokens: Option<u32>,
    timeout_secs: u64,
    cancel_notify: Option<Arc<Notify>>,
    json_object_mode: bool,
) -> Result<(String, u64, String), String> {
    let primary = send_single_endpoint_completion(
        &endpoint.base_url,
        &endpoint.model,
        endpoint.api_format,
        endpoint.api_key.as_deref(),
        endpoint.is_cloud,
        system_prompt,
        user_content,
        temperature,
        max_tokens,
        timeout_secs,
        cancel_notify.as_ref(),
        json_object_mode,
    )
    .await;

    match primary {
        Ok((text, ms)) => {
            let model_label = if endpoint.is_cloud {
                format!("{} · {}", endpoint.provider_label, endpoint.model)
            } else {
                endpoint.model.clone()
            };
            Ok((text, ms, model_label))
        }
        Err(err) => {
            if err.contains("让位") {
                return Err(err);
            }
            if endpoint.is_cloud {
                if let Some((ref local_url, ref local_model)) = endpoint.fallback_local {
                    if let Ok((text, ms)) = send_single_endpoint_completion(
                        local_url,
                        local_model,
                        CloudApiFormat::Openai,
                        None,
                        false,
                        system_prompt,
                        user_content,
                        temperature,
                        max_tokens,
                        timeout_secs,
                        cancel_notify.as_ref(),
                        json_object_mode,
                    )
                    .await
                    {
                        return Ok((text, ms, format!("{local_model} (本地回退)")));
                    }
                }
            }
            Err(err)
        }
    }
}

pub async fn send_completion_via_endpoint(
    endpoint: &LlmEndpoint,
    system_prompt: &str,
    user_content: &str,
    temperature: f32,
    max_tokens: Option<u32>,
    timeout_secs: u64,
    cancel_notify: Option<Arc<Notify>>,
) -> Result<(String, u64, String), String> {
    send_completion_via_endpoint_inner(
        endpoint,
        system_prompt,
        user_content,
        temperature,
        max_tokens,
        timeout_secs,
        cancel_notify,
        false,
    )
    .await
}

pub async fn send_json_completion_via_endpoint(
    endpoint: &LlmEndpoint,
    system_prompt: &str,
    user_content: &str,
    temperature: f32,
    max_tokens: Option<u32>,
    timeout_secs: u64,
    cancel_notify: Option<Arc<Notify>>,
) -> Result<(String, u64, String), String> {
    send_completion_via_endpoint_inner(
        endpoint,
        system_prompt,
        user_content,
        temperature,
        max_tokens,
        timeout_secs,
        cancel_notify,
        true,
    )
    .await
}

pub async fn test_cloud_connection(cloud: &CloudApiConfig) -> LlmHealthStatus {
    let detected = detect_cloud_api(
        &cloud.api_key,
        &cloud.base_url,
        cloud.api_format,
        &cloud.model,
    );
    if cloud.api_key.trim().is_empty() {
        return LlmHealthStatus {
            reachable: false,
            status_code: None,
            message: "请先填写云端 API Key".to_string(),
            base_url: detected.base_url,
            model: detected.model,
        };
    }

    let endpoint = LlmEndpoint {
        is_cloud: true,
        provider_label: detected.provider_name.clone(),
        api_format: detected.resolved_format,
        base_url: detected.base_url.clone(),
        model: detected.model.clone(),
        api_key: Some(cloud.api_key.trim().to_string()),
        fallback_local: None,
    };

    let format_label = match detected.resolved_format {
        CloudApiFormat::Anthropic => "Anthropic",
        CloudApiFormat::Openai | CloudApiFormat::Auto => "OpenAI",
    };

    match send_completion_via_endpoint(
        &endpoint,
        "Reply OK.",
        "ping",
        0.0,
        Some(16),
        18,
        None,
    )
    .await
    {
        Ok((_, ms, _)) => LlmHealthStatus {
            reachable: true,
            status_code: Some(200),
            message: format!(
                "云端连接成功：{} ({} · {} · {}ms)",
                detected.provider_name, format_label, detected.model, ms
            ),
            base_url: detected.base_url,
            model: detected.model,
        },
        Err(err) => LlmHealthStatus {
            reachable: false,
            status_code: None,
            message: err,
            base_url: detected.base_url,
            model: detected.model,
        },
    }
}

#[allow(dead_code)]
async fn send_chat_completion(
    base_url: &str,
    model: &str,
    system_prompt: &str,
    user_content: &str,
    temperature: f32,
    timeout_secs: u64,
) -> Result<(String, u64), String> {
    send_single_endpoint_completion(
        base_url,
        model,
        CloudApiFormat::Openai,
        None,
        false,
        system_prompt,
        user_content,
        temperature,
        None,
        timeout_secs,
        None,
        false,
    )
    .await
}

fn quick_punctuation_rule(style: PunctuationStyle) -> Option<&'static str> {
    match style {
        PunctuationStyle::CasualNoPeriod => {
            Some("句中保留必要逗号与顿号，疑问感叹保留，整段末尾不要加句号“。”，保持轻快聊天感。")
        }
        PunctuationStyle::CleanOnly => {
            Some("仅做最小必要口水词清理与同音纠偏，保持原句语序与用词，不要强行拆行分点。")
        }
        PunctuationStyle::Smart | PunctuationStyle::RawNoPunct => None,
    }
}

pub fn normalize_quick_clean_output(
    text: &str,
    effective_template: PolishTemplate,
    style: PunctuationStyle,
    prev_context: Option<&str>,
    raw_trimmed: &str,
) -> String {
    let mut s = text.to_string();
    if effective_template == PolishTemplate::QuickClean {
        s = sanitize_quick_output(&s);
        s = strip_repeated_context_with_raw(&s, prev_context, raw_trimmed);
        if style == PunctuationStyle::CasualNoPeriod {
            s = strip_trailing_period(&s);
        }
    }
    s
}

#[allow(clippy::too_many_arguments)]
pub async fn request_polish_draft(
    endpoint: &LlmEndpoint,
    effective_template: PolishTemplate,
    style: PunctuationStyle,
    hotwords: &[String],
    prev_context: Option<&str>,
    app_context: Option<&str>,
    personal_memory_hint: Option<&str>,
    protected_facts_block: Option<&str>,
    raw_text: &str,
    prompts: &SystemPromptConfig,
) -> Result<PolishResult, String> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Err("待整理文本为空".to_string());
    }

    let defaults = default_system_prompts();
    let system_prompt = if effective_template == PolishTemplate::QuickClean {
        if prompts.quick_clean.trim().is_empty() {
            build_quick_system_prompt(style, hotwords)
        } else {
            compose_system_prompt(
                &prompts.quick_clean,
                &defaults.quick_clean,
                hotwords,
                quick_punctuation_rule(style),
                None,
            )
        }
    } else if prompts.longform.trim().is_empty() {
        build_system_prompt(effective_template, hotwords)
    } else {
        let mode_hint = match effective_template {
            PolishTemplate::FormalReport => Some("当前输出用途：正式汇报/微信/邮件发送文本，要求结论先行、分点清晰。"),
            PolishTemplate::MeetingMinutes => Some("当前输出用途：结构化纪要/要点清单，要求结论与待办分点清晰。"),
            _ => None,
        };
        compose_system_prompt(
            &prompts.longform,
            &defaults.longform,
            hotwords,
            mode_hint,
            None,
        )
    };

    let user_content = format_user_message_enriched(
        prev_context,
        app_context,
        personal_memory_hint,
        protected_facts_block,
        trimmed,
    );
    let input_chars = trimmed.chars().count() as u32;
    let max_tokens = if effective_template == PolishTemplate::QuickClean {
        Some((input_chars.saturating_mul(3) + 128).clamp(192, 1024))
    } else {
        Some((input_chars.saturating_mul(3) + 256).clamp(512, 2048))
    };
    let timeout = if effective_template == PolishTemplate::QuickClean {
        if endpoint.is_cloud { 25 } else { 18 }
    } else if endpoint.is_cloud {
        35
    } else {
        30
    };
    let (cleaned_text, duration_ms, model_used) = send_completion_via_endpoint(
        endpoint,
        &system_prompt,
        &user_content,
        0.15,
        max_tokens,
        timeout,
        None,
    )
    .await?;

    let normalized =
        normalize_quick_clean_output(&cleaned_text, effective_template, style, prev_context, trimmed);

    Ok(PolishResult {
        cleaned_text: normalized,
        duration_ms,
        model: model_used,
    })
}

pub async fn request_fact_guard_repair(
    endpoint: &LlmEndpoint,
    raw_input: &str,
    draft_text: &str,
    violations_formatted: &str,
    effective_template: PolishTemplate,
    style: PunctuationStyle,
    prev_context: Option<&str>,
) -> Result<(String, u64), String> {
    let trimmed = raw_input.trim();
    let input_chars = trimmed.chars().count() as u32;
    let repair_prompt = "你是严格的事实时真校对修复器。只修复 <draft> 中违背 <violations> 的事实偏差（金额/百分比/小数/日期/时间/数量/否定限制/文件名标识符/口述纠错），其余顺滑润色尽量保留。直接输出修复后的最终文本，不要解释。";
    let repair_user = format!(
        "<input>\n{trimmed}\n</input>\n<draft>\n{draft_text}\n</draft>\n<violations>\n{violations_formatted}\n</violations>"
    );
    let repair_max_tokens = Some((input_chars.saturating_mul(3) + 128).clamp(192, 1024));
    let (rep_text, rep_ms, _) = send_completion_via_endpoint(
        endpoint,
        repair_prompt,
        &repair_user,
        0.0,
        repair_max_tokens,
        if endpoint.is_cloud { 15 } else { 12 },
        None,
    )
    .await?;
    Ok((
        normalize_quick_clean_output(&rep_text, effective_template, style, prev_context, trimmed),
        rep_ms,
    ))
}

#[allow(clippy::too_many_arguments)]
pub async fn polish_text_via_endpoint_with_memory(
    endpoint: &LlmEndpoint,
    template: PolishTemplate,
    style: PunctuationStyle,
    hotwords: &[String],
    prev_context: Option<&str>,
    app_context: Option<&str>,
    personal_memory_hint: Option<&str>,
    raw_text: &str,
    prompts: &SystemPromptConfig,
) -> Result<PolishResult, String> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Err("待整理文本为空".to_string());
    }

    let facts = crate::fact_guard::extract_protected_facts(trimmed);
    let facts_block = facts.render_prompt_block();
    let facts_opt = (!facts_block.is_empty()).then_some(facts_block.as_str());

    let effective_template = resolve_effective_template(template, trimmed, app_context);
    let draft = request_polish_draft(
        endpoint,
        effective_template,
        style,
        hotwords,
        prev_context,
        app_context,
        personal_memory_hint,
        facts_opt,
        trimmed,
        prompts,
    )
    .await?;

    let mut duration_ms = draft.duration_ms;
    let model_used = draft.model;
    let mut cleaned_text =
        crate::fact_guard::try_deterministic_identifier_repair(&facts, &draft.cleaned_text);

    if !facts.is_empty() {
        let report = crate::fact_guard::verify_output(&facts, &cleaned_text);
        if !report.is_ok() {
            let mut repaired_accepted = false;
            if let Ok((rep_text, rep_ms)) = request_fact_guard_repair(
                endpoint,
                trimmed,
                &cleaned_text,
                &report.format_violations(),
                effective_template,
                style,
                prev_context,
            )
            .await
            {
                duration_ms = duration_ms.saturating_add(rep_ms);
                let normalized_rep =
                    crate::fact_guard::try_deterministic_identifier_repair(&facts, &rep_text);
                if crate::fact_guard::verify_output(&facts, &normalized_rep).is_ok() {
                    cleaned_text = normalized_rep;
                    repaired_accepted = true;
                }
            }

            if !repaired_accepted {
                cleaned_text = crate::fact_guard::safe_fallback(trimmed, &facts, style);
            }
        }
    }

    Ok(PolishResult {
        cleaned_text,
        duration_ms,
        model: model_used,
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn polish_text_via_endpoint(
    endpoint: &LlmEndpoint,
    template: PolishTemplate,
    style: PunctuationStyle,
    hotwords: &[String],
    prev_context: Option<&str>,
    app_context: Option<&str>,
    raw_text: &str,
    prompts: &SystemPromptConfig,
) -> Result<PolishResult, String> {
    polish_text_via_endpoint_with_memory(
        endpoint,
        template,
        style,
        hotwords,
        prev_context,
        app_context,
        None,
        raw_text,
        prompts,
    )
    .await
}

#[allow(dead_code)]
pub async fn polish_text_with_style(
    base_url: &str,
    model: &str,
    template: PolishTemplate,
    style: PunctuationStyle,
    hotwords: &[String],
    prev_context: Option<&str>,
    raw_text: &str,
) -> Result<PolishResult, String> {
    let endpoint = LlmEndpoint {
        is_cloud: false,
        provider_label: "本地引擎".to_string(),
        api_format: CloudApiFormat::Openai,
        base_url: base_url.to_string(),
        model: model.to_string(),
        api_key: None,
        fallback_local: None,
    };
    polish_text_via_endpoint(
        &endpoint,
        template,
        style,
        hotwords,
        prev_context,
        None,
        raw_text,
        &SystemPromptConfig::default(),
    )
    .await
}

pub fn build_voice_transform_system_prompt(
    kind: &crate::extensions::VoiceTransformKind,
    hotwords: &[String],
) -> String {
    use crate::extensions::VoiceTransformKind;

    let base = match kind {
        VoiceTransformKind::Translate { target_lang } => format!(
            "你是语音转文字实时翻译助手。对 <input> 中的口述正文（若有 <app> 仅作语境参考，禁止复述标签）：\n\
1. 先清理口水词与同音错字，再准确自然地翻译为{target_lang}；\n\
2. 完整保留专有名词（如人名/品牌/技术词）与数字、时间、百分比；\n\
3. 只输出最终的{target_lang}译文正文，严禁附带任何解释、原文对照、标题或多余引号。"
        ),
        VoiceTransformKind::FormalEmail => {
            "你是资深商务邮件撰写助手。将 <input> 中的口述内容改写为规范、礼貌、得体且条理清晰的正式邮件正文：\n\
1. 自动去除口头禅并理顺逻辑，按邮件阅读习惯合理分段；\n\
2. 若内容包含明确对象或请示/汇报事项，可补全简洁得体的称呼或礼貌收尾，避免冗长假大空；\n\
3. 严格保留时间、数字、金额与专有名词，禁止捏造事实；\n\
4. 只输出邮件正文，禁止添加“以下是为您改写的邮件”等解释性文字。"
                .to_string()
        }
        VoiceTransformKind::FormalNotice => {
            "你是企业正式公告与通知撰稿助手。将 <input> 中的口述内容改写为庄重、严谨、权威且一目了然的正式公告/通知口吻：\n\
1. 去除口语化赘词，措辞规范客观，重点事项、执行时间与要求突出清晰；\n\
2. 适当采用分段落或编号条目呈现关键要求，方便全员快速阅读；\n\
3. 严格保留原意与数字/日期/制度细节，禁止擅自编造条款；\n\
4. 只输出公告正文，禁止附加额外解释。"
                .to_string()
        }
        VoiceTransformKind::StrictRigorous { stern: true } => {
            "你是高标准职场沟通润色助手。将 <input> 中的口述内容润色优化，使其语言自然流畅、逻辑严谨且语气严厉坚定：\n\
1. 去除口水词与模糊表达，直指问题本质、底线或明确整改期限与责任要求；\n\
2. 保持高度专业与分寸感（严谨、有威慑力、不骂脏话、不人身攻击）；\n\
3. 保留原有核心事实、时间与数字，不编造新内容；\n\
4. 只输出润色后的正文，禁止解释。"
                .to_string()
        }
        VoiceTransformKind::StrictRigorous { stern: false } => {
            "你是专业文案润色助手。将 <input> 中的口述内容润色优化，使其语言自然流畅、措辞专业严谨、逻辑清晰：\n\
1. 去除口水词与重复表达，提升句式规范度与精准度；\n\
2. 保留原有核心事实、专有名词与阿拉伯数字；\n\
3. 只输出润色后的正文，禁止任何解释。"
                .to_string()
        }
        VoiceTransformKind::BulletList => {
            "你是结构化信息整理助手。将 <input> 中的口述内容提炼并整理成条理分明的要点清单：\n\
1. 去除口头禅与冗余寒暄，按逻辑归纳或顺序提炼为简洁的编号/项目清单（如 1. ...\\n2. ...）；\n\
2. 每条直击要点、信息完整，保留关键数字、时间、责任人及专有名词；\n\
3. 只输出要点清单本身，禁止加开场白或总结废话。"
                .to_string()
        }
        VoiceTransformKind::Colloquial => {
            "你是口语表达改写助手。将 <input> 中的内容改写成更加自然、轻松、接地气的日常口语化表达：\n\
1. 用平时真人说话/微信聊天的自然用词与语序替换生硬书面语；\n\
2. 完整保留原意、事实与专有名词，不要丢失关键信息；\n\
3. 只输出改写后的口语文本，禁止附带解释。"
                .to_string()
        }
        VoiceTransformKind::NaturalPolish => {
            "你是语音润色助手。对 <input> 进行自然流畅的语气润色与纠偏：\n\
1. 清除口水词与病句，使表达更顺畅、得体、有条理，但忠于原意；\n\
2. 保留专有名词与数字格式；\n\
3. 只输出润色后的正文，禁止解释。"
                .to_string()
        }
    };

    let canonical_hw = crate::hotwords::extract_canonical_hotwords(hotwords);
    if canonical_hw.is_empty() {
        base
    } else {
        format!("{base}\n专有热词参考：{}", canonical_hw.join("、"))
    }
}

pub async fn apply_voice_transform_via_endpoint(
    endpoint: &LlmEndpoint,
    cmd: &crate::extensions::VoiceTransformCommand,
    hotwords: &[String],
    app_context: Option<&str>,
) -> Result<PolishResult, String> {
    let trimmed = cmd.payload.trim();
    if trimmed.is_empty() {
        return Err("待转换文本为空".to_string());
    }

    let system_prompt = build_voice_transform_system_prompt(&cmd.kind, hotwords);
    let user_content = format_user_message_with_app(None, app_context, trimmed);
    let transform_max_tokens =
        Some(((trimmed.chars().count() as u32).saturating_mul(3) + 256).clamp(256, 2048));
    let timeout = if endpoint.is_cloud { 25 } else { 20 };
    let (cleaned_raw, duration_ms, model_used) = send_completion_via_endpoint(
        endpoint,
        &system_prompt,
        &user_content,
        0.2,
        transform_max_tokens,
        timeout,
        None,
    )
    .await?;

    let cleaned_text = sanitize_quick_output(&cleaned_raw);
    Ok(PolishResult {
        cleaned_text,
        duration_ms,
        model: model_used,
    })
}

pub async fn summarize_meeting_chunk_via_endpoint(
    endpoint: &LlmEndpoint,
    hotwords: &[String],
    chunk_index: usize,
    total_chunks: usize,
    transcript_chunk: &str,
    custom_meeting_prompt: &str,
) -> Result<String, String> {
    let default_chunk_prompt = format!(
        "你是专业的会议纪要整理助手。当前正在提炼长会议的第 {chunk_index}/{total_chunks} 段对话。\n\
要求：\n\
1. 纠偏语音识别错别字，保留阿拉伯数字、时间、百分比和专有名词；\n\
2. 严格保留发言人归属（如 [我]、[参会人 1]、[说话人 A]），禁止张冠李戴或杜撰内容；\n\
3. 用简洁分点提炼本段核心议题、关键观点、明确结论与待办事项（Action Items）。"
    );
    let system_prompt = if custom_meeting_prompt.trim().is_empty() {
        compose_system_prompt("", &default_chunk_prompt, hotwords, None, None)
    } else {
        let guardrail = format!(
            "当前正在提炼长会议第 {chunk_index}/{total_chunks} 段带声纹逐字稿，请严格保留发言人归属（如 [我]、[参会人 1]），不杜撰内容。"
        );
        compose_system_prompt(
            custom_meeting_prompt,
            &default_chunk_prompt,
            hotwords,
            None,
            Some(&guardrail),
        )
    };
    let user_content = format!(
        "以下为第 {chunk_index}/{total_chunks} 段会议带声纹逐字稿，请提炼要点：\n\n{transcript_chunk}"
    );
    let (summary, _, _) = send_completion_via_endpoint(
        endpoint,
        &system_prompt,
        &user_content,
        0.2,
        Some(2048),
        90,
        None,
    )
    .await?;
    Ok(summary)
}

#[allow(dead_code)]
pub async fn summarize_meeting_chunk(
    base_url: &str,
    model: &str,
    hotwords: &[String],
    chunk_index: usize,
    total_chunks: usize,
    transcript_chunk: &str,
) -> Result<String, String> {
    let endpoint = LlmEndpoint {
        is_cloud: false,
        provider_label: "本地引擎".to_string(),
        api_format: CloudApiFormat::Openai,
        base_url: base_url.to_string(),
        model: model.to_string(),
        api_key: None,
        fallback_local: None,
    };
    summarize_meeting_chunk_via_endpoint(
        &endpoint,
        hotwords,
        chunk_index,
        total_chunks,
        transcript_chunk,
        "",
    )
    .await
}

pub async fn synthesize_meeting_minutes_via_endpoint(
    endpoint: &LlmEndpoint,
    hotwords: &[String],
    title: &str,
    mode_label: &str,
    content: &str,
    is_single_pass: bool,
    custom_meeting_prompt: &str,
) -> Result<String, String> {
    let source_kind = if is_single_pass {
        "带声纹标注的完整会议逐字稿"
    } else {
        "长会议各分段核心要点汇总"
    };
    let defaults = default_system_prompts();
    let guardrail = format!(
        "输入来源：{source_kind}。请确保输出 Markdown 清晰可用，严格保留发言人归属，不得编造原文没有的结论或人名。"
    );
    let system_prompt = compose_system_prompt(
        custom_meeting_prompt,
        &defaults.meeting_minutes,
        hotwords,
        None,
        Some(&guardrail),
    );
    let user_content = format!(
        "会议名称：{title}\n录制模式：{mode_label}\n\n待整理内容如下：\n\n{content}"
    );
    let (minutes, _, _) = send_completion_via_endpoint(
        endpoint,
        &system_prompt,
        &user_content,
        0.2,
        Some(3072),
        120,
        None,
    )
    .await?;
    Ok(minutes)
}

pub fn clean_generated_meeting_title(raw: &str) -> Result<String, String> {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or_else(|| "模型未返回有效会议标题".to_string())?;

    let mut s = first_line
        .trim_start_matches(|c: char| matches!(c, '#' | '*' | '-' | '>' | ' ' | '\t'))
        .trim();
    for prefix in ["会议标题：", "会议标题:", "标题：", "标题:"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
            break;
        }
    }
    let s = s
        .trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '“' | '”' | '‘' | '’' | '《' | '》' | '`' | '。' | '.'
            )
        })
        .trim();
    if s.is_empty() || s.contains("未就绪") || s.contains("调用失败") {
        return Err("生成的会议标题无效".to_string());
    }
    let clamped: String = s.chars().take(32).collect();
    Ok(clamped.trim().to_string())
}

pub async fn generate_meeting_title_via_endpoint(
    endpoint: &LlmEndpoint,
    summary_markdown: &str,
    transcript_preview: &str,
) -> Result<String, String> {
    let summary_slice: String = summary_markdown.chars().take(1200).collect();
    let transcript_slice: String = transcript_preview.chars().take(800).collect();
    if summary_slice.trim().is_empty() && transcript_slice.trim().is_empty() {
        return Err("无有效会议内容，跳过生成标题".to_string());
    }
    let system_prompt = "你是会议主题提炼助手。请根据提供的会议纪要与对话摘录，提炼一个精准、简洁的中文会议标题（建议 8 到 20 个字）。\n\
要求：\n\
1. 严格基于内容提炼核心主题，不要编造信息；\n\
2. 只输出一行纯文本标题，不要加书名号、引号、Markdown 标题符号、日期或句号。";
    let user_content = if !summary_slice.trim().is_empty()
        && !summary_slice.trim_start().starts_with("> 大模型")
    {
        format!("会议纪要摘要：\n{summary_slice}\n\n部分原话参考：\n{transcript_slice}")
    } else {
        format!("会议对话摘录：\n{transcript_slice}")
    };

    let (raw, _, _) = send_completion_via_endpoint(
        endpoint,
        system_prompt,
        &user_content,
        0.2,
        Some(48),
        25,
        None,
    )
    .await?;
    clean_generated_meeting_title(&raw)
}

#[allow(dead_code)]
pub async fn synthesize_meeting_minutes(
    base_url: &str,
    model: &str,
    hotwords: &[String],
    title: &str,
    mode_label: &str,
    content: &str,
    is_single_pass: bool,
) -> Result<String, String> {
    let endpoint = LlmEndpoint {
        is_cloud: false,
        provider_label: "本地引擎".to_string(),
        api_format: CloudApiFormat::Openai,
        base_url: base_url.to_string(),
        model: model.to_string(),
        api_key: None,
        fallback_local: None,
    };
    synthesize_meeting_minutes_via_endpoint(
        &endpoint,
        hotwords,
        title,
        mode_label,
        content,
        is_single_pass,
        "",
    )
    .await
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

        // Same-line re-punctuated echo should also be stripped.
        let repunctuated_echo = "先帝创业未半而中道崩殂 今天下三分，益州疲弊，然侍卫之臣不懈于内。";
        assert_eq!(
            strip_repeated_context_with_raw(
                repunctuated_echo,
                Some(ctx),
                "然侍卫之臣不懈于内"
            ),
            "然侍卫之臣不懈于内。"
        );

        // Trailing-clause echo from context should be stripped.
        let tail_ctx = "第一段已完成。我们下周二再核对发货仓进度";
        let tail_echo = "我们下周二再核对发货仓进度，麻烦提前导出清单。";
        assert_eq!(
            strip_repeated_context_with_raw(tail_echo, Some(tail_ctx), "麻烦提前导出清单"),
            "麻烦提前导出清单。"
        );

        // Intentional repetition by user must NOT be stripped.
        assert_eq!(
            strip_repeated_context_with_raw(
                "我们下周二再核对发货仓进度，顺便加上测试结果。",
                Some(tail_ctx),
                "我们下周二再核对发货仓进度顺便加上测试结果"
            ),
            "我们下周二再核对发货仓进度，顺便加上测试结果。"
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
            max_tokens: None,
            cache_prompt: None,
            chat_template_kwargs: None,
            response_format: None,
        };
        let serialized = serde_json::to_string(&payload).unwrap();
        assert!(!serialized.contains("cache_prompt"));
        assert!(!serialized.contains("chat_template_kwargs"));
        assert!(!serialized.contains("response_format"));

        let json_payload = ChatCompletionRequest {
            model: "Qwen3.5-4B",
            messages: vec![ChatMessage {
                role: "user",
                content: "你好",
            }],
            temperature: 0.1,
            max_tokens: Some(2048),
            cache_prompt: Some(true),
            chat_template_kwargs: Some(ChatTemplateKwargs {
                enable_thinking: false,
            }),
            response_format: Some(ResponseFormat {
                kind: "json_object",
            }),
        };
        let json_serialized = serde_json::to_string(&json_payload).unwrap();
        assert!(json_serialized.contains(r#""response_format":{"type":"json_object"}"#));
    }

    #[test]
    fn detect_cloud_api_auto_identifies_deepseek_openai_anthropic_and_providers() {
        let ds = detect_cloud_api("sk-123456", "", CloudApiFormat::Auto, "");
        assert_eq!(ds.provider_name, "DeepSeek");
        assert_eq!(ds.resolved_format, CloudApiFormat::Openai);
        assert_eq!(ds.base_url, "https://api.deepseek.com");
        assert_eq!(ds.endpoint_preview, "https://api.deepseek.com/v1/chat/completions");

        let ant = detect_cloud_api("sk-ant-api03-xyz", "", CloudApiFormat::Auto, "");
        assert_eq!(ant.resolved_format, CloudApiFormat::Anthropic);
        assert_eq!(ant.base_url, "https://api.anthropic.com");
        assert_eq!(ant.endpoint_preview, "https://api.anthropic.com/v1/messages");

        let ant_proxy = detect_cloud_api("sk-custom", "https://proxy.example.com/v1", CloudApiFormat::Anthropic, "claude-3-7-sonnet");
        assert_eq!(ant_proxy.resolved_format, CloudApiFormat::Anthropic);
        assert_eq!(ant_proxy.endpoint_preview, "https://proxy.example.com/v1/messages");

        let oai = detect_cloud_api("sk-proj-abc", "", CloudApiFormat::Auto, "");
        assert_eq!(oai.provider_name, "OpenAI");
        assert_eq!(oai.resolved_format, CloudApiFormat::Openai);
        assert_eq!(oai.endpoint_preview, "https://api.openai.com/v1/chat/completions");

        let qwen = detect_cloud_api("sk-abc", "https://dashscope.aliyuncs.com/compatible-mode/v1", CloudApiFormat::Auto, "");
        assert_eq!(qwen.provider_name, "阿里云百炼 (Qwen)");
        assert_eq!(
            qwen.endpoint_preview,
            "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"
        );
    }

    #[test]
    fn compose_system_prompt_handles_defaults_custom_and_hotwords_placeholder() {
        let defaults = default_system_prompts();
        assert!(!defaults.quick_clean.trim().is_empty());
        assert!(!defaults.history_projects.trim().is_empty());

        let with_var = compose_system_prompt(
            "只用热词：{{hotwords}}",
            &defaults.quick_clean,
            &["拣备仓".to_string(), "SKU".to_string()],
            Some("结尾不加句号"),
            None,
        );
        assert!(with_var.contains("只用热词：拣备仓、SKU"));
        assert!(with_var.contains("结尾不加句号"));

        let fallback = compose_system_prompt(
            "",
            "默认规则",
            &["DeepSeek".to_string()],
            None,
            Some("JSON护栏"),
        );
        assert!(fallback.contains("默认规则"));
        assert!(fallback.contains("DeepSeek"));
        assert!(fallback.contains("JSON护栏"));
    }

    #[test]
    fn fast_path_handles_clean_short_chat_and_strips_fillers() {
        assert_eq!(
            try_fast_path_quick_clean("嗯，好的收到。", PunctuationStyle::Smart, None).as_deref(),
            Some("好的收到。")
        );
        assert_eq!(
            try_fast_path_quick_clean("那个，帮我看一下这个。", PunctuationStyle::CasualNoPeriod, None)
                .as_deref(),
            Some("帮我看一下这个")
        );
        assert_eq!(
            try_fast_path_quick_clean("今天我们一起吃个饭？", PunctuationStyle::CasualNoPeriod, None)
                .as_deref(),
            Some("今天我们一起吃个饭？")
        );
    }

    #[test]
    fn fast_path_defers_complex_numerals_lists_stutter_and_long_sentences_to_llm() {
        assert_eq!(
            try_fast_path_quick_clean("在V零点二测试一二三", PunctuationStyle::Smart, None),
            None
        );
        assert_eq!(
            try_fast_path_quick_clean("第一点改界面第二点改后端", PunctuationStyle::Smart, None),
            None
        );
        assert_eq!(
            try_fast_path_quick_clean("帮我盖盖这个", PunctuationStyle::Smart, None),
            None
        );
        assert_eq!(
            try_fast_path_quick_clean("我用马K斗格式写好", PunctuationStyle::Smart, None),
            None
        );
        assert_eq!(
            try_fast_path_quick_clean(
                "这段话超过二十四个汉字所以需要交给大模型进行上下文润色和断句优化。",
                PunctuationStyle::Smart,
                None
            ),
            None
        );
        assert_eq!(
            try_fast_path_quick_clean("第二点马上跟进", PunctuationStyle::Smart, Some("1. 先看日志")),
            None
        );
    }

    #[test]
    fn format_user_message_with_app_includes_app_tag_cleanly() {
        let msg = format_user_message_with_app(
            Some("上一句"),
            Some("Cursor · main.rs"),
            "用 Claude 改一下",
        );
        assert!(msg.starts_with("<app>Cursor · main.rs</app>\n"));
        assert!(msg.contains("<context>\n上一句\n</context>"));
        assert!(msg.contains("<input>\n用 Claude 改一下\n</input>"));
    }

    #[test]
    fn sanitize_quick_output_strips_echoed_app_tag() {
        assert_eq!(
            sanitize_quick_output("<app>Cursor · main.rs</app>\n好的，帮我接入 Claude。"),
            "好的，帮我接入 Claude。"
        );
        assert_eq!(
            sanitize_quick_output("<app>\n好的，我看看。"),
            "好的，我看看。"
        );
    }

    #[test]
    fn fast_path_defers_mixed_english_and_ai_model_queries() {
        assert_eq!(
            try_fast_path_quick_clean("用 cloud 模型测一下", PunctuationStyle::Smart, None),
            None
        );
        assert_eq!(
            try_fast_path_quick_clean("对比一下 ChatGPT 和 Kimi", PunctuationStyle::Smart, None),
            None
        );
        assert_eq!(
            try_fast_path_quick_clean_with_context(
                "cloud",
                PunctuationStyle::Smart,
                None,
                Some("Cursor · main.rs")
            ),
            None
        );
        assert_eq!(
            try_fast_path_quick_clean("好的，我马上过去。", PunctuationStyle::Smart, None).as_deref(),
            Some("好的，我马上过去。")
        );
    }

    #[test]
    fn build_voice_transform_system_prompt_covers_all_variants_and_hotwords() {
        use crate::extensions::VoiceTransformKind;
        let hw = vec!["Claude <= 克劳德".to_string(), "ShionType".to_string()];

        let p_trans = build_voice_transform_system_prompt(
            &VoiceTransformKind::Translate { target_lang: "英文" },
            &hw,
        );
        assert!(p_trans.contains("英文"));
        assert!(p_trans.contains("Claude、ShionType"));

        let p_mail = build_voice_transform_system_prompt(&VoiceTransformKind::FormalEmail, &hw);
        assert!(p_mail.contains("正式邮件"));

        let p_notice = build_voice_transform_system_prompt(&VoiceTransformKind::FormalNotice, &[]);
        assert!(p_notice.contains("正式公告"));
        assert!(!p_notice.contains("专有热词参考"));

        let p_strict = build_voice_transform_system_prompt(
            &VoiceTransformKind::StrictRigorous { stern: true },
            &hw,
        );
        assert!(p_strict.contains("严谨且语气严厉"));

        let p_list = build_voice_transform_system_prompt(&VoiceTransformKind::BulletList, &hw);
        assert!(p_list.contains("要点清单"));

        let p_col = build_voice_transform_system_prompt(&VoiceTransformKind::Colloquial, &hw);
        assert!(p_col.contains("口语化"));

        let p_nat = build_voice_transform_system_prompt(&VoiceTransformKind::NaturalPolish, &hw);
        assert!(p_nat.contains("语气润色"));
    }

    #[test]
    fn cloud_privacy_and_hotword_guards_block_unacknowledged_cloud_access() {
        let mut cfg = AppConfig::default();
        cfg.engine_source = EngineSource::Cloud;
        cfg.cloud_api.api_key = "sk-test-123".to_string();
        cfg.hotwords = vec!["机密热词".to_string()];

        // Before privacy acknowledgement, resolve_active_endpoint must stay local and cloud-only returns None.
        let ep = resolve_active_endpoint(&cfg);
        assert!(!ep.is_cloud);
        assert!(resolve_cloud_only_endpoint(&cfg).is_none());
        assert!(scoped_hotwords(&cfg, true).is_empty());
        assert_eq!(scoped_hotwords(&cfg, false).len(), 1);

        // After privacy ack without hotword consent: cloud endpoint activates, hotwords stay blocked for cloud.
        cfg.cloud_privacy_acknowledged = true;
        let ep_cloud = resolve_active_endpoint(&cfg);
        assert!(ep_cloud.is_cloud);
        assert!(resolve_cloud_only_endpoint(&cfg).is_some());
        assert!(scoped_hotwords(&cfg, true).is_empty());

        // After hotword consent: cloud receives hotwords too.
        cfg.cloud_hotwords_authorized = true;
        assert_eq!(scoped_hotwords(&cfg, true), &["机密热词".to_string()]);
    }

    #[test]
    fn clean_generated_meeting_title_strips_markup_and_clamps_length() {
        assert_eq!(
            clean_generated_meeting_title("### 《Q4 发货仓波次优化复盘》。\n更多说明").unwrap(),
            "Q4 发货仓波次优化复盘"
        );
        assert_eq!(
            clean_generated_meeting_title("会议标题：\"语音输入法低延迟改造\"").unwrap(),
            "语音输入法低延迟改造"
        );
        assert!(clean_generated_meeting_title("> 大模型未就绪").is_err());
    }

    #[test]
    fn resolve_effective_template_routes_auto_and_respects_manual_override() {
        assert_eq!(
            resolve_effective_template(PolishTemplate::Auto, "今天下午三点在B座开会", None),
            PolishTemplate::QuickClean
        );
        assert_eq!(
            resolve_effective_template(
                PolishTemplate::Auto,
                "发封邮件给王总汇报一下本周仓储发货KPI与下周优化计划。",
                None
            ),
            PolishTemplate::FormalReport
        );
        assert_eq!(
            resolve_effective_template(
                PolishTemplate::Auto,
                "整理一下今天的会议纪要，第一块确认上线时间，第二块梳理风险与待办事项。",
                None
            ),
            PolishTemplate::MeetingMinutes
        );
        let long_prose = "今天上午我们一起排查了模型下载镜头的并发连接问题，然后把超时重试机制重构了一遍，接下来打算顺便把长句标点分段的边界条件也加进自动化测试里验证一下稳定性和延迟情况。";
        assert_eq!(
            resolve_effective_template(PolishTemplate::Auto, long_prose, None),
            PolishTemplate::DetailedProofread
        );
        assert_eq!(
            resolve_effective_template(PolishTemplate::FormalReport, "好", None),
            PolishTemplate::FormalReport
        );
    }

    #[test]
    fn loopback_url_detection_handles_local_and_cloud_hosts() {
        assert!(is_loopback_url("http://127.0.0.1:18080"));
        assert!(is_loopback_url("http://localhost:18080/v1"));
        assert!(is_loopback_url("http://[::1]:18080"));
        assert!(!is_loopback_url("https://api.deepseek.com"));
        assert!(!is_loopback_url("https://127.0.0.1.example.com/v1"));
    }
}
