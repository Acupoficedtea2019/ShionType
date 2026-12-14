use crate::domain::RecordScope;
use crate::history_projects::{
    DailyProjectSummary, DayReviewDetail, HistoryWorkerStatus, TimelineDayNode,
};
use crate::services::vault_repo::EditHistoryEntryResult;
use crate::services::AppState;
use tauri::{AppHandle, State};

#[tauri::command]
pub fn get_today_log(state: State<'_, AppState>, scope: Option<RecordScope>) -> String {
    state.repo.get_today_log(scope)
}

#[tauri::command]
pub fn get_history_timeline(
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<Vec<TimelineDayNode>, String> {
    state.repo.get_history_timeline(scope)
}

#[tauri::command]
pub fn get_day_review_detail(
    app: AppHandle,
    state: State<'_, AppState>,
    date: String,
    scope: Option<RecordScope>,
) -> Result<DayReviewDetail, String> {
    state.repo.get_day_review_detail(Some(&app), date, scope)
}

#[tauri::command]
pub async fn summarize_history_day_now(
    app: AppHandle,
    state: State<'_, AppState>,
    date: String,
    scope: Option<RecordScope>,
) -> Result<DailyProjectSummary, String> {
    state
        .repo
        .summarize_history_day_now(&app, &state.bus, date, scope)
        .await
}

#[tauri::command]
pub fn export_day_log_markdown(
    state: State<'_, AppState>,
    date: String,
    scope: Option<RecordScope>,
) -> Result<String, String> {
    state.repo.export_day_log_markdown(date, scope)
}

#[tauri::command]
pub fn get_history_worker_status(state: State<'_, AppState>) -> HistoryWorkerStatus {
    state.repo.get_history_worker_status()
}

#[tauri::command]
pub fn edit_history_entry_and_learn(
    app: AppHandle,
    state: State<'_, AppState>,
    date: String,
    entry_id: String,
    new_polished_text: String,
    scope: Option<RecordScope>,
) -> Result<EditHistoryEntryResult, String> {
    state
        .repo
        .edit_history_entry_and_learn(&app, date, entry_id, new_polished_text, scope)
}
