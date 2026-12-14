use crate::domain::RecordScope;
use crate::personal_memory::{
    AppStyleProfile, MemoryItemStatus, PersonalMemoryStore, PersonalStyleProfile, ProjectMemory,
};
use crate::services::vault_repo::MemoryMutation;
use crate::services::AppState;
use tauri::{AppHandle, State};

#[tauri::command]
pub fn get_personal_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<PersonalMemoryStore, String> {
    state.repo.get_personal_memory(Some(&app), scope)
}

#[tauri::command]
pub fn analyze_history_for_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<PersonalMemoryStore, String> {
    state.repo.analyze_history_for_memory(&app, scope)
}

#[tauri::command]
pub fn update_memory_rule_status(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    rule_id: String,
    status: MemoryItemStatus,
    delete: Option<bool>,
) -> Result<PersonalMemoryStore, String> {
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::UpdateRuleStatus {
            rule_id,
            status,
            delete: delete.unwrap_or(false),
        },
    )
}

#[tauri::command]
pub fn upsert_memory_correction_rule(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    wrong: String,
    right: String,
    app_context_hint: Option<String>,
) -> Result<PersonalMemoryStore, String> {
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::UpsertCorrectionRule {
            wrong,
            right,
            app_context_hint,
        },
    )
}

#[tauri::command]
pub fn update_discovered_term_status(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    term_id: String,
    status: MemoryItemStatus,
    delete: Option<bool>,
) -> Result<PersonalMemoryStore, String> {
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::UpdateDiscoveredTermStatus {
            term_id,
            status,
            delete: delete.unwrap_or(false),
        },
    )
}

#[tauri::command]
pub fn upsert_app_style_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    profile: AppStyleProfile,
) -> Result<PersonalMemoryStore, String> {
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::UpsertAppStyleProfile { profile },
    )
}

#[tauri::command]
pub fn delete_app_style_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    app_key: String,
) -> Result<PersonalMemoryStore, String> {
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::DeleteAppStyleProfile { app_key },
    )
}

#[tauri::command]
pub fn upsert_project_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    project: ProjectMemory,
) -> Result<PersonalMemoryStore, String> {
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::UpsertProjectMemory { project },
    )
}

#[tauri::command]
pub fn delete_project_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    project_id: String,
) -> Result<PersonalMemoryStore, String> {
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::DeleteProjectMemory { project_id },
    )
}

#[tauri::command]
pub fn set_active_focus_project(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    project_name: Option<String>,
) -> Result<PersonalMemoryStore, String> {
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::SetActiveFocusProject { project_name },
    )
}

#[tauri::command]
pub fn update_personal_style_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
    style_profile: PersonalStyleProfile,
) -> Result<PersonalMemoryStore, String> {
    if !style_profile.auto_learn_enabled {
        state.edit_learning.invalidate();
    }
    state.repo.mutate_personal_memory(
        &app,
        scope,
        MemoryMutation::UpdatePersonalStyleProfile { style_profile },
    )
}

#[tauri::command]
pub fn clear_personal_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<RecordScope>,
) -> Result<PersonalMemoryStore, String> {
    state
        .repo
        .mutate_personal_memory(&app, scope, MemoryMutation::ClearAll)
}
