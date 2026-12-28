export type InputMode = "quick" | "review";

export type AppPhase = "idle" | "listening" | "polishing" | "reviewing";

export type PolishTemplate =
  | "auto"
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
export type UiLanguage = "auto" | "zh" | "en" | "pl" | "ja" | "ko" | "de" | "fr";
export type ResolvedLanguage = "zh" | "en" | "pl" | "ja" | "ko" | "de" | "fr";
export type BidirectionalTranslatePair =
  | "zh_en"
  | "zh_pl"
  | "zh_ja"
  | "zh_ko"
  | "zh_de"
  | "zh_fr";
export type OverlayStyle = "shion" | "minimal";
export type EngineSource = "pure_code" | "local" | "cloud";
export type RecordScope = "local" | "cloud";
export type AsrEngineMode =
  | "sense_voice"
  | "whisper_turbo"
  | "qwen3_asr_06b"
  | "qwen3_asr_17b";
export type CloudApiFormat = "auto" | "openai" | "anthropic";

export interface CloudApiConfig {
  provider_name: string;
  api_format: CloudApiFormat;
  base_url: string;
  model: string;
  api_key: string;
  fallback_to_local: boolean;
}

export interface SystemPromptConfig {
  quick_clean: string;
  longform: string;
  meeting_minutes: string;
  history_projects: string;
}

export interface DetectedCloudEndpoint {
  provider_name: string;
  resolved_format: Exclude<CloudApiFormat, "auto"> | "auto";
  base_url: string;
  model: string;
  endpoint_preview: string;
}

export type MeetingMode = "offline_mic" | "online_dual";
export type MeetingStatus =
  | "idle"
  | "recording"
  | "paused"
  | "downloading_models"
  | "diarizing"
  | "transcribing"
  | "summarizing"
  | "completed"
  | "error";

export interface MeetingUtterance {
  id: number;
  start_sec: number;
  end_sec: number;
  speaker_id: string;
  speaker_label: string;
  text: string;
}

export interface MeetingRecord {
  id: string;
  title: string;
  mode: MeetingMode;
  created_at: string;
  duration_sec: number;
  speaker_count: number;
  utterances: MeetingUtterance[];
  summary_markdown: string;
  markdown_path: string;
}

export interface MeetingRecordSummary {
  id: string;
  title: string;
  mode: MeetingMode;
  created_at: string;
  duration_sec: number;
  speaker_count: number;
  markdown_path: string;
}

export interface MeetingLiveState {
  status: MeetingStatus;
  mode: MeetingMode | null;
  session_id: string | null;
  elapsed_sec: number;
  progress_percent: number;
  progress_detail: string;
  live_preview: string;
  current_record: MeetingRecord | null;
  error_message: string | null;
}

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
  polish_template?: PolishTemplate;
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
  meeting_hotkeys_enabled: boolean;
  meeting_offline_hotkey: HotkeyBinding | null;
  meeting_online_hotkey: HotkeyBinding | null;
  meeting_pause_hotkey?: HotkeyBinding | null;
  punctuation_style: PunctuationStyle;
  use_unicode_typing: boolean;
  inline_override_experimental: boolean;
  hotwords: string[];
  snippets: VoiceSnippet[];
  smart_calc_enabled: boolean;
  smart_voice_commands_enabled?: boolean;
  weather_enabled: boolean;
  weather_city: string;
  setup_completed: boolean;
  models_root_dir: string;
  llm_tier: LlmTier;
  llm_backend: LlmBackend;
  download_mirror: DownloadMirror;
  custom_mirror_base: string;
  ui_language: UiLanguage;
  overlay_style: OverlayStyle;
  engine_source?: EngineSource;
  cloud_api?: CloudApiConfig;
  cloud_privacy_acknowledged?: boolean;
  cloud_hotwords_authorized?: boolean;
  system_prompts?: SystemPromptConfig;
  asr_engine_mode?: AsrEngineMode;
  whisper_binary_path?: string;
  whisper_model_path?: string;
  whisper_server_url?: string;
  asr_omni_base_url?: string;
  asr_omni_model?: string;
  auto_start_on_login?: boolean;
  hotkey_wake_daemon_enabled?: boolean;
  echo_cancellation_enabled?: boolean;
  bidirectional_translate_enabled?: boolean;
  bidirectional_translate_pair?: BidirectionalTranslatePair;
  selected_mic: string | null;
}

export interface DraftSegment {
  seq: number;
  start_ms: number;
  end_ms: number;
  raw_text: string;
}

export interface BuildInfo {
  version: string;
  git_commit_sha: string;
  build_time_utc: string;
  bundle_id: string;
  signing_mode: string;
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
  whisper_server_running?: boolean;
  whisper_ready?: boolean;
  today_log_path: string;
  today_utterance_count?: number;
  context_preview: string;
  weather_preview: string | null;
  setup_required: boolean;
  meeting: MeetingLiveState;
  cloud_api_key_encrypted?: boolean;
  cloud_api_key_masked?: string;
  build_info?: BuildInfo;
}

export interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
}

export interface AudioStopResult {
  sample_count: number;
  duration_ms: number;
  max_peak?: number;
}

export interface LlmHealthStatus {
  reachable: boolean;
  status_code: number | null;
  message: string;
  base_url: string;
  model: string;
}

export interface CloudUsagePricing {
  input_per_m: number;
  output_per_m: number;
  currency: string;
  is_custom: boolean;
}

export interface CloudModelUsageStats {
  provider: string;
  model: string;
  requests: number;
  estimated_requests: number;
  input_tokens: number;
  output_tokens: number;
  total_tokens: number;
  cost_cny: number;
}

export interface CloudUsageBucket {
  requests: number;
  estimated_requests: number;
  input_tokens: number;
  output_tokens: number;
  total_tokens: number;
  cost_cny: number;
}

export interface CloudUsageSummary {
  today_date: string;
  today: CloudUsageBucket;
  total: CloudUsageBucket;
  by_model: CloudModelUsageStats[];
  custom_input_per_m: number | null;
  custom_output_per_m: number | null;
  custom_currency: string;
  active_pricing: CloudUsagePricing;
}

export interface AsrModelStatus {
  model_dir: string;
  ready: boolean;
  vad_present: boolean;
  tokens_present: boolean;
  encoder_present: boolean;
  decoder_present: boolean;
  sense_voice_present: boolean;
  qwen3_06b_present?: boolean;
  qwen3_17b_present?: boolean;
  qwen3_06b_dir?: string;
  qwen3_17b_dir?: string;
  active_engine_label: string;
  found_files: string[];
  message: string;
}

export interface Qwen3AsrDownloadProgress {
  variant: string;
  percent: number;
  downloaded_mb: number;
  total_mb: number;
  speed_mb_s: number;
  detail: string;
  finished: boolean;
  failed: boolean;
  error_message: string | null;
}

export interface WhisperStatus {
  installed: boolean;
  binary_present: boolean;
  model_present: boolean;
  binary_path: string;
  model_path: string;
  cuda_ready: boolean;
  server_running: boolean;
  server_reachable: boolean;
  message: string;
}

export interface WhisperDownloadProgress {
  stage: string;
  percent: number;
  downloaded_mb: number;
  total_mb: number;
  speed_mb_s: number;
  detail: string;
  finished: boolean;
  failed: boolean;
  error_message: string | null;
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

export interface SystemAudioCaptureStatus {
  ready: boolean;
  platform_mode: string;
  device_name: string | null;
  can_auto_install: boolean;
  guidance: string;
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
  system_audio?: SystemAudioCaptureStatus;
  hardware_tier?: "legacy_cloud_recommended" | "lightweight_cpu" | "capable_local";
  best_gpu_name?: string | null;
  best_gpu_vram_gb?: number;
  recommended_starter_mode?: "paraformer_only" | "local_06b_17b";
  recommended_asr_mode?: AsrEngineMode;
  legacy_hw_warning?: boolean;
  max_recommended_llm_tier?: LlmTier;
}

export interface SetupRequest {
  models_dir: string;
  tier: LlmTier;
  backend: LlmBackend;
  mirror: DownloadMirror;
  custom_mirror_base: string;
  engine_source?: EngineSource;
  cloud_api?: CloudApiConfig;
  install_virtual_audio?: boolean;
  asr_only?: boolean;
  include_qwen3_asr_06b?: boolean;
  paraformer_only_asr?: boolean;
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
  input_monitoring_granted: boolean;
  hotkey_hook_active: boolean;
  microphone_status: string;
  hotkey_hook_mode: string;
  event_tap_enabled: boolean;
  mach_port_valid: boolean;
  received_keyboard_event: boolean;
  keyboard_event_count: number;
  last_keyboard_event_ms_ago: number | null;
  hotkey_match_count: number;
  dispatch_success_count: number;
  dispatch_failure_count: number;
  global_hotkeys_enabled: boolean;
  hotkey_capture_mode: boolean;
  last_rebuild_reason: string;
  rebuild_count: number;
  bundle_id: string;
  signing_mode: string;
  git_commit_sha: string;
  build_time_utc: string;
}

export interface VaultStatus {
  initialized: boolean;
  unlocked: boolean;
  locked_out_sec: number;
  failed_attempts: number;
}

export interface StoredLogEntry {
  id: string;
  date: string;
  time: string;
  mode_label: string;
  template_label: string;
  model: string;
  duration_ms: number | null;
  raw_text: string;
  polished_text: string;
  delivery_status: string;
  app_context?: string;
  edited?: boolean;
}

export interface ProjectActionItem {
  detail: string;
  timestamps: string[];
}

export interface ProjectHighlight {
  name: string;
  summary: string;
  actions: ProjectActionItem[];
}

export interface MiscHighlight {
  detail: string;
  timestamps: string[];
}

export interface DailyProjectSummary {
  date: string;
  source_entry_count: number;
  source_fingerprint: string;
  generated_at: string;
  keywords: string[];
  overview: string;
  projects: ProjectHighlight[];
  misc_items: MiscHighlight[];
}

export interface TimelineDayNode {
  date: string;
  entry_count: number;
  summarized: boolean;
  keywords: string[];
  overview: string;
  project_count: number;
}

export interface DayReviewDetail {
  date: string;
  summary: DailyProjectSummary | null;
  entries: StoredLogEntry[];
}

export interface HistoryWorkerStatus {
  state: string;
  active_date: string | null;
  message: string;
}

export type MemoryItemStatus = "active" | "pending" | "dismissed";

export interface LearnedCorrectionRule {
  id: string;
  wrong: string;
  right: string;
  occurrences: number;
  confidence: number;
  status: MemoryItemStatus;
  source: string;
  app_context_hint: string | null;
  updated_at: string;
  captured_date?: string | null;
  auto_approve_eligible?: boolean;
  auto_approved?: boolean;
}

export interface DiscoveredTerm {
  id: string;
  term: string;
  category: string;
  frequency: number;
  days_seen: string[];
  confidence: number;
  status: MemoryItemStatus;
  updated_at: string;
}

export interface AppStyleProfile {
  app_key: string;
  display_name: string;
  tone_hint: string;
  punctuation_pref: string;
  formatting_pref: string;
  custom_instruction: string;
  sample_count: number;
  edit_signals: number;
  enabled: boolean;
  updated_at: string;
}

export interface ProjectMemory {
  id: string;
  name: string;
  aliases: string[];
  glossary: string[];
  recent_context: string;
  active_dates: string[];
  enabled: boolean;
  updated_at: string;
}

export interface PersonalStyleProfile {
  tone_summary: string;
  formatting_summary: string;
  avoid_trailing_period_in_chat: boolean;
  prefer_bullet_lists_for_long: boolean;
  prefer_arabic_numbers: boolean;
  prefer_cjk_latin_spacing: boolean;
  custom_notes: string;
  total_edits_learned: number;
  total_entries_analyzed: number;
  auto_learn_enabled: boolean;
  updated_at: string;
}

export interface PersonalMemoryStore {
  schema_version: number;
  active_focus_project: string | null;
  correction_rules: LearnedCorrectionRule[];
  discovered_terms: DiscoveredTerm[];
  app_profiles: AppStyleProfile[];
  project_memories: ProjectMemory[];
  style_profile: PersonalStyleProfile;
}

export interface EditLearnSummary {
  learned_rules: LearnedCorrectionRule[];
  learned_terms: DiscoveredTerm[];
  updated_app_key: string | null;
  style_notes: string[];
}

export interface EditHistoryEntryResult {
  entry: StoredLogEntry;
  learned: EditLearnSummary;
  memory: PersonalMemoryStore;
}

export type OverlayTransientToast =
  | { kind: "copied_to_clipboard" }
  | { kind: "inserted_ok" }
  | { kind: "error"; message?: string }
  | { kind: "preview"; message?: string };
