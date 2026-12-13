use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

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
    QuickClean,
    DetailedProofread,
    MeetingMinutes,
    FormalReport,
}

impl Default for PolishTemplate {
    fn default() -> Self {
        Self::QuickClean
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppConfig {
    pub mode: InputMode,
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
    #[serde(default)]
    pub punctuation_style: PunctuationStyle,
    #[serde(default = "default_use_unicode_typing")]
    pub use_unicode_typing: bool,
    #[serde(default)]
    pub inline_override_experimental: bool,
    pub hotwords: Vec<String>,
    #[serde(default)]
    pub snippets: Vec<VoiceSnippet>,
    #[serde(default = "default_true")]
    pub smart_calc_enabled: bool,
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
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            mode: InputMode::Quick,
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
            punctuation_style: PunctuationStyle::Smart,
            use_unicode_typing: default_use_unicode_typing(),
            inline_override_experimental: false,
            hotwords: Vec::new(),
            snippets: Vec::new(),
            smart_calc_enabled: true,
            weather_enabled: false,
            weather_city: String::new(),
            setup_completed: false,
            models_root_dir: String::new(),
            llm_tier: LlmTier::Standard4B,
            llm_backend: LlmBackend::default(),
            download_mirror: DownloadMirror::CnMirror,
            custom_mirror_base: String::new(),
            ui_language: default_ui_language(),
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
    pub today_log_path: String,
    pub context_preview: String,
    pub weather_preview: Option<String>,
    pub setup_required: bool,
}

#[derive(Debug, Clone)]
pub struct WorkerFinish {
    pub final_raw_text: String,
    pub typed_in_dialog: String,
    pub initial_hwnd: isize,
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
    pub today_log_path: String,
    pub context_preview: String,
    pub weather_preview: Option<String>,
    pub setup_required: bool,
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
            today_log_path,
            context_preview: String::new(),
            weather_preview: None,
            setup_required,
        }
    }

    pub fn snapshot(&self) -> AppSnapshot {
        AppSnapshot {
            phase: self.phase,
            active_trigger_mode: self.active_trigger_mode,
            config: self.config.clone(),
            partial_text: self.partial_text.clone(),
            polished_text: self.polished_text.clone(),
            last_duration_ms: self.last_duration_ms,
            last_error: self.last_error.clone(),
            active_session_id: self.active_session_id.clone(),
            segments: self.segments.clone(),
            llm_server_running: self.llm_server_running,
            llm_ready: self.llm_ready,
            asr_loaded: self.asr_loaded,
            today_log_path: self.today_log_path.clone(),
            context_preview: self.context_preview.clone(),
            weather_preview: self.weather_preview.clone(),
            setup_required: self.setup_required,
        }
    }
}

pub struct AppState {
    pub runtime: Mutex<RuntimeState>,
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub recorder: Mutex<Option<crate::audio::AudioRecorder>>,
    pub llm_server: Mutex<Option<crate::llm_server::LlamaServerHandle>>,
    pub asr_engine: Mutex<Option<Arc<crate::asr::StreamingAsrEngine>>>,
    pub asr_worker: Mutex<Option<std::thread::JoinHandle<WorkerFinish>>>,
    pub recent_context: Mutex<(String, Option<Instant>)>,
    pub hotkey_capture_mode: Arc<AtomicBool>,
    pub hotkey_config: Arc<RwLock<HotkeyRuntimeConfig>>,
    pub toggle_session_active: Arc<AtomicBool>,
    pub cancel_listening: Arc<AtomicBool>,
    pub weather_cache: Arc<RwLock<Option<WeatherSnapshot>>>,
    pub setup_cancel: Arc<AtomicBool>,
    pub setup_running: Arc<AtomicBool>,
}

impl AppState {
    pub fn new(
        config: AppConfig,
        data_dir: PathBuf,
        logs_dir: PathBuf,
        today_log_path: String,
        setup_required: bool,
    ) -> Self {
        let hk_cfg = config.to_hotkey_runtime_config();
        Self {
            runtime: Mutex::new(RuntimeState::new(config, today_log_path, setup_required)),
            data_dir,
            logs_dir,
            recorder: Mutex::new(None),
            llm_server: Mutex::new(None),
            asr_engine: Mutex::new(None),
            asr_worker: Mutex::new(None),
            recent_context: Mutex::new((String::new(), None)),
            hotkey_capture_mode: Arc::new(AtomicBool::new(false)),
            hotkey_config: Arc::new(RwLock::new(hk_cfg)),
            toggle_session_active: Arc::new(AtomicBool::new(false)),
            cancel_listening: Arc::new(AtomicBool::new(false)),
            weather_cache: Arc::new(RwLock::new(None)),
            setup_cancel: Arc::new(AtomicBool::new(false)),
            setup_running: Arc::new(AtomicBool::new(false)),
        }
    }
}
