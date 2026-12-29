use crate::domain::{AppConfig, InputMode, SystemPromptConfig};
use crate::services::bus::{self, AppEventBus, AppSnapshot};
use crate::services::vault_repo::VaultRepositoryService;
use crate::services::AppState;
use crate::storage::{GlossaryImportResult, GlossaryImportTarget};
use crate::{llm, platform};
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub fn mark_ui_ready(state: State<'_, AppState>) {
    state.bus.mark_ui_ready();
}

#[tauri::command]
pub fn report_frontend_error(state: State<'_, AppState>, message: String) {
    state.bus.append_diag(&format!("frontend_error: {message}"));
}

#[tauri::command]
pub fn get_recent_startup_log(state: State<'_, AppState>) -> String {
    state.bus.recent_startup_log()
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.bus.snapshot()
}

#[tauri::command]
pub fn set_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: InputMode,
) -> Result<AppSnapshot, String> {
    state.repo.set_mode(&app, &state.bus, mode)
}

#[tauri::command]
pub fn update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AppConfig,
) -> Result<AppSnapshot, String> {
    let plan = state.repo.apply_config_update(&state.bus, config)?;
    Ok(VaultRepositoryService::finalize_config_side_effects(
        &app, plan,
    ))
}

#[tauri::command]
pub fn clear_cloud_api_key(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSnapshot, String> {
    state.repo.clear_cloud_api_key(&app, &state.bus)
}

#[tauri::command]
pub fn hide_main_window(app: AppHandle, state: State<'_, AppState>) {
    state.bus.set_hotkey_capture_mode(false);
    let _ = state
        .repo
        .lock_vault_and_clear_sensitive_runtime(&app, &state.bus, false);
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

#[tauri::command]
pub fn minimize_main_window(app: AppHandle) {
    AppEventBus::minimize_main_window(&app);
}

#[tauri::command]
pub fn toggle_maximize_main_window(app: AppHandle) -> bool {
    AppEventBus::toggle_maximize_main_window(&app)
}

#[tauri::command]
pub fn set_hotkey_capture_mode(state: State<'_, AppState>, enabled: bool) {
    state.bus.set_hotkey_capture_mode(enabled);
}

#[tauri::command]
pub fn toggle_overlay(app: AppHandle) {
    app.state::<AppState>().bus.toggle_overlay(&app);
}

#[tauri::command]
pub fn hide_overlay(app: AppHandle) {
    app.state::<AppState>().bus.hide_overlay(&app);
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    bus::open_external_url(&url)
}

#[tauri::command]
pub async fn refresh_weather_cache(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    Ok(state
        .repo
        .refresh_weather_into_state(&app, &state.bus)
        .await)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct MacosPermissionStatus {
    pub is_macos: bool,
    pub accessibility_trusted: bool,
    pub input_monitoring_granted: bool,
    pub hotkey_hook_active: bool,
    pub microphone_status: String,
    pub hotkey_hook_mode: String,
    pub event_tap_enabled: bool,
    pub mach_port_valid: bool,
    pub received_keyboard_event: bool,
    pub keyboard_event_count: u64,
    pub last_keyboard_event_ms_ago: Option<u64>,
    pub hotkey_match_count: u64,
    pub dispatch_success_count: u64,
    pub dispatch_failure_count: u64,
    pub global_hotkeys_enabled: bool,
    pub hotkey_capture_mode: bool,
    pub last_rebuild_reason: String,
    pub rebuild_count: u64,
    pub bundle_id: String,
    pub signing_mode: String,
    pub git_commit_sha: String,
    pub build_time_utc: String,
}

#[tauri::command]
pub fn check_macos_permissions(
    state: State<'_, AppState>,
    force_rebuild: Option<bool>,
) -> MacosPermissionStatus {
    if force_rebuild == Some(true) {
        platform::request_hotkey_tap_rebuild("manual_recheck");
        std::thread::sleep(std::time::Duration::from_millis(320));
    }
    let (global_hotkeys_enabled, hotkey_capture_mode) = state.bus.hotkey_diag_flags();
    let diag = platform::hotkey_diagnostics(global_hotkeys_enabled, hotkey_capture_mode);
    let build = bus::current_build_info();
    MacosPermissionStatus {
        is_macos: cfg!(target_os = "macos"),
        accessibility_trusted: diag.accessibility_trusted,
        input_monitoring_granted: diag.input_monitoring_granted,
        hotkey_hook_active: diag.hotkey_hook_active,
        microphone_status: platform::microphone_permission_status().to_string(),
        hotkey_hook_mode: diag.hotkey_hook_mode,
        event_tap_enabled: diag.event_tap_enabled,
        mach_port_valid: diag.mach_port_valid,
        received_keyboard_event: diag.received_keyboard_event,
        keyboard_event_count: diag.keyboard_event_count,
        last_keyboard_event_ms_ago: diag.last_keyboard_event_ms_ago,
        hotkey_match_count: diag.hotkey_match_count,
        dispatch_success_count: diag.dispatch_success_count,
        dispatch_failure_count: diag.dispatch_failure_count,
        global_hotkeys_enabled: diag.global_hotkeys_enabled,
        hotkey_capture_mode: diag.hotkey_capture_mode,
        last_rebuild_reason: diag.last_rebuild_reason,
        rebuild_count: diag.rebuild_count,
        bundle_id: build.bundle_id,
        signing_mode: build.signing_mode,
        git_commit_sha: build.git_commit_sha,
        build_time_utc: build.build_time_utc,
    }
}

#[tauri::command]
pub fn open_macos_privacy_settings(kind: String) -> Result<(), String> {
    platform::open_privacy_settings(&kind)
}

#[tauri::command]
pub fn get_system_language() -> String {
    platform::detect_system_language().to_string()
}

#[tauri::command]
pub fn import_glossary_text(
    app: AppHandle,
    state: State<'_, AppState>,
    content: String,
    target: GlossaryImportTarget,
    replace_existing: Option<bool>,
) -> Result<GlossaryImportResult, String> {
    state
        .repo
        .import_glossary_text(&app, &state.bus, content, target, replace_existing)
}

#[tauri::command]
pub fn export_glossary_markdown(state: State<'_, AppState>) -> Result<String, String> {
    state.repo.export_glossary_markdown(&state.bus)
}

#[tauri::command]
pub fn get_default_system_prompts() -> SystemPromptConfig {
    llm::default_system_prompts()
}

#[tauri::command]
pub fn get_hl_pack_status() -> crate::correction::unicode_pack::HlPackRuntimeStatus {
    crate::correction::unicode_pack::current_pack_status()
}

#[tauri::command]
pub fn inspect_hl_pack_u14(
    pack_u14: String,
) -> Result<crate::correction::unicode_pack::PackInspectReport, String> {
    crate::correction::unicode_pack::inspect_pack_u14(&pack_u14)
}

#[tauri::command]
pub fn apply_personal_hl_pack(
    state: State<'_, AppState>,
    pack_u14: String,
) -> Result<crate::correction::unicode_pack::HlPackRuntimeStatus, String> {
    crate::correction::unicode_pack::apply_personal_pack_u14(state.bus.data_dir(), &pack_u14)
}

#[tauri::command]
pub fn clear_personal_hl_pack(
    state: State<'_, AppState>,
) -> Result<crate::correction::unicode_pack::HlPackRuntimeStatus, String> {
    crate::correction::unicode_pack::clear_personal_pack(state.bus.data_dir())
}

#[tauri::command]
pub fn export_active_hl_pack_u14(include_builtin: Option<bool>) -> Result<String, String> {
    crate::correction::unicode_pack::export_active_pack_u14(include_builtin.unwrap_or(false))
}
