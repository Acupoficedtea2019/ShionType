use super::bus::{AppEventBus, AppSnapshot};
use crate::audio::{AudioRecorder, AudioStopResult};
use crate::domain::{
    AppPhase, AsrEngineMode, ConversionLogEntry, DraftSegment, EngineSource, InputMode,
    PolishTemplate, PunctuationStyle, RecordScope, TriggerMode, WorkerFinish,
};
use crate::llm::PolishResult;
use crate::pipeline::{PipelineMode, PipelineOutcome, TextPipeline, UtteranceCtx};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use crate::domain::MeetingMode;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use crate::platform::HotkeyAction;
use crate::{asr, llm, platform, storage, whisper_server};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const CONTEXT_TTL_SECS: u64 = 45;
const CONTEXT_MAX_CHARS: usize = 60;
const CONTEXT_SKIP_RAW_CHARS: usize = 45;

struct PolishingPhaseGuard {
    app: AppHandle,
}

impl Drop for PolishingPhaseGuard {
    fn drop(&mut self) {
        let st = self.app.state::<super::AppState>();
        let should_reset = st
            .bus
            .write_runtime(|rt| {
                if rt.phase == AppPhase::Polishing {
                    rt.phase = AppPhase::Idle;
                    rt.active_trigger_mode = None;
                    rt.partial_text.clear();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if should_reset {
            st.bus
                .append_diag("[dictation] PolishingPhaseGuard forced reset to Idle");
            st.bus.emit_snapshot(&self.app);
            st.bus.hide_overlay(&self.app);
        }
    }
}

pub struct DictationService {
    recorder: Mutex<Option<AudioRecorder>>,
    asr_worker: Mutex<Option<std::thread::JoinHandle<WorkerFinish>>>,
    recent_context: Mutex<(String, Option<Instant>, isize)>,
    toggle_session_active: Arc<AtomicBool>,
    cancel_listening: Arc<AtomicBool>,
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
            cancel_listening: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_listening(&self) -> bool {
        self.recorder
            .lock()
            .ok()
            .is_some_and(|g| g.is_some())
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

    pub fn begin_listening(
        &self,
        app: &AppHandle,
        trigger_mode: TriggerMode,
    ) -> Result<AppSnapshot, String> {
        let state = app.state::<super::AppState>();
        state.bus.mark_user_activity();

        {
            let rec_guard = self
                .recorder
                .lock()
                .map_err(|_| "recorder lock poisoned".to_string())?;
            if rec_guard.is_some() {
                return state.bus.snapshot();
            }
        }

        let forced_mode = match trigger_mode {
            TriggerMode::Review => InputMode::Review,
            TriggerMode::Hold | TriggerMode::Toggle => InputMode::Quick,
        };

        self.cancel_listening.store(false, Ordering::SeqCst);
        self.toggle_session_active
            .store(trigger_mode == TriggerMode::Toggle, Ordering::SeqCst);

        let initial_hwnd = platform::get_foreground_hwnd();
        let initial_app_context = platform::get_foreground_window_context();
        let (
            selected_mic,
            asr_dir,
            asr_lang,
            mode,
            inline_override,
            asr_engine_mode,
            whisper_ready,
            whisper_url,
            hotwords,
        ) = state.bus.write_runtime(|rt| {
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
            (
                rt.config.selected_mic.clone(),
                rt.config.asr_model_dir.clone(),
                rt.config.asr_language.clone(),
                forced_mode,
                rt.config.inline_override_experimental,
                rt.config.asr_engine_mode,
                rt.whisper_ready,
                rt.config.whisper_server_url.clone(),
                rt.config.hotwords.clone(),
            )
        })?;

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

        let asr_ready_on_disk = asr::check_asr_models_for_mode(&asr_dir, asr_engine_mode).ready
            || state.engines.has_loaded_asr();
        if !asr_ready_on_disk {
            self.toggle_session_active.store(false, Ordering::SeqCst);
            let _ = state.bus.write_runtime(|rt| {
                rt.active_trigger_mode = None;
            });
            return Err("语音识别模型（ASR）未就绪，请先在「模型引擎」中下载或检查模型目录".to_string());
        }

        #[cfg(target_os = "macos")]
        {
            match platform::microphone_permission_status() {
                "not_determined" => {
                    platform::request_microphone_permission();
                    self.toggle_session_active.store(false, Ordering::SeqCst);
                    let _ = state.bus.write_runtime(|rt| {
                        rt.active_trigger_mode = None;
                    });
                    return Err(
                        "已弹出 macOS 麦克风权限请求，请在系统弹窗中点击「允许」后再次尝试".to_string(),
                    );
                }
                "denied" | "restricted" => {
                    self.toggle_session_active.store(false, Ordering::SeqCst);
                    let _ = state.bus.write_runtime(|rt| {
                        rt.active_trigger_mode = None;
                    });
                    return Err(
                        "macOS 未授予 ShionType 麦克风权限，请在「系统设置 → 隐私与安全性 → 麦克风」中勾选 ShionType（覆盖更新后请先点「-」移除旧条目再重新添加）".to_string(),
                    );
                }
                _ => {}
            }
        }

        let qwen3_hw_csv = asr::build_qwen3_hotwords_csv(&hotwords);
        let (tx, rx) = mpsc::channel::<Vec<f32>>();

        let recorder = match AudioRecorder::start(app.clone(), selected_mic, Some(tx)) {
            Ok(rec) => rec,
            Err(err) => {
                self.toggle_session_active.store(false, Ordering::SeqCst);
                let _ = state.bus.write_runtime(|rt| {
                    rt.active_trigger_mode = None;
                });
                if cfg!(target_os = "macos") && !err.contains("麦克风") {
                    return Err(format!(
                        "{err}（请检查 系统设置 → 隐私与安全性 → 麦克风 是否已放行 ShionType）"
                    ));
                }
                return Err(err);
            }
        };

        {
            let mut rec_guard = self
                .recorder
                .lock()
                .map_err(|_| "recorder lock poisoned".to_string())?;
            *rec_guard = Some(recorder);
        }

        let app_clone = app.clone();
        let cancel_flag = Arc::clone(&self.cancel_listening);
        let toggle_flag = Arc::clone(&self.toggle_session_active);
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
                return WorkerFinish {
                    final_raw_text: String::new(),
                    typed_in_dialog: String::new(),
                    initial_hwnd,
                    initial_app_context,
                };
            };

            if trigger_mode == TriggerMode::Toggle {
                let (seg_tx, mut seg_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                let consumer_app = app_clone.clone();
                let toggle_app_ctx = initial_app_context.clone();
                tauri::async_runtime::spawn(async move {
                    let _toggle_guard = PolishingPhaseGuard {
                        app: consumer_app.clone(),
                    };
                    while let Some(seg_text) = seg_rx.recv().await {
                        let st_c = consumer_app.state::<super::AppState>();
                        if st_c.dictation.cancel_listening.load(Ordering::SeqCst) {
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
                        )
                        .await;
                    }
                    let st = consumer_app.state::<super::AppState>();
                    st.dictation
                        .toggle_session_active
                        .store(false, Ordering::SeqCst);
                    let _ = st.bus.write_runtime(|rt| {
                        rt.phase = AppPhase::Idle;
                        rt.active_trigger_mode = None;
                        rt.partial_text.clear();
                    });
                    st.bus.emit_snapshot(&consumer_app);
                    st.bus.hide_overlay(&consumer_app);
                });

                let mut session = asr_eng.create_continuous_session_with_options(
                    whisper_pass2.clone(),
                    qwen3_hw_csv.clone(),
                );
                let mut last_emitted = String::new();
                while let Ok(chunk) = rx.recv() {
                    if cancel_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let step = session.accept_samples(&chunk);
                    for seg in step.committed_segments {
                        let _ = seg_tx.send(seg);
                    }
                    if step.live_draft != last_emitted {
                        last_emitted = step.live_draft.clone();
                        let st = app_clone.state::<super::AppState>();
                        let _ = st.bus.write_runtime(|rt| {
                            rt.partial_text = step.live_draft;
                        });
                        st.bus.emit_snapshot(&app_clone);
                    }
                }

                let cancelled = cancel_flag.load(Ordering::SeqCst);
                if !cancelled {
                    let st = app_clone.state::<super::AppState>();
                    let _ = st.bus.write_runtime(|rt| {
                        rt.phase = AppPhase::Polishing;
                    });
                    st.bus.emit_snapshot(&app_clone);
                    st.bus.append_diag("[dictation] toggle_finish_tail_start");
                    if let Some(tail) = session.finish_tail() {
                        let _ = seg_tx.send(tail);
                    }
                    st.bus.append_diag("[dictation] toggle_finish_tail_done");
                }
                drop(seg_tx);
                let _ = toggle_flag;

                return WorkerFinish {
                    final_raw_text: String::new(),
                    typed_in_dialog: "__TOGGLE_HANDLED__".to_string(),
                    initial_hwnd,
                    initial_app_context,
                };
            }

            if mode == InputMode::Quick {
                platform::reset_cursor_disturbed();
                let can_inline_stream = inline_override && platform::has_editable_focus();
                let mut session = asr_eng
                    .create_quick_session_with_options(whisper_pass2.clone(), qwen3_hw_csv.clone());
                let mut last_emitted = String::new();
                let mut typed_in_dialog = String::new();

                while let Ok(chunk) = rx.recv() {
                    if cancel_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let draft = session.accept_samples(&chunk);
                    if draft != last_emitted {
                        last_emitted = draft.clone();

                        if can_inline_stream
                            && !draft.is_empty()
                            && !platform::is_cursor_disturbed()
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

                        let st = app_clone.state::<super::AppState>();
                        let _ = st.bus.write_runtime(|rt| {
                            rt.partial_text = draft;
                        });
                        st.bus.emit_snapshot(&app_clone);
                    }
                }

                let cancelled = cancel_flag.load(Ordering::SeqCst);
                let final_raw_text = if cancelled {
                    String::new()
                } else {
                    session.finish_pass2()
                };
                if !cancelled {
                    let st = app_clone.state::<super::AppState>();
                    let _ = st.bus.write_runtime(|rt| {
                        if !final_raw_text.is_empty() {
                            rt.partial_text = final_raw_text.clone();
                        }
                    });
                    st.bus.emit_snapshot(&app_clone);
                }

                return WorkerFinish {
                    final_raw_text,
                    typed_in_dialog,
                    initial_hwnd,
                    initial_app_context,
                };
            }

            let mut session = asr_eng.create_review_session();
            let mut committed_list: Vec<String> = Vec::new();
            let mut last_emitted = String::new();
            let mut total_samples: u64 = 0;
            let mut utterance_start_ms: u64 = 0;

            while let Ok(chunk) = rx.recv() {
                total_samples += chunk.len() as u64;
                let current_ms = (total_samples * 1000) / 16_000;
                let step = session.accept_samples(&chunk);

                if let Some(sentence) = step.committed {
                    committed_list.push(sentence.clone());
                    let st = app_clone.state::<super::AppState>();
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
                    utterance_start_ms = current_ms;
                }

                let display = join_utterance(&committed_list, &step.partial);
                if display != last_emitted {
                    last_emitted = display.clone();
                    let st = app_clone.state::<super::AppState>();
                    let _ = st.bus.write_runtime(|rt| {
                        rt.partial_text = display;
                    });
                    st.bus.emit_snapshot(&app_clone);
                }
            }

            let tail_text = session.finish().unwrap_or_default();
            if !tail_text.is_empty() {
                committed_list.push(tail_text.clone());
                let st = app_clone.state::<super::AppState>();
                let current_ms = (total_samples * 1000) / 16_000;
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
            }

            let full_text = committed_list.join("");
            let st = app_clone.state::<super::AppState>();
            let _ = st.bus.write_runtime(|rt| {
                rt.partial_text = full_text.clone();
            });
            st.bus.emit_snapshot(&app_clone);

            WorkerFinish {
                final_raw_text: full_text,
                typed_in_dialog: String::new(),
                initial_hwnd,
                initial_app_context,
            }
        });

        if let Ok(mut worker_guard) = self.asr_worker.lock() {
            *worker_guard = Some(worker);
        }

        let snapshot = state.bus.write_runtime(|rt| {
            rt.phase = AppPhase::Listening;
            rt.snapshot()
        })?;

        if mode == InputMode::Quick {
            state.bus.show_overlay(app, true);
        }
        let _ = app.emit("state-changed", &snapshot);
        Ok(snapshot)
    }

    pub fn cancel_listening(&self, app: &AppHandle) -> Result<AudioStopResult, String> {
        let state = app.state::<super::AppState>();
        self.cancel_listening.store(true, Ordering::SeqCst);
        self.toggle_session_active.store(false, Ordering::SeqCst);

        let recorder = {
            let mut rec_guard = self
                .recorder
                .lock()
                .map_err(|_| "recorder lock poisoned".to_string())?;
            rec_guard.take()
        };
        let result = match recorder {
            Some(rec) => rec.stop(),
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
            .and_then(|h| h.join().ok())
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

        let _ = state.bus.write_runtime(|rt| {
            rt.phase = AppPhase::Idle;
            rt.active_trigger_mode = None;
            rt.partial_text.clear();
        });
        state.bus.emit_snapshot(app);
        state.bus.hide_overlay(app);
        Ok(result)
    }

    pub fn finish_listening(
        &self,
        app: &AppHandle,
        auto_polish_and_paste: bool,
    ) -> Result<AudioStopResult, String> {
        let state = app.state::<super::AppState>();
        self.toggle_session_active.store(false, Ordering::SeqCst);

        let recorder = {
            let mut rec_guard = self
                .recorder
                .lock()
                .map_err(|_| "recorder lock poisoned".to_string())?;
            rec_guard.take()
        };

        let worker = {
            let mut worker_guard = self
                .asr_worker
                .lock()
                .map_err(|_| "asr worker lock poisoned".to_string())?;
            worker_guard.take()
        };

        if recorder.is_none() && worker.is_none() {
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

        if auto_polish_and_paste
            && mode == InputMode::Quick
            && active_trigger != Some(TriggerMode::Toggle)
        {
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
        }

        if mode == InputMode::Quick && auto_polish_and_paste {
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                let _phase_guard = PolishingPhaseGuard {
                    app: app_clone.clone(),
                };
                let st_inner = app_clone.state::<super::AppState>();
                st_inner.bus.append_diag("[dictation] 1_asr_join_start");
                let join_started = Instant::now();
                let asr_timeout_secs = match asr_mode {
                    AsrEngineMode::SenseVoice => 6,
                    _ => 12,
                };
                let finish = match worker {
                    Some(h) => match tokio::time::timeout(
                        Duration::from_secs(asr_timeout_secs),
                        tauri::async_runtime::spawn_blocking(move || h.join().ok()),
                    )
                    .await
                    {
                        Ok(joined) => joined.ok().flatten().unwrap_or(WorkerFinish {
                            final_raw_text: String::new(),
                            typed_in_dialog: String::new(),
                            initial_hwnd: 0,
                            initial_app_context: None,
                        }),
                        Err(_) => {
                            let draft_chars = draft_backup.chars().count();
                            st_inner.bus.append_diag(&format!(
                                "[dictation] WARN 2_asr_join_timeout ({asr_timeout_secs}s) fallback_draft_chars={draft_chars}"
                            ));
                            st_inner.engines.invalidate_asr();
                            WorkerFinish {
                                final_raw_text: draft_backup,
                                typed_in_dialog: String::new(),
                                initial_hwnd: 0,
                                initial_app_context: None,
                            }
                        }
                    },
                    None => WorkerFinish {
                        final_raw_text: String::new(),
                        typed_in_dialog: String::new(),
                        initial_hwnd: 0,
                        initial_app_context: None,
                    },
                };
                let asr_join_ms = join_started.elapsed().as_millis();

                if finish.typed_in_dialog == "__TOGGLE_HANDLED__" {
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
                    st_inner.dictation.report_listening_start_error(
                        &app_clone,
                        &st_inner.bus,
                        "麦克风未采集到有效声音信号，请检查 macOS 麦克风权限或在「语音输入 → 麦克风」中切换输入设备".to_string(),
                    );
                    return;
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
                )
                .await;
            });

            return Ok(result);
        }

        let finish = worker
            .and_then(|h| h.join().ok())
            .unwrap_or(WorkerFinish {
                final_raw_text: String::new(),
                typed_in_dialog: String::new(),
                initial_hwnd: 0,
                initial_app_context: None,
            });

        if finish.typed_in_dialog == "__TOGGLE_HANDLED__" {
            return Ok(result);
        }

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
        state.bus.hide_overlay(app);
        Ok(result)
    }

    pub async fn toggle_manual_listening(&self, app: AppHandle) -> Result<AppSnapshot, String> {
        let app_clone = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let state = app_clone.state::<super::AppState>();
            if state.dictation.is_listening() {
                let is_quick = state
                    .bus
                    .read_runtime(|rt| rt.config.mode == InputMode::Quick)
                    .unwrap_or(true);
                state.dictation.finish_listening(&app_clone, is_quick)?;
                return state.bus.snapshot();
            }
            let is_polishing = state
                .bus
                .read_runtime(|rt| rt.phase == AppPhase::Polishing)
                .unwrap_or(false);
            if is_polishing {
                state.dictation.cancel_listening(&app_clone)?;
                return state.bus.snapshot();
            }
            match state.dictation.begin_listening(&app_clone, TriggerMode::Hold) {
                Ok(snap) => Ok(snap),
                Err(err) => {
                    state
                        .dictation
                        .report_listening_start_error(&app_clone, &state.bus, err.clone());
                    Err(err)
                }
            }
        })
        .await
        .map_err(|e| format!("toggle manual listening task failed: {e}"))?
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
                ..
            } => {
                let entry = ConversionLogEntry {
                    mode_label: "诊断工作台".to_string(),
                    template_label,
                    model: model_attempted,
                    duration_ms: None,
                    raw_text: raw_text.clone(),
                    polished_text: String::new(),
                    delivery_status: format!("整理失败: {error}"),
                    app_context: String::new(),
                };
                (Err(error), entry)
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
                    delivery_status: format!("整理失败: {err}"),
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
    pub fn handle_quick_hotkey_toggle(&self, app: &AppHandle) {
        if self.is_listening() {
            let _ = self.finish_listening(app, true);
        } else {
            let _ = self.begin_listening(app, TriggerMode::Toggle);
        }
    }

    pub fn handle_tray_toggle_dictation(&self, app: &AppHandle) {
        let state = app.state::<super::AppState>();
        if self.is_listening() {
            let is_quick = state
                .bus
                .read_runtime(|rt| rt.config.mode == InputMode::Quick)
                .unwrap_or(true);
            let _ = self.finish_listening(app, is_quick);
        } else if state
            .bus
            .read_runtime(|rt| rt.phase == AppPhase::Polishing)
            .unwrap_or(false)
        {
            let _ = self.cancel_listening(app);
        } else if let Err(err) = self.begin_listening(app, TriggerMode::Hold) {
            self.report_listening_start_error(app, &state.bus, err);
        }
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub fn handle_hotkey_action(&self, app: &AppHandle, action: HotkeyAction) {
        let st = app.state::<super::AppState>();
        match action {
            HotkeyAction::HoldDown => {
                if let Err(err) = self.begin_listening(app, TriggerMode::Hold) {
                    self.report_listening_start_error(app, &st.bus, err);
                }
            }
            HotkeyAction::HoldUp => {
                let _ = self.finish_listening(app, true);
            }
            HotkeyAction::ToggleTrigger => {
                if self.toggle_session_active.swap(false, Ordering::SeqCst) {
                    let _ = self.finish_listening(app, true);
                } else if let Err(err) = self.begin_listening(app, TriggerMode::Toggle) {
                    self.report_listening_start_error(app, &st.bus, err);
                }
            }
            HotkeyAction::ToggleConfirmEnd => {
                if self.toggle_session_active.swap(false, Ordering::SeqCst) {
                    let _ = self.finish_listening(app, true);
                }
            }
            HotkeyAction::CancelListening => {
                let _ = self.cancel_listening(app);
            }
            HotkeyAction::ReviewToggle => {
                self.handle_review_hotkey(app, &st.bus);
            }
            HotkeyAction::MeetingOfflineToggle => {
                st.meeting.handle_meeting_hotkey(app, MeetingMode::OfflineMic);
            }
            HotkeyAction::MeetingOnlineToggle => {
                st.meeting.handle_meeting_hotkey(app, MeetingMode::OnlineDual);
            }
            HotkeyAction::Captured(binding) => {
                let _ = app.emit("hotkey-captured", binding);
            }
            HotkeyAction::CapturePreview(mods) => {
                let _ = app.emit("hotkey-capture-preview", mods);
            }
            HotkeyAction::CaptureCancelled => {
                let _ = app.emit("hotkey-capture-cancelled", ());
            }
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
) {
    let raw_trimmed = raw_text.trim().to_string();
    let state = app.state::<super::AppState>();

    if raw_trimmed.is_empty() || llm::is_pure_filler(&raw_trimmed) {
        if inline_override && !typed_in_dialog.is_empty() {
            let typed = typed_in_dialog.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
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
            })
            .await;
        }
        if finish_session {
            let _ = state.bus.write_runtime(|rt| {
                rt.phase = AppPhase::Idle;
                rt.active_trigger_mode = None;
                rt.partial_text.clear();
            });
            state.bus.emit_snapshot(&app);
            state.bus.hide_overlay(&app);
        }
        return;
    }

    let Ok((
        endpoint,
        system_prompts,
        hotwords,
        snippets,
        punctuation_style,
        configured_template,
        smart_calc_enabled,
        smart_voice_commands_enabled,
        weather_enabled,
        use_unicode,
        delay_ms,
        prev_ctx_str,
    )) = state.bus.write_runtime(|rt| {
        if finish_session {
            rt.phase = AppPhase::Polishing;
            rt.partial_text = raw_trimmed.clone();
        }
        let ep = llm::resolve_active_endpoint(&rt.config);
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
            rt.config.weather_enabled,
            rt.config.use_unicode_typing,
            rt.config.paste_restore_delay_ms,
            state
                .dictation
                .read_valid_context(initial_hwnd, raw_trimmed.chars().count()),
        )
    })
    else {
        if finish_session {
            state.bus.hide_overlay(&app);
        }
        return;
    };

    let model = endpoint.model.clone();
    let is_cloud_ep = endpoint.is_cloud;
    let log_scope = RecordScope::from_engine_source(if is_cloud_ep {
        EngineSource::Cloud
    } else {
        EngineSource::Local
    });
    let mem_store_snap = state.repo.snapshot_personal_memory(log_scope);
    let weather_snap = state.repo.weather_snapshot();
    if finish_session {
        state.bus.emit_snapshot(&app);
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
    );

    match TextPipeline::run(&mut ctx).await {
        PipelineOutcome::EmptyOrFiller => {
            if finish_session {
                let _ = state.bus.write_runtime(|rt| {
                    rt.phase = AppPhase::Idle;
                    rt.active_trigger_mode = None;
                    rt.partial_text.clear();
                });
                state.bus.emit_snapshot(&app);
                state.bus.hide_overlay(&app);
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

            let mut copied_fallback = false;
            let cleaned_was_empty = cleaned_text.is_empty();
            let delivery = if cleaned_was_empty {
                "整理后为空跳过".to_string()
            } else {
                let text_to_commit = cleaned_text.clone();
                let typed_draft = typed_in_dialog.clone();
                let sleep_ms = if finish_session { 35 } else { 15 };
                match tokio::time::timeout(
                    Duration::from_secs(8),
                    tauri::async_runtime::spawn_blocking(
                        move || -> Result<(&'static str, bool), String> {
                            std::thread::sleep(Duration::from_millis(sleep_ms));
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
                                        platform::copy_text_to_clipboard(&text_to_commit)?;
                                        Ok(("光标变动 · 已复制到剪贴板", true))
                                    }
                                }
                            } else if !platform::has_editable_focus() {
                                platform::copy_text_to_clipboard(&text_to_commit)?;
                                Ok(("无输入框 · 已复制到剪贴板", true))
                            } else {
                                match platform::inject_text_streaming(
                                    &text_to_commit,
                                    use_unicode,
                                    delay_ms,
                                ) {
                                    Ok(method) => Ok((method, false)),
                                    Err(_) => {
                                        platform::copy_text_to_clipboard(&text_to_commit)?;
                                        Ok(("上屏受阻 · 已复制到剪贴板", true))
                                    }
                                }
                            }
                        },
                    ),
                )
                .await
                {
                    Ok(Ok(Ok((method, is_fallback)))) => {
                        copied_fallback = is_fallback;
                        if snippet_used {
                            format!("口令展开 · {method}")
                        } else {
                            method.to_string()
                        }
                    }
                    Ok(Ok(Err(e))) => format!("上屏失败: {e}"),
                    Ok(Err(e)) => format!("上屏任务异常: {e}"),
                    Err(_) => "上屏超时".to_string(),
                }
            };

            let updated_ctx = state
                .dictation
                .push_valid_context(&cleaned_text, initial_hwnd);
            let cleaned_chars = cleaned_text.chars().count();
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
                state.bus.hide_overlay(&app);
            } else if copied_fallback {
                state.bus.schedule_overlay_toast_hide(
                    &app,
                    serde_json::json!({ "kind": "copied_to_clipboard" }),
                    1800,
                );
                state.bus.emit_snapshot(&app);
            } else if finish_session {
                state.bus.schedule_overlay_toast_hide(
                    &app,
                    serde_json::json!({ "kind": "inserted_ok" }),
                    950,
                );
                state.bus.emit_snapshot(&app);
            } else {
                state.bus.emit_snapshot(&app);
            }
        }
        PipelineOutcome::Failed {
            error,
            template_label,
            diag_notes,
            ..
        } => {
            for note in diag_notes {
                state.bus.append_diag(&note);
            }
            let err_for_toast = error.clone();
            let log_entry = ConversionLogEntry {
                mode_label: mode_label.to_string(),
                template_label,
                model,
                duration_ms: None,
                raw_text: raw_trimmed,
                polished_text: String::new(),
                delivery_status: format!("整理失败: {error}"),
                app_context: app_context.clone().unwrap_or_default(),
            };
            let _ = state
                .repo
                .append_conversion_log(&app, log_scope, &log_entry, false);

            let _ = state.bus.write_runtime(|rt| {
                rt.last_error = Some(error);
                if finish_session {
                    rt.phase = AppPhase::Idle;
                    rt.active_trigger_mode = None;
                    rt.partial_text.clear();
                }
            });
            if finish_session {
                state.bus.schedule_overlay_toast_hide(
                    &app,
                    serde_json::json!({ "kind": "error", "message": err_for_toast }),
                    1600,
                );
            }
            state.bus.emit_snapshot(&app);
        }
    }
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

fn trailing_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    text.chars().skip(count - max_chars).collect()
}
