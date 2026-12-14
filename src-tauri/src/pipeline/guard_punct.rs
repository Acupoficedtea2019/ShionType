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
                let repair_outcome = {
                    let violations = report.format_violations();
                    let repair_fut = llm::request_fact_guard_repair(
                        &ctx.endpoint,
                        &ctx.pre_corrected,
                        &ctx.draft_text,
                        &violations,
                        ctx.effective_template,
                        ctx.punctuation_style,
                        ctx.prev_context.as_deref(),
                    );
                    if let Some(deadline) = ctx.quick_llm_deadline {
                        let rem = deadline.saturating_duration_since(std::time::Instant::now());
                        if rem.is_zero() {
                            Err(())
                        } else {
                            tokio::time::timeout(rem, repair_fut).await.map_err(|_| ())
                        }
                    } else {
                        Ok(repair_fut.await)
                    }
                };

                let mut repaired_accepted = false;
                match repair_outcome {
                    Ok(Ok((rep_text, rep_ms))) => {
                        ctx.duration_ms =
                            Some(ctx.duration_ms.unwrap_or(0).saturating_add(rep_ms));
                        let normalized_rep = fact_guard::try_deterministic_identifier_repair(
                            &ctx.protected_facts,
                            &rep_text,
                        );
                        if fact_guard::verify_output(&ctx.protected_facts, &normalized_rep).is_ok()
                        {
                            ctx.draft_text = normalized_rep;
                            repaired_accepted = true;
                        }
                    }
                    Ok(Err(_)) => {}
                    Err(()) => {
                        if !ctx.endpoint.is_cloud {
                            super::llm_stage::activate_local_fallback(
                                ctx,
                                "本地模型响应超时 (8s)，已直接输出识别结果".to_string(),
                                Some("[dictation] 4_llm_fallback outer_timeout=8s"),
                            );
                            return StageFlow::Continue;
                        }
                        return StageFlow::ShortCircuit(PipelineOutcome::Failed {
                            error: "云端模型响应超时 (15s)".to_string(),
                            model_attempted: ctx.endpoint.model.clone(),
                            template_label: llm::punctuation_style_label(ctx.punctuation_style)
                                .to_string(),
                            diag_notes: std::mem::take(&mut ctx.diag_notes),
                        });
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

        if ctx.mode == PipelineMode::QuickDictation
            && !ctx.is_local_fallback
            && !ctx.bypass_fact_guard
        {
            let verified = ctx.draft_text.clone();
            let dur = ctx.duration_ms.unwrap_or(0);
            let model = ctx.model_used.clone();
            if let Some(short) =
                super::llm_stage::check_post_llm_quick_shortcuts(ctx, &verified, dur, &model)
            {
                return StageFlow::ShortCircuit(short);
            }
        }

        StageFlow::Continue
    }
}

/// Stage 8: Final punctuation formatting and metadata completion.
pub struct PunctuationFormatStage;

impl TextStage for PunctuationFormatStage {
    fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        if ctx.is_local_fallback {
            ctx.draft_text = match ctx.punctuation_style {
                PunctuationStyle::RawNoPunct => llm::strip_all_punctuation(&ctx.draft_text),
                PunctuationStyle::CasualNoPeriod => llm::strip_trailing_period(&ctx.draft_text),
                PunctuationStyle::Smart | PunctuationStyle::CleanOnly => {
                    std::mem::take(&mut ctx.draft_text)
                }
            };
        } else if ctx.effective_template == PolishTemplate::QuickClean
            && ctx.punctuation_style == PunctuationStyle::RawNoPunct
        {
            ctx.draft_text = llm::strip_all_punctuation(&ctx.draft_text);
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
