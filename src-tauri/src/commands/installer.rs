use crate::domain::SystemAudioCaptureStatus;
use crate::installer;
use crate::services::AppState;
use tauri::{AppHandle, State};

#[tauri::command]
pub async fn detect_system_hardware(
    state: State<'_, AppState>,
) -> Result<installer::SystemHardwareInfo, String> {
    state.assets.detect_system_hardware(&state.bus).await
}

#[tauri::command]
pub async fn start_setup_install(
    app: AppHandle,
    state: State<'_, AppState>,
    request: installer::SetupRequest,
) -> Result<(), String> {
    state.assets.start_setup_install(app, request).await
}

#[tauri::command]
pub fn cancel_setup_install(state: State<'_, AppState>) {
    state.assets.cancel_setup_install();
}

#[tauri::command]
pub async fn install_whisper_turbo(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.assets.install_whisper_turbo(app, &state.bus).await
}

#[tauri::command]
pub fn cancel_whisper_install(state: State<'_, AppState>) {
    state.assets.cancel_whisper_install();
}

#[tauri::command]
pub async fn install_qwen3_asr(
    app: AppHandle,
    state: State<'_, AppState>,
    variant: String,
) -> Result<(), String> {
    state
        .assets
        .install_qwen3_asr(app, &state.bus, variant)
        .await
}

#[tauri::command]
pub fn cancel_qwen3_asr_install(state: State<'_, AppState>) {
    state.assets.cancel_qwen3_asr_install();
}

#[tauri::command]
pub async fn check_system_audio_status(
    state: State<'_, AppState>,
) -> Result<SystemAudioCaptureStatus, String> {
    Ok(state.assets.check_system_audio_status().await)
}

#[tauri::command]
pub async fn install_virtual_audio_driver(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SystemAudioCaptureStatus, String> {
    state.assets.install_virtual_audio_driver(app).await
}
