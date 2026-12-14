use super::{PipelineMode, PipelineOutcome, StageFlow, TextStage, UtteranceCtx};
use crate::domain::{PolishTemplate, PunctuationStyle};
use crate::{fact_guard, llm};

/// Stage 7: Deterministic identifier repair, fact verification, single repair pass, and safe fallback.
pub struct FactGuardVerifyStage;

impl FactGuardVerifyStage {
    pub async fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        if ctx.bypass_fact_guard {
            return StageFlow::Continue;
        }

        ctx.draft_text = fact_guard::try_deterministic_identifier_repair(
            &ctx.protected_facts,
            &ctx.draft_text,
        );

        if !ctx.protected_facts.is_empty() {
            let report = fact_guard::verify_output(&ctx.protected_facts, &ctx.draft_text);
            if !report.is_ok() {
                let mut repaired_accepted = false;
                if let Ok((rep_text, rep_ms)) = llm::request_fact_guard_repair(
                    &ctx.endpoint,
                    &ctx.pre_corrected,
                    &ctx.draft_text,
                    &report.format_violations(),
                    ctx.effective_template,
                    ctx.punctuation_style,
                    ctx.prev_context.as_deref(),
                )
                .await
                {
                    ctx.duration_ms = Some(ctx.duration_ms.unwrap_or(0).saturating_add(rep_ms));
                    let normalized_rep = fact_guard::try_deterministic_identifier_repair(
                        &ctx.protected_facts,
                        &rep_text,
                    );
                    if fact_guard::verify_output(&ctx.protected_facts, &normalized_rep).is_ok() {
                        ctx.draft_text = normalized_rep;
                        repaired_accepted = true;
                    }
                }

                if !repaired_accepted {
                    ctx.draft_text = fact_guard::safe_fallback(
                        &ctx.pre_corrected,
                        &ctx.protected_facts,
                        ctx.punctuation_style,
                    );
                }
            }
        }

        StageFlow::Continue
    }
}

/// Stage 8: Final punctuation formatting and metadata completion.
pub struct PunctuationFormatStage;

impl TextStage for PunctuationFormatStage {
    fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        if ctx.is_local_fallback || ctx.effective_template == PolishTemplate::QuickClean {
            ctx.draft_text = match ctx.punctuation_style {
                PunctuationStyle::RawNoPunct => llm::strip_all_punctuation(&ctx.draft_text),
                PunctuationStyle::CasualNoPeriod => llm::strip_trailing_period(&ctx.draft_text),
                PunctuationStyle::Smart | PunctuationStyle::CleanOnly => {
                    std::mem::take(&mut ctx.draft_text)
                }
            };
        }

        if ctx.template_label.is_empty() {
            ctx.template_label = match ctx.mode {
                PipelineMode::QuickDictation => {
                    if ctx.effective_template == PolishTemplate::QuickClean {
                        llm::punctuation_style_label(ctx.punctuation_style).to_string()
                    } else {
                        llm::template_label(ctx.effective_template).to_string()
                    }
                }
                PipelineMode::WorkbenchPolish { template } => {
                    llm::template_label(template).to_string()
                }
            };
        }

        StageFlow::ShortCircuit(PipelineOutcome::Completed {
            cleaned_text: std::mem::take(&mut ctx.draft_text),
            duration_ms: ctx.duration_ms,
            model_used: std::mem::take(&mut ctx.model_used),
            template_label: std::mem::take(&mut ctx.template_label),
            snippet_used: ctx.snippet_used,
            local_fallback_notice: ctx.local_fallback_notice.take(),
            diag_notes: std::mem::take(&mut ctx.diag_notes),
        })
    }
}
