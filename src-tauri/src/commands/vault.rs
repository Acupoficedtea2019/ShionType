use crate::domain::VaultStatus;
use crate::services::AppState;
use tauri::{AppHandle, State};

#[tauri::command]
pub fn get_vault_status(state: State<'_, AppState>) -> Result<VaultStatus, String> {
    state.repo.get_vault_status()
}

#[tauri::command]
pub fn setup_vault_pin(
    state: State<'_, AppState>,
    pin: String,
    confirm_pin: String,
) -> Result<VaultStatus, String> {
    state.repo.setup_vault_pin(&pin, &confirm_pin)
}

#[tauri::command]
pub fn unlock_vault(
    app: AppHandle,
    state: State<'_, AppState>,
    pin: String,
) -> Result<VaultStatus, String> {
    let status = state.repo.unlock_vault(&pin)?;
    state.edit_learning.flush_deferred(&app, &state.repo);
    let _ = state
        .repo
        .promote_expired_pending_rules(Some(&app), crate::domain::RecordScope::Local);
    let _ = state
        .repo
        .promote_expired_pending_rules(Some(&app), crate::domain::RecordScope::Cloud);
    Ok(status)
}

#[tauri::command]
pub fn lock_vault(app: AppHandle, state: State<'_, AppState>) -> Result<VaultStatus, String> {
    state.edit_learning.invalidate();
    state
        .repo
        .lock_vault_and_clear_sensitive_runtime(&app, &state.bus, true)
}

#[tauri::command]
pub fn change_vault_pin(
    state: State<'_, AppState>,
    old_pin: String,
    new_pin: String,
    confirm_pin: String,
) -> Result<VaultStatus, String> {
    state.repo.change_vault_pin(&old_pin, &new_pin, &confirm_pin)
}

#[tauri::command]
pub fn reset_vault_and_wipe(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<VaultStatus, String> {
    state.edit_learning.invalidate();
    state.edit_learning.clear_deferred();
    state.repo.reset_vault_and_wipe(&app, &state.bus)
}
