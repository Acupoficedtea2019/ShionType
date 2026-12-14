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
}

#[tauri::command]
pub fn check_macos_permissions() -> MacosPermissionStatus {
    MacosPermissionStatus {
        is_macos: cfg!(target_os = "macos"),
        accessibility_trusted: platform::is_accessibility_trusted(),
        input_monitoring_granted: platform::is_input_monitoring_granted(),
        hotkey_hook_active: platform::is_hotkey_hook_active(),
        microphone_status: platform::microphone_permission_status().to_string(),
        hotkey_hook_mode: platform::hotkey_hook_mode().to_string(),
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
