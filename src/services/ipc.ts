import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppConfig,
  AppSnapshot,
  AppStyleProfile,
  AsrModelStatus,
  AudioDeviceInfo,
  CloudApiConfig,
  CloudApiFormat,
  CloudUsageSummary,
  DailyProjectSummary,
  DayReviewDetail,
  DetectedCloudEndpoint,
  EditHistoryEntryResult,
  GlossaryImportResult,
  GlossaryImportTarget,
  HistoryWorkerStatus,
  HotkeyBinding,
  LlmHealthStatus,
  MacosPermissionStatus,
  MeetingLiveState,
  MeetingMode,
  MeetingRecord,
  MeetingRecordSummary,
  MemoryItemStatus,
  OverlayTransientToast,
  PersonalMemoryStore,
  PersonalStyleProfile,
  ProjectMemory,
  Qwen3AsrDownloadProgress,
  RecordScope,
  SetupProgressEvent,
  SetupRequest,
  SystemAudioCaptureStatus,
  SystemHardwareInfo,
  SystemPromptConfig,
  TimelineDayNode,
  VaultStatus,
  WhisperDownloadProgress,
  WhisperStatus,
} from "../types";

export type { UnlistenFn };

export type MacosPrivacyKind = "accessibility" | "input" | "mic" | "audio_midi";

export interface BackendEventMap {
  "state-changed": AppSnapshot;
  "meeting-updated": MeetingLiveState;
  "meeting-tick": { elapsed_sec: number };
  "meeting-preview": { preview: string };
  "audio-level": number;
  "vault-locked": null;
  "personal-memory-updated": RecordScope;
  "history-projects-updated": string;
  "history-worker-status": HistoryWorkerStatus;
  "whisper-download-progress": WhisperDownloadProgress;
  "qwen3-asr-download-progress": Qwen3AsrDownloadProgress;
  "hotkey-captured": HotkeyBinding;
  "hotkey-capture-preview": string[];
  "hotkey-capture-cancelled": null;
  "overlay-toast": OverlayTransientToast;
  "setup-progress": SetupProgressEvent;
}

export function listenEvent<K extends keyof BackendEventMap>(
  event: K,
  handler: (payload: BackendEventMap[K]) => void,
): Promise<UnlistenFn> {
  return listen<BackendEventMap[K]>(event, (ev) => handler(ev.payload));
}

export const ipc = {
  // Lifecycle & Window
  getSystemLanguage: () => invoke<string>("get_system_language"),
  getSnapshot: () => invoke<AppSnapshot>("get_snapshot"),
  markUiReady: () => invoke<void>("mark_ui_ready"),
  reportFrontendError: (message: string) =>
    invoke<void>("report_frontend_error", { message }),
  minimizeMainWindow: () => invoke<void>("minimize_main_window"),
  toggleMaximizeMainWindow: () => invoke<boolean>("toggle_maximize_main_window"),
  hideMainWindow: () => invoke<void>("hide_main_window"),
  toggleOverlay: () => invoke<void>("toggle_overlay"),
  hideOverlay: () => invoke<void>("hide_overlay"),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),
  getRecentStartupLog: () => invoke<string>("get_recent_startup_log"),

  // Config, Prompts & Hotkey Capture
  updateConfig: (config: AppConfig) => invoke<AppSnapshot>("update_config", { config }),
  getDefaultSystemPrompts: () => invoke<SystemPromptConfig>("get_default_system_prompts"),
  setHotkeyCaptureMode: (enabled: boolean) =>
    invoke<void>("set_hotkey_capture_mode", { enabled }),
  clearContext: () => invoke<AppSnapshot>("clear_context"),

  // Voice, Audio & macOS Permissions
  listAudioDevices: () => invoke<AudioDeviceInfo[]>("list_audio_devices"),
  toggleManualListening: () => invoke<AppSnapshot>("toggle_manual_listening"),
  cancelListening: () => invoke<AppSnapshot>("cancel_listening"),
  checkMacosPermissions: (forceRebuild?: boolean) =>
    invoke<MacosPermissionStatus>(
      "check_macos_permissions",
      forceRebuild === undefined ? {} : { forceRebuild },
    ),
  openMacosPrivacySettings: (kind: MacosPrivacyKind) =>
    invoke<void>("open_macos_privacy_settings", { kind }),

  // Privacy Vault
  getVaultStatus: () => invoke<VaultStatus>("get_vault_status"),
  lockVault: () => invoke<VaultStatus>("lock_vault"),
  unlockVault: (pin: string) => invoke<VaultStatus>("unlock_vault", { pin }),
  setupVaultPin: (pin: string, confirmPin: string) =>
    invoke<VaultStatus>("setup_vault_pin", { pin, confirmPin }),
  changeVaultPin: (oldPin: string, newPin: string, confirmPin: string) =>
    invoke<VaultStatus>("change_vault_pin", { oldPin, newPin, confirmPin }),
  resetVaultAndWipe: () => invoke<VaultStatus>("reset_vault_and_wipe"),

  // Meeting
  startMeeting: (mode: MeetingMode) => invoke<MeetingLiveState>("start_meeting", { mode }),
  stopMeeting: () => invoke<MeetingLiveState>("stop_meeting"),
  togglePauseMeeting: () => invoke<MeetingLiveState>("toggle_pause_meeting"),
  listMeetingRecords: (scope: RecordScope) =>
    invoke<MeetingRecordSummary[]>("list_meeting_records", { scope }),
  loadMeetingRecord: (id: string, scope: RecordScope) =>
    invoke<MeetingRecord>("load_meeting_record", { id, scope }),
  resummarizeMeeting: (id: string, scope: RecordScope) =>
    invoke<MeetingRecord>("resummarize_meeting", { id, scope }),
  deleteMeetingRecord: (id: string, scope: RecordScope) =>
    invoke<void>("delete_meeting_record", { id, scope }),
  renameMeetingSpeaker: (
    id: string,
    speakerId: string,
    newLabel: string,
    scope: RecordScope,
  ) => invoke<MeetingRecord>("rename_meeting_speaker", { id, speakerId, newLabel, scope }),

  // History & Personal Memory
  getHistoryTimeline: (scope: RecordScope) =>
    invoke<TimelineDayNode[]>("get_history_timeline", { scope }),
  getDayReviewDetail: (date: string, scope: RecordScope) =>
    invoke<DayReviewDetail>("get_day_review_detail", { date, scope }),
  getHistoryWorkerStatus: () => invoke<HistoryWorkerStatus>("get_history_worker_status"),
  summarizeHistoryDayNow: (date: string, scope: RecordScope) =>
    invoke<DailyProjectSummary>("summarize_history_day_now", { date, scope }),
  exportDayLogMarkdown: (date: string, scope: RecordScope) =>
    invoke<string>("export_day_log_markdown", { date, scope }),
  editHistoryEntryAndLearn: (
    date: string,
    entryId: string,
    newPolishedText: string,
    scope: RecordScope,
  ) =>
    invoke<EditHistoryEntryResult>("edit_history_entry_and_learn", {
      date,
      entryId,
      newPolishedText,
      scope,
    }),
  getPersonalMemory: (scope: RecordScope) =>
    invoke<PersonalMemoryStore>("get_personal_memory", { scope }),
  analyzeHistoryForMemory: (scope: RecordScope) =>
    invoke<PersonalMemoryStore>("analyze_history_for_memory", { scope }),
  clearPersonalMemory: (scope: RecordScope) =>
    invoke<PersonalMemoryStore>("clear_personal_memory", { scope }),
  updatePersonalStyleProfile: (scope: RecordScope, styleProfile: PersonalStyleProfile) =>
    invoke<PersonalMemoryStore>("update_personal_style_profile", { scope, styleProfile }),
  upsertMemoryCorrectionRule: (
    scope: RecordScope,
    wrong: string,
    right: string,
    appContextHint: string | null,
  ) =>
    invoke<PersonalMemoryStore>("upsert_memory_correction_rule", {
      scope,
      wrong,
      right,
      appContextHint,
    }),
  updateMemoryRuleStatus: (
    scope: RecordScope,
    ruleId: string,
    status: MemoryItemStatus,
    del: boolean,
  ) =>
    invoke<PersonalMemoryStore>("update_memory_rule_status", {
      scope,
      ruleId,
      status,
      delete: del,
    }),
  updateDiscoveredTermStatus: (
    scope: RecordScope,
    termId: string,
    status: MemoryItemStatus,
    del: boolean,
  ) =>
    invoke<PersonalMemoryStore>("update_discovered_term_status", {
      scope,
      termId,
      status,
      delete: del,
    }),
  upsertAppStyleProfile: (scope: RecordScope, profile: AppStyleProfile) =>
    invoke<PersonalMemoryStore>("upsert_app_style_profile", { scope, profile }),
  upsertProjectMemory: (scope: RecordScope, project: ProjectMemory) =>
    invoke<PersonalMemoryStore>("upsert_project_memory", { scope, project }),
  deleteProjectMemory: (scope: RecordScope, projectId: string) =>
    invoke<PersonalMemoryStore>("delete_project_memory", { scope, projectId }),
  setActiveFocusProject: (scope: RecordScope, projectName: string | null) =>
    invoke<PersonalMemoryStore>("set_active_focus_project", { scope, projectName }),

  // Glossary & Extensions
  importGlossaryText: (
    content: string,
    target: GlossaryImportTarget,
    replaceExisting: boolean,
  ) =>
    invoke<GlossaryImportResult>("import_glossary_text", {
      content,
      target,
      replaceExisting,
    }),
  exportGlossaryMarkdown: () => invoke<string>("export_glossary_markdown"),
  refreshWeatherCache: () => invoke<string | null>("refresh_weather_cache"),

  // Engines & Setup Wizard
  checkLlmHealth: () => invoke<LlmHealthStatus>("check_llm_health"),
  checkAsrStatus: () => invoke<AsrModelStatus>("check_asr_status"),
  checkWhisperStatus: () => invoke<WhisperStatus>("check_whisper_status"),
  reloadAsrEngine: () => invoke<AppSnapshot>("reload_asr_engine"),
  testOmniAsrConnection: (baseUrl: string, model: string) =>
    invoke<string>("test_omni_asr_connection", { baseUrl, model }),
  installWhisperTurbo: () => invoke<void>("install_whisper_turbo"),
  cancelWhisperInstall: () => invoke<void>("cancel_whisper_install"),
  startWhisperServer: () => invoke<AppSnapshot>("start_whisper_server"),
  stopWhisperServer: () => invoke<AppSnapshot>("stop_whisper_server"),
  installQwen3Asr: (variant: "0.6b" | "1.7b") =>
    invoke<void>("install_qwen3_asr", { variant }),
  cancelQwen3AsrInstall: () => invoke<void>("cancel_qwen3_asr_install"),
  startLlmServer: () => invoke<AppSnapshot>("start_llm_server"),
  stopLlmServer: () => invoke<AppSnapshot>("stop_llm_server"),
  detectCloudApiConfig: (params: {
    apiKey: string;
    baseUrl: string;
    apiFormat: CloudApiFormat;
    model: string;
  }) => invoke<DetectedCloudEndpoint>("detect_cloud_api_config", params),
  testCloudApiConnection: (cloudApi: CloudApiConfig) =>
    invoke<LlmHealthStatus>("test_cloud_api_connection", { cloudApi }),
  getCloudUsageSummary: () => invoke<CloudUsageSummary>("get_cloud_usage_summary"),
  resetCloudUsage: () => invoke<CloudUsageSummary>("reset_cloud_usage"),
  setCloudUsageRates: (params: {
    inputPerM: number | null;
    outputPerM: number | null;
    currency: string;
  }) => invoke<CloudUsageSummary>("set_cloud_usage_rates", params),
  clearCloudApiKey: () => invoke<AppSnapshot>("clear_cloud_api_key"),
  detectSystemHardware: () => invoke<SystemHardwareInfo>("detect_system_hardware"),
  checkSystemAudioStatus: () => invoke<SystemAudioCaptureStatus>("check_system_audio_status"),
  installVirtualAudioDriver: () => invoke<SystemAudioCaptureStatus>("install_virtual_audio_driver"),
  startSetupInstall: (request: SetupRequest) =>
    invoke<void>("start_setup_install", { request }),
  cancelSetupInstall: () => invoke<void>("cancel_setup_install"),
};
