pub use crate::domain::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub phase: AppPhase,
    pub active_trigger_mode: Option<TriggerMode>,
    pub config: AppConfig,
    pub partial_text: String,
    pub polished_text: String,
    pub last_duration_ms: Option<u64>,
    pub last_error: Option<String>,
    pub active_session_id: Option<String>,
    pub segments: Vec<DraftSegment>,
    pub llm_server_running: bool,
    pub llm_ready: bool,
    pub asr_loaded: bool,
    pub whisper_server_running: bool,
    pub whisper_ready: bool,
    pub today_log_path: String,
    pub context_preview: String,
    pub weather_preview: Option<String>,
    pub setup_required: bool,
    pub meeting: MeetingLiveState,
    pub cloud_api_key_encrypted: bool,
    pub cloud_api_key_masked: String,
}

pub struct RuntimeState {
    pub phase: AppPhase,
    pub active_trigger_mode: Option<TriggerMode>,
    pub config: AppConfig,
    pub partial_text: String,
    pub polished_text: String,
    pub last_duration_ms: Option<u64>,
    pub last_error: Option<String>,
    pub active_session_id: Option<String>,
    pub segments: Vec<DraftSegment>,
    pub llm_server_running: bool,
    pub llm_ready: bool,
    pub asr_loaded: bool,
    pub whisper_server_running: bool,
    pub whisper_ready: bool,
    pub today_log_path: String,
    pub context_preview: String,
    pub weather_preview: Option<String>,
    pub setup_required: bool,
    pub meeting: MeetingLiveState,
}

impl RuntimeState {
    pub fn new(config: AppConfig, today_log_path: String, setup_required: bool) -> Self {
        Self {
            phase: AppPhase::Idle,
            active_trigger_mode: None,
            config,
            partial_text: String::new(),
            polished_text: String::new(),
            last_duration_ms: None,
            last_error: None,
            active_session_id: None,
            segments: Vec::new(),
            llm_server_running: false,
            llm_ready: false,
            asr_loaded: false,
            whisper_server_running: false,
            whisper_ready: false,
            today_log_path,
            context_preview: String::new(),
            weather_preview: None,
            setup_required,
            meeting: MeetingLiveState::default(),
        }
    }

    pub fn snapshot(&self) -> AppSnapshot {
        let mut masked_cfg = self.config.clone();
        let raw_key = masked_cfg.cloud_api.api_key.trim().to_string();
        let has_cloud_key = !raw_key.is_empty();
        let masked_preview = crate::secrets::mask_api_key_for_display(&raw_key);
        if has_cloud_key {
            masked_cfg.cloud_api.api_key = crate::secrets::MASKED_KEY_SENTINEL.to_string();
        }
        AppSnapshot {
            phase: self.phase,
            active_trigger_mode: self.active_trigger_mode,
            config: masked_cfg,
            partial_text: self.partial_text.clone(),
            polished_text: self.polished_text.clone(),
            last_duration_ms: self.last_duration_ms,
            last_error: self.last_error.clone(),
            active_session_id: self.active_session_id.clone(),
            segments: self.segments.clone(),
            llm_server_running: self.llm_server_running,
            llm_ready: self.llm_ready,
            asr_loaded: self.asr_loaded,
            whisper_server_running: self.whisper_server_running,
            whisper_ready: self.whisper_ready,
            today_log_path: self.today_log_path.clone(),
            context_preview: self.context_preview.clone(),
            weather_preview: self.weather_preview.clone(),
            setup_required: self.setup_required,
            meeting: self.meeting.clone(),
            cloud_api_key_encrypted: has_cloud_key,
            cloud_api_key_masked: masked_preview,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TodayPlainBuffers {
    pub local: (String, Vec<crate::vault::StoredLogEntry>),
    pub cloud: (String, Vec<crate::vault::StoredLogEntry>),
}

pub struct AppState {
    pub runtime: Mutex<RuntimeState>,
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub meetings_dir: PathBuf,
    pub recorder: Mutex<Option<crate::audio::AudioRecorder>>,
    pub meeting_recorder: Mutex<Option<crate::meeting::MeetingRecorderHandle>>,
    pub meeting_processing: Arc<AtomicBool>,
    pub llm_server: Mutex<Option<crate::llm_server::LlamaServerHandle>>,
    pub whisper_server: Mutex<Option<crate::whisper_server::WhisperServerHandle>>,
    pub asr_engine: Mutex<Option<Arc<crate::asr::StreamingAsrEngine>>>,
    pub asr_load_lock: Mutex<()>,
    pub asr_worker: Mutex<Option<std::thread::JoinHandle<WorkerFinish>>>,
    pub recent_context: Mutex<(String, Option<Instant>, isize)>,
    pub hotkey_capture_mode: Arc<AtomicBool>,
    pub hotkey_config: Arc<RwLock<HotkeyRuntimeConfig>>,
    pub toggle_session_active: Arc<AtomicBool>,
    pub cancel_listening: Arc<AtomicBool>,
    pub weather_cache: Arc<RwLock<Option<WeatherSnapshot>>>,
    pub setup_cancel: Arc<AtomicBool>,
    pub setup_running: Arc<AtomicBool>,
    pub whisper_download_cancel: Arc<AtomicBool>,
    pub whisper_download_running: Arc<AtomicBool>,
    pub qwen3_asr_download_cancel: Arc<AtomicBool>,
    pub qwen3_asr_download_running: Arc<AtomicBool>,
    pub vault: Mutex<crate::vault::VaultManager>,
    pub personal_memory_local: Mutex<crate::personal_memory::PersonalMemoryStore>,
    pub personal_memory_cloud: Mutex<crate::personal_memory::PersonalMemoryStore>,
    pub today_plain_buffer: Mutex<TodayPlainBuffers>,
    pub last_user_activity_epoch_ms: Arc<AtomicU64>,
    pub idle_cancel_notify: Arc<tokio::sync::Notify>,
    pub history_worker_status: Mutex<crate::history_projects::HistoryWorkerStatus>,
    pub ui_ready: Arc<AtomicBool>,
    pub overlay_seq: Arc<AtomicU64>,
}

impl AppState {
    pub fn new(
        config: AppConfig,
        data_dir: PathBuf,
        logs_dir: PathBuf,
        meetings_dir: PathBuf,
        today_log_path: String,
        setup_required: bool,
    ) -> Self {
        let hk_cfg = config.to_hotkey_runtime_config();
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        Self {
            runtime: Mutex::new(RuntimeState::new(config, today_log_path, setup_required)),
            data_dir,
            logs_dir,
            meetings_dir,
            recorder: Mutex::new(None),
            meeting_recorder: Mutex::new(None),
            meeting_processing: Arc::new(AtomicBool::new(false)),
            llm_server: Mutex::new(None),
            whisper_server: Mutex::new(None),
            asr_engine: Mutex::new(None),
            asr_load_lock: Mutex::new(()),
            asr_worker: Mutex::new(None),
            recent_context: Mutex::new((String::new(), None, 0)),
            hotkey_capture_mode: Arc::new(AtomicBool::new(false)),
            hotkey_config: Arc::new(RwLock::new(hk_cfg)),
            toggle_session_active: Arc::new(AtomicBool::new(false)),
            cancel_listening: Arc::new(AtomicBool::new(false)),
            weather_cache: Arc::new(RwLock::new(None)),
            setup_cancel: Arc::new(AtomicBool::new(false)),
            setup_running: Arc::new(AtomicBool::new(false)),
            whisper_download_cancel: Arc::new(AtomicBool::new(false)),
            whisper_download_running: Arc::new(AtomicBool::new(false)),
            qwen3_asr_download_cancel: Arc::new(AtomicBool::new(false)),
            qwen3_asr_download_running: Arc::new(AtomicBool::new(false)),
            vault: Mutex::new(crate::vault::VaultManager::new()),
            personal_memory_local: Mutex::new(crate::personal_memory::PersonalMemoryStore::default()),
            personal_memory_cloud: Mutex::new(crate::personal_memory::PersonalMemoryStore::default()),
            today_plain_buffer: Mutex::new(TodayPlainBuffers {
                local: (today.clone(), Vec::new()),
                cloud: (today, Vec::new()),
            }),
            last_user_activity_epoch_ms: Arc::new(AtomicU64::new(epoch_ms_now())),
            idle_cancel_notify: Arc::new(tokio::sync::Notify::new()),
            history_worker_status: Mutex::new(crate::history_projects::HistoryWorkerStatus::idle(
                "等待空闲时段整理",
            )),
            ui_ready: Arc::new(AtomicBool::new(false)),
            overlay_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn mark_user_activity(&self) {
        self.last_user_activity_epoch_ms
            .store(epoch_ms_now(), std::sync::atomic::Ordering::SeqCst);
        self.idle_cancel_notify.notify_waiters();
    }

    pub fn record_today_entry(&self, scope: RecordScope, entry: crate::vault::StoredLogEntry) {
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

    pub fn snapshot_today_buffer(
        &self,
        scope: RecordScope,
        date: &str,
    ) -> Vec<crate::vault::StoredLogEntry> {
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

    pub fn hydrate_personal_memories_locked(&self, vault: &crate::vault::VaultManager) {
        for scope in [RecordScope::Local, RecordScope::Cloud] {
            let mut loaded = vault
                .load_memory_decrypted_scoped(&self.logs_dir, scope)
                .ok()
                .flatten()
                .and_then(|bytes| {
                    serde_json::from_slice::<crate::personal_memory::PersonalMemoryStore>(&bytes).ok()
                })
                .unwrap_or_default();
            crate::personal_memory::normalize_loaded_memory(&mut loaded);
            let target = match scope {
                RecordScope::Local => &self.personal_memory_local,
                RecordScope::Cloud => &self.personal_memory_cloud,
            };
            if let Ok(mut guard) = target.lock() {
                *guard = loaded;
            }
        }
    }

    pub fn clear_in_memory_personal_memories(&self) {
        if let Ok(mut g) = self.personal_memory_local.lock() {
            *g = crate::personal_memory::PersonalMemoryStore::default();
        }
        if let Ok(mut g) = self.personal_memory_cloud.lock() {
            *g = crate::personal_memory::PersonalMemoryStore::default();
        }
    }

    pub fn snapshot_personal_memory(
        &self,
        scope: RecordScope,
    ) -> crate::personal_memory::PersonalMemoryStore {
        let target = match scope {
            RecordScope::Local => &self.personal_memory_local,
            RecordScope::Cloud => &self.personal_memory_cloud,
        };
        target
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}
