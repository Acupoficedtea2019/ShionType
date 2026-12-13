mod asr;
mod audio;
mod extensions;
mod installer;
mod llm;
mod llm_server;
mod platform;
mod state;
mod storage;

use asr::{AsrModelStatus, StreamingAsrEngine};
use audio::{AudioDeviceInfo, AudioRecorder, AudioStopResult};
use llm::{LlmHealthStatus, PolishResult};
use llm_server::LlamaServerHandle;
use platform::HotkeyAction;
use state::{
    AppConfig, AppPhase, AppSnapshot, AppState, DownloadMirror, DraftSegment, InputMode,
    LlmBackend, PolishTemplate, PunctuationStyle, TriggerMode, WorkerFinish,
};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::Instant;
use storage::{ConversionLogEntry, GlossaryImportResult, GlossaryImportTarget};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

fn emit_snapshot(app: &AppHandle, state: &AppState) {
    if let Ok(guard) = state.runtime.lock() {
        let _ = app.emit("state-changed", guard.snapshot());
    }
}

fn show_overlay(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = platform::configure_overlay_window(&win);
        let _ = win.show();
    }
}

fn hide_overlay_win(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.hide();
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn ensure_asr_loaded(
    app: &AppHandle,
    asr_dir: &str,
    asr_language: &str,
) -> Option<Arc<StreamingAsrEngine>> {
    let norm_lang = asr::normalize_asr_language(asr_language);
    let state = app.state::<AppState>();
    if let Ok(guard) = state.asr_engine.lock() {
        if let Some(ref existing) = *guard {
            if existing.language == norm_lang {
                return Some(Arc::clone(existing));
            }
        }
    }

    if !asr::check_asr_models(asr_dir).ready {
        return None;
    }

    match StreamingAsrEngine::load(asr_dir, norm_lang) {
        Ok(engine) => {
            let arc = Arc::new(engine);
            if let Ok(mut guard) = state.asr_engine.lock() {
                *guard = Some(Arc::clone(&arc));
            }
            if let Ok(mut rt) = state.runtime.lock() {
                rt.asr_loaded = true;
            }
            emit_snapshot(app, &state);
            Some(arc)
        }
        Err(err) => {
            if let Ok(mut rt) = state.runtime.lock() {
                rt.last_error = Some(err);
            }
            emit_snapshot(app, &state);
            None
        }
    }
}

fn join_utterance(committed: &[String], partial: &str) -> String {
    let mut combined = committed.join("");
    if !partial.is_empty() {
        if !combined.is_empty()
            && combined.chars().last().is_some_and(|c| c.is_ascii_alphanumeric())
            && partial.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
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

const CONTEXT_TTL_SECS: u64 = 180;
const CONTEXT_MAX_CHARS: usize = 100;

fn read_valid_context(state: &AppState) -> String {
    if let Ok(mut guard) = state.recent_context.lock() {
        let (ref mut text, ref mut updated_at) = *guard;
        if let Some(ts) = *updated_at {
            if ts.elapsed().as_secs() > CONTEXT_TTL_SECS {
                text.clear();
                *updated_at = None;
            }
        }
        return text.clone();
    }
    String::new()
}

fn push_valid_context(state: &AppState, cleaned: &str) -> String {
    if cleaned.trim().is_empty() {
        return read_valid_context(state);
    }
    if let Ok(mut guard) = state.recent_context.lock() {
        let (ref mut text, ref mut updated_at) = *guard;
        if let Some(ts) = *updated_at {
            if ts.elapsed().as_secs() > CONTEXT_TTL_SECS {
                text.clear();
            }
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(cleaned.trim());
        *text = trailing_chars(text, CONTEXT_MAX_CHARS);
        *updated_at = Some(Instant::now());
        return text.clone();
    }
    String::new()
}

async fn commit_quick_segment(
    app: AppHandle,
    raw_text: String,
    typed_in_dialog: String,
    initial_hwnd: isize,
    inline_override: bool,
    mode_label: &str,
    finish_session: bool,
) {
    let raw_trimmed = raw_text.trim().to_string();
    let state = app.state::<AppState>();

    if raw_trimmed.is_empty() || llm::is_pure_filler(&raw_trimmed) {
        if inline_override && !typed_in_dialog.is_empty() {
            let typed = typed_in_dialog.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                if initial_hwnd == 0 || platform::get_foreground_hwnd() == initial_hwnd {
                    let _ = platform::send_backspaces(typed.chars().count());
                }
            })
            .await;
        }
        if finish_session {
            if let Ok(mut rt) = state.runtime.lock() {
                rt.phase = AppPhase::Idle;
                rt.active_trigger_mode = None;
            }
            emit_snapshot(&app, &state);
            hide_overlay_win(&app);
        }
        return;
    }

    let (
        base_url,
        model,
        hotwords,
        snippets,
        punctuation_style,
        smart_calc_enabled,
        weather_enabled,
        use_unicode,
        delay_ms,
        logs_dir,
        prev_ctx_str,
    ) = {
        let mut rt = match state.runtime.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if finish_session {
            rt.phase = AppPhase::Polishing;
            rt.partial_text = raw_trimmed.clone();
        }
        (
            rt.config.llm_base_url.clone(),
            rt.config.llm_model.clone(),
            rt.config.hotwords.clone(),
            rt.config.snippets.clone(),
            rt.config.punctuation_style,
            rt.config.smart_calc_enabled,
            rt.config.weather_enabled,
            rt.config.use_unicode_typing,
            rt.config.paste_restore_delay_ms,
            state.logs_dir.clone(),
            read_valid_context(&state),
        )
    };
    let weather_snap = state.weather_cache.read().ok().and_then(|g| g.clone());
    if finish_session {
        emit_snapshot(&app, &state);
    }

    let prev_ctx = if prev_ctx_str.is_empty() {
        None
    } else {
        Some(prev_ctx_str.as_str())
    };

    enum SegmentOutcome {
        Ok {
            cleaned: String,
            duration_ms: Option<u64>,
            model_used: String,
            template_label: String,
            snippet_used: bool,
        },
        Err(String),
    }

    let outcome = if let Some(expanded) = llm::apply_voice_snippets(&raw_trimmed, &snippets) {
        let rendered = extensions::expand_dynamic_variables(&expanded, weather_snap.as_ref());
        SegmentOutcome::Ok {
            cleaned: rendered,
            duration_ms: Some(0),
            model_used: "常用语口令".to_string(),
            template_label: "口令展开".to_string(),
            snippet_used: true,
        }
    } else if let Some((dyn_text, dyn_label)) =
        extensions::try_builtin_dynamic_command(&raw_trimmed, weather_enabled, weather_snap.as_ref())
    {
        SegmentOutcome::Ok {
            cleaned: dyn_text,
            duration_ms: Some(0),
            model_used: "内置动态指令".to_string(),
            template_label: dyn_label.to_string(),
            snippet_used: true,
        }
    } else if let Some(calc_result) = if smart_calc_enabled {
        extensions::try_evaluate_trailing_calc(&raw_trimmed)
    } else {
        None
    } {
        SegmentOutcome::Ok {
            cleaned: calc_result,
            duration_ms: Some(0),
            model_used: "本地算式计算".to_string(),
            template_label: "算式补全".to_string(),
            snippet_used: true,
        }
    } else if punctuation_style == PunctuationStyle::RawNoPunct {
        SegmentOutcome::Ok {
            cleaned: llm::strip_all_punctuation(&raw_trimmed),
            duration_ms: Some(0),
            model_used: "SenseVoice-Small (直出)".to_string(),
            template_label: llm::punctuation_style_label(PunctuationStyle::RawNoPunct).to_string(),
            snippet_used: false,
        }
    } else {
        match llm::polish_text_with_style(
            &base_url,
            &model,
            PolishTemplate::QuickClean,
            punctuation_style,
            &hotwords,
            prev_ctx,
            &raw_trimmed,
        )
        .await
        {
            Ok(res) => {
                if let Some(expanded) = llm::apply_voice_snippets(&res.cleaned_text, &snippets) {
                    let rendered =
                        extensions::expand_dynamic_variables(&expanded, weather_snap.as_ref());
                    SegmentOutcome::Ok {
                        cleaned: rendered,
                        duration_ms: Some(res.duration_ms),
                        model_used: res.model,
                        template_label: "口令展开".to_string(),
                        snippet_used: true,
                    }
                } else if let Some((dyn_text, dyn_label)) = extensions::try_builtin_dynamic_command(
                    &res.cleaned_text,
                    weather_enabled,
                    weather_snap.as_ref(),
                ) {
                    SegmentOutcome::Ok {
                        cleaned: dyn_text,
                        duration_ms: Some(res.duration_ms),
                        model_used: res.model,
                        template_label: dyn_label.to_string(),
                        snippet_used: true,
                    }
                } else if let Some(calc_result) = if smart_calc_enabled {
                    extensions::try_evaluate_trailing_calc(&res.cleaned_text)
                } else {
                    None
                } {
                    SegmentOutcome::Ok {
                        cleaned: calc_result,
                        duration_ms: Some(res.duration_ms),
                        model_used: "本地算式计算".to_string(),
                        template_label: "算式补全".to_string(),
                        snippet_used: true,
                    }
                } else {
                    SegmentOutcome::Ok {
                        cleaned: res.cleaned_text,
                        duration_ms: Some(res.duration_ms),
                        model_used: res.model,
                        template_label: llm::punctuation_style_label(punctuation_style).to_string(),
                        snippet_used: false,
                    }
                }
            }
            Err(err) => SegmentOutcome::Err(err),
        }
    };

    match outcome {
        SegmentOutcome::Ok {
            cleaned,
            duration_ms,
            model_used,
            template_label,
            snippet_used,
        } => {
            if finish_session {
                hide_overlay_win(&app);
            }

            let delivery = if cleaned.is_empty() {
                "整理后为空跳过".to_string()
            } else {
                let text_to_commit = cleaned.clone();
                let typed_draft = typed_in_dialog.clone();
                let sleep_ms = if finish_session { 35 } else { 15 };
                match tauri::async_runtime::spawn_blocking(move || {
                    std::thread::sleep(std::time::Duration::from_millis(sleep_ms));
                    if inline_override && !typed_draft.is_empty() {
                        platform::replace_inline_draft_with_final(
                            &typed_draft,
                            &text_to_commit,
                            initial_hwnd,
                            use_unicode,
                            delay_ms,
                        )
                    } else {
                        platform::inject_text_streaming(&text_to_commit, use_unicode, delay_ms)
                    }
                })
                .await
                {
                    Ok(Ok(method)) => {
                        if snippet_used {
                            format!("口令展开 · {method}")
                        } else {
                            method.to_string()
                        }
                    }
                    Ok(Err(e)) => format!("上屏失败: {e}"),
                    Err(e) => format!("上屏任务异常: {e}"),
                }
            };

            let st = app.state::<AppState>();
            let updated_ctx = push_valid_context(&st, &cleaned);
            let log_entry = ConversionLogEntry {
                mode_label: mode_label.to_string(),
                template_label,
                model: model_used,
                duration_ms,
                raw_text: raw_trimmed,
                polished_text: cleaned.clone(),
                delivery_status: delivery,
            };
            let log_path = storage::append_daily_markdown_log(&logs_dir, &log_entry)
                .ok()
                .map(|p| p.to_string_lossy().to_string());

            if let Ok(mut rt) = st.runtime.lock() {
                rt.polished_text = cleaned;
                rt.last_duration_ms = duration_ms;
                rt.last_error = None;
                rt.context_preview = updated_ctx;
                if finish_session {
                    rt.phase = AppPhase::Idle;
                    rt.active_trigger_mode = None;
                }
                if let Some(p) = log_path {
                    rt.today_log_path = p;
                }
            }
            emit_snapshot(&app, &st);
        }
        SegmentOutcome::Err(err) => {
            if finish_session {
                hide_overlay_win(&app);
            }
            let log_entry = ConversionLogEntry {
                mode_label: mode_label.to_string(),
                template_label: llm::punctuation_style_label(punctuation_style).to_string(),
                model,
                duration_ms: None,
                raw_text: raw_trimmed,
                polished_text: String::new(),
                delivery_status: format!("整理失败: {err}"),
            };
            let _ = storage::append_daily_markdown_log(&logs_dir, &log_entry);

            let st = app.state::<AppState>();
            if let Ok(mut rt) = st.runtime.lock() {
                rt.last_error = Some(err);
                if finish_session {
                    rt.phase = AppPhase::Idle;
                    rt.active_trigger_mode = None;
                }
            }
            emit_snapshot(&app, &st);
        }
    }
}

fn begin_listening_internal(
    app: &AppHandle,
    trigger_mode: TriggerMode,
) -> Result<AppSnapshot, String> {
    let state = app.state::<AppState>();

    {
        let rec_guard = state
            .recorder
            .lock()
            .map_err(|_| "recorder lock poisoned".to_string())?;
        if rec_guard.is_some() {
            let rt = state
                .runtime
                .lock()
                .map_err(|_| "runtime lock poisoned".to_string())?;
            return Ok(rt.snapshot());
        }
    }

    let forced_mode = match trigger_mode {
        TriggerMode::Review => InputMode::Review,
        TriggerMode::Hold | TriggerMode::Toggle => InputMode::Quick,
    };

    state.cancel_listening.store(false, Ordering::SeqCst);
    state
        .toggle_session_active
        .store(trigger_mode == TriggerMode::Toggle, Ordering::SeqCst);

    let initial_hwnd = platform::get_foreground_hwnd();
    let (selected_mic, asr_dir, asr_lang, mode, inline_override) = {
        let mut rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.config.mode = forced_mode;
        rt.active_trigger_mode = Some(trigger_mode);
        rt.partial_text.clear();
        rt.last_error = None;
        if rt.active_session_id.is_none() || forced_mode == InputMode::Quick {
            rt.active_session_id = Some(chrono::Local::now().format("%Y%m%d-%H%M%S").to_string());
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
        )
    };

    let engine = ensure_asr_loaded(app, &asr_dir, &asr_lang);
    let (chunk_tx, chunk_rx) = if engine.is_some() {
        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };

    let recorder = match AudioRecorder::start(app.clone(), selected_mic, chunk_tx) {
        Ok(rec) => rec,
        Err(err) => {
            state.toggle_session_active.store(false, Ordering::SeqCst);
            if let Ok(mut rt) = state.runtime.lock() {
                rt.active_trigger_mode = None;
            }
            return Err(err);
        }
    };

    {
        let mut rec_guard = state
            .recorder
            .lock()
            .map_err(|_| "recorder lock poisoned".to_string())?;
        *rec_guard = Some(recorder);
    }

    if let (Some(asr_eng), Some(rx)) = (engine, chunk_rx) {
        let app_clone = app.clone();
        let worker = std::thread::spawn(move || {
            if trigger_mode == TriggerMode::Toggle {
                let (seg_tx, mut seg_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                let consumer_app = app_clone.clone();
                tauri::async_runtime::spawn(async move {
                    while let Some(seg_text) = seg_rx.recv().await {
                        if consumer_app
                            .state::<AppState>()
                            .cancel_listening
                            .load(Ordering::SeqCst)
                        {
                            break;
                        }
                        commit_quick_segment(
                            consumer_app.clone(),
                            seg_text,
                            String::new(),
                            initial_hwnd,
                            false,
                            "连续语音输入",
                            false,
                        )
                        .await;
                    }
                    let st = consumer_app.state::<AppState>();
                    st.toggle_session_active.store(false, Ordering::SeqCst);
                    hide_overlay_win(&consumer_app);
                    if let Ok(mut rt) = st.runtime.lock() {
                        rt.phase = AppPhase::Idle;
                        rt.active_trigger_mode = None;
                    }
                    emit_snapshot(&consumer_app, &st);
                });

                let mut session = asr_eng.create_continuous_session();
                let mut last_emitted = String::new();
                while let Ok(chunk) = rx.recv() {
                    if app_clone
                        .state::<AppState>()
                        .cancel_listening
                        .load(Ordering::SeqCst)
                    {
                        break;
                    }
                    let step = session.accept_samples(&chunk);
                    for seg in step.committed_segments {
                        let _ = seg_tx.send(seg);
                    }
                    if step.live_draft != last_emitted {
                        last_emitted = step.live_draft.clone();
                        let st = app_clone.state::<AppState>();
                        if let Ok(mut rt) = st.runtime.lock() {
                            rt.partial_text = step.live_draft;
                        }
                        emit_snapshot(&app_clone, &st);
                    }
                }

                let cancelled = app_clone
                    .state::<AppState>()
                    .cancel_listening
                    .load(Ordering::SeqCst);
                if !cancelled {
                    let st = app_clone.state::<AppState>();
                    if let Ok(mut rt) = st.runtime.lock() {
                        rt.phase = AppPhase::Polishing;
                    }
                    emit_snapshot(&app_clone, &st);
                    if let Some(tail) = session.finish_tail() {
                        let _ = seg_tx.send(tail);
                    }
                }
                drop(seg_tx);

                return WorkerFinish {
                    final_raw_text: String::new(),
                    typed_in_dialog: "__TOGGLE_HANDLED__".to_string(),
                    initial_hwnd,
                };
            }

            if mode == InputMode::Quick {
                let mut session = asr_eng.create_quick_session();
                let mut last_emitted = String::new();
                let mut typed_in_dialog = String::new();

                while let Ok(chunk) = rx.recv() {
                    if app_clone
                        .state::<AppState>()
                        .cancel_listening
                        .load(Ordering::SeqCst)
                    {
                        break;
                    }
                    let draft = session.accept_samples(&chunk);
                    if draft != last_emitted {
                        last_emitted = draft.clone();

                        if inline_override && !draft.is_empty() {
                            if let Some(delta) = draft.strip_prefix(&typed_in_dialog) {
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

                        let st = app_clone.state::<AppState>();
                        if let Ok(mut rt) = st.runtime.lock() {
                            rt.partial_text = draft;
                        }
                        emit_snapshot(&app_clone, &st);
                    }
                }

                let cancelled = app_clone
                    .state::<AppState>()
                    .cancel_listening
                    .load(Ordering::SeqCst);
                let final_raw_text = if cancelled {
                    String::new()
                } else {
                    session.finish_pass2()
                };
                let st = app_clone.state::<AppState>();
                if !cancelled {
                    if let Ok(mut rt) = st.runtime.lock() {
                        if !final_raw_text.is_empty() {
                            rt.partial_text = final_raw_text.clone();
                        }
                    }
                    emit_snapshot(&app_clone, &st);
                }

                return WorkerFinish {
                    final_raw_text,
                    typed_in_dialog,
                    initial_hwnd,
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
                    let st = app_clone.state::<AppState>();
                    let maybe_persist = {
                        let mut rt = st.runtime.lock().unwrap();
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
                        Some((session_id, seg))
                    };
                    if let Some((sid, seg)) = maybe_persist {
                        let _ = storage::append_draft_segment(&st.data_dir, &sid, &seg);
                    }
                    utterance_start_ms = current_ms;
                }

                let display = join_utterance(&committed_list, &step.partial);
                if display != last_emitted {
                    last_emitted = display.clone();
                    let st = app_clone.state::<AppState>();
                    if let Ok(mut rt) = st.runtime.lock() {
                        rt.partial_text = display;
                    }
                    emit_snapshot(&app_clone, &st);
                }
            }

            let tail_text = session.finish().unwrap_or_default();
            if !tail_text.is_empty() {
                committed_list.push(tail_text.clone());
                let st = app_clone.state::<AppState>();
                let current_ms = (total_samples * 1000) / 16_000;
                let maybe_persist = {
                    let mut rt = st.runtime.lock().unwrap();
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
                    Some((session_id, seg))
                };
                if let Some((sid, seg)) = maybe_persist {
                    let _ = storage::append_draft_segment(&st.data_dir, &sid, &seg);
                }
            }

            let full_text = committed_list.join("");
            let st = app_clone.state::<AppState>();
            if let Ok(mut rt) = st.runtime.lock() {
                rt.partial_text = full_text.clone();
            }
            emit_snapshot(&app_clone, &st);

            WorkerFinish {
                final_raw_text: full_text,
                typed_in_dialog: String::new(),
                initial_hwnd,
            }
        });

        if let Ok(mut worker_guard) = state.asr_worker.lock() {
            *worker_guard = Some(worker);
        }
    }

    let snapshot = {
        let mut rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.phase = AppPhase::Listening;
        rt.snapshot()
    };

    if mode == InputMode::Quick {
        show_overlay(app);
    }
    let _ = app.emit("state-changed", &snapshot);
    Ok(snapshot)
}

fn cancel_listening_internal(app: &AppHandle) -> Result<AudioStopResult, String> {
    let state = app.state::<AppState>();
    state.cancel_listening.store(true, Ordering::SeqCst);
    state.toggle_session_active.store(false, Ordering::SeqCst);

    let recorder = {
        let mut rec_guard = state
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
        },
    };

    let worker = {
        let mut worker_guard = state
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

    if let Ok(mut rt) = state.runtime.lock() {
        rt.phase = AppPhase::Idle;
        rt.active_trigger_mode = None;
        rt.partial_text.clear();
    }
    emit_snapshot(app, &state);
    hide_overlay_win(app);
    Ok(result)
}

fn finish_listening_internal(
    app: &AppHandle,
    auto_polish_and_paste: bool,
) -> Result<AudioStopResult, String> {
    let state = app.state::<AppState>();
    state.toggle_session_active.store(false, Ordering::SeqCst);

    let recorder = {
        let mut rec_guard = state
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
        },
    };

    let worker = {
        let mut worker_guard = state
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
        });

    if finish.typed_in_dialog == "__TOGGLE_HANDLED__" {
        return Ok(result);
    }

    let (mode, inline_override) = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        (rt.config.mode, rt.config.inline_override_experimental)
    };

    if mode != InputMode::Quick || !auto_polish_and_paste {
        if let Ok(mut rt) = state.runtime.lock() {
            if !finish.final_raw_text.is_empty() {
                rt.partial_text = finish.final_raw_text.clone();
            }
            rt.active_trigger_mode = None;
            rt.phase = if mode == InputMode::Review {
                AppPhase::Reviewing
            } else {
                AppPhase::Idle
            };
        }
        emit_snapshot(app, &state);
        return Ok(result);
    }

    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        commit_quick_segment(
            app_clone,
            finish.final_raw_text,
            finish.typed_in_dialog,
            finish.initial_hwnd,
            inline_override,
            "按住说话",
            true,
        )
        .await;
    });

    Ok(result)
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let guard = state
        .runtime
        .lock()
        .map_err(|_| "runtime state lock poisoned".to_string())?;
    Ok(guard.snapshot())
}

#[tauri::command]
fn set_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: InputMode,
) -> Result<AppSnapshot, String> {
    let snapshot = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        guard.config.mode = mode;
        storage::save_config(&state.data_dir, &guard.config)?;
        guard.snapshot()
    };
    let _ = app.emit("state-changed", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AppConfig,
) -> Result<AppSnapshot, String> {
    storage::save_config(&state.data_dir, &config)?;
    if let Ok(mut hk_guard) = state.hotkey_config.write() {
        *hk_guard = config.to_hotkey_runtime_config();
    }
    let (snapshot, need_reload_asr, asr_dir, asr_lang, weather_changed) = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        let changed = guard.config.asr_language != config.asr_language
            || guard.config.asr_model_dir != config.asr_model_dir;
        let w_changed = guard.config.weather_enabled != config.weather_enabled
            || guard.config.weather_city != config.weather_city;
        let dir = config.asr_model_dir.clone();
        let lang = config.asr_language.clone();
        guard.config = config;
        if changed {
            guard.asr_loaded = false;
        }
        (guard.snapshot(), changed, dir, lang, w_changed)
    };
    if need_reload_asr {
        if let Ok(mut guard) = state.asr_engine.lock() {
            *guard = None;
        }
        let reload_app = app.clone();
        std::thread::spawn(move || {
            let _ = ensure_asr_loaded(&reload_app, &asr_dir, &asr_lang);
        });
    }
    if weather_changed {
        let w_app = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = refresh_weather_into_state(w_app).await;
        });
    }
    apply_tray_language(&app, platform::resolve_ui_language(&snapshot.config.ui_language));
    let _ = app.emit("state-changed", &snapshot);
    Ok(snapshot)
}

async fn refresh_weather_into_state(app: AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    let (enabled, city) = {
        let Ok(rt) = state.runtime.lock() else {
            return None;
        };
        (rt.config.weather_enabled, rt.config.weather_city.clone())
    };

    if !enabled {
        if let Ok(mut cache) = state.weather_cache.write() {
            *cache = None;
        }
        if let Ok(mut rt) = state.runtime.lock() {
            rt.weather_preview = None;
        }
        emit_snapshot(&app, &state);
        return None;
    }

    let preview = match extensions::fetch_weather_once(&city).await {
        Ok(snap) => {
            let preview_str = format!("{} ({})", snap.summary, snap.updated_at_text);
            if let Ok(mut cache) = state.weather_cache.write() {
                *cache = Some(snap);
            }
            if let Ok(mut rt) = state.runtime.lock() {
                rt.weather_preview = Some(preview_str.clone());
            }
            Some(preview_str)
        }
        Err(_) => {
            let existing_preview = state
                .weather_cache
                .read()
                .ok()
                .and_then(|g| g.as_ref().map(|s| format!("{} ({})", s.summary, s.updated_at_text)));
            let fallback = existing_preview.unwrap_or_else(|| "离线/暂未获取到天气".to_string());
            if let Ok(mut rt) = state.runtime.lock() {
                rt.weather_preview = Some(fallback.clone());
            }
            Some(fallback)
        }
    };

    emit_snapshot(&app, &state);
    preview
}

#[tauri::command]
async fn refresh_weather_cache(app: AppHandle) -> Result<Option<String>, String> {
    Ok(refresh_weather_into_state(app).await)
}

#[tauri::command]
fn detect_system_hardware(state: State<'_, AppState>) -> Result<installer::SystemHardwareInfo, String> {
    let current_root = state
        .runtime
        .lock()
        .map_err(|_| "runtime state lock poisoned".to_string())?
        .config
        .models_root_dir
        .clone();
    Ok(installer::detect_system_hardware(&current_root))
}

#[tauri::command]
fn cancel_setup_install(state: State<'_, AppState>) {
    state.setup_cancel.store(true, Ordering::SeqCst);
}

fn emit_setup_state(
    app: &AppHandle,
    steps: &[installer::SetupStepProgress],
    current_step_id: &str,
    finished: bool,
    failed: bool,
    error_message: Option<String>,
) {
    let total_weight = steps.len().max(1) as f64 * 100.0;
    let sum_pct: f64 = steps.iter().map(|s| s.percent.clamp(0.0, 100.0)).sum();
    let overall_percent = ((sum_pct / total_weight) * 100.0).clamp(0.0, 100.0);
    let _ = app.emit(
        "setup-progress",
        installer::SetupProgressEvent {
            overall_percent,
            current_step_id: current_step_id.to_string(),
            steps: steps.to_vec(),
            finished,
            failed,
            error_message,
        },
    );
}

#[tauri::command]
async fn start_setup_install(
    app: AppHandle,
    state: State<'_, AppState>,
    request: installer::SetupRequest,
) -> Result<(), String> {
    if state
        .setup_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("安装任务正在进行中".to_string());
    }
    state.setup_cancel.store(false, Ordering::SeqCst);

    let cancel_flag = Arc::clone(&state.setup_cancel);
    let running_flag = Arc::clone(&state.setup_running);
    let app_clone = app.clone();

    tauri::async_runtime::spawn(async move {
        let mut steps = vec![
            installer::SetupStepProgress {
                id: "env".to_string(),
                title: "环境与目录初始化".to_string(),
                status: "active".to_string(),
                detail: "正在检查系统架构与磁盘目录...".to_string(),
                percent: 0.0,
                downloaded_mb: 0.0,
                total_mb: 0.0,
                speed_mb_s: 0.0,
            },
            installer::SetupStepProgress {
                id: "llama".to_string(),
                title: "llama.cpp 推理引擎".to_string(),
                status: "pending".to_string(),
                detail: "等待开始".to_string(),
                percent: 0.0,
                downloaded_mb: 0.0,
                total_mb: 0.0,
                speed_mb_s: 0.0,
            },
            installer::SetupStepProgress {
                id: "asr".to_string(),
                title: "语音识别双引擎".to_string(),
                status: "pending".to_string(),
                detail: "等待开始".to_string(),
                percent: 0.0,
                downloaded_mb: 0.0,
                total_mb: 0.0,
                speed_mb_s: 0.0,
            },
            installer::SetupStepProgress {
                id: "llm".to_string(),
                title: "Qwen3.5 大语言模型".to_string(),
                status: "pending".to_string(),
                detail: "等待开始".to_string(),
                percent: 0.0,
                downloaded_mb: 0.0,
                total_mb: 0.0,
                speed_mb_s: 0.0,
            },
            installer::SetupStepProgress {
                id: "verify".to_string(),
                title: "全链路适配自检".to_string(),
                status: "pending".to_string(),
                detail: "等待开始".to_string(),
                percent: 0.0,
                downloaded_mb: 0.0,
                total_mb: 0.0,
                speed_mb_s: 0.0,
            },
        ];

        let fail_step = |app_ref: &AppHandle, steps: &mut Vec<installer::SetupStepProgress>, idx: usize, err: String| {
            steps[idx].status = "error".to_string();
            steps[idx].detail = err.clone();
            emit_setup_state(app_ref, steps, &steps[idx].id.clone(), true, true, Some(err));
        };

        // Step 1: env & directories
        emit_setup_state(&app_clone, &steps, "env", false, false, None);
        let arch_supported = if cfg!(target_os = "macos") || cfg!(target_os = "windows") {
            matches!(std::env::consts::ARCH, "aarch64" | "x86_64")
        } else {
            std::env::consts::ARCH == "x86_64"
        };
        if !arch_supported {
            fail_step(
                &app_clone,
                &mut steps,
                0,
                format!("当前版本暂不支持 {} 架构", std::env::consts::ARCH),
            );
            running_flag.store(false, Ordering::SeqCst);
            return;
        }

        let models_dir = PathBuf::from(request.models_dir.trim());
        if request.models_dir.trim().is_empty() {
            fail_step(&app_clone, &mut steps, 0, "请先选择有效的模型存放目录".to_string());
            running_flag.store(false, Ordering::SeqCst);
            return;
        }

        let llama_dir = models_dir.join("bin").join("llama-server");
        let asr_dir = models_dir.join("asr");
        let sv_dir = asr_dir.join("sense-voice");
        let llm_dir = models_dir.join("llm");
        let tmp_dir = models_dir.join("_tmp");

        if let Err(e) = std::fs::create_dir_all(&llama_dir)
            .and_then(|_| std::fs::create_dir_all(&sv_dir))
            .and_then(|_| std::fs::create_dir_all(&llm_dir))
            .and_then(|_| std::fs::create_dir_all(&tmp_dir))
        {
            fail_step(&app_clone, &mut steps, 0, format!("创建安装目录失败: {e}"));
            running_flag.store(false, Ordering::SeqCst);
            return;
        }

        steps[0].status = "done".to_string();
        steps[0].percent = 100.0;
        steps[0].detail = format!("目录已就绪：{}", models_dir.display());
        emit_setup_state(&app_clone, &steps, "llama", false, false, None);

        // Step 2: Inference runtime (GenieX QNN on Snapdragon NPU, or llama.cpp)
        steps[1].status = "active".to_string();
        let is_qnn = request.backend == LlmBackend::QnnNpu;
        let llama_bin_name = installer::llama_binary_name();
        let llama_exe = llama_dir.join(llama_bin_name);
        let mut resolved_geniex_exe: Option<PathBuf> = None;

        if is_qnn {
            steps[1].title = "骁龙 NPU 推理引擎 (GenieX / QNN)".to_string();
            emit_setup_state(&app_clone, &steps, "llama", false, false, None);

            if let Some(found) = installer::find_geniex_binary() {
                resolved_geniex_exe = Some(found);
                steps[1].status = "done".to_string();
                steps[1].percent = 100.0;
                steps[1].detail = "检测到已安装的 GenieX QNN 运行时，跳过安装".to_string();
            } else {
                let offline_candidates = [
                    models_dir
                        .join("bin")
                        .join("geniex")
                        .join(installer::GENIEX_INSTALLER_FILENAME),
                    models_dir.join(installer::GENIEX_INSTALLER_FILENAME),
                ];
                let existing_installer = offline_candidates.into_iter().find(|p| p.is_file());

                let (installer_exe, remove_after_install) = if let Some(path) = existing_installer {
                    (path, false)
                } else if request.mirror == DownloadMirror::LocalOffline {
                    fail_step(
                        &app_clone,
                        &mut steps,
                        1,
                        format!(
                            "未检测到 GenieX，请先安装 {} 或在终端执行: winget install --id Qualcomm.GenieX.CLI",
                            installer::GENIEX_INSTALLER_FILENAME
                        ),
                    );
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                } else {
                    let dl_dest = tmp_dir.join(installer::GENIEX_INSTALLER_FILENAME);
                    let urls = installer::build_github_urls(
                        request.mirror,
                        &request.custom_mirror_base,
                        installer::GENIEX_INSTALLER_URL,
                        installer::GENIEX_INSTALLER_FILENAME,
                    );
                    steps[1].detail = format!("正在下载 {}...", installer::GENIEX_INSTALLER_FILENAME);
                    emit_setup_state(&app_clone, &steps, "llama", false, false, None);

                    if let Err(e) = installer::download_file_resumable(
                        &urls,
                        &dl_dest,
                        installer::GENIEX_INSTALLER_MB,
                        &cancel_flag,
                        |pct, dl_mb, tot_mb, speed| {
                            steps[1].percent = pct * 0.85;
                            steps[1].downloaded_mb = dl_mb;
                            steps[1].total_mb = tot_mb;
                            steps[1].speed_mb_s = speed;
                            steps[1].detail = format!(
                                "正在下载 {} ({:.1}/{:.1} MB)",
                                installer::GENIEX_INSTALLER_FILENAME, dl_mb, tot_mb
                            );
                            emit_setup_state(&app_clone, &steps, "llama", false, false, None);
                        },
                    )
                    .await
                    {
                        fail_step(&app_clone, &mut steps, 1, e);
                        running_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                    (dl_dest, true)
                };

                steps[1].percent = 90.0;
                steps[1].speed_mb_s = 0.0;
                steps[1].detail = "正在运行高通 GenieX 安装程序，请在弹出的窗口中完成安装...".to_string();
                emit_setup_state(&app_clone, &steps, "llama", false, false, None);

                let installer_clone = installer_exe.clone();
                let install_res = tokio::task::spawn_blocking(move || {
                    std::process::Command::new(&installer_clone).status()
                })
                .await;

                match install_res {
                    Ok(Ok(status)) if status.success() => {}
                    Ok(Ok(status)) => {
                        fail_step(
                            &app_clone,
                            &mut steps,
                            1,
                            format!(
                                "GenieX 安装程序未完成（退出码 {status}）。如遇 SmartScreen 拦截请点“更多信息 → 仍要运行”，或执行 winget install --id Qualcomm.GenieX.CLI"
                            ),
                        );
                        running_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                    Ok(Err(e)) => {
                        fail_step(&app_clone, &mut steps, 1, format!("无法启动 GenieX 安装程序: {e}"));
                        running_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                    Err(e) => {
                        fail_step(&app_clone, &mut steps, 1, format!("等待 GenieX 安装任务失败: {e}"));
                        running_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                }

                if remove_after_install {
                    let _ = std::fs::remove_file(&installer_exe);
                }

                if let Some(found) = installer::find_geniex_binary() {
                    resolved_geniex_exe = Some(found);
                    steps[1].status = "done".to_string();
                    steps[1].percent = 100.0;
                    steps[1].detail = "GenieX 骁龙 NPU 引擎安装完成".to_string();
                } else {
                    fail_step(
                        &app_clone,
                        &mut steps,
                        1,
                        "安装程序已退出，但未找到 geniex.exe。请确认安装完成或手动运行 winget install --id Qualcomm.GenieX.CLI 后重试".to_string(),
                    );
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
            }
        } else {
        installer::ensure_macos_dylib_symlinks(&llama_dir);
        let llama_backend_ready = if cfg!(target_os = "macos") {
            llama_exe.is_file()
                && (llama_dir.join("libllama-common.1.dylib").exists()
                    || llama_dir.join("libllama.1.dylib").exists())
        } else {
            match request.backend {
                LlmBackend::Cuda => llama_exe.is_file() && llama_dir.join("ggml-cuda.dll").is_file(),
                LlmBackend::OpenCl => {
                    llama_exe.is_file() && llama_dir.join("ggml-opencl.dll").is_file()
                }
                LlmBackend::Vulkan => llama_exe.is_file() && llama_dir.join("ggml-vulkan.dll").is_file(),
                LlmBackend::Metal | LlmBackend::Cpu | LlmBackend::QnnNpu => llama_exe.is_file(),
            }
        };

        if llama_backend_ready {
            installer::ensure_executable_bit(&llama_exe);
            steps[1].status = "done".to_string();
            steps[1].percent = 100.0;
            steps[1].detail = "检测到已适配的 llama-server，跳过下载".to_string();
        } else if request.mirror == DownloadMirror::LocalOffline {
            if !llama_exe.is_file() {
                fail_step(
                    &app_clone,
                    &mut steps,
                    1,
                    format!("离线目录中未找到 {}", llama_exe.display()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            installer::ensure_executable_bit(&llama_exe);
            steps[1].status = "done".to_string();
            steps[1].percent = 100.0;
            steps[1].detail = "已复用本地 llama-server".to_string();
        } else if cfg!(target_os = "macos") {
            let (fname, gh_url, mb_hint) = installer::macos_llama_archive(std::env::consts::ARCH);
            let tar_dest = tmp_dir.join(fname);
            let urls = installer::build_github_urls(
                request.mirror,
                &request.custom_mirror_base,
                gh_url,
                fname,
            );
            steps[1].detail = format!("正在下载 {fname}...");
            emit_setup_state(&app_clone, &steps, "llama", false, false, None);

            let dl_res = installer::download_file_resumable(
                &urls,
                &tar_dest,
                mb_hint,
                &cancel_flag,
                |pct, dl_mb, tot_mb, speed| {
                    steps[1].percent = pct * 0.90;
                    steps[1].downloaded_mb = dl_mb;
                    steps[1].total_mb = tot_mb;
                    steps[1].speed_mb_s = speed;
                    steps[1].detail = format!("正在下载 {fname} ({:.1}/{:.1} MB)", dl_mb, tot_mb);
                    emit_setup_state(&app_clone, &steps, "llama", false, false, None);
                },
            )
            .await;

            if let Err(e) = dl_res {
                fail_step(&app_clone, &mut steps, 1, e);
                running_flag.store(false, Ordering::SeqCst);
                return;
            }

            steps[1].detail = format!("正在解压 {fname}...");
            emit_setup_state(&app_clone, &steps, "llama", false, false, None);
            let llama_extract = tmp_dir.join("llama_extract");
            if let Err(e) = installer::run_tar_extract_fmt(
                &tar_dest,
                &llama_extract,
                installer::ArchiveFormat::TarGz,
            )
            .and_then(|_| installer::flatten_llama_dir(&llama_extract, &llama_dir))
            {
                fail_step(&app_clone, &mut steps, 1, e);
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            let _ = std::fs::remove_file(&tar_dest);
            let _ = std::fs::remove_dir_all(&llama_extract);

            if !llama_exe.is_file() {
                fail_step(
                    &app_clone,
                    &mut steps,
                    1,
                    format!("解压后未找到 {llama_bin_name}"),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            installer::ensure_executable_bit(&llama_exe);
            steps[1].status = "done".to_string();
            steps[1].percent = 100.0;
            steps[1].speed_mb_s = 0.0;
            steps[1].detail = "llama.cpp (Apple Silicon / Metal) 就绪".to_string();
        } else {
            for stale_dll in ["ggml-cuda.dll", "ggml-vulkan.dll", "ggml-opencl.dll"] {
                let _ = std::fs::remove_file(llama_dir.join(stale_dll));
            }
            let archives = installer::windows_llama_archives(std::env::consts::ARCH, request.backend);

            let total_archives = archives.len() as f64;
            for (idx, (fname, gh_url, mb_hint)) in archives.iter().enumerate() {
                let zip_dest = tmp_dir.join(fname);
                let urls = installer::build_github_urls(
                    request.mirror,
                    &request.custom_mirror_base,
                    gh_url,
                    fname,
                );
                steps[1].detail = format!("正在下载 {fname}...");
                emit_setup_state(&app_clone, &steps, "llama", false, false, None);

                let dl_res = installer::download_file_resumable(
                    &urls,
                    &zip_dest,
                    *mb_hint,
                    &cancel_flag,
                    |pct, dl_mb, tot_mb, speed| {
                        steps[1].percent = ((idx as f64 + pct / 100.0) / total_archives) * 90.0;
                        steps[1].downloaded_mb = dl_mb;
                        steps[1].total_mb = tot_mb;
                        steps[1].speed_mb_s = speed;
                        steps[1].detail = format!("正在下载 {fname} ({:.1}/{:.1} MB)", dl_mb, tot_mb);
                        emit_setup_state(&app_clone, &steps, "llama", false, false, None);
                    },
                )
                .await;

                if let Err(e) = dl_res {
                    fail_step(&app_clone, &mut steps, 1, e);
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }

                steps[1].detail = format!("正在解压 {fname}...");
                emit_setup_state(&app_clone, &steps, "llama", false, false, None);
                if let Err(e) = installer::run_tar_extract_fmt(
                    &zip_dest,
                    &llama_dir,
                    installer::ArchiveFormat::Zip,
                ) {
                    fail_step(&app_clone, &mut steps, 1, e);
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
                let _ = std::fs::remove_file(&zip_dest);
            }

            if !llama_exe.is_file() {
                fail_step(&app_clone, &mut steps, 1, format!("解压后未找到 {llama_bin_name}"));
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            steps[1].status = "done".to_string();
            steps[1].percent = 100.0;
            steps[1].speed_mb_s = 0.0;
            steps[1].detail = "llama.cpp 推理引擎就绪".to_string();
        }
        }
        emit_setup_state(&app_clone, &steps, "asr", false, false, None);

        // Step 3: ASR models (Silero VAD + SenseVoice-Small + Streaming Paraformer)
        steps[2].status = "active".to_string();
        let asr_status_cur = asr::check_asr_models(&asr_dir.to_string_lossy());
        let both_asr_ready = asr_status_cur.vad_present
            && asr_status_cur.sense_voice_present
            && asr_status_cur.encoder_present
            && asr_status_cur.decoder_present
            && asr_status_cur.tokens_present;

        if both_asr_ready {
            steps[2].status = "done".to_string();
            steps[2].percent = 100.0;
            steps[2].detail = "语音识别双引擎已完整存在，跳过下载".to_string();
        } else if request.mirror == DownloadMirror::LocalOffline {
            if !asr_status_cur.ready {
                fail_step(
                    &app_clone,
                    &mut steps,
                    2,
                    format!("离线 ASR 目录缺少必需模型文件：{}", asr_dir.display()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            steps[2].status = "done".to_string();
            steps[2].percent = 100.0;
            steps[2].detail = "已复用本地离线 ASR 模型".to_string();
        } else {
            // 3a: silero_vad.onnx
            let vad_path = asr_dir.join("silero_vad.onnx");
            if !vad_path.is_file() {
                let urls = installer::build_github_urls(
                    request.mirror,
                    &request.custom_mirror_base,
                    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
                    "silero_vad.onnx",
                );
                if let Err(e) = installer::download_file_resumable(
                    &urls,
                    &vad_path,
                    0.6,
                    &cancel_flag,
                    |pct, dl, tot, speed| {
                        steps[2].percent = pct * 0.02;
                        steps[2].downloaded_mb = dl;
                        steps[2].total_mb = tot;
                        steps[2].speed_mb_s = speed;
                        steps[2].detail = "正在下载 Silero VAD 语音检测...".to_string();
                        emit_setup_state(&app_clone, &steps, "asr", false, false, None);
                    },
                )
                .await
                {
                    fail_step(&app_clone, &mut steps, 2, e);
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
            }

            // 3b & 3c: SenseVoice-Small INT8 + Streaming Paraformer INT8 (direct HF / hf-mirror ONNX files)
            // Downloads only the required INT8 weights (~455 MB total instead of 1,158 MB tar.bz2 archives).
            struct AsrHfItem<'a> {
                needed: bool,
                repo: &'a str,
                remote_file: &'a str,
                dest: PathBuf,
                size_mb: f64,
                pct_base: f64,
                pct_weight: f64,
                label: &'a str,
            }

            let sv_needed = !asr_status_cur.sense_voice_present;
            let pf_needed = !(asr_status_cur.encoder_present
                && asr_status_cur.decoder_present
                && asr_status_cur.tokens_present);

            let items = [
                AsrHfItem {
                    needed: sv_needed,
                    repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
                    remote_file: "tokens.txt",
                    dest: sv_dir.join("tokens.txt"),
                    size_mb: 0.3,
                    pct_base: 2.0,
                    pct_weight: 0.02,
                    label: "SenseVoice 词表",
                },
                AsrHfItem {
                    needed: sv_needed,
                    repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
                    remote_file: "model.int8.onnx",
                    dest: sv_dir.join("model.int8.onnx"),
                    size_mb: 228.2,
                    pct_base: 4.0,
                    pct_weight: 0.48,
                    label: "SenseVoice-Small INT8",
                },
                AsrHfItem {
                    needed: pf_needed,
                    repo: "csukuangfj/sherpa-onnx-streaming-paraformer-bilingual-zh-en",
                    remote_file: "tokens.txt",
                    dest: asr_dir.join("tokens.txt"),
                    size_mb: 0.08,
                    pct_base: 52.0,
                    pct_weight: 0.01,
                    label: "Paraformer 词表",
                },
                AsrHfItem {
                    needed: pf_needed,
                    repo: "csukuangfj/sherpa-onnx-streaming-paraformer-bilingual-zh-en",
                    remote_file: "encoder.int8.onnx",
                    dest: asr_dir.join("encoder.int8.onnx"),
                    size_mb: 157.8,
                    pct_base: 53.0,
                    pct_weight: 0.33,
                    label: "Streaming Paraformer Encoder INT8",
                },
                AsrHfItem {
                    needed: pf_needed,
                    repo: "csukuangfj/sherpa-onnx-streaming-paraformer-bilingual-zh-en",
                    remote_file: "decoder.int8.onnx",
                    dest: asr_dir.join("decoder.int8.onnx"),
                    size_mb: 68.3,
                    pct_base: 86.0,
                    pct_weight: 0.14,
                    label: "Streaming Paraformer Decoder INT8",
                },
            ];

            for item in items {
                if !item.needed {
                    continue;
                }
                let urls = installer::build_hf_urls(
                    request.mirror,
                    &request.custom_mirror_base,
                    item.repo,
                    item.remote_file,
                );
                if let Err(e) = installer::download_file_resumable(
                    &urls,
                    &item.dest,
                    item.size_mb,
                    &cancel_flag,
                    |pct, dl, tot, speed| {
                        steps[2].percent = item.pct_base + pct * item.pct_weight;
                        steps[2].downloaded_mb = dl;
                        steps[2].total_mb = tot;
                        steps[2].speed_mb_s = speed;
                        steps[2].detail =
                            format!("正在下载 {} ({:.1}/{:.1} MB)", item.label, dl, tot);
                        emit_setup_state(&app_clone, &steps, "asr", false, false, None);
                    },
                )
                .await
                {
                    fail_step(&app_clone, &mut steps, 2, e);
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
            }

            steps[2].status = "done".to_string();
            steps[2].percent = 100.0;
            steps[2].speed_mb_s = 0.0;
            steps[2].detail = "语音识别双引擎安装完成".to_string();
        }
        emit_setup_state(&app_clone, &steps, "llm", false, false, None);

        // Step 4: QNN W4A16 (Snapdragon NPU) or Qwen3.5 Q4_K_M GGUF
        let spec = installer::tier_spec(request.tier);
        let gguf_dest = llm_dir.join(spec.filename);
        let mut active_model_label = spec.model_label.to_string();
        let mut active_model_path = gguf_dest.to_string_lossy().to_string();
        steps[3].status = "active".to_string();

        if is_qnn {
            let chipset = installer::detect_system_hardware(&models_dir.to_string_lossy())
                .snapdragon_chipset;
            let qnn_spec = installer::snapdragon_qnn_qwen3_4b_archive(chipset.as_deref());
            steps[3].title = format!("骁龙 NPU 模型 ({} QNN W4A16)", qnn_spec.model_label);
            let qnn_marker = llm_dir.join("qwen3-4b-instruct-2507.qnn.json");
            active_model_label = qnn_spec.model_id.to_string();
            active_model_path = qnn_marker.to_string_lossy().to_string();

            if qnn_marker.is_file() {
                steps[3].status = "done".to_string();
                steps[3].percent = 100.0;
                steps[3].detail = format!("{} QNN 模型已就绪，跳过下载", qnn_spec.model_label);
            } else {
                let offline_zip = llm_dir.join(qnn_spec.filename);
                let (zip_to_import, remove_zip_after) = if offline_zip.is_file() {
                    (offline_zip, false)
                } else if request.mirror == DownloadMirror::LocalOffline {
                    fail_step(
                        &app_clone,
                        &mut steps,
                        3,
                        format!(
                            "离线目录中未找到 {}，请从 {} 下载并放入 {}",
                            qnn_spec.filename,
                            qnn_spec.download_url,
                            llm_dir.display()
                        ),
                    );
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                } else {
                    let zip_dest = tmp_dir.join(qnn_spec.filename);
                    let urls = installer::build_qnn_urls(
                        request.mirror,
                        &request.custom_mirror_base,
                        qnn_spec.download_url,
                        qnn_spec.filename,
                    );
                    steps[3].detail = format!("正在下载 {}...", qnn_spec.filename);
                    emit_setup_state(&app_clone, &steps, "llm", false, false, None);

                    if let Err(e) = installer::download_file_resumable(
                        &urls,
                        &zip_dest,
                        qnn_spec.size_mb,
                        &cancel_flag,
                        |pct, dl, tot, speed| {
                            steps[3].percent = pct * 0.90;
                            steps[3].downloaded_mb = dl;
                            steps[3].total_mb = tot;
                            steps[3].speed_mb_s = speed;
                            steps[3].detail = format!(
                                "正在下载 {} ({:.1}/{:.1} MB)",
                                qnn_spec.filename, dl, tot
                            );
                            emit_setup_state(&app_clone, &steps, "llm", false, false, None);
                        },
                    )
                    .await
                    {
                        fail_step(&app_clone, &mut steps, 3, e);
                        running_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                    (zip_dest, true)
                };

                steps[3].percent = 92.0;
                steps[3].speed_mb_s = 0.0;
                steps[3].detail = "正在通过 GenieX 导入 QNN 模型包...".to_string();
                emit_setup_state(&app_clone, &steps, "llm", false, false, None);

                let geniex_bin = resolved_geniex_exe
                    .clone()
                    .or_else(installer::find_geniex_binary)
                    .unwrap_or_else(|| PathBuf::from("geniex"));
                let zip_arg = zip_to_import.clone();
                let model_id_arg = qnn_spec.model_id.to_string();
                let pull_res = tokio::task::spawn_blocking(move || {
                    let mut cmd = std::process::Command::new(&geniex_bin);
                    cmd.args(["pull", &model_id_arg, "--local-path"])
                        .arg(&zip_arg);
                    #[cfg(target_os = "windows")]
                    {
                        use std::os::windows::process::CommandExt;
                        cmd.creation_flags(0x0800_0000);
                    }
                    cmd.output()
                })
                .await;

                match pull_res {
                    Ok(Ok(out)) if out.status.success() => {}
                    Ok(Ok(out)) => {
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        let msg = if !stderr.is_empty() { stderr } else { stdout };
                        fail_step(
                            &app_clone,
                            &mut steps,
                            3,
                            format!("GenieX 导入 QNN 模型失败 ({}): {}", out.status, msg),
                        );
                        running_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                    Ok(Err(e)) => {
                        fail_step(&app_clone, &mut steps, 3, format!("执行 geniex pull 失败: {e}"));
                        running_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                    Err(e) => {
                        fail_step(&app_clone, &mut steps, 3, format!("等待 GenieX 导入任务失败: {e}"));
                        running_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                }

                let marker_json = serde_json::json!({
                    "model_id": qnn_spec.model_id,
                    "chipset": chipset,
                    "archive": qnn_spec.filename,
                })
                .to_string();
                if let Err(e) = std::fs::write(&qnn_marker, marker_json) {
                    fail_step(&app_clone, &mut steps, 3, format!("写入 QNN 模型标记失败: {e}"));
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
                if remove_zip_after {
                    let _ = std::fs::remove_file(&zip_to_import);
                }

                steps[3].status = "done".to_string();
                steps[3].percent = 100.0;
                steps[3].detail = format!("{} QNN 模型导入完成", qnn_spec.model_label);
            }
        } else {
            steps[3].title = format!("大语言模型 ({} Q4_K_M)", spec.model_label);

            if gguf_dest.is_file() && std::fs::metadata(&gguf_dest).map(|m| m.len() > 1_000_000).unwrap_or(false) {
                steps[3].status = "done".to_string();
                steps[3].percent = 100.0;
                steps[3].detail = format!("{} 已就绪，跳过下载", spec.filename);
            } else if request.mirror == DownloadMirror::LocalOffline {
                fail_step(
                    &app_clone,
                    &mut steps,
                    3,
                    format!("离线目录中未找到 {}", gguf_dest.display()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            } else {
                let urls = installer::build_hf_urls(
                    request.mirror,
                    &request.custom_mirror_base,
                    spec.hf_repo,
                    spec.filename,
                );
                steps[3].detail = format!("正在下载 {}...", spec.filename);
                emit_setup_state(&app_clone, &steps, "llm", false, false, None);

                if let Err(e) = installer::download_file_resumable(
                    &urls,
                    &gguf_dest,
                    spec.size_mb as f64,
                    &cancel_flag,
                    |pct, dl, tot, speed| {
                        steps[3].percent = pct;
                        steps[3].downloaded_mb = dl;
                        steps[3].total_mb = tot;
                        steps[3].speed_mb_s = speed;
                        steps[3].detail = format!("正在下载 {} ({:.1}/{:.1} MB)", spec.filename, dl, tot);
                        emit_setup_state(&app_clone, &steps, "llm", false, false, None);
                    },
                )
                .await
                {
                    fail_step(&app_clone, &mut steps, 3, e);
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }

                steps[3].status = "done".to_string();
                steps[3].percent = 100.0;
                steps[3].speed_mb_s = 0.0;
                steps[3].detail = format!("{} 下载完成", spec.model_label);
            }
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
        emit_setup_state(&app_clone, &steps, "verify", false, false, None);

        // Step 5: Persist config + reload ASR + start & verify runtime /health
        steps[4].status = "active".to_string();
        steps[4].percent = 20.0;
        steps[4].detail = "正在写入引擎配置并停止旧服务...".to_string();
        emit_setup_state(&app_clone, &steps, "verify", false, false, None);

        let st = app_clone.state::<AppState>();
        if let Ok(mut srv) = st.llm_server.lock() {
            if let Some(mut old) = srv.take() {
                old.stop();
            }
        }
        if let Ok(mut asr_guard) = st.asr_engine.lock() {
            *asr_guard = None;
        }

        let active_bin_str = if is_qnn {
            resolved_geniex_exe
                .clone()
                .or_else(installer::find_geniex_binary)
                .unwrap_or_else(|| PathBuf::from("geniex"))
                .to_string_lossy()
                .to_string()
        } else {
            llama_exe.to_string_lossy().to_string()
        };
        let asr_dir_str = asr_dir.to_string_lossy().to_string();
        let models_root_str = models_dir.to_string_lossy().to_string();

        let (base_url, asr_lang) = {
            let mut rt = match st.runtime.lock() {
                Ok(g) => g,
                Err(_) => {
                    fail_step(&app_clone, &mut steps, 4, "内部状态锁异常".to_string());
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
            };
            rt.config.models_root_dir = models_root_str;
            rt.config.llm_binary_path = active_bin_str.clone();
            rt.config.llm_model_path = active_model_path.clone();
            rt.config.llm_model = active_model_label.clone();
            if is_qnn {
                rt.config.llm_base_url = installer::GENIEX_DEFAULT_BASE_URL.to_string();
            } else if rt.config.llm_base_url == installer::GENIEX_DEFAULT_BASE_URL {
                rt.config.llm_base_url = "http://127.0.0.1:18080".to_string();
            }
            rt.config.asr_model_dir = asr_dir_str.clone();
            rt.config.llm_tier = request.tier;
            rt.config.llm_backend = request.backend;
            rt.config.download_mirror = request.mirror;
            rt.config.custom_mirror_base = request.custom_mirror_base.clone();
            rt.config.setup_completed = true;
            rt.asr_loaded = false;
            rt.llm_ready = false;
            rt.llm_server_running = false;
            if let Err(e) = storage::save_config(&st.data_dir, &rt.config) {
                fail_step(&app_clone, &mut steps, 4, format!("保存配置失败: {e}"));
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            (rt.config.llm_base_url.clone(), rt.config.asr_language.clone())
        };

        steps[4].percent = 45.0;
        steps[4].detail = "正在预加载语音识别引擎...".to_string();
        emit_setup_state(&app_clone, &steps, "verify", false, false, None);

        if ensure_asr_loaded(&app_clone, &asr_dir_str, &asr_lang).is_none() {
            fail_step(&app_clone, &mut steps, 4, "语音识别模型加载失败，请检查 ASR 文件完整性".to_string());
            running_flag.store(false, Ordering::SeqCst);
            return;
        }

        steps[4].percent = 65.0;
        steps[4].detail = "正在拉起本地大模型推理服务...".to_string();
        emit_setup_state(&app_clone, &steps, "verify", false, false, None);

        match LlamaServerHandle::spawn(
            &active_bin_str,
            &active_model_path,
            &base_url,
            request.backend,
        ) {
            Ok(handle) => {
                if let Ok(mut srv) = st.llm_server.lock() {
                    *srv = Some(handle);
                }
                if let Ok(mut rt) = st.runtime.lock() {
                    rt.llm_server_running = true;
                }
            }
            Err(e) => {
                fail_step(&app_clone, &mut steps, 4, e);
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
        }

        let mut llm_ok = false;
        for attempt in 0..90 {
            if cancel_flag.load(Ordering::Relaxed) {
                fail_step(&app_clone, &mut steps, 4, "用户已取消适配检查".to_string());
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            let status = llm::check_health(&base_url, &active_model_label).await;
            if status.reachable {
                llm_ok = true;
                break;
            }
            steps[4].percent = 65.0 + ((attempt as f64 / 90.0) * 32.0);
            steps[4].detail = "正在加载权重至加速设备并验证 /health ...".to_string();
            emit_setup_state(&app_clone, &steps, "verify", false, false, None);
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }

        if !llm_ok {
            fail_step(
                &app_clone,
                &mut steps,
                4,
                "大模型服务在 45 秒内未完成就绪检查（可尝试切换较轻模型或 Vulkan/CPU 后端）".to_string(),
            );
            running_flag.store(false, Ordering::SeqCst);
            return;
        }

        if let Ok(mut rt) = st.runtime.lock() {
            rt.llm_server_running = true;
            rt.llm_ready = true;
            rt.asr_loaded = true;
            rt.setup_required = false;
            rt.last_error = None;
        }
        emit_snapshot(&app_clone, &st);

        steps[4].status = "done".to_string();
        steps[4].percent = 100.0;
        steps[4].detail = format!("全部组件已适配就绪（{}）", spec.model_label);
        emit_setup_state(&app_clone, &steps, "verify", true, false, None);
        running_flag.store(false, Ordering::SeqCst);
    });

    Ok(())
}

#[tauri::command]
fn hide_main_window(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn minimize_main_window(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.minimize();
    }
}

#[tauri::command]
fn set_hotkey_capture_mode(state: State<'_, AppState>, enabled: bool) {
    state.hotkey_capture_mode.store(enabled, Ordering::SeqCst);
}

#[tauri::command]
fn get_today_log(state: State<'_, AppState>) -> String {
    storage::read_today_log(&state.logs_dir)
}

#[tauri::command]
fn clear_context(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    if let Ok(mut guard) = state.recent_context.lock() {
        guard.0.clear();
        guard.1 = None;
    }
    let snap = {
        let mut rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.context_preview.clear();
        rt.snapshot()
    };
    let _ = app.emit("state-changed", &snap);
    Ok(snap)
}

#[tauri::command]
fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    audio::list_input_devices()
}

#[tauri::command]
fn start_listening(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let mode = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.config.mode
    };
    let trigger = match mode {
        InputMode::Review => TriggerMode::Review,
        InputMode::Quick => TriggerMode::Hold,
    };
    begin_listening_internal(&app, trigger)
}

#[tauri::command]
fn stop_listening(app: AppHandle, state: State<'_, AppState>) -> Result<AudioStopResult, String> {
    let is_quick = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.config.mode == InputMode::Quick
    };
    finish_listening_internal(&app, is_quick)
}

#[tauri::command]
fn append_draft_segment(
    app: AppHandle,
    state: State<'_, AppState>,
    raw_text: String,
    duration_ms: u64,
) -> Result<DraftSegment, String> {
    let (session_id, segment) = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        let session_id = guard
            .active_session_id
            .get_or_insert_with(|| chrono::Local::now().format("%Y%m%d-%H%M%S").to_string())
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
    };

    storage::append_draft_segment(&state.data_dir, &session_id, &segment)?;
    emit_snapshot(&app, &state);
    Ok(segment)
}

#[tauri::command]
async fn polish_raw_text(
    app: AppHandle,
    state: State<'_, AppState>,
    raw_text: String,
    template: PolishTemplate,
) -> Result<PolishResult, String> {
    let (base_url, model, hotwords) = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        guard.phase = AppPhase::Polishing;
        guard.partial_text = raw_text.clone();
        guard.last_error = None;
        (
            guard.config.llm_base_url.clone(),
            guard.config.llm_model.clone(),
            guard.config.hotwords.clone(),
        )
    };
    emit_snapshot(&app, &state);

    let outcome = llm::polish_text(&base_url, &model, template, &hotwords, &raw_text).await;

    let log_entry = match &outcome {
        Ok(res) => ConversionLogEntry {
            mode_label: "诊断工作台".to_string(),
            template_label: llm::template_label(template).to_string(),
            model: res.model.clone(),
            duration_ms: Some(res.duration_ms),
            raw_text: raw_text.clone(),
            polished_text: res.cleaned_text.clone(),
            delivery_status: "工作台输出".to_string(),
        },
        Err(err) => ConversionLogEntry {
            mode_label: "诊断工作台".to_string(),
            template_label: llm::template_label(template).to_string(),
            model: model.clone(),
            duration_ms: None,
            raw_text: raw_text.clone(),
            polished_text: String::new(),
            delivery_status: format!("整理失败: {err}"),
        },
    };
    let log_path = storage::append_daily_markdown_log(&state.logs_dir, &log_entry)
        .ok()
        .map(|p| p.to_string_lossy().to_string());

    {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        if let Some(p) = log_path {
            guard.today_log_path = p;
        }
        match &outcome {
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
    }
    emit_snapshot(&app, &state);
    outcome
}

#[tauri::command]
fn paste_to_active_window(state: State<'_, AppState>, text: String) -> Result<(), String> {
    let delay_ms = {
        let guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        guard.config.paste_restore_delay_ms
    };
    platform::paste_text_preserving_clipboard(&text, delay_ms)
}

fn spawn_llm_readiness_watcher(app: AppHandle, base_url: String, model: String) {
    tauri::async_runtime::spawn(async move {
        for _ in 0..60 {
            let status = llm::check_health(&base_url, &model).await;
            if status.reachable {
                let st = app.state::<AppState>();
                if let Ok(mut rt) = st.runtime.lock() {
                    rt.llm_server_running = true;
                    rt.llm_ready = true;
                }
                emit_snapshot(&app, &st);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    });
}

#[tauri::command]
async fn check_llm_health(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<LlmHealthStatus, String> {
    let (base_url, model) = {
        let guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        (guard.config.llm_base_url.clone(), guard.config.llm_model.clone())
    };
    let status = llm::check_health(&base_url, &model).await;
    let changed = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        let prev = guard.llm_ready;
        guard.llm_ready = status.reachable;
        if status.reachable {
            guard.llm_server_running = true;
        }
        prev != guard.llm_ready
    };
    if changed {
        emit_snapshot(&app, &state);
    }
    Ok(status)
}

#[tauri::command]
fn check_asr_status(state: State<'_, AppState>) -> Result<AsrModelStatus, String> {
    let dir = {
        let guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        guard.config.asr_model_dir.clone()
    };
    Ok(asr::check_asr_models(&dir))
}

#[tauri::command]
fn start_llm_server(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let (bin, model, url, backend) = {
        let guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        (
            guard.config.llm_binary_path.clone(),
            guard.config.llm_model_path.clone(),
            guard.config.llm_base_url.clone(),
            guard.config.llm_backend,
        )
    };

    {
        let mut srv = state
            .llm_server
            .lock()
            .map_err(|_| "llm server lock poisoned".to_string())?;
        if let Some(ref mut existing) = *srv {
            if existing.is_alive() {
                let mut rt = state.runtime.lock().unwrap();
                rt.llm_server_running = true;
                return Ok(rt.snapshot());
            }
        }
        let handle = LlamaServerHandle::spawn(&bin, &model, &url, backend)?;
        *srv = Some(handle);
    }

    let snap = {
        let mut rt = state.runtime.lock().unwrap();
        rt.llm_server_running = true;
        rt.llm_ready = false;
        rt.last_error = None;
        rt.snapshot()
    };
    let _ = app.emit("state-changed", &snap);
    spawn_llm_readiness_watcher(app, url, model);
    Ok(snap)
}

#[tauri::command]
fn stop_llm_server(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    {
        let mut srv = state
            .llm_server
            .lock()
            .map_err(|_| "llm server lock poisoned".to_string())?;
        if let Some(mut handle) = srv.take() {
            handle.stop();
        }
    }
    let snap = {
        let mut rt = state.runtime.lock().unwrap();
        rt.llm_server_running = false;
        rt.llm_ready = false;
        rt.snapshot()
    };
    let _ = app.emit("state-changed", &snap);
    Ok(snap)
}

#[tauri::command]
fn reload_asr_engine(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let (asr_dir, asr_lang) = {
        let rt = state.runtime.lock().unwrap();
        (rt.config.asr_model_dir.clone(), rt.config.asr_language.clone())
    };
    {
        let mut guard = state.asr_engine.lock().unwrap();
        *guard = None;
    }
    let loaded = ensure_asr_loaded(&app, &asr_dir, &asr_lang).is_some();
    let mut rt = state.runtime.lock().unwrap();
    rt.asr_loaded = loaded;
    let snap = rt.snapshot();
    drop(rt);
    emit_snapshot(&app, &state);
    Ok(snap)
}

#[tauri::command]
fn toggle_overlay(app: AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            let _ = platform::configure_overlay_window(&win);
            let _ = win.show();
        }
    }
}

#[tauri::command]
fn hide_overlay(app: AppHandle) {
    hide_overlay_win(&app);
}

#[tauri::command]
fn import_glossary_text(
    app: AppHandle,
    state: State<'_, AppState>,
    content: String,
    target: GlossaryImportTarget,
    replace_existing: Option<bool>,
) -> Result<GlossaryImportResult, String> {
    let parsed = storage::parse_glossary_content(&content, target);
    let replace = replace_existing.unwrap_or(false);

    let mut added_hotwords = 0usize;
    let mut skipped_hotwords = 0usize;
    let mut added_snippets = 0usize;
    let mut updated_snippets = 0usize;

    let snapshot = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;

        if replace {
            match target {
                GlossaryImportTarget::Hotwords => guard.config.hotwords.clear(),
                GlossaryImportTarget::Snippets => guard.config.snippets.clear(),
                GlossaryImportTarget::Auto => {
                    if !parsed.hotwords.is_empty() {
                        guard.config.hotwords.clear();
                    }
                    if !parsed.snippets.is_empty() {
                        guard.config.snippets.clear();
                    }
                }
            }
        }

        for word in parsed.hotwords {
            if guard.config.hotwords.iter().any(|existing| existing == &word) {
                skipped_hotwords += 1;
            } else {
                guard.config.hotwords.push(word);
                added_hotwords += 1;
            }
        }

        for incoming in parsed.snippets {
            if let Some(existing) = guard
                .config
                .snippets
                .iter_mut()
                .find(|s| s.trigger.trim() == incoming.trigger.trim())
            {
                existing.content = incoming.content;
                existing.enabled = incoming.enabled;
                updated_snippets += 1;
            } else {
                guard.config.snippets.push(incoming);
                added_snippets += 1;
            }
        }

        storage::save_config(&state.data_dir, &guard.config)?;
        guard.snapshot()
    };

    let _ = app.emit("state-changed", &snapshot);

    Ok(GlossaryImportResult {
        added_hotwords,
        skipped_hotwords,
        added_snippets,
        updated_snippets,
        ignored_lines: parsed.ignored_lines,
    })
}

#[tauri::command]
fn export_glossary_markdown(state: State<'_, AppState>) -> Result<String, String> {
    let guard = state
        .runtime
        .lock()
        .map_err(|_| "runtime state lock poisoned".to_string())?;
    Ok(storage::export_glossary_markdown(
        &guard.config.hotwords,
        &guard.config.snippets,
    ))
}

#[derive(serde::Serialize)]
struct MacosPermissionStatus {
    is_macos: bool,
    accessibility_trusted: bool,
}

#[tauri::command]
fn check_macos_permissions() -> MacosPermissionStatus {
    MacosPermissionStatus {
        is_macos: cfg!(target_os = "macos"),
        accessibility_trusted: platform::is_accessibility_trusted(),
    }
}

#[tauri::command]
fn open_macos_privacy_settings(kind: String) -> Result<(), String> {
    platform::open_privacy_settings(&kind)
}

#[tauri::command]
fn get_system_language() -> String {
    platform::detect_system_language().to_string()
}

struct TrayMenuHandles {
    hotkeys: MenuItem<tauri::Wry>,
    overlay: MenuItem<tauri::Wry>,
    main: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

fn tray_labels(lang: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    if lang == "zh" {
        (
            "快捷键全局生效（暂停/恢复）",
            "显示/隐藏悬浮球",
            "打开设置主窗口",
            "退出 ShionType",
        )
    } else {
        (
            "Global Hotkeys (Pause/Resume)",
            "Show/Hide Floating Orb",
            "Open Settings",
            "Quit ShionType",
        )
    }
}

fn apply_tray_language(app: &AppHandle, lang: &str) {
    if let Some(handles) = app.try_state::<TrayMenuHandles>() {
        let (lbl_hotkeys, lbl_overlay, lbl_main, lbl_quit) = tray_labels(lang);
        let _ = handles.hotkeys.set_text(lbl_hotkeys);
        let _ = handles.overlay.set_text(lbl_overlay);
        let _ = handles.main.set_text(lbl_main);
        let _ = handles.quit.set_text(lbl_quit);
    }
}

fn handle_review_hotkey(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(mut guard) = state.runtime.lock() {
        guard.config.mode = InputMode::Review;
        let _ = storage::save_config(&state.data_dir, &guard.config);
    }
    emit_snapshot(app, &state);
    show_main_window(app);
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn handle_quick_hotkey_toggle(app: &AppHandle) {
    let state = app.state::<AppState>();
    let is_listening = {
        let Ok(rec) = state.recorder.lock() else {
            return;
        };
        rec.is_some()
    };

    if is_listening {
        let _ = finish_listening_internal(app, true);
    } else {
        let _ = begin_listening_internal(app, TriggerMode::Toggle);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if !platform::ensure_single_instance_or_activate_existing() {
        return;
    }
    let builder = tauri::Builder::default();

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let builder = builder.plugin(
        tauri_plugin_global_shortcut::Builder::new()
            .with_handler(|app, shortcut, event| {
                if event.state() != ShortcutState::Pressed {
                    return;
                }
                let quick_sc = Shortcut::new(Some(Modifiers::ALT), Code::Space);
                let review_sc =
                    Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::Space);
                if shortcut == &quick_sc {
                    handle_quick_hotkey_toggle(app);
                } else if shortcut == &review_sc {
                    handle_review_hotkey(app);
                }
            })
            .build(),
    );

    let app = builder
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
            let logs_dir = storage::resolve_logs_dir();
            let today_log_path = storage::today_log_file_path(&logs_dir)
                .to_string_lossy()
                .to_string();
            let config = storage::load_config(&data_dir);
            let setup_required = !installer::are_configured_assets_ready(&config);
            let warmup_cfg = config.clone();
            let startup_ui_lang = platform::resolve_ui_language(&config.ui_language);

            let state = AppState::new(config, data_dir, logs_dir, today_log_path, setup_required);
            let hk_cfg_arc = Arc::clone(&state.hotkey_config);
            let capture_arc = Arc::clone(&state.hotkey_capture_mode);
            let toggle_active_arc = Arc::clone(&state.toggle_session_active);
            app.manage(state);

            if let Some(main_win) = app.get_webview_window("main") {
                let win_for_close = main_win.clone();
                main_win.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = win_for_close.hide();
                    }
                });
            }

            if let Some(overlay) = app.get_webview_window("overlay") {
                if let Err(err) = platform::configure_overlay_window(&overlay) {
                    eprintln!("overlay window setup warning: {err}");
                }
            }

            let handle = app.handle();
            let (lbl_hotkeys, lbl_overlay, lbl_main, lbl_quit) = tray_labels(startup_ui_lang);
            let item_hotkeys =
                MenuItem::with_id(handle, "toggle_hotkeys", lbl_hotkeys, true, None::<&str>)?;
            let item_overlay =
                MenuItem::with_id(handle, "toggle_overlay", lbl_overlay, true, None::<&str>)?;
            let item_main = MenuItem::with_id(handle, "show_main", lbl_main, true, None::<&str>)?;
            let item_quit = MenuItem::with_id(handle, "quit", lbl_quit, true, None::<&str>)?;
            let tray_menu = Menu::with_items(
                handle,
                &[
                    &item_hotkeys,
                    &item_overlay,
                    &item_main,
                    &item_quit,
                ],
            )?;
            app.manage(TrayMenuHandles {
                hotkeys: item_hotkeys.clone(),
                overlay: item_overlay.clone(),
                main: item_main.clone(),
                quit: item_quit.clone(),
            });

            if let Some(icon) = app.default_window_icon().cloned() {
                let _tray = TrayIconBuilder::new()
                    .icon(icon)
                    .menu(&tray_menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(|app, event| match event.id.as_ref() {
                        "toggle_hotkeys" => {
                            let state = app.state::<AppState>();
                            if let Ok(mut guard) = state.runtime.lock() {
                                guard.config.hotkeys_enabled = !guard.config.hotkeys_enabled;
                                let _ = storage::save_config(&state.data_dir, &guard.config);
                                if let Ok(mut hk) = state.hotkey_config.write() {
                                    *hk = guard.config.to_hotkey_runtime_config();
                                }
                            }
                            emit_snapshot(app, &state);
                        }
                        "toggle_overlay" => {
                            toggle_overlay(app.clone());
                        }
                        "show_main" => {
                            show_main_window(app);
                        }
                        "quit" => {
                            app.exit(0);
                        }
                        _ => {}
                    })
                    .on_tray_icon_event(|tray, event| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = event
                        {
                            show_main_window(tray.app_handle());
                        }
                    })
                    .build(app)?;
            }

            #[cfg(any(target_os = "windows", target_os = "macos"))]
            {
                let (hk_tx, hk_rx) = mpsc::channel::<HotkeyAction>();
                platform::start_hotkey_hook(hk_cfg_arc, capture_arc, toggle_active_arc, hk_tx);
                let hk_app = app.handle().clone();
                std::thread::spawn(move || {
                    while let Ok(action) = hk_rx.recv() {
                        match action {
                            HotkeyAction::HoldDown => {
                                let _ = begin_listening_internal(&hk_app, TriggerMode::Hold);
                            }
                            HotkeyAction::HoldUp => {
                                let _ = finish_listening_internal(&hk_app, true);
                            }
                            HotkeyAction::ToggleTrigger => {
                                let st = hk_app.state::<AppState>();
                                if st.toggle_session_active.swap(false, Ordering::SeqCst) {
                                    let _ = finish_listening_internal(&hk_app, true);
                                } else {
                                    let _ = begin_listening_internal(&hk_app, TriggerMode::Toggle);
                                }
                            }
                            HotkeyAction::ToggleConfirmEnd => {
                                let st = hk_app.state::<AppState>();
                                if st.toggle_session_active.swap(false, Ordering::SeqCst) {
                                    let _ = finish_listening_internal(&hk_app, true);
                                }
                            }
                            HotkeyAction::CancelListening => {
                                let _ = cancel_listening_internal(&hk_app);
                            }
                            HotkeyAction::ReviewToggle => {
                                handle_review_hotkey(&hk_app);
                            }
                        }
                    }
                });
            }

            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            {
                let _ = (hk_cfg_arc, capture_arc, toggle_active_arc);
                let quick_sc = Shortcut::new(Some(Modifiers::ALT), Code::Space);
                let _ = app.global_shortcut().register(quick_sc);
                let review_sc = Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::Space);
                let _ = app.global_shortcut().register(review_sc);
            }

            // Background warmup of local ASR & LLM engines when assets are already configured.
            let warmup_app = app.handle().clone();
            if !setup_required {
                std::thread::spawn(move || {
                    let _ = ensure_asr_loaded(
                        &warmup_app,
                        &warmup_cfg.asr_model_dir,
                        &warmup_cfg.asr_language,
                    );

                    if warmup_cfg.auto_start_llm {
                        let already_up = tauri::async_runtime::block_on(llm::check_health(
                            &warmup_cfg.llm_base_url,
                            &warmup_cfg.llm_model,
                        ))
                        .reachable;

                        if already_up {
                            let st = warmup_app.state::<AppState>();
                            if let Ok(mut rt) = st.runtime.lock() {
                                rt.llm_server_running = true;
                                rt.llm_ready = true;
                            }
                            emit_snapshot(&warmup_app, &st);
                        } else if let Ok(handle) = LlamaServerHandle::spawn(
                            &warmup_cfg.llm_binary_path,
                            &warmup_cfg.llm_model_path,
                            &warmup_cfg.llm_base_url,
                            warmup_cfg.llm_backend,
                        ) {
                            let st = warmup_app.state::<AppState>();
                            if let Ok(mut srv) = st.llm_server.lock() {
                                *srv = Some(handle);
                            }
                            if let Ok(mut rt) = st.runtime.lock() {
                                rt.llm_server_running = true;
                                rt.llm_ready = false;
                            }
                            emit_snapshot(&warmup_app, &st);
                            spawn_llm_readiness_watcher(
                                warmup_app.clone(),
                                warmup_cfg.llm_base_url.clone(),
                                warmup_cfg.llm_model.clone(),
                            );
                        }
                    }
                });
            }

            // Background optional weather cache refresher (initial + every 30 min when enabled).
            let weather_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let enabled = {
                        let st = weather_app.state::<AppState>();
                        st.runtime
                            .lock()
                            .map(|rt| rt.config.weather_enabled)
                            .unwrap_or(false)
                    };
                    if enabled {
                        let _ = refresh_weather_into_state(weather_app.clone()).await;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            set_mode,
            update_config,
            hide_main_window,
            minimize_main_window,
            set_hotkey_capture_mode,
            get_today_log,
            clear_context,
            list_audio_devices,
            start_listening,
            stop_listening,
            append_draft_segment,
            polish_raw_text,
            paste_to_active_window,
            check_llm_health,
            check_asr_status,
            start_llm_server,
            stop_llm_server,
            reload_asr_engine,
            toggle_overlay,
            hide_overlay,
            import_glossary_text,
            export_glossary_markdown,
            refresh_weather_cache,
            detect_system_hardware,
            start_setup_install,
            cancel_setup_install,
            check_macos_permissions,
            open_macos_privacy_settings,
            get_system_language,
        ])
        .build(tauri::generate_context!())
        .expect("error while building ShionType");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            let state = app_handle.state::<AppState>();
            if let Ok(mut srv) = state.llm_server.lock() {
                if let Some(mut handle) = srv.take() {
                    handle.stop();
                }
            };
        }
    });
}
