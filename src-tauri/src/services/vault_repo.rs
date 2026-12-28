use super::bus::{apply_tray_language, AppEventBus, AppSnapshot};
use crate::domain::{
    AppConfig, AsrEngineMode, ConversionLogEntry, EngineSource, InputMode, MeetingStatus,
    RecordScope, StoredLogEntry, VaultStatus, WeatherSnapshot,
};
use crate::history_projects::{
    DailyProjectSummary, DayReviewDetail, HistoryWorkerStatus, TimelineDayNode,
};
use crate::personal_memory::{
    AppStyleProfile, EditLearnSummary, ExternalCorrectionCandidate, MemoryItemStatus,
    PersonalMemoryStore, PersonalStyleProfile, ProjectMemory,
};
use crate::storage::{GlossaryImportResult, GlossaryImportTarget};
use crate::{extensions, history_projects, llm, meeting, personal_memory, platform, secrets, storage, vault};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Default)]
pub struct TodayPlainBuffers {
    pub local: (String, Vec<StoredLogEntry>),
    pub cloud: (String, Vec<StoredLogEntry>),
}

#[derive(Debug, Clone, Serialize)]
pub struct EditHistoryEntryResult {
    pub entry: StoredLogEntry,
    pub learned: EditLearnSummary,
    pub memory: PersonalMemoryStore,
}

pub struct ConfigUpdatePlan {
    pub snapshot: AppSnapshot,
    pub need_reload_asr: bool,
    pub hotwords_changed: bool,
    pub asr_dir: String,
    pub asr_lang: String,
    pub weather_changed: bool,
    pub startup_sync_changed: bool,
    pub asr_mode_changed: bool,
    pub engine_source_changed: bool,
    pub new_asr_mode: AsrEngineMode,
    pub cfg_snapshot: AppConfig,
}

#[derive(Debug, Clone)]
pub enum MemoryMutation {
    UpdateRuleStatus {
        rule_id: String,
        status: MemoryItemStatus,
        delete: bool,
    },
    UpsertCorrectionRule {
        wrong: String,
        right: String,
        app_context_hint: Option<String>,
    },
    UpdateDiscoveredTermStatus {
        term_id: String,
        status: MemoryItemStatus,
        delete: bool,
    },
    UpsertAppStyleProfile {
        profile: AppStyleProfile,
    },
    DeleteAppStyleProfile {
        app_key: String,
    },
    UpsertProjectMemory {
        project: ProjectMemory,
    },
    DeleteProjectMemory {
        project_id: String,
    },
    SetActiveFocusProject {
        project_name: Option<String>,
    },
    UpdatePersonalStyleProfile {
        style_profile: PersonalStyleProfile,
    },
    ClearAll,
}

pub fn apply_memory_mutation(
    store: &mut PersonalMemoryStore,
    mutation: MemoryMutation,
) -> Result<(), String> {
    match mutation {
        MemoryMutation::UpdateRuleStatus {
            rule_id,
            status,
            delete,
        } => {
            if delete {
                store.correction_rules.retain(|r| r.id != rule_id);
            } else if let Some(rule) = store.correction_rules.iter_mut().find(|r| r.id == rule_id)
            {
                rule.status = status;
                if status == MemoryItemStatus::Active {
                    rule.confidence = rule.confidence.max(0.95);
                    rule.auto_approved = false;
                }
                rule.updated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            }
        }
        MemoryMutation::UpsertCorrectionRule {
            wrong,
            right,
            app_context_hint,
        } => {
            if wrong.trim().is_empty() || right.trim().is_empty() {
                return Err("纠错词条的错误写法和标准写法均不能为空".to_string());
            }
            personal_memory::upsert_correction_rule(
                store,
                &wrong,
                &right,
                0.98,
                "manual_add",
                app_context_hint.as_deref(),
                true,
            );
        }
        MemoryMutation::UpdateDiscoveredTermStatus {
            term_id,
            status,
            delete,
        } => {
            if delete {
                store.discovered_terms.retain(|t| t.id != term_id);
            } else if let Some(term) = store.discovered_terms.iter_mut().find(|t| t.id == term_id)
            {
                term.status = status;
                if status == MemoryItemStatus::Active {
                    term.confidence = term.confidence.max(0.95);
                }
                term.updated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            }
        }
        MemoryMutation::UpsertAppStyleProfile { mut profile } => {
            if profile.app_key.trim().is_empty() {
                return Err("应用标识不能为空".to_string());
            }
            profile.updated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            if let Some(pos) = store
                .app_profiles
                .iter()
                .position(|p| p.app_key == profile.app_key)
            {
                store.app_profiles[pos] = profile;
            } else {
                store.app_profiles.push(profile);
            }
        }
        MemoryMutation::DeleteAppStyleProfile { app_key } => {
            store.app_profiles.retain(|p| p.app_key != app_key);
        }
        MemoryMutation::UpsertProjectMemory { mut project } => {
            if project.name.trim().is_empty() {
                return Err("项目名称不能为空".to_string());
            }
            if project.id.trim().is_empty() {
                project.id = format!("proj_{}", chrono::Local::now().timestamp_millis());
            }
            project.updated_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            if let Some(pos) = store
                .project_memories
                .iter()
                .position(|p| p.id == project.id || p.name.eq_ignore_ascii_case(&project.name))
            {
                store.project_memories[pos] = project;
            } else {
                store.project_memories.push(project);
            }
        }
        MemoryMutation::DeleteProjectMemory { project_id } => {
            let removed_name = store
                .project_memories
                .iter()
                .find(|p| p.id == project_id)
                .map(|p| p.name.clone());
            store.project_memories.retain(|p| p.id != project_id);
            if removed_name.is_some() && store.active_focus_project == removed_name {
                store.active_focus_project = None;
            }
        }
        MemoryMutation::SetActiveFocusProject { project_name } => {
            store.active_focus_project = project_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
        MemoryMutation::UpdatePersonalStyleProfile { style_profile } => {
            store.style_profile = style_profile;
            store.style_profile.updated_at =
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        }
        MemoryMutation::ClearAll => {
            *store = PersonalMemoryStore::default();
        }
    }
    Ok(())
}

pub struct VaultRepositoryService {
    logs_dir: PathBuf,
    meetings_dir: PathBuf,
    vault: Mutex<vault::VaultManager>,
    personal_memory_local: Mutex<PersonalMemoryStore>,
    personal_memory_cloud: Mutex<PersonalMemoryStore>,
    auto_learn_local: AtomicBool,
    auto_learn_cloud: AtomicBool,
    today_plain_buffer: Mutex<TodayPlainBuffers>,
    history_worker_status: Mutex<HistoryWorkerStatus>,
    weather_cache: RwLock<Option<WeatherSnapshot>>,
}

impl VaultRepositoryService {
    pub fn new(logs_dir: PathBuf, meetings_dir: PathBuf) -> Self {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        Self {
            logs_dir,
            meetings_dir,
            vault: Mutex::new(vault::VaultManager::new()),
            personal_memory_local: Mutex::new(PersonalMemoryStore::default()),
            personal_memory_cloud: Mutex::new(PersonalMemoryStore::default()),
            auto_learn_local: AtomicBool::new(true),
            auto_learn_cloud: AtomicBool::new(true),
            today_plain_buffer: Mutex::new(TodayPlainBuffers {
                local: (today.clone(), Vec::new()),
                cloud: (today, Vec::new()),
            }),
            history_worker_status: Mutex::new(HistoryWorkerStatus::idle("等待空闲时段整理")),
            weather_cache: RwLock::new(None),
        }
    }

    pub fn is_auto_learn_enabled(&self, scope: RecordScope) -> bool {
        let flag = match scope {
            RecordScope::Local => &self.auto_learn_local,
            RecordScope::Cloud => &self.auto_learn_cloud,
        };
        flag.load(Ordering::SeqCst)
    }

    fn sync_auto_learn_flag(&self, scope: RecordScope, enabled: bool) {
        let flag = match scope {
            RecordScope::Local => &self.auto_learn_local,
            RecordScope::Cloud => &self.auto_learn_cloud,
        };
        flag.store(enabled, Ordering::SeqCst);
    }

    pub fn logs_dir(&self) -> &Path {
        &self.logs_dir
    }

    pub fn meetings_dir(&self) -> &Path {
        &self.meetings_dir
    }

    pub fn with_vault<R>(&self, f: impl FnOnce(&vault::VaultManager) -> R) -> Result<R, String> {
        let guard = self
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        Ok(f(&guard))
    }

    pub fn with_vault_mut<R>(
        &self,
        f: impl FnOnce(&mut vault::VaultManager) -> R,
    ) -> Result<R, String> {
        let mut guard = self
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        Ok(f(&mut guard))
    }

    fn load_decrypted_memory_pair(
        mgr: &vault::VaultManager,
        logs_dir: &Path,
    ) -> [(RecordScope, PersonalMemoryStore); 2] {
        [RecordScope::Local, RecordScope::Cloud].map(|scope| {
            let mut loaded = mgr
                .load_memory_decrypted_scoped(logs_dir, scope)
                .ok()
                .flatten()
                .and_then(|bytes| serde_json::from_slice::<PersonalMemoryStore>(&bytes).ok())
                .unwrap_or_default();
            personal_memory::normalize_loaded_memory(&mut loaded);
            (scope, loaded)
        })
    }

    fn apply_hydrated_memories(&self, pairs: [(RecordScope, PersonalMemoryStore); 2]) {
        for (scope, loaded) in pairs {
            self.sync_auto_learn_flag(scope, loaded.style_profile.auto_learn_enabled);
            let target = match scope {
                RecordScope::Local => &self.personal_memory_local,
                RecordScope::Cloud => &self.personal_memory_cloud,
            };
            if let Ok(mut guard) = target.lock() {
                *guard = loaded;
            }
        }
    }

    pub fn hydrate_memories_if_unsealed(&self) {
        if vault::is_vault_initialized(&self.logs_dir) {
            return;
        }
        let pairs = {
            let Ok(v) = self.vault.lock() else {
                return;
            };
            Self::load_decrypted_memory_pair(&v, &self.logs_dir)
        };
        self.apply_hydrated_memories(pairs);
        let _ = self.promote_expired_pending_rules(None, RecordScope::Local);
        let _ = self.promote_expired_pending_rules(None, RecordScope::Cloud);
    }

    pub fn clear_in_memory_personal_memories(&self) {
        if let Ok(mut g) = self.personal_memory_local.lock() {
            *g = PersonalMemoryStore::default();
        }
        if let Ok(mut g) = self.personal_memory_cloud.lock() {
            *g = PersonalMemoryStore::default();
        }
    }

    pub fn spawn_boot_meeting_migration(&self) {
        let startup_logs_dir = self.logs_dir.clone();
        let startup_meetings_dir = self.meetings_dir.clone();
        std::thread::spawn(move || {
            if let Ok(Some(pk)) = vault::load_public_key_if_initialized(&startup_logs_dir) {
                let _ = vault::migrate_all_plaintext_logs(&startup_logs_dir, &pk);
                let _ = meeting::migrate_plaintext_meetings_to_vault(&startup_meetings_dir, &pk);
            }
        });
    }

    pub fn record_today_entry(&self, scope: RecordScope, entry: StoredLogEntry) {
        if let Ok(mut bufs) = self.today_plain_buffer.lock() {
            let slot = match scope {
                RecordScope::Local => &mut bufs.local,
                RecordScope::Cloud => &mut bufs.cloud,
            };
            if slot.0 != entry.date {
                slot.0 = entry.date.clone();
                slot.1.clear();
            }
            slot.1.push(entry);
        }
    }

    pub fn clear_today_buffers(&self, today: &str) {
        if let Ok(mut bufs) = self.today_plain_buffer.lock() {
            bufs.local = (today.to_string(), Vec::new());
            bufs.cloud = (today.to_string(), Vec::new());
        }
    }

    pub fn snapshot_today_buffer(&self, scope: RecordScope, date: &str) -> Vec<StoredLogEntry> {
        self.today_plain_buffer
            .lock()
            .ok()
            .map(|bufs| {
                let slot = match scope {
                    RecordScope::Local => &bufs.local,
                    RecordScope::Cloud => &bufs.cloud,
                };
                if slot.0 == date {
                    slot.1.clone()
                } else {
                    Vec::new()
                }
            })
            .unwrap_or_default()
    }

    pub fn update_today_buffer_entry(
        &self,
        scope: RecordScope,
        date: &str,
        entry_id: &str,
        new_polished_text: &str,
    ) {
        if let Ok(mut bufs) = self.today_plain_buffer.lock() {
            let slot = match scope {
                RecordScope::Local => &mut bufs.local,
                RecordScope::Cloud => &mut bufs.cloud,
            };
            if slot.0 == date {
                if let Some(item) = slot.1.iter_mut().find(|e| e.id == entry_id) {
                    item.polished_text = new_polished_text.to_string();
                    item.edited = true;
                }
            }
        }
    }

    pub fn snapshot_personal_memory(&self, scope: RecordScope) -> PersonalMemoryStore {
        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        target.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn get_vault_status(&self) -> Result<VaultStatus, String> {
        self.with_vault_mut(|v| v.status(&self.logs_dir))
    }

    pub fn setup_vault_pin(&self, pin: &str, confirm_pin: &str) -> Result<VaultStatus, String> {
        let (st, pairs) = {
            let mut v = self
                .vault
                .lock()
                .map_err(|_| "vault lock poisoned".to_string())?;
            let st = v.setup_pin_with_hook(&self.logs_dir, pin, confirm_pin, |pk| {
                meeting::migrate_plaintext_meetings_to_vault(&self.meetings_dir, pk)
            })?;
            let pairs = Self::load_decrypted_memory_pair(&v, &self.logs_dir);
            (st, pairs)
        };
        self.apply_hydrated_memories(pairs);
        Ok(st)
    }

    pub fn unlock_vault(&self, pin: &str) -> Result<VaultStatus, String> {
        let (st, pairs) = {
            let mut v = self
                .vault
                .lock()
                .map_err(|_| "vault lock poisoned".to_string())?;
            let st = v.unlock(&self.logs_dir, pin)?;
            let pairs = Self::load_decrypted_memory_pair(&v, &self.logs_dir);
            (st, pairs)
        };
        self.apply_hydrated_memories(pairs);
        Ok(st)
    }

    pub fn change_vault_pin(
        &self,
        old_pin: &str,
        new_pin: &str,
        confirm_pin: &str,
    ) -> Result<VaultStatus, String> {
        self.with_vault_mut(|v| v.change_pin(&self.logs_dir, old_pin, new_pin, confirm_pin))?
    }

    pub fn lock_vault_and_clear_sensitive_runtime(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        emit_always: bool,
    ) -> Result<VaultStatus, String> {
        let (was_unlocked, status) = {
            let mut v = self
                .vault
                .lock()
                .map_err(|_| "vault lock poisoned".to_string())?;
            let was_unlocked = v.is_unlocked();
            if was_unlocked {
                v.lock();
            }
            (was_unlocked, v.status(&self.logs_dir))
        };

        if vault::is_vault_initialized(&self.logs_dir) {
            self.clear_in_memory_personal_memories();
            let clear_meeting = bus
                .write_runtime(|rt| {
                    let mut changed = false;
                    if rt.meeting.current_record.is_some() {
                        rt.meeting.current_record = None;
                        changed = true;
                    }
                    if rt.meeting.status == MeetingStatus::Completed {
                        rt.meeting.status = MeetingStatus::Idle;
                        changed = true;
                    }
                    changed
                })
                .unwrap_or(false);
            if clear_meeting {
                bus.emit_meeting_state(app);
            }
        }

        if was_unlocked || emit_always {
            let _ = app.emit("vault-locked", ());
        }
        Ok(status)
    }

    pub fn reset_vault_and_wipe(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<VaultStatus, String> {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        self.clear_today_buffers(&today);
        self.clear_in_memory_personal_memories();
        let st = {
            let mut v = self
                .vault
                .lock()
                .map_err(|_| "vault lock poisoned".to_string())?;
            v.reset_and_wipe_all(&self.logs_dir, Some(&self.meetings_dir))?
        };
        let _ = bus.write_runtime(|rt| {
            rt.meeting.current_record = None;
            if rt.meeting.status == MeetingStatus::Completed {
                rt.meeting.status = MeetingStatus::Idle;
            }
        });
        bus.emit_meeting_state(app);
        let _ = app.emit("vault-locked", ());
        Ok(st)
    }

    pub fn is_vault_unlocked_or_uninitialized(&self) -> bool {
        self.vault
            .lock()
            .map(|v| !vault::is_vault_initialized(&self.logs_dir) || v.is_unlocked())
            .unwrap_or(false)
    }

    pub fn is_vault_view_allowed(&self) -> bool {
        self.vault
            .lock()
            .map(|v| v.require_unlocked(&self.logs_dir).is_ok())
            .unwrap_or(false)
    }

    pub fn append_conversion_log(
        &self,
        app: &AppHandle,
        scope: RecordScope,
        entry: &ConversionLogEntry,
        also_observe_memory: bool,
    ) -> Option<(String, StoredLogEntry)> {
        let Ok((p, stored)) =
            vault::append_encrypted_or_plain_log_scoped(&self.logs_dir, scope, entry)
        else {
            return None;
        };
        if also_observe_memory {
            self.observe_entry(app, scope, &stored);
        }
        self.record_today_entry(scope, stored.clone());
        Some((p.to_string_lossy().to_string(), stored))
    }

    pub fn get_today_log(&self, scope: Option<RecordScope>) -> String {
        if vault::is_vault_initialized(&self.logs_dir) {
            return String::new();
        }
        let scope = scope.unwrap_or(RecordScope::Local);
        let scoped_dir = vault::scoped_logs_dir(&self.logs_dir, scope);
        let scoped_text = storage::read_today_log(&scoped_dir);
        if !scoped_text.trim().is_empty() {
            return scoped_text;
        }
        if scope == RecordScope::Local {
            return storage::read_today_log(&self.logs_dir);
        }
        String::new()
    }

    pub fn emit_history_worker_status(&self, app: &AppHandle, status: HistoryWorkerStatus) {
        if let Ok(mut guard) = self.history_worker_status.lock() {
            *guard = status.clone();
        }
        let _ = app.emit("history-worker-status", status);
    }

    pub fn get_history_worker_status(&self) -> HistoryWorkerStatus {
        self.history_worker_status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| HistoryWorkerStatus::idle("等待空闲时段整理"))
    }

    pub fn get_history_timeline(&self, scope: Option<RecordScope>) -> Result<Vec<TimelineDayNode>, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        let vault = self
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        let dates = vault.list_log_dates_scoped(&self.logs_dir, scope)?;
        let mut nodes = Vec::with_capacity(dates.len());
        for date in dates {
            let entries = vault.read_day_entries_scoped(&self.logs_dir, scope, &date)?;
            let fp = history_projects::compute_entries_fingerprint(&entries);
            let summary_opt = vault
                .load_summary_decrypted_scoped(&self.logs_dir, scope, &date)
                .ok()
                .flatten()
                .and_then(|b| serde_json::from_slice::<DailyProjectSummary>(&b).ok());
            let (summarized, keywords, overview, project_count) = match summary_opt {
                Some(s) => (
                    s.source_fingerprint == fp,
                    s.keywords,
                    s.overview,
                    s.projects.len(),
                ),
                None => (false, Vec::new(), String::new(), 0),
            };
            nodes.push(TimelineDayNode {
                date,
                entry_count: entries.len(),
                summarized,
                keywords,
                overview,
                project_count,
            });
        }
        Ok(nodes)
    }

    pub fn get_day_review_detail(
        &self,
        app: Option<&AppHandle>,
        date: String,
        scope: Option<RecordScope>,
    ) -> Result<DayReviewDetail, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        if self.is_vault_unlocked_or_uninitialized() {
            let _ = self.promote_expired_pending_rules(app, scope);
        }
        let vault = self
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        let entries = vault.read_day_entries_scoped(&self.logs_dir, scope, &date)?;
        let summary = vault
            .load_summary_decrypted_scoped(&self.logs_dir, scope, &date)
            .ok()
            .flatten()
            .and_then(|b| serde_json::from_slice::<DailyProjectSummary>(&b).ok());
        Ok(DayReviewDetail {
            date,
            summary,
            entries,
        })
    }

    pub async fn summarize_history_day_now(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        date: String,
        scope: Option<RecordScope>,
    ) -> Result<DailyProjectSummary, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        let entries = {
            let vault = self
                .vault
                .lock()
                .map_err(|_| "vault lock poisoned".to_string())?;
            vault.read_day_entries_scoped(&self.logs_dir, scope, &date)?
        };
        if entries.is_empty() {
            return Err("当天暂无可整理的转换记录".to_string());
        }

        let (endpoint, history_prompt) = bus.read_runtime(|rt| {
            let ep = match scope {
                RecordScope::Local => {
                    if !rt.llm_ready {
                        return Err(
                            "本地大模型未就绪：为严格隔离隐私，本地记录仅允许由本地模型整理，请先启动本地引擎"
                                .to_string(),
                        );
                    }
                    llm::resolve_local_endpoint(&rt.config)
                }
                RecordScope::Cloud => {
                    llm::resolve_cloud_only_endpoint(&rt.config).ok_or_else(|| {
                        "云端引擎尚未就绪或未完成首次隐私授权确认，无法整理云端历史记录".to_string()
                    })?
                }
            };
            Ok((ep, rt.config.system_prompts.history_projects.clone()))
        })??;

        let summary =
            history_projects::summarize_day_entries(&endpoint, &history_prompt, &date, &entries, None)
                .await?;
        let json_bytes =
            serde_json::to_vec(&summary).map_err(|e| format!("序列化总结失败: {e}"))?;
        vault::save_summary_encrypted_or_plain_scoped(&self.logs_dir, scope, &date, &json_bytes)?;
        self.ingest_summary(app, scope, Some(&summary), &entries);
        let _ = app.emit("history-projects-updated", &date);
        self.emit_history_worker_status(app, HistoryWorkerStatus::idle("历史项目已同步整理"));
        Ok(summary)
    }

    pub fn export_day_log_markdown(
        &self,
        date: String,
        scope: Option<RecordScope>,
    ) -> Result<String, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        let vault = self
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        let entries = vault.read_day_entries_scoped(&self.logs_dir, scope, &date)?;
        Ok(vault::format_day_markdown(&date, &entries))
    }

    fn ensure_memory_unlocked_if_vault(&self) -> Result<(), String> {
        let vault = self
            .vault
            .lock()
            .map_err(|_| "vault lock poisoned".to_string())?;
        vault.require_unlocked(&self.logs_dir)
    }

    fn persist_personal_memory_scope(
        &self,
        app: Option<&AppHandle>,
        scope: RecordScope,
        store: &PersonalMemoryStore,
    ) -> Result<(), String> {
        let bytes =
            serde_json::to_vec(store).map_err(|e| format!("序列化个人记忆失败: {e}"))?;
        vault::save_memory_encrypted_or_plain_scoped(&self.logs_dir, scope, &bytes)?;
        if let Some(app_handle) = app {
            let _ = app_handle.emit("personal-memory-updated", scope);
        }
        Ok(())
    }

    pub fn promote_expired_pending_rules(
        &self,
        app: Option<&AppHandle>,
        scope: RecordScope,
    ) -> usize {
        if !self.is_vault_unlocked_or_uninitialized() {
            return 0;
        }
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        let (promoted, snapshot) = {
            let Ok(mut guard) = target.lock() else {
                return 0;
            };
            let count = personal_memory::auto_promote_expired_pending_rules(&mut guard, &today);
            if count == 0 {
                return 0;
            }
            (count, guard.clone())
        };
        let _ = self.persist_personal_memory_scope(app, scope, &snapshot);
        promoted
    }

    pub fn ingest_external_edit_candidates(
        &self,
        app: &AppHandle,
        scope: RecordScope,
        candidates: &[ExternalCorrectionCandidate],
        app_context: Option<&str>,
        captured_date: &str,
    ) -> usize {
        if !self.is_vault_unlocked_or_uninitialized() || candidates.is_empty() {
            return 0;
        }
        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        let (recorded_count, snapshot) = {
            let Ok(mut guard) = target.lock() else {
                return 0;
            };
            let added = personal_memory::record_external_edit_candidates(
                &mut guard,
                candidates,
                app_context,
                captured_date,
            );
            if added.is_empty() {
                return 0;
            }
            (added.len(), guard.clone())
        };
        let _ = self.persist_personal_memory_scope(Some(app), scope, &snapshot);
        recorded_count
    }

    pub fn observe_entry(&self, app: &AppHandle, scope: RecordScope, entry: &StoredLogEntry) {
        if !self.is_vault_unlocked_or_uninitialized() {
            return;
        }
        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        let updated_snapshot = {
            let Ok(mut guard) = target.lock() else {
                return;
            };
            if !personal_memory::observe_dictation_entry(&mut guard, entry) {
                return;
            }
            guard.clone()
        };
        let _ = self.persist_personal_memory_scope(Some(app), scope, &updated_snapshot);
    }

    pub fn ingest_summary(
        &self,
        app: &AppHandle,
        scope: RecordScope,
        summary: Option<&DailyProjectSummary>,
        entries: &[StoredLogEntry],
    ) {
        if !self.is_vault_unlocked_or_uninitialized() {
            return;
        }
        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        let updated_snapshot = {
            let Ok(mut guard) = target.lock() else {
                return;
            };
            personal_memory::ingest_daily_summary(&mut guard, summary, entries);
            guard.clone()
        };
        let _ = self.persist_personal_memory_scope(Some(app), scope, &updated_snapshot);
    }

    pub fn edit_history_entry_and_learn(
        &self,
        app: &AppHandle,
        date: String,
        entry_id: String,
        new_polished_text: String,
        scope: Option<RecordScope>,
    ) -> Result<EditHistoryEntryResult, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        let cleaned = new_polished_text.trim();
        if cleaned.is_empty() {
            return Err("修改后的内容不能为空".to_string());
        }

        let (before_entry, updated_entry) = {
            let vault = self
                .vault
                .lock()
                .map_err(|_| "vault lock poisoned".to_string())?;
            vault.update_day_entry_scoped(&self.logs_dir, scope, &date, &entry_id, cleaned)?
        };
        self.update_today_buffer_entry(scope, &date, &entry_id, cleaned);

        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        let (learned, mem_snapshot) = {
            let mut guard = target
                .lock()
                .map_err(|_| "personal memory lock poisoned".to_string())?;
            let summary = personal_memory::learn_from_manual_edit(&mut guard, &before_entry, cleaned);
            (summary, guard.clone())
        };
        self.persist_personal_memory_scope(Some(app), scope, &mem_snapshot)?;

        Ok(EditHistoryEntryResult {
            entry: updated_entry,
            learned,
            memory: mem_snapshot,
        })
    }

    pub fn get_personal_memory(
        &self,
        app: Option<&AppHandle>,
        scope: Option<RecordScope>,
    ) -> Result<PersonalMemoryStore, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        self.ensure_memory_unlocked_if_vault()?;
        let _ = self.promote_expired_pending_rules(app, scope);
        Ok(self.snapshot_personal_memory(scope))
    }

    pub fn analyze_history_for_memory(
        &self,
        app: &AppHandle,
        scope: Option<RecordScope>,
    ) -> Result<PersonalMemoryStore, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        let days = {
            let vault = self
                .vault
                .lock()
                .map_err(|_| "vault lock poisoned".to_string())?;
            let dates = vault.list_log_dates_scoped(&self.logs_dir, scope)?;
            let mut list = Vec::with_capacity(dates.len());
            for date in dates.into_iter().rev() {
                let entries = vault.read_day_entries_scoped(&self.logs_dir, scope, &date)?;
                let summary = vault
                    .load_summary_decrypted_scoped(&self.logs_dir, scope, &date)
                    .ok()
                    .flatten()
                    .and_then(|b| serde_json::from_slice::<DailyProjectSummary>(&b).ok());
                list.push((date, entries, summary));
            }
            list
        };

        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        let snapshot = {
            let mut guard = target
                .lock()
                .map_err(|_| "personal memory lock poisoned".to_string())?;
            personal_memory::rebuild_from_history(&mut guard, &days);
            guard.clone()
        };
        self.persist_personal_memory_scope(Some(app), scope, &snapshot)?;
        Ok(snapshot)
    }

    pub fn mutate_personal_memory(
        &self,
        app: &AppHandle,
        scope: Option<RecordScope>,
        mutation: MemoryMutation,
    ) -> Result<PersonalMemoryStore, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        self.ensure_memory_unlocked_if_vault()?;
        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        let snapshot = {
            let mut guard = target
                .lock()
                .map_err(|_| "personal memory lock poisoned".to_string())?;
            apply_memory_mutation(&mut guard, mutation)?;
            guard.clone()
        };
        self.sync_auto_learn_flag(scope, snapshot.style_profile.auto_learn_enabled);
        self.persist_personal_memory_scope(Some(app), scope, &snapshot)?;
        Ok(snapshot)
    }

    pub fn clear_cloud_api_key(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<AppSnapshot, String> {
        secrets::clear_stored_cloud_api_key();
        let snapshot = bus.write_runtime(|guard| {
            guard.config.cloud_api.api_key.clear();
            if guard.config.engine_source == EngineSource::Cloud {
                guard.llm_ready = false;
            }
            storage::save_config(bus.data_dir(), &guard.config)?;
            Ok::<AppSnapshot, String>(guard.snapshot())
        })??;
        let _ = app.emit("state-changed", &snapshot);
        Ok(snapshot)
    }

    pub fn set_mode(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        mode: InputMode,
    ) -> Result<AppSnapshot, String> {
        let snapshot = bus.write_runtime(|guard| {
            guard.config.mode = mode;
            storage::save_config(bus.data_dir(), &guard.config)?;
            Ok::<AppSnapshot, String>(guard.snapshot())
        })??;
        let _ = app.emit("state-changed", &snapshot);
        Ok(snapshot)
    }

    pub fn apply_config_update(
        &self,
        bus: &AppEventBus,
        mut config: AppConfig,
    ) -> Result<ConfigUpdatePlan, String> {
        if config.cloud_api.api_key.trim() == secrets::MASKED_KEY_SENTINEL {
            if let Ok(saved) = bus.read_runtime(|rt| rt.config.cloud_api.api_key.clone()) {
                config.cloud_api.api_key = saved;
            }
        }
        storage::save_config(bus.data_dir(), &config)?;
        bus.sync_hotkey_config(&config);
        bus.write_runtime(|guard| {
            let need_reload_asr = guard.config.asr_language != config.asr_language
                || guard.config.asr_model_dir != config.asr_model_dir
                || guard.config.asr_engine_mode != config.asr_engine_mode
                || guard.config.asr_omni_base_url.trim() != config.asr_omni_base_url.trim()
                || guard.config.asr_omni_model.trim() != config.asr_omni_model.trim();
            let hotwords_changed = guard.config.hotwords != config.hotwords;
            let weather_changed = guard.config.weather_enabled != config.weather_enabled
                || guard.config.weather_city != config.weather_city;
            let startup_sync_changed = guard.config.auto_start_on_login
                != config.auto_start_on_login
                || guard.config.hotkey_wake_daemon_enabled != config.hotkey_wake_daemon_enabled;
            let asr_mode_changed = guard.config.asr_engine_mode != config.asr_engine_mode;
            let engine_source_changed = guard.config.engine_source != config.engine_source;
            let new_asr_mode = config.asr_engine_mode;
            let asr_dir = config.asr_model_dir.clone();
            let asr_lang = config.asr_language.clone();
            let next_source = config.engine_source;
            let has_cloud_key = !config.cloud_api.api_key.trim().is_empty();
            guard.config = config;
            if need_reload_asr {
                guard.asr_loaded = false;
            }
            match next_source {
                EngineSource::PureCode => {
                    guard.llm_ready = true;
                    guard.llm_server_running = false;
                }
                EngineSource::Cloud => {
                    guard.llm_ready = has_cloud_key;
                }
                EngineSource::Local => {
                    if engine_source_changed {
                        guard.llm_ready = false;
                    }
                }
            }
            ConfigUpdatePlan {
                snapshot: guard.snapshot(),
                need_reload_asr,
                hotwords_changed,
                asr_dir,
                asr_lang,
                weather_changed,
                startup_sync_changed,
                asr_mode_changed,
                engine_source_changed,
                new_asr_mode,
                cfg_snapshot: guard.config.clone(),
            }
        })
    }

    pub fn finalize_config_side_effects(
        app: &AppHandle,
        plan: ConfigUpdatePlan,
    ) -> AppSnapshot {
        let st = app.state::<super::AppState>();
        if plan.engine_source_changed {
            st.dictation.clear_transient_context();
            if plan.cfg_snapshot.engine_source == EngineSource::PureCode {
                st.engines.stop_llm_sidecar();
                let _ = st.bus.write_runtime(|rt| {
                    rt.llm_server_running = false;
                    rt.llm_ready = true;
                });
            }
        }
        if plan.startup_sync_changed {
            let auto_start = plan.cfg_snapshot.auto_start_on_login;
            let wake_daemon = plan.cfg_snapshot.hotkey_wake_daemon_enabled;
            std::thread::spawn(move || {
                platform::sync_startup_and_wake_daemon(auto_start, wake_daemon);
            });
        }
        if plan.need_reload_asr {
            st.engines.invalidate_asr();
            let reload_app = app.clone();
            let asr_dir = plan.asr_dir;
            let asr_lang = plan.asr_lang;
            let new_asr_mode = plan.new_asr_mode;
            let hw_for_reload = plan.cfg_snapshot.hotwords.clone();
            let omni_url_for_reload = plan.cfg_snapshot.asr_omni_base_url.clone();
            let omni_model_for_reload = plan.cfg_snapshot.asr_omni_model.clone();
            std::thread::spawn(move || {
                let st_r = reload_app.state::<super::AppState>();
                let _ = st_r.engines.ensure_asr_loaded_with_omni(
                    &reload_app,
                    &st_r.bus,
                    &asr_dir,
                    &asr_lang,
                    new_asr_mode,
                    &hw_for_reload,
                    &omni_url_for_reload,
                    &omni_model_for_reload,
                );
            });
        } else if plan.hotwords_changed {
            st.engines
                .update_loaded_asr_keyterms(&plan.cfg_snapshot.hotwords);
        }
        if plan.asr_mode_changed {
            st.engines.handle_asr_mode_switch(
                app.clone(),
                &st.bus,
                plan.new_asr_mode,
                plan.cfg_snapshot,
            );
        }
        if plan.weather_changed {
            let w_app = app.clone();
            tauri::async_runtime::spawn(async move {
                let st_w = w_app.state::<super::AppState>();
                let _ = st_w.repo.refresh_weather_into_state(&w_app, &st_w.bus).await;
            });
        }
        apply_tray_language(app, platform::resolve_ui_language(&plan.snapshot.config.ui_language));
        let _ = app.emit("state-changed", &plan.snapshot);
        plan.snapshot
    }

    pub fn import_glossary_text(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        content: String,
        target: GlossaryImportTarget,
        replace_existing: Option<bool>,
    ) -> Result<GlossaryImportResult, String> {
        let parsed = storage::parse_glossary_content(&content, target);
        let replace = replace_existing.unwrap_or(false);

        let mut added_hotwords = 0usize;
        let mut skipped_hotwords = 0usize;
        let mut added_snippets = 0usize;
        let mut updated_snippets = 0usize;

        let snapshot = bus.write_runtime(|guard| {
            if replace {
                match target {
                    GlossaryImportTarget::Hotwords => guard.config.hotwords.clear(),
                    GlossaryImportTarget::Snippets => guard.config.snippets.clear(),
                    GlossaryImportTarget::Auto => {
                        if !parsed.hotwords.is_empty() {
                            guard.config.hotwords.clear();
                        }
                        if !parsed.snippets.is_empty() {
                            guard.config.snippets.clear();
                        }
                    }
                }
            }

            for word in parsed.hotwords {
                if guard.config.hotwords.iter().any(|existing| existing == &word) {
                    skipped_hotwords += 1;
                } else {
                    guard.config.hotwords.push(word);
                    added_hotwords += 1;
                }
            }

            for incoming in parsed.snippets {
                if let Some(existing) = guard
                    .config
                    .snippets
                    .iter_mut()
                    .find(|s| s.trigger.trim() == incoming.trigger.trim())
                {
                    existing.content = incoming.content;
                    existing.enabled = incoming.enabled;
                    updated_snippets += 1;
                } else {
                    guard.config.snippets.push(incoming);
                    added_snippets += 1;
                }
            }

            storage::save_config(bus.data_dir(), &guard.config)?;
            Ok::<AppSnapshot, String>(guard.snapshot())
        })??;

        let _ = app.emit("state-changed", &snapshot);

        Ok(GlossaryImportResult {
            added_hotwords,
            skipped_hotwords,
            added_snippets,
            updated_snippets,
            ignored_lines: parsed.ignored_lines,
        })
    }

    pub fn export_glossary_markdown(&self, bus: &AppEventBus) -> Result<String, String> {
        bus.read_runtime(|guard| {
            storage::export_glossary_markdown(&guard.config.hotwords, &guard.config.snippets)
        })
    }

    pub fn weather_snapshot(&self) -> Option<WeatherSnapshot> {
        self.weather_cache.read().ok().and_then(|g| g.clone())
    }

    pub async fn refresh_weather_into_state(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Option<String> {
        let Ok((enabled, city)) =
            bus.read_runtime(|rt| (rt.config.weather_enabled, rt.config.weather_city.clone()))
        else {
            return None;
        };

        if !enabled {
            if let Ok(mut cache) = self.weather_cache.write() {
                *cache = None;
            }
            let _ = bus.write_runtime(|rt| {
                rt.weather_preview = None;
            });
            bus.emit_snapshot(app);
            return None;
        }

        let preview = match extensions::fetch_weather_once(&city).await {
            Ok(snap) => {
                let preview_str = format!("{} ({})", snap.summary, snap.updated_at_text);
                if let Ok(mut cache) = self.weather_cache.write() {
                    *cache = Some(snap);
                }
                let _ = bus.write_runtime(|rt| {
                    rt.weather_preview = Some(preview_str.clone());
                });
                Some(preview_str)
            }
            Err(_) => {
                let existing_preview = self
                    .weather_cache
                    .read()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| format!("{} ({})", s.summary, s.updated_at_text)));
                let fallback =
                    existing_preview.unwrap_or_else(|| "离线/暂未获取到天气".to_string());
                let _ = bus.write_runtime(|rt| {
                    rt.weather_preview = Some(fallback.clone());
                });
                Some(fallback)
            }
        };

        bus.emit_snapshot(app);
        preview
    }

    pub fn spawn_weather_worker(app: AppHandle) {
        tauri::async_runtime::spawn(async move {
            loop {
                let st = app.state::<super::AppState>();
                let enabled = st
                    .bus
                    .read_runtime(|rt| rt.config.weather_enabled)
                    .unwrap_or(false);
                if enabled {
                    let _ = st.repo.refresh_weather_into_state(&app, &st.bus).await;
                }
                tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_mutation_handles_all_variants_uniformly() {
        let mut store = PersonalMemoryStore::default();

        apply_memory_mutation(
            &mut store,
            MemoryMutation::UpsertCorrectionRule {
                wrong: "shion type".to_string(),
                right: "ShionType".to_string(),
                app_context_hint: Some("WeChat".to_string()),
            },
        )
        .unwrap();
        assert_eq!(store.correction_rules.len(), 1);
        let rule_id = store.correction_rules[0].id.clone();

        apply_memory_mutation(
            &mut store,
            MemoryMutation::UpdateRuleStatus {
                rule_id: rule_id.clone(),
                status: MemoryItemStatus::Dismissed,
                delete: false,
            },
        )
        .unwrap();
        assert_eq!(store.correction_rules[0].status, MemoryItemStatus::Dismissed);

        apply_memory_mutation(
            &mut store,
            MemoryMutation::UpdateRuleStatus {
                rule_id,
                status: MemoryItemStatus::Active,
                delete: true,
            },
        )
        .unwrap();
        assert!(store.correction_rules.is_empty());

        apply_memory_mutation(
            &mut store,
            MemoryMutation::UpsertProjectMemory {
                project: ProjectMemory {
                    id: String::new(),
                    name: "ShionType".to_string(),
                    aliases: vec![],
                    glossary: vec!["Tauri".to_string()],
                    recent_context: String::new(),
                    active_dates: vec![],
                    enabled: true,
                    updated_at: String::new(),
                },
            },
        )
        .unwrap();
        let pid = store.project_memories[0].id.clone();
        apply_memory_mutation(
            &mut store,
            MemoryMutation::SetActiveFocusProject {
                project_name: Some("ShionType".to_string()),
            },
        )
        .unwrap();
        assert_eq!(store.active_focus_project.as_deref(), Some("ShionType"));

        apply_memory_mutation(
            &mut store,
            MemoryMutation::DeleteProjectMemory { project_id: pid },
        )
        .unwrap();
        assert!(store.project_memories.is_empty());
        assert_eq!(store.active_focus_project, None);

        apply_memory_mutation(&mut store, MemoryMutation::ClearAll).unwrap();
        assert!(store.app_profiles.is_empty());
    }
}
