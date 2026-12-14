use super::{PipelineMode, StageFlow, TextStage, UtteranceCtx};
use crate::{fact_guard, hotwords, llm, personal_memory};

/// Stage 2: Inject personal correction/app-style/project memory and merge extra hotwords.
pub struct MemoryInjectorStage;

impl TextStage for MemoryInjectorStage {
    fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        let mem_ctx = personal_memory::build_dictation_memory_context(
            &ctx.memory_snapshot,
            ctx.app_context.as_deref(),
            &ctx.raw_trimmed,
        );
        for extra_hw in mem_ctx.extra_hotwords {
            if !ctx
                .hotwords
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&extra_hw))
            {
                ctx.hotwords.push(extra_hw);
            }
        }
        ctx.memory_prompt_hint = mem_ctx.memory_prompt_hint;
        ctx.effective_template = match ctx.mode {
            PipelineMode::QuickDictation => ctx.configured_template,
            PipelineMode::WorkbenchPolish { template } => template,
        };
        StageFlow::Continue
    }
}

/// Stage 3: Pre-correct pinyin homophones with context, resolve effective template, and extract ProtectedFacts.
pub struct PinyinHotwordStage;

impl TextStage for PinyinHotwordStage {
    fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        ctx.pre_corrected = match ctx.mode {
            PipelineMode::QuickDictation => hotwords::apply_pinyin_hotwords_with_context(
                &ctx.raw_trimmed,
                &ctx.hotwords,
                ctx.app_context.as_deref(),
            ),
            PipelineMode::WorkbenchPolish { .. } => {
                hotwords::apply_pinyin_hotwords(&ctx.raw_trimmed, &ctx.hotwords)
            }
        };

        let base_template = match ctx.mode {
            PipelineMode::QuickDictation => ctx.configured_template,
            PipelineMode::WorkbenchPolish { template } => template,
        };
        ctx.effective_template = llm::resolve_effective_template(
            base_template,
            &ctx.pre_corrected,
            ctx.app_context.as_deref(),
        );
        ctx.protected_facts = fact_guard::extract_protected_facts(&ctx.pre_corrected);
        StageFlow::Continue
    }
}
