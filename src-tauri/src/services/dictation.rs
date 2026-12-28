use super::bus::{AppEventBus, AppSnapshot};
use super::coordinator::{CoordinatorInput, TranscriptionCoordinator};
use super::voice_operation::{run_cancellable, OnDrop, VoiceOperationToken, VoiceOperations};
use crate::audio::{AudioRecorder, AudioStopResult};
use crate::domain::{
    AppPhase, AsrEngineMode, ConversionLogEntry, DraftSegment, EngineSource, InputMode,
    PolishTemplate, PunctuationStyle, RecordScope, TriggerMode, WorkerFinish,
};
use crate::llm::PolishResult;
use crate::pipeline::live_polish::{
    compose_live_overlay_preview_with_hl, extract_reclean_boundary,
    has_cross_chunk_self_correction, run_live_polish_loop, trailing_chars, LivePolishChunkResult,
    LivePolishState, OnChunkPolished,
};
pub(crate) use crate::pipeline::live_polish::stitch_polished_chunks;
use crate::pipeline::{PipelineMode, PipelineOutcome, TextPipeline, UtteranceCtx};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use super::meeting_svc::MeetingHotkeyIntent;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use crate::platform::HotkeyAction;
use crate::{asr, llm, platform, storage, whisper_server};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const CONTEXT_TTL_SECS: u64 = 45;
const CONTEXT_MAX_CHARS: usize = 60;
const CONTEXT_SKIP_RAW_CHARS: usize = 45;

#[derive(Default)]
struct LiveUtteranceProgress {
    live_draft: String,
    pipelined_segments: Vec<String>,
    live_polished_prefix: String,
    live_polished_seg_count: usize,
    uncommitted_toggle_draft: String,
    toggle_seg_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    toggle_force_drain_tx: Option<tokio::sync::watch::Sender<bool>>,
    typed_in_dialog: String,
    initial_hwnd: isize,
    initial_app_context: Option<String>,
}

impl LiveUtteranceProgress {
    fn recover_hold_text(&self, draft_backup: &str) -> String {
        let joined_segs =
            crate::domain::sanitize_asr_raw_output(&self.pipelined_segments.join(""));
        let draft = crate::domain::sanitize_asr_raw_output(&self.live_draft);
        let backup = crate::domain::sanitize_asr_raw_output(draft_backup);

        let mut best = String::new();
        for cand in [joined_segs, draft, backup] {
            if crate::domain::count_content_units(&cand)
                > crate::domain::count_content_units(&best)
            {
                best = cand;
            }
        }
        best
    }
}

fn is_local_llm_configured(cfg: &crate::domain::AppConfig) -> bool {
    if cfg.llm_model.trim().starts_with("ai-hub-models/") {
        return true;
    }
    let path = cfg.llm_model_path.trim();
    !path.is_empty() && crate::infra::paths::resolve_workspace_or_exe_path(path).is_file()
}

fn resolve_dictation_endpoint(cfg: &crate::domain::AppConfig) -> llm::LlmEndpoint {
    let mut ep = llm::resolve_active_endpoint(cfg);
    if !ep.is_cloud && !is_local_llm_configured(cfg) {
        ep.model.clear();
    }
    ep
}

fn compute_asr_join_timeout_secs(asr_mode: AsrEngineMode, duration_ms: u64) -> u64 {
    let audio_secs = (duration_ms / 1000).max(1);
    match asr_mode {
        AsrEngineMode::SenseVoice => (8 + audio_secs / 2).clamp(10, 30),
        AsrEngineMode::Qwen3Asr17B => (18 + audio_secs).clamp(22, 55),
        AsrEngineMode::Qwen3Asr06B | AsrEngineMode::WhisperTurbo => {
            (15 + (audio_secs * 2) / 3).clamp(18, 45)
        }
    }
}

struct HoldWorkerOutcome {
    worker: WorkerFinish,
    pass2_segments: Vec<String>,
    pass2_from_pipelined: bool,
    pre_polish_handle: Option<tauri::async_runtime::JoinHandle<LivePolishState>>,
}

impl HoldWorkerOutcome {
    fn from_worker(worker: WorkerFinish) -> Self {
        Self {
            worker,
            pass2_segments: Vec::new(),
            pass2_from_pipelined: false,
            pre_polish_handle: None,
        }
    }
}

type ActiveAsrWorker = (
    VoiceOperationToken,
    Arc<Mutex<LiveUtteranceProgress>>,
    std::thread::JoinHandle<HoldWorkerOutcome>,
);

pub struct DictationService {
    recorder: Mutex<Option<(u64, AudioRecorder)>>,
    asr_worker: Mutex<Option<ActiveAsrWorker>>,
    recent_context: Mutex<(String, Option<Instant>, isize)>,
    toggle_session_active: Arc<AtomicBool>,
    operations: VoiceOperations,
    coordinator: OnceLock<TranscriptionCoordinator>,
}

impl Default for DictationService {
    fn default() -> Self {
        Self::new()
    }
}

impl DictationService {
    pub fn new() -> Self {
        Self {
            recorder: Mutex::new(None),
            asr_worker: Mutex::new(None),
            recent_context: Mutex::new((String::new(), None, 0)),
            toggle_session_active: Arc::new(AtomicBool::new(false)),
            operations: VoiceOperations::default(),
            coordinator: OnceLock::new(),
        }
    }

    pub fn init_coordinator(&self, app: AppHandle) {
        let _ = self.coordinator.set(TranscriptionCoordinator::new(app));
    }

    fn coordinator(&self) -> Result<&TranscriptionCoordinator, String> {
        self.coordinator
            .get()
            .ok_or_else(|| "transcription coordinator not initialized".to_string())
    }

    fn notify_coordinator_finished(&self, op_id: u64) {
        if let Some(coord) = self.coordinator.get() {
            coord.notify_processing_finished(op_id);
        }
    }

    pub fn toggle_active_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.toggle_session_active)
    }

    fn read_valid_context(&self, current_hwnd: isize, raw_char_count: usize) -> String {
        if raw_char_count >= CONTEXT_SKIP_RAW_CHARS {
            return String::new();
        }
        if let Ok(mut guard) = self.recent_context.lock() {
            let (ref mut text, ref mut updated_at, ref mut stored_hwnd) = *guard;
            if let Some(ts) = *updated_at {
                if ts.elapsed().as_secs() > CONTEXT_TTL_SECS {
                    text.clear();
                    *updated_at = None;
                    *stored_hwnd = 0;
                }
            }
            if current_hwnd != 0 && *stored_hwnd != 0 && current_hwnd != *stored_hwnd {
                return String::new();
            }
            return text.clone();
        }
        String::new()
    }

    fn push_valid_context(&self, cleaned: &str, hwnd: isize) -> String {
        if cleaned.trim().is_empty() {
            return self.read_valid_context(hwnd, 0);
        }
        if let Ok(mut guard) = self.recent_context.lock() {
            let (ref mut text, ref mut updated_at, ref mut stored_hwnd) = *guard;
            let expired = updated_at
                .map(|ts| ts.elapsed().as_secs() > CONTEXT_TTL_SECS)
                .unwrap_or(false);
            let hwnd_switched = hwnd != 0 && *stored_hwnd != 0 && *stored_hwnd != hwnd;
            if expired || hwnd_switched {
                text.clear();
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(cleaned.trim());
            *text = trailing_chars(text, CONTEXT_MAX_CHARS);
            *updated_at = Some(Instant::now());
            if hwnd != 0 {
                *stored_hwnd = hwnd;
            } else if hwnd_switched {
                *stored_hwnd = 0;
            }
            return text.clone();
        }
        String::new()
    }

    pub fn clear_transient_context(&self) {
        if let Ok(mut guard) = self.recent_context.lock() {
            guard.0.clear();
            guard.1 = None;
            guard.2 = 0;
        }
    }

    pub fn clear_context(&self, app: &AppHandle, bus: &AppEventBus) -> Result<AppSnapshot, String> {
        self.clear_transient_context();
        let snap = bus.write_runtime(|rt| {
            rt.context_preview.clear();
            rt.snapshot()
        })?;
        let _ = app.emit("state-changed", &snap);
        Ok(snap)
    }

    pub fn report_listening_start_error(&self, app: &AppHandle, bus: &AppEventBus, err: String) {
        let err_for_toast = err.clone();
        let _ = bus.write_runtime(|rt| {
            rt.last_error = Some(err);
            rt.phase = AppPhase::Idle;
            rt.active_trigger_mode = None;
        });
        bus.emit_snapshot(app);
        bus.schedule_overlay_toast_hide(
            app,
            serde_json::json!({ "kind": "error", "message": err_for_toast }),
            2800,
        );
    }

    pub(super) fn execute_start_operation(
        &self,
        app: &AppHandle,
        trigger_mode: TriggerMode,
        report_error_toast: bool,
    ) -> Result<(u64, AppSnapshot), String> {
        let state = app.state::<super::AppState>();
        state.bus.mark_user_activity();
        state.edit_learning.invalidate();

        if let Some((_, prev_rec)) = self
            .recorder
            .lock()
            .map_err(|_| "recorder lock poisoned".to_string())?
            .take()
        {
            let _ = prev_rec.abort();
        }
        if let Some((prev_tok, _, prev_worker)) = self
            .asr_worker
            .lock()
            .map_err(|_| "asr worker lock poisoned".to_string())?
            .take()
        {
            self.operations.cancel_if_current(&prev_tok, || {});
            let _ = prev_worker.join();
        }

        let fail_start = |err: String| -> Result<(u64, AppSnapshot), String> {
            self.toggle_session_active.store(false, Ordering::SeqCst);
            if report_error_toast {
                self.report_listening_start_error(app, &state.bus, err.clone());
            } else {
                let _ = state.bus.write_runtime(|rt| {
                    rt.active_trigger_mode = None;
                });
            }
            Err(err)
        };

        let (
            selected_mic,
            echo_cancel,
            asr_dir,
            asr_lang,
            asr_engine_mode,
            whisper_ready,
            whisper_url,
            hotwords,
            inline_override,
        ) = state.bus.read_runtime(|rt| {
            (
                rt.config.selected_mic.clone(),
                rt.config.echo_cancellation_enabled,
                rt.config.asr_model_dir.clone(),
                rt.config.asr_language.clone(),
                rt.config.asr_engine_mode,
                rt.whisper_ready,
                rt.config.whisper_server_url.clone(),
                rt.config.hotwords.clone(),
                rt.config.inline_override_experimental,
            )
        })?;

        let asr_ready_on_disk = asr::check_asr_models_for_mode(&asr_dir, asr_engine_mode).ready
            || state.engines.has_loaded_asr();
        if !asr_ready_on_disk {
            return fail_start(
                "语音识别模型（ASR）未就绪，请先在「模型引擎」中下载或检查模型目录"
                    .to_string(),
            );
        }

        #[cfg(target_os = "macos")]
        {
            match platform::microphone_permission_status() {
                "not_determined" => {
                    platform::request_microphone_permission();
                    return fail_start(
                        "已弹出 macOS 麦克风权限请求，请在系统弹窗中点击「允许」后再次尝试"
                            .to_string(),
                    );
                }
                "denied" | "restricted" => {
                    return fail_start(
                        "macOS 未授予 ShionType 麦克风权限，请在「系统设置 → 隐私与安全性 → 麦克风」中勾选 ShionType（覆盖更新后请先点「-」移除旧条目再重新添加）"
                            .to_string(),
                    );
                }
                _ => {}
            }
        }

        let forced_mode = match trigger_mode {
            TriggerMode::Review => InputMode::Review,
            TriggerMode::Hold | TriggerMode::Toggle => InputMode::Quick,
        };

        let initial_hwnd = platform::get_foreground_hwnd();
        let initial_app_context = platform::get_foreground_window_context();

        let whisper_pass2 = if asr_engine_mode == AsrEngineMode::WhisperTurbo && whisper_ready {
            Some(asr::WhisperPass2Config {
                base_url: whisper_url,
                language: whisper_server::map_whisper_language(&asr_lang).to_string(),
                initial_prompt: whisper_server::build_whisper_initial_prompt(
                    &hotwords,
                    initial_app_context.as_deref(),
                ),
            })
        } else {
            None
        };

        let qwen3_hw_csv = asr::build_qwen3_hotwords_csv(&hotwords);
        let (tx, rx) = mpsc::channel::<Vec<f32>>();

        let recorder = match AudioRecorder::start(app.clone(), selected_mic, echo_cancel, Some(tx)) {
            Ok(rec) => rec,
            Err(err) => {
                let formatted = if cfg!(target_os = "macos") && !err.contains("麦克风") {
                    format!(
                        "{err}（请检查 系统设置 → 隐私与安全性 → 麦克风 是否已放行 ShionType）"
                    )
                } else {
                    err
                };
                return fail_start(formatted);
            }
        };

        let token = self.operations.begin();
        let op_id = token.id();
        self.toggle_session_active
            .store(trigger_mode == TriggerMode::Toggle, Ordering::SeqCst);

        let mut rt_err: Option<String> = None;
        self.operations.update_if_active(&token, || {
            if let Err(e) = state.bus.write_runtime(|rt| {
                rt.config.mode = forced_mode;
                rt.active_trigger_mode = Some(trigger_mode);
                rt.partial_text.clear();
                rt.last_error = None;
                if rt.active_session_id.is_none() || forced_mode == InputMode::Quick {
                    rt.active_session_id =
                        Some(chrono::Local::now().format("%Y%m%d-%H%M%S").to_string());
                    if forced_mode == InputMode::Quick {
                        rt.segments.clear();
                    }
                }
            }) {
                rt_err = Some(e);
            }
        });
        if let Some(err) = rt_err {
            let _ = recorder.stop();
            self.operations.cancel_if_current(&token, || {
                self.toggle_session_active.store(false, Ordering::SeqCst);
            });
            return Err(err);
        }

        {
            let mut rec_guard = self
                .recorder
                .lock()
                .map_err(|_| "recorder lock poisoned".to_string())?;
            *rec_guard = Some((op_id, recorder));
        }

        let app_clone = app.clone();
        let token_for_asr = token.clone();
        let mode = forced_mode;
        let progress = Arc::new(Mutex::new(LiveUtteranceProgress {
            initial_hwnd,
            initial_app_context: initial_app_context.clone(),
            ..LiveUtteranceProgress::default()
        }));
        let progress_for_worker = Arc::clone(&progress);
        let worker = std::thread::spawn(move || {
            let st_eng = app_clone.state::<super::AppState>();
            let Some(asr_eng) = st_eng.engines.ensure_asr_loaded(
                &app_clone,
                &st_eng.bus,
                &asr_dir,
                &asr_lang,
                asr_engine_mode,
                &hotwords,
            ) else {
                return HoldWorkerOutcome::from_worker(WorkerFinish {
                    final_raw_text: String::new(),
                    typed_in_dialog: String::new(),
                    initial_hwnd,
                    initial_app_context,
                });
            };

            if trigger_mode == TriggerMode::Toggle {
                let (seg_tx, mut seg_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                let (force_drain_tx, mut force_drain_rx) = tokio::sync::watch::channel(false);
                if let Ok(mut g) = progress_for_worker.lock() {
                    g.toggle_seg_tx = Some(seg_tx.clone());
                    g.toggle_force_drain_tx = Some(force_drain_tx.clone());
                }
                let consumer_app = app_clone.clone();
                let token_for_async = token_for_asr.clone();
                let toggle_app_ctx = initial_app_context.clone();
                tauri::async_runtime::spawn(async move {
                    let drop_app = consumer_app.clone();
                    let drop_token = token_for_async.clone();
                    let _toggle_guard = OnDrop::new(move || {
                        let st = drop_app.state::<super::AppState>();
                        st.dictation.operations.cancel_if_current(&drop_token, || {
                            st.dictation
                                .toggle_session_active
                                .store(false, Ordering::SeqCst);
                            let _ = st.bus.write_runtime(|rt| {
                                if rt.phase != AppPhase::Idle {
                                    rt.phase = AppPhase::Idle;
                                }
                                rt.active_trigger_mode = None;
                                rt.partial_text.clear();
                            });
                            st.bus.emit_snapshot(&drop_app);
                            st.bus.hide_overlay_for_op(&drop_app, op_id);
                        });
                        st.dictation.notify_coordinator_finished(op_id);
                    });

                    loop {
                        let next_msg = tokio::select! {
                            biased;
                            _ = async {
                                while !*force_drain_rx.borrow() {
                                    if force_drain_rx.changed().await.is_err() {
                                        std::future::pending::<()>().await;
                                    }
                                }
                            } => None,
                            res = run_cancellable(token_for_async.cancel_receiver(), seg_rx.recv()) => {
                                res.flatten()
                            }
                        };
                        let Some(seg_text) = next_msg else {
                            break;
                        };
                        if token_for_async.is_cancelled() {
                            break;
                        }
                        commit_quick_segment(
                            consumer_app.clone(),
                            seg_text,
                            String::new(),
                            initial_hwnd,
                            toggle_app_ctx.clone(),
                            false,
                            "连续语音输入",
                            false,
                            &token_for_async,
                        )
                        .await;
                    }

                    if !token_for_async.is_cancelled() {
                        while let Ok(seg_text) = seg_rx.try_recv() {
                            if token_for_async.is_cancelled() {
                                break;
                            }
                            commit_quick_segment(
                                consumer_app.clone(),
                                seg_text,
                                String::new(),
                                initial_hwnd,
                                toggle_app_ctx.clone(),
                                false,
                                "连续语音输入",
                                false,
                                &token_for_async,
                            )
                            .await;
                        }
                    }

                    let st = consumer_app.state::<super::AppState>();
                    st.dictation.operations.finish(&token_for_async, || {
                        st.dictation
                            .toggle_session_active
                            .store(false, Ordering::SeqCst);
                        let _ = st.bus.write_runtime(|rt| {
                            rt.phase = AppPhase::Idle;
                            rt.active_trigger_mode = None;
                            rt.partial_text.clear();
                        });
                        st.bus.emit_snapshot(&consumer_app);
                        st.bus.hide_overlay_for_op(&consumer_app, op_id);
                    });
                });

                let preview_memory = st_eng
                    .bus
                    .read_runtime(|rt| {
                        let ep = resolve_dictation_endpoint(&rt.config);
                        let scope = RecordScope::from_engine_source(if ep.is_cloud {
                            EngineSource::Cloud
                        } else {
                            EngineSource::Local
                        });
                        st_eng.repo.snapshot_personal_memory(scope)
                    })
                    .ok();
                let mut session = asr_eng.create_continuous_session_with_options(
                    whisper_pass2.clone(),
                    qwen3_hw_csv.clone(),
                );
                let mut last_emitted = String::new();
                while let Ok(chunk) = rx.recv() {
                    if token_for_asr.is_cancelled() {
                        break;
                    }
                    let step = session.accept_samples(&chunk);
                    for seg in &step.committed_segments {
                        let _ = seg_tx.send(seg.clone());
                    }
                    if !step.committed_segments.is_empty() || step.live_draft != last_emitted {
                        if let Ok(mut g) = progress_for_worker.lock() {
                            g.uncommitted_toggle_draft = step.live_draft.clone();
                        }
                    }
                    if step.live_draft != last_emitted {
                        last_emitted = step.live_draft.clone();
                        let overlay_preview =
                            crate::correction::CorrectionEngine::preview_streaming_draft(
                                &step.live_draft,
                                initial_app_context.as_deref(),
                                &hotwords,
                                preview_memory.as_ref(),
                            );
                        let st = app_clone.state::<super::AppState>();
                        st.dictation.operations.update_if_active(&token_for_asr, || {
                            let _ = st.bus.write_runtime(|rt| {
                                rt.partial_text = overlay_preview;
                            });
                            st.bus.emit_snapshot(&app_clone);
                        });
                    }
                }

                if !token_for_asr.is_cancelled() {
                    let st = app_clone.state::<super::AppState>();
                    st.dictation.operations.update_if_active(&token_for_asr, || {
                        let _ = st.bus.write_runtime(|rt| {
                            rt.phase = AppPhase::Polishing;
                        });
                        st.bus.emit_snapshot(&app_clone);
                    });
                    st.bus.append_diag("[dictation] toggle_finish_tail_start");
                    if !token_for_asr.is_cancelled() {
                        if let Some(tail) = session.finish_tail() {
                            if let Ok(mut g) = progress_for_worker.lock() {
                                g.uncommitted_toggle_draft.clear();
                            }
                            let _ = seg_tx.send(tail);
                        }
                    }
                    st.bus.append_diag("[dictation] toggle_finish_tail_done");
                }
                if let Ok(mut g) = progress_for_worker.lock() {
                    g.toggle_seg_tx = None;
                    g.toggle_force_drain_tx = None;
                }
                drop(seg_tx);

                return HoldWorkerOutcome::from_worker(WorkerFinish {
                    final_raw_text: String::new(),
                    typed_in_dialog: "__TOGGLE_HANDLED__".to_string(),
                    initial_hwnd,
                    initial_app_context,
                });
            }

            if mode == InputMode::Quick {
                platform::reset_cursor_disturbed();
                let can_inline_stream = inline_override && platform::has_editable_focus();
                let pre_polish_cfg = st_eng
                    .bus
                    .read_runtime(|rt| {
                        let ep = resolve_dictation_endpoint(&rt.config);
                        let llm_hw = llm::scoped_hotwords(&rt.config, ep.is_cloud).to_vec();
                        let log_scope = RecordScope::from_engine_source(if ep.is_cloud {
                            EngineSource::Cloud
                        } else {
                            EngineSource::Local
                        });
                        (
                            ep,
                            rt.config.system_prompts.clone(),
                            llm_hw,
                            rt.config.punctuation_style,
                            rt.config.polish_template,
                            st_eng.dictation.read_valid_context(initial_hwnd, 0),
                            st_eng.repo.snapshot_personal_memory(log_scope),
                            rt.llm_ready,
                            rt.config.bidirectional_translate_enabled,
                        )
                    })
                    .ok();
                let release_signaled = Arc::new(AtomicBool::new(false));
                let quick_preview_hw = pre_polish_cfg
                    .as_ref()
                    .map(|c| c.2.clone())
                    .unwrap_or_else(|| hotwords.clone());
                let quick_preview_mem = pre_polish_cfg.as_ref().map(|c| c.6.clone());
                let (live_seg_tx, pre_polish_handle) = if whisper_pass2.is_none() {
                    let (raw_tx, mut raw_rx) =
                        tokio::sync::mpsc::unbounded_channel::<(usize, String)>();
                    let pre_pair = if pre_polish_cfg.as_ref().is_some_and(|c| {
                        !c.8
                            && c.3 != PunctuationStyle::RawNoPunct
                            && (c.0.is_cloud || (!c.0.model.trim().is_empty() && c.7))
                    }) {
                        let (ptx, prx) =
                            tokio::sync::mpsc::unbounded_channel::<(usize, String)>();
                        let cfg = pre_polish_cfg.expect("checked is_some");
                        let app_for_preview = app_clone.clone();
                        let progress_for_preview = Arc::clone(&progress_for_worker);
                        let token_for_preview = token_for_asr.clone();
                        let preview_ctx_for_cb = initial_app_context.clone();
                        let preview_hw_for_cb = quick_preview_hw.clone();
                        let preview_mem_for_cb = cfg.6.clone();
                        let on_chunk_polished: OnChunkPolished =
                            Arc::new(move |joined_prefix, consumed_count| {
                                let preview = if let Ok(mut g) = progress_for_preview.lock() {
                                    g.live_polished_prefix = joined_prefix;
                                    g.live_polished_seg_count = consumed_count;
                                    compose_live_overlay_preview_with_hl(
                                        &g.live_polished_prefix,
                                        g.live_polished_seg_count,
                                        &g.pipelined_segments,
                                        &g.live_draft,
                                        preview_ctx_for_cb.as_deref(),
                                        &preview_hw_for_cb,
                                        Some(&preview_mem_for_cb),
                                    )
                                } else {
                                    String::new()
                                };
                                if !preview.is_empty() && !token_for_preview.is_cancelled() {
                                    let st = app_for_preview.state::<super::AppState>();
                                    st.dictation
                                        .operations
                                        .update_if_active(&token_for_preview, || {
                                            let _ = st.bus.write_runtime(|rt| {
                                                rt.partial_text = preview;
                                            });
                                            st.bus.emit_snapshot(&app_for_preview);
                                        });
                                }
                            });
                        let handle = spawn_hold_pre_polish_task(
                            token_for_asr.clone(),
                            Arc::clone(&release_signaled),
                            prx,
                            cfg.0,
                            cfg.1,
                            cfg.2,
                            cfg.3,
                            cfg.4,
                            (!cfg.5.is_empty()).then_some(cfg.5),
                            initial_app_context.clone(),
                            cfg.6,
                            Some(on_chunk_polished),
                        );
                        (Some(ptx), Some(handle))
                    } else {
                        (None, None)
                    };
                    let progress_collector = Arc::clone(&progress_for_worker);
                    let collector_token = token_for_asr.clone();
                    let pre_tx_opt = pre_pair.0;
                    tauri::async_runtime::spawn(async move {
                        while let Some(item) =
                            run_cancellable(collector_token.cancel_receiver(), raw_rx.recv())
                                .await
                                .flatten()
                        {
                            if let Ok(mut g) = progress_collector.lock() {
                                g.pipelined_segments.push(item.1.clone());
                            }
                            if let Some(ref pre_tx) = pre_tx_opt {
                                let _ = pre_tx.send(item);
                            }
                        }
                    });
                    (Some(raw_tx), pre_pair.1)
                } else {
                    (None, None)
                };

                let mut session = asr_eng.create_quick_session_with_live_callback(
                    whisper_pass2.clone(),
                    qwen3_hw_csv.clone(),
                    live_seg_tx,
                );
                let mut last_emitted = String::new();
                let mut typed_in_dialog = String::new();

                while let Ok(chunk) = rx.recv() {
                    if token_for_asr.is_cancelled() {
                        session.cancel();
                        break;
                    }
                    let draft = session.accept_samples(&chunk);
                    if draft != last_emitted {
                        last_emitted = draft.clone();

                        if can_inline_stream
                            && !draft.is_empty()
                            && !platform::is_cursor_disturbed()
                            && !token_for_asr.is_cancelled()
                        {
                            let draft_flat = draft.replace(['\r', '\n'], " ");
                            if let Some(delta) = draft_flat.strip_prefix(&typed_in_dialog) {
                                if !delta.is_empty()
                                    && (initial_hwnd == 0
                                        || platform::get_foreground_hwnd() == initial_hwnd)
                                {
                                    if platform::type_live_draft_delta(delta).is_ok() {
                                        typed_in_dialog.push_str(delta);
                                    }
                                }
                            }
                        }

                        let overlay_preview = if let Ok(mut g) = progress_for_worker.lock() {
                            g.live_draft = draft.clone();
                            g.typed_in_dialog = typed_in_dialog.clone();
                            compose_live_overlay_preview_with_hl(
                                &g.live_polished_prefix,
                                g.live_polished_seg_count,
                                &g.pipelined_segments,
                                &g.live_draft,
                                initial_app_context.as_deref(),
                                &quick_preview_hw,
                                quick_preview_mem.as_ref(),
                            )
                        } else {
                            crate::correction::CorrectionEngine::preview_streaming_draft(
                                &draft,
                                initial_app_context.as_deref(),
                                &quick_preview_hw,
                                quick_preview_mem.as_ref(),
                            )
                        };

                        let st = app_clone.state::<super::AppState>();
                        st.dictation.operations.update_if_active(&token_for_asr, || {
                            let _ = st.bus.write_runtime(|rt| {
                                rt.partial_text = overlay_preview;
                            });
                            st.bus.emit_snapshot(&app_clone);
                        });
                    }
                }

                let cancelled = token_for_asr.is_cancelled();
                if !cancelled {
                    release_signaled.store(true, Ordering::Release);
                }
                let pass2 = if cancelled {
                    session.cancel();
                    asr::QuickPass2Finish::default()
                } else {
                    session.finish_pass2_with_segments()
                };
                if !cancelled && !token_for_asr.is_cancelled() {
                    let final_preview = if let Ok(mut g) = progress_for_worker.lock() {
                        if !pass2.full_text.is_empty() {
                            g.live_draft = pass2.full_text.clone();
                        }
                        if pass2.from_pipelined_vad && g.live_polished_seg_count > 0 {
                            compose_live_overlay_preview_with_hl(
                                &g.live_polished_prefix,
                                g.live_polished_seg_count,
                                &pass2.segments,
                                &g.live_draft,
                                initial_app_context.as_deref(),
                                &quick_preview_hw,
                                quick_preview_mem.as_ref(),
                            )
                        } else {
                            crate::correction::CorrectionEngine::preview_streaming_draft(
                                &pass2.full_text,
                                initial_app_context.as_deref(),
                                &quick_preview_hw,
                                quick_preview_mem.as_ref(),
                            )
                        }
                    } else {
                        crate::correction::CorrectionEngine::preview_streaming_draft(
                            &pass2.full_text,
                            initial_app_context.as_deref(),
                            &quick_preview_hw,
                            quick_preview_mem.as_ref(),
                        )
                    };
                    let st = app_clone.state::<super::AppState>();
                    st.dictation.operations.update_if_active(&token_for_asr, || {
                        let _ = st.bus.write_runtime(|rt| {
                            if !final_preview.is_empty() {
                                rt.partial_text = final_preview;
                            }
                        });
                        st.bus.emit_snapshot(&app_clone);
                    });
                }

                return HoldWorkerOutcome {
                    worker: WorkerFinish {
                        final_raw_text: pass2.full_text,
                        typed_in_dialog,
                        initial_hwnd,
                        initial_app_context,
                    },
                    pass2_segments: pass2.segments,
                    pass2_from_pipelined: pass2.from_pipelined_vad,
                    pre_polish_handle,
                };
            }

            let mut session = asr_eng.create_review_session();
            let mut committed_list: Vec<String> = Vec::new();
            let mut last_emitted = String::new();
            let mut total_samples: u64 = 0;
            let mut utterance_start_ms: u64 = 0;

            while let Ok(chunk) = rx.recv() {
                if token_for_asr.is_cancelled() {
                    break;
                }
                total_samples += chunk.len() as u64;
                let current_ms = (total_samples * 1000) / 16_000;
                let step = session.accept_samples(&chunk);

                if let Some(sentence) = step.committed {
                    committed_list.push(sentence.clone());
                    let st = app_clone.state::<super::AppState>();
                    st.dictation.operations.update_if_active(&token_for_asr, || {
                        if let Ok((sid, seg)) = st.bus.write_runtime(|rt| {
                            let session_id = rt
                                .active_session_id
                                .get_or_insert_with(|| {
                                    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
                                })
                                .clone();
                            let seg = DraftSegment {
                                seq: rt.segments.len() + 1,
                                start_ms: utterance_start_ms,
                                end_ms: current_ms.max(utterance_start_ms + 100),
                                raw_text: sentence,
                            };
                            rt.segments.push(seg.clone());
                            (session_id, seg)
                        }) {
                            let _ = storage::append_draft_segment(st.bus.data_dir(), &sid, &seg);
                        }
                    });
                    utterance_start_ms = current_ms;
                }

                let display = join_utterance(&committed_list, &step.partial);
                if display != last_emitted {
                    last_emitted = display.clone();
                    let st = app_clone.state::<super::AppState>();
                    st.dictation.operations.update_if_active(&token_for_asr, || {
                        let _ = st.bus.write_runtime(|rt| {
                            rt.partial_text = display;
                        });
                        st.bus.emit_snapshot(&app_clone);
                    });
                }
            }

            if !token_for_asr.is_cancelled() {
                let tail_text = session.finish().unwrap_or_default();
                if !tail_text.is_empty() && !token_for_asr.is_cancelled() {
                    committed_list.push(tail_text.clone());
                    let st = app_clone.state::<super::AppState>();
                    let current_ms = (total_samples * 1000) / 16_000;
                    st.dictation.operations.update_if_active(&token_for_asr, || {
                        if let Ok((sid, seg)) = st.bus.write_runtime(|rt| {
                            let session_id = rt
                                .active_session_id
                                .get_or_insert_with(|| {
                                    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
                                })
                                .clone();
                            let seg = DraftSegment {
                                seq: rt.segments.len() + 1,
                                start_ms: utterance_start_ms,
                                end_ms: current_ms.max(utterance_start_ms + 100),
                                raw_text: tail_text,
                            };
                            rt.segments.push(seg.clone());
                            (session_id, seg)
                        }) {
                            let _ = storage::append_draft_segment(st.bus.data_dir(), &sid, &seg);
                        }
                    });
                }
            }

            let full_text = committed_list.join("");
            let st = app_clone.state::<super::AppState>();
            st.dictation.operations.update_if_active(&token_for_asr, || {
                let _ = st.bus.write_runtime(|rt| {
                    rt.partial_text = full_text.clone();
                });
                st.bus.emit_snapshot(&app_clone);
            });

            HoldWorkerOutcome::from_worker(WorkerFinish {
                final_raw_text: full_text,
                typed_in_dialog: String::new(),
                initial_hwnd,
                initial_app_context,
            })
        });

        if let Ok(mut worker_guard) = self.asr_worker.lock() {
            *worker_guard = Some((token.clone(), progress, worker));
        }

        let mut snapshot: Option<AppSnapshot> = None;
        self.operations.update_if_active(&token, || {
            if let Ok(snap) = state.bus.write_runtime(|rt| {
                rt.phase = AppPhase::Listening;
                rt.snapshot()
            }) {
                snapshot = Some(snap);
            }
        });
        let snapshot = snapshot.unwrap_or(state.bus.snapshot()?);

        if mode == InputMode::Quick {
            state.bus.show_overlay_for_op(app, true, op_id);
        }
        let _ = app.emit("state-changed", &snapshot);
        Ok((op_id, snapshot))
    }

    pub(super) fn execute_cancel_operation(
        &self,
        app: &AppHandle,
    ) -> Result<AudioStopResult, String> {
        let state = app.state::<super::AppState>();
        self.toggle_session_active.store(false, Ordering::SeqCst);
        state.edit_learning.invalidate();
        let aborted_tok = self.operations.abort_current(|| {});

        let recorder = {
            let mut rec_guard = self
                .recorder
                .lock()
                .map_err(|_| "recorder lock poisoned".to_string())?;
            rec_guard.take()
        };
        let result = match recorder {
            Some((_, rec)) => rec.abort(),
            None => AudioStopResult {
                sample_count: 0,
                duration_ms: 0,
                max_peak: 0.0,
            },
        };

        let worker = {
            let mut worker_guard = self
                .asr_worker
                .lock()
                .map_err(|_| "asr worker lock poisoned".to_string())?;
            worker_guard.take()
        };
        let finish = worker
            .and_then(|(_, _, h)| h.join().ok())
            .map(|o| o.worker)
            .unwrap_or(WorkerFinish {
                final_raw_text: String::new(),
                typed_in_dialog: String::new(),
                initial_hwnd: 0,
                initial_app_context: None,
            });

        if !finish.typed_in_dialog.is_empty() && finish.typed_in_dialog != "__TOGGLE_HANDLED__" {
            let count = finish.typed_in_dialog.chars().count();
            let hwnd = finish.initial_hwnd;
            std::thread::spawn(move || {
                if hwnd == 0 || platform::get_foreground_hwnd() == hwnd {
                    let _ = platform::send_backspaces(count);
                }
            });
        }

        let _ = aborted_tok;
        let _ = state.bus.write_runtime(|rt| {
            rt.phase = AppPhase::Idle;
            rt.active_trigger_mode = None;
            rt.partial_text.clear();
        });
        state.bus.emit_snapshot(app);
        state.bus.hide_overlay(app);
        Ok(result)
    }

    pub(super) fn execute_stop_operation(
        &self,
        app: &AppHandle,
        expected_op_id: u64,
        auto_polish_and_paste: bool,
    ) -> Result<AudioStopResult, String> {
        let state = app.state::<super::AppState>();
        self.toggle_session_active.store(false, Ordering::SeqCst);

        let recorder = {
            let mut rec_guard = self
                .recorder
                .lock()
                .map_err(|_| "recorder lock poisoned".to_string())?;
            match rec_guard.as_ref() {
                Some((id, _)) if *id == expected_op_id => rec_guard.take().map(|(_, r)| r),
                _ => None,
            }
        };

        let worker = {
            let mut worker_guard = self
                .asr_worker
                .lock()
                .map_err(|_| "asr worker lock poisoned".to_string())?;
            match worker_guard.as_ref() {
                Some((tok, _, _)) if tok.id() == expected_op_id => worker_guard.take(),
                _ => None,
            }
        };

        if recorder.is_none() && worker.is_none() {
            self.notify_coordinator_finished(expected_op_id);
            return Ok(AudioStopResult {
                sample_count: 0,
                duration_ms: 0,
                max_peak: 0.0,
            });
        }

        let (mode, inline_override, active_trigger, draft_backup, asr_mode) = state
            .bus
            .read_runtime(|rt| {
                (
                    rt.config.mode,
                    rt.config.inline_override_experimental,
                    rt.active_trigger_mode,
                    rt.partial_text.clone(),
                    rt.config.asr_engine_mode,
                )
            })?;

        let result = match recorder {
            Some(rec) => rec.stop(),
            None => AudioStopResult {
                sample_count: 0,
                duration_ms: 0,
                max_peak: 0.0,
            },
        };

        let Some((token, progress, worker_handle)) = worker else {
            self.notify_coordinator_finished(expected_op_id);
            return Ok(result);
        };

        if token.is_cancelled() {
            let _ = std::thread::spawn(move || {
                let _ = worker_handle.join();
            });
            self.notify_coordinator_finished(expected_op_id);
            return Ok(result);
        }

        if active_trigger == Some(TriggerMode::Toggle) && mode == InputMode::Quick {
            // Toggle mode's consumer task owns finish/idle transition and notify_coordinator_finished;
            // on tail-decode timeout, flush uncommitted tail draft directly to the consumer instead
            // of discarding the session or invalidating the ASR engine.
            let app_clone = app.clone();
            let toggle_token = token.clone();
            let progress_for_toggle = Arc::clone(&progress);
            let audio_duration_ms = result.duration_ms;
            tauri::async_runtime::spawn(async move {
                let asr_timeout_secs = compute_asr_join_timeout_secs(asr_mode, audio_duration_ms);
                let joined = run_cancellable(
                    toggle_token.cancel_receiver(),
                    tokio::time::timeout(
                        Duration::from_secs(asr_timeout_secs),
                        tauri::async_runtime::spawn_blocking(move || worker_handle.join().is_ok()),
                    ),
                )
                .await;
                let worker_panicked = matches!(joined, Some(Ok(Ok(false))) | Some(Ok(Err(_))));
                if matches!(joined, Some(Err(_))) || worker_panicked {
                    let st_inner = app_clone.state::<super::AppState>();
                    if worker_panicked {
                        st_inner
                            .bus
                            .append_diag("[dictation] WARN toggle_asr_worker_panicked");
                        st_inner.engines.invalidate_asr();
                    } else {
                        st_inner.bus.append_diag(&format!(
                            "[dictation] WARN toggle_asr_join_timeout ({asr_timeout_secs}s); draining live tail draft"
                        ));
                    }
                    if let Ok(mut g) = progress_for_toggle.lock() {
                        let tail = std::mem::take(&mut g.uncommitted_toggle_draft);
                        let clean_tail = crate::domain::sanitize_asr_raw_output(&tail);
                        if let Some(tx) = g.toggle_seg_tx.take() {
                            if !clean_tail.is_empty() {
                                let _ = tx.send(clean_tail);
                            }
                        }
                        if let Some(drain_tx) = g.toggle_force_drain_tx.take() {
                            let _ = drain_tx.send_replace(true);
                        }
                    }
                }
            });
            return Ok(result);
        }

        if auto_polish_and_paste && mode == InputMode::Quick {
            self.operations.update_if_active(&token, || {
                let should_mark_polishing = state
                    .bus
                    .write_runtime(|rt| {
                        if rt.phase == AppPhase::Listening {
                            rt.phase = AppPhase::Polishing;
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if should_mark_polishing {
                    state.bus.emit_snapshot(app);
                }
            });
        }

        if mode == InputMode::Quick && auto_polish_and_paste {
            let app_clone = app.clone();
            let token_for_async = token.clone();
            tauri::async_runtime::spawn(async move {
                let drop_app = app_clone.clone();
                let drop_token = token_for_async.clone();
                let _phase_guard = OnDrop::new(move || {
                    let st = drop_app.state::<super::AppState>();
                    st.dictation.operations.cancel_if_current(&drop_token, || {
                        st.bus
                            .append_diag("[dictation] OnDrop forced reset to Idle");
                        let _ = st.bus.write_runtime(|rt| {
                            if rt.phase == AppPhase::Polishing {
                                rt.phase = AppPhase::Idle;
                            }
                            rt.active_trigger_mode = None;
                            rt.partial_text.clear();
                        });
                        st.bus.emit_snapshot(&drop_app);
                        st.bus.hide_overlay_for_op(&drop_app, expected_op_id);
                    });
                    st.dictation.notify_coordinator_finished(expected_op_id);
                });

                if token_for_async.is_cancelled() {
                    return;
                }

                let st_inner = app_clone.state::<super::AppState>();
                st_inner.bus.append_diag("[dictation] 1_asr_join_start");
                let join_started = Instant::now();
                let asr_timeout_secs = compute_asr_join_timeout_secs(asr_mode, result.duration_ms);
                let join_res = run_cancellable(
                    token_for_async.cancel_receiver(),
                    tokio::time::timeout(
                        Duration::from_secs(asr_timeout_secs),
                        tauri::async_runtime::spawn_blocking(move || worker_handle.join()),
                    ),
                )
                .await;

                let Some(timed_join) = join_res else {
                    return;
                };
                if token_for_async.is_cancelled() {
                    return;
                }

                let mut outcome = match timed_join {
                    Ok(Ok(Ok(out))) => out,
                    Ok(Ok(Err(_panic))) => {
                        st_inner
                            .bus
                            .append_diag("[dictation] WARN 2_asr_worker_panicked; recovering live progress");
                        st_inner.engines.invalidate_asr();
                        if let Ok(g) = progress.lock() {
                            HoldWorkerOutcome::from_worker(WorkerFinish {
                                final_raw_text: g.recover_hold_text(&draft_backup),
                                typed_in_dialog: g.typed_in_dialog.clone(),
                                initial_hwnd: g.initial_hwnd,
                                initial_app_context: g.initial_app_context.clone(),
                            })
                        } else {
                            HoldWorkerOutcome::from_worker(WorkerFinish {
                                final_raw_text: crate::domain::sanitize_asr_raw_output(&draft_backup),
                                typed_in_dialog: String::new(),
                                initial_hwnd: 0,
                                initial_app_context: None,
                            })
                        }
                    }
                    Ok(Err(_)) | Err(_) => {
                        let (recovered_text, typed_in_dialog, rec_hwnd, rec_ctx) =
                            if let Ok(g) = progress.lock() {
                                (
                                    g.recover_hold_text(&draft_backup),
                                    g.typed_in_dialog.clone(),
                                    g.initial_hwnd,
                                    g.initial_app_context.clone(),
                                )
                            } else {
                                (
                                    crate::domain::sanitize_asr_raw_output(&draft_backup),
                                    String::new(),
                                    0,
                                    None,
                                )
                            };
                        st_inner.bus.append_diag(&format!(
                            "[dictation] WARN 2_asr_join_timeout ({asr_timeout_secs}s) recovered_chars={}",
                            recovered_text.chars().count()
                        ));
                        HoldWorkerOutcome::from_worker(WorkerFinish {
                            final_raw_text: recovered_text,
                            typed_in_dialog,
                            initial_hwnd: rec_hwnd,
                            initial_app_context: rec_ctx,
                        })
                    }
                };
                let pre_polish_handle = outcome.pre_polish_handle.take();
                let finish = outcome.worker;
                let asr_join_ms = join_started.elapsed().as_millis();

                if token_for_async.is_cancelled()
                    || finish.typed_in_dialog == "__TOGGLE_HANDLED__"
                {
                    if let Some(h) = pre_polish_handle {
                        h.abort();
                    }
                    return;
                }

                st_inner.bus.append_diag(&format!(
                    "asr_finish: asr_join_ms={} raw_chars={} duration_ms={} samples={} max_peak={:.4}",
                    asr_join_ms,
                    finish.final_raw_text.chars().count(),
                    result.duration_ms,
                    result.sample_count,
                    result.max_peak,
                ));

                if finish.final_raw_text.trim().is_empty()
                    && result.duration_ms >= 650
                    && (result.sample_count == 0 || result.max_peak <= 0.0001)
                {
                    if let Some(h) = pre_polish_handle {
                        h.abort();
                    }
                    st_inner.dictation.operations.finish(&token_for_async, || {
                        st_inner.dictation.report_listening_start_error(
                            &app_clone,
                            &st_inner.bus,
                            "麦克风未采集到有效声音信号，请检查 macOS 麦克风权限或在「语音输入 → 麦克风」中切换输入设备".to_string(),
                        );
                    });
                    return;
                }

                let pre_state = if let Some(h) = pre_polish_handle {
                    if !outcome.pass2_from_pipelined {
                        h.abort();
                        None
                    } else {
                        run_cancellable(
                            token_for_async.cancel_receiver(),
                            tokio::time::timeout(Duration::from_secs(12), h),
                        )
                        .await
                        .and_then(Result::ok)
                        .and_then(Result::ok)
                    }
                } else {
                    None
                };

                if token_for_async.is_cancelled() {
                    return;
                }

                if let Some(pre) = pre_state {
                    if try_commit_pre_polished_hold(
                        app_clone.clone(),
                        &finish,
                        &outcome.pass2_segments,
                        outcome.pass2_from_pipelined,
                        pre,
                        inline_override,
                        &token_for_async,
                    )
                    .await
                    {
                        return;
                    }
                }

                commit_quick_segment(
                    app_clone.clone(),
                    finish.final_raw_text,
                    finish.typed_in_dialog,
                    finish.initial_hwnd,
                    finish.initial_app_context,
                    inline_override,
                    "按住说话",
                    true,
                    &token_for_async,
                )
                .await;
            });

            return Ok(result);
        }

        let finish = worker_handle
            .join()
            .ok()
            .map(|o| o.worker)
            .unwrap_or(WorkerFinish {
                final_raw_text: String::new(),
                typed_in_dialog: String::new(),
                initial_hwnd: 0,
                initial_app_context: None,
            });

        if finish.typed_in_dialog != "__TOGGLE_HANDLED__" {
            self.operations.finish(&token, || {
                let _ = state.bus.write_runtime(|rt| {
                    if !finish.final_raw_text.is_empty() {
                        rt.partial_text = finish.final_raw_text.clone();
                    }
                    rt.active_trigger_mode = None;
                    rt.phase = if mode == InputMode::Review {
                        AppPhase::Reviewing
                    } else {
                        AppPhase::Idle
                    };
                });
                state.bus.emit_snapshot(app);
                state.bus.hide_overlay_for_op(app, expected_op_id);
            });
        }
        self.notify_coordinator_finished(expected_op_id);
        Ok(result)
    }

    pub async fn request_start_listening(
        &self,
        _app: AppHandle,
        trigger: TriggerMode,
    ) -> Result<AppSnapshot, String> {
        let coord = self.coordinator()?.clone();
        tauri::async_runtime::spawn_blocking(move || {
            coord.send_for_snapshot(CoordinatorInput::ExplicitStart { trigger })
        })
        .await
        .map_err(|e| format!("start listening task failed: {e}"))?
    }

    pub async fn request_stop_listening(
        &self,
        _app: AppHandle,
        auto_polish: bool,
    ) -> Result<AudioStopResult, String> {
        let coord = self.coordinator()?.clone();
        tauri::async_runtime::spawn_blocking(move || {
            coord.send_for_stop(CoordinatorInput::ExplicitStop { auto_polish })
        })
        .await
        .map_err(|e| format!("stop listening task failed: {e}"))?
    }

    pub async fn request_manual_toggle(&self, app: AppHandle) -> Result<AppSnapshot, String> {
        let auto_polish_if_stop = {
            let st = app.state::<super::AppState>();
            st.bus
                .read_runtime(|rt| rt.config.mode == InputMode::Quick)
                .unwrap_or(true)
        };
        let coord = self.coordinator()?.clone();
        tauri::async_runtime::spawn_blocking(move || {
            coord.send_for_snapshot(CoordinatorInput::ManualToggle {
                auto_polish_if_stop,
            })
        })
        .await
        .map_err(|e| format!("toggle manual listening task failed: {e}"))?
    }

    pub async fn request_cancel_listening(&self, _app: AppHandle) -> Result<AppSnapshot, String> {
        let coord = self.coordinator()?.clone();
        tauri::async_runtime::spawn_blocking(move || coord.send_for_snapshot(CoordinatorInput::Cancel))
            .await
            .map_err(|e| format!("cancel listening task failed: {e}"))?
    }

    pub fn append_draft_segment(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        raw_text: String,
        duration_ms: u64,
    ) -> Result<DraftSegment, String> {
        let (session_id, segment) = bus.write_runtime(|guard| {
            let session_id = guard
                .active_session_id
                .get_or_insert_with(|| {
                    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
                })
                .clone();
            let start_ms = guard.segments.last().map(|s| s.end_ms).unwrap_or(0);
            let segment = DraftSegment {
                seq: guard.segments.len() + 1,
                start_ms,
                end_ms: start_ms + duration_ms,
                raw_text,
            };
            guard.segments.push(segment.clone());
            (session_id, segment)
        })?;

        storage::append_draft_segment(bus.data_dir(), &session_id, &segment)?;
        bus.emit_snapshot(app);
        Ok(segment)
    }

    pub async fn polish_raw_text(
        &self,
        app: &AppHandle,
        raw_text: String,
        template: PolishTemplate,
    ) -> Result<PolishResult, String> {
        let state = app.state::<super::AppState>();
        state.bus.mark_user_activity();
        state.edit_learning.invalidate();
        let (endpoint, system_prompts, hotwords) = state.bus.write_runtime(|guard| {
            guard.phase = AppPhase::Polishing;
            guard.partial_text = raw_text.clone();
            guard.last_error = None;
            let ep = llm::resolve_active_endpoint(&guard.config);
            let llm_hw = llm::scoped_hotwords(&guard.config, ep.is_cloud).to_vec();
            (ep, guard.config.system_prompts.clone(), llm_hw)
        })?;
        let log_scope = RecordScope::from_engine_source(if endpoint.is_cloud {
            EngineSource::Cloud
        } else {
            EngineSource::Local
        });
        let mem_snap = state.repo.snapshot_personal_memory(log_scope);
        state.bus.emit_snapshot(app);

        let mut ctx = UtteranceCtx::new(
            PipelineMode::WorkbenchPolish { template },
            raw_text.clone(),
            endpoint,
            system_prompts,
            hotwords,
            Vec::new(),
            PunctuationStyle::Smart,
            template,
            false,
            false,
            false,
            None,
            None,
            None,
            mem_snap,
        );
        let outcome = TextPipeline::run(&mut ctx).await;

        let (result, log_entry) = match outcome {
            PipelineOutcome::Completed {
                cleaned_text,
                duration_ms,
                model_used,
                template_label,
                ..
            } => {
                let dur = duration_ms.unwrap_or(0);
                let res = PolishResult {
                    cleaned_text: cleaned_text.clone(),
                    duration_ms: dur,
                    model: model_used.clone(),
                };
                let entry = ConversionLogEntry {
                    mode_label: "诊断工作台".to_string(),
                    template_label,
                    model: model_used,
                    duration_ms: Some(dur),
                    raw_text: raw_text.clone(),
                    polished_text: cleaned_text,
                    delivery_status: "工作台输出".to_string(),
                    app_context: String::new(),
                };
                (Ok(res), entry)
            }
            PipelineOutcome::Failed {
                error,
                model_attempted,
                template_label,
                diag_notes,
            } => {
                state.bus.append_diag(&format!(
                    "[dictation] polish_raw_text failed: {error}"
                ));
                for note in diag_notes {
                    state.bus.append_diag(&note);
                }
                let friendly_err = crate::domain::summarize_user_error(&error);
                let status_tag = crate::domain::short_history_status_tag(&error);
                let entry = ConversionLogEntry {
                    mode_label: "诊断工作台".to_string(),
                    template_label,
                    model: model_attempted,
                    duration_ms: None,
                    raw_text: raw_text.clone(),
                    polished_text: String::new(),
                    delivery_status: status_tag,
                    app_context: String::new(),
                };
                (Err(friendly_err), entry)
            }
            PipelineOutcome::EmptyOrFiller => {
                let err = "待整理文本为空".to_string();
                let entry = ConversionLogEntry {
                    mode_label: "诊断工作台".to_string(),
                    template_label: llm::template_label(template).to_string(),
                    model: String::new(),
                    duration_ms: None,
                    raw_text: raw_text.clone(),
                    polished_text: String::new(),
                    delivery_status: "整理失败".to_string(),
                    app_context: String::new(),
                };
                (Err(err), entry)
            }
        };

        let log_path = state
            .repo
            .append_conversion_log(app, log_scope, &log_entry, false)
            .map(|(p, _)| p);

        state.bus.write_runtime(|guard| {
            if let Some(p) = log_path {
                guard.today_log_path = p;
            }
            match &result {
                Ok(res) => {
                    guard.polished_text = res.cleaned_text.clone();
                    guard.last_duration_ms = Some(res.duration_ms);
                    guard.phase = if guard.config.mode == InputMode::Review {
                        AppPhase::Reviewing
                    } else {
                        AppPhase::Idle
                    };
                }
                Err(err) => {
                    guard.last_error = Some(err.clone());
                    guard.phase = AppPhase::Idle;
                }
            }
        })?;
        state.bus.emit_snapshot(app);
        result
    }

    pub fn paste_to_active_window(&self, bus: &AppEventBus, text: &str) -> Result<(), String> {
        let delay_ms = bus.read_runtime(|rt| rt.config.paste_restore_delay_ms)?;
        platform::paste_text_preserving_clipboard(text, delay_ms)
    }

    pub fn handle_review_hotkey(&self, app: &AppHandle, bus: &AppEventBus) {
        bus.mark_user_activity();
        let _ = bus.write_runtime(|guard| {
            guard.config.mode = InputMode::Review;
            let _ = storage::save_config(bus.data_dir(), &guard.config);
        });
        bus.emit_snapshot(app);
        AppEventBus::show_main_window(app);
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    pub fn dispatch_quick_hotkey_toggle(&self, _app: &AppHandle) {
        if let Ok(coord) = self.coordinator() {
            coord.send_input(CoordinatorInput::TogglePress {
                received_at: Instant::now(),
                external: false,
            });
        }
    }

    pub fn dispatch_review_hotkey(&self, _app: &AppHandle) {
        if let Ok(coord) = self.coordinator() {
            coord.send_input(CoordinatorInput::ReviewToggle);
        }
    }

    pub fn dispatch_tray_toggle(&self, app: &AppHandle) {
        let state = app.state::<super::AppState>();
        let auto_polish_if_stop = state
            .bus
            .read_runtime(|rt| rt.config.mode == InputMode::Quick)
            .unwrap_or(true);
        if let Ok(coord) = self.coordinator() {
            coord.send_input(CoordinatorInput::ManualToggle {
                auto_polish_if_stop,
            });
        }
    }

    pub fn dispatch_startup_trigger(&self, _app: &AppHandle, trigger: TriggerMode, hold_latched: bool) {
        if let Ok(coord) = self.coordinator() {
            let now = Instant::now();
            match trigger {
                TriggerMode::Hold if hold_latched => coord.send_input(CoordinatorInput::HoldDown {
                    received_at: now,
                    external: false,
                }),
                TriggerMode::Hold => coord.send_input(CoordinatorInput::ExplicitStart {
                    trigger: TriggerMode::Hold,
                }),
                TriggerMode::Toggle => coord.send_input(CoordinatorInput::TogglePress {
                    received_at: now,
                    external: false,
                }),
                TriggerMode::Review => coord.send_input(CoordinatorInput::ExplicitStart {
                    trigger: TriggerMode::Review,
                }),
            };
        }
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub fn dispatch_hotkey_action(&self, app: &AppHandle, action: HotkeyAction) -> bool {
        let st = app.state::<super::AppState>();
        let now = Instant::now();
        let reject_if_meeting_active = || -> bool {
            if st.meeting.has_active_recorder() {
                st.bus.schedule_overlay_toast_hide(
                    app,
                    serde_json::json!({ "kind": "error", "message": "会议录制中，请先暂停或结束会议" }),
                    1800,
                );
                return true;
            }
            false
        };
        match action {
            HotkeyAction::HoldDown => {
                if reject_if_meeting_active() {
                    return false;
                }
                self.coordinator()
                    .is_ok_and(|c| c.send_input(CoordinatorInput::HoldDown {
                        received_at: now,
                        external: true,
                    }))
            }
            HotkeyAction::HoldUp => self
                .coordinator()
                .is_ok_and(|c| c.send_input(CoordinatorInput::HoldUp { received_at: now })),
            HotkeyAction::ToggleTrigger => {
                if !self.toggle_session_active.load(Ordering::Relaxed) && reject_if_meeting_active() {
                    return false;
                }
                self.coordinator().is_ok_and(|c| {
                    c.send_input(CoordinatorInput::TogglePress {
                        received_at: now,
                        external: true,
                    })
                })
            }
            HotkeyAction::ToggleConfirmEnd => self
                .coordinator()
                .is_ok_and(|c| c.send_input(CoordinatorInput::ToggleConfirmEnd)),
            HotkeyAction::CancelListening => self
                .coordinator()
                .is_ok_and(|c| c.send_input(CoordinatorInput::Cancel)),
            HotkeyAction::ReviewToggle => self
                .coordinator()
                .is_ok_and(|c| c.send_input(CoordinatorInput::ReviewToggle)),
            HotkeyAction::MeetingOfflineToggle => st
                .meeting
                .handle_meeting_hotkey(app, MeetingHotkeyIntent::OfflineToggle),
            HotkeyAction::MeetingOnlineToggle => st
                .meeting
                .handle_meeting_hotkey(app, MeetingHotkeyIntent::OnlineToggle),
            HotkeyAction::MeetingPauseToggle => st
                .meeting
                .handle_meeting_hotkey(app, MeetingHotkeyIntent::PauseToggle),
            HotkeyAction::Captured(binding) => app.emit("hotkey-captured", binding).is_ok(),
            HotkeyAction::CapturePreview(mods) => {
                app.emit("hotkey-capture-preview", mods).is_ok()
            }
            HotkeyAction::CaptureCancelled => app.emit("hotkey-capture-cancelled", ()).is_ok(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn commit_quick_segment(
    app: AppHandle,
    raw_text: String,
    typed_in_dialog: String,
    initial_hwnd: isize,
    app_context: Option<String>,
    inline_override: bool,
    mode_label: &str,
    finish_session: bool,
    token: &VoiceOperationToken,
) {
    if token.is_cancelled() {
        return;
    }

    let op_id = token.id();
    let raw_trimmed = crate::domain::sanitize_asr_raw_output(&raw_text);
    let state = app.state::<super::AppState>();

    if raw_trimmed.is_empty() || llm::is_pure_filler(&raw_trimmed) {
        if inline_override && !typed_in_dialog.is_empty() && !token.is_cancelled() {
            let typed = typed_in_dialog.clone();
            let tok_for_bs = token.clone();
            let _ = run_cancellable(
                token.cancel_receiver(),
                tauri::async_runtime::spawn_blocking(move || {
                    if tok_for_bs.is_cancelled() {
                        return;
                    }
                    if (initial_hwnd == 0 || platform::get_foreground_hwnd() == initial_hwnd)
                        && !platform::is_cursor_disturbed()
                    {
                        let count = typed.chars().count();
                        if !platform::is_foreground_terminal()
                            && platform::select_left_chars(count).is_ok()
                        {
                            std::thread::sleep(Duration::from_millis(20));
                            let _ = platform::send_backspaces(1);
                        } else {
                            let _ = platform::send_backspaces(count);
                        }
                    }
                }),
            )
            .await;
        }
        if finish_session {
            state.dictation.operations.finish(token, || {
                let _ = state.bus.write_runtime(|rt| {
                    rt.phase = AppPhase::Idle;
                    rt.active_trigger_mode = None;
                    rt.partial_text.clear();
                });
                state.bus.emit_snapshot(&app);
                state.bus.hide_overlay_for_op(&app, op_id);
            });
        }
        return;
    }

    let mut prep_opt = None;
    let still_active = state.dictation.operations.update_if_active(token, || {
        prep_opt = state
            .bus
            .write_runtime(|rt| {
                if finish_session {
                    rt.phase = AppPhase::Polishing;
                    rt.partial_text = raw_trimmed.clone();
                }
                let ep = resolve_dictation_endpoint(&rt.config);
                let llm_hw = llm::scoped_hotwords(&rt.config, ep.is_cloud).to_vec();
                (
                    ep,
                    rt.config.system_prompts.clone(),
                    llm_hw,
                    rt.config.snippets.clone(),
                    rt.config.punctuation_style,
                    rt.config.polish_template,
                    rt.config.smart_calc_enabled,
                    rt.config.smart_voice_commands_enabled,
                    rt.config.bidirectional_translate_enabled,
                    rt.config.bidirectional_translate_pair,
                    rt.config.weather_enabled,
                    rt.config.use_unicode_typing,
                    rt.config.paste_restore_delay_ms,
                    state
                        .dictation
                        .read_valid_context(initial_hwnd, raw_trimmed.chars().count()),
                )
            })
            .ok();
    });

    if !still_active {
        return;
    }

    let Some((
        endpoint,
        system_prompts,
        hotwords,
        snippets,
        punctuation_style,
        configured_template,
        smart_calc_enabled,
        smart_voice_commands_enabled,
        bidirectional_translate_enabled,
        bidirectional_translate_pair,
        weather_enabled,
        use_unicode,
        delay_ms,
        prev_ctx_str,
    )) = prep_opt
    else {
        if finish_session {
            state.dictation.operations.finish(token, || {
                state.bus.hide_overlay_for_op(&app, op_id);
            });
        }
        return;
    };

    let is_cloud_ep = endpoint.is_cloud;
    let log_scope = RecordScope::from_engine_source(if is_cloud_ep {
        EngineSource::Cloud
    } else {
        EngineSource::Local
    });
    let mem_store_snap = state.repo.snapshot_personal_memory(log_scope);
    let weather_snap = state.repo.weather_snapshot();
    if finish_session {
        state.dictation.operations.update_if_active(token, || {
            state.bus.emit_snapshot(&app);
        });
    }

    let commit_started = Instant::now();
    let raw_chars = raw_trimmed.chars().count();
    state.bus.append_diag(&format!(
        "[dictation] 3_commit_start raw_chars={raw_chars} is_cloud={is_cloud_ep}"
    ));

    let prev_ctx = (!prev_ctx_str.is_empty()).then_some(prev_ctx_str);
    let mut ctx = UtteranceCtx::new(
        PipelineMode::QuickDictation,
        raw_trimmed.clone(),
        endpoint,
        system_prompts,
        hotwords,
        snippets,
        punctuation_style,
        configured_template,
        smart_calc_enabled,
        smart_voice_commands_enabled,
        weather_enabled,
        weather_snap,
        prev_ctx,
        app_context.clone(),
        mem_store_snap,
    )
    .with_bidirectional_translate(bidirectional_translate_enabled)
    .with_bidirectional_translate_pair(bidirectional_translate_pair);

    let Some(outcome) = run_cancellable(token.cancel_receiver(), TextPipeline::run(&mut ctx)).await
    else {
        state.bus.append_diag(&format!(
            "[dictation] op={op_id} cancelled during TextPipeline"
        ));
        return;
    };
    if token.is_cancelled() {
        return;
    }

    match outcome {
        PipelineOutcome::EmptyOrFiller => {
            if finish_session {
                state.dictation.operations.finish(token, || {
                    let _ = state.bus.write_runtime(|rt| {
                        rt.phase = AppPhase::Idle;
                        rt.active_trigger_mode = None;
                        rt.partial_text.clear();
                    });
                    state.bus.emit_snapshot(&app);
                    state.bus.hide_overlay_for_op(&app, op_id);
                });
            }
        }
        PipelineOutcome::Completed {
            cleaned_text,
            duration_ms,
            model_used,
            template_label,
            snippet_used,
            local_fallback_notice,
            diag_notes,
        } => {
            for note in diag_notes {
                state.bus.append_diag(&note);
            }

            let (cleaned_text, cleaned_was_empty) = if cleaned_text.trim().is_empty() {
                let rescued = crate::domain::deterministic_clean_dictation(&raw_trimmed);
                if rescued.is_empty() {
                    (String::new(), true)
                } else {
                    state.bus.append_diag(
                        "[dictation] completeness_guard rescued empty cleaned_text before delivery",
                    );
                    (rescued, false)
                }
            } else {
                (cleaned_text, false)
            };
            let (delivery, copied_fallback, delivered_into_field) = if cleaned_was_empty {
                ("整理后为空跳过".to_string(), false, false)
            } else {
                let Some(inject_res) = deliver_text_to_target(
                    token,
                    cleaned_text.clone(),
                    typed_in_dialog.clone(),
                    initial_hwnd,
                    inline_override,
                    use_unicode,
                    delay_ms,
                    if finish_session { 35 } else { 15 },
                )
                .await
                else {
                    state.bus.append_diag(&format!(
                        "[dictation] op={op_id} cancelled before text delivery"
                    ));
                    return;
                };

                match inject_res {
                    Ok(Ok((method, is_fallback))) => {
                        let d = if snippet_used {
                            format!("口令展开 · {method}")
                        } else {
                            method.to_string()
                        };
                        (d, is_fallback, !is_fallback)
                    }
                    Ok(Err(e)) => {
                        state.bus.append_diag(&format!("[dictation] inject failed: {e}"));
                        (crate::domain::short_history_status_tag("上屏失败"), false, false)
                    }
                    Err(msg) => (msg, false, false),
                }
            };

            if token.is_cancelled() {
                return;
            }

            let cleaned_chars = cleaned_text.chars().count();
            let cleaned_for_observe = cleaned_text.clone();
            let delivery_for_log = delivery.clone();
            let log_entry = ConversionLogEntry {
                mode_label: mode_label.to_string(),
                template_label,
                model: model_used,
                duration_ms,
                raw_text: raw_trimmed,
                polished_text: cleaned_text.clone(),
                delivery_status: delivery,
                app_context: app_context.clone().unwrap_or_default(),
            };
            let log_path = state
                .repo
                .append_conversion_log(&app, log_scope, &log_entry, true)
                .map(|(p, _)| p);

            let apply_completed = || {
                let updated_ctx = state
                    .dictation
                    .push_valid_context(&cleaned_text, initial_hwnd);

                state.bus.append_diag(&format!(
                    "commit_quick_segment ok: total_ms={} llm_ms={:?} cleaned_chars={} delivery={}",
                    commit_started.elapsed().as_millis(),
                    duration_ms,
                    cleaned_chars,
                    delivery_for_log,
                ));

                let _ = state.bus.write_runtime(|rt| {
                    rt.polished_text = cleaned_text;
                    rt.last_duration_ms = duration_ms;
                    rt.last_error = local_fallback_notice;
                    rt.context_preview = updated_ctx;
                    if finish_session {
                        rt.phase = AppPhase::Idle;
                        rt.active_trigger_mode = None;
                        rt.partial_text.clear();
                    }
                    if let Some(p) = log_path {
                        rt.today_log_path = p;
                    }
                });

                if cleaned_was_empty && finish_session {
                    state.bus.emit_snapshot(&app);
                    state.bus.hide_overlay_for_op(&app, op_id);
                } else if copied_fallback {
                    state.bus.schedule_overlay_toast_hide_for_op(
                        &app,
                        serde_json::json!({ "kind": "copied_to_clipboard" }),
                        1800,
                        op_id,
                    );
                    state.bus.emit_snapshot(&app);
                } else if finish_session {
                    state.bus.schedule_overlay_toast_hide_for_op(
                        &app,
                        serde_json::json!({ "kind": "inserted_ok" }),
                        950,
                        op_id,
                    );
                    state.bus.emit_snapshot(&app);
                } else {
                    state.bus.emit_snapshot(&app);
                }
            };

            let committed_active = if finish_session {
                state.dictation.operations.finish(token, apply_completed)
            } else {
                state
                    .dictation
                    .operations
                    .update_if_active(token, apply_completed)
            };

            if committed_active && delivered_into_field && !cleaned_was_empty && !token.is_aborted() {
                state.edit_learning.start_observation(
                    app.clone(),
                    log_scope,
                    cleaned_for_observe,
                    app_context.clone(),
                    token.clone(),
                );
            }
        }
        PipelineOutcome::Failed {
            error,
            diag_notes,
            ..
        } => {
            if token.is_cancelled() {
                return;
            }
            state.bus.append_diag(&format!(
                "[dictation] op={op_id} pipeline failed: {error}"
            ));
            for note in diag_notes {
                state.bus.append_diag(&note);
            }
            let friendly_err = crate::domain::summarize_user_error(&error);
            let status_tag = crate::domain::short_history_status_tag(&error);
            let fallback_cleaned = crate::domain::deterministic_clean_dictation(&raw_trimmed);

            if !fallback_cleaned.is_empty() {
                let Some(inject_res) = deliver_text_to_target(
                    token,
                    fallback_cleaned.clone(),
                    typed_in_dialog.clone(),
                    initial_hwnd,
                    inline_override,
                    use_unicode,
                    delay_ms,
                    if finish_session { 35 } else { 15 },
                )
                .await
                else {
                    return;
                };
                let (delivery, copied_fallback, delivered_into_field) = match inject_res {
                    Ok(Ok((_, is_fallback))) => (
                        format!("{status_tag} · 已直出"),
                        is_fallback,
                        !is_fallback,
                    ),
                    Ok(Err(e)) => {
                        state
                            .bus
                            .append_diag(&format!("[dictation] fallback inject failed: {e}"));
                        (status_tag.clone(), false, false)
                    }
                    Err(_) => (status_tag.clone(), false, false),
                };

                if token.is_cancelled() {
                    return;
                }

                let cleaned_for_observe = fallback_cleaned.clone();
                let log_entry = ConversionLogEntry {
                    mode_label: mode_label.to_string(),
                    template_label: "语音整理（直出）".to_string(),
                    model: "ASR 直出（整理跳过）".to_string(),
                    duration_ms: None,
                    raw_text: raw_trimmed,
                    polished_text: fallback_cleaned.clone(),
                    delivery_status: delivery,
                    app_context: app_context.clone().unwrap_or_default(),
                };
                let log_path = state
                    .repo
                    .append_conversion_log(&app, log_scope, &log_entry, true)
                    .map(|(p, _)| p);

                let toast_msg = friendly_err.clone();
                let apply_degraded = || {
                    let updated_ctx = state
                        .dictation
                        .push_valid_context(&fallback_cleaned, initial_hwnd);
                    let _ = state.bus.write_runtime(|rt| {
                        rt.polished_text = fallback_cleaned;
                        rt.last_duration_ms = None;
                        rt.last_error = Some(friendly_err);
                        rt.context_preview = updated_ctx;
                        if finish_session {
                            rt.phase = AppPhase::Idle;
                            rt.active_trigger_mode = None;
                            rt.partial_text.clear();
                        }
                        if let Some(p) = log_path {
                            rt.today_log_path = p;
                        }
                    });
                    if finish_session || copied_fallback {
                        state.bus.schedule_overlay_toast_hide_for_op(
                            &app,
                            serde_json::json!({ "kind": "error", "message": toast_msg }),
                            1800,
                            op_id,
                        );
                    }
                    state.bus.emit_snapshot(&app);
                };

                let committed_active = if finish_session {
                    state.dictation.operations.finish(token, apply_degraded)
                } else {
                    state
                        .dictation
                        .operations
                        .update_if_active(token, apply_degraded)
                };
                if committed_active && delivered_into_field && !token.is_aborted() {
                    state.edit_learning.start_observation(
                        app.clone(),
                        log_scope,
                        cleaned_for_observe,
                        app_context.clone(),
                        token.clone(),
                    );
                }
            } else {
                let err_for_toast = friendly_err.clone();
                let apply_failed = || {
                    let _ = state.bus.write_runtime(|rt| {
                        rt.last_error = Some(friendly_err);
                        if finish_session {
                            rt.phase = AppPhase::Idle;
                            rt.active_trigger_mode = None;
                            rt.partial_text.clear();
                        }
                    });
                    if finish_session {
                        state.bus.schedule_overlay_toast_hide_for_op(
                            &app,
                            serde_json::json!({ "kind": "error", "message": err_for_toast }),
                            1600,
                            op_id,
                        );
                    }
                    state.bus.emit_snapshot(&app);
                };

                if finish_session {
                    state.dictation.operations.finish(token, apply_failed);
                } else {
                    state
                        .dictation
                        .operations
                        .update_if_active(token, apply_failed);
                }
            }
        }
    }
}

async fn deliver_text_to_target(
    token: &VoiceOperationToken,
    text_to_commit: String,
    typed_draft: String,
    initial_hwnd: isize,
    inline_override: bool,
    use_unicode: bool,
    delay_ms: u64,
    sleep_ms: u64,
) -> Option<Result<Result<(&'static str, bool), String>, String>> {
    let tok_for_inject = token.clone();
    let res = run_cancellable(
        token.cancel_receiver(),
        tokio::time::timeout(
            Duration::from_secs(8),
            tauri::async_runtime::spawn_blocking(move || -> Result<(&'static str, bool), String> {
                std::thread::sleep(Duration::from_millis(sleep_ms));
                if tok_for_inject.is_cancelled() {
                    return Err("operation cancelled".to_string());
                }
                if inline_override && !typed_draft.is_empty() {
                    match platform::replace_inline_draft_with_final(
                        &typed_draft,
                        &text_to_commit,
                        initial_hwnd,
                        use_unicode,
                        delay_ms,
                    ) {
                        Ok(method) => Ok((method, false)),
                        Err(_) => {
                            if tok_for_inject.is_cancelled() {
                                return Err("operation cancelled".to_string());
                            }
                            platform::copy_text_to_clipboard(&text_to_commit)?;
                            Ok(("光标变动 · 已复制到剪贴板", true))
                        }
                    }
                } else if !platform::has_editable_focus() {
                    platform::copy_text_to_clipboard(&text_to_commit)?;
                    Ok(("无输入框 · 已复制到剪贴板", true))
                } else {
                    match platform::inject_text_streaming(&text_to_commit, use_unicode, delay_ms) {
                        Ok(method) => Ok((method, false)),
                        Err(_) => {
                            if tok_for_inject.is_cancelled() {
                                return Err("operation cancelled".to_string());
                            }
                            platform::copy_text_to_clipboard(&text_to_commit)?;
                            Ok(("上屏受阻 · 已复制到剪贴板", true))
                        }
                    }
                }
            }),
        ),
    )
    .await?;

    match res {
        Ok(Ok(inner)) => Some(Ok(inner)),
        Ok(Err(e)) => Some(Err(format!("上屏任务异常: {e}"))),
        Err(_) => Some(Err("上屏超时".to_string())),
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_hold_pre_polish_task(
    token: VoiceOperationToken,
    release_signaled: Arc<AtomicBool>,
    rx: tokio::sync::mpsc::UnboundedReceiver<(usize, String)>,
    endpoint: llm::LlmEndpoint,
    system_prompts: crate::domain::SystemPromptConfig,
    hotwords: Vec<String>,
    punctuation_style: PunctuationStyle,
    configured_template: PolishTemplate,
    initial_prev_ctx: Option<String>,
    app_context: Option<String>,
    memory_snapshot: crate::personal_memory::PersonalMemoryStore,
    on_chunk_polished: Option<OnChunkPolished>,
) -> tauri::async_runtime::JoinHandle<LivePolishState> {
    tauri::async_runtime::spawn(run_live_polish_loop(
        token,
        release_signaled,
        rx,
        punctuation_style,
        initial_prev_ctx,
        on_chunk_polished,
        move |batch_raw, chunk_prev_ctx| {
            let endpoint = endpoint.clone();
            let system_prompts = system_prompts.clone();
            let hotwords = hotwords.clone();
            let app_context = app_context.clone();
            let memory_snapshot = memory_snapshot.clone();
            async move {
                let mut ctx = UtteranceCtx::new(
                    PipelineMode::QuickDictation,
                    batch_raw,
                    endpoint,
                    system_prompts,
                    hotwords,
                    Vec::new(),
                    punctuation_style,
                    configured_template,
                    false,
                    false,
                    false,
                    None,
                    chunk_prev_ctx,
                    app_context,
                    memory_snapshot,
                );
                match TextPipeline::run(&mut ctx).await {
                    PipelineOutcome::EmptyOrFiller => LivePolishChunkResult::EmptyOrFiller {
                        diag_notes: ctx.diag_notes,
                    },
                    PipelineOutcome::Completed {
                        cleaned_text,
                        duration_ms,
                        model_used,
                        local_fallback_notice,
                        diag_notes,
                        ..
                    } => LivePolishChunkResult::Completed {
                        cleaned_text,
                        duration_ms: duration_ms.unwrap_or(0),
                        model_used,
                        local_fallback_notice,
                        diag_notes,
                    },
                    PipelineOutcome::Failed {
                        error, diag_notes, ..
                    } => LivePolishChunkResult::Failed { error, diag_notes },
                }
            }
        },
    ))
}

async fn try_commit_pre_polished_hold(
    app: AppHandle,
    finish: &WorkerFinish,
    pass2_segments: &[String],
    pass2_from_pipelined: bool,
    mut pre: LivePolishState,
    inline_override: bool,
    token: &VoiceOperationToken,
) -> bool {
    if pre.had_fallback
        || pre.consumed_seg_count == 0
        || !pass2_from_pipelined
        || !pre.matches_pass2_prefix(pass2_segments)
        || token.is_cancelled()
    {
        return false;
    }

    let raw_trimmed = finish.final_raw_text.trim().to_string();
    if raw_trimmed.is_empty() || llm::is_pure_filler(&raw_trimmed) {
        return false;
    }

    let tail_raw = if pre.consumed_seg_count < pass2_segments.len() {
        pass2_segments[pre.consumed_seg_count..]
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        String::new()
    };

    if has_cross_chunk_self_correction(pass2_segments, pre.consumed_seg_count, &tail_raw) {
        return false;
    }

    let state = app.state::<super::AppState>();
    let prep_opt = state
        .bus
        .read_runtime(|rt| {
            let ep = resolve_dictation_endpoint(&rt.config);
            let llm_hw = llm::scoped_hotwords(&rt.config, ep.is_cloud).to_vec();
            (
                ep,
                rt.config.system_prompts.clone(),
                llm_hw,
                rt.config.snippets.clone(),
                rt.config.punctuation_style,
                rt.config.polish_template,
                rt.config.smart_calc_enabled,
                rt.config.smart_voice_commands_enabled,
                rt.config.bidirectional_translate_enabled,
                rt.config.weather_enabled,
                rt.config.use_unicode_typing,
                rt.config.paste_restore_delay_ms,
            )
        })
        .ok();
    let Some((
        endpoint,
        system_prompts,
        hotwords,
        snippets,
        punctuation_style,
        configured_template,
        smart_calc_enabled,
        smart_voice_commands_enabled,
        bidirectional_translate_enabled,
        weather_enabled,
        use_unicode,
        delay_ms,
    )) = prep_opt
    else {
        return false;
    };

    if bidirectional_translate_enabled {
        return false;
    }

    let weather_snap = state.repo.weather_snapshot();
    if llm::apply_voice_snippets(&raw_trimmed, &snippets).is_some()
        || (smart_voice_commands_enabled
            && crate::extensions::try_parse_voice_transform_command(&raw_trimmed).is_some())
        || (smart_calc_enabled
            && crate::extensions::try_evaluate_trailing_calc(&raw_trimmed).is_some())
        || crate::extensions::try_builtin_dynamic_command(
            &raw_trimmed,
            weather_enabled,
            weather_snap.as_ref(),
        )
        .is_some()
    {
        return false;
    }

    let is_cloud_ep = endpoint.is_cloud;
    let log_scope = RecordScope::from_engine_source(if is_cloud_ep {
        EngineSource::Cloud
    } else {
        EngineSource::Local
    });
    let mem_store_snap = state.repo.snapshot_personal_memory(log_scope);
    let op_id = token.id();
    let commit_started = Instant::now();

    let mut local_fallback_notice: Option<String> = None;
    if !tail_raw.is_empty() && !llm::is_pure_filler(&tail_raw) {
        let (merged_tail_raw, popped_chars) =
            extract_reclean_boundary(&mut pre.polished_chunks, &tail_raw);
        pre.reclean_chars = pre.reclean_chars.saturating_add(popped_chars);
        let tail_prev_ctx = pre.polished_chunks.last().map(|s| trailing_chars(s, 80));
        let mut tail_ctx = UtteranceCtx::new(
            PipelineMode::QuickDictation,
            merged_tail_raw.clone(),
            endpoint,
            system_prompts,
            hotwords,
            Vec::new(),
            punctuation_style,
            configured_template,
            false,
            false,
            false,
            None,
            tail_prev_ctx,
            finish.initial_app_context.clone(),
            mem_store_snap,
        );
        let Some(tail_out) =
            run_cancellable(token.cancel_receiver(), TextPipeline::run(&mut tail_ctx)).await
        else {
            return true;
        };
        match tail_out {
            PipelineOutcome::EmptyOrFiller => {
                let tail_det = crate::domain::deterministic_clean_dictation(&merged_tail_raw);
                if !tail_det.is_empty() {
                    pre.polished_chunks.push(tail_det);
                }
            }
            PipelineOutcome::Completed {
                cleaned_text,
                duration_ms,
                model_used,
                local_fallback_notice: notice,
                diag_notes,
                ..
            } => {
                pre.diag_notes.extend(diag_notes);
                if !cleaned_text.trim().is_empty() {
                    pre.polished_chunks.push(cleaned_text);
                } else {
                    let tail_det = crate::domain::deterministic_clean_dictation(&merged_tail_raw);
                    if !tail_det.is_empty() {
                        pre.polished_chunks.push(tail_det);
                    }
                }
                pre.total_llm_ms = pre.total_llm_ms.saturating_add(duration_ms.unwrap_or(0));
                if pre.model_used.is_empty() {
                    pre.model_used = model_used;
                }
                if notice.is_some() {
                    local_fallback_notice = notice;
                }
            }
            PipelineOutcome::Failed { error, .. } => {
                if is_cloud_ep {
                    return false;
                }
                pre.diag_notes
                    .push(format!("[dictation] pre_polish tail failed: {error}"));
                let tail_det = crate::domain::deterministic_clean_dictation(&merged_tail_raw);
                if !tail_det.is_empty() {
                    pre.polished_chunks.push(tail_det);
                }
                local_fallback_notice = Some(crate::domain::summarize_user_error(&error));
            }
        }
    }

    if token.is_cancelled() {
        return true;
    }

    let final_text = stitch_polished_chunks(&pre.polished_chunks, punctuation_style);
    if final_text.is_empty() || crate::domain::is_dictation_output_truncated(&raw_trimmed, &final_text) {
        return false;
    }

    for note in pre.diag_notes {
        state.bus.append_diag(&note);
    }

    let Some(inject_res) = deliver_text_to_target(
        token,
        final_text.clone(),
        finish.typed_in_dialog.clone(),
        finish.initial_hwnd,
        inline_override,
        use_unicode,
        delay_ms,
        35,
    )
    .await
    else {
        return true;
    };

    let (delivery, copied_fallback, delivered_into_field) = match inject_res {
        Ok(Ok((method, is_fallback))) => (method.to_string(), is_fallback, !is_fallback),
        Ok(Err(e)) => {
            state.bus.append_diag(&format!("[dictation] pre_polish inject failed: {e}"));
            (crate::domain::short_history_status_tag("上屏失败"), false, false)
        }
        Err(msg) => (msg, false, false),
    };

    if token.is_cancelled() {
        return true;
    }

    state.bus.append_diag(&format!(
        "[dictation] pre_polish_stitch ok: pre_segs={} total_segs={} adopted={} reclean_chars={} total_ms={} llm_ms={}",
        pre.consumed_seg_count,
        pass2_segments.len(),
        pre.adopted_in_flight,
        pre.reclean_chars,
        commit_started.elapsed().as_millis(),
        pre.total_llm_ms,
    ));

    let model_used = if pre.model_used.is_empty() {
        "语音分段整理".to_string()
    } else {
        pre.model_used
    };
    let log_entry = ConversionLogEntry {
        mode_label: "按住说话".to_string(),
        template_label: llm::punctuation_style_label(punctuation_style).to_string(),
        model: model_used,
        duration_ms: Some(pre.total_llm_ms),
        raw_text: raw_trimmed,
        polished_text: final_text.clone(),
        delivery_status: delivery,
        app_context: finish.initial_app_context.clone().unwrap_or_default(),
    };
    let log_path = state
        .repo
        .append_conversion_log(&app, log_scope, &log_entry, true)
        .map(|(p, _)| p);

    let cleaned_for_observe = final_text.clone();
    let initial_hwnd = finish.initial_hwnd;
    let total_llm_ms = pre.total_llm_ms;
    let committed_active = state.dictation.operations.finish(token, || {
        let updated_ctx = state.dictation.push_valid_context(&final_text, initial_hwnd);
        let _ = state.bus.write_runtime(|rt| {
            rt.polished_text = final_text;
            rt.last_duration_ms = Some(total_llm_ms);
            rt.last_error = local_fallback_notice;
            rt.context_preview = updated_ctx;
            rt.phase = AppPhase::Idle;
            rt.active_trigger_mode = None;
            rt.partial_text.clear();
            if let Some(p) = log_path {
                rt.today_log_path = p;
            }
        });
        if copied_fallback {
            state.bus.schedule_overlay_toast_hide_for_op(
                &app,
                serde_json::json!({ "kind": "copied_to_clipboard" }),
                1800,
                op_id,
            );
        } else {
            state.bus.schedule_overlay_toast_hide_for_op(
                &app,
                serde_json::json!({ "kind": "inserted_ok" }),
                950,
                op_id,
            );
        }
        state.bus.emit_snapshot(&app);
    });

    if committed_active && delivered_into_field && !token.is_aborted() {
        state.edit_learning.start_observation(
            app.clone(),
            log_scope,
            cleaned_for_observe,
            finish.initial_app_context.clone(),
            token.clone(),
        );
    }

    true
}

fn join_utterance(committed: &[String], partial: &str) -> String {
    let mut combined = committed.join("");
    if !partial.is_empty() {
        if !combined.is_empty()
            && combined
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            && partial
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            combined.push(' ');
        }
        combined.push_str(partial);
    }
    combined
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stitch_polished_chunks_handles_cjk_ascii_lists_and_punctuation_styles() {
        assert_eq!(
            stitch_polished_chunks(
                &["  ".to_string(), "今天先看日志，".to_string(), "明天再发布。".to_string()],
                PunctuationStyle::Smart
            ),
            "今天先看日志，明天再发布。"
        );
        assert_eq!(
            stitch_polished_chunks(
                &["We use Rust".to_string(), "Cargo build.".to_string()],
                PunctuationStyle::Smart
            ),
            "We use Rust Cargo build."
        );
        assert_eq!(
            stitch_polished_chunks(
                &["1. 先修复热键".to_string(), "2. 再压缩日志".to_string()],
                PunctuationStyle::Smart
            ),
            "1. 先修复热键\n2. 再压缩日志"
        );
        assert_eq!(
            stitch_polished_chunks(
                &["第一句完成，".to_string(), "第二句也好了。".to_string()],
                PunctuationStyle::CasualNoPeriod
            ),
            "第一句完成，第二句也好了"
        );
        assert_eq!(
            stitch_polished_chunks(
                &["你好，世界。".to_string(), "测试完成！".to_string()],
                PunctuationStyle::RawNoPunct
            ),
            "你好世界测试完成"
        );
    }

    #[test]
    fn dynamic_asr_timeout_and_live_progress_recovery_preserve_long_utterances() {
        assert_eq!(compute_asr_join_timeout_secs(AsrEngineMode::SenseVoice, 2_000), 10);
        assert_eq!(compute_asr_join_timeout_secs(AsrEngineMode::Qwen3Asr06B, 30_000), 35);
        assert_eq!(compute_asr_join_timeout_secs(AsrEngineMode::Qwen3Asr17B, 30_000), 48);

        let mut progress = LiveUtteranceProgress {
            live_draft: "language Chinese<asr_text>前面两句话在这里，后面最后一句也要完整保留下来。".to_string(),
            pipelined_segments: vec!["前面两句话在这里，".to_string()],
            ..LiveUtteranceProgress::default()
        };
        assert_eq!(
            progress.recover_hold_text("前面"),
            "前面两句话在这里，后面最后一句也要完整保留下来。"
        );

        progress.live_draft.clear();
        assert_eq!(progress.recover_hold_text("前面"), "前面两句话在这里，");
    }
}
