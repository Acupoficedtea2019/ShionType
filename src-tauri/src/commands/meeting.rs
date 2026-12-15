use crate::domain::{MeetingLiveState, MeetingMode, MeetingRecord, RecordScope};
use crate::meeting::MeetingRecordSummary;
use crate::services::AppState;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub async fn start_meeting(app: AppHandle, mode: MeetingMode) -> Result<MeetingLiveState, String> {
    tokio::task::spawn_blocking(move || app.state::<AppState>().meeting.start_meeting(&app, mode))
        .await
        .map_err(|e| format!("启动会议任务异常: {e}"))?
}

#[tauri::command]
pub async fn stop_meeting(app: AppHandle) -> Result<MeetingLiveState, String> {
    tokio::task::spawn_blocking(move || app.state::<AppState>().meeting.stop_meeting(&app))
        .await
        .map_err(|e| format!("停止会议任务异常: {e}"))?
}

#[tauri::command]
pub fn toggle_pause_meeting(app: AppHandle) -> Result<MeetingLiveState, String> {
    app.state::<AppState>().meeting.toggle_pause_meeting(&app)
}

#[tauri::command]
pub fn get_meeting_state(state: State<'_, AppState>) -> MeetingLiveState {
    state.meeting.get_meeting_state(&state.bus)
}

#[tauri::command]
pub fn list_meeting_records(
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<Vec<MeetingRecordSummary>, String> {
    state.meeting.list_meeting_records(&state.repo, scope)
}

#[tauri::command]
pub fn load_meeting_record(
    state: State<'_, AppState>,
    id: String,
    scope: Option<RecordScope>,
) -> Result<MeetingRecord, String> {
    state
        .meeting
        .load_meeting_record(&state.bus, &state.repo, id, scope)
}

#[tauri::command]
pub fn rename_meeting_speaker(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    speaker_id: String,
    new_label: String,
    scope: Option<RecordScope>,
) -> Result<MeetingRecord, String> {
    state.meeting.rename_meeting_speaker(
        &app,
        &state.bus,
        &state.repo,
        id,
        speaker_id,
        new_label,
        scope,
    )
}

#[tauri::command]
pub async fn resummarize_meeting(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    scope: Option<RecordScope>,
) -> Result<MeetingRecord, String> {
    state
        .meeting
        .resummarize_meeting(&app, &state.bus, &state.repo, id, scope)
        .await
}

#[tauri::command]
pub fn delete_meeting_record(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    scope: Option<RecordScope>,
) -> Result<(), String> {
    state
        .meeting
        .delete_meeting_record(&app, &state.bus, &state.repo, id, scope)
}
