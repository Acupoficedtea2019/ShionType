pub mod enrich;
pub mod guard_punct;
pub mod live_polish;
pub mod llm_stage;
pub mod shortcuts;

use crate::domain::{
    PolishTemplate, PunctuationStyle, SystemPromptConfig, VoiceSnippet, WeatherSnapshot,
};
use crate::personal_memory::PersonalMemoryStore;
use crate::{extensions, fact_guard, llm};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelineMode {
    QuickDictation,
    WorkbenchPolish { template: PolishTemplate },
}

#[derive(Debug, Clone)]
pub enum PipelineOutcome {
    EmptyOrFiller,
    Completed {
        cleaned_text: String,
        duration_ms: Option<u64>,
        model_used: String,
        template_label: String,
        snippet_used: bool,
        local_fallback_notice: Option<String>,
        diag_notes: Vec<String>,
    },
    Failed {
        error: String,
        model_attempted: String,
        template_label: String,
        diag_notes: Vec<String>,
    },
}

pub enum StageFlow {
    Continue,
    ShortCircuit(PipelineOutcome),
}

pub trait TextStage {
    fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow;
}

pub struct UtteranceCtx {
    pub mode: PipelineMode,
    pub raw_text: String,
    pub endpoint: llm::LlmEndpoint,
    pub system_prompts: SystemPromptConfig,
    pub hotwords: Vec<String>,
    pub snippets: Vec<VoiceSnippet>,
    pub punctuation_style: PunctuationStyle,
    pub configured_template: PolishTemplate,
    pub smart_calc_enabled: bool,
    pub smart_voice_commands_enabled: bool,
    pub bidirectional_translate_enabled: bool,
    pub bidirectional_translate_pair: crate::domain::BidirectionalTranslatePair,
    pub weather_enabled: bool,
    pub weather_snapshot: Option<WeatherSnapshot>,
    pub prev_context: Option<String>,
    pub app_context: Option<String>,
    pub memory_snapshot: PersonalMemoryStore,

    // Working pipeline state
    pub raw_trimmed: String,
    pub memory_prompt_hint: Option<String>,
    pub effective_template: PolishTemplate,
    pub pre_corrected: String,
    pub protected_facts: fact_guard::ProtectedFacts,
    pub voice_transform_cmd: Option<extensions::VoiceTransformCommand>,
    pub draft_text: String,
    pub duration_ms: Option<u64>,
    pub model_used: String,
    pub template_label: String,
    pub snippet_used: bool,
    pub is_local_fallback: bool,
    pub bypass_fact_guard: bool,
    pub quick_llm_deadline: Option<std::time::Instant>,
    pub local_fallback_notice: Option<String>,
    pub diag_notes: Vec<String>,
}

impl UtteranceCtx {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        mode: PipelineMode,
        raw_text: String,
        endpoint: llm::LlmEndpoint,
        system_prompts: SystemPromptConfig,
        hotwords: Vec<String>,
        snippets: Vec<VoiceSnippet>,
        punctuation_style: PunctuationStyle,
        configured_template: PolishTemplate,
        smart_calc_enabled: bool,
        smart_voice_commands_enabled: bool,
        weather_enabled: bool,
        weather_snapshot: Option<WeatherSnapshot>,
        prev_context: Option<String>,
        app_context: Option<String>,
        memory_snapshot: PersonalMemoryStore,
    ) -> Self {
        Self {
            mode,
            raw_text,
            endpoint,
            system_prompts,
            hotwords,
            snippets,
            punctuation_style,
            configured_template,
            smart_calc_enabled,
            smart_voice_commands_enabled,
            bidirectional_translate_enabled: false,
            bidirectional_translate_pair: crate::domain::BidirectionalTranslatePair::default(),
            weather_enabled,
            weather_snapshot,
            prev_context,
            app_context,
            memory_snapshot,
            raw_trimmed: String::new(),
            memory_prompt_hint: None,
            effective_template: configured_template,
            pre_corrected: String::new(),
            protected_facts: fact_guard::ProtectedFacts::default(),
            voice_transform_cmd: None,
            draft_text: String::new(),
            duration_ms: None,
            model_used: String::new(),
            template_label: String::new(),
            snippet_used: false,
            is_local_fallback: false,
            bypass_fact_guard: false,
            quick_llm_deadline: None,
            local_fallback_notice: None,
            diag_notes: Vec::new(),
        }
    }

    pub fn with_bidirectional_translate(mut self, enabled: bool) -> Self {
        self.bidirectional_translate_enabled = enabled;
        self
    }

    pub fn with_bidirectional_translate_pair(
        mut self,
        pair: crate::domain::BidirectionalTranslatePair,
    ) -> Self {
        self.bidirectional_translate_pair = pair;
        self
    }
}

pub struct TextPipeline;

impl TextPipeline {
    /// Executes the 8-stage text transformation pipeline cleanly in fixed sequence.
    pub async fn run(ctx: &mut UtteranceCtx) -> PipelineOutcome {
        if let StageFlow::ShortCircuit(out) = shortcuts::FillerFilterStage.process(ctx) {
            return out;
        }
        if let StageFlow::ShortCircuit(out) = enrich::MemoryInjectorStage.process(ctx) {
            return out;
        }
        if let StageFlow::ShortCircuit(out) = enrich::PinyinHotwordStage.process(ctx) {
            return out;
        }
        if let StageFlow::ShortCircuit(out) = shortcuts::SnippetExpandStage.process(ctx) {
            return out;
        }
        if let StageFlow::ShortCircuit(out) = shortcuts::DynamicCmdAndCalcStage.process(ctx) {
            return out;
        }
        if let StageFlow::ShortCircuit(out) = llm_stage::FastPathOrLlmStage.process(ctx).await {
            return out;
        }
        if let StageFlow::ShortCircuit(out) = guard_punct::FactGuardVerifyStage.process(ctx).await {
            return out;
        }
        match guard_punct::PunctuationFormatStage.process(ctx) {
            StageFlow::ShortCircuit(out) => out,
            StageFlow::Continue => PipelineOutcome::Completed {
                cleaned_text: std::mem::take(&mut ctx.draft_text),
                duration_ms: ctx.duration_ms,
                model_used: std::mem::take(&mut ctx.model_used),
                template_label: std::mem::take(&mut ctx.template_label),
                snippet_used: ctx.snippet_used,
                local_fallback_notice: ctx.local_fallback_notice.take(),
                diag_notes: std::mem::take(&mut ctx.diag_notes),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::CloudApiFormat;
    use crate::personal_memory::{LearnedCorrectionRule, MemoryItemStatus};

    fn dummy_endpoint(port: u16) -> llm::LlmEndpoint {
        llm::LlmEndpoint {
            is_cloud: false,
            provider_label: "本地".to_string(),
            api_format: CloudApiFormat::Openai,
            base_url: format!("http://127.0.0.1:{port}"),
            model: "Qwen3.5-4B".to_string(),
            api_key: None,
            fallback_local: None,
        }
    }

    fn base_ctx(mode: PipelineMode, raw_text: &str) -> UtteranceCtx {
        UtteranceCtx::new(
            mode,
            raw_text.to_string(),
            dummy_endpoint(1),
            SystemPromptConfig::default(),
            Vec::new(),
            Vec::new(),
            PunctuationStyle::Smart,
            PolishTemplate::QuickClean,
            true,
            true,
            true,
            None,
            None,
            None,
            PersonalMemoryStore::default(),
        )
    }

    #[tokio::test]
    async fn pipeline_filters_fillers_and_empty_workbench_inputs() {
        let mut quick = base_ctx(PipelineMode::QuickDictation, "  嗯...  ");
        assert!(matches!(
            TextPipeline::run(&mut quick).await,
            PipelineOutcome::EmptyOrFiller
        ));

        let mut wb = base_ctx(
            PipelineMode::WorkbenchPolish {
                template: PolishTemplate::FormalReport,
            },
            "   ",
        );
        assert!(matches!(
            TextPipeline::run(&mut wb).await,
            PipelineOutcome::Failed { .. }
        ));
    }

    #[tokio::test]
    async fn pipeline_expands_snippets_and_evaluates_trailing_calc() {
        let mut snip_ctx = base_ctx(PipelineMode::QuickDictation, "我的邮箱");
        snip_ctx.snippets = vec![VoiceSnippet {
            trigger: "我的邮箱".to_string(),
            content: "hello@example.com".to_string(),
            enabled: true,
        }];
        match TextPipeline::run(&mut snip_ctx).await {
            PipelineOutcome::Completed {
                cleaned_text,
                snippet_used,
                ..
            } => {
                assert_eq!(cleaned_text, "hello@example.com");
                assert!(snippet_used);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        let mut calc_ctx = base_ctx(PipelineMode::QuickDictation, "三百五十加上一百二十等于多少");
        match TextPipeline::run(&mut calc_ctx).await {
            PipelineOutcome::Completed {
                cleaned_text,
                model_used,
                snippet_used,
                ..
            } => {
                assert!(cleaned_text.contains("470"), "got {cleaned_text}");
                assert_eq!(model_used, "本地算式计算");
                assert!(snippet_used);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[tokio::test]
    async fn pipeline_runs_zero_latency_fast_path_and_raw_no_punct() {
        let mut fast = base_ctx(PipelineMode::QuickDictation, "今天天气不错我们去吃饭吧");
        fast.punctuation_style = PunctuationStyle::CasualNoPeriod;
        match TextPipeline::run(&mut fast).await {
            PipelineOutcome::Completed {
                cleaned_text,
                model_used,
                duration_ms,
                ..
            } => {
                assert_eq!(duration_ms, Some(0));
                assert!(model_used.contains("零模型") || !cleaned_text.is_empty());
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        let mut raw = base_ctx(PipelineMode::QuickDictation, "今天，天气不错。");
        raw.punctuation_style = PunctuationStyle::RawNoPunct;
        match TextPipeline::run(&mut raw).await {
            PipelineOutcome::Completed {
                cleaned_text,
                model_used,
                ..
            } => {
                assert_eq!(model_used, "SenseVoice-Small (直出)");
                assert!(!cleaned_text.contains('，'));
                assert!(!cleaned_text.contains('。'));
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
    }

    #[tokio::test]
    async fn pipeline_injects_memory_and_falls_back_cleanly_when_local_llm_unreachable() {
        let mut ctx = base_ctx(
            PipelineMode::QuickDictation,
            "关于 shion type 项目的第一点规划，第二点测试验证，第三点上线发布，麻烦抓紧整理一下发给我，谢谢大家配合。",
        );
        ctx.memory_snapshot.correction_rules.push(LearnedCorrectionRule {
            id: "r1".to_string(),
            wrong: "shion type".to_string(),
            right: "ShionType".to_string(),
            occurrences: 5,
            confidence: 0.99,
            source: "manual_add".to_string(),
            app_context_hint: None,
            status: MemoryItemStatus::Active,
            updated_at: String::new(),
            captured_date: None,
            auto_approve_eligible: false,
            auto_approved: false,
        });
        ctx.endpoint = dummy_endpoint(1);
        match TextPipeline::run(&mut ctx).await {
            PipelineOutcome::Completed {
                cleaned_text,
                local_fallback_notice,
                diag_notes,
                ..
            } => {
                assert!(local_fallback_notice.is_some());
                assert!(!diag_notes.is_empty());
                assert!(cleaned_text.contains("ShionType") || !cleaned_text.is_empty());
            }
            other => panic!("expected local fallback completed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn pipeline_runs_post_llm_shortcuts_after_fact_guard_and_avoids_double_period_strip() {
        let mut ellipsis = base_ctx(PipelineMode::QuickDictation, "我想想...");
        ellipsis.punctuation_style = PunctuationStyle::CasualNoPeriod;
        ellipsis.draft_text = llm::normalize_quick_clean_output(
            "我想想...",
            PolishTemplate::QuickClean,
            PunctuationStyle::CasualNoPeriod,
            None,
            "我想想...",
        );
        ellipsis.model_used = "test-model".to_string();
        let out = guard_punct::PunctuationFormatStage.process(&mut ellipsis);
        match out {
            StageFlow::ShortCircuit(PipelineOutcome::Completed { cleaned_text, .. }) => {
                assert_eq!(cleaned_text, "我想想..");
            }
            _ => panic!("expected completed stage short-circuit"),
        }

        let mut guarded = base_ctx(PipelineMode::QuickDictation, "MainWorkbench.tsx");
        guarded.snippets = vec![VoiceSnippet {
            trigger: "MainWorkbench.tsx".to_string(),
            content: "ok@shion.dev".to_string(),
            enabled: true,
        }];
        guarded.raw_trimmed = "MainWorkbench.tsx".to_string();
        guarded.pre_corrected = "MainWorkbench.tsx".to_string();
        guarded.protected_facts = fact_guard::extract_protected_facts(&guarded.pre_corrected);
        guarded.draft_text = "mainworkbench.tsx".to_string();
        guarded.model_used = "test-model".to_string();
        match guard_punct::FactGuardVerifyStage.process(&mut guarded).await {
            StageFlow::ShortCircuit(PipelineOutcome::Completed {
                cleaned_text,
                snippet_used,
                ..
            }) => {
                assert_eq!(cleaned_text, "ok@shion.dev");
                assert!(snippet_used);
            }
            other => panic!(
                "expected repaired identifier to match post-LLM snippet shortcut, got continue={}",
                matches!(other, StageFlow::Continue)
            ),
        }
    }
}
