use crate::audio::{self, AudioDeviceInfo, AudioStopResult};
use crate::domain::{DraftSegment, InputMode, PolishTemplate, TriggerMode};
use crate::llm::PolishResult;
use crate::services::bus::AppSnapshot;
use crate::services::AppState;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub fn clear_context(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.dictation.clear_context(&app, &state.bus)
}

#[tauri::command]
pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    audio::list_input_devices()
}

#[tauri::command]
pub async fn start_listening(app: AppHandle) -> Result<AppSnapshot, String> {
    let app_clone = app.clone();
    let trigger = app_clone.state::<AppState>().bus.read_runtime(|guard| match guard.config.mode {
        InputMode::Quick => TriggerMode::Hold,
        InputMode::Review => TriggerMode::Review,
    })?;
    app_clone
        .state::<AppState>()
        .dictation
        .request_start_listening(app, trigger)
        .await
}

#[tauri::command]
pub async fn stop_listening(app: AppHandle) -> Result<AudioStopResult, String> {
    let app_clone = app.clone();
    let auto_polish = app_clone
        .state::<AppState>()
        .bus
        .read_runtime(|guard| guard.config.mode == InputMode::Quick)
        .unwrap_or(true);
    app_clone
        .state::<AppState>()
        .dictation
        .request_stop_listening(app, auto_polish)
        .await
}

#[tauri::command]
pub async fn toggle_manual_listening(app: AppHandle) -> Result<AppSnapshot, String> {
    app.state::<AppState>()
        .dictation
        .request_manual_toggle(app.clone())
        .await
}

#[tauri::command]
pub async fn cancel_listening(app: AppHandle) -> Result<AppSnapshot, String> {
    app.state::<AppState>()
        .dictation
        .request_cancel_listening(app.clone())
        .await
}

#[tauri::command]
pub fn append_draft_segment(
    app: AppHandle,
    state: State<'_, AppState>,
    raw_text: String,
    duration_ms: u64,
) -> Result<DraftSegment, String> {
    state
        .dictation
        .append_draft_segment(&app, &state.bus, raw_text, duration_ms)
}

#[tauri::command]
pub async fn polish_raw_text(
    app: AppHandle,
    _state: State<'_, AppState>,
    raw_text: String,
    template: PolishTemplate,
) -> Result<PolishResult, String> {
    app.state::<AppState>()
        .dictation
        .polish_raw_text(&app, raw_text, template)
        .await
}

#[tauri::command]
pub fn paste_to_active_window(state: State<'_, AppState>, text: String) -> Result<(), String> {
    state.dictation.paste_to_active_window(&state.bus, &text)
}
