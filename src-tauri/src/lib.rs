mod asr;
mod audio;
mod domain;
mod extensions;
mod fact_guard;
mod history_projects;
mod hotwords;
mod infra;
mod installer;
mod llm;
mod llm_server;
mod meeting;
mod personal_memory;
mod platform;
mod secrets;
mod state;
mod storage;
mod vault;
mod whisper_server;

use asr::{AsrModelStatus, StreamingAsrEngine};
use audio::{AudioDeviceInfo, AudioRecorder, AudioStopResult};
use installer::Qwen3AsrDownloadProgress;
use history_projects::{
    DailyProjectSummary, DayReviewDetail, HistoryWorkerStatus, TimelineDayNode,
};
use llm::{LlmHealthStatus, PolishResult};
use llm_server::LlamaServerHandle;
use meeting::{MeetingRecordSummary, MeetingRecorderHandle};
use platform::HotkeyAction;
use state::{
    AppConfig, AppPhase, AppSnapshot, AppState, AsrEngineMode, CloudApiConfig, CloudApiFormat,
    DownloadMirror, DraftSegment, EngineSource, InputMode, LlmBackend, MeetingLiveState,
    MeetingMode, MeetingRecord, MeetingStatus, PolishTemplate, PunctuationStyle, RecordScope,
    SystemPromptConfig, TriggerMode, WorkerFinish,
};
use whisper_server::{WhisperDownloadProgress, WhisperServerHandle, WhisperStatus};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::Instant;
use storage::{ConversionLogEntry, GlossaryImportResult, GlossaryImportTarget};
use vault::VaultStatus;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupTrigger {
    Hold,
    Toggle,
    Review,
    MeetingOffline,
    MeetingOnline,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct StartupArgs {
    hotkey_daemon: bool,
    background: bool,
    software_webview: bool,
    initial_trigger: Option<StartupTrigger>,
}

impl StartupArgs {
    fn parse<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut parsed = Self::default();
        for arg in args {
            let s = arg.as_ref().trim();
            match s {
                "--hotkey-daemon" => parsed.hotkey_daemon = true,
                "--background" | "--autostart" => parsed.background = true,
                "--software-webview" => parsed.software_webview = true,
                _ if s.starts_with("--trigger=") => {
                    let val = s.trim_start_matches("--trigger=").trim().to_ascii_lowercase();
                    parsed.initial_trigger = match val.as_str() {
                        "hold" => Some(StartupTrigger::Hold),
                        "toggle" => Some(StartupTrigger::Toggle),
                        "review" => Some(StartupTrigger::Review),
                        "meeting_offline" => Some(StartupTrigger::MeetingOffline),
                        "meeting_online" => Some(StartupTrigger::MeetingOnline),
                        _ => parsed.initial_trigger,
                    };
                }
                _ => {}
            }
        }
        parsed
    }
}

fn emit_snapshot(app: &AppHandle, state: &AppState) {
    if let Ok(guard) = state.runtime.lock() {
        let _ = app.emit("state-changed", guard.snapshot());
    }
}

fn show_overlay(app: &AppHandle, reposition: bool) -> u64 {
    let seq = app
        .try_state::<AppState>()
        .map(|st| st.overlay_seq.fetch_add(1, Ordering::SeqCst) + 1)
        .unwrap_or(0);
    #[cfg(target_os = "macos")]
    {
        let app_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(win) = app_main.get_webview_window("overlay") {
                platform::show_overlay_window(&win, reposition);
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(win) = app.get_webview_window("overlay") {
            platform::show_overlay_window(&win, reposition);
        }
    }
    seq
}

fn hide_overlay_win(app: &AppHandle) {
    if let Some(st) = app.try_state::<AppState>() {
        st.overlay_seq.fetch_add(1, Ordering::SeqCst);
        let keep_for_meeting = st
            .runtime
            .lock()
            .map(|rt| {
                matches!(
                    rt.meeting.status,
                    MeetingStatus::Recording
                        | MeetingStatus::DownloadingModels
                        | MeetingStatus::Diarizing
                        | MeetingStatus::Transcribing
                        | MeetingStatus::Summarizing
                )
            })
            .unwrap_or(false);
        if keep_for_meeting {
            return;
        }
    }
    #[cfg(target_os = "macos")]
    {
        let app_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(win) = app_main.get_webview_window("overlay") {
                platform::hide_overlay_window(&win);
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(win) = app.get_webview_window("overlay") {
            platform::hide_overlay_window(&win);
        }
    }
}

fn schedule_overlay_toast_hide(app: &AppHandle, payload: serde_json::Value, delay_ms: u64) {
    let seq = show_overlay(app, false);
    let _ = app.emit("overlay-toast", payload);
    let app_hide = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        let should_hide = app_hide
            .try_state::<AppState>()
            .map(|s| {
                let same_seq = s.overlay_seq.load(Ordering::SeqCst) == seq;
                let still_idle = s
                    .runtime
                    .lock()
                    .map(|rt| rt.phase == AppPhase::Idle)
                    .unwrap_or(false);
                same_seq && still_idle
            })
            .unwrap_or(false);
        if should_hide {
            hide_overlay_win(&app_hide);
        }
    });
}

fn show_main_window(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let app_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(win) = app_main.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(win) = app.get_webview_window("main") {
            let _ = win.show();
            let _ = win.unminimize();
            let _ = win.set_focus();
        }
    }
}

fn ensure_asr_loaded(
    app: &AppHandle,
    asr_dir: &str,
    asr_language: &str,
    engine_mode: AsrEngineMode,
    hotwords: &[String],
) -> Option<Arc<StreamingAsrEngine>> {
    let norm_lang = asr::normalize_asr_language(asr_language);
    let state = app.state::<AppState>();
    if let Ok(guard) = state.asr_engine.lock() {
        if let Some(ref existing) = *guard {
            if existing.language == norm_lang && existing.engine_mode == engine_mode {
                return Some(Arc::clone(existing));
            }
        }
    }

    let _load_guard = state.asr_load_lock.lock().ok()?;
    if let Ok(guard) = state.asr_engine.lock() {
        if let Some(ref existing) = *guard {
            if existing.language == norm_lang && existing.engine_mode == engine_mode {
                return Some(Arc::clone(existing));
            }
        }
    }

    if !asr::check_asr_models_for_mode(asr_dir, engine_mode).ready {
        return None;
    }

    let hw_csv = asr::build_qwen3_hotwords_csv(hotwords);
    match StreamingAsrEngine::load_for_mode(asr_dir, norm_lang, engine_mode, &hw_csv) {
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

const CONTEXT_TTL_SECS: u64 = 45;
const CONTEXT_MAX_CHARS: usize = 60;
const CONTEXT_SKIP_RAW_CHARS: usize = 45;

fn read_valid_context(state: &AppState, current_hwnd: isize, raw_char_count: usize) -> String {
    if raw_char_count >= CONTEXT_SKIP_RAW_CHARS {
        return String::new();
    }
    if let Ok(mut guard) = state.recent_context.lock() {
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

fn push_valid_context(state: &AppState, cleaned: &str, hwnd: isize) -> String {
    if cleaned.trim().is_empty() {
        return read_valid_context(state, hwnd, 0);
    }
    if let Ok(mut guard) = state.recent_context.lock() {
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
    let state = app.state::<AppState>();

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
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        let _ = platform::send_backspaces(1);
                    } else {
                        let _ = platform::send_backspaces(count);
                    }
                }
            })
            .await;
        }
        if finish_session {
            if let Ok(mut rt) = state.runtime.lock() {
                rt.phase = AppPhase::Idle;
                rt.active_trigger_mode = None;
                rt.partial_text.clear();
            }
            emit_snapshot(&app, &state);
            hide_overlay_win(&app);
        }
        return;
    }

    let (
        endpoint,
        system_prompts,
        mut hotwords,
        snippets,
        punctuation_style,
        configured_template,
        smart_calc_enabled,
        smart_voice_commands_enabled,
        weather_enabled,
        use_unicode,
        delay_ms,
        logs_dir,
        prev_ctx_str,
    ) = {
        let mut rt = match state.runtime.lock() {
            Ok(g) => g,
            Err(_) => {
                if finish_session {
                    hide_overlay_win(&app);
                }
                return;
            }
        };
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
            state.logs_dir.clone(),
            read_valid_context(&state, initial_hwnd, raw_trimmed.chars().count()),
        )
    };
    let model = endpoint.model.clone();
    let log_scope = RecordScope::from_engine_source(if endpoint.is_cloud {
        EngineSource::Cloud
    } else {
        EngineSource::Local
    });
    let mem_store_snap = state.snapshot_personal_memory(log_scope);
    let mem_ctx = personal_memory::build_dictation_memory_context(
        &mem_store_snap,
        app_context.as_deref(),
        &raw_trimmed,
    );
    for extra_hw in mem_ctx.extra_hotwords {
        if !hotwords
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&extra_hw))
        {
            hotwords.push(extra_hw);
        }
    }
    let weather_snap = state.weather_cache.read().ok().and_then(|g| g.clone());
    if finish_session {
        emit_snapshot(&app, &state);
    }

    let commit_started = Instant::now();
    let diag_data_dir = state.data_dir.clone();
    let mut local_fallback_notice: Option<String> = None;
    let is_cloud_ep = endpoint.is_cloud;
    let raw_chars = raw_trimmed.chars().count();

    append_startup_diag(
        &diag_data_dir,
        &format!("[dictation] 3_commit_start raw_chars={raw_chars} is_cloud={is_cloud_ep}"),
    );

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

    let pre_corrected =
        hotwords::apply_pinyin_hotwords_with_context(&raw_trimmed, &hotwords, app_context.as_deref());
    let prompt_active = !system_prompts.quick_clean.trim().is_empty();
    let effective_template =
        llm::resolve_effective_template(configured_template, &pre_corrected, app_context.as_deref());

    let make_local_fallback = |reason: String| -> (SegmentOutcome, Option<String>) {
        let fallback_text = match punctuation_style {
            PunctuationStyle::RawNoPunct => llm::strip_all_punctuation(&pre_corrected),
            PunctuationStyle::CasualNoPeriod => llm::strip_trailing_period(&pre_corrected),
            PunctuationStyle::Smart | PunctuationStyle::CleanOnly => pre_corrected.clone(),
        };
        let short_reason: String = reason.chars().take(42).collect();
        (
            SegmentOutcome::Ok {
                cleaned: fallback_text,
                duration_ms: Some(0),
                model_used: "ASR 直出（本地整理跳过）".to_string(),
                template_label: format!("降级直出 · {short_reason}"),
                snippet_used: false,
            },
            Some(reason),
        )
    };

    let outcome = if let Some(expanded) = llm::apply_voice_snippets(&raw_trimmed, &snippets)
        .or_else(|| llm::apply_voice_snippets(&pre_corrected, &snippets))
    {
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
            .or_else(|| {
                extensions::try_builtin_dynamic_command(
                    &pre_corrected,
                    weather_enabled,
                    weather_snap.as_ref(),
                )
            })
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
            .or_else(|| extensions::try_evaluate_trailing_calc(&pre_corrected))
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
    } else if let Some(transform_cmd) = if smart_voice_commands_enabled {
        extensions::try_parse_voice_transform_command(&pre_corrected)
            .or_else(|| extensions::try_parse_voice_transform_command(&raw_trimmed))
    } else {
        None
    } {
        if !endpoint.is_cloud
            && !llm::is_local_server_ready_fast(
                &endpoint.base_url,
                std::time::Duration::from_millis(1200),
            )
            .await
        {
            append_startup_diag(
                &diag_data_dir,
                "[dictation] 4_llm_not_ready_fast_fallback (transform)",
            );
            let (fb_outcome, fb_notice) = make_local_fallback(
                "本地大模型服务未就绪或繁忙，已直出语音识别结果（可在「模型引擎」查看或启动本地服务）"
                    .to_string(),
            );
            local_fallback_notice = fb_notice;
            fb_outcome
        } else {
            let outer_secs = if endpoint.is_cloud { 25 } else { 8 };
            match tokio::time::timeout(
                std::time::Duration::from_secs(outer_secs),
                llm::apply_voice_transform_via_endpoint(
                    &endpoint,
                    &transform_cmd,
                    &hotwords,
                    app_context.as_deref(),
                ),
            )
            .await
            {
                Ok(Ok(res)) => SegmentOutcome::Ok {
                    cleaned: res.cleaned_text,
                    duration_ms: Some(res.duration_ms),
                    model_used: res.model,
                    template_label: transform_cmd.label,
                    snippet_used: true,
                },
                Ok(Err(err)) => {
                    if !endpoint.is_cloud {
                        append_startup_diag(
                            &diag_data_dir,
                            &format!("[dictation] 4_llm_fallback (transform) err={err}"),
                        );
                        let (fb_outcome, fb_notice) = make_local_fallback(format!(
                            "本地模型整理超时或不可用，已直接输出识别结果：{err}"
                        ));
                        local_fallback_notice = fb_notice;
                        fb_outcome
                    } else {
                        SegmentOutcome::Err(err)
                    }
                }
                Err(_) => {
                    if !endpoint.is_cloud {
                        append_startup_diag(
                            &diag_data_dir,
                            "[dictation] 4_llm_fallback (transform) outer_timeout=8s",
                        );
                        let (fb_outcome, fb_notice) = make_local_fallback(
                            "本地模型响应超时 (8s)，已直接输出识别结果".to_string(),
                        );
                        local_fallback_notice = fb_notice;
                        fb_outcome
                    } else {
                        SegmentOutcome::Err("云端模型响应超时 (25s)".to_string())
                    }
                }
            }
        }
    } else if punctuation_style == PunctuationStyle::RawNoPunct
        && effective_template == PolishTemplate::QuickClean
    {
        SegmentOutcome::Ok {
            cleaned: llm::strip_all_punctuation(&pre_corrected),
            duration_ms: Some(0),
            model_used: "SenseVoice-Small (直出)".to_string(),
            template_label: llm::punctuation_style_label(PunctuationStyle::RawNoPunct).to_string(),
            snippet_used: false,
        }
    } else if let Some(fast_cleaned) =
        if !prompt_active && effective_template == PolishTemplate::QuickClean {
            llm::try_fast_path_quick_clean_with_context(
                &pre_corrected,
                punctuation_style,
                prev_ctx,
                app_context.as_deref(),
            )
        } else {
            None
        }
    {
        SegmentOutcome::Ok {
            cleaned: fast_cleaned,
            duration_ms: Some(0),
            model_used: "极速零模型直出 (<1ms)".to_string(),
            template_label: "零延迟快路径".to_string(),
            snippet_used: false,
        }
    } else {
        if !endpoint.is_cloud
            && !llm::is_local_server_ready_fast(
                &endpoint.base_url,
                std::time::Duration::from_millis(1200),
            )
            .await
        {
            append_startup_diag(&diag_data_dir, "[dictation] 4_llm_not_ready_fast_fallback");
            let (fb_outcome, fb_notice) = make_local_fallback(
                "本地大模型服务未就绪或繁忙，已直出语音识别结果（可在「模型引擎」查看或启动本地服务）"
                    .to_string(),
            );
            local_fallback_notice = fb_notice;
            fb_outcome
        } else {
            let outer_secs = if endpoint.is_cloud { 15 } else { 8 };
            match tokio::time::timeout(
                std::time::Duration::from_secs(outer_secs),
                llm::polish_text_via_endpoint_with_memory(
                    &endpoint,
                    effective_template,
                    punctuation_style,
                    &hotwords,
                    prev_ctx,
                    app_context.as_deref(),
                    mem_ctx.memory_prompt_hint.as_deref(),
                    &pre_corrected,
                    &system_prompts,
                ),
            )
            .await
            {
                Ok(Ok(res)) => {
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
                    } else if let Some((dyn_text, dyn_label)) =
                        extensions::try_builtin_dynamic_command(
                            &res.cleaned_text,
                            weather_enabled,
                            weather_snap.as_ref(),
                        )
                    {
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
                        let t_label = if effective_template == PolishTemplate::QuickClean {
                            llm::punctuation_style_label(punctuation_style).to_string()
                        } else {
                            llm::template_label(effective_template).to_string()
                        };
                        SegmentOutcome::Ok {
                            cleaned: res.cleaned_text,
                            duration_ms: Some(res.duration_ms),
                            model_used: res.model,
                            template_label: t_label,
                            snippet_used: false,
                        }
                    }
                }
                Ok(Err(err)) => {
                    if !endpoint.is_cloud {
                        append_startup_diag(
                            &diag_data_dir,
                            &format!("[dictation] 4_llm_fallback err={err}"),
                        );
                        let (fb_outcome, fb_notice) = make_local_fallback(format!(
                            "本地模型整理超时或不可用，已直接输出识别结果：{err}"
                        ));
                        local_fallback_notice = fb_notice;
                        fb_outcome
                    } else {
                        SegmentOutcome::Err(err)
                    }
                }
                Err(_) => {
                    if !endpoint.is_cloud {
                        append_startup_diag(
                            &diag_data_dir,
                            "[dictation] 4_llm_fallback outer_timeout=8s",
                        );
                        let (fb_outcome, fb_notice) = make_local_fallback(
                            "本地模型响应超时 (8s)，已直接输出识别结果".to_string(),
                        );
                        local_fallback_notice = fb_notice;
                        fb_outcome
                    } else {
                        SegmentOutcome::Err("云端模型响应超时 (15s)".to_string())
                    }
                }
            }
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
            let mut copied_fallback = false;
            let cleaned_was_empty = cleaned.is_empty();
            let delivery = if cleaned_was_empty {
                "整理后为空跳过".to_string()
            } else {
                let text_to_commit = cleaned.clone();
                let typed_draft = typed_in_dialog.clone();
                let sleep_ms = if finish_session { 35 } else { 15 };
                match tokio::time::timeout(
                    std::time::Duration::from_secs(8),
                    tauri::async_runtime::spawn_blocking(move || -> Result<(&'static str, bool), String> {
                        std::thread::sleep(std::time::Duration::from_millis(sleep_ms));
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
                            match platform::inject_text_streaming(&text_to_commit, use_unicode, delay_ms) {
                                Ok(method) => Ok((method, false)),
                                Err(_) => {
                                    platform::copy_text_to_clipboard(&text_to_commit)?;
                                    Ok(("上屏受阻 · 已复制到剪贴板", true))
                                }
                            }
                        }
                    }),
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

            let st = app.state::<AppState>();
            let updated_ctx = push_valid_context(&st, &cleaned, initial_hwnd);
            let cleaned_chars = cleaned.chars().count();
            let delivery_for_log = delivery.clone();
            let log_entry = ConversionLogEntry {
                mode_label: mode_label.to_string(),
                template_label,
                model: model_used,
                duration_ms,
                raw_text: raw_trimmed,
                polished_text: cleaned.clone(),
                delivery_status: delivery,
                app_context: app_context.clone().unwrap_or_default(),
            };
            let (log_path, stored_opt) =
                match vault::append_encrypted_or_plain_log_scoped(&logs_dir, log_scope, &log_entry)
                {
                    Ok((p, stored)) => (Some(p.to_string_lossy().to_string()), Some(stored)),
                    Err(_) => (None, None),
                };
            if let Some(stored) = stored_opt {
                observe_entry_into_personal_memory(&app, &st, log_scope, &stored);
                st.record_today_entry(log_scope, stored);
            }

            append_startup_diag(
                &diag_data_dir,
                &format!(
                    "commit_quick_segment ok: total_ms={} llm_ms={:?} cleaned_chars={} delivery={}",
                    commit_started.elapsed().as_millis(),
                    duration_ms,
                    cleaned_chars,
                    delivery_for_log,
                ),
            );

            if let Ok(mut rt) = st.runtime.lock() {
                rt.polished_text = cleaned;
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
            }

            if cleaned_was_empty && finish_session {
                emit_snapshot(&app, &st);
                hide_overlay_win(&app);
            } else if copied_fallback {
                schedule_overlay_toast_hide(
                    &app,
                    serde_json::json!({ "kind": "copied_to_clipboard" }),
                    1800,
                );
                emit_snapshot(&app, &st);
            } else if finish_session {
                schedule_overlay_toast_hide(
                    &app,
                    serde_json::json!({ "kind": "inserted_ok" }),
                    950,
                );
                emit_snapshot(&app, &st);
            } else {
                emit_snapshot(&app, &st);
            }
        }
        SegmentOutcome::Err(err) => {
            let err_for_toast = err.clone();
            let log_entry = ConversionLogEntry {
                mode_label: mode_label.to_string(),
                template_label: llm::punctuation_style_label(punctuation_style).to_string(),
                model,
                duration_ms: None,
                raw_text: raw_trimmed,
                polished_text: String::new(),
                delivery_status: format!("整理失败: {err}"),
                app_context: app_context.clone().unwrap_or_default(),
            };
            if let Ok((_, stored)) =
                vault::append_encrypted_or_plain_log_scoped(&logs_dir, log_scope, &log_entry)
            {
                let st_rec = app.state::<AppState>();
                st_rec.record_today_entry(log_scope, stored);
            }

            let st = app.state::<AppState>();
            if let Ok(mut rt) = st.runtime.lock() {
                rt.last_error = Some(err);
                if finish_session {
                    rt.phase = AppPhase::Idle;
                    rt.active_trigger_mode = None;
                    rt.partial_text.clear();
                }
            }
            if finish_session {
                schedule_overlay_toast_hide(
                    &app,
                    serde_json::json!({ "kind": "error", "message": err_for_toast }),
                    1600,
                );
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
    state.mark_user_activity();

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
    ) = {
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
            rt.config.asr_engine_mode,
            rt.whisper_ready,
            rt.config.whisper_server_url.clone(),
            rt.config.hotwords.clone(),
        )
    };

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
        || state
            .asr_engine
            .lock()
            .ok()
            .is_some_and(|g| g.is_some());
    if !asr_ready_on_disk {
        state.toggle_session_active.store(false, Ordering::SeqCst);
        if let Ok(mut rt) = state.runtime.lock() {
            rt.active_trigger_mode = None;
        }
        return Err("语音识别模型（ASR）未就绪，请先在「模型引擎」中下载或检查模型目录".to_string());
    }

    #[cfg(target_os = "macos")]
    {
        match platform::microphone_permission_status() {
            "not_determined" => {
                platform::request_microphone_permission();
                state.toggle_session_active.store(false, Ordering::SeqCst);
                if let Ok(mut rt) = state.runtime.lock() {
                    rt.active_trigger_mode = None;
                }
                return Err(
                    "已弹出 macOS 麦克风权限请求，请在系统弹窗中点击「允许」后再次尝试".to_string(),
                );
            }
            "denied" | "restricted" => {
                state.toggle_session_active.store(false, Ordering::SeqCst);
                if let Ok(mut rt) = state.runtime.lock() {
                    rt.active_trigger_mode = None;
                }
                return Err(
                    "macOS 未授予 ShionType 麦克风权限，请在「系统设置 → 隐私与安全性 → 麦克风」中勾选 ShionType（覆盖更新后请先点「-」移除旧条目再重新添加）".to_string(),
                );
            }
            _ => {}
        }
    }

    let qwen3_hw_csv = asr::build_qwen3_hotwords_csv(&hotwords);
    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    let (chunk_tx, chunk_rx) = (Some(tx), Some(rx));

    let recorder = match AudioRecorder::start(app.clone(), selected_mic, chunk_tx) {
        Ok(rec) => rec,
        Err(err) => {
            state.toggle_session_active.store(false, Ordering::SeqCst);
            if let Ok(mut rt) = state.runtime.lock() {
                rt.active_trigger_mode = None;
            }
            if cfg!(target_os = "macos") && !err.contains("麦克风") {
                return Err(format!(
                    "{err}（请检查 系统设置 → 隐私与安全性 → 麦克风 是否已放行 ShionType）"
                ));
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

    if let Some(rx) = chunk_rx {
        let app_clone = app.clone();
        let worker = std::thread::spawn(move || {
            let Some(asr_eng) = ensure_asr_loaded(
                &app_clone,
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
                            toggle_app_ctx.clone(),
                            false,
                            "连续语音输入",
                            false,
                        )
                        .await;
                    }
                    let st = consumer_app.state::<AppState>();
                    st.toggle_session_active.store(false, Ordering::SeqCst);
                    if let Ok(mut rt) = st.runtime.lock() {
                        rt.phase = AppPhase::Idle;
                        rt.active_trigger_mode = None;
                        rt.partial_text.clear();
                    }
                    emit_snapshot(&consumer_app, &st);
                    hide_overlay_win(&consumer_app);
                });

                let mut session = asr_eng
                    .create_continuous_session_with_options(whisper_pass2.clone(), qwen3_hw_csv.clone());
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
                    append_startup_diag(&st.data_dir, "[dictation] toggle_finish_tail_start");
                    if let Some(tail) = session.finish_tail() {
                        let _ = seg_tx.send(tail);
                    }
                    append_startup_diag(&st.data_dir, "[dictation] toggle_finish_tail_done");
                }
                drop(seg_tx);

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
                initial_app_context,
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
        show_overlay(app, true);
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
            max_peak: 0.0,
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

    if let Ok(mut rt) = state.runtime.lock() {
        rt.phase = AppPhase::Idle;
        rt.active_trigger_mode = None;
        rt.partial_text.clear();
    }
    emit_snapshot(app, &state);
    hide_overlay_win(app);
    Ok(result)
}

struct PolishingPhaseGuard {
    app: AppHandle,
}

impl Drop for PolishingPhaseGuard {
    fn drop(&mut self) {
        let st = self.app.state::<AppState>();
        let should_reset = st
            .runtime
            .lock()
            .map(|mut rt| {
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
            append_startup_diag(&st.data_dir, "[dictation] PolishingPhaseGuard forced reset to Idle");
            emit_snapshot(&self.app, &st);
            hide_overlay_win(&self.app);
        }
    }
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

    let worker = {
        let mut worker_guard = state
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

    let (mode, inline_override, active_trigger, draft_backup, asr_mode) = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        (
            rt.config.mode,
            rt.config.inline_override_experimental,
            rt.active_trigger_mode,
            rt.partial_text.clone(),
            rt.config.asr_engine_mode,
        )
    };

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
            .runtime
            .lock()
            .map(|mut rt| {
                if rt.phase == AppPhase::Listening {
                    rt.phase = AppPhase::Polishing;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if should_mark_polishing {
            emit_snapshot(app, &state);
        }
    }

    if mode == InputMode::Quick && auto_polish_and_paste {
        let app_clone = app.clone();
        let diag_dir = state.data_dir.clone();
        tauri::async_runtime::spawn(async move {
            let _phase_guard = PolishingPhaseGuard {
                app: app_clone.clone(),
            };
            append_startup_diag(&diag_dir, "[dictation] 1_asr_join_start");
            let join_started = Instant::now();
            let asr_timeout_secs = match asr_mode {
                AsrEngineMode::SenseVoice => 6,
                _ => 12,
            };
            let finish = match worker {
                Some(h) => {
                    match tokio::time::timeout(
                        std::time::Duration::from_secs(asr_timeout_secs),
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
                            append_startup_diag(
                                &diag_dir,
                                &format!(
                                    "[dictation] WARN 2_asr_join_timeout ({asr_timeout_secs}s) fallback_draft_chars={draft_chars}"
                                ),
                            );
                            if let Ok(mut g) = app_clone.state::<AppState>().asr_engine.lock() {
                                *g = None;
                            }
                            WorkerFinish {
                                final_raw_text: draft_backup,
                                typed_in_dialog: String::new(),
                                initial_hwnd: 0,
                                initial_app_context: None,
                            }
                        }
                    }
                }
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

            append_startup_diag(
                &diag_dir,
                &format!(
                    "asr_finish: asr_join_ms={} raw_chars={} duration_ms={} samples={} max_peak={:.4}",
                    asr_join_ms,
                    finish.final_raw_text.chars().count(),
                    result.duration_ms,
                    result.sample_count,
                    result.max_peak,
                ),
            );

            if finish.final_raw_text.trim().is_empty()
                && result.duration_ms >= 650
                && (result.sample_count == 0 || result.max_peak <= 0.0001)
            {
                report_listening_start_error(
                    &app_clone,
                    "麦克风未采集到有效声音信号，请检查 macOS 麦克风权限或在「语音输入 → 麦克风」中切换输入设备".to_string(),
                );
                return;
            }

            commit_quick_segment(
                app_clone,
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
    hide_overlay_win(app);
    Ok(result)
}

fn append_startup_diag(data_dir: &std::path::Path, line: &str) {
    let _ = std::fs::create_dir_all(data_dir);
    let path = data_dir.join("startup.log");
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let clean: String = line
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .take(500)
        .collect();
    let too_large = std::fs::metadata(&path)
        .map(|m| m.len() > 128 * 1024)
        .unwrap_or(false);
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true);
    if too_large {
        opts.truncate(true);
    } else {
        opts.append(true);
    }
    if let Ok(mut file) = opts.open(&path) {
        use std::io::Write;
        let _ = writeln!(file, "[{ts}] {clean}");
    }
}

#[tauri::command]
fn mark_ui_ready(state: State<'_, AppState>) {
    if !state.ui_ready.swap(true, Ordering::SeqCst) {
        append_startup_diag(&state.data_dir, "ui_ready confirmed");
    }
}

#[tauri::command]
fn report_frontend_error(state: State<'_, AppState>, message: String) {
    append_startup_diag(&state.data_dir, &format!("frontend error: {message}"));
}

fn read_tail_lines(path: &std::path::Path, max_lines: usize) -> String {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = raw.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

#[tauri::command]
fn get_recent_startup_log(state: State<'_, AppState>) -> String {
    let startup_path = state.data_dir.join("startup.log");
    let mut sections = Vec::new();
    let startup_tail = read_tail_lines(&startup_path, 45);
    if !startup_tail.is_empty() {
        sections.push(format!("=== startup.log ===\n{startup_tail}"));
    }
    let llama_bin = state
        .runtime
        .lock()
        .map(|rt| rt.config.llm_binary_path.clone())
        .unwrap_or_default();
    if !llama_bin.trim().is_empty() {
        if let Some(llama_dir) = infra::paths::resolve_workspace_or_exe_path(&llama_bin).parent() {
            let llama_log = llama_dir.join("llama-server.log");
            let llama_tail = read_tail_lines(&llama_log, 20);
            if !llama_tail.is_empty() {
                sections.push(format!("=== llama-server.log ===\n{llama_tail}"));
            }
        }
    }
    if sections.is_empty() {
        "暂无诊断日志".to_string()
    } else {
        sections.join("\n\n")
    }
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
fn clear_cloud_api_key(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    secrets::clear_stored_cloud_api_key();
    let snapshot = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        guard.config.cloud_api.api_key.clear();
        if guard.config.engine_source == EngineSource::Cloud {
            guard.llm_ready = false;
        }
        storage::save_config(&state.data_dir, &guard.config)?;
        guard.snapshot()
    };
    let _ = app.emit("state-changed", &snapshot);
    Ok(snapshot)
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
    mut config: AppConfig,
) -> Result<AppSnapshot, String> {
    if config.cloud_api.api_key.trim() == secrets::MASKED_KEY_SENTINEL {
        if let Ok(rt) = state.runtime.lock() {
            config.cloud_api.api_key = rt.config.cloud_api.api_key.clone();
        }
    }
    storage::save_config(&state.data_dir, &config)?;
    if let Ok(mut hk_guard) = state.hotkey_config.write() {
        *hk_guard = config.to_hotkey_runtime_config();
    }
    let (
        snapshot,
        need_reload_asr,
        asr_dir,
        asr_lang,
        weather_changed,
        startup_sync_changed,
        asr_mode_changed,
        new_asr_mode,
        cfg_snapshot,
    ) = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        let changed = guard.config.asr_language != config.asr_language
            || guard.config.asr_model_dir != config.asr_model_dir
            || guard.config.asr_engine_mode != config.asr_engine_mode;
        let w_changed = guard.config.weather_enabled != config.weather_enabled
            || guard.config.weather_city != config.weather_city;
        let startup_sync_changed = guard.config.auto_start_on_login != config.auto_start_on_login
            || guard.config.hotkey_wake_daemon_enabled != config.hotkey_wake_daemon_enabled;
        let mode_changed = guard.config.asr_engine_mode != config.asr_engine_mode;
        let target_mode = config.asr_engine_mode;
        let dir = config.asr_model_dir.clone();
        let lang = config.asr_language.clone();
        let is_cloud = config.engine_source == EngineSource::Cloud;
        let has_cloud_key = !config.cloud_api.api_key.trim().is_empty();
        guard.config = config;
        if changed {
            guard.asr_loaded = false;
        }
        if is_cloud {
            guard.llm_ready = has_cloud_key;
        }
        (
            guard.snapshot(),
            changed,
            dir,
            lang,
            w_changed,
            startup_sync_changed,
            mode_changed,
            target_mode,
            guard.config.clone(),
        )
    };
    if startup_sync_changed {
        let auto_start = cfg_snapshot.auto_start_on_login;
        let wake_daemon = cfg_snapshot.hotkey_wake_daemon_enabled;
        std::thread::spawn(move || {
            platform::sync_startup_and_wake_daemon(auto_start, wake_daemon);
        });
    }
    if need_reload_asr {
        if let Ok(mut guard) = state.asr_engine.lock() {
            *guard = None;
        }
        let reload_app = app.clone();
        let hw_for_reload = cfg_snapshot.hotwords.clone();
        std::thread::spawn(move || {
            let _ = ensure_asr_loaded(&reload_app, &asr_dir, &asr_lang, new_asr_mode, &hw_for_reload);
        });
    }
    if asr_mode_changed {
        match new_asr_mode {
            AsrEngineMode::WhisperTurbo => {
                let w_app = app.clone();
                let w_cfg = cfg_snapshot;
                std::thread::spawn(move || {
                    let (bin_path, model_path) = whisper_server::resolve_whisper_paths(&w_cfg);
                    if bin_path.is_file() && model_path.is_file() {
                        let use_gpu =
                            w_cfg.llm_backend == LlmBackend::Cuda || cfg!(target_os = "macos");
                        let st = w_app.state::<AppState>();
                        let already_alive = st
                            .whisper_server
                            .lock()
                            .ok()
                            .and_then(|mut g| g.as_mut().map(|h| h.is_alive()))
                            .unwrap_or(false);
                        if !already_alive {
                            if let Ok(handle) = WhisperServerHandle::spawn(
                                &bin_path,
                                &model_path,
                                &w_cfg.whisper_server_url,
                                use_gpu,
                            ) {
                                if let Ok(mut srv) = st.whisper_server.lock() {
                                    *srv = Some(handle);
                                }
                                if let Ok(mut rt) = st.runtime.lock() {
                                    rt.whisper_server_running = true;
                                    rt.whisper_ready = false;
                                }
                                emit_snapshot(&w_app, &st);
                                spawn_whisper_readiness_watcher(
                                    w_app.clone(),
                                    w_cfg.whisper_server_url.clone(),
                                );
                            }
                        }
                    }
                });
            }
            AsrEngineMode::SenseVoice
            | AsrEngineMode::Qwen3Asr06B
            | AsrEngineMode::Qwen3Asr17B => {
                if let Ok(mut srv) = state.whisper_server.lock() {
                    if let Some(mut handle) = srv.take() {
                        handle.stop();
                    }
                }
                if let Ok(mut rt) = state.runtime.lock() {
                    rt.whisper_server_running = false;
                    rt.whisper_ready = false;
                }
                emit_snapshot(&app, &state);
            }
        }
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
async fn detect_system_hardware(
    state: State<'_, AppState>,
) -> Result<installer::SystemHardwareInfo, String> {
    let current_root = state
        .runtime
        .lock()
        .map_err(|_| "runtime state lock poisoned".to_string())?
        .config
        .models_root_dir
        .clone();
    tauri::async_runtime::spawn_blocking(move || installer::detect_system_hardware(&current_root))
        .await
        .map_err(|e| format!("hardware probe task failed: {e}"))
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
    let is_cloud_setup = request.engine_source == EngineSource::Cloud;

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
                title: if is_cloud_setup {
                    "本地推理引擎 (按需免下载)".to_string()
                } else {
                    "llama.cpp 推理引擎".to_string()
                },
                status: "pending".to_string(),
                detail: if is_cloud_setup {
                    "云端引擎模式默认跳过"
                } else {
                    "等待开始"
                }
                .to_string(),
                percent: 0.0,
                downloaded_mb: 0.0,
                total_mb: 0.0,
                speed_mb_s: 0.0,
            },
            installer::SetupStepProgress {
                id: "asr".to_string(),
                title: "前置语音识别双引擎 (必装)".to_string(),
                status: "pending".to_string(),
                detail: "等待开始".to_string(),
                percent: 0.0,
                downloaded_mb: 0.0,
                total_mb: 0.0,
                speed_mb_s: 0.0,
            },
            installer::SetupStepProgress {
                id: "llm".to_string(),
                title: if is_cloud_setup {
                    "云端大模型 API 配置".to_string()
                } else {
                    "Qwen3.5 大语言模型".to_string()
                },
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

        // Step 2: Inference runtime (skipped in Cloud mode, or GenieX QNN / llama.cpp in Local mode)
        steps[1].status = "active".to_string();
        let is_qnn = !is_cloud_setup && request.backend == LlmBackend::QnnNpu;
        let llama_bin_name = installer::llama_binary_name();
        let llama_exe = llama_dir.join(llama_bin_name);
        let mut resolved_geniex_exe: Option<PathBuf> = None;

        if is_cloud_setup {
            steps[1].status = "done".to_string();
            steps[1].percent = 100.0;
            steps[1].detail = "云端模式已跳过本地推理引擎下载".to_string();
        } else if is_qnn {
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

        if is_cloud_setup {
            let mut cloud_cfg = request.cloud_api.clone().unwrap_or_default();
            if cloud_cfg.api_key.trim() == secrets::MASKED_KEY_SENTINEL {
                if let Some(saved_key) = app_clone
                    .state::<AppState>()
                    .runtime
                    .lock()
                    .ok()
                    .map(|rt| rt.config.cloud_api.api_key.clone())
                {
                    cloud_cfg.api_key = saved_key;
                }
            }
            if cloud_cfg.api_key.trim().is_empty() {
                fail_step(
                    &app_clone,
                    &mut steps,
                    3,
                    "云端引擎需要先填入有效的 API Key（DeepSeek / OpenAI / Anthropic）".to_string(),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            let detected = llm::detect_cloud_api(
                &cloud_cfg.api_key,
                &cloud_cfg.base_url,
                cloud_cfg.api_format,
                &cloud_cfg.model,
            );
            active_model_label = detected.model.clone();
            steps[3].status = "done".to_string();
            steps[3].percent = 100.0;
            steps[3].detail = format!(
                "已绑定云端引擎：{} ({})",
                detected.provider_name, detected.model
            );
        } else if is_qnn {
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

        let (base_url, asr_lang, effective_cloud_cfg) = {
            let mut rt = match st.runtime.lock() {
                Ok(g) => g,
                Err(_) => {
                    fail_step(&app_clone, &mut steps, 4, "内部状态锁异常".to_string());
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
            };
            rt.config.models_root_dir = models_root_str;
            rt.config.asr_model_dir = asr_dir_str.clone();
            rt.config.download_mirror = request.mirror;
            rt.config.custom_mirror_base = request.custom_mirror_base.clone();
            if is_cloud_setup {
                let mut cloud_cfg = request
                    .cloud_api
                    .clone()
                    .unwrap_or_else(|| rt.config.cloud_api.clone());
                if cloud_cfg.api_key.trim() == secrets::MASKED_KEY_SENTINEL {
                    cloud_cfg.api_key = rt.config.cloud_api.api_key.clone();
                }
                let detected = llm::detect_cloud_api(
                    &cloud_cfg.api_key,
                    &cloud_cfg.base_url,
                    cloud_cfg.api_format,
                    &cloud_cfg.model,
                );
                cloud_cfg.provider_name = detected.provider_name;
                cloud_cfg.base_url = detected.base_url;
                cloud_cfg.model = detected.model;
                rt.config.engine_source = EngineSource::Cloud;
                rt.config.cloud_api = cloud_cfg.clone();
                rt.config.setup_completed = true;
                rt.asr_loaded = false;
                rt.llm_ready = false;
                rt.llm_server_running = false;
                if let Err(e) = storage::save_config(&st.data_dir, &rt.config) {
                    fail_step(&app_clone, &mut steps, 4, format!("保存配置失败: {e}"));
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
                (
                    rt.config.llm_base_url.clone(),
                    rt.config.asr_language.clone(),
                    Some(cloud_cfg),
                )
            } else {
                rt.config.engine_source = EngineSource::Local;
                rt.config.llm_binary_path = active_bin_str.clone();
                rt.config.llm_model_path = active_model_path.clone();
                rt.config.llm_model = active_model_label.clone();
                if is_qnn {
                    rt.config.llm_base_url = installer::GENIEX_DEFAULT_BASE_URL.to_string();
                } else if rt.config.llm_base_url == installer::GENIEX_DEFAULT_BASE_URL {
                    rt.config.llm_base_url = "http://127.0.0.1:18080".to_string();
                }
                rt.config.llm_tier = request.tier;
                rt.config.llm_backend = request.backend;
                rt.config.setup_completed = true;
                rt.asr_loaded = false;
                rt.llm_ready = false;
                rt.llm_server_running = false;
                if let Err(e) = storage::save_config(&st.data_dir, &rt.config) {
                    fail_step(&app_clone, &mut steps, 4, format!("保存配置失败: {e}"));
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
                (
                    rt.config.llm_base_url.clone(),
                    rt.config.asr_language.clone(),
                    None,
                )
            }
        };

        steps[4].percent = 45.0;
        steps[4].detail = "正在预加载语音识别引擎...".to_string();
        emit_setup_state(&app_clone, &steps, "verify", false, false, None);

        let (setup_asr_mode, setup_hw) = {
            let st_guard = app_clone.state::<AppState>();
            let rt_g = st_guard.runtime.lock().unwrap();
            (rt_g.config.asr_engine_mode, rt_g.config.hotwords.clone())
        };
        if ensure_asr_loaded(&app_clone, &asr_dir_str, &asr_lang, setup_asr_mode, &setup_hw)
            .is_none()
        {
            fail_step(&app_clone, &mut steps, 4, "语音识别模型加载失败，请检查 ASR 文件完整性".to_string());
            running_flag.store(false, Ordering::SeqCst);
            return;
        }

        if let Some(cloud_cfg) = effective_cloud_cfg {
            steps[4].percent = 72.0;
            steps[4].detail = format!("正在验证云端 API 连通性 ({})...", active_model_label);
            emit_setup_state(&app_clone, &steps, "verify", false, false, None);

            let cloud_status = llm::test_cloud_connection(&cloud_cfg).await;
            if !cloud_status.reachable {
                fail_step(&app_clone, &mut steps, 4, cloud_status.message);
                running_flag.store(false, Ordering::SeqCst);
                return;
            }

            if let Ok(mut rt) = st.runtime.lock() {
                rt.llm_server_running = false;
                rt.llm_ready = true;
                rt.asr_loaded = true;
                rt.setup_required = false;
                rt.last_error = None;
            }
            emit_snapshot(&app_clone, &st);

            steps[4].status = "done".to_string();
            steps[4].percent = 100.0;
            steps[4].detail = cloud_status.message;
            emit_setup_state(&app_clone, &steps, "verify", true, false, None);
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

fn lock_vault_and_clear_sensitive_runtime(
    app: &AppHandle,
    st: &AppState,
    emit_always: bool,
) -> Result<VaultStatus, String> {
    let (was_unlocked, status) = {
        let mut v = st
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        let was_unlocked = v.is_unlocked();
        if was_unlocked {
            v.lock();
        }
        (was_unlocked, v.status(&st.logs_dir))
    };

    if vault::is_vault_initialized(&st.logs_dir) {
        st.clear_in_memory_personal_memories();
        let mut clear_meeting = false;
        if let Ok(mut rt) = st.runtime.lock() {
            if rt.meeting.current_record.is_some() {
                rt.meeting.current_record = None;
                clear_meeting = true;
            }
            if rt.meeting.status == MeetingStatus::Completed {
                rt.meeting.status = MeetingStatus::Idle;
                clear_meeting = true;
            }
        }
        if clear_meeting {
            emit_meeting_state(app, st);
        }
    }

    if was_unlocked || emit_always {
        let _ = app.emit("vault-locked", ());
    }
    Ok(status)
}

#[tauri::command]
fn hide_main_window(app: AppHandle) {
    let st = app.state::<AppState>();
    let _ = lock_vault_and_clear_sensitive_runtime(&app, &st, false);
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
    platform::reset_hotkey_capture_state();
}

#[tauri::command]
fn get_today_log(state: State<'_, AppState>, scope: Option<RecordScope>) -> String {
    if vault::is_vault_initialized(&state.logs_dir) {
        return String::new();
    }
    let scope = scope.unwrap_or(RecordScope::Local);
    let scoped_dir = vault::scoped_logs_dir(&state.logs_dir, scope);
    let scoped_text = storage::read_today_log(&scoped_dir);
    if !scoped_text.trim().is_empty() {
        return scoped_text;
    }
    if scope == RecordScope::Local {
        return storage::read_today_log(&state.logs_dir);
    }
    String::new()
}

fn emit_history_worker_status(app: &AppHandle, state: &AppState, status: HistoryWorkerStatus) {
    if let Ok(mut guard) = state.history_worker_status.lock() {
        *guard = status.clone();
    }
    let _ = app.emit("history-worker-status", status);
}

#[tauri::command]
fn get_vault_status(state: State<'_, AppState>) -> Result<VaultStatus, String> {
    let mut vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    Ok(vault.status(&state.logs_dir))
}

#[tauri::command]
fn setup_vault_pin(
    state: State<'_, AppState>,
    pin: String,
    confirm_pin: String,
) -> Result<VaultStatus, String> {
    let mut vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let st = vault.setup_pin_with_hook(&state.logs_dir, &pin, &confirm_pin, |pk| {
        meeting::migrate_plaintext_meetings_to_vault(&state.meetings_dir, pk)
    })?;
    state.hydrate_personal_memories_locked(&vault);
    Ok(st)
}

#[tauri::command]
fn unlock_vault(state: State<'_, AppState>, pin: String) -> Result<VaultStatus, String> {
    let mut vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let st = vault.unlock(&state.logs_dir, &pin)?;
    state.hydrate_personal_memories_locked(&vault);
    Ok(st)
}

#[tauri::command]
fn lock_vault(app: AppHandle, state: State<'_, AppState>) -> Result<VaultStatus, String> {
    lock_vault_and_clear_sensitive_runtime(&app, &state, true)
}

#[tauri::command]
fn change_vault_pin(
    state: State<'_, AppState>,
    old_pin: String,
    new_pin: String,
    confirm_pin: String,
) -> Result<VaultStatus, String> {
    let mut vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    vault.change_pin(&state.logs_dir, &old_pin, &new_pin, &confirm_pin)
}

#[tauri::command]
fn reset_vault_and_wipe(app: AppHandle, state: State<'_, AppState>) -> Result<VaultStatus, String> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    state.clear_today_buffers(&today);
    state.clear_in_memory_personal_memories();
    let st = {
        let mut vault = state
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        vault.reset_and_wipe_all(&state.logs_dir, Some(&state.meetings_dir))?
    };
    if let Ok(mut rt) = state.runtime.lock() {
        rt.meeting.current_record = None;
        if rt.meeting.status == MeetingStatus::Completed {
            rt.meeting.status = MeetingStatus::Idle;
        }
    }
    emit_meeting_state(&app, &state);
    let _ = app.emit("vault-locked", ());
    Ok(st)
}

#[tauri::command]
fn get_history_timeline(
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<Vec<TimelineDayNode>, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let dates = vault.list_log_dates_scoped(&state.logs_dir, scope)?;
    let mut nodes = Vec::with_capacity(dates.len());
    for date in dates {
        let entries = vault.read_day_entries_scoped(&state.logs_dir, scope, &date)?;
        let fp = history_projects::compute_entries_fingerprint(&entries);
        let summary_opt = vault
            .load_summary_decrypted_scoped(&state.logs_dir, scope, &date)
            .ok()
            .flatten()
            .and_then(|b| serde_json::from_slice::<DailyProjectSummary>(&b).ok());
        let (summarized, keywords, overview, project_count) = match summary_opt {
            Some(s) => (
                s.source_fingerprint == fp,
                s.keywords,
                s.overview,
                s.projects.len(),
            ),
            None => (false, Vec::new(), String::new(), 0),
        };
        nodes.push(TimelineDayNode {
            date,
            entry_count: entries.len(),
            summarized,
            keywords,
            overview,
            project_count,
        });
    }
    Ok(nodes)
}

#[tauri::command]
fn get_day_review_detail(
    state: State<'_, AppState>,
    date: String,
    scope: Option<RecordScope>,
) -> Result<DayReviewDetail, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let entries = vault.read_day_entries_scoped(&state.logs_dir, scope, &date)?;
    let summary = vault
        .load_summary_decrypted_scoped(&state.logs_dir, scope, &date)
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice::<DailyProjectSummary>(&b).ok());
    Ok(DayReviewDetail {
        date,
        summary,
        entries,
    })
}

#[tauri::command]
async fn summarize_history_day_now(
    app: AppHandle,
    state: State<'_, AppState>,
    date: String,
    scope: Option<RecordScope>,
) -> Result<DailyProjectSummary, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let entries = {
        let vault = state
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        vault.read_day_entries_scoped(&state.logs_dir, scope, &date)?
    };
    if entries.is_empty() {
        return Err("当天暂无可整理的转换记录".to_string());
    }

    let (endpoint, history_prompt) = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        let ep = match scope {
            RecordScope::Local => {
                if !rt.llm_ready {
                    return Err(
                        "本地大模型未就绪：为严格隔离隐私，本地记录仅允许由本地模型整理，请先启动本地引擎"
                            .to_string(),
                    );
                }
                llm::resolve_local_endpoint(&rt.config)
            }
            RecordScope::Cloud => llm::resolve_cloud_only_endpoint(&rt.config).ok_or_else(|| {
                "云端引擎尚未就绪或未完成首次隐私授权确认，无法整理云端历史记录".to_string()
            })?,
        };
        (ep, rt.config.system_prompts.history_projects.clone())
    };

    let summary = history_projects::summarize_day_entries(
        &endpoint,
        &history_prompt,
        &date,
        &entries,
        None,
    )
    .await?;
    let json_bytes =
        serde_json::to_vec(&summary).map_err(|e| format!("序列化总结失败: {e}"))?;
    vault::save_summary_encrypted_or_plain_scoped(&state.logs_dir, scope, &date, &json_bytes)?;
    ingest_summary_into_personal_memory(&app, &state, scope, Some(&summary), &entries);
    let _ = app.emit("history-projects-updated", &date);
    emit_history_worker_status(
        &app,
        &state,
        HistoryWorkerStatus::idle("历史项目已同步整理"),
    );
    Ok(summary)
}

#[tauri::command]
fn export_day_log_markdown(
    state: State<'_, AppState>,
    date: String,
    scope: Option<RecordScope>,
) -> Result<String, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let entries = vault.read_day_entries_scoped(&state.logs_dir, scope, &date)?;
    Ok(vault::format_day_markdown(&date, &entries))
}

#[tauri::command]
fn get_history_worker_status(state: State<'_, AppState>) -> HistoryWorkerStatus {
    state
        .history_worker_status
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| HistoryWorkerStatus::idle("等待空闲时段整理"))
}

#[derive(Debug, Clone, serde::Serialize)]
struct EditHistoryEntryResult {
    entry: vault::StoredLogEntry,
    learned: personal_memory::EditLearnSummary,
    memory: personal_memory::PersonalMemoryStore,
}

fn ensure_memory_unlocked_if_vault(state: &AppState) -> Result<(), String> {
    let vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    vault.require_unlocked(&state.logs_dir)
}

fn persist_personal_memory_scope(
    app: &AppHandle,
    state: &AppState,
    scope: RecordScope,
    store: &personal_memory::PersonalMemoryStore,
) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(store).map_err(|e| format!("序列化个人记忆失败: {e}"))?;
    vault::save_memory_encrypted_or_plain_scoped(&state.logs_dir, scope, &bytes)?;
    let _ = app.emit("personal-memory-updated", scope);
    Ok(())
}

fn observe_entry_into_personal_memory(
    app: &AppHandle,
    state: &AppState,
    scope: RecordScope,
    entry: &vault::StoredLogEntry,
) {
    let vault_ready = state
        .vault
        .lock()
        .map(|v| !vault::is_vault_initialized(&state.logs_dir) || v.is_unlocked())
        .unwrap_or(false);
    if !vault_ready {
        return;
    }

    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let updated_snapshot = {
        let Ok(mut guard) = target.lock() else {
            return;
        };
        if !personal_memory::observe_dictation_entry(&mut guard, entry) {
            return;
        }
        guard.clone()
    };
    let _ = persist_personal_memory_scope(app, state, scope, &updated_snapshot);
}

fn ingest_summary_into_personal_memory(
    app: &AppHandle,
    state: &AppState,
    scope: RecordScope,
    summary: Option<&DailyProjectSummary>,
    entries: &[vault::StoredLogEntry],
) {
    // Only ingest directly into decrypted memory when Vault is uninitialized or unlocked,
    // preventing overwriting encrypted .shionmem with an empty unhydrated memory while locked.
    let vault_ready = state
        .vault
        .lock()
        .map(|v| !vault::is_vault_initialized(&state.logs_dir) || v.is_unlocked())
        .unwrap_or(false);
    if !vault_ready {
        return;
    }

    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let updated_snapshot = {
        let Ok(mut guard) = target.lock() else {
            return;
        };
        personal_memory::ingest_daily_summary(&mut guard, summary, entries);
        guard.clone()
    };
    let _ = persist_personal_memory_scope(app, state, scope, &updated_snapshot);
}

#[tauri::command]
fn edit_history_entry_and_learn(
    app: AppHandle,
    state: State<'_, AppState>,
    date: String,
    entry_id: String,
    new_polished_text: String,
    scope: Option<RecordScope>,
) -> Result<EditHistoryEntryResult, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let cleaned = new_polished_text.trim();
    if cleaned.is_empty() {
        return Err("修改后的内容不能为空".to_string());
    }

    let (before_entry, updated_entry) = {
        let vault = state
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        vault.update_day_entry_scoped(&state.logs_dir, scope, &date, &entry_id, cleaned)?
    };
    state.update_today_buffer_entry(scope, &date, &entry_id, cleaned);

    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let (learned, mem_snapshot) = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        let summary = personal_memory::learn_from_manual_edit(&mut guard, &before_entry, cleaned);
        (summary, guard.clone())
    };
    persist_personal_memory_scope(&app, &state, scope, &mem_snapshot)?;

    Ok(EditHistoryEntryResult {
        entry: updated_entry,
        learned,
        memory: mem_snapshot,
    })
}

#[tauri::command]
fn get_personal_memory(
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    Ok(state.snapshot_personal_memory(scope))
}

#[tauri::command]
fn analyze_history_for_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let days = {
        let vault = state
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        let dates = vault.list_log_dates_scoped(&state.logs_dir, scope)?;
        let mut list = Vec::with_capacity(dates.len());
        for date in dates.into_iter().rev() {
            let entries = vault.read_day_entries_scoped(&state.logs_dir, scope, &date)?;
            let summary = vault
                .load_summary_decrypted_scoped(&state.logs_dir, scope, &date)
                .ok()
                .flatten()
                .and_then(|b| serde_json::from_slice::<DailyProjectSummary>(&b).ok());
            list.push((date, entries, summary));
        }
        list
    };

    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        personal_memory::rebuild_from_history(&mut guard, &days);
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn update_memory_rule_status(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    rule_id: String,
    status: personal_memory::MemoryItemStatus,
    delete: Option<bool>,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        if delete.unwrap_or(false) {
            guard.correction_rules.retain(|r| r.id != rule_id);
        } else if let Some(rule) = guard.correction_rules.iter_mut().find(|r| r.id == rule_id) {
            rule.status = status;
            if status == personal_memory::MemoryItemStatus::Active {
                rule.confidence = rule.confidence.max(0.95);
            }
            rule.updated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        }
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn upsert_memory_correction_rule(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    wrong: String,
    right: String,
    app_context_hint: Option<String>,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    if wrong.trim().is_empty() || right.trim().is_empty() {
        return Err("纠错词条的错误写法和标准写法均不能为空".to_string());
    }
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        personal_memory::upsert_correction_rule(
            &mut guard,
            &wrong,
            &right,
            0.98,
            "manual_add",
            app_context_hint.as_deref(),
            true,
        );
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn update_discovered_term_status(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    term_id: String,
    status: personal_memory::MemoryItemStatus,
    delete: Option<bool>,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        if delete.unwrap_or(false) {
            guard.discovered_terms.retain(|t| t.id != term_id);
        } else if let Some(term) = guard.discovered_terms.iter_mut().find(|t| t.id == term_id) {
            term.status = status;
            if status == personal_memory::MemoryItemStatus::Active {
                term.confidence = term.confidence.max(0.95);
            }
            term.updated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        }
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn upsert_app_style_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    profile: personal_memory::AppStyleProfile,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    if profile.app_key.trim().is_empty() {
        return Err("应用标识不能为空".to_string());
    }
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        let mut next = profile;
        next.updated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        if let Some(pos) = guard
            .app_profiles
            .iter()
            .position(|p| p.app_key == next.app_key)
        {
            guard.app_profiles[pos] = next;
        } else {
            guard.app_profiles.push(next);
        }
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn delete_app_style_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    app_key: String,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        guard.app_profiles.retain(|p| p.app_key != app_key);
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn upsert_project_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    project: personal_memory::ProjectMemory,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    if project.name.trim().is_empty() {
        return Err("项目名称不能为空".to_string());
    }
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        let mut next = project;
        if next.id.trim().is_empty() {
            next.id = format!("proj_{}", chrono::Local::now().timestamp_millis());
        }
        next.updated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        if let Some(pos) = guard
            .project_memories
            .iter()
            .position(|p| p.id == next.id || p.name.eq_ignore_ascii_case(&next.name))
        {
            guard.project_memories[pos] = next;
        } else {
            guard.project_memories.push(next);
        }
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn delete_project_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    project_id: String,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        let removed_name = guard
            .project_memories
            .iter()
            .find(|p| p.id == project_id)
            .map(|p| p.name.clone());
        guard.project_memories.retain(|p| p.id != project_id);
        if removed_name.is_some() && guard.active_focus_project == removed_name {
            guard.active_focus_project = None;
        }
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn set_active_focus_project(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    project_name: Option<String>,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        guard.active_focus_project = project_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn update_personal_style_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    style_profile: personal_memory::PersonalStyleProfile,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        guard.style_profile = style_profile;
        guard.style_profile.updated_at =
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn clear_personal_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<personal_memory::PersonalMemoryStore, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    ensure_memory_unlocked_if_vault(&state)?;
    let target = match scope {
        RecordScope::Local => &state.personal_memory_local,
        RecordScope::Cloud => &state.personal_memory_cloud,
    };
    let snapshot = {
        let mut guard = target
            .lock()
            .map_err(|_| "personal memory lock poisoned".to_string())?;
        *guard = personal_memory::PersonalMemoryStore::default();
        guard.clone()
    };
    persist_personal_memory_scope(&app, &state, scope, &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
fn clear_context(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    if let Ok(mut guard) = state.recent_context.lock() {
        guard.0.clear();
        guard.1 = None;
        guard.2 = 0;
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
async fn start_listening(app: AppHandle) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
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
    })
    .await
    .map_err(|e| format!("start listening task failed: {e}"))?
}

#[tauri::command]
async fn stop_listening(app: AppHandle) -> Result<AudioStopResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let is_quick = {
            let rt = state
                .runtime
                .lock()
                .map_err(|_| "runtime state lock poisoned".to_string())?;
            rt.config.mode == InputMode::Quick
        };
        finish_listening_internal(&app, is_quick)
    })
    .await
    .map_err(|e| format!("stop listening task failed: {e}"))?
}

#[tauri::command]
async fn toggle_manual_listening(app: AppHandle) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let is_listening = state
            .recorder
            .lock()
            .map_err(|_| "recorder lock poisoned".to_string())?
            .is_some();
        if is_listening {
            let is_quick = state
                .runtime
                .lock()
                .map(|rt| rt.config.mode == InputMode::Quick)
                .unwrap_or(true);
            finish_listening_internal(&app, is_quick)?;
            let rt = state
                .runtime
                .lock()
                .map_err(|_| "runtime state lock poisoned".to_string())?;
            return Ok(rt.snapshot());
        }
        let is_polishing = state
            .runtime
            .lock()
            .map(|rt| rt.phase == AppPhase::Polishing)
            .unwrap_or(false);
        if is_polishing {
            cancel_listening_internal(&app)?;
            let rt = state
                .runtime
                .lock()
                .map_err(|_| "runtime state lock poisoned".to_string())?;
            return Ok(rt.snapshot());
        }
        match begin_listening_internal(&app, TriggerMode::Hold) {
            Ok(snap) => Ok(snap),
            Err(err) => {
                report_listening_start_error(&app, err.clone());
                Err(err)
            }
        }
    })
    .await
    .map_err(|e| format!("toggle manual listening task failed: {e}"))?
}

#[tauri::command]
async fn cancel_listening(app: AppHandle) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        cancel_listening_internal(&app)?;
        let state = app.state::<AppState>();
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        Ok(rt.snapshot())
    })
    .await
    .map_err(|e| format!("cancel listening task failed: {e}"))?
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
    state.mark_user_activity();
    let (endpoint, system_prompts, mut hotwords) = {
        let mut guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        guard.phase = AppPhase::Polishing;
        guard.partial_text = raw_text.clone();
        guard.last_error = None;
        let ep = llm::resolve_active_endpoint(&guard.config);
        let llm_hw = llm::scoped_hotwords(&guard.config, ep.is_cloud).to_vec();
        (
            ep,
            guard.config.system_prompts.clone(),
            llm_hw,
        )
    };
    let model = endpoint.model.clone();
    let log_scope = RecordScope::from_engine_source(if endpoint.is_cloud {
        EngineSource::Cloud
    } else {
        EngineSource::Local
    });
    let mem_snap = state.snapshot_personal_memory(log_scope);
    let mem_ctx = personal_memory::build_dictation_memory_context(&mem_snap, None, &raw_text);
    for extra in mem_ctx.extra_hotwords {
        if !hotwords.iter().any(|h| h.eq_ignore_ascii_case(&extra)) {
            hotwords.push(extra);
        }
    }
    emit_snapshot(&app, &state);

    let pre_corrected = hotwords::apply_pinyin_hotwords(&raw_text, &hotwords);
    let outcome = llm::polish_text_via_endpoint_with_memory(
        &endpoint,
        template,
        PunctuationStyle::Smart,
        &hotwords,
        None,
        None,
        mem_ctx.memory_prompt_hint.as_deref(),
        &pre_corrected,
        &system_prompts,
    )
    .await;

    let log_entry = match &outcome {
        Ok(res) => ConversionLogEntry {
            mode_label: "诊断工作台".to_string(),
            template_label: llm::template_label(template).to_string(),
            model: res.model.clone(),
            duration_ms: Some(res.duration_ms),
            raw_text: raw_text.clone(),
            polished_text: res.cleaned_text.clone(),
            delivery_status: "工作台输出".to_string(),
            app_context: String::new(),
        },
        Err(err) => ConversionLogEntry {
            mode_label: "诊断工作台".to_string(),
            template_label: llm::template_label(template).to_string(),
            model: model.clone(),
            duration_ms: None,
            raw_text: raw_text.clone(),
            polished_text: String::new(),
            delivery_status: format!("整理失败: {err}"),
            app_context: String::new(),
        },
    };
    let (log_path, stored_opt) = match vault::append_encrypted_or_plain_log_scoped(
        &state.logs_dir,
        log_scope,
        &log_entry,
    ) {
        Ok((p, stored)) => (Some(p.to_string_lossy().to_string()), Some(stored)),
        Err(_) => (None, None),
    };
    if let Some(stored) = stored_opt {
        state.record_today_entry(log_scope, stored);
    }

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
    let (engine_source, cloud_api, base_url, model) = {
        let guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        (
            guard.config.engine_source,
            guard.config.cloud_api.clone(),
            guard.config.llm_base_url.clone(),
            guard.config.llm_model.clone(),
        )
    };

    if engine_source == EngineSource::Cloud {
        let detected = llm::detect_cloud_api(
            &cloud_api.api_key,
            &cloud_api.base_url,
            cloud_api.api_format,
            &cloud_api.model,
        );
        let has_key = !cloud_api.api_key.trim().is_empty();
        let format_label = match detected.resolved_format {
            CloudApiFormat::Anthropic => "Anthropic",
            CloudApiFormat::Openai | CloudApiFormat::Auto => "OpenAI",
        };
        let status = LlmHealthStatus {
            reachable: has_key,
            status_code: has_key.then_some(200),
            message: if has_key {
                format!(
                    "云端引擎已就绪：{} ({} · {})",
                    detected.provider_name, format_label, detected.model
                )
            } else {
                "云端引擎已选中，请填入 API Key".to_string()
            },
            base_url: detected.base_url,
            model: detected.model,
        };
        let changed = {
            let mut guard = state
                .runtime
                .lock()
                .map_err(|_| "runtime state lock poisoned".to_string())?;
            let prev = guard.llm_ready;
            guard.llm_ready = has_key;
            prev != guard.llm_ready
        };
        if changed {
            emit_snapshot(&app, &state);
        }
        return Ok(status);
    }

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
fn detect_cloud_api_config(
    state: State<'_, AppState>,
    mut api_key: String,
    base_url: String,
    api_format: CloudApiFormat,
    model: String,
) -> llm::DetectedCloudEndpoint {
    if api_key.trim() == secrets::MASKED_KEY_SENTINEL {
        if let Ok(rt) = state.runtime.lock() {
            api_key = rt.config.cloud_api.api_key.clone();
        }
    }
    llm::detect_cloud_api(&api_key, &base_url, api_format, &model)
}

#[tauri::command]
async fn test_cloud_api_connection(
    app: AppHandle,
    state: State<'_, AppState>,
    mut cloud_api: CloudApiConfig,
) -> Result<LlmHealthStatus, String> {
    if cloud_api.api_key.trim() == secrets::MASKED_KEY_SENTINEL {
        if let Ok(rt) = state.runtime.lock() {
            cloud_api.api_key = rt.config.cloud_api.api_key.clone();
        }
    }
    let status = llm::test_cloud_connection(&cloud_api).await;
    let is_cloud = state
        .runtime
        .lock()
        .map(|rt| rt.config.engine_source == EngineSource::Cloud)
        .unwrap_or(false);
    if is_cloud {
        if let Ok(mut rt) = state.runtime.lock() {
            rt.llm_ready = status.reachable;
        }
        emit_snapshot(&app, &state);
    }
    Ok(status)
}

#[tauri::command]
fn get_default_system_prompts() -> SystemPromptConfig {
    llm::default_system_prompts()
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("仅支持打开 http/https 链接".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .args(["/C", "start", "", trimmed])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("无法打开浏览器: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("无法打开浏览器: {e}"))?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("无法打开浏览器: {e}"))?;
        Ok(())
    }
}

#[tauri::command]
fn check_asr_status(state: State<'_, AppState>) -> Result<AsrModelStatus, String> {
    let (dir, mode) = {
        let guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        (guard.config.asr_model_dir.clone(), guard.config.asr_engine_mode)
    };
    Ok(asr::check_asr_models_for_mode(&dir, mode))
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

fn spawn_whisper_readiness_watcher(app: AppHandle, base_url: String) {
    tauri::async_runtime::spawn(async move {
        for _ in 0..75 {
            let st = app.state::<AppState>();
            if whisper_server::check_whisper_health(&base_url).await {
                if let Ok(mut rt) = st.runtime.lock() {
                    rt.whisper_server_running = true;
                    rt.whisper_ready = true;
                    rt.last_error = None;
                }
                emit_snapshot(&app, &st);
                break;
            }
            let exited = st
                .whisper_server
                .lock()
                .ok()
                .and_then(|mut g| g.as_mut().map(|h| !h.is_alive()))
                .unwrap_or(false);
            if exited {
                if let Ok(mut srv) = st.whisper_server.lock() {
                    srv.take();
                }
                if let Ok(mut rt) = st.runtime.lock() {
                    rt.whisper_server_running = false;
                    rt.whisper_ready = false;
                    rt.last_error =
                        Some("whisper-server 启动后异常退出，请查看 whisper-server.log".to_string());
                }
                emit_snapshot(&app, &st);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
    });
}

#[tauri::command]
async fn check_whisper_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WhisperStatus, String> {
    let cfg = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.config.clone()
    };

    let (bin_path, model_path) = whisper_server::resolve_whisper_paths(&cfg);
    let binary_present = bin_path.is_file();
    let model_present = model_path.is_file();
    let installed = binary_present && model_present;
    let cuda_ready = if cfg!(target_os = "macos") {
        std::env::consts::ARCH == "aarch64"
    } else {
        bin_path
            .parent()
            .map(|p| p.join("ggml-cuda.dll").is_file())
            .unwrap_or(false)
    };
    let alive = state
        .whisper_server
        .lock()
        .ok()
        .and_then(|mut g| g.as_mut().map(|h| h.is_alive()))
        .unwrap_or(false);
    let reachable = if installed {
        whisper_server::check_whisper_health(&cfg.whisper_server_url).await
    } else {
        false
    };

    let changed = {
        let mut rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        let prev_run = rt.whisper_server_running;
        let prev_ready = rt.whisper_ready;
        rt.whisper_server_running = alive || reachable;
        rt.whisper_ready = reachable;
        prev_run != rt.whisper_server_running || prev_ready != rt.whisper_ready
    };
    if changed {
        emit_snapshot(&app, &state);
    }

    let message = if reachable {
        if cuda_ready {
            "Whisper-Large-v3-Turbo 在线（GPU CUDA / Metal 加速 + 原生热词）".to_string()
        } else {
            "Whisper-Large-v3-Turbo 在线（CPU 推理 + 原生热词）".to_string()
        }
    } else if alive {
        "正在加载 Whisper-Large-v3-Turbo 权重...".to_string()
    } else if installed {
        "Whisper-Large-v3-Turbo 已安装，服务未启动".to_string()
    } else {
        "尚未安装 Whisper-Large-v3-Turbo 可选高精度识别包".to_string()
    };

    Ok(WhisperStatus {
        installed,
        binary_present,
        model_present,
        binary_path: bin_path.to_string_lossy().to_string(),
        model_path: model_path.to_string_lossy().to_string(),
        cuda_ready,
        server_running: alive || reachable,
        server_reachable: reachable,
        message,
    })
}

#[tauri::command]
fn start_whisper_server(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let cfg = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.config.clone()
    };
    let (bin_path, model_path) = whisper_server::resolve_whisper_paths(&cfg);
    let use_gpu = cfg.llm_backend == LlmBackend::Cuda || cfg!(target_os = "macos");

    {
        let mut srv = state
            .whisper_server
            .lock()
            .map_err(|_| "whisper server lock poisoned".to_string())?;
        if let Some(ref mut existing) = *srv {
            if existing.is_alive() {
                let mut rt = state.runtime.lock().unwrap();
                rt.whisper_server_running = true;
                return Ok(rt.snapshot());
            }
        }
        let handle =
            WhisperServerHandle::spawn(&bin_path, &model_path, &cfg.whisper_server_url, use_gpu)?;
        *srv = Some(handle);
    }

    let snap = {
        let mut rt = state.runtime.lock().unwrap();
        rt.whisper_server_running = true;
        rt.whisper_ready = false;
        rt.last_error = None;
        rt.snapshot()
    };
    let _ = app.emit("state-changed", &snap);
    spawn_whisper_readiness_watcher(app, cfg.whisper_server_url);
    Ok(snap)
}

#[tauri::command]
fn stop_whisper_server(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    {
        let mut srv = state
            .whisper_server
            .lock()
            .map_err(|_| "whisper server lock poisoned".to_string())?;
        if let Some(mut handle) = srv.take() {
            handle.stop();
        }
    }
    let snap = {
        let mut rt = state.runtime.lock().unwrap();
        rt.whisper_server_running = false;
        rt.whisper_ready = false;
        rt.snapshot()
    };
    let _ = app.emit("state-changed", &snap);
    Ok(snap)
}

#[tauri::command]
fn cancel_whisper_install(state: State<'_, AppState>) {
    state.whisper_download_cancel.store(true, Ordering::SeqCst);
}

fn emit_whisper_download_progress(
    app: &AppHandle,
    stage: &str,
    percent: f64,
    downloaded_mb: f64,
    total_mb: f64,
    speed_mb_s: f64,
    detail: impl Into<String>,
    finished: bool,
    failed: bool,
    error_message: Option<String>,
) {
    let _ = app.emit(
        "whisper-download-progress",
        WhisperDownloadProgress {
            stage: stage.to_string(),
            percent: percent.clamp(0.0, 100.0),
            downloaded_mb,
            total_mb,
            speed_mb_s,
            detail: detail.into(),
            finished,
            failed,
            error_message,
        },
    );
}

#[tauri::command]
async fn install_whisper_turbo(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if state
        .whisper_download_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Whisper 高精度识别包正在下载中".to_string());
    }
    state.whisper_download_cancel.store(false, Ordering::SeqCst);

    let cfg = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.config.clone()
    };
    let cancel_flag = Arc::clone(&state.whisper_download_cancel);
    let running_flag = Arc::clone(&state.whisper_download_running);
    let app_clone = app.clone();

    tauri::async_runtime::spawn(async move {
        let hw = installer::detect_system_hardware(&cfg.models_root_dir);
        let use_cuda = cfg!(target_os = "windows")
            && std::env::consts::ARCH == "x86_64"
            && (cfg.llm_backend == LlmBackend::Cuda || hw.has_nvidia);

        let root = whisper_server::resolve_whisper_root(&cfg);
        let bin_dir = root.join("bin").join("whisper-server");
        let bin_path = bin_dir.join(installer::whisper_binary_name());
        let model_dir = root.join("asr").join("whisper");
        let model_path = model_dir.join(installer::WHISPER_TURBO_MODEL_FILENAME);
        let tmp_dir = root.join("tmp");
        let _ = std::fs::create_dir_all(&tmp_dir);

        let bin_ready = bin_path.is_file() && (!use_cuda || bin_dir.join("ggml-cuda.dll").is_file());
        if !bin_ready {
            if cfg!(target_os = "windows") && std::env::consts::ARCH == "x86_64" {
                let (fname, gh_url, mb_hint) = installer::whisper_windows_archive(use_cuda);
                let zip_dest = tmp_dir.join(fname);
                let urls = installer::build_github_urls(
                    cfg.download_mirror,
                    &cfg.custom_mirror_base,
                    gh_url,
                    fname,
                );
                emit_whisper_download_progress(
                    &app_clone,
                    "binary",
                    1.0,
                    0.0,
                    mb_hint,
                    0.0,
                    format!("正在下载 {fname}..."),
                    false,
                    false,
                    None,
                );
                if let Err(e) = installer::download_file_resumable(
                    &urls,
                    &zip_dest,
                    mb_hint,
                    &cancel_flag,
                    |pct, dl, tot, speed| {
                        emit_whisper_download_progress(
                            &app_clone,
                            "binary",
                            pct * 0.50,
                            dl,
                            tot,
                            speed,
                            format!("正在下载 whisper-server ({dl:.1}/{tot:.1} MB)..."),
                            false,
                            false,
                            None,
                        );
                    },
                )
                .await
                {
                    emit_whisper_download_progress(
                        &app_clone,
                        "error",
                        0.0,
                        0.0,
                        0.0,
                        0.0,
                        &e,
                        false,
                        true,
                        Some(e.clone()),
                    );
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }

                emit_whisper_download_progress(
                    &app_clone,
                    "binary",
                    52.0,
                    mb_hint,
                    mb_hint,
                    0.0,
                    format!("正在解压 {fname}..."),
                    false,
                    false,
                    None,
                );
                let extract_dir = tmp_dir.join("whisper_extract");
                let _ = std::fs::remove_dir_all(&extract_dir);
                if let Err(e) = installer::run_tar_extract_fmt(
                    &zip_dest,
                    &extract_dir,
                    installer::ArchiveFormat::Zip,
                )
                .and_then(|_| installer::flatten_whisper_dir(&extract_dir, &bin_dir))
                {
                    emit_whisper_download_progress(
                        &app_clone,
                        "error",
                        52.0,
                        0.0,
                        0.0,
                        0.0,
                        &e,
                        false,
                        true,
                        Some(e.clone()),
                    );
                    running_flag.store(false, Ordering::SeqCst);
                    return;
                }
                let _ = std::fs::remove_file(&zip_dest);
                let _ = std::fs::remove_dir_all(&extract_dir);
            } else if !bin_path.is_file() {
                let err = format!("请先将 whisper-server 放入 {}", bin_dir.display());
                emit_whisper_download_progress(
                    &app_clone,
                    "error",
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    &err,
                    false,
                    true,
                    Some(err.clone()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
        }

        if !model_path.is_file() {
            let urls = installer::build_hf_urls(
                cfg.download_mirror,
                &cfg.custom_mirror_base,
                installer::WHISPER_TURBO_HF_REPO,
                installer::WHISPER_TURBO_MODEL_FILENAME,
            );
            emit_whisper_download_progress(
                &app_clone,
                "model",
                55.0,
                0.0,
                installer::WHISPER_TURBO_MODEL_MB,
                0.0,
                "正在下载 Whisper-Large-v3-Turbo (Q5_0)...",
                false,
                false,
                None,
            );
            if let Err(e) = installer::download_file_resumable(
                &urls,
                &model_path,
                installer::WHISPER_TURBO_MODEL_MB,
                &cancel_flag,
                |pct, dl, tot, speed| {
                    emit_whisper_download_progress(
                        &app_clone,
                        "model",
                        55.0 + pct * 0.40,
                        dl,
                        tot,
                        speed,
                        format!("正在下载 Whisper-Large-v3-Turbo ({dl:.1}/{tot:.1} MB)..."),
                        false,
                        false,
                        None,
                    );
                },
            )
            .await
            {
                emit_whisper_download_progress(
                    &app_clone,
                    "error",
                    55.0,
                    0.0,
                    0.0,
                    0.0,
                    &e,
                    false,
                    true,
                    Some(e.clone()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
        }

        emit_whisper_download_progress(
            &app_clone,
            "starting",
            96.0,
            installer::WHISPER_TURBO_MODEL_MB,
            installer::WHISPER_TURBO_MODEL_MB,
            0.0,
            "正在启动 Whisper-Large-v3-Turbo 识别服务...",
            false,
            false,
            None,
        );

        let st = app_clone.state::<AppState>();
        let bin_str = bin_path.to_string_lossy().to_string();
        let model_str = model_path.to_string_lossy().to_string();
        let whisper_url = {
            if let Ok(mut rt) = st.runtime.lock() {
                rt.config.whisper_binary_path = bin_str;
                rt.config.whisper_model_path = model_str;
                rt.config.asr_engine_mode = AsrEngineMode::WhisperTurbo;
                let _ = storage::save_config(&st.data_dir, &rt.config);
                rt.config.whisper_server_url.clone()
            } else {
                cfg.whisper_server_url.clone()
            }
        };

        if let Ok(mut srv) = st.whisper_server.lock() {
            if let Some(mut old) = srv.take() {
                old.stop();
            }
        }

        match WhisperServerHandle::spawn(&bin_path, &model_path, &whisper_url, use_cuda) {
            Ok(handle) => {
                if let Ok(mut srv) = st.whisper_server.lock() {
                    *srv = Some(handle);
                }
                if let Ok(mut rt) = st.runtime.lock() {
                    rt.whisper_server_running = true;
                    rt.whisper_ready = false;
                }
                emit_snapshot(&app_clone, &st);
                spawn_whisper_readiness_watcher(app_clone.clone(), whisper_url);
                emit_whisper_download_progress(
                    &app_clone,
                    "done",
                    100.0,
                    installer::WHISPER_TURBO_MODEL_MB,
                    installer::WHISPER_TURBO_MODEL_MB,
                    0.0,
                    "Whisper-Large-v3-Turbo 安装并启动成功",
                    true,
                    false,
                    None,
                );
            }
            Err(e) => {
                emit_whisper_download_progress(
                    &app_clone,
                    "error",
                    96.0,
                    0.0,
                    0.0,
                    0.0,
                    &e,
                    false,
                    true,
                    Some(e.clone()),
                );
            }
        }
        running_flag.store(false, Ordering::SeqCst);
    });

    Ok(())
}

#[tauri::command]
fn cancel_qwen3_asr_install(state: State<'_, AppState>) {
    state.qwen3_asr_download_cancel.store(true, Ordering::SeqCst);
}

fn emit_qwen3_download_progress(
    app: &AppHandle,
    variant: &str,
    percent: f64,
    downloaded_mb: f64,
    total_mb: f64,
    speed_mb_s: f64,
    detail: impl Into<String>,
    finished: bool,
    failed: bool,
    error_message: Option<String>,
) {
    let _ = app.emit(
        "qwen3-asr-download-progress",
        Qwen3AsrDownloadProgress {
            variant: variant.to_string(),
            percent: percent.clamp(0.0, 100.0),
            downloaded_mb,
            total_mb,
            speed_mb_s,
            detail: detail.into(),
            finished,
            failed,
            error_message,
        },
    );
}

#[tauri::command]
async fn install_qwen3_asr(
    app: AppHandle,
    state: State<'_, AppState>,
    variant: String,
) -> Result<(), String> {
    let Some(spec) = installer::qwen3_asr_spec(&variant) else {
        return Err(format!("不支持的 Qwen3-ASR 规格: {variant}"));
    };

    if state
        .qwen3_asr_download_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Qwen3-ASR 模型正在下载中，请稍候".to_string());
    }
    state.qwen3_asr_download_cancel.store(false, Ordering::SeqCst);

    let (asr_dir_raw, mirror, custom_mirror_base) = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        (
            rt.config.asr_model_dir.clone(),
            rt.config.download_mirror,
            rt.config.custom_mirror_base.clone(),
        )
    };

    let cancel_flag = Arc::clone(&state.qwen3_asr_download_cancel);
    let running_flag = Arc::clone(&state.qwen3_asr_download_running);
    let app_clone = app.clone();

    tauri::async_runtime::spawn(async move {
        let asr_dir = infra::paths::resolve_workspace_or_exe_path(&asr_dir_raw);
        let dest_dir = asr_dir.join(spec.dir_name);
        if let Err(e) = std::fs::create_dir_all(dest_dir.join("tokenizer")) {
            let msg = format!("创建 Qwen3-ASR 目录失败: {e}");
            emit_qwen3_download_progress(
                &app_clone,
                spec.variant,
                0.0,
                0.0,
                spec.total_mb,
                0.0,
                &msg,
                false,
                true,
                Some(msg.clone()),
            );
            running_flag.store(false, Ordering::SeqCst);
            return;
        }

        let mut completed_mb = 0.0_f64;
        for fspec in spec.files {
            if cancel_flag.load(Ordering::Relaxed) {
                let msg = "用户已取消 Qwen3-ASR 下载".to_string();
                emit_qwen3_download_progress(
                    &app_clone,
                    spec.variant,
                    (completed_mb / spec.total_mb) * 95.0,
                    completed_mb,
                    spec.total_mb,
                    0.0,
                    &msg,
                    false,
                    true,
                    Some(msg.clone()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }

            let dest = dest_dir.join(fspec.rel_path);
            let exists_non_empty = dest.is_file()
                && std::fs::metadata(&dest)
                    .map(|m| m.len() > 0)
                    .unwrap_or(false);
            if exists_non_empty {
                completed_mb = (completed_mb + fspec.size_mb).min(spec.total_mb);
                emit_qwen3_download_progress(
                    &app_clone,
                    spec.variant,
                    (completed_mb / spec.total_mb) * 95.0,
                    completed_mb,
                    spec.total_mb,
                    0.0,
                    format!("已跳过完整文件：{}", fspec.rel_path),
                    false,
                    false,
                    None,
                );
                continue;
            }

            let mirror_label = match mirror {
                DownloadMirror::CnMirror => "魔搭 ModelScope 国内镜像",
                DownloadMirror::GithubOfficial => "HuggingFace 官方源",
                DownloadMirror::Custom => "自定义镜像源",
                DownloadMirror::LocalOffline => "本地离线模式",
            };
            let urls = installer::build_qwen3_file_urls(
                mirror,
                &custom_mirror_base,
                &spec,
                fspec,
            );
            emit_qwen3_download_progress(
                &app_clone,
                spec.variant,
                ((completed_mb / spec.total_mb) * 95.0).max(0.5),
                completed_mb,
                spec.total_mb,
                0.0,
                format!("正在通过 [{mirror_label}] 准备下载 {}...", fspec.rel_path),
                false,
                false,
                None,
            );

            if let Err(e) = installer::download_file_resumable(
                &urls,
                &dest,
                fspec.size_mb,
                &cancel_flag,
                |_, dl_mb, _tot_mb, speed| {
                    let overall_dl = (completed_mb + dl_mb).min(spec.total_mb);
                    let overall_pct = ((overall_dl / spec.total_mb) * 95.0).clamp(0.5, 95.0);
                    emit_qwen3_download_progress(
                        &app_clone,
                        spec.variant,
                        overall_pct,
                        overall_dl,
                        spec.total_mb,
                        speed,
                        format!("[{mirror_label}] 正在下载 {} ({overall_dl:.1}/{:.1} MB)...", fspec.rel_path, spec.total_mb),
                        false,
                        false,
                        None,
                    );
                },
            )
            .await
            {
                emit_qwen3_download_progress(
                    &app_clone,
                    spec.variant,
                    (completed_mb / spec.total_mb) * 95.0,
                    completed_mb,
                    spec.total_mb,
                    0.0,
                    &e,
                    false,
                    true,
                    Some(e.clone()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }
            completed_mb = (completed_mb + fspec.size_mb).min(spec.total_mb);
        }

        emit_qwen3_download_progress(
            &app_clone,
            spec.variant,
            97.0,
            spec.total_mb,
            spec.total_mb,
            0.0,
            format!("正在加载 {} 识别引擎...", spec.display_name),
            false,
            false,
            None,
        );

        let target_mode = if spec.variant == "1.7b" {
            AsrEngineMode::Qwen3Asr17B
        } else {
            AsrEngineMode::Qwen3Asr06B
        };

        let st = app_clone.state::<AppState>();
        if let Ok(mut wsrv) = st.whisper_server.lock() {
            if let Some(mut old) = wsrv.take() {
                old.stop();
            }
        }
        let (asr_lang, hotwords) = {
            let mut rt = st.runtime.lock().unwrap();
            rt.config.asr_engine_mode = target_mode;
            rt.asr_loaded = false;
            rt.whisper_server_running = false;
            rt.whisper_ready = false;
            let _ = storage::save_config(&st.data_dir, &rt.config);
            (rt.config.asr_language.clone(), rt.config.hotwords.clone())
        };
        if let Ok(mut eng_guard) = st.asr_engine.lock() {
            *eng_guard = None;
        }
        emit_snapshot(&app_clone, &st);

        let app_load = app_clone.clone();
        let dir_for_load = asr_dir_raw.clone();
        let loaded = tokio::task::spawn_blocking(move || {
            ensure_asr_loaded(&app_load, &dir_for_load, &asr_lang, target_mode, &hotwords).is_some()
        })
        .await
        .unwrap_or(false);

        if loaded {
            emit_qwen3_download_progress(
                &app_clone,
                spec.variant,
                100.0,
                spec.total_mb,
                spec.total_mb,
                0.0,
                format!("{} 已安装并激活使用", spec.display_name),
                true,
                false,
                None,
            );
        } else {
            let err = format!(
                "{} 权重已下载到 {}，但加载识别器失败，请点击重载或检查内存空间",
                spec.display_name,
                dest_dir.display()
            );
            emit_qwen3_download_progress(
                &app_clone,
                spec.variant,
                97.0,
                spec.total_mb,
                spec.total_mb,
                0.0,
                &err,
                false,
                true,
                Some(err.clone()),
            );
        }

        running_flag.store(false, Ordering::SeqCst);
    });

    Ok(())
}

#[tauri::command]
async fn reload_asr_engine(app: AppHandle) -> Result<AppSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (asr_dir, asr_lang, asr_mode, hotwords) = {
            let rt = state
                .runtime
                .lock()
                .map_err(|_| "runtime state lock poisoned".to_string())?;
            (
                rt.config.asr_model_dir.clone(),
                rt.config.asr_language.clone(),
                rt.config.asr_engine_mode,
                rt.config.hotwords.clone(),
            )
        };
        {
            let mut guard = state
                .asr_engine
                .lock()
                .map_err(|_| "asr lock poisoned".to_string())?;
            *guard = None;
        }
        let loaded = ensure_asr_loaded(&app, &asr_dir, &asr_lang, asr_mode, &hotwords).is_some();
        let mut rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        rt.asr_loaded = loaded;
        let snap = rt.snapshot();
        drop(rt);
        emit_snapshot(&app, &state);
        Ok(snap)
    })
    .await
    .map_err(|e| format!("reload asr task failed: {e}"))?
}

#[tauri::command]
fn toggle_overlay(app: AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        if win.is_visible().unwrap_or(false) {
            hide_overlay_win(&app);
        } else {
            let is_idle = app
                .try_state::<AppState>()
                .and_then(|st| st.runtime.lock().ok().map(|rt| rt.phase == AppPhase::Idle))
                .unwrap_or(false);
            if is_idle {
                let seq = show_overlay(&app, true);
                let _ = app.emit("overlay-toast", serde_json::json!({ "kind": "preview" }));
                let app_hide = app.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
                    let should_hide = app_hide
                        .try_state::<AppState>()
                        .map(|s| {
                            let same_seq = s.overlay_seq.load(Ordering::SeqCst) == seq;
                            let still_idle = s
                                .runtime
                                .lock()
                                .map(|rt| rt.phase == AppPhase::Idle)
                                .unwrap_or(false);
                            same_seq && still_idle
                        })
                        .unwrap_or(false);
                    if should_hide {
                        hide_overlay_win(&app_hide);
                    }
                });
            } else {
                show_overlay(&app, true);
            }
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
    input_monitoring_granted: bool,
    hotkey_hook_active: bool,
    microphone_status: String,
    hotkey_hook_mode: String,
}

#[tauri::command]
fn check_macos_permissions() -> MacosPermissionStatus {
    MacosPermissionStatus {
        is_macos: cfg!(target_os = "macos"),
        accessibility_trusted: platform::is_accessibility_trusted(),
        input_monitoring_granted: platform::is_input_monitoring_granted(),
        hotkey_hook_active: platform::is_hotkey_hook_active(),
        microphone_status: platform::microphone_permission_status().to_string(),
        hotkey_hook_mode: platform::hotkey_hook_mode().to_string(),
    }
}

fn report_listening_start_error(app: &AppHandle, err: String) {
    let st = app.state::<AppState>();
    let err_for_toast = err.clone();
    if let Ok(mut rt) = st.runtime.lock() {
        rt.last_error = Some(err);
        rt.phase = AppPhase::Idle;
        rt.active_trigger_mode = None;
    }
    emit_snapshot(app, &st);
    schedule_overlay_toast_hide(
        app,
        serde_json::json!({ "kind": "error", "message": err_for_toast }),
        2800,
    );
}

#[tauri::command]
fn open_macos_privacy_settings(kind: String) -> Result<(), String> {
    platform::open_privacy_settings(&kind)
}

#[tauri::command]
fn get_system_language() -> String {
    platform::detect_system_language().to_string()
}

fn emit_meeting_state(app: &AppHandle, state: &AppState) {
    if let Ok(guard) = state.runtime.lock() {
        let snap = guard.snapshot();
        let _ = app.emit("meeting-updated", &snap.meeting);
        let _ = app.emit("state-changed", snap);
    }
}

fn update_meeting_progress(app: &AppHandle, status: MeetingStatus, percent: f64, detail: String) {
    let st = app.state::<AppState>();
    if let Ok(mut rt) = st.runtime.lock() {
        rt.meeting.status = status;
        rt.meeting.progress_percent = percent;
        rt.meeting.progress_detail = detail;
    }
    emit_meeting_state(app, &st);
}

fn fail_meeting_pipeline(app: &AppHandle, err: String) {
    let st = app.state::<AppState>();
    st.meeting_processing.store(false, Ordering::SeqCst);
    if let Ok(mut rt) = st.runtime.lock() {
        rt.meeting.status = MeetingStatus::Error;
        rt.meeting.progress_detail = err.clone();
        rt.meeting.error_message = Some(err);
    }
    emit_meeting_state(app, &st);
    hide_overlay_win(app);
}

fn start_meeting_internal(app: &AppHandle, mode: MeetingMode) -> Result<MeetingLiveState, String> {
    let st = app.state::<AppState>();
    st.mark_user_activity();
    if st.meeting_processing.load(Ordering::SeqCst) {
        return Err("上一场会议正在做声纹分离或纪要整理，请稍候".to_string());
    }
    if st
        .meeting_recorder
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false)
    {
        return Err("会议正在录制中".to_string());
    }

    let (preferred_mic, meetings_dir, start_scope, asr_dir, asr_lang, asr_mode, hotwords) = {
        let rt = st
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        let ep = llm::resolve_active_endpoint(&rt.config);
        let scope = RecordScope::from_engine_source(if ep.is_cloud {
            EngineSource::Cloud
        } else {
            EngineSource::Local
        });
        (
            rt.config.selected_mic.clone(),
            st.meetings_dir.clone(),
            scope,
            rt.config.asr_model_dir.clone(),
            rt.config.asr_language.clone(),
            rt.config.asr_engine_mode,
            rt.config.hotwords.clone(),
        )
    };

    #[cfg(target_os = "macos")]
    {
        match platform::microphone_permission_status() {
            "not_determined" => {
                platform::request_microphone_permission();
                return Err(
                    "已弹出 macOS 麦克风权限请求，请在系统弹窗中点击「允许」后再次尝试".to_string(),
                );
            }
            "denied" | "restricted" => {
                return Err(
                    "macOS 未授予 ShionType 麦克风权限，请在「系统设置 → 隐私与安全性 → 麦克风」中勾选 ShionType（覆盖更新后请先点「-」移除旧条目再重新添加）".to_string(),
                );
            }
            _ => {}
        }
    }

    let preview_asr = ensure_asr_loaded(app, &asr_dir, &asr_lang, asr_mode, &hotwords);
    let session_id = meeting::new_meeting_session_id();
    let session_dir = meeting::scoped_meetings_dir(&meetings_dir, start_scope).join(&session_id);
    let rec = MeetingRecorderHandle::start(
        app.clone(),
        mode,
        session_id.clone(),
        session_dir,
        preferred_mic,
        preview_asr,
    )?;

    {
        let mut guard = st
            .meeting_recorder
            .lock()
            .map_err(|_| "meeting recorder lock poisoned".to_string())?;
        *guard = Some(rec);
    }

    let live = {
        let mut rt = st.runtime.lock().unwrap();
        rt.meeting = MeetingLiveState {
            status: MeetingStatus::Recording,
            mode: Some(mode),
            session_id: Some(session_id),
            elapsed_sec: 0,
            progress_percent: 0.0,
            progress_detail: match mode {
                MeetingMode::OfflineMic => "正在录制线下会议（单麦克风）...".to_string(),
                MeetingMode::OnlineDual => "正在录制线上会议（麦克风 + 系统内录）...".to_string(),
            },
            live_preview: String::new(),
            current_record: rt.meeting.current_record.clone(),
            error_message: None,
        };
        rt.meeting.clone()
    };

    emit_meeting_state(app, &st);
    show_overlay(app, true);
    Ok(live)
}

fn stop_meeting_internal(app: &AppHandle) -> Result<MeetingLiveState, String> {
    let st = app.state::<AppState>();
    let recorder = {
        let mut guard = st
            .meeting_recorder
            .lock()
            .map_err(|_| "meeting recorder lock poisoned".to_string())?;
        guard.take()
    };

    let Some(rec) = recorder else {
        return Err("当前没有正在录制的会议".to_string());
    };

    let stop_info = rec.stop();
    st.mark_user_activity();
    st.meeting_processing.store(true, Ordering::SeqCst);

    let (
        asr_dir,
        asr_lang,
        asr_mode,
        mirror,
        custom_mirror,
        endpoint,
        custom_meeting_prompt,
        asr_hotwords,
        llm_hotwords,
        meeting_scope,
        logs_dir,
        meetings_dir,
        cancel_flag,
        live_snap,
    ) = {
        let mut rt = st.runtime.lock().unwrap();
        rt.meeting.status = MeetingStatus::DownloadingModels;
        rt.meeting.elapsed_sec = stop_info.duration_sec;
        rt.meeting.progress_percent = 5.0;
        rt.meeting.progress_detail = "正在检查声纹分离模型...".to_string();
        rt.meeting.error_message = None;
        let ep = llm::resolve_active_endpoint(&rt.config);
        let llm_hw = llm::scoped_hotwords(&rt.config, ep.is_cloud).to_vec();
        let scope = RecordScope::from_engine_source(if ep.is_cloud {
            EngineSource::Cloud
        } else {
            EngineSource::Local
        });
        (
            rt.config.asr_model_dir.clone(),
            rt.config.asr_language.clone(),
            rt.config.asr_engine_mode,
            rt.config.download_mirror,
            rt.config.custom_mirror_base.clone(),
            ep,
            rt.config.system_prompts.meeting_minutes.clone(),
            rt.config.hotwords.clone(),
            llm_hw,
            scope,
            st.logs_dir.clone(),
            st.meetings_dir.clone(),
            Arc::clone(&st.setup_cancel),
            rt.meeting.clone(),
        )
    };
    emit_meeting_state(app, &st);

    let app_clone = app.clone();
    let final_meeting_dir =
        meeting::scoped_meetings_dir(&meetings_dir, meeting_scope).join(&stop_info.session_id);
    tauri::async_runtime::spawn(async move {
        let diar_dir = meeting::resolve_diarization_dir(&asr_dir);
        let app_dl = app_clone.clone();
        let (seg_model, emb_model) = match meeting::ensure_diarization_models(
            &diar_dir,
            mirror,
            &custom_mirror,
            &cancel_flag,
            |pct, msg| {
                update_meeting_progress(
                    &app_dl,
                    MeetingStatus::DownloadingModels,
                    5.0 + pct * 0.20,
                    msg,
                );
            },
        )
        .await
        {
            Ok(paths) => paths,
            Err(e) => {
                let _ = meeting::encrypt_meeting_audio_files_if_vault(
                    &logs_dir,
                    &final_meeting_dir,
                    &stop_info.mic_wav,
                    stop_info.sys_wav.as_deref(),
                );
                fail_meeting_pipeline(&app_clone, e);
                return;
            }
        };

        update_meeting_progress(
            &app_clone,
            MeetingStatus::Diarizing,
            28.0,
            "正在加载语音识别引擎与音频轨道...".to_string(),
        );

        let app_asr = app_clone.clone();
        let asr_dir_clone = asr_dir.clone();
        let asr_lang_clone = asr_lang.clone();
        let hw_for_meeting = asr_hotwords.clone();
        let asr_opt = tokio::task::spawn_blocking(move || {
            ensure_asr_loaded(&app_asr, &asr_dir_clone, &asr_lang_clone, asr_mode, &hw_for_meeting)
        })
        .await
        .ok()
        .flatten();

        let Some(asr_engine) = asr_opt else {
            let _ = meeting::encrypt_meeting_audio_files_if_vault(
                &logs_dir,
                &final_meeting_dir,
                &stop_info.mic_wav,
                stop_info.sys_wav.as_deref(),
            );
            fail_meeting_pipeline(
                &app_clone,
                "语音识别引擎未就绪，请先在向导或引擎设置中下载 ASR 模型".to_string(),
            );
            return;
        };

        let mode = stop_info.mode;
        let mic_wav = stop_info.mic_wav.clone();
        let sys_wav = stop_info.sys_wav.clone();
        let app_diar = app_clone.clone();
        let asr_for_diar = Arc::clone(&asr_engine);
        let logs_dir_for_enc = logs_dir.clone();
        let final_dir_for_enc = final_meeting_dir.clone();

        let diar_res = tokio::task::spawn_blocking(move || -> Result<(Vec<meeting::RawSpeakerTurn>, Vec<f32>, Option<Vec<f32>>), String> {
            let mic_res = meeting::read_wav_16k_f32(&mic_wav);
            let sys_res = match sys_wav.as_ref() {
                Some(sp) => Some(meeting::read_wav_16k_f32(sp)),
                None => None,
            };
            let _ = meeting::encrypt_meeting_audio_files_if_vault(
                &logs_dir_for_enc,
                &final_dir_for_enc,
                &mic_wav,
                sys_wav.as_deref(),
            );
            let mic_samples = mic_res?;
            let sys_samples = match sys_res {
                Some(res) => Some(res?),
                None => None,
            };

            let turns = match mode {
                MeetingMode::OfflineMic => {
                    let app_cb = app_diar.clone();
                    let raw = meeting::diarize_samples(
                        &mic_samples,
                        &seg_model,
                        &emb_model,
                        "spk",
                        "说话人",
                        true,
                        move |ratio| {
                            update_meeting_progress(
                                &app_cb,
                                MeetingStatus::Diarizing,
                                30.0 + ratio * 22.0,
                                format!("正在做离线声纹分离 ({:.0}%)...", ratio * 100.0),
                            );
                        },
                    )?;
                    meeting::merge_and_sort_turns(raw, 1.2, 22.0)
                }
                MeetingMode::OnlineDual => {
                    let sys_ref = sys_samples.as_deref().unwrap_or(&[]);
                    let app_cb = app_diar.clone();
                    let mut remote_turns = meeting::diarize_samples(
                        sys_ref,
                        &seg_model,
                        &emb_model,
                        "remote",
                        "参会人",
                        false,
                        move |ratio| {
                            update_meeting_progress(
                                &app_cb,
                                MeetingStatus::Diarizing,
                                30.0 + ratio * 20.0,
                                format!("正在分离线上参会人声纹 ({:.0}%)...", ratio * 100.0),
                            );
                        },
                    )?;
                    let mut mic_turns =
                        meeting::segment_mic_turns(&mic_samples, asr_for_diar.vad_model_path());
                    remote_turns.append(&mut mic_turns);
                    meeting::merge_and_sort_turns(remote_turns, 1.2, 22.0)
                }
            };

            Ok((turns, mic_samples, sys_samples))
        })
        .await;

        let (turns, mic_samples, sys_samples) = match diar_res {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                fail_meeting_pipeline(&app_clone, e);
                return;
            }
            Err(e) => {
                fail_meeting_pipeline(&app_clone, format!("声纹分离任务异常: {e}"));
                return;
            }
        };

        update_meeting_progress(
            &app_clone,
            MeetingStatus::Transcribing,
            55.0,
            format!("正在转写 {} 段语音片段...", turns.len()),
        );

        let app_tr = app_clone.clone();
        let asr_for_tr = Arc::clone(&asr_engine);
        let utterances = tokio::task::spawn_blocking(move || {
            meeting::transcribe_merged_turns(
                &turns,
                &mic_samples,
                sys_samples.as_deref(),
                &asr_for_tr,
                |done, total| {
                    let ratio = done as f64 / total.max(1) as f64;
                    update_meeting_progress(
                        &app_tr,
                        MeetingStatus::Transcribing,
                        55.0 + ratio * 25.0,
                        format!("正在按声纹转写第 {done}/{total} 段..."),
                    );
                },
            )
        })
        .await
        .unwrap_or_default();

        let created_at = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        let title_prefix = match mode {
            MeetingMode::OfflineMic => "线下会议",
            MeetingMode::OnlineDual => "线上会议",
        };
        let fallback_title = format!("{title_prefix} {}", &created_at);

        update_meeting_progress(
            &app_clone,
            MeetingStatus::Summarizing,
            82.0,
            format!("正在用 {} 分段整理会议纪要...", endpoint.model),
        );

        let app_sum = app_clone.clone();
        let summary_markdown = meeting::generate_meeting_summary_with_fallback(
            &endpoint,
            &custom_meeting_prompt,
            &llm_hotwords,
            &fallback_title,
            mode,
            &utterances,
            |done, total| {
                let ratio = done as f64 / total.max(1) as f64;
                update_meeting_progress(
                    &app_sum,
                    MeetingStatus::Summarizing,
                    82.0 + ratio * 12.0,
                    format!("正在汇总第 {done}/{total} 段纪要..."),
                );
            },
        )
        .await;

        update_meeting_progress(
            &app_clone,
            MeetingStatus::Summarizing,
            96.0,
            "正在自动提炼会议标题...".to_string(),
        );
        let transcript_preview = build_meeting_transcript_preview(&utterances);
        let title = llm::generate_meeting_title_via_endpoint(
            &endpoint,
            &summary_markdown,
            &transcript_preview,
        )
        .await
        .unwrap_or(fallback_title);

        let mut record = MeetingRecord {
            id: stop_info.session_id.clone(),
            title,
            mode,
            created_at,
            duration_sec: stop_info.duration_sec,
            speaker_count: meeting::count_distinct_speakers(&utterances),
            utterances,
            summary_markdown,
            markdown_path: String::new(),
        };

        if let Err(e) =
            meeting::save_meeting_record_vault(&meetings_dir, meeting_scope, &logs_dir, &mut record)
        {
            fail_meeting_pipeline(&app_clone, e);
            return;
        }
        let _ = meeting::encrypt_meeting_audio_files_if_vault(
            &logs_dir,
            &final_meeting_dir,
            &stop_info.mic_wav,
            stop_info.sys_wav.as_deref(),
        );

        let st_done = app_clone.state::<AppState>();
        let vault_allows_view = st_done
            .vault
            .lock()
            .map(|v| v.require_unlocked(&logs_dir).is_ok())
            .unwrap_or(false);
        st_done.meeting_processing.store(false, Ordering::SeqCst);
        if let Ok(mut rt) = st_done.runtime.lock() {
            rt.meeting.status = MeetingStatus::Completed;
            rt.meeting.progress_percent = 100.0;
            if vault_allows_view {
                rt.meeting.progress_detail = "会议整理完成".to_string();
                rt.meeting.current_record = Some(record);
            } else {
                rt.meeting.progress_detail = "会议已加密归档，请解锁隐私锁后查看".to_string();
                rt.meeting.current_record = None;
            }
            rt.meeting.error_message = None;
        }
        emit_meeting_state(&app_clone, &st_done);
        hide_overlay_win(&app_clone);
    });

    Ok(live_snap)
}

fn build_meeting_transcript_preview(utterances: &[state::MeetingUtterance]) -> String {
    utterances
        .iter()
        .filter(|u| !u.text.trim().is_empty())
        .take(14)
        .map(|u| format!("[{}] {}", u.speaker_label, u.text.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn handle_meeting_hotkey(app: &AppHandle, target_mode: MeetingMode) {
    let st = app.state::<AppState>();
    let (active_mode, is_recording, is_processing) = {
        let active_rec = st.meeting_recorder.lock().map(|g| g.is_some()).unwrap_or(false);
        let cur_mode = st.runtime.lock().ok().and_then(|rt| rt.meeting.mode);
        let proc_busy = st.meeting_processing.load(Ordering::SeqCst);
        (cur_mode, active_rec, proc_busy)
    };

    if is_processing {
        return;
    }

    if is_recording {
        if active_mode == Some(target_mode) {
            let _ = stop_meeting_internal(app);
        } else {
            if let Ok(mut rt) = st.runtime.lock() {
                rt.meeting.progress_detail = "已有另一场会议正在录制，请先按原快捷键结束".to_string();
            }
            emit_meeting_state(app, &st);
        }
    } else {
        let _ = start_meeting_internal(app, target_mode);
    }
}

#[tauri::command]
fn start_meeting(app: AppHandle, mode: MeetingMode) -> Result<MeetingLiveState, String> {
    start_meeting_internal(&app, mode)
}

#[tauri::command]
fn stop_meeting(app: AppHandle) -> Result<MeetingLiveState, String> {
    stop_meeting_internal(&app)
}

#[tauri::command]
fn get_meeting_state(state: State<'_, AppState>) -> MeetingLiveState {
    state
        .runtime
        .lock()
        .map(|rt| rt.meeting.clone())
        .unwrap_or_default()
}

#[tauri::command]
fn list_meeting_records(
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<Vec<MeetingRecordSummary>, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    meeting::list_meeting_records_vault(&state.meetings_dir, scope, &state.logs_dir, &vault)
}

#[tauri::command]
fn load_meeting_record(
    state: State<'_, AppState>,
    id: String,
    scope: Option<RecordScope>,
) -> Result<MeetingRecord, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let vault = state
        .vault
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    meeting::load_meeting_record_vault(&state.meetings_dir, scope, &state.logs_dir, &vault, &id)
}

#[tauri::command]
fn rename_meeting_speaker(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    speaker_id: String,
    new_label: String,
    scope: Option<RecordScope>,
) -> Result<MeetingRecord, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let updated = {
        let vault = state
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        meeting::rename_speaker_in_record_vault(
            &state.meetings_dir,
            scope,
            &state.logs_dir,
            &vault,
            &id,
            &speaker_id,
            &new_label,
        )?
    };
    if let Ok(mut rt) = state.runtime.lock() {
        if rt.meeting.current_record.as_ref().map(|r| r.id.as_str()) == Some(id.as_str()) {
            rt.meeting.current_record = Some(updated.clone());
        }
    }
    emit_meeting_state(&app, &state);
    Ok(updated)
}

#[tauri::command]
async fn resummarize_meeting(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    scope: Option<RecordScope>,
) -> Result<MeetingRecord, String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    let mut rec = {
        let vault = state
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        meeting::load_meeting_record_vault(&state.meetings_dir, scope, &state.logs_dir, &vault, &id)?
    };

    let (endpoint, custom_meeting_prompt, hotwords, meetings_dir, logs_dir) = {
        let rt = state
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        let ep = match scope {
            RecordScope::Local => {
                if !rt.llm_ready {
                    return Err(
                        "本地大模型未就绪：为严格隔离隐私，本地会议纪要仅允许由本地模型重新整理"
                            .to_string(),
                    );
                }
                llm::resolve_local_endpoint(&rt.config)
            }
            RecordScope::Cloud => llm::resolve_cloud_only_endpoint(&rt.config).ok_or_else(|| {
                "云端引擎尚未就绪或未完成隐私确认，无法重新生成云端会议纪要".to_string()
            })?,
        };
        let llm_hw = llm::scoped_hotwords(&rt.config, ep.is_cloud).to_vec();
        (
            ep,
            rt.config.system_prompts.meeting_minutes.clone(),
            llm_hw,
            state.meetings_dir.clone(),
            state.logs_dir.clone(),
        )
    };

    rec.summary_markdown = meeting::generate_meeting_summary_with_fallback(
        &endpoint,
        &custom_meeting_prompt,
        &hotwords,
        &rec.title,
        rec.mode,
        &rec.utterances,
        |_, _| {},
    )
    .await;
    let transcript_preview = build_meeting_transcript_preview(&rec.utterances);
    if let Ok(ai_title) = llm::generate_meeting_title_via_endpoint(
        &endpoint,
        &rec.summary_markdown,
        &transcript_preview,
    )
    .await
    {
        rec.title = ai_title;
    }
    meeting::save_meeting_record_vault(&meetings_dir, scope, &logs_dir, &mut rec)?;
    if let Ok(mut rt) = state.runtime.lock() {
        if rt.meeting.current_record.as_ref().map(|r| r.id.as_str()) == Some(id.as_str()) {
            rt.meeting.current_record = Some(rec.clone());
        }
    }
    emit_meeting_state(&app, &state);
    Ok(rec)
}

#[tauri::command]
fn delete_meeting_record(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    scope: Option<RecordScope>,
) -> Result<(), String> {
    let scope = scope.unwrap_or(RecordScope::Local);
    {
        let vault = state
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        meeting::delete_meeting_record_scoped(
            &state.meetings_dir,
            scope,
            &state.logs_dir,
            &vault,
            &id,
        )?;
    }
    if let Ok(mut rt) = state.runtime.lock() {
        if rt.meeting.current_record.as_ref().map(|r| r.id.as_str()) == Some(id.as_str()) {
            rt.meeting.current_record = None;
            if rt.meeting.status == MeetingStatus::Completed {
                rt.meeting.status = MeetingStatus::Idle;
            }
        }
    }
    emit_meeting_state(&app, &state);
    Ok(())
}

struct TrayMenuHandles {
    dictation: MenuItem<tauri::Wry>,
    hotkeys: MenuItem<tauri::Wry>,
    overlay: MenuItem<tauri::Wry>,
    main: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

fn tray_labels(
    lang: &str,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
) {
    if lang == "zh" {
        (
            "开始/停止语音输入",
            "快捷键全局生效（暂停/恢复）",
            "预览悬浮球",
            "打开设置主窗口",
            "退出 ShionType",
        )
    } else {
        (
            "Start/Stop Voice Input",
            "Global Hotkeys (Pause/Resume)",
            "Preview Floating Orb",
            "Open Settings",
            "Quit ShionType",
        )
    }
}

fn apply_tray_language(app: &AppHandle, lang: &str) {
    if let Some(handles) = app.try_state::<TrayMenuHandles>() {
        let (lbl_dictation, lbl_hotkeys, lbl_overlay, lbl_main, lbl_quit) = tray_labels(lang);
        let _ = handles.dictation.set_text(lbl_dictation);
        let _ = handles.hotkeys.set_text(lbl_hotkeys);
        let _ = handles.overlay.set_text(lbl_overlay);
        let _ = handles.main.set_text(lbl_main);
        let _ = handles.quit.set_text(lbl_quit);
    }
}

fn handle_review_hotkey(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.mark_user_activity();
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
    let startup = StartupArgs::parse(std::env::args().skip(1));
    if startup.hotkey_daemon {
        platform::run_hotkey_wake_daemon();
        return;
    }

    let focus_existing = !startup.background && startup.initial_trigger.is_none();
    let mut acquired = platform::ensure_single_instance_or_activate_existing(focus_existing);
    if !acquired && startup.software_webview {
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if platform::ensure_single_instance_or_activate_existing(focus_existing) {
                acquired = true;
                break;
            }
        }
    }
    if !acquired {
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
        .setup(move |app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
            let logs_dir = storage::resolve_logs_dir(&data_dir);
            let meetings_dir = storage::resolve_meetings_dir(&data_dir);
            let today_log_path = storage::today_log_file_path(&logs_dir)
                .to_string_lossy()
                .to_string();
            let config = storage::load_config(&data_dir);
            let setup_required = !installer::are_configured_assets_ready(&config);
            let warmup_cfg = config.clone();
            let startup_ui_lang = platform::resolve_ui_language(&config.ui_language);

            let state = AppState::new(
                config,
                data_dir,
                logs_dir,
                meetings_dir,
                today_log_path,
                setup_required,
            );
            if !vault::is_vault_initialized(&state.logs_dir) {
                if let Ok(v) = state.vault.lock() {
                    state.hydrate_personal_memories_locked(&v);
                }
            }
            let hk_cfg_arc = Arc::clone(&state.hotkey_config);
            let capture_arc = Arc::clone(&state.hotkey_capture_mode);
            let toggle_active_arc = Arc::clone(&state.toggle_session_active);
            #[cfg(target_os = "windows")]
            let ui_ready_arc = Arc::clone(&state.ui_ready);
            let diag_data_dir = state.data_dir.clone();
            let startup_logs_dir = state.logs_dir.clone();
            let startup_meetings_dir = state.meetings_dir.clone();
            app.manage(state);

            // Migrate any pre-existing plaintext meeting records & WAV audio files when Privacy Vault is active.
            std::thread::spawn(move || {
                if let Ok(Some(pk)) = vault::load_public_key_if_initialized(&startup_logs_dir) {
                    let _ = meeting::migrate_plaintext_meetings_to_vault(&startup_meetings_dir, &pk);
                }
            });

            let mut main_shown_at_boot = false;
            if let Some(main_win) = app.get_webview_window("main") {
                let win_for_close = main_win.clone();
                let app_for_close = app.handle().clone();
                main_win.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let st = app_for_close.state::<AppState>();
                        let _ = lock_vault_and_clear_sensitive_runtime(&app_for_close, &st, false);
                        let _ = win_for_close.hide();
                    }
                });
                let should_show_main = setup_required
                    || startup.software_webview
                    || (!startup.background
                        && !matches!(
                            startup.initial_trigger,
                            Some(StartupTrigger::Hold | StartupTrigger::Toggle)
                        ));
                main_shown_at_boot = should_show_main;
                if should_show_main {
                    let _ = main_win.show();
                    let _ = main_win.set_focus();
                }
            }

            append_startup_diag(
                &diag_data_dir,
                &format!(
                    "setup start: version={} setup_required={setup_required} software_webview={} should_show_main={main_shown_at_boot}",
                    env!("CARGO_PKG_VERSION"),
                    startup.software_webview
                ),
            );

            #[cfg(target_os = "windows")]
            if main_shown_at_boot && !startup.software_webview {
                let watchdog_app = app.handle().clone();
                let watchdog_ui_ready = Arc::clone(&ui_ready_arc);
                let watchdog_dir = diag_data_dir.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(6));
                    if !watchdog_ui_ready.load(Ordering::SeqCst) {
                        append_startup_diag(
                            &watchdog_dir,
                            "WebView2 UI did not signal ready within 6s; relaunching with --software-webview",
                        );
                        if let Ok(exe) = std::env::current_exe() {
                            use std::os::windows::process::CommandExt;
                            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                            let _ = std::process::Command::new(exe)
                                .arg("--software-webview")
                                .creation_flags(CREATE_NO_WINDOW)
                                .spawn();
                        }
                        watchdog_app.exit(0);
                    }
                });
            }

            if let Some(overlay) = app.get_webview_window("overlay") {
                if let Err(err) = platform::configure_overlay_window(&overlay) {
                    eprintln!("overlay window setup warning: {err}");
                }
            }

            let handle = app.handle();
            let (lbl_dictation, lbl_hotkeys, lbl_overlay, lbl_main, lbl_quit) =
                tray_labels(startup_ui_lang);
            let item_dictation = MenuItem::with_id(
                handle,
                "toggle_dictation",
                lbl_dictation,
                true,
                None::<&str>,
            )?;
            let item_hotkeys =
                MenuItem::with_id(handle, "toggle_hotkeys", lbl_hotkeys, true, None::<&str>)?;
            let item_overlay =
                MenuItem::with_id(handle, "toggle_overlay", lbl_overlay, true, None::<&str>)?;
            let item_main = MenuItem::with_id(handle, "show_main", lbl_main, true, None::<&str>)?;
            let item_quit = MenuItem::with_id(handle, "quit", lbl_quit, true, None::<&str>)?;
            let tray_menu = Menu::with_items(
                handle,
                &[
                    &item_dictation,
                    &item_hotkeys,
                    &item_overlay,
                    &item_main,
                    &item_quit,
                ],
            )?;
            app.manage(TrayMenuHandles {
                dictation: item_dictation.clone(),
                hotkeys: item_hotkeys.clone(),
                overlay: item_overlay.clone(),
                main: item_main.clone(),
                quit: item_quit.clone(),
            });

            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-color.png"))
                .ok()
                .or_else(|| app.default_window_icon().cloned());
            if let Some(icon) = tray_icon {
                let _tray = TrayIconBuilder::new()
                    .icon(icon)
                    .menu(&tray_menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(|app, event| match event.id.as_ref() {
                        "toggle_dictation" => {
                            let app_tray = app.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                let state = app_tray.state::<AppState>();
                                let is_listening = state
                                    .recorder
                                    .lock()
                                    .map(|g| g.is_some())
                                    .unwrap_or(false);
                                if is_listening {
                                    let is_quick = state
                                        .runtime
                                        .lock()
                                        .map(|rt| rt.config.mode == InputMode::Quick)
                                        .unwrap_or(true);
                                    let _ = finish_listening_internal(&app_tray, is_quick);
                                } else if state
                                    .runtime
                                    .lock()
                                    .map(|rt| rt.phase == AppPhase::Polishing)
                                    .unwrap_or(false)
                                {
                                    let _ = cancel_listening_internal(&app_tray);
                                } else if let Err(err) =
                                    begin_listening_internal(&app_tray, TriggerMode::Hold)
                                {
                                    report_listening_start_error(&app_tray, err);
                                }
                            });
                        }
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
                                if let Err(err) =
                                    begin_listening_internal(&hk_app, TriggerMode::Hold)
                                {
                                    report_listening_start_error(&hk_app, err);
                                }
                            }
                            HotkeyAction::HoldUp => {
                                let _ = finish_listening_internal(&hk_app, true);
                            }
                            HotkeyAction::ToggleTrigger => {
                                let st = hk_app.state::<AppState>();
                                if st.toggle_session_active.swap(false, Ordering::SeqCst) {
                                    let _ = finish_listening_internal(&hk_app, true);
                                } else if let Err(err) =
                                    begin_listening_internal(&hk_app, TriggerMode::Toggle)
                                {
                                    report_listening_start_error(&hk_app, err);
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
                            HotkeyAction::MeetingOfflineToggle => {
                                handle_meeting_hotkey(&hk_app, MeetingMode::OfflineMic);
                            }
                            HotkeyAction::MeetingOnlineToggle => {
                                handle_meeting_hotkey(&hk_app, MeetingMode::OnlineDual);
                            }
                            HotkeyAction::Captured(binding) => {
                                let _ = hk_app.emit("hotkey-captured", binding);
                            }
                            HotkeyAction::CapturePreview(mods) => {
                                let _ = hk_app.emit("hotkey-capture-preview", mods);
                            }
                            HotkeyAction::CaptureCancelled => {
                                let _ = hk_app.emit("hotkey-capture-cancelled", ());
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

            // Sync Windows login auto-start & background hotkey wake daemon.
            let sync_auto_start = warmup_cfg.auto_start_on_login;
            let sync_wake_daemon = warmup_cfg.hotkey_wake_daemon_enabled;
            std::thread::spawn(move || {
                platform::sync_startup_and_wake_daemon(sync_auto_start, sync_wake_daemon);
            });

            if !setup_required {
                if let Some(trigger) = startup.initial_trigger {
                    let trigger_app = app.handle().clone();
                    let trigger_cfg = warmup_cfg.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        match trigger {
                            StartupTrigger::Hold => {
                                let still_pressed = trigger_cfg
                                    .quick_hotkey
                                    .as_ref()
                                    .is_some_and(platform::is_hotkey_binding_currently_pressed);
                                if still_pressed {
                                    platform::arm_hold_hotkey_latched();
                                    let _ = begin_listening_internal(&trigger_app, TriggerMode::Hold);
                                } else {
                                    let _ =
                                        begin_listening_internal(&trigger_app, TriggerMode::Toggle);
                                }
                            }
                            StartupTrigger::Toggle => {
                                let _ = begin_listening_internal(&trigger_app, TriggerMode::Toggle);
                            }
                            StartupTrigger::Review => {
                                show_main_window(&trigger_app);
                                handle_review_hotkey(&trigger_app);
                            }
                            StartupTrigger::MeetingOffline => {
                                handle_meeting_hotkey(&trigger_app, MeetingMode::OfflineMic);
                            }
                            StartupTrigger::MeetingOnline => {
                                handle_meeting_hotkey(&trigger_app, MeetingMode::OnlineDual);
                            }
                        }
                    });
                }
            }

            // Background warmup of local ASR & LLM engines when assets are already configured.
            let warmup_app = app.handle().clone();
            if !setup_required {
                std::thread::spawn(move || {
                    let _ = ensure_asr_loaded(
                        &warmup_app,
                        &warmup_cfg.asr_model_dir,
                        &warmup_cfg.asr_language,
                        warmup_cfg.asr_engine_mode,
                        &warmup_cfg.hotwords,
                    );

                    if warmup_cfg.asr_engine_mode == AsrEngineMode::WhisperTurbo {
                        let (w_bin, w_model) = whisper_server::resolve_whisper_paths(&warmup_cfg);
                        if w_bin.is_file() && w_model.is_file() {
                            let w_up = tauri::async_runtime::block_on(
                                whisper_server::check_whisper_health(
                                    &warmup_cfg.whisper_server_url,
                                ),
                            );
                            if w_up {
                                let st = warmup_app.state::<AppState>();
                                if let Ok(mut rt) = st.runtime.lock() {
                                    rt.whisper_server_running = true;
                                    rt.whisper_ready = true;
                                }
                                emit_snapshot(&warmup_app, &st);
                            } else {
                                let use_gpu = warmup_cfg.llm_backend == LlmBackend::Cuda
                                    || cfg!(target_os = "macos");
                                if let Ok(handle) = WhisperServerHandle::spawn(
                                    &w_bin,
                                    &w_model,
                                    &warmup_cfg.whisper_server_url,
                                    use_gpu,
                                ) {
                                    let st = warmup_app.state::<AppState>();
                                    if let Ok(mut srv) = st.whisper_server.lock() {
                                        *srv = Some(handle);
                                    }
                                    if let Ok(mut rt) = st.runtime.lock() {
                                        rt.whisper_server_running = true;
                                        rt.whisper_ready = false;
                                    }
                                    emit_snapshot(&warmup_app, &st);
                                    spawn_whisper_readiness_watcher(
                                        warmup_app.clone(),
                                        warmup_cfg.whisper_server_url.clone(),
                                    );
                                }
                            }
                        }
                    }

                    if warmup_cfg.engine_source == EngineSource::Cloud {
                        let cloud_ready = !warmup_cfg.cloud_api.api_key.trim().is_empty();
                        let st = warmup_app.state::<AppState>();
                        if let Ok(mut rt) = st.runtime.lock() {
                            rt.llm_ready = cloud_ready;
                            rt.llm_server_running = false;
                        }
                        emit_snapshot(&warmup_app, &st);
                    } else if warmup_cfg.auto_start_llm {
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

            // Background silent idle history projects worker (auto-preempted on user activity,
            // strictly isolating Local records -> Local LLM and Cloud records -> Cloud LLM).
            let idle_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut last_local_buf_fp: Option<String> = None;
                let mut last_cloud_buf_fp: Option<String> = None;
                let mut last_emitted_sig = String::new();
                let mut retry_cooldowns: std::collections::HashMap<
                    (&'static str, String),
                    (String, u32, std::time::Instant),
                > = std::collections::HashMap::new();
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    let st = idle_app.state::<AppState>();

                    let (busy, idle_ms, local_ep_opt, cloud_ep_opt, history_prompt, setup_req) = {
                        let Ok(rt) = st.runtime.lock() else {
                            continue;
                        };
                        let phase_busy = rt.phase != AppPhase::Idle;
                        let meeting_busy = matches!(
                            rt.meeting.status,
                            MeetingStatus::Recording
                                | MeetingStatus::DownloadingModels
                                | MeetingStatus::Diarizing
                                | MeetingStatus::Transcribing
                                | MeetingStatus::Summarizing
                        );
                        let setup_busy = st.setup_running.load(Ordering::Relaxed);
                        let last_act = st.last_user_activity_epoch_ms.load(Ordering::Relaxed);
                        let now_ms = state::epoch_ms_now();
                        (
                            phase_busy || meeting_busy || setup_busy,
                            now_ms.saturating_sub(last_act),
                            rt.llm_ready.then(|| llm::resolve_local_endpoint(&rt.config)),
                            llm::resolve_cloud_only_endpoint(&rt.config),
                            rt.config.system_prompts.history_projects.clone(),
                            rt.setup_required,
                        )
                    };

                    if setup_req || (local_ep_opt.is_none() && cloud_ep_opt.is_none()) {
                        continue;
                    }
                    if busy || idle_ms < 22_000 {
                        if busy {
                            let s = HistoryWorkerStatus::paused_busy();
                            let sig = format!("{}|{}", s.state, s.message);
                            if last_emitted_sig != sig {
                                last_emitted_sig = sig;
                                emit_history_worker_status(&idle_app, &st, s);
                            }
                        } else {
                            let s = HistoryWorkerStatus::idle("等待空闲时段整理");
                            let sig = format!("{}|{}", s.state, s.message);
                            if !last_emitted_sig.starts_with("idle|") {
                                last_emitted_sig = sig;
                                emit_history_worker_status(&idle_app, &st, s);
                            }
                        }
                        continue;
                    }

                    let today_str = chrono::Local::now().format("%Y-%m-%d").to_string();
                    let now_inst = std::time::Instant::now();
                    let scopes_to_check = [
                        (RecordScope::Local, "local", local_ep_opt),
                        (RecordScope::Cloud, "cloud", cloud_ep_opt),
                    ];

                    let mut any_in_cooldown = false;
                    let mut chosen: Option<(
                        RecordScope,
                        &'static str,
                        llm::LlmEndpoint,
                        String,
                        Vec<vault::StoredLogEntry>,
                        String,
                        bool,
                    )> = None;

                    for (scope, scope_key, ep_opt) in scopes_to_check {
                        let Some(ep) = ep_opt else {
                            continue;
                        };
                        let last_fp_ref = match scope {
                            RecordScope::Local => last_local_buf_fp.as_deref(),
                            RecordScope::Cloud => last_cloud_buf_fp.as_deref(),
                        };
                        let found_for_scope = if let Ok(vault) = st.vault.lock() {
                            if vault.is_unlocked() || !vault::is_vault_initialized(&st.logs_dir) {
                                let dates = vault
                                    .list_log_dates_scoped(&st.logs_dir, scope)
                                    .unwrap_or_default();
                                let mut picked = None;
                                for date in dates.into_iter().take(14) {
                                    let Ok(entries) =
                                        vault.read_day_entries_scoped(&st.logs_dir, scope, &date)
                                    else {
                                        continue;
                                    };
                                    if entries.is_empty() {
                                        continue;
                                    }
                                    let fp = history_projects::compute_entries_fingerprint(&entries);
                                    let cached_fp = vault
                                        .load_summary_decrypted_scoped(&st.logs_dir, scope, &date)
                                        .ok()
                                        .flatten()
                                        .and_then(|b| {
                                            serde_json::from_slice::<DailyProjectSummary>(&b).ok()
                                        })
                                        .map(|s| s.source_fingerprint);
                                    if cached_fp.as_deref() != Some(fp.as_str()) {
                                        if let Some((prev_fp, _, retry_at)) =
                                            retry_cooldowns.get(&(scope_key, date.clone()))
                                        {
                                            if prev_fp == &fp && now_inst < *retry_at {
                                                any_in_cooldown = true;
                                                continue;
                                            }
                                        }
                                        picked = Some((date, entries, fp, false));
                                        break;
                                    }
                                }
                                picked
                            } else {
                                let buf_entries = st.snapshot_today_buffer(scope, &today_str);
                                if buf_entries.is_empty() {
                                    None
                                } else {
                                    let fp =
                                        history_projects::compute_entries_fingerprint(&buf_entries);
                                    if last_fp_ref != Some(fp.as_str()) {
                                        if let Some((prev_fp, _, retry_at)) =
                                            retry_cooldowns.get(&(scope_key, today_str.clone()))
                                        {
                                            if prev_fp == &fp && now_inst < *retry_at {
                                                any_in_cooldown = true;
                                                None
                                            } else {
                                                Some((today_str.clone(), buf_entries, fp, true))
                                            }
                                        } else {
                                            Some((today_str.clone(), buf_entries, fp, true))
                                        }
                                    } else {
                                        None
                                    }
                                }
                            }
                        } else {
                            None
                        };
                        if let Some((d, e, fp, from_buf)) = found_for_scope {
                            chosen = Some((scope, scope_key, ep, d, e, fp, from_buf));
                            break;
                        }
                    }

                    let Some((
                        target_scope,
                        target_scope_key,
                        endpoint,
                        target_date,
                        entries,
                        fp,
                        from_today_buf,
                    )) = chosen
                    else {
                        if !any_in_cooldown {
                            let s = HistoryWorkerStatus::idle("历史项目已同步整理");
                            let sig = format!("{}|{}", s.state, s.message);
                            if last_emitted_sig != sig {
                                last_emitted_sig = sig;
                                emit_history_worker_status(&idle_app, &st, s);
                            }
                        }
                        continue;
                    };

                    let running_st = HistoryWorkerStatus::running(&target_date);
                    emit_history_worker_status(&idle_app, &st, running_st);

                    let cancel_notify = Arc::clone(&st.idle_cancel_notify);
                    match history_projects::summarize_day_entries(
                        &endpoint,
                        &history_prompt,
                        &target_date,
                        &entries,
                        Some(cancel_notify),
                    )
                    .await
                    {
                        Ok(summary) => {
                            retry_cooldowns.remove(&(target_scope_key, target_date.clone()));
                            if let Ok(json_bytes) = serde_json::to_vec(&summary) {
                                if vault::save_summary_encrypted_or_plain_scoped(
                                    &st.logs_dir,
                                    target_scope,
                                    &target_date,
                                    &json_bytes,
                                )
                                .is_ok()
                                {
                                    if from_today_buf {
                                        match target_scope {
                                            RecordScope::Local => last_local_buf_fp = Some(fp),
                                            RecordScope::Cloud => last_cloud_buf_fp = Some(fp),
                                        }
                                    }
                                    ingest_summary_into_personal_memory(
                                        &idle_app,
                                        &st,
                                        target_scope,
                                        Some(&summary),
                                        &entries,
                                    );
                                    let _ = idle_app.emit("history-projects-updated", &target_date);
                                }
                            }
                            let done_st = HistoryWorkerStatus::idle("历史项目已同步整理");
                            last_emitted_sig = format!("{}|{}", done_st.state, done_st.message);
                            emit_history_worker_status(&idle_app, &st, done_st);
                        }
                        Err(e) => {
                            if e.contains("让位") {
                                let paused = HistoryWorkerStatus::paused_busy();
                                last_emitted_sig = format!("{}|{}", paused.state, paused.message);
                                emit_history_worker_status(&idle_app, &st, paused);
                            } else {
                                let prev_fails = retry_cooldowns
                                    .get(&(target_scope_key, target_date.clone()))
                                    .filter(|(prev_fp, _, _)| prev_fp == &fp)
                                    .map(|(_, c, _)| *c)
                                    .unwrap_or(0);
                                let fail_count = prev_fails.saturating_add(1);
                                let backoff_secs = match fail_count {
                                    1 => 30,
                                    2 => 120,
                                    3 => 300,
                                    _ => 900,
                                };
                                retry_cooldowns.insert(
                                    (target_scope_key, target_date.clone()),
                                    (
                                        fp,
                                        fail_count,
                                        std::time::Instant::now()
                                            + std::time::Duration::from_secs(backoff_secs),
                                    ),
                                );
                                let err_st =
                                    HistoryWorkerStatus::idle(format!("等待重试: {e}"));
                                last_emitted_sig = format!("{}|{}", err_st.state, err_st.message);
                                emit_history_worker_status(&idle_app, &st, err_st);
                                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                            }
                        }
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            mark_ui_ready,
            report_frontend_error,
            get_recent_startup_log,
            get_snapshot,
            set_mode,
            update_config,
            clear_cloud_api_key,
            hide_main_window,
            minimize_main_window,
            set_hotkey_capture_mode,
            get_today_log,
            clear_context,
            list_audio_devices,
            start_listening,
            stop_listening,
            toggle_manual_listening,
            cancel_listening,
            append_draft_segment,
            polish_raw_text,
            paste_to_active_window,
            check_llm_health,
            detect_cloud_api_config,
            test_cloud_api_connection,
            get_default_system_prompts,
            open_external_url,
            check_asr_status,
            check_whisper_status,
            start_whisper_server,
            stop_whisper_server,
            install_whisper_turbo,
            cancel_whisper_install,
            install_qwen3_asr,
            cancel_qwen3_asr_install,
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
            start_meeting,
            stop_meeting,
            get_meeting_state,
            list_meeting_records,
            load_meeting_record,
            rename_meeting_speaker,
            resummarize_meeting,
            delete_meeting_record,
            get_vault_status,
            setup_vault_pin,
            unlock_vault,
            lock_vault,
            change_vault_pin,
            reset_vault_and_wipe,
            get_history_timeline,
            get_day_review_detail,
            summarize_history_day_now,
            export_day_log_markdown,
            get_history_worker_status,
            edit_history_entry_and_learn,
            get_personal_memory,
            analyze_history_for_memory,
            update_memory_rule_status,
            upsert_memory_correction_rule,
            update_discovered_term_status,
            upsert_app_style_profile,
            delete_app_style_profile,
            upsert_project_memory,
            delete_project_memory,
            set_active_focus_project,
            update_personal_style_profile,
            clear_personal_memory,
        ])
        .build(tauri::generate_context!())
        .expect("error while building ShionType");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            let state = app_handle.state::<AppState>();
            if let Ok(mut mr) = state.meeting_recorder.lock() {
                if let Some(rec) = mr.take() {
                    let _ = rec.stop();
                }
            }
            if let Ok(mut srv) = state.llm_server.lock() {
                if let Some(mut handle) = srv.take() {
                    handle.stop();
                }
            };
            if let Ok(mut wsrv) = state.whisper_server.lock() {
                if let Some(mut handle) = wsrv.take() {
                    handle.stop();
                }
            };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_args_parse_handles_daemon_background_and_triggers() {
        assert_eq!(
            StartupArgs::parse(["--hotkey-daemon"]),
            StartupArgs {
                hotkey_daemon: true,
                background: false,
                software_webview: false,
                initial_trigger: None,
            }
        );
        assert_eq!(
            StartupArgs::parse(["--background", "--trigger=hold"]),
            StartupArgs {
                hotkey_daemon: false,
                background: true,
                software_webview: false,
                initial_trigger: Some(StartupTrigger::Hold),
            }
        );
        assert_eq!(
            StartupArgs::parse(["--autostart", "--trigger=meeting_online"]),
            StartupArgs {
                hotkey_daemon: false,
                background: true,
                software_webview: false,
                initial_trigger: Some(StartupTrigger::MeetingOnline),
            }
        );
        assert_eq!(
            StartupArgs::parse(["--software-webview"]),
            StartupArgs {
                hotkey_daemon: false,
                background: false,
                software_webview: true,
                initial_trigger: None,
            }
        );
        assert_eq!(
            StartupArgs::parse(["--trigger=toggle"]).initial_trigger,
            Some(StartupTrigger::Toggle)
        );
        assert_eq!(
            StartupArgs::parse(["--trigger=review"]).initial_trigger,
            Some(StartupTrigger::Review)
        );
        assert_eq!(
            StartupArgs::parse(["--trigger=meeting_offline"]).initial_trigger,
            Some(StartupTrigger::MeetingOffline)
        );
    }

    #[test]
    fn default_config_enables_autostart_and_wake_daemon() {
        let cfg = AppConfig::default();
        assert!(cfg.auto_start_on_login);
        assert!(cfg.hotkey_wake_daemon_enabled);
    }
}
