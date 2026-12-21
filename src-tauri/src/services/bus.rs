use crate::domain::{
    epoch_ms_now, AppConfig, AppPhase, DraftSegment, HotkeyRuntimeConfig, MeetingLiveState,
    MeetingStatus, TriggerMode,
};
use crate::{infra, platform, secrets};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tauri::menu::MenuItem;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildInfo {
    pub version: String,
    pub git_commit_sha: String,
    pub build_time_utc: String,
    pub bundle_id: String,
    pub signing_mode: String,
}

pub fn current_build_info() -> BuildInfo {
    BuildInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        git_commit_sha: option_env!("SHION_GIT_SHA").unwrap_or("unknown").to_string(),
        build_time_utc: option_env!("SHION_BUILD_TIME")
            .unwrap_or("unknown")
            .to_string(),
        bundle_id: "com.shiontype.desktop".to_string(),
        signing_mode: option_env!("SHION_SIGNING_MODE")
            .unwrap_or("local")
            .to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub phase: AppPhase,
    pub active_trigger_mode: Option<TriggerMode>,
    pub config: AppConfig,
    pub partial_text: String,
    pub polished_text: String,
    pub last_duration_ms: Option<u64>,
    pub last_error: Option<String>,
    pub active_session_id: Option<String>,
    pub segments: Vec<DraftSegment>,
    pub llm_server_running: bool,
    pub llm_ready: bool,
    pub asr_loaded: bool,
    pub whisper_server_running: bool,
    pub whisper_ready: bool,
    pub today_log_path: String,
    #[serde(default)]
    pub today_utterance_count: usize,
    pub context_preview: String,
    pub weather_preview: Option<String>,
    pub setup_required: bool,
    pub meeting: MeetingLiveState,
    pub cloud_api_key_encrypted: bool,
    pub cloud_api_key_masked: String,
    pub build_info: BuildInfo,
}

pub struct RuntimeState {
    pub phase: AppPhase,
    pub active_trigger_mode: Option<TriggerMode>,
    pub config: AppConfig,
    pub partial_text: String,
    pub polished_text: String,
    pub last_duration_ms: Option<u64>,
    pub last_error: Option<String>,
    pub active_session_id: Option<String>,
    pub segments: Vec<DraftSegment>,
    pub llm_server_running: bool,
    pub llm_ready: bool,
    pub asr_loaded: bool,
    pub whisper_server_running: bool,
    pub whisper_ready: bool,
    pub today_log_path: String,
    pub today_utterance_count: usize,
    pub context_preview: String,
    pub weather_preview: Option<String>,
    pub setup_required: bool,
    pub meeting: MeetingLiveState,
}

impl RuntimeState {
    pub fn new(config: AppConfig, today_log_path: String, setup_required: bool) -> Self {
        Self {
            phase: AppPhase::Idle,
            active_trigger_mode: None,
            config,
            partial_text: String::new(),
            polished_text: String::new(),
            last_duration_ms: None,
            last_error: None,
            active_session_id: None,
            segments: Vec::new(),
            llm_server_running: false,
            llm_ready: false,
            asr_loaded: false,
            whisper_server_running: false,
            whisper_ready: false,
            today_log_path,
            today_utterance_count: 0,
            context_preview: String::new(),
            weather_preview: None,
            setup_required,
            meeting: MeetingLiveState::default(),
        }
    }

    pub fn snapshot(&self) -> AppSnapshot {
        let mut masked_cfg = self.config.clone();
        let raw_key = masked_cfg.cloud_api.api_key.trim().to_string();
        let has_cloud_key = !raw_key.is_empty();
        let masked_preview = secrets::mask_api_key_for_display(&raw_key);
        if has_cloud_key {
            masked_cfg.cloud_api.api_key = secrets::MASKED_KEY_SENTINEL.to_string();
        }
        AppSnapshot {
            phase: self.phase,
            active_trigger_mode: self.active_trigger_mode,
            config: masked_cfg,
            partial_text: self.partial_text.clone(),
            polished_text: self.polished_text.clone(),
            last_duration_ms: self.last_duration_ms,
            last_error: self.last_error.clone(),
            active_session_id: self.active_session_id.clone(),
            segments: self.segments.clone(),
            llm_server_running: self.llm_server_running,
            llm_ready: self.llm_ready,
            asr_loaded: self.asr_loaded,
            whisper_server_running: self.whisper_server_running,
            whisper_ready: self.whisper_ready,
            today_log_path: self.today_log_path.clone(),
            today_utterance_count: self.today_utterance_count,
            context_preview: self.context_preview.clone(),
            weather_preview: self.weather_preview.clone(),
            setup_required: self.setup_required,
            meeting: self.meeting.clone(),
            cloud_api_key_encrypted: has_cloud_key,
            cloud_api_key_masked: masked_preview,
            build_info: current_build_info(),
        }
    }
}

pub struct TrayMenuHandles {
    pub dictation: MenuItem<tauri::Wry>,
    pub hotkeys: MenuItem<tauri::Wry>,
    pub overlay: MenuItem<tauri::Wry>,
    pub main: MenuItem<tauri::Wry>,
    pub quit: MenuItem<tauri::Wry>,
}

pub fn tray_labels(
    lang: &str,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
) {
    match lang {
        "zh" => (
            "开始/停止语音输入",
            "快捷键全局生效（暂停/恢复）",
            "预览悬浮球",
            "打开设置主窗口",
            "退出 ShionType",
        ),
        "pl" => (
            "Rozpocznij/Zatrzymaj dyktowanie",
            "Skróty globalne (wstrzymaj/wznów)",
            "Podgląd pływającej kapsuły",
            "Otwórz ustawienia",
            "Zakończ ShionType",
        ),
        "ja" => (
            "音声入力を開始/停止",
            "グローバルショートカット（一時停止/再開）",
            "フローティングバーを表示",
            "設定ウィンドウを開く",
            "ShionType を終了",
        ),
        "ko" => (
            "음성 입력 시작/중지",
            "전역 단축키 (일시 정지/재개)",
            "플로팅 캡슐 미리 보기",
            "설정 창 열기",
            "ShionType 종료",
        ),
        "de" => (
            "Spracheingabe starten/stoppen",
            "Globale Kürzel (Pause/Fortsetzen)",
            "Schwebekapsel anzeigen",
            "Einstellungen öffnen",
            "ShionType beenden",
        ),
        "fr" => (
            "Démarrer/Arrêter la dictée",
            "Raccourcis globaux (pause/reprise)",
            "Afficher la bulle flottante",
            "Ouvrir les paramètres",
            "Quitter ShionType",
        ),
        _ => (
            "Start/Stop Voice Input",
            "Global Hotkeys (Pause/Resume)",
            "Preview Floating Orb",
            "Open Settings",
            "Quit ShionType",
        ),
    }
}

pub fn apply_tray_language(app: &AppHandle, lang: &str) {
    if let Some(handles) = app.try_state::<TrayMenuHandles>() {
        let (lbl_dictation, lbl_hotkeys, lbl_overlay, lbl_main, lbl_quit) = tray_labels(lang);
        let _ = handles.dictation.set_text(lbl_dictation);
        let _ = handles.hotkeys.set_text(lbl_hotkeys);
        let _ = handles.overlay.set_text(lbl_overlay);
        let _ = handles.main.set_text(lbl_main);
        let _ = handles.quit.set_text(lbl_quit);
    }
}

pub fn append_startup_diag(data_dir: &Path, line: &str) {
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

fn read_tail_lines(path: &Path, max_lines: usize) -> String {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = raw.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

pub fn open_external_url(url: &str) -> Result<(), String> {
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

pub struct AppEventBus {
    runtime: Mutex<RuntimeState>,
    data_dir: PathBuf,
    hotkey_capture_mode: Arc<AtomicBool>,
    hotkey_config: Arc<RwLock<HotkeyRuntimeConfig>>,
    last_user_activity_epoch_ms: Arc<AtomicU64>,
    idle_cancel_notify: Arc<tokio::sync::Notify>,
    ui_ready: Arc<AtomicBool>,
    overlay_seq: Arc<AtomicU64>,
    overlay_owner_op_id: Arc<AtomicU64>,
    today_count_cache: Mutex<(u64, usize)>,
}

impl AppEventBus {
    pub fn new(
        config: AppConfig,
        data_dir: PathBuf,
        today_log_path: String,
        setup_required: bool,
    ) -> Self {
        let hk_cfg = config.to_hotkey_runtime_config();
        Self {
            runtime: Mutex::new(RuntimeState::new(config, today_log_path, setup_required)),
            data_dir,
            hotkey_capture_mode: Arc::new(AtomicBool::new(false)),
            hotkey_config: Arc::new(RwLock::new(hk_cfg)),
            last_user_activity_epoch_ms: Arc::new(AtomicU64::new(epoch_ms_now())),
            idle_cancel_notify: Arc::new(tokio::sync::Notify::new()),
            ui_ready: Arc::new(AtomicBool::new(false)),
            overlay_seq: Arc::new(AtomicU64::new(0)),
            overlay_owner_op_id: Arc::new(AtomicU64::new(0)),
            today_count_cache: Mutex::new((0, 0)),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn read_runtime<R>(&self, f: impl FnOnce(&RuntimeState) -> R) -> Result<R, String> {
        let guard = self
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        Ok(f(&guard))
    }

    pub fn write_runtime<R>(&self, f: impl FnOnce(&mut RuntimeState) -> R) -> Result<R, String> {
        let mut guard = self
            .runtime
            .lock()
            .map_err(|_| "runtime state lock poisoned".to_string())?;
        Ok(f(&mut guard))
    }

    pub fn snapshot(&self) -> Result<AppSnapshot, String> {
        let now_ms = epoch_ms_now();
        let refresh = self
            .today_count_cache
            .lock()
            .ok()
            .map(|g| g.0 == 0 || now_ms.saturating_sub(g.0) >= 1200)
            .unwrap_or(false);
        let refreshed_count = if refresh {
            let logs_dir = crate::storage::resolve_logs_dir(&self.data_dir);
            let count = crate::vault::count_today_utterances(&logs_dir);
            if let Ok(mut g) = self.today_count_cache.lock() {
                *g = (now_ms, count);
            }
            Some(count)
        } else {
            None
        };
        if let Some(count) = refreshed_count {
            self.write_runtime(|rt| {
                rt.today_utterance_count = count;
                rt.snapshot()
            })
        } else {
            self.read_runtime(RuntimeState::snapshot)
        }
    }

    pub fn emit_snapshot(&self, app: &AppHandle) {
        if let Ok(snap) = self.snapshot() {
            let _ = app.emit("state-changed", snap);
        }
    }

    pub fn emit_meeting_state(&self, app: &AppHandle) {
        if let Ok(snap) = self.snapshot() {
            let _ = app.emit("meeting-updated", &snap.meeting);
            let _ = app.emit("state-changed", snap);
        }
    }

    pub fn update_meeting_progress(
        &self,
        app: &AppHandle,
        status: MeetingStatus,
        percent: f64,
        detail: String,
    ) {
        let _ = self.write_runtime(|rt| {
            rt.meeting.status = status;
            rt.meeting.progress_percent = percent;
            rt.meeting.progress_detail = detail;
        });
        self.emit_meeting_state(app);
    }

    pub fn mark_user_activity(&self) {
        self.last_user_activity_epoch_ms
            .store(epoch_ms_now(), Ordering::SeqCst);
        self.idle_cancel_notify.notify_waiters();
    }

    pub fn idle_elapsed_ms(&self) -> u64 {
        let last = self.last_user_activity_epoch_ms.load(Ordering::Relaxed);
        epoch_ms_now().saturating_sub(last)
    }

    pub fn idle_cancel_notify(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.idle_cancel_notify)
    }

    pub fn mark_ui_ready(&self) {
        if !self.ui_ready.swap(true, Ordering::SeqCst) {
            self.append_diag("ui_ready confirmed");
        }
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn ui_ready_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.ui_ready)
    }

    pub fn append_diag(&self, line: &str) {
        append_startup_diag(&self.data_dir, line);
    }

    pub fn recent_startup_log(&self) -> String {
        let startup_path = self.data_dir.join("startup.log");
        let mut sections = Vec::new();
        let startup_tail = read_tail_lines(&startup_path, 45);
        if !startup_tail.is_empty() {
            sections.push(format!("=== startup.log ===\n{startup_tail}"));
        }
        let llama_bin = self
            .read_runtime(|rt| rt.config.llm_binary_path.clone())
            .unwrap_or_default();
        if !llama_bin.trim().is_empty() {
            if let Some(llama_dir) = infra::paths::resolve_workspace_or_exe_path(&llama_bin).parent()
            {
                let llama_log = llama_dir.join("llama-server.log");
                let llama_tail = read_tail_lines(&llama_log, 20);
                if !llama_tail.is_empty() {
                    sections.push(format!("=== llama-server.log ===\n{llama_tail}"));
                }
            }
        }
        if cfg!(target_os = "macos") {
            let (global_enabled, capture_mode) = self.hotkey_diag_flags();
            let d = platform::hotkey_diagnostics(global_enabled, capture_mode);
            let bi = current_build_info();
            sections.push(format!(
                "=== macos_hotkey_diag ===\nversion={} sha={} build_time={} signing={} bundle_id={}\nax={} input={} mode={} active={} tap_enabled={} port_valid={}\nkbd_seen={} kbd_events={} last_evt_ms_ago={:?} matches={} dispatch_ok={} dispatch_fail={}\nglobal_enabled={} capture_mode={} rebuilds={} last_rebuild={}",
                bi.version,
                bi.git_commit_sha,
                bi.build_time_utc,
                bi.signing_mode,
                bi.bundle_id,
                d.accessibility_trusted,
                d.input_monitoring_granted,
                d.hotkey_hook_mode,
                d.hotkey_hook_active,
                d.event_tap_enabled,
                d.mach_port_valid,
                d.received_keyboard_event,
                d.keyboard_event_count,
                d.last_keyboard_event_ms_ago,
                d.hotkey_match_count,
                d.dispatch_success_count,
                d.dispatch_failure_count,
                d.global_hotkeys_enabled,
                d.hotkey_capture_mode,
                d.rebuild_count,
                d.last_rebuild_reason,
            ));
        }
        if sections.is_empty() {
            "暂无诊断日志".to_string()
        } else {
            sections.join("\n\n")
        }
    }

    pub fn hotkey_diag_flags(&self) -> (bool, bool) {
        let global_enabled = self
            .read_runtime(|rt| rt.config.hotkeys_enabled)
            .unwrap_or(false);
        let capture_mode = self.hotkey_capture_mode.load(Ordering::Relaxed);
        (global_enabled, capture_mode)
    }

    pub fn set_hotkey_capture_mode(&self, enabled: bool) {
        self.hotkey_capture_mode.store(enabled, Ordering::SeqCst);
        platform::reset_hotkey_capture_state();
    }

    pub fn sync_hotkey_config(&self, cfg: &AppConfig) {
        if let Ok(mut hk_guard) = self.hotkey_config.write() {
            *hk_guard = cfg.to_hotkey_runtime_config();
        }
    }

    pub fn hotkey_handles(&self) -> (Arc<RwLock<HotkeyRuntimeConfig>>, Arc<AtomicBool>) {
        (
            Arc::clone(&self.hotkey_config),
            Arc::clone(&self.hotkey_capture_mode),
        )
    }

    pub fn show_overlay_for_op(&self, app: &AppHandle, reposition: bool, op_id: u64) -> u64 {
        self.overlay_owner_op_id.store(op_id, Ordering::SeqCst);
        self.show_overlay(app, reposition)
    }

    pub fn hide_overlay_for_op(&self, app: &AppHandle, op_id: u64) {
        let cur = self.overlay_owner_op_id.load(Ordering::SeqCst);
        if cur != 0 && cur != op_id {
            return;
        }
        self.overlay_owner_op_id.store(0, Ordering::SeqCst);
        self.hide_overlay(app);
    }

    pub fn schedule_overlay_toast_hide_for_op(
        &self,
        app: &AppHandle,
        payload: serde_json::Value,
        delay_ms: u64,
        op_id: u64,
    ) {
        let cur = self.overlay_owner_op_id.load(Ordering::SeqCst);
        if cur != 0 && cur != op_id {
            return;
        }
        self.overlay_owner_op_id.store(0, Ordering::SeqCst);
        self.schedule_overlay_toast_hide(app, payload, delay_ms);
    }

    pub fn show_overlay(&self, app: &AppHandle, reposition: bool) -> u64 {
        let seq = self.overlay_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let app_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(win) = app_main.get_webview_window("overlay") {
                platform::show_overlay_window(&win, reposition);
            }
        });
        seq
    }

    pub fn hide_overlay(&self, app: &AppHandle) {
        self.overlay_owner_op_id.store(0, Ordering::SeqCst);
        self.overlay_seq.fetch_add(1, Ordering::SeqCst);
        let keep_for_meeting = self
            .read_runtime(|rt| {
                matches!(
                    rt.meeting.status,
                    MeetingStatus::Recording
                        | MeetingStatus::Paused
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
        let app_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(win) = app_main.get_webview_window("overlay") {
                platform::hide_overlay_window(&win);
            }
        });
    }

    pub fn schedule_overlay_toast_hide(
        &self,
        app: &AppHandle,
        payload: serde_json::Value,
        delay_ms: u64,
    ) {
        let seq = self.show_overlay(app, false);
        let _ = app.emit("overlay-toast", payload);
        let app_hide = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            let should_hide = app_hide
                .try_state::<super::AppState>()
                .map(|st| st.bus.should_auto_hide_overlay(seq))
                .unwrap_or(false);
            if should_hide {
                if let Some(st) = app_hide.try_state::<super::AppState>() {
                    st.bus.hide_overlay(&app_hide);
                }
            }
        });
    }

    pub fn should_auto_hide_overlay(&self, expected_seq: u64) -> bool {
        let same_seq = self.overlay_seq.load(Ordering::SeqCst) == expected_seq;
        let still_idle = self
            .read_runtime(|rt| rt.phase == AppPhase::Idle)
            .unwrap_or(false);
        same_seq && still_idle
    }

    pub fn toggle_overlay(&self, app: &AppHandle) {
        if let Some(win) = app.get_webview_window("overlay") {
            if win.is_visible().unwrap_or(false) {
                self.hide_overlay(app);
            } else {
                let is_idle = self
                    .read_runtime(|rt| rt.phase == AppPhase::Idle)
                    .unwrap_or(false);
                if is_idle {
                    let seq = self.show_overlay(app, true);
                    let _ = app.emit("overlay-toast", serde_json::json!({ "kind": "preview" }));
                    let app_hide = app.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
                        if let Some(st) = app_hide.try_state::<super::AppState>() {
                            if st.bus.should_auto_hide_overlay(seq) {
                                st.bus.hide_overlay(&app_hide);
                            }
                        }
                    });
                } else {
                    self.show_overlay(app, true);
                }
            }
        }
    }

    pub fn show_main_window(app: &AppHandle) {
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

    pub fn minimize_main_window(app: &AppHandle) {
        if let Some(win) = app.get_webview_window("main") {
            let _ = win.minimize();
        }
    }

    pub fn toggle_maximize_main_window(app: &AppHandle) -> bool {
        let Some(win) = app.get_webview_window("main") else {
            return false;
        };
        let target_max = !win.is_maximized().unwrap_or(false);
        #[cfg(target_os = "macos")]
        {
            let win_main = win.clone();
            let _ = app.run_on_main_thread(move || {
                if target_max {
                    let _ = win_main.maximize();
                } else {
                    let _ = win_main.unmaximize();
                }
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            if target_max {
                let _ = win.maximize();
            } else {
                let _ = win.unmaximize();
            }
        }
        target_max
    }
}
