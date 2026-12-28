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

fn is_pure_code_endpoint(endpoint: &crate::llm::LlmEndpoint) -> bool {
    !endpoint.is_cloud && endpoint.provider_label == llm::PURE_CODE_PROVIDER_LABEL
}

pub(super) fn activate_asr_only_passthrough(ctx: &mut UtteranceCtx) {
    let pure_code = is_pure_code_endpoint(&ctx.endpoint);
    if pure_code {
        ctx.diag_notes
            .push("[dictation] pure_code_engine (<1ms 16-scenario HL)".to_string());
    } else {
        ctx.diag_notes
            .push("[dictation] asr_only_passthrough (local LLM unconfigured)".to_string());
    }
    ctx.is_local_fallback = true;
    ctx.bypass_fact_guard = true;
    let sanitized = crate::domain::sanitize_asr_raw_output(&ctx.pre_corrected);
    ctx.draft_text = if sanitized.is_empty() {
        String::new()
    } else {
        let mut input = crate::correction::CorrectionInput::for_dictation(
            &sanitized,
            true,
            ctx.app_context.as_deref(),
            &ctx.hotwords,
            Some(&ctx.memory_snapshot),
        );
        input.punctuation_style = ctx.punctuation_style;
        let outcome = crate::correction::CorrectionEngine::run(&input);
        ctx.diag_notes.push(format!(
            "[correction] {} elapsed_us={} edits={} deferred={} revoked={}",
            if pure_code { "pure_code" } else { "asr_only" },
            outcome.elapsed_us,
            outcome.edits.len(),
            outcome.deferred,
            outcome.fact_guard_revoked
        ));
        outcome.text
    };
    ctx.duration_ms = Some(0);
    if pure_code {
        ctx.model_used = "内置纯代码纠偏引擎 (<1ms)".to_string();
        ctx.template_label = "纯代码 16 场景纠偏".to_string();
    } else {
        ctx.model_used = "离线语音直出 (Paraformer)".to_string();
        ctx.template_label = "语音整理（直出）".to_string();
    }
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
    let sanitized = crate::domain::sanitize_asr_raw_output(&ctx.pre_corrected);
    ctx.draft_text = if sanitized.is_empty() {
        ctx.pre_corrected.clone()
    } else {
        let mut input = crate::correction::CorrectionInput::for_dictation(
            &sanitized,
            true,
            ctx.app_context.as_deref(),
            &ctx.hotwords,
            Some(&ctx.memory_snapshot),
        );
        input.punctuation_style = ctx.punctuation_style;
        let outcome = crate::correction::CorrectionEngine::run(&input);
        ctx.diag_notes.push(format!(
            "[correction] fallback elapsed_us={} edits={} deferred={} revoked={}",
            outcome.elapsed_us,
            outcome.edits.len(),
            outcome.deferred,
            outcome.fact_guard_revoked
        ));
        if outcome.text.trim().is_empty() {
            ctx.pre_corrected.clone()
        } else {
            outcome.text
        }
    };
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
        if ctx.mode == PipelineMode::QuickDictation {
            if ctx.voice_transform_cmd.is_none()
                && ctx.punctuation_style == PunctuationStyle::RawNoPunct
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

            if is_pure_code_endpoint(&ctx.endpoint) {
                activate_asr_only_passthrough(ctx);
                let draft = ctx.draft_text.clone();
                let model = ctx.model_used.clone();
                if let Some(short) = check_post_llm_quick_shortcuts(ctx, &draft, 0, &model) {
                    return StageFlow::ShortCircuit(short);
                }
                return StageFlow::Continue;
            }

            if ctx.voice_transform_cmd.is_none() {
                let prompt_active = !ctx.system_prompts.quick_clean.trim().is_empty();
                if !prompt_active && ctx.effective_template == PolishTemplate::QuickClean {
                    if is_local_llm_unconfigured(&ctx.endpoint) {
                        activate_asr_only_passthrough(ctx);
                        return StageFlow::Continue;
                    }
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

        if let PipelineMode::WorkbenchPolish { template } = ctx.mode {
            if is_pure_code_endpoint(&ctx.endpoint) || is_local_llm_unconfigured(&ctx.endpoint) {
                if template == PolishTemplate::QuickClean {
                    activate_asr_only_passthrough(ctx);
                    return StageFlow::Continue;
                }
                return StageFlow::ShortCircuit(PipelineOutcome::Failed {
                    error: "当前处于「内置纯代码极速引擎」模式；长文改写或纪要整理请先在「模型引擎」切换为本地大模型或云端 API。"
                        .to_string(),
                    model_attempted: ctx.endpoint.provider_label.clone(),
                    template_label: llm::template_label(template).to_string(),
                    diag_notes: std::mem::take(&mut ctx.diag_notes),
                });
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

    #[tokio::test]
    async fn pure_code_mode_runs_16_scenario_engine_even_with_personal_memory_and_custom_prompt() {
        use crate::domain::{AppConfig, EngineSource};
        use crate::personal_memory::{LearnedCorrectionRule, MemoryItemStatus};

        let mut cfg = AppConfig::default();
        cfg.engine_source = EngineSource::PureCode;
        cfg.llm_base_url = "http://127.0.0.1:1".to_string();
        cfg.llm_model = "Qwen3.5-4B".to_string();
        let endpoint = llm::resolve_active_endpoint(&cfg);
        assert!(!endpoint.is_cloud);
        assert_eq!(endpoint.provider_label, llm::PURE_CODE_PROVIDER_LABEL);
        assert!(endpoint.model.is_empty());

        let mut memory = PersonalMemoryStore::default();
        memory.correction_rules.push(LearnedCorrectionRule {
            id: "r1".to_string(),
            wrong: "西欧太普".to_string(),
            right: "ShionType".to_string(),
            occurrences: 4,
            confidence: 0.99,
            source: "manual_add".to_string(),
            app_context_hint: None,
            status: MemoryItemStatus::Active,
            updated_at: String::new(),
            captured_date: None,
            auto_approve_eligible: false,
            auto_approved: false,
        });

        let mut prompts = SystemPromptConfig::default();
        prompts.quick_clean = "custom prompt should not bypass pure_code".to_string();

        let mut ctx = UtteranceCtx::new(
            PipelineMode::QuickDictation,
            "呃我们明天不对后天上午九点一起测试西欧太普".to_string(),
            endpoint,
            prompts,
            vec!["ShionType".to_string()],
            Vec::new(),
            PunctuationStyle::Smart,
            PolishTemplate::QuickClean,
            true,
            true,
            false,
            None,
            None,
            None,
            memory,
        );

        let started = Instant::now();
        match TextPipeline::run(&mut ctx).await {
            PipelineOutcome::Completed {
                cleaned_text,
                duration_ms,
                model_used,
                template_label,
                local_fallback_notice,
                ..
            } => {
                assert!(started.elapsed() < Duration::from_millis(50));
                assert_eq!(duration_ms, Some(0));
                assert_eq!(model_used, "内置纯代码纠偏引擎 (<1ms)");
                assert_eq!(template_label, "纯代码 16 场景纠偏");
                assert!(local_fallback_notice.is_none());
                assert!(cleaned_text.contains("后天"), "got {cleaned_text}");
                assert!(cleaned_text.contains("ShionType"), "got {cleaned_text}");
            }
            other => panic!("expected Completed pure_code outcome, got {other:?}"),
        }
    }

    #[test]
    fn engine_source_pure_code_serde_roundtrip() {
        use crate::domain::EngineSource;

        let encoded = serde_json::to_string(&EngineSource::PureCode).unwrap();
        assert_eq!(encoded, "\"pure_code\"");
        let decoded: EngineSource = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, EngineSource::PureCode);
        assert_eq!(EngineSource::default(), EngineSource::Local);
        let legacy: EngineSource = serde_json::from_str("\"local\"").unwrap();
        assert_eq!(legacy, EngineSource::Local);
    }
}
