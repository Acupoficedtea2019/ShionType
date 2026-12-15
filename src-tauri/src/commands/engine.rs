use crate::asr::AsrModelStatus;
use crate::domain::{CloudApiConfig, CloudApiFormat, CloudUsageSummary};
use crate::llm;
use crate::services::bus::AppSnapshot;
use crate::services::AppState;
use crate::whisper_server;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub async fn check_llm_health(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<llm::LlmHealthStatus, String> {
    state.engines.check_llm_health(&app, &state.bus).await
}

#[tauri::command]
pub fn detect_cloud_api_config(
    state: State<'_, AppState>,
    api_key: String,
    base_url: String,
    api_format: CloudApiFormat,
    model: String,
) -> llm::DetectedCloudEndpoint {
    state
        .engines
        .detect_cloud_api_config(&state.bus, api_key, base_url, api_format, model)
}

#[tauri::command]
pub async fn test_cloud_api_connection(
    app: AppHandle,
    state: State<'_, AppState>,
    cloud_api: CloudApiConfig,
) -> Result<llm::LlmHealthStatus, String> {
    state
        .engines
        .test_cloud_api_connection(&app, &state.bus, cloud_api)
        .await
}

#[tauri::command]
pub fn check_asr_status(state: State<'_, AppState>) -> Result<AsrModelStatus, String> {
    state.engines.check_asr_status(&state.bus)
}

#[tauri::command]
pub async fn check_whisper_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<whisper_server::WhisperStatus, String> {
    state.engines.check_whisper_status(&app, &state.bus).await
}

#[tauri::command]
pub fn start_whisper_server(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSnapshot, String> {
    state.engines.start_whisper_server(&app, &state.bus)
}

#[tauri::command]
pub fn stop_whisper_server(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSnapshot, String> {
    state.engines.stop_whisper_server(&app, &state.bus)
}

#[tauri::command]
pub fn start_llm_server(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.engines.start_llm_server(&app, &state.bus)
}

#[tauri::command]
pub fn stop_llm_server(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.engines.stop_llm_server(&app, &state.bus)
}

#[tauri::command]
pub fn get_cloud_usage_summary(state: State<'_, AppState>) -> Result<CloudUsageSummary, String> {
    state.engines.get_cloud_usage_summary(&state.bus)
}

#[tauri::command]
pub fn reset_cloud_usage(state: State<'_, AppState>) -> Result<CloudUsageSummary, String> {
    state.engines.reset_cloud_usage(&state.bus)
}

#[tauri::command]
pub fn set_cloud_usage_rates(
    state: State<'_, AppState>,
    input_per_m: Option<f64>,
    output_per_m: Option<f64>,
    currency: String,
) -> Result<CloudUsageSummary, String> {
    state
        .engines
        .set_cloud_usage_rates(&state.bus, input_per_m, output_per_m, currency)
}

#[tauri::command]
pub async fn reload_asr_engine(app: AppHandle) -> Result<AppSnapshot, String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.engines.reload_asr_engine(&app_clone, &state.bus)
    })
    .await
    .map_err(|e| format!("reload asr engine task failed: {e}"))?
}
