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
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let trigger = state
            .bus
            .read_runtime(|guard| match guard.config.mode {
                InputMode::Quick => TriggerMode::Hold,
                InputMode::Review => TriggerMode::Review,
            })?;
        match state.dictation.begin_listening(&app_clone, trigger) {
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
    .map_err(|e| format!("start listening task failed: {e}"))?
}

#[tauri::command]
pub async fn stop_listening(app: AppHandle) -> Result<AudioStopResult, String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let auto_polish = state
            .bus
            .read_runtime(|guard| guard.config.mode == InputMode::Quick)
            .unwrap_or(true);
        state.dictation.finish_listening(&app_clone, auto_polish)
    })
    .await
    .map_err(|e| format!("stop listening task failed: {e}"))?
}

#[tauri::command]
pub async fn toggle_manual_listening(app: AppHandle) -> Result<AppSnapshot, String> {
    app.state::<AppState>()
        .dictation
        .toggle_manual_listening(app.clone())
        .await
}

#[tauri::command]
pub async fn cancel_listening(app: AppHandle) -> Result<AppSnapshot, String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.dictation.cancel_listening(&app_clone)?;
        state.bus.snapshot()
    })
    .await
    .map_err(|e| format!("cancel listening task failed: {e}"))?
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
