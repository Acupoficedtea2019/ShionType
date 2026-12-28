pub mod specs;
pub mod text;

pub use specs::*;
pub use text::*;

use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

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
    PureCode,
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
            EngineSource::PureCode | EngineSource::Local => Self::Local,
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

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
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

impl<'de> Deserialize<'de> for InputMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = Option::<String>::deserialize(deserializer)?.unwrap_or_default();
        Ok(match raw.trim().to_ascii_lowercase().as_str() {
            "review" => Self::Review,
            _ => Self::Quick,
        })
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

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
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

impl<'de> Deserialize<'de> for PolishTemplate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = Option::<String>::deserialize(deserializer)?.unwrap_or_default();
        Ok(match raw.trim().to_ascii_lowercase().as_str() {
            "quick_clean" => Self::QuickClean,
            "detailed_proofread" => Self::DetailedProofread,
            "meeting_minutes" => Self::MeetingMinutes,
            "formal_report" => Self::FormalReport,
            _ => Self::Auto,
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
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

impl<'de> Deserialize<'de> for PunctuationStyle {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = Option::<String>::deserialize(deserializer)?.unwrap_or_default();
        Ok(match raw.trim().to_ascii_lowercase().as_str() {
            "casual_no_period" => Self::CasualNoPeriod,
            "clean_only" => Self::CleanOnly,
            "raw_no_punct" => Self::RawNoPunct,
            _ => Self::Smart,
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BidirectionalTranslatePair {
    #[default]
    ZhEn,
    ZhPl,
    ZhJa,
    ZhKo,
    ZhDe,
    ZhFr,
}

impl BidirectionalTranslatePair {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::ZhEn => "中英互译",
            Self::ZhPl => "中波互译",
            Self::ZhJa => "中日互译",
            Self::ZhKo => "中韩互译",
            Self::ZhDe => "中德互译",
            Self::ZhFr => "中法互译",
        }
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
    pub meeting_pause_binding: Option<HotkeyBinding>,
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
    Paused,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SystemAudioCaptureStatus {
    pub ready: bool,
    pub platform_mode: String,
    pub device_name: Option<String>,
    pub can_auto_install: bool,
    pub guidance: String,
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

fn default_meeting_pause_hotkey() -> Option<HotkeyBinding> {
    Some(HotkeyBinding {
        modifiers: vec!["Alt".to_string()],
        key: "Digit3".to_string(),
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

fn default_empty_string() -> String {
    String::new()
}

fn default_omni_asr_model() -> String {
    "Qwen/Qwen3-ASR-1.7B".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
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
    #[serde(default = "default_meeting_pause_hotkey")]
    pub meeting_pause_hotkey: Option<HotkeyBinding>,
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
    #[serde(default = "default_empty_string")]
    pub asr_omni_base_url: String,
    #[serde(default = "default_omni_asr_model")]
    pub asr_omni_model: String,
    #[serde(default = "default_true")]
    pub auto_start_on_login: bool,
    #[serde(default = "default_true")]
    pub hotkey_wake_daemon_enabled: bool,
    #[serde(default = "default_true")]
    pub echo_cancellation_enabled: bool,
    #[serde(default)]
    pub bidirectional_translate_enabled: bool,
    #[serde(default)]
    pub bidirectional_translate_pair: BidirectionalTranslatePair,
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
            meeting_pause_binding: self.meeting_pause_hotkey.clone(),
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
            meeting_pause_hotkey: default_meeting_pause_hotkey(),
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
            asr_omni_base_url: default_empty_string(),
            asr_omni_model: default_omni_asr_model(),
            auto_start_on_login: true,
            hotkey_wake_daemon_enabled: true,
            echo_cancellation_enabled: true,
            bidirectional_translate_enabled: false,
            bidirectional_translate_pair: BidirectionalTranslatePair::default(),
            selected_mic: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ConversionLogEntry {
    pub mode_label: String,
    pub template_label: String,
    pub model: String,
    pub duration_ms: Option<u64>,
    pub raw_text: String,
    pub polished_text: String,
    pub delivery_status: String,
    pub app_context: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredLogEntry {
    pub id: String,
    pub date: String,
    pub time: String,
    pub mode_label: String,
    pub template_label: String,
    pub model: String,
    pub duration_ms: Option<u64>,
    pub raw_text: String,
    pub polished_text: String,
    pub delivery_status: String,
    #[serde(default)]
    pub app_context: String,
    #[serde(default)]
    pub edited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultStatus {
    pub initialized: bool,
    pub unlocked: bool,
    pub locked_out_sec: u64,
    pub failed_attempts: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftSegment {
    pub seq: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub raw_text: String,
}

#[derive(Debug, Clone)]
pub struct WorkerFinish {
    pub final_raw_text: String,
    pub typed_in_dialog: String,
    pub initial_hwnd: isize,
    pub initial_app_context: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CloudUsagePricing {
    pub input_per_m: f64,
    pub output_per_m: f64,
    pub currency: String,
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CloudModelUsageStats {
    pub provider: String,
    pub model: String,
    pub requests: u64,
    pub estimated_requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cost_cny: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CloudUsageBucket {
    pub requests: u64,
    pub estimated_requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cost_cny: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CloudUsageSummary {
    pub today_date: String,
    pub today: CloudUsageBucket,
    pub total: CloudUsageBucket,
    pub by_model: Vec<CloudModelUsageStats>,
    pub custom_input_per_m: Option<f64>,
    pub custom_output_per_m: Option<f64>,
    pub custom_currency: String,
    pub active_pricing: CloudUsagePricing,
}

pub fn epoch_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_contracts_serialize_and_format_purely() {
        let cfg = AppConfig::default();
        let json = serde_json::to_string(&cfg).expect("serialize AppConfig");
        let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize AppConfig");
        assert_eq!(parsed, cfg);

        assert_eq!(
            strip_all_punctuation("今天完成 3.14%，版本 v0.9.6！"),
            "今天完成 3.14%版本 v0.9.6"
        );
        assert!(epoch_ms_now() > 0);

        // Tolerant deserialization ensures legacy or unknown enum values never wipe user config.
        let legacy_json = r#"{"mode":"future_mode","polish_template":"legacy_proofread","punctuation_style":"unknown_style","llm_base_url":"http://127.0.0.1:18080","llm_model":"Qwen3.5-4B","asr_model_dir":"models/asr","paste_restore_delay_ms":120,"hotwords":[]}"#;
        let legacy_cfg: AppConfig =
            serde_json::from_str(legacy_json).expect("legacy AppConfig must deserialize cleanly");
        assert_eq!(legacy_cfg.mode, InputMode::Quick);
        assert_eq!(legacy_cfg.polish_template, PolishTemplate::Auto);
        assert_eq!(legacy_cfg.punctuation_style, PunctuationStyle::Smart);
        assert_eq!(legacy_cfg.paste_restore_delay_ms, 120);
        assert!(legacy_cfg.asr_omni_base_url.is_empty());
        assert_eq!(legacy_cfg.asr_omni_model, "Qwen/Qwen3-ASR-1.7B");
    }
}
