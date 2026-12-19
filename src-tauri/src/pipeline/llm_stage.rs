use super::{PipelineMode, PipelineOutcome, StageFlow, UtteranceCtx};
use crate::domain::{PolishTemplate, PunctuationStyle};
use crate::{extensions, llm};
use std::time::Duration;

fn is_local_llm_unconfigured(endpoint: &crate::llm::LlmEndpoint) -> bool {
    if endpoint.is_cloud {
        return false;
    }
    let model = endpoint.model.trim();
    if model.starts_with("ai-hub-models/") {
        return false;
    }
    model.is_empty()
}

pub(super) fn activate_asr_only_passthrough(ctx: &mut UtteranceCtx) {
    ctx.diag_notes
        .push("[dictation] asr_only_passthrough (local LLM unconfigured)".to_string());
    ctx.is_local_fallback = true;
    ctx.bypass_fact_guard = true;
    ctx.draft_text = crate::domain::deterministic_clean_dictation(&ctx.pre_corrected);
    ctx.duration_ms = Some(0);
    ctx.model_used = "离线语音直出 (Paraformer)".to_string();
    ctx.template_label = "语音整理（直出）".to_string();
    ctx.local_fallback_notice = None;
}

pub(super) fn activate_local_fallback(ctx: &mut UtteranceCtx, reason: String, diag: Option<&str>) {
    if let Some(d) = diag {
        ctx.diag_notes.push(d.to_string());
    } else {
        ctx.diag_notes.push(format!("[dictation] fallback: {reason}"));
    }
    ctx.is_local_fallback = true;
    ctx.bypass_fact_guard = true;
    ctx.draft_text = ctx.pre_corrected.clone();
    ctx.duration_ms = Some(0);
    ctx.model_used = "ASR 直出（本地整理跳过）".to_string();
    ctx.template_label = "语音整理（直出）".to_string();
    ctx.local_fallback_notice = Some(crate::domain::summarize_user_error(&reason));
}

pub(super) fn check_post_llm_quick_shortcuts(
    ctx: &mut UtteranceCtx,
    cleaned_text: &str,
    duration_ms: u64,
    model_used: &str,
) -> Option<PipelineOutcome> {
    if let Some(expanded) = llm::apply_voice_snippets(cleaned_text, &ctx.snippets) {
        let rendered =
            extensions::expand_dynamic_variables(&expanded, ctx.weather_snapshot.as_ref());
        return Some(PipelineOutcome::Completed {
            cleaned_text: rendered,
            duration_ms: Some(duration_ms),
            model_used: model_used.to_string(),
            template_label: "口令展开".to_string(),
            snippet_used: true,
            local_fallback_notice: None,
            diag_notes: std::mem::take(&mut ctx.diag_notes),
        });
    }
    if let Some((dyn_text, dyn_label)) = extensions::try_builtin_dynamic_command(
        cleaned_text,
        ctx.weather_enabled,
        ctx.weather_snapshot.as_ref(),
    ) {
        return Some(PipelineOutcome::Completed {
            cleaned_text: dyn_text,
            duration_ms: Some(duration_ms),
            model_used: model_used.to_string(),
            template_label: dyn_label.to_string(),
            snippet_used: true,
            local_fallback_notice: None,
            diag_notes: std::mem::take(&mut ctx.diag_notes),
        });
    }
    if ctx.smart_calc_enabled {
        if let Some(calc_result) = extensions::try_evaluate_trailing_calc(cleaned_text) {
            return Some(PipelineOutcome::Completed {
                cleaned_text: calc_result,
                duration_ms: Some(duration_ms),
                model_used: "本地算式计算".to_string(),
                template_label: "算式补全".to_string(),
                snippet_used: true,
                local_fallback_notice: None,
                diag_notes: std::mem::take(&mut ctx.diag_notes),
            });
        }
    }
    None
}

/// Stage 6: Execute zero-latency fast path, voice transform command, or LLM polish request.
pub struct FastPathOrLlmStage;

impl FastPathOrLlmStage {
    pub async fn process(&self, ctx: &mut UtteranceCtx) -> StageFlow {
        if ctx.mode == PipelineMode::QuickDictation && ctx.voice_transform_cmd.is_none() {
            if ctx.punctuation_style == PunctuationStyle::RawNoPunct
                && ctx.effective_template == PolishTemplate::QuickClean
            {
                ctx.draft_text = ctx.pre_corrected.clone();
                ctx.bypass_fact_guard = true;
                ctx.duration_ms = Some(0);
                ctx.model_used = "SenseVoice-Small (直出)".to_string();
                ctx.template_label =
                    llm::punctuation_style_label(PunctuationStyle::RawNoPunct).to_string();
                return StageFlow::Continue;
            }

            let prompt_active = !ctx.system_prompts.quick_clean.trim().is_empty();
            if !prompt_active && ctx.effective_template == PolishTemplate::QuickClean {
                if let Some(fast_cleaned) = llm::try_fast_path_quick_clean_with_context(
                    &ctx.pre_corrected,
                    ctx.punctuation_style,
                    ctx.prev_context.as_deref(),
                    ctx.app_context.as_deref(),
                ) {
                    return StageFlow::ShortCircuit(PipelineOutcome::Completed {
                        cleaned_text: fast_cleaned,
                        duration_ms: Some(0),
                        model_used: "极速零模型直出 (<1ms)".to_string(),
                        template_label: "零延迟快路径".to_string(),
                        snippet_used: false,
                        local_fallback_notice: None,
                        diag_notes: std::mem::take(&mut ctx.diag_notes),
                    });
                }
            }
        }

        if let Some(transform_cmd) = ctx.voice_transform_cmd.clone() {
            if is_local_llm_unconfigured(&ctx.endpoint) {
                activate_asr_only_passthrough(ctx);
                return StageFlow::Continue;
            }
            if !ctx.endpoint.is_cloud
                && !llm::is_local_server_healthy_cached(15_000)
                && !llm::is_local_server_ready_fast(
                    &ctx.endpoint.base_url,
                    Duration::from_millis(1200),
                )
                .await
            {
                activate_local_fallback(
                    ctx,
                    "本地大模型服务未就绪或繁忙，已直出语音识别结果（可在「模型引擎」查看或启动本地服务）"
                        .to_string(),
                    Some("[dictation] 4_llm_not_ready_fast_fallback (transform)"),
                );
                return StageFlow::Continue;
            }

            let outer_secs = llm::compute_quick_polish_timeout_secs(
                ctx.endpoint.is_cloud,
                ctx.pre_corrected.chars().count(),
            );
            match tokio::time::timeout(
                Duration::from_secs(outer_secs),
                llm::apply_voice_transform_via_endpoint(
                    &ctx.endpoint,
                    &transform_cmd,
                    &ctx.hotwords,
                    ctx.app_context.as_deref(),
                ),
            )
            .await
            {
                Ok(Ok(res)) => {
                    return StageFlow::ShortCircuit(PipelineOutcome::Completed {
                        cleaned_text: res.cleaned_text,
                        duration_ms: Some(res.duration_ms),
                        model_used: res.model,
                        template_label: transform_cmd.label,
                        snippet_used: true,
                        local_fallback_notice: None,
                        diag_notes: std::mem::take(&mut ctx.diag_notes),
                    });
                }
                Ok(Err(err)) => {
                    if !ctx.endpoint.is_cloud {
                        activate_local_fallback(
                            ctx,
                            format!("本地模型整理超时或不可用，已直接输出识别结果：{err}"),
                            Some(&format!("[dictation] 4_llm_fallback (transform) err={err}")),
                        );
                        return StageFlow::Continue;
                    }
                    return StageFlow::ShortCircuit(PipelineOutcome::Failed {
                        error: err,
                        model_attempted: ctx.endpoint.model.clone(),
                        template_label: llm::punctuation_style_label(ctx.punctuation_style)
                            .to_string(),
                        diag_notes: std::mem::take(&mut ctx.diag_notes),
                    });
                }
                Err(_) => {
                    if !ctx.endpoint.is_cloud {
                        activate_local_fallback(
                            ctx,
                            format!("本地模型响应超时 ({outer_secs}s)，已直接输出识别结果"),
                            Some(&format!(
                                "[dictation] 4_llm_fallback (transform) outer_timeout={outer_secs}s"
                            )),
                        );
                        return StageFlow::Continue;
                    }
                    return StageFlow::ShortCircuit(PipelineOutcome::Failed {
                        error: format!("云端模型响应超时 ({outer_secs}s)"),
                        model_attempted: ctx.endpoint.model.clone(),
                        template_label: llm::punctuation_style_label(ctx.punctuation_style)
                            .to_string(),
                        diag_notes: std::mem::take(&mut ctx.diag_notes),
                    });
                }
            }
        }

        if ctx.mode == PipelineMode::QuickDictation && is_local_llm_unconfigured(&ctx.endpoint) {
            activate_asr_only_passthrough(ctx);
            return StageFlow::Continue;
        }

        if ctx.mode == PipelineMode::QuickDictation
            && !ctx.endpoint.is_cloud
            && !llm::is_local_server_healthy_cached(15_000)
            && !llm::is_local_server_ready_fast(&ctx.endpoint.base_url, Duration::from_millis(1200))
                .await
        {
            activate_local_fallback(
                ctx,
                "本地大模型服务未就绪或繁忙，已直出语音识别结果（可在「模型引擎」查看或启动本地服务）"
                    .to_string(),
                Some("[dictation] 4_llm_not_ready_fast_fallback"),
            );
            return StageFlow::Continue;
        }

        let facts_block = ctx.protected_facts.render_prompt_block();
        let facts_opt = (!facts_block.is_empty()).then_some(facts_block.as_str());
        let pre_corrected = ctx.pre_corrected.clone();
        let hotwords = ctx.hotwords.clone();
        let endpoint = ctx.endpoint.clone();
        let effective_template = ctx.effective_template;
        let style = ctx.punctuation_style;
        let prev_ctx = ctx.prev_context.clone();
        let app_ctx = ctx.app_context.clone();
        let mem_hint = ctx.memory_prompt_hint.clone();
        let prompts = ctx.system_prompts.clone();

        let draft_res = if ctx.mode == PipelineMode::QuickDictation {
            let outer_secs =
                llm::compute_quick_polish_timeout_secs(endpoint.is_cloud, pre_corrected.chars().count());
            let deadline = std::time::Instant::now() + Duration::from_secs(outer_secs);
            ctx.quick_llm_deadline = Some(deadline);
            match tokio::time::timeout_at(
                tokio::time::Instant::from_std(deadline),
                llm::request_polish_draft(
                    &endpoint,
                    effective_template,
                    style,
                    &hotwords,
                    prev_ctx.as_deref(),
                    app_ctx.as_deref(),
                    mem_hint.as_deref(),
                    facts_opt,
                    &pre_corrected,
                    &prompts,
                ),
            )
            .await
            {
                Ok(inner) => inner,
                Err(_) => {
                    if !endpoint.is_cloud {
                        activate_local_fallback(
                            ctx,
                            format!("本地模型响应超时 ({outer_secs}s)，已直接输出识别结果"),
                            Some(&format!(
                                "[dictation] 4_llm_fallback outer_timeout={outer_secs}s"
                            )),
                        );
                        return StageFlow::Continue;
                    }
                    return StageFlow::ShortCircuit(PipelineOutcome::Failed {
                        error: format!("云端模型响应超时 ({outer_secs}s)"),
                        model_attempted: ctx.endpoint.model.clone(),
                        template_label: llm::punctuation_style_label(ctx.punctuation_style)
                            .to_string(),
                        diag_notes: std::mem::take(&mut ctx.diag_notes),
                    });
                }
            }
        } else {
            llm::request_polish_draft(
                &endpoint,
                effective_template,
                style,
                &hotwords,
                prev_ctx.as_deref(),
                app_ctx.as_deref(),
                mem_hint.as_deref(),
                facts_opt,
                &pre_corrected,
                &prompts,
            )
            .await
        };

        match draft_res {
            Ok(res) => {
                ctx.draft_text = res.cleaned_text;
                ctx.duration_ms = Some(res.duration_ms);
                ctx.model_used = res.model;
                StageFlow::Continue
            }
            Err(err) => {
                if ctx.mode == PipelineMode::QuickDictation && !ctx.endpoint.is_cloud {
                    activate_local_fallback(
                        ctx,
                        format!("本地模型整理超时或不可用，已直接输出识别结果：{err}"),
                        Some(&format!("[dictation] 4_llm_fallback err={err}")),
                    );
                    StageFlow::Continue
                } else {
                    let tpl_label = match ctx.mode {
                        PipelineMode::QuickDictation => {
                            llm::punctuation_style_label(ctx.punctuation_style).to_string()
                        }
                        PipelineMode::WorkbenchPolish { template } => {
                            llm::template_label(template).to_string()
                        }
                    };
                    StageFlow::ShortCircuit(PipelineOutcome::Failed {
                        error: err,
                        model_attempted: ctx.endpoint.model.clone(),
                        template_label: tpl_label,
                        diag_notes: std::mem::take(&mut ctx.diag_notes),
                    })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{CloudApiFormat, SystemPromptConfig};
    use crate::personal_memory::PersonalMemoryStore;
    use crate::pipeline::TextPipeline;
    use std::time::Instant;

    #[tokio::test]
    async fn asr_only_passthrough_skips_probe_with_no_error_notice() {
        let endpoint = llm::LlmEndpoint {
            is_cloud: false,
            provider_label: "本地引擎".to_string(),
            api_format: CloudApiFormat::Openai,
            base_url: "http://127.0.0.1:1".to_string(),
            model: String::new(),
            api_key: None,
            fallback_local: None,
        };
        let mut ctx = UtteranceCtx::new(
            PipelineMode::QuickDictation,
            "呃我们明天上午九点开会讨论一下项目进度然后对齐上线时间".to_string(),
            endpoint,
            SystemPromptConfig::default(),
            Vec::new(),
            Vec::new(),
            PunctuationStyle::Smart,
            PolishTemplate::QuickClean,
            true,
            true,
            false,
            None,
            None,
            None,
            PersonalMemoryStore::default(),
        );
        let started = Instant::now();
        match TextPipeline::run(&mut ctx).await {
            PipelineOutcome::Completed {
                cleaned_text,
                duration_ms,
                model_used,
                local_fallback_notice,
                ..
            } => {
                assert!(started.elapsed() < Duration::from_millis(300));
                assert_eq!(duration_ms, Some(0));
                assert_eq!(model_used, "离线语音直出 (Paraformer)");
                assert!(local_fallback_notice.is_none());
                assert!(!cleaned_text.is_empty());
            }
            other => panic!("expected Completed passthrough, got {other:?}"),
        }

        let qnn_ep = llm::LlmEndpoint {
            is_cloud: false,
            provider_label: "本地引擎".to_string(),
            api_format: CloudApiFormat::Openai,
            base_url: "http://127.0.0.1:18181".to_string(),
            model: "ai-hub-models/Qwen3-4B-Instruct-2507".to_string(),
            api_key: None,
            fallback_local: None,
        };
        assert!(!is_local_llm_unconfigured(&qnn_ep));
    }
}
