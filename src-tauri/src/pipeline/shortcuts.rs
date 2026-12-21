use super::{PipelineMode, PipelineOutcome, StageFlow, TextStage, UtteranceCtx};
use crate::extensions;
use crate::llm;

/// Stage 1: Trim input and short-circuit pure fillers in quick dictation mode.
pub struct FillerFilterStage;

impl TextStage for FillerFilterStage {
    fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        ctx.raw_trimmed = ctx.raw_text.trim().to_string();
        match ctx.mode {
            PipelineMode::QuickDictation => {
                if ctx.raw_trimmed.is_empty() || llm::is_pure_filler(&ctx.raw_trimmed) {
                    return StageFlow::ShortCircuit(PipelineOutcome::EmptyOrFiller);
                }
            }
            PipelineMode::WorkbenchPolish { template } => {
                if ctx.raw_trimmed.is_empty() {
                    return StageFlow::ShortCircuit(PipelineOutcome::Failed {
                        error: "待整理文本为空".to_string(),
                        model_attempted: ctx.endpoint.model.clone(),
                        template_label: llm::template_label(template).to_string(),
                        diag_notes: std::mem::take(&mut ctx.diag_notes),
                    });
                }
            }
        }
        StageFlow::Continue
    }
}

/// Stage 4: Match user-defined voice snippets and expand dynamic date/time/weather variables.
pub struct SnippetExpandStage;

impl TextStage for SnippetExpandStage {
    fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        if ctx.mode != PipelineMode::QuickDictation {
            return StageFlow::Continue;
        }
        if let Some(expanded) = llm::apply_voice_snippets(&ctx.raw_trimmed, &ctx.snippets)
            .or_else(|| llm::apply_voice_snippets(&ctx.pre_corrected, &ctx.snippets))
        {
            let rendered =
                extensions::expand_dynamic_variables(&expanded, ctx.weather_snapshot.as_ref());
            return StageFlow::ShortCircuit(PipelineOutcome::Completed {
                cleaned_text: rendered,
                duration_ms: Some(0),
                model_used: "常用语口令".to_string(),
                template_label: "口令展开".to_string(),
                snippet_used: true,
                local_fallback_notice: None,
                diag_notes: std::mem::take(&mut ctx.diag_notes),
            });
        }
        StageFlow::Continue
    }
}

/// Stage 5: Execute built-in dynamic commands, inline calculators, or detect voice transform intents.
pub struct DynamicCmdAndCalcStage;

impl TextStage for DynamicCmdAndCalcStage {
    fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        if ctx.mode != PipelineMode::QuickDictation {
            return StageFlow::Continue;
        }
        if let Some((dyn_text, dyn_label)) = extensions::try_builtin_dynamic_command(
            &ctx.raw_trimmed,
            ctx.weather_enabled,
            ctx.weather_snapshot.as_ref(),
        )
        .or_else(|| {
            extensions::try_builtin_dynamic_command(
                &ctx.pre_corrected,
                ctx.weather_enabled,
                ctx.weather_snapshot.as_ref(),
            )
        }) {
            return StageFlow::ShortCircuit(PipelineOutcome::Completed {
                cleaned_text: dyn_text,
                duration_ms: Some(0),
                model_used: "内置动态指令".to_string(),
                template_label: dyn_label.to_string(),
                snippet_used: true,
                local_fallback_notice: None,
                diag_notes: std::mem::take(&mut ctx.diag_notes),
            });
        }

        if ctx.smart_calc_enabled {
            if let Some(calc_result) = extensions::try_evaluate_trailing_calc(&ctx.raw_trimmed)
                .or_else(|| extensions::try_evaluate_trailing_calc(&ctx.pre_corrected))
            {
                return StageFlow::ShortCircuit(PipelineOutcome::Completed {
                    cleaned_text: calc_result,
                    duration_ms: Some(0),
                    model_used: "本地算式计算".to_string(),
                    template_label: "算式补全".to_string(),
                    snippet_used: true,
                    local_fallback_notice: None,
                    diag_notes: std::mem::take(&mut ctx.diag_notes),
                });
            }
        }

        if ctx.smart_voice_commands_enabled {
            ctx.voice_transform_cmd =
                extensions::try_parse_voice_transform_command(&ctx.pre_corrected)
                    .or_else(|| extensions::try_parse_voice_transform_command(&ctx.raw_trimmed));
        }

        if ctx.voice_transform_cmd.is_none() && ctx.bidirectional_translate_enabled {
            let pair = ctx.bidirectional_translate_pair;
            ctx.voice_transform_cmd = Some(extensions::VoiceTransformCommand {
                kind: extensions::VoiceTransformKind::Bidirectional { pair },
                payload: ctx.pre_corrected.clone(),
                label: pair.label_zh().to_string(),
            });
        }
        StageFlow::Continue
    }
}
