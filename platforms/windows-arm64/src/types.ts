export type InputMode = "quick" | "review";

export type AppPhase = "idle" | "listening" | "polishing" | "reviewing";

export type PolishTemplate =
  | "quick_clean"
  | "detailed_proofread"
  | "meeting_minutes"
  | "formal_report";

export type PunctuationStyle =
  | "smart"
  | "casual_no_period"
  | "clean_only"
  | "raw_no_punct";

export type TriggerMode = "hold" | "toggle" | "review";

export type LlmTier = "2b" | "4b" | "9b";
export type LlmBackend = "cuda" | "metal" | "qnn_npu" | "opencl" | "vulkan" | "cpu";
export type DownloadMirror = "cn_mirror" | "github_official" | "custom" | "local_offline";
export type UiLanguage = "auto" | "zh" | "en";
export type ResolvedLanguage = "zh" | "en";

export interface HotkeyBinding {
  modifiers: string[];
  key: string;
}

export interface VoiceSnippet {
  trigger: string;
  content: string;
  enabled: boolean;
}

export interface AppConfig {
  mode: InputMode;
  llm_base_url: string;
  llm_model: string;
  llm_binary_path: string;
  llm_model_path: string;
  auto_start_llm: boolean;
  asr_model_dir: string;
  asr_language: string;
  paste_restore_delay_ms: number;
  hotkeys_enabled: boolean;
  toggle_hotkey_enabled: boolean;
  toggle_hotkey: HotkeyBinding | null;
  hold_hotkey_enabled: boolean;
  quick_hotkey: HotkeyBinding | null;
  review_hotkey: HotkeyBinding | null;
  punctuation_style: PunctuationStyle;
  use_unicode_typing: boolean;
  inline_override_experimental: boolean;
  hotwords: string[];
  snippets: VoiceSnippet[];
  smart_calc_enabled: boolean;
  weather_enabled: boolean;
  weather_city: string;
  setup_completed: boolean;
  models_root_dir: string;
  llm_tier: LlmTier;
  llm_backend: LlmBackend;
  download_mirror: DownloadMirror;
  custom_mirror_base: string;
  ui_language: UiLanguage;
  selected_mic: string | null;
}

export interface DraftSegment {
  seq: number;
  start_ms: number;
  end_ms: number;
  raw_text: string;
}

export interface AppSnapshot {
  phase: AppPhase;
  active_trigger_mode: TriggerMode | null;
  config: AppConfig;
  partial_text: string;
  polished_text: string;
  last_duration_ms: number | null;
  last_error: string | null;
  active_session_id: string | null;
  segments: DraftSegment[];
  llm_server_running: boolean;
  llm_ready: boolean;
  asr_loaded: boolean;
  today_log_path: string;
  context_preview: string;
  weather_preview: string | null;
  setup_required: boolean;
}

export interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
}

export interface AudioStopResult {
  sample_count: number;
  duration_ms: number;
}

export interface LlmHealthStatus {
  reachable: boolean;
  status_code: number | null;
  message: string;
  base_url: string;
  model: string;
}

export interface AsrModelStatus {
  model_dir: string;
  ready: boolean;
  vad_present: boolean;
  tokens_present: boolean;
  encoder_present: boolean;
  decoder_present: boolean;
  sense_voice_present: boolean;
  active_engine_label: string;
  found_files: string[];
  message: string;
}

export interface PolishResult {
  cleaned_text: string;
  duration_ms: number;
  model: string;
}

export type GlossaryImportTarget = "auto" | "hotwords" | "snippets";

export interface GlossaryImportResult {
  added_hotwords: number;
  skipped_hotwords: number;
  added_snippets: number;
  updated_snippets: number;
  ignored_lines: number;
}

export interface DriveInfo {
  name: string;
  root: string;
  free_gb: number;
  total_gb: number;
}

export interface SystemHardwareInfo {
  os: string;
  arch: string;
  is_supported_arch: boolean;
  cpu_name: string;
  snapdragon_chipset: string | null;
  has_snapdragon_npu: boolean;
  gpu_names: string[];
  has_nvidia: boolean;
  total_ram_gb: number;
  drives: DriveInfo[];
  default_models_dir: string;
  existing_models_dir: string | null;
  recommended_tier: LlmTier;
  recommended_backend: LlmBackend;
}

export interface SetupRequest {
  models_dir: string;
  tier: LlmTier;
  backend: LlmBackend;
  mirror: DownloadMirror;
  custom_mirror_base: string;
}

export type SetupStepStatus = "pending" | "active" | "done" | "error";

export interface SetupStepProgress {
  id: string;
  title: string;
  status: SetupStepStatus;
  detail: string;
  percent: number;
  downloaded_mb: number;
  total_mb: number;
  speed_mb_s: number;
}

export interface SetupProgressEvent {
  overall_percent: number;
  current_step_id: string;
  steps: SetupStepProgress[];
  finished: boolean;
  failed: boolean;
  error_message: string | null;
}

export interface MacosPermissionStatus {
  is_macos: boolean;
  accessibility_trusted: boolean;
}
