use super::{PipelineMode, PipelineOutcome, StageFlow, TextStage, UtteranceCtx};
use crate::domain::{PolishTemplate, PunctuationStyle};
use crate::{fact_guard, llm};

/// Stage 7: Deterministic identifier repair, fact verification, single repair pass, and safe fallback.
pub struct FactGuardVerifyStage;

fn is_critical_fact_violation(v: &str) -> bool {
    v.contains("输出不能为空")
        || v.contains("关键数值")
        || v.contains("关键日期/时间")
        || v.contains("关键标识符")
        || v.contains("口述纠错")
        || v.contains("应替换为新内容")
}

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
                let repair_timeout = std::time::Duration::from_secs(if ctx.endpoint.is_cloud {
                    10
                } else {
                    6
                });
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
                    tokio::time::timeout(repair_timeout, repair_fut).await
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
                    Ok(Err(err)) => {
                        ctx.diag_notes
                            .push(format!("[fact_guard] repair skipped: {err}"));
                    }
                    Err(_) => {
                        ctx.diag_notes.push(format!(
                            "[fact_guard] repair timed out ({}s)",
                            repair_timeout.as_secs()
                        ));
                    }
                }

                if !repaired_accepted {
                    let has_critical = report
                        .violations
                        .iter()
                        .any(|v| is_critical_fact_violation(v));
                    if has_critical {
                        ctx.draft_text = fact_guard::safe_fallback(
                            &ctx.pre_corrected,
                            &ctx.protected_facts,
                            ctx.punctuation_style,
                        );
                    } else {
                        ctx.diag_notes.push(
                            "[fact_guard] preserved pass1 draft (non-critical warnings only)"
                                .to_string(),
                        );
                    }
                }
            }
        }

        if ctx.mode == PipelineMode::QuickDictation && !ctx.is_local_fallback {
            if ctx.draft_text.trim().is_empty() && !ctx.pre_corrected.trim().is_empty() {
                let rescued = fact_guard::safe_fallback(
                    &ctx.pre_corrected,
                    &ctx.protected_facts,
                    ctx.punctuation_style,
                );
                if !rescued.trim().is_empty() {
                    ctx.draft_text = rescued;
                    ctx.diag_notes.push(
                        "[completeness_guard] empty LLM draft restored from deterministic clean text"
                            .to_string(),
                    );
                }
            } else if ctx.effective_template == PolishTemplate::QuickClean
                && ctx.voice_transform_cmd.is_none()
                && ctx.protected_facts.self_corrections.is_empty()
            {
                let source_for_guard = if ctx.protected_facts.effective_text.trim().is_empty() {
                    ctx.pre_corrected.as_str()
                } else {
                    ctx.protected_facts.effective_text.as_str()
                };
                if crate::domain::is_dictation_output_truncated(source_for_guard, &ctx.draft_text) {
                    let rescued = fact_guard::safe_fallback(
                        &ctx.pre_corrected,
                        &ctx.protected_facts,
                        ctx.punctuation_style,
                    );
                    if !rescued.trim().is_empty() {
                        ctx.draft_text = rescued;
                        ctx.diag_notes.push(
                            "[completeness_guard] LLM output severely truncated or dropped tail sentences; restored deterministic clean text"
                                .to_string(),
                        );
                    }
                } else if let Some(reason) = crate::domain::detect_unfaithful_dictation_polish(
                    source_for_guard,
                    &ctx.draft_text,
                    &ctx.hotwords,
                ) {
                    let rescued = fact_guard::safe_fallback(
                        &ctx.pre_corrected,
                        &ctx.protected_facts,
                        ctx.punctuation_style,
                    );
                    if !rescued.trim().is_empty() {
                        ctx.draft_text = rescued;
                        ctx.diag_notes.push(format!(
                            "[faithfulness_guard] rejected unfaithful LLM rewrite ({reason}); restored deterministic clean text"
                        ));
                    }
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
