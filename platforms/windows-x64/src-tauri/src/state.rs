use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AsrEngineMode {
    #[default]
    SenseVoice,
    WhisperTurbo,
    #[serde(rename = "qwen3_asr_06b")]
    Qwen3Asr06B,
    #[serde(rename = "qwen3_asr_17b")]
    Qwen3Asr17B,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum EngineSource {
    #[default]
    Local,
    Cloud,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecordScope {
    #[default]
    Local,
    Cloud,
}

impl RecordScope {
    pub fn from_engine_source(src: EngineSource) -> Self {
        match src {
            EngineSource::Local => Self::Local,
            EngineSource::Cloud => Self::Cloud,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CloudApiFormat {
    #[default]
    Auto,
    Openai,
    Anthropic,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CloudApiConfig {
    pub provider_name: String,
    pub api_format: CloudApiFormat,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub fallback_to_local: bool,
}

impl Default for CloudApiConfig {
    fn default() -> Self {
        Self {
            provider_name: "DeepSeek".to_string(),
            api_format: CloudApiFormat::Auto,
            base_url: "https://api.deepseek.com".to_string(),
            model: "deepseek-chat".to_string(),
            api_key: String::new(),
            fallback_to_local: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct SystemPromptConfig {
    pub quick_clean: String,
    pub longform: String,
    pub meeting_minutes: String,
    pub history_projects: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OverlayStyle {
    #[default]
    Shion,
    Minimal,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    Quick,
    Review,
}

impl Default for InputMode {
    fn default() -> Self {
        Self::Quick
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppPhase {
    Idle,
    Listening,
    Polishing,
    Reviewing,
}

impl Default for AppPhase {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PolishTemplate {
    Auto,
    QuickClean,
    DetailedProofread,
    MeetingMinutes,
    FormalReport,
}

impl Default for PolishTemplate {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PunctuationStyle {
    Smart,
    CasualNoPeriod,
    CleanOnly,
    RawNoPunct,
}

impl Default for PunctuationStyle {
    fn default() -> Self {
        Self::Smart
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TriggerMode {
    Hold,
    Toggle,
    Review,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum LlmTier {
    #[serde(rename = "2b")]
    Low2B,
    #[serde(rename = "4b")]
    Standard4B,
    #[serde(rename = "9b")]
    High9B,
}

impl Default for LlmTier {
    fn default() -> Self {
        Self::Standard4B
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LlmBackend {
    Cuda,
    Metal,
    #[serde(rename = "qnn_npu")]
    QnnNpu,
    #[serde(rename = "opencl")]
    OpenCl,
    Vulkan,
    Cpu,
}

impl Default for LlmBackend {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Metal
        }
        #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
        {
            Self::Cpu
        }
        #[cfg(not(any(
            target_os = "macos",
            all(target_os = "windows", target_arch = "aarch64")
        )))]
        {
            Self::Cuda
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DownloadMirror {
    CnMirror,
    GithubOfficial,
    Custom,
    LocalOffline,
}

impl Default for DownloadMirror {
    fn default() -> Self {
        Self::CnMirror
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub modifiers: Vec<String>,
    pub key: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceSnippet {
    pub trigger: String,
    pub content: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WeatherSnapshot {
    pub city: String,
    pub summary: String,
    pub updated_at_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyRuntimeConfig {
    pub global_enabled: bool,
    pub hold_enabled: bool,
    pub hold_binding: Option<HotkeyBinding>,
    pub toggle_enabled: bool,
    pub toggle_binding: Option<HotkeyBinding>,
    pub review_binding: Option<HotkeyBinding>,
    pub meeting_enabled: bool,
    pub meeting_offline_binding: Option<HotkeyBinding>,
    pub meeting_online_binding: Option<HotkeyBinding>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MeetingMode {
    OfflineMic,
    OnlineDual,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MeetingStatus {
    Idle,
    Recording,
    DownloadingModels,
    Diarizing,
    Transcribing,
    Summarizing,
    Completed,
    Error,
}

impl Default for MeetingStatus {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MeetingUtterance {
    pub id: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub speaker_id: String,
    pub speaker_label: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MeetingRecord {
    pub id: String,
    pub title: String,
    pub mode: MeetingMode,
    pub created_at: String,
    pub duration_sec: u64,
    pub speaker_count: usize,
    pub utterances: Vec<MeetingUtterance>,
    pub summary_markdown: String,
    pub markdown_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MeetingLiveState {
    pub status: MeetingStatus,
    pub mode: Option<MeetingMode>,
    pub session_id: Option<String>,
    pub elapsed_sec: u64,
    pub progress_percent: f64,
    pub progress_detail: String,
    pub live_preview: String,
    pub current_record: Option<MeetingRecord>,
    pub error_message: Option<String>,
}

fn default_quick_hotkey() -> Option<HotkeyBinding> {
    Some(HotkeyBinding {
        modifiers: Vec::new(),
        key: "RightAlt".to_string(),
    })
}

fn default_toggle_hotkey() -> Option<HotkeyBinding> {
    Some(HotkeyBinding {
        modifiers: vec!["Ctrl".to_string(), "Shift".to_string()],
        key: "Space".to_string(),
    })
}

fn default_review_hotkey() -> Option<HotkeyBinding> {
    Some(HotkeyBinding {
        modifiers: vec!["Alt".to_string(), "Shift".to_string()],
        key: "Space".to_string(),
    })
}

fn default_meeting_offline_hotkey() -> Option<HotkeyBinding> {
    Some(HotkeyBinding {
        modifiers: vec!["Alt".to_string()],
        key: "Digit1".to_string(),
    })
}

fn default_meeting_online_hotkey() -> Option<HotkeyBinding> {
    Some(HotkeyBinding {
        modifiers: vec!["Alt".to_string()],
        key: "Digit2".to_string(),
    })
}

fn default_use_unicode_typing() -> bool {
    true
}

fn default_llm_binary_path() -> String {
    #[cfg(target_os = "windows")]
    {
        "models/bin/llama-server/llama-server.exe".to_string()
    }
    #[cfg(not(target_os = "windows"))]
    {
        "models/bin/llama-server/llama-server".to_string()
    }
}

fn default_llm_model_path() -> String {
    "models/llm/Qwen3.5-4B-Q4_K_M.gguf".to_string()
}

fn default_auto_start_llm() -> bool {
    true
}

fn default_asr_language() -> String {
    "auto".to_string()
}

fn default_ui_language() -> String {
    "auto".to_string()
}

fn default_whisper_server_url() -> String {
    "http://127.0.0.1:18082".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppConfig {
    pub mode: InputMode,
    #[serde(default)]
    pub polish_template: PolishTemplate,
    pub llm_base_url: String,
    pub llm_model: String,
    #[serde(default = "default_llm_binary_path")]
    pub llm_binary_path: String,
    #[serde(default = "default_llm_model_path")]
    pub llm_model_path: String,
    #[serde(default = "default_auto_start_llm")]
    pub auto_start_llm: bool,
    pub asr_model_dir: String,
    #[serde(default = "default_asr_language")]
    pub asr_language: String,
    pub paste_restore_delay_ms: u64,
    #[serde(default = "default_true")]
    pub hotkeys_enabled: bool,
    #[serde(default = "default_true")]
    pub toggle_hotkey_enabled: bool,
    #[serde(default = "default_toggle_hotkey")]
    pub toggle_hotkey: Option<HotkeyBinding>,
    #[serde(default = "default_true")]
    pub hold_hotkey_enabled: bool,
    #[serde(default = "default_quick_hotkey")]
    pub quick_hotkey: Option<HotkeyBinding>,
    #[serde(default = "default_review_hotkey")]
    pub review_hotkey: Option<HotkeyBinding>,
    #[serde(default = "default_true")]
    pub meeting_hotkeys_enabled: bool,
    #[serde(default = "default_meeting_offline_hotkey")]
    pub meeting_offline_hotkey: Option<HotkeyBinding>,
    #[serde(default = "default_meeting_online_hotkey")]
    pub meeting_online_hotkey: Option<HotkeyBinding>,
    #[serde(default)]
    pub punctuation_style: PunctuationStyle,
    #[serde(default = "default_use_unicode_typing")]
    pub use_unicode_typing: bool,
    #[serde(default = "default_true")]
    pub inline_override_experimental: bool,
    pub hotwords: Vec<String>,
    #[serde(default)]
    pub snippets: Vec<VoiceSnippet>,
    #[serde(default = "default_true")]
    pub smart_calc_enabled: bool,
    #[serde(default = "default_true")]
    pub smart_voice_commands_enabled: bool,
    #[serde(default)]
    pub weather_enabled: bool,
    #[serde(default)]
    pub weather_city: String,
    #[serde(default)]
    pub setup_completed: bool,
    #[serde(default)]
    pub models_root_dir: String,
    #[serde(default)]
    pub llm_tier: LlmTier,
    #[serde(default)]
    pub llm_backend: LlmBackend,
    #[serde(default)]
    pub download_mirror: DownloadMirror,
    #[serde(default)]
    pub custom_mirror_base: String,
    #[serde(default = "default_ui_language")]
    pub ui_language: String,
    #[serde(default)]
    pub overlay_style: OverlayStyle,
    #[serde(default)]
    pub engine_source: EngineSource,
    #[serde(default)]
    pub cloud_api: CloudApiConfig,
    #[serde(default)]
    pub cloud_privacy_acknowledged: bool,
    #[serde(default)]
    pub cloud_hotwords_authorized: bool,
    #[serde(default)]
    pub system_prompts: SystemPromptConfig,
    #[serde(default)]
    pub asr_engine_mode: AsrEngineMode,
    #[serde(default)]
    pub whisper_binary_path: String,
    #[serde(default)]
    pub whisper_model_path: String,
    #[serde(default = "default_whisper_server_url")]
    pub whisper_server_url: String,
    #[serde(default = "default_true")]
    pub auto_start_on_login: bool,
    #[serde(default = "default_true")]
    pub hotkey_wake_daemon_enabled: bool,
    pub selected_mic: Option<String>,
}

impl AppConfig {
    pub fn to_hotkey_runtime_config(&self) -> HotkeyRuntimeConfig {
        HotkeyRuntimeConfig {
            global_enabled: self.hotkeys_enabled,
            hold_enabled: self.hold_hotkey_enabled,
            hold_binding: self.quick_hotkey.clone(),
            toggle_enabled: self.toggle_hotkey_enabled,
            toggle_binding: self.toggle_hotkey.clone(),
            review_binding: self.review_hotkey.clone(),
            meeting_enabled: self.meeting_hotkeys_enabled,
            meeting_offline_binding: self.meeting_offline_hotkey.clone(),
            meeting_online_binding: self.meeting_online_hotkey.clone(),
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            mode: InputMode::Quick,
            polish_template: PolishTemplate::Auto,
            llm_base_url: "http://127.0.0.1:18080".to_string(),
            llm_model: "Qwen3.5-4B".to_string(),
            llm_binary_path: default_llm_binary_path(),
            llm_model_path: default_llm_model_path(),
            auto_start_llm: default_auto_start_llm(),
            asr_model_dir: "models/asr".to_string(),
            asr_language: default_asr_language(),
            paste_restore_delay_ms: 150,
            hotkeys_enabled: true,
            toggle_hotkey_enabled: true,
            toggle_hotkey: default_toggle_hotkey(),
            hold_hotkey_enabled: true,
            quick_hotkey: default_quick_hotkey(),
            review_hotkey: default_review_hotkey(),
            meeting_hotkeys_enabled: true,
            meeting_offline_hotkey: default_meeting_offline_hotkey(),
            meeting_online_hotkey: default_meeting_online_hotkey(),
            punctuation_style: PunctuationStyle::Smart,
            use_unicode_typing: default_use_unicode_typing(),
            inline_override_experimental: true,
            hotwords: Vec::new(),
            snippets: Vec::new(),
            smart_calc_enabled: true,
            smart_voice_commands_enabled: true,
            weather_enabled: false,
            weather_city: String::new(),
            setup_completed: false,
            models_root_dir: String::new(),
            llm_tier: LlmTier::Standard4B,
            llm_backend: LlmBackend::default(),
            download_mirror: DownloadMirror::CnMirror,
            custom_mirror_base: String::new(),
            ui_language: default_ui_language(),
            overlay_style: OverlayStyle::Shion,
            engine_source: EngineSource::Local,
            cloud_api: CloudApiConfig::default(),
            cloud_privacy_acknowledged: false,
            cloud_hotwords_authorized: false,
            system_prompts: SystemPromptConfig::default(),
            asr_engine_mode: AsrEngineMode::SenseVoice,
            whisper_binary_path: String::new(),
            whisper_model_path: String::new(),
            whisper_server_url: default_whisper_server_url(),
            auto_start_on_login: true,
            hotkey_wake_daemon_enabled: true,
            selected_mic: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftSegment {
    pub seq: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub raw_text: String,
}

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

#[derive(Debug, Clone)]
pub struct WorkerFinish {
    pub final_raw_text: String,
    pub typed_in_dialog: String,
    pub initial_hwnd: isize,
    pub initial_app_context: Option<String>,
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

pub fn epoch_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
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
