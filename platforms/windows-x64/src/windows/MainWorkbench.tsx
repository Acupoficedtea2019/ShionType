import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { formatHotkeyLocalized, formatModifierLabelLocalized, getMessages, resolveUiLanguage } from "../i18n";
import { AppIcon, SHION_AVATAR, SHION_POSES, type AppIconName, type ShionPoseKey } from "../components/AppIcon";
import { ShionAnimatedHero } from "../components/ShionAnimatedHero";
import { OverlayBubbleView } from "../components/OverlayBubbleView";
import { PinVaultModal, type PinModalMode } from "../components/PinVaultModal";
import pkg from "../../package.json";
import type {
  AppConfig,
  AppSnapshot,
  AppStyleProfile,
  AsrEngineMode,
  AsrModelStatus,
  AudioDeviceInfo,
  CloudApiConfig,
  CloudApiFormat,
  DailyProjectSummary,
  DayReviewDetail,
  DetectedCloudEndpoint,
  DownloadMirror,
  EditHistoryEntryResult,
  EngineSource,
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
  OverlayStyle,
  PersonalMemoryStore,
  PersonalStyleProfile,
  PolishTemplate,
  ProjectMemory,
  PunctuationStyle,
  Qwen3AsrDownloadProgress,
  RecordScope,
  ResolvedLanguage,
  StoredLogEntry,
  SystemPromptConfig,
  TimelineDayNode,
  UiLanguage,
  VaultStatus,
  VoiceSnippet,
  WhisperDownloadProgress,
  WhisperStatus,
} from "../types";

const MASKED_KEY_SENTINEL = "__SHION_ENCRYPTED_KEY_UNCHANGED__";

type NavTab =
  | "voice"
  | "meeting"
  | "engine"
  | "logs"
  | "snippets"
  | "prompts"
  | "appearance";
type PromptScenarioKey = keyof SystemPromptConfig;
type RecordTarget = "toggle" | "hold" | "review" | "meeting_offline" | "meeting_online";
type AppearancePreviewStage = "listen" | "record" | "polish" | "done" | "privacy";

const APPEARANCE_PREVIEW_SEQUENCES: Record<
  AppearancePreviewStage,
  Array<{ pose: ShionPoseKey; ms: number }>
> = {
  listen: [
    { pose: "listen", ms: 2800 },
    { pose: "blink", ms: 140 },
    { pose: "listen", ms: 2200 },
    { pose: "listenNod", ms: 1400 },
  ],
  record: [
    { pose: "writeA", ms: 240 },
    { pose: "writeMid", ms: 220 },
    { pose: "writeB", ms: 240 },
    { pose: "writeMid", ms: 220 },
    { pose: "writeC", ms: 280 },
    { pose: "writeFlip", ms: 300 },
    { pose: "pause", ms: 900 },
  ],
  polish: [
    { pose: "pickUp", ms: 650 },
    { pose: "vibeCode", ms: 1800 },
    { pose: "think", ms: 1800 },
  ],
  done: [{ pose: "success", ms: 0 }],
  privacy: [
    { pose: "peekCover", ms: 3200 },
    { pose: "peekGap", ms: 2400 },
  ],
};

const DEFAULT_CLOUD_API: CloudApiConfig = {
  provider_name: "DeepSeek",
  api_format: "auto",
  base_url: "https://api.deepseek.com",
  model: "deepseek-chat",
  api_key: "",
  fallback_to_local: true,
};

const DEFAULT_SYSTEM_PROMPTS_FALLBACK: SystemPromptConfig = {
  quick_clean: "",
  longform: "",
  meeting_minutes: "",
  history_projects: "",
};

const CLOUD_PROVIDER_PRESETS: Array<{
  id: string;
  label: string;
  format: CloudApiFormat;
  baseUrl: string;
  model: string;
  providerName: string;
}> = [
  {
    id: "deepseek",
    label: "DeepSeek",
    format: "auto",
    baseUrl: "https://api.deepseek.com",
    model: "deepseek-chat",
    providerName: "DeepSeek",
  },
  {
    id: "openai",
    label: "OpenAI",
    format: "openai",
    baseUrl: "https://api.openai.com",
    model: "gpt-4o-mini",
    providerName: "OpenAI",
  },
  {
    id: "anthropic",
    label: "Anthropic (Claude)",
    format: "anthropic",
    baseUrl: "https://api.anthropic.com",
    model: "claude-3-5-haiku-latest",
    providerName: "Anthropic (Claude)",
  },
  {
    id: "dashscope",
    label: "阿里云百炼",
    format: "openai",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    model: "qwen-plus",
    providerName: "阿里云百炼 (Qwen)",
  },
  {
    id: "ark",
    label: "火山豆包",
    format: "openai",
    baseUrl: "https://ark.cn-beijing.volces.com/api/v3",
    model: "doubao-1-5-pro-32k",
    providerName: "火山引擎豆包",
  },
  {
    id: "glm",
    label: "智谱 GLM",
    format: "openai",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    model: "glm-4-flash",
    providerName: "智谱 GLM",
  },
];

const MODIFIER_KEYS = new Set([
  "RightAlt",
  "LeftAlt",
  "RightCtrl",
  "LeftCtrl",
  "RightShift",
  "LeftShift",
  "LeftWin",
  "RightWin",
]);

const MODIFIER_KEY_TO_GROUP: Record<string, string> = {
  LeftCtrl: "Ctrl",
  RightCtrl: "Ctrl",
  LeftAlt: "Alt",
  RightAlt: "Alt",
  LeftShift: "Shift",
  RightShift: "Shift",
  LeftWin: "Win",
  RightWin: "Win",
};

function normalizeBrowserKeyCode(code: string): string {
  const map: Record<string, string> = {
    AltRight: "RightAlt",
    AltLeft: "LeftAlt",
    ControlRight: "RightCtrl",
    ControlLeft: "LeftCtrl",
    ShiftRight: "RightShift",
    ShiftLeft: "LeftShift",
    MetaLeft: "LeftWin",
    MetaRight: "RightWin",
  };
  return map[code] ?? code;
}

const IS_MAC = typeof navigator !== "undefined" && navigator.userAgent.includes("Mac");

function formatMs(ms: number): string {
  const totalSec = Math.floor(ms / 1000);
  const m = String(Math.floor(totalSec / 60)).padStart(2, "0");
  const s = String(totalSec % 60).padStart(2, "0");
  return `${m}:${s}`;
}

function NavIcon({ tab }: { tab: NavTab }) {
  const iconMap: Record<NavTab, AppIconName> = {
    voice: "voice",
    meeting: "wave",
    snippets: "snippets",
    appearance: "appearance",
    logs: "logs",
    engine: "engine",
    prompts: "edit",
  };
  return <AppIcon name={iconMap[tab]} size={17} />;
}

function SelectChevron() {
  return (
    <span className="wx-select-chevron" aria-hidden="true">
      <AppIcon name="chevron" size={13} />
    </span>
  );
}

function Checkbox({
  checked,
  onToggle,
  ariaLabel,
}: {
  checked: boolean;
  onToggle: () => void;
  ariaLabel: string;
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={checked}
      aria-label={ariaLabel}
      className={`wx-checkbox ${checked ? "checked" : ""}`}
      onClick={onToggle}
    >
      {checked && (
        <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="#ffffff" strokeWidth="2.4">
          <polyline points="3.2 8.4 6.5 11.6 12.8 4.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      )}
    </button>
  );
}

function Switch({
  checked,
  onToggle,
  ariaLabel,
}: {
  checked: boolean;
  onToggle: () => void;
  ariaLabel: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      className={`wx-switch ${checked ? "on" : ""}`}
      onClick={onToggle}
    >
      <span className="wx-switch-knob" />
    </button>
  );
}

export function MainWorkbench({
  systemLang,
  onOpenSetupWizard,
}: {
  systemLang: ResolvedLanguage;
  onOpenSetupWizard?: (initialMode?: EngineSource) => void;
}) {
  const [tab, setTab] = useState<NavTab>("voice");
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const resolvedLang = resolveUiLanguage(snapshot?.config.ui_language, systemLang);
  const msg = getMessages(resolvedLang);
  const wt = msg.workbench;
  const [audioLevel, setAudioLevel] = useState<number>(0);
  const [notice, setNotice] = useState<string>("");

  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [llmHealth, setLlmHealth] = useState<LlmHealthStatus | null>(null);
  const [asrStatus, setAsrStatus] = useState<AsrModelStatus | null>(null);
  const [whisperStatus, setWhisperStatus] = useState<WhisperStatus | null>(null);
  const [whisperProgress, setWhisperProgress] = useState<WhisperDownloadProgress | null>(null);
  const [whisperInstalling, setWhisperInstalling] = useState<boolean>(false);
  const [qwen3Progress, setQwen3Progress] = useState<Qwen3AsrDownloadProgress | null>(null);
  const [qwen3InstallingVariant, setQwen3InstallingVariant] = useState<"0.6b" | "1.7b" | null>(
    null,
  );
  const [newHotword, setNewHotword] = useState<string>("");
  const [newSnippetTrigger, setNewSnippetTrigger] = useState<string>("");
  const [newSnippetContent, setNewSnippetContent] = useState<string>("");

  const [draftUrl, setDraftUrl] = useState<string>("http://127.0.0.1:18080");
  const [draftModel, setDraftModel] = useState<string>("Qwen3.5-4B");
  const [draftLlmBin, setDraftLlmBin] = useState<string>("models/bin/llama-server/llama-server.exe");
  const [draftLlmModelPath, setDraftLlmModelPath] = useState<string>("models/llm/Qwen3.5-4B-Q4_K_M.gguf");
  const [draftAsrDir, setDraftAsrDir] = useState<string>("models/asr");
  const [draftCustomMirror, setDraftCustomMirror] = useState<string>("");
  const [draftDelay, setDraftDelay] = useState<number>(150);
  const [draftWeatherCity, setDraftWeatherCity] = useState<string>("");
  const [busyWeather, setBusyWeather] = useState<boolean>(false);
  const [macPerm, setMacPerm] = useState<MacosPermissionStatus | null>(null);
  const [manualPending, setManualPending] = useState<boolean>(false);

  const [recordingTarget, setRecordingTarget] = useState<RecordTarget | null>(null);
  const [recordingPreview, setRecordingPreview] = useState<string[]>([]);
  const pendingSoloModRef = useRef<string | null>(null);
  const noticeTimerRef = useRef<number | null>(null);
  const glossaryFileInputRef = useRef<HTMLInputElement | null>(null);
  const importTargetRef = useRef<GlossaryImportTarget>("auto");
  const detailRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const highlightTimerRef = useRef<number | null>(null);
  const [vaultStatus, setVaultStatus] = useState<VaultStatus | null>(null);
  const [pinModalMode, setPinModalMode] = useState<PinModalMode | null>(null);
  const [privacyPopoverOpen, setPrivacyPopoverOpen] = useState<boolean>(false);
  const privacyPopoverRef = useRef<HTMLDivElement | null>(null);
  const [voiceModeOpen, setVoiceModeOpen] = useState<boolean>(false);
  const voiceModeRef = useRef<HTMLDivElement | null>(null);
  const timelineCardRef = useRef<HTMLDivElement | null>(null);
  const timelineNodeRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const timelineTrackRef = useRef<HTMLDivElement | null>(null);
  const timelineBtnRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const timelineBubbleRef = useRef<HTMLDivElement | null>(null);
  const wheelLockRef = useRef<number>(0);
  const [historyScope, setHistoryScope] = useState<RecordScope>("local");
  const [historySubTab, setHistorySubTab] = useState<"timeline" | "memory">("timeline");
  const [termsExpanded, setTermsExpanded] = useState<boolean>(false);
  const [personalMemory, setPersonalMemory] = useState<PersonalMemoryStore | null>(null);
  const [analyzingMemory, setAnalyzingMemory] = useState<boolean>(false);
  const [editingEntryId, setEditingEntryId] = useState<string | null>(null);
  const [editingEntryText, setEditingEntryText] = useState<string>("");
  const [savingEntryEdit, setSavingEntryEdit] = useState<boolean>(false);
  const [lastLearnedNotice, setLastLearnedNotice] = useState<string>("");
  const [newRuleWrong, setNewRuleWrong] = useState<string>("");
  const [newRuleRight, setNewRuleRight] = useState<string>("");
  const [newProjName, setNewProjName] = useState<string>("");
  const [newProjGlossary, setNewProjGlossary] = useState<string>("");
  const [editingAppCustom, setEditingAppCustom] = useState<Record<string, string>>({});
  const [editingProjGlossary, setEditingProjGlossary] = useState<Record<string, string>>({});
  const [draftStyleNotes, setDraftStyleNotes] = useState<string>("");
  const [timeline, setTimeline] = useState<TimelineDayNode[]>([]);
  const [selectedDate, setSelectedDate] = useState<string | null>(null);
  const [dayDetail, setDayDetail] = useState<DayReviewDetail | null>(null);
  const [hoveredDate, setHoveredDate] = useState<string | null>(null);
  const [hoveredBubblePos, setHoveredBubblePos] = useState<{
    date: string;
    left: number;
    top: number;
    placement: "top" | "bottom";
    arrowLeft: number;
  } | null>(null);
  const [highlightedEntryId, setHighlightedEntryId] = useState<string | null>(null);
  const [workerStatus, setWorkerStatus] = useState<HistoryWorkerStatus | null>(null);
  const [summarizingDate, setSummarizingDate] = useState<string | null>(null);
  const [recentEntries, setRecentEntries] = useState<StoredLogEntry[]>([]);
  const [logSearch, setLogSearch] = useState<string>("");
  const [previewStage, setPreviewStage] = useState<"listen" | "record" | "polish" | "done" | "privacy">("listen");
  const [previewTick, setPreviewTick] = useState<number>(0);
  const [meetingState, setMeetingState] = useState<MeetingLiveState | null>(null);
  const [meetingScope, setMeetingScope] = useState<RecordScope>("local");
  const [meetingHistory, setMeetingHistory] = useState<MeetingRecordSummary[]>([]);
  const [meetingTab, setMeetingTab] = useState<"summary" | "transcript">("summary");
  const [busyResummarize, setBusyResummarize] = useState<boolean>(false);

  const [cloudConsentOpen, setCloudConsentOpen] = useState<boolean>(false);
  const [cloudConsentCountdown, setCloudConsentCountdown] = useState<number>(10);
  const [cloudConsentHotwords, setCloudConsentHotwords] = useState<boolean>(false);
  const pendingCloudActionRef = useRef<
    ((privacyPatch: Partial<AppConfig>) => Promise<void>) | null
  >(null);

  const [draftCloudApi, setDraftCloudApi] = useState<CloudApiConfig>(DEFAULT_CLOUD_API);
  const [showCloudKey, setShowCloudKey] = useState<boolean>(false);
  const [detectedCloud, setDetectedCloud] = useState<DetectedCloudEndpoint | null>(null);
  const [cloudTesting, setCloudTesting] = useState<boolean>(false);
  const [cloudTestResult, setCloudTestResult] = useState<LlmHealthStatus | null>(null);

  const [defaultPrompts, setDefaultPrompts] = useState<SystemPromptConfig>(
    DEFAULT_SYSTEM_PROMPTS_FALLBACK,
  );
  const [draftPrompts, setDraftPrompts] = useState<SystemPromptConfig>(
    DEFAULT_SYSTEM_PROMPTS_FALLBACK,
  );
  const [activePromptKey, setActivePromptKey] = useState<PromptScenarioKey>("quick_clean");

  const showToast = useCallback((msg: string) => {
    setNotice(msg);
    if (noticeTimerRef.current !== null) {
      window.clearTimeout(noticeTimerRef.current);
    }
    noticeTimerRef.current = window.setTimeout(() => {
      setNotice("");
      noticeTimerRef.current = null;
    }, 3000);
  }, []);

  const syncConfigInputs = useCallback((cfg: AppConfig) => {
    setDraftUrl(cfg.llm_base_url);
    setDraftModel(cfg.llm_model);
    setDraftLlmBin(cfg.llm_binary_path);
    setDraftLlmModelPath(cfg.llm_model_path);
    setDraftAsrDir(cfg.asr_model_dir);
    setDraftCustomMirror(cfg.custom_mirror_base ?? "");
    setDraftDelay(cfg.paste_restore_delay_ms);
    setDraftWeatherCity(cfg.weather_city ?? "");
    if (cfg.cloud_api) {
      setDraftCloudApi({
        ...DEFAULT_CLOUD_API,
        ...cfg.cloud_api,
        api_key: cfg.cloud_api.api_key === MASKED_KEY_SENTINEL ? "" : cfg.cloud_api.api_key,
      });
    }
    if (cfg.system_prompts) {
      setDraftPrompts({ ...DEFAULT_SYSTEM_PROMPTS_FALLBACK, ...cfg.system_prompts });
    }
  }, []);

  const refreshDevices = useCallback(async () => {
    const devs = await invoke<AudioDeviceInfo[]>("list_audio_devices").catch(() => []);
    setDevices(devs);
  }, []);

  const refreshMacPerm = useCallback(async () => {
    if (!IS_MAC) return;
    const perm = await invoke<MacosPermissionStatus>("check_macos_permissions").catch(() => null);
    if (perm) setMacPerm(perm);
  }, []);

  const loadDayDetail = useCallback(
    async (date: string, scopeOverride?: RecordScope) => {
      const targetScope = scopeOverride ?? historyScope;
      try {
        const detail = await invoke<DayReviewDetail>("get_day_review_detail", {
          date,
          scope: targetScope,
        });
        setDayDetail(detail);
        return detail;
      } catch {
        setDayDetail(null);
        return null;
      }
    },
    [historyScope],
  );

  const refreshPersonalMemory = useCallback(
    async (scopeOverride?: RecordScope) => {
      const targetScope = scopeOverride ?? historyScope;
      try {
        const mem = await invoke<PersonalMemoryStore>("get_personal_memory", {
          scope: targetScope,
        });
        setPersonalMemory(mem);
        setDraftStyleNotes(mem.style_profile.custom_notes || "");
        const appMap: Record<string, string> = {};
        for (const prof of mem.app_profiles) {
          appMap[prof.app_key] = prof.custom_instruction || "";
        }
        setEditingAppCustom(appMap);
        const projMap: Record<string, string> = {};
        for (const p of mem.project_memories) {
          projMap[p.id] = p.glossary.join(", ");
        }
        setEditingProjGlossary(projMap);
        return mem;
      } catch {
        setPersonalMemory(null);
        return null;
      }
    },
    [historyScope],
  );

  const refreshHistoryTimeline = useCallback(
    async (preferredDate?: string | null, scopeOverride?: RecordScope) => {
      const targetScope = scopeOverride ?? historyScope;
      try {
        const [nodes, wk] = await Promise.all([
          invoke<TimelineDayNode[]>("get_history_timeline", { scope: targetScope }),
          invoke<HistoryWorkerStatus>("get_history_worker_status").catch(() => null),
          refreshPersonalMemory(targetScope),
        ]);
        if (wk) setWorkerStatus(wk);
        setTimeline(nodes);
        const latestDate = nodes[0]?.date ?? null;
        const target =
          preferredDate && nodes.some((n) => n.date === preferredDate)
            ? preferredDate
            : latestDate;
        setSelectedDate(target);
        if (target) {
          const detail = await loadDayDetail(target, targetScope);
          if (target === latestDate) {
            setRecentEntries(detail?.entries.slice(-3).reverse() ?? []);
          } else if (latestDate) {
            const latestDetail = await invoke<DayReviewDetail>("get_day_review_detail", {
              date: latestDate,
              scope: targetScope,
            }).catch(() => null);
            setRecentEntries(latestDetail?.entries.slice(-3).reverse() ?? []);
          }
        } else {
          setDayDetail(null);
          setRecentEntries([]);
        }
      } catch {
        setTimeline([]);
        setDayDetail(null);
        setRecentEntries([]);
      }
    },
    [historyScope, loadDayDetail, refreshPersonalMemory],
  );

  const openLogsWithVaultGuard = useCallback(async () => {
    try {
      const [st, wk] = await Promise.all([
        invoke<VaultStatus>("get_vault_status"),
        invoke<HistoryWorkerStatus>("get_history_worker_status").catch(() => null),
      ]);
      setVaultStatus(st);
      if (wk) setWorkerStatus(wk);
      if (!st.initialized) {
        setPinModalMode("setup");
        return;
      }
      if (!st.unlocked) {
        setPinModalMode("unlock");
        return;
      }
      await refreshHistoryTimeline(selectedDate, historyScope);
    } catch {
      // keep locked view
    }
  }, [historyScope, refreshHistoryTimeline, selectedDate]);

  const refreshMeetingHistory = useCallback(
    async (scopeOverride?: RecordScope) => {
      const targetScope = scopeOverride ?? meetingScope;
      const list = await invoke<MeetingRecordSummary[]>("list_meeting_records", {
        scope: targetScope,
      }).catch(() => []);
      setMeetingHistory(list);
    },
    [meetingScope],
  );

  const refreshEngines = useCallback(async () => {
    const [devs, llm, asr, whisper] = await Promise.all([
      invoke<AudioDeviceInfo[]>("list_audio_devices").catch(() => []),
      invoke<LlmHealthStatus>("check_llm_health").catch(() => null),
      invoke<AsrModelStatus>("check_asr_status").catch(() => null),
      invoke<WhisperStatus>("check_whisper_status").catch(() => null),
    ]);
    setDevices(devs);
    if (llm) setLlmHealth(llm);
    if (asr) setAsrStatus(asr);
    if (whisper) setWhisperStatus(whisper);
  }, []);

  useEffect(() => {
    void invoke<AppSnapshot>("get_snapshot").then((snap) => {
      setSnapshot(snap);
      syncConfigInputs(snap.config);
      if (snap.meeting) setMeetingState(snap.meeting);
    });
    void refreshEngines();
    void invoke<VaultStatus>("get_vault_status")
      .then((st) => {
        setVaultStatus(st);
        if (st.unlocked) {
          void refreshMeetingHistory(meetingScope);
        } else {
          setMeetingHistory([]);
        }
      })
      .catch(() => {});
    void invoke<HistoryWorkerStatus>("get_history_worker_status")
      .then((wk) => setWorkerStatus(wk))
      .catch(() => {});
    void invoke<SystemPromptConfig>("get_default_system_prompts")
      .then((defs) => setDefaultPrompts(defs))
      .catch(() => {});
    if (IS_MAC) {
      void refreshMacPerm();
    }

    const unlistenSnap = listen<AppSnapshot>("state-changed", (event) => {
      setSnapshot(event.payload);
      syncConfigInputs(event.payload.config);
      if (event.payload.meeting) {
        setMeetingState(event.payload.meeting);
      }
    });
    const unlistenMeeting = listen<MeetingLiveState>("meeting-updated", (event) => {
      setMeetingState(event.payload);
      if (event.payload.status === "completed") {
        const targetScope: RecordScope =
          snapshot?.config.engine_source === "cloud" &&
          snapshot?.config.cloud_privacy_acknowledged &&
          snapshot?.config.cloud_api?.api_key?.trim()
            ? "cloud"
            : "local";
        void refreshMeetingHistory(targetScope);
      }
    });
    const unlistenMeetingTick = listen<{ elapsed_sec: number }>("meeting-tick", (event) => {
      setMeetingState((prev) =>
        prev ? { ...prev, elapsed_sec: event.payload.elapsed_sec } : prev,
      );
    });
    const unlistenLevel = listen<number>("audio-level", (event) => {
      setAudioLevel(event.payload);
    });
    const unlistenVaultLocked = listen("vault-locked", () => {
      setVaultStatus((prev) => (prev ? { ...prev, unlocked: false } : prev));
      setTimeline([]);
      setSelectedDate(null);
      setDayDetail(null);
      setRecentEntries([]);
      setHoveredDate(null);
      setPersonalMemory(null);
      setEditingEntryId(null);
      setMeetingHistory([]);
      setMeetingState((prev) => (prev ? { ...prev, current_record: null } : prev));
    });
    const unlistenMemoryUpdated = listen<RecordScope>("personal-memory-updated", (event) => {
      if (event.payload === historyScope) {
        void refreshPersonalMemory(historyScope);
      }
    });
    const unlistenHistoryUpdated = listen<string>("history-projects-updated", (event) => {
      void invoke<VaultStatus>("get_vault_status")
        .then((st) => {
          setVaultStatus(st);
          if (st.unlocked) {
            void refreshHistoryTimeline(event.payload || selectedDate);
          }
        })
        .catch(() => {});
    });
    const unlistenWorkerStatus = listen<HistoryWorkerStatus>("history-worker-status", (event) => {
      setWorkerStatus(event.payload);
    });
    const unlistenWhisperProgress = listen<WhisperDownloadProgress>(
      "whisper-download-progress",
      (event) => {
        const prog = event.payload;
        setWhisperProgress(prog);
        if (prog.finished) {
          setWhisperInstalling(false);
          void refreshEngines();
          showToast(wt.toasts.whisperInstalled);
        } else if (prog.failed) {
          setWhisperInstalling(false);
          showToast(wt.toasts.whisperInstallFailed(prog.error_message || prog.detail));
        }
      },
    );
    const unlistenQwen3Progress = listen<Qwen3AsrDownloadProgress>(
      "qwen3-asr-download-progress",
      (event) => {
        const prog = event.payload;
        setQwen3Progress(prog);
        if (prog.finished) {
          setQwen3InstallingVariant(null);
          void refreshEngines();
          showToast(wt.toasts.qwen3Installed(prog.variant));
        } else if (prog.failed) {
          setQwen3InstallingVariant(null);
          showToast(wt.toasts.qwen3InstallFailed(prog.error_message || prog.detail));
        }
      },
    );

    return () => {
      void unlistenSnap.then((fn) => fn());
      void unlistenMeeting.then((fn) => fn());
      void unlistenMeetingTick.then((fn) => fn());
      void unlistenLevel.then((fn) => fn());
      void unlistenVaultLocked.then((fn) => fn());
      void unlistenHistoryUpdated.then((fn) => fn());
      void unlistenMemoryUpdated.then((fn) => fn());
      void unlistenWorkerStatus.then((fn) => fn());
      void unlistenWhisperProgress.then((fn) => fn());
      void unlistenQwen3Progress.then((fn) => fn());
      if (noticeTimerRef.current !== null) {
        window.clearTimeout(noticeTimerRef.current);
      }
      if (highlightTimerRef.current !== null) {
        window.clearTimeout(highlightTimerRef.current);
      }
    };
  }, [refreshEngines, refreshHistoryTimeline, refreshMacPerm, refreshMeetingHistory, refreshPersonalMemory, selectedDate, syncConfigInputs, historyScope]);

  const macPermIncomplete =
    IS_MAC &&
    (!macPerm ||
      !macPerm.accessibility_trusted ||
      !macPerm.input_monitoring_granted ||
      !macPerm.hotkey_hook_active ||
      macPerm.microphone_status !== "authorized");

  useEffect(() => {
    if (!IS_MAC) return;
    const onFocus = () => {
      void refreshMacPerm();
    };
    window.addEventListener("focus", onFocus);
    let intervalId: number | null = null;
    if (macPermIncomplete) {
      intervalId = window.setInterval(() => {
        void refreshMacPerm();
      }, 2000);
    }
    return () => {
      window.removeEventListener("focus", onFocus);
      if (intervalId !== null) {
        window.clearInterval(intervalId);
      }
    };
  }, [macPermIncomplete, refreshMacPerm]);

  useEffect(() => {
    if (snapshot?.phase !== "polishing") return;
    const pollId = window.setInterval(() => {
      void invoke<AppSnapshot>("get_snapshot")
        .then((s) => setSnapshot(s))
        .catch(() => {});
    }, 1500);
    return () => {
      window.clearInterval(pollId);
    };
  }, [snapshot?.phase]);

  const handleCopyDiagnostics = useCallback(() => {
    void invoke<string>("get_recent_startup_log")
      .then((text) => navigator.clipboard.writeText(text))
      .then(() => {
        showToast(wt.voice.diagCopiedToast);
      })
      .catch((err) => {
        showToast(String(err));
      });
  }, [showToast, wt.voice.diagCopiedToast]);

  const engineSource: EngineSource = snapshot?.config.engine_source ?? "local";
  const isCloudEngine = engineSource === "cloud";
  const cloudKeyEncrypted = Boolean(snapshot?.cloud_api_key_encrypted);
  const cloudHasKey = Boolean(
    cloudKeyEncrypted ||
      (snapshot?.config.cloud_api?.api_key?.trim() &&
        snapshot.config.cloud_api.api_key.trim() !== MASKED_KEY_SENTINEL),
  );
  const effectiveCloudApiKey =
    draftCloudApi.api_key.trim() || (cloudKeyEncrypted ? MASKED_KEY_SENTINEL : "");
  const llmOnline = isCloudEngine
    ? cloudHasKey
    : Boolean(llmHealth?.reachable || snapshot?.llm_ready);
  const asrEngineMode: AsrEngineMode = snapshot?.config.asr_engine_mode ?? "sense_voice";
  const whisperOnline = Boolean(whisperStatus?.server_reachable || snapshot?.whisper_ready);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void invoke<DetectedCloudEndpoint>("detect_cloud_api_config", {
        apiKey: effectiveCloudApiKey,
        baseUrl: draftCloudApi.base_url,
        apiFormat: draftCloudApi.api_format,
        model: draftCloudApi.model,
      })
        .then((res) => setDetectedCloud(res))
        .catch(() => {});
    }, 120);
    return () => window.clearTimeout(timer);
  }, [effectiveCloudApiKey, draftCloudApi.base_url, draftCloudApi.api_format, draftCloudApi.model]);

  useEffect(() => {
    if (isCloudEngine || !snapshot?.llm_server_running || llmOnline) return;
    const timer = window.setInterval(() => {
      void invoke<LlmHealthStatus>("check_llm_health")
        .then((status) => {
          setLlmHealth(status);
        })
        .catch(() => {});
    }, 1000);
    return () => {
      window.clearInterval(timer);
    };
  }, [snapshot?.llm_server_running, llmOnline]);

  useEffect(() => {
    if (tab !== "appearance" || typeof window === "undefined") return;
    setPreviewTick(0);
    const seq = APPEARANCE_PREVIEW_SEQUENCES[previewStage];
    if (seq.length <= 1) return;

    let rafId: number | null = null;
    let idx = 0;
    let elapsed = 0;
    let lastTs = performance.now();

    const step = (now: number) => {
      if (document.hidden) {
        rafId = null;
        return;
      }
      const dt = Math.min(100, Math.max(0, now - lastTs));
      lastTs = now;
      elapsed += dt;

      const curDur = seq[idx % seq.length]?.ms ?? 1000;
      if (curDur > 0 && elapsed >= curDur) {
        elapsed = elapsed % curDur;
        idx = (idx + 1) % seq.length;
        setPreviewTick(idx);
      }

      rafId = window.requestAnimationFrame(step);
    };

    const start = () => {
      if (rafId !== null || document.hidden) return;
      lastTs = performance.now();
      rafId = window.requestAnimationFrame(step);
    };

    const onVisibility = () => {
      if (document.hidden) {
        if (rafId !== null) {
          window.cancelAnimationFrame(rafId);
          rafId = null;
        }
      } else {
        start();
      }
    };

    start();
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [tab, previewStage]);

  const persistConfigPatch = useCallback(
    async (patch: Partial<AppConfig>, toastMsg?: string) => {
      if (!snapshot) return;
      const next: AppConfig = { ...snapshot.config, ...patch };
      try {
        await invoke("update_config", { config: next });
        if (toastMsg) showToast(toastMsg);
      } catch (err) {
        showToast(wt.toasts.saveFailed(String(err)));
      }
    },
    [snapshot, showToast, wt.toasts],
  );

  const persistConfigPatchRef = useRef(persistConfigPatch);
  persistConfigPatchRef.current = persistConfigPatch;
  const showToastRef = useRef(showToast);
  showToastRef.current = showToast;
  const toastsRef = useRef(wt.toasts);
  toastsRef.current = wt.toasts;
  const resolvedLangRef = useRef(resolvedLang);
  resolvedLangRef.current = resolvedLang;

  const requestCloudActivation = useCallback(
    (action: (privacyPatch: Partial<AppConfig>) => Promise<void>) => {
      if (snapshot?.config.cloud_privacy_acknowledged) {
        void action({});
        return;
      }
      pendingCloudActionRef.current = action;
      setCloudConsentHotwords(Boolean(snapshot?.config.cloud_hotwords_authorized));
      setCloudConsentCountdown(10);
      setCloudConsentOpen(true);
    },
    [snapshot?.config.cloud_hotwords_authorized, snapshot?.config.cloud_privacy_acknowledged],
  );

  useEffect(() => {
    if (!cloudConsentOpen || cloudConsentCountdown <= 0) return;
    const timer = window.setTimeout(() => {
      setCloudConsentCountdown((sec) => Math.max(0, sec - 1));
    }, 1000);
    return () => window.clearTimeout(timer);
  }, [cloudConsentOpen, cloudConsentCountdown]);

  useEffect(() => {
    if (!privacyPopoverOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (
        privacyPopoverRef.current &&
        !privacyPopoverRef.current.contains(e.target as Node)
      ) {
        setPrivacyPopoverOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    return () => window.removeEventListener("mousedown", onPointerDown);
  }, [privacyPopoverOpen]);

  useEffect(() => {
    if (!voiceModeOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (voiceModeRef.current && !voiceModeRef.current.contains(e.target as Node)) {
        setVoiceModeOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    return () => window.removeEventListener("mousedown", onPointerDown);
  }, [voiceModeOpen]);

  useEffect(() => {
    if (tab !== "logs") return;
    const el = timelineCardRef.current;
    if (!el || timeline.length <= 1) return;

    const orderedDates = [...timeline].reverse().map((n) => n.date);
    const onWheel = (e: WheelEvent) => {
      const delta = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      if (delta === 0) return;
      e.preventDefault();
      const now = performance.now();
      if (now - wheelLockRef.current < 115) return;
      wheelLockRef.current = now;

      const curIdx = selectedDate ? orderedDates.indexOf(selectedDate) : orderedDates.length - 1;
      const baseIdx = curIdx >= 0 ? curIdx : orderedDates.length - 1;
      const nextIdx =
        delta > 0
          ? Math.min(orderedDates.length - 1, baseIdx + 1)
          : Math.max(0, baseIdx - 1);
      const nextDate = orderedDates[nextIdx];
      if (!nextDate || nextDate === selectedDate) return;

      setSelectedDate(nextDate);
      void loadDayDetail(nextDate, historyScope);
      window.requestAnimationFrame(() => {
        timelineNodeRefs.current[nextDate]?.scrollIntoView({
          behavior: "smooth",
          inline: "center",
          block: "nearest",
        });
      });
    };

    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [tab, timeline, selectedDate, historyScope, loadDayDetail]);

  const orderedTimeline = timeline.length > 0 ? [...timeline].reverse() : [];
  const hoveredTimelineIdx =
    tab === "logs" && hoveredDate
      ? orderedTimeline.findIndex((n) => n.date === hoveredDate)
      : -1;
  const hoveredTimelineNode =
    hoveredTimelineIdx >= 0 ? orderedTimeline[hoveredTimelineIdx] : null;
  const hoveredTimelinePreferTop = hoveredTimelineIdx % 2 === 0;

  useEffect(() => {
    if (tab !== "logs") {
      setHoveredDate(null);
    }
  }, [tab]);

  const updateTimelineBubblePos = useCallback(() => {
    if (!hoveredTimelineNode) {
      setHoveredBubblePos(null);
      return;
    }
    const anchorEl = timelineBtnRefs.current[hoveredTimelineNode.date];
    const bubbleEl = timelineBubbleRef.current;
    if (!anchorEl || !bubbleEl) return;

    const anchorRect = anchorEl.getBoundingClientRect();
    const trackRect = timelineTrackRef.current?.getBoundingClientRect();
    if (
      trackRect &&
      (anchorRect.right < trackRect.left + 4 || anchorRect.left > trackRect.right - 4)
    ) {
      setHoveredDate(null);
      return;
    }

    const bubbleWidth = bubbleEl.offsetWidth || bubbleEl.getBoundingClientRect().width;
    const bubbleHeight = bubbleEl.offsetHeight || bubbleEl.getBoundingClientRect().height;
    if (bubbleWidth <= 0 || bubbleHeight <= 0) return;

    const viewportW = window.innerWidth;
    const viewportH = window.innerHeight;
    const cardRect = timelineCardRef.current?.getBoundingClientRect();

    let minX = cardRect ? Math.max(12, cardRect.left + 4) : 12;
    let maxX = cardRect ? Math.min(viewportW - 12, cardRect.right - 4) : viewportW - 12;
    if (maxX - minX < bubbleWidth) {
      minX = 12;
      maxX = viewportW - 12;
    }

    const anchorCenterX = anchorRect.left + anchorRect.width / 2;
    const rawLeft = anchorCenterX - bubbleWidth / 2;
    const left = Math.max(minX, Math.min(rawLeft, maxX - bubbleWidth));
    const arrowLeft = Math.max(16, Math.min(anchorCenterX - left, bubbleWidth - 16));

    const gap = 10;
    const topBound = 42;
    const bottomBound = viewportH - 12;
    const spaceAbove = anchorRect.top - topBound;
    const spaceBelow = bottomBound - anchorRect.bottom;
    const needed = bubbleHeight + gap;

    const placement: "top" | "bottom" = hoveredTimelinePreferTop
      ? spaceAbove >= needed || spaceAbove >= spaceBelow
        ? "top"
        : "bottom"
      : spaceBelow >= needed || spaceBelow >= spaceAbove
        ? "bottom"
        : "top";

    let top =
      placement === "top"
        ? anchorRect.top - bubbleHeight - gap
        : anchorRect.bottom + gap;
    top = Math.max(topBound, Math.min(top, bottomBound - bubbleHeight));

    setHoveredBubblePos({
      date: hoveredTimelineNode.date,
      left: Math.round(left),
      top: Math.round(top),
      placement,
      arrowLeft: Math.round(arrowLeft),
    });
  }, [hoveredTimelineNode, hoveredTimelinePreferTop]);

  useLayoutEffect(() => {
    if (!hoveredTimelineNode) {
      setHoveredBubblePos(null);
      return;
    }
    updateTimelineBubblePos();
  }, [hoveredTimelineNode, updateTimelineBubblePos]);

  useEffect(() => {
    if (!hoveredTimelineNode) return;
    const onReposition = () => updateTimelineBubblePos();
    window.addEventListener("scroll", onReposition, true);
    window.addEventListener("resize", onReposition);
    return () => {
      window.removeEventListener("scroll", onReposition, true);
      window.removeEventListener("resize", onReposition);
    };
  }, [hoveredTimelineNode, updateTimelineBubblePos]);

  useEffect(() => {
    if (!recordingTarget) {
      setRecordingPreview([]);
      return;
    }
    let finished = false;
    let peakMods: string[] = [];
    const heldMods = new Set<string>();
    pendingSoloModRef.current = null;
    setRecordingPreview([]);
    void invoke("set_hotkey_capture_mode", { enabled: true });

    const canonicalModList = (keys: Iterable<string>, excludeGroup?: string): string[] => {
      const order = ["Ctrl", "Alt", "Shift", "Win"];
      const keyArr = Array.from(keys);
      return order.filter((g) => g !== excludeGroup && keyArr.some((k) => MODIFIER_KEY_TO_GROUP[k] === g));
    };

    const finishRecording = (binding: HotkeyBinding | null) => {
      if (finished) return;
      finished = true;
      const target = recordingTarget;
      setRecordingTarget(null);
      setRecordingPreview([]);
      pendingSoloModRef.current = null;
      void invoke("set_hotkey_capture_mode", { enabled: false });
      if (!binding) return;

      const patch: Partial<AppConfig> =
        target === "toggle"
          ? { toggle_hotkey: binding }
          : target === "hold"
            ? { quick_hotkey: binding }
            : target === "meeting_offline"
              ? { meeting_offline_hotkey: binding }
              : target === "meeting_online"
                ? { meeting_online_hotkey: binding }
                : { review_hotkey: binding };

      void persistConfigPatchRef.current(
        patch,
        toastsRef.current.hotkeyUpdated(
          formatHotkeyLocalized(binding, resolvedLangRef.current, IS_MAC),
        ),
      );
    };

    const unlistenCaptured = listen<HotkeyBinding>("hotkey-captured", (ev) => {
      finishRecording(ev.payload);
    });
    const unlistenPreview = listen<string[]>("hotkey-capture-preview", (ev) => {
      if (!finished) {
        setRecordingPreview(Array.isArray(ev.payload) ? ev.payload : []);
      }
    });
    const unlistenCancelled = listen("hotkey-capture-cancelled", () => {
      if (finished) return;
      finishRecording(null);
      showToastRef.current(toastsRef.current.hotkeyCancelled);
    });

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (e.repeat || !e.code || e.key === "Process") {
        return;
      }

      if (e.code === "Escape") {
        finishRecording(null);
        showToastRef.current(toastsRef.current.hotkeyCancelled);
        return;
      }

      const canonicalKey = normalizeBrowserKeyCode(e.code);
      if (MODIFIER_KEYS.has(canonicalKey)) {
        heldMods.add(canonicalKey);
        if (!peakMods.includes(canonicalKey)) {
          peakMods.push(canonicalKey);
        }
        pendingSoloModRef.current = peakMods[0] ?? canonicalKey;
        setRecordingPreview(canonicalModList(heldMods));
        return;
      }

      pendingSoloModRef.current = null;
      const groups = new Set<string>(canonicalModList(heldMods));
      if (e.ctrlKey) groups.add("Ctrl");
      if (e.altKey) groups.add("Alt");
      if (e.shiftKey) groups.add("Shift");
      if (e.metaKey) groups.add("Win");
      const modifiers = ["Ctrl", "Alt", "Shift", "Win"].filter((g) => groups.has(g));

      finishRecording({ modifiers, key: canonicalKey });
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (!e.code) return;
      const canonicalKey = normalizeBrowserKeyCode(e.code);
      if (!MODIFIER_KEYS.has(canonicalKey)) return;

      heldMods.delete(canonicalKey);
      if (peakMods.length >= 2) {
        const lastKey = peakMods[peakMods.length - 1];
        const excludeGroup = MODIFIER_KEY_TO_GROUP[lastKey];
        const modifiers = canonicalModList(peakMods, excludeGroup);
        peakMods = [];
        e.preventDefault();
        e.stopPropagation();
        finishRecording({ modifiers, key: lastKey });
        return;
      }
      if (peakMods.length === 1 && heldMods.size === 0) {
        const soloKey = peakMods[0];
        peakMods = [];
        e.preventDefault();
        e.stopPropagation();
        finishRecording({ modifiers: [], key: soloKey });
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      void unlistenCaptured.then((fn) => fn()).catch(() => {});
      void unlistenPreview.then((fn) => fn()).catch(() => {});
      void unlistenCancelled.then((fn) => fn()).catch(() => {});
      if (!finished) {
        void invoke("set_hotkey_capture_mode", { enabled: false });
      }
    };
  }, [recordingTarget]);

  const cfg = snapshot?.config;

  const handleAddHotword = async () => {
    const word = newHotword.trim();
    if (!word || !cfg) return;
    if (cfg.hotwords.includes(word)) {
      setNewHotword("");
      return;
    }
    setNewHotword("");
    await persistConfigPatch({ hotwords: [...cfg.hotwords, word] }, wt.toasts.hotwordAdded(word));
  };

  const handleRemoveHotword = async (word: string) => {
    if (!cfg) return;
    await persistConfigPatch({
      hotwords: cfg.hotwords.filter((w) => w !== word),
    });
  };

  const handleAddSnippet = async () => {
    const trigger = newSnippetTrigger.trim();
    const content = newSnippetContent.trim();
    if (!trigger || !content || !cfg) {
      showToast(wt.toasts.needSnippetFields);
      return;
    }
    const next: VoiceSnippet[] = [
      ...cfg.snippets.filter((s) => s.trigger !== trigger),
      { trigger, content, enabled: true },
    ];
    setNewSnippetTrigger("");
    setNewSnippetContent("");
    await persistConfigPatch({ snippets: next }, wt.toasts.snippetAdded(trigger));
  };

  const handleToggleSnippet = async (trigger: string) => {
    if (!cfg) return;
    const next = cfg.snippets.map((s) =>
      s.trigger === trigger ? { ...s, enabled: !s.enabled } : s,
    );
    await persistConfigPatch({ snippets: next });
  };

  const handleRemoveSnippet = async (trigger: string) => {
    if (!cfg) return;
    const next = cfg.snippets.filter((s) => s.trigger !== trigger);
    await persistConfigPatch({ snippets: next });
  };

  const triggerGlossaryImport = (target: GlossaryImportTarget) => {
    importTargetRef.current = target;
    if (glossaryFileInputRef.current) {
      glossaryFileInputRef.current.value = "";
      glossaryFileInputRef.current.click();
    }
  };

  const handleGlossaryFileSelected = async (
    e: React.ChangeEvent<HTMLInputElement>,
  ) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    try {
      const content = await file.text();
      const res = await invoke<GlossaryImportResult>("import_glossary_text", {
        content,
        target: importTargetRef.current,
        replaceExisting: false,
      });
      const parts: string[] = [];
      if (res.added_hotwords > 0) parts.push(wt.toasts.importAddedHotwords(res.added_hotwords));
      if (res.skipped_hotwords > 0) parts.push(wt.toasts.importSkippedHotwords(res.skipped_hotwords));
      if (res.added_snippets > 0) parts.push(wt.toasts.importAddedSnippets(res.added_snippets));
      if (res.updated_snippets > 0) parts.push(wt.toasts.importUpdatedSnippets(res.updated_snippets));
      if (parts.length === 0) {
        showToast(wt.toasts.importEmpty);
      } else {
        showToast(wt.toasts.importDone(parts.join(resolvedLang === "zh" ? "，" : ", ")));
      }
    } catch (err) {
      showToast(wt.toasts.importFailed(String(err)));
    }
  };

  const handleExportGlossaryMd = async () => {
    try {
      const md = await invoke<string>("export_glossary_markdown");
      const blob = new Blob([md], { type: "text/markdown;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "shion-type-glossary.md";
      document.body.appendChild(link);
      link.click();
      link.remove();
      URL.revokeObjectURL(url);
      showToast(wt.toasts.exportedMd);
    } catch (err) {
      showToast(wt.toasts.exportFailed(String(err)));
    }
  };

  const engineDotClass = llmOnline ? "ok" : snapshot?.llm_server_running ? "warn" : "err";

  const navItems: Array<{ id: NavTab; label: string }> = [
    { id: "voice", label: wt.nav.voice },
    { id: "meeting", label: wt.nav.meeting },
    { id: "engine", label: wt.nav.engine },
    { id: "logs", label: wt.nav.logs },
    { id: "snippets", label: wt.nav.snippets },
    { id: "prompts", label: wt.nav.prompts },
    { id: "appearance", label: wt.nav.appearance },
  ];

  const isMeetingRecording = meetingState?.status === "recording";
  const isMeetingProcessing =
    meetingState?.status === "downloading_models" ||
    meetingState?.status === "diarizing" ||
    meetingState?.status === "transcribing" ||
    meetingState?.status === "summarizing";
  const activeMeetingRec = meetingState?.current_record ?? null;

  const meetingSpeakers = activeMeetingRec
    ? Array.from(
        new Map(
          activeMeetingRec.utterances.map((u) => [u.speaker_id, u.speaker_label]),
        ).entries(),
      )
    : [];

  const renderKeyPill = (target: RecordTarget, binding: HotkeyBinding | null | undefined) => {
    const isRec = recordingTarget === target;
    const hasBinding = Boolean(binding && binding.key);
    return (
      <div
        className={`wx-keypill ${isRec ? "recording" : ""} ${!hasBinding && !isRec ? "empty" : ""}`}
        onClick={() => setRecordingTarget(target)}
        title={wt.keyPillTooltip}
      >
        <span>
          {isRec
            ? recordingPreview.length > 0
              ? `${recordingPreview
                  .map((m) => formatModifierLabelLocalized(m, resolvedLang, IS_MAC))
                  .join(" ")} + ...`
              : wt.keyPillRecording
            : formatHotkeyLocalized(binding, resolvedLang, IS_MAC)}
        </span>
        {hasBinding && !isRec && (
          <button
            type="button"
            className="wx-keypill-clear"
            aria-label={wt.keyPillClearAria}
            onClick={(e) => {
              e.stopPropagation();
              const patch: Partial<AppConfig> =
                target === "toggle"
                  ? { toggle_hotkey: null }
                  : target === "hold"
                    ? { quick_hotkey: null }
                    : target === "meeting_offline"
                      ? { meeting_offline_hotkey: null }
                      : target === "meeting_online"
                        ? { meeting_online_hotkey: null }
                        : { review_hotkey: null };
              void persistConfigPatch(patch, wt.toasts.hotkeyCleared);
            }}
          >
            ×
          </button>
        )}
      </div>
    );
  };

  return (
    <div className="wx-shell">
      <aside className="wx-sidebar">
        <div className="wx-brand" data-tauri-drag-region>
          <img
            src={SHION_AVATAR}
            alt="Shion"
            className="wx-brand-avatar"
            data-tauri-drag-region
          />
          <span className="wx-brand-name" data-tauri-drag-region>
            ShionType
          </span>
        </div>

        <nav className="wx-nav">
          {navItems.map((item) => (
            <button
              key={item.id}
              type="button"
              className={`wx-nav-item ${tab === item.id ? "active" : ""}`}
              onClick={() => {
                setTab(item.id);
                if (item.id === "logs") void openLogsWithVaultGuard();
                if (item.id === "meeting") {
                  void invoke<VaultStatus>("get_vault_status")
                    .then((st) => {
                      setVaultStatus(st);
                      if (st.unlocked) {
                        void refreshMeetingHistory(meetingScope);
                      } else {
                        setMeetingHistory([]);
                      }
                    })
                    .catch(() => {});
                }
                if (item.id === "voice" || item.id === "engine") void refreshEngines();
              }}
            >
              <NavIcon tab={item.id} />
              <span className="wx-nav-label">{item.label}</span>
              {item.id === "meeting" && (isMeetingRecording || isMeetingProcessing) && (
                <span className={`wx-status-dot ${isMeetingRecording ? "err" : "warn"}`} />
              )}
              {item.id === "engine" && tab !== "engine" && (
                <span className={`wx-status-dot ${engineDotClass}`} />
              )}
            </button>
          ))}
        </nav>

        <div className="wx-sidefoot">
          {onOpenSetupWizard && (
            <button
              type="button"
              className="wx-nav-item"
              onClick={() => onOpenSetupWizard()}
            >
              <AppIcon name="settings" size={17} />
              <span className="wx-nav-label">{wt.nav.wizardShortcut}</span>
            </button>
          )}
          <div className="wx-sidefoot-divider" />
          <div className="wx-sidefoot-status">
            <span
              className={`wx-led ${llmOnline ? "" : snapshot?.llm_server_running && !isCloudEngine ? "warn" : "off"}`}
            />
            <span>
              {isCloudEngine
                ? llmOnline
                  ? wt.nav.statusCloudReady
                  : wt.nav.statusStandby
                : llmOnline
                  ? wt.nav.statusLocalRunning
                  : wt.nav.statusStandby}
            </span>
          </div>
        </div>
      </aside>

      <div className="wx-main">
        <div className="wx-titlebar" data-tauri-drag-region>
          <div className="wx-privacy-wrap" ref={privacyPopoverRef}>
            <button
              type="button"
              className={`wx-privacy-icon-btn ${
                !vaultStatus?.initialized
                  ? ""
                  : vaultStatus.unlocked
                    ? "unlocked"
                    : "locked"
              }`}
              title={`${wt.privacyPopover.title} · ${
                !vaultStatus?.initialized
                  ? wt.privacyPopover.unsetStatus
                  : vaultStatus.unlocked
                    ? wt.privacyPopover.unlockedStatus
                    : wt.privacyPopover.lockedStatus
              }`}
              aria-label={wt.privacyPopover.title}
              onClick={() => setPrivacyPopoverOpen((prev) => !prev)}
            >
              <AppIcon
                name={
                  !vaultStatus?.initialized
                    ? "shield"
                    : vaultStatus.unlocked
                      ? "unlock"
                      : "lock"
                }
                size={15}
              />
              <span className="wx-privacy-dot" />
            </button>

            {privacyPopoverOpen && (
              <div className="wx-privacy-popover">
                <div className="wx-privacy-popover-head">
                  <span>{wt.privacyPopover.title}</span>
                  <AppIcon
                    name={
                      !vaultStatus?.initialized
                        ? "shield"
                        : vaultStatus.unlocked
                          ? "unlock"
                          : "lock"
                    }
                    size={15}
                  />
                </div>
                <div
                  className={`wx-privacy-popover-status ${
                    vaultStatus?.unlocked ? "unlocked" : ""
                  }`}
                >
                  {!vaultStatus?.initialized
                    ? wt.privacyPopover.unsetStatus
                    : vaultStatus.unlocked
                      ? wt.privacyPopover.unlockedStatus
                      : wt.privacyPopover.lockedStatus}
                </div>
                <div className="wx-privacy-popover-note">{wt.privacyPopover.sharedNote}</div>
                <div className="wx-privacy-popover-actions">
                  {!vaultStatus?.initialized ? (
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={() => {
                        setPrivacyPopoverOpen(false);
                        setPinModalMode("setup");
                      }}
                    >
                      {wt.privacyPopover.setupPinBtn}
                    </button>
                  ) : !vaultStatus.unlocked ? (
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={() => {
                        setPrivacyPopoverOpen(false);
                        setPinModalMode("unlock");
                      }}
                    >
                      {wt.privacyPopover.unlockBtn}
                    </button>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="wx-btn primary"
                        onClick={() => {
                          setPrivacyPopoverOpen(false);
                          void invoke<VaultStatus>("lock_vault")
                            .then((st) => {
                              setVaultStatus(st);
                              setTimeline([]);
                              setDayDetail(null);
                              setMeetingHistory([]);
                              setMeetingState((prev) =>
                                prev ? { ...prev, current_record: null } : prev,
                              );
                            })
                            .catch(() => {});
                        }}
                      >
                        {wt.privacyPopover.lockNowBtn}
                      </button>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => {
                          setPrivacyPopoverOpen(false);
                          setPinModalMode("change");
                        }}
                      >
                        {wt.privacyPopover.changePinBtn}
                      </button>
                    </>
                  )}
                </div>
              </div>
            )}
          </div>
          <span
            className="wx-version-badge"
            data-tauri-drag-region
            title={`ShionType v${pkg.displayVersion || pkg.version}`}
          >
            v{pkg.displayVersion || pkg.version}
          </span>
          <button
            type="button"
            className="wx-win-btn"
            aria-label={wt.winMinimize}
            onClick={() => void invoke("minimize_main_window")}
          >
            <AppIcon name="minimize" size={13} />
          </button>
          <button
            type="button"
            className="wx-win-btn close"
            aria-label={wt.winHideToTray}
            title={wt.winHideTooltip}
            onClick={() => void invoke("hide_main_window")}
          >
            <AppIcon name="close" size={13} />
          </button>
        </div>

        <div className="wx-scroll">
          <div className="wx-container">
            {tab === "voice" && cfg && (() => {
              const activeVoiceTemplate: PolishTemplate = cfg.polish_template ?? "auto";
              const activeTemplateMeta =
                wt.templates.find((item) => item.value === activeVoiceTemplate) ?? wt.templates[0];
              return (
              <>
                <h1 className="wx-page-title">{wt.voice.title}</h1>

                <div className="shion-hero">
                  <div className="shion-hero-bg" aria-hidden="true" />
                  <div className="shion-hero-content">
                    <div className="shion-hero-title-row">
                      <h2 className="shion-hero-title">{wt.voice.heroTitle}</h2>
                      <div className="voice-mode-wrap" ref={voiceModeRef}>
                        <button
                          type="button"
                          className={`voice-mode-pill ${voiceModeOpen ? "open" : ""}`}
                          onClick={() => setVoiceModeOpen((v) => !v)}
                          title={activeTemplateMeta?.hint ?? ""}
                        >
                          <AppIcon name="spark" size={13} />
                          <span>{activeTemplateMeta?.label ?? wt.templates[0]?.label}</span>
                          <span className="voice-mode-caret" aria-hidden="true">▾</span>
                        </button>
                        {voiceModeOpen && (
                          <div className="voice-mode-popover" role="menu">
                            {wt.templates.map((item) => {
                              const selected = activeVoiceTemplate === item.value;
                              return (
                                <button
                                  key={item.value}
                                  type="button"
                                  role="menuitemradio"
                                  aria-checked={selected}
                                  className={`voice-mode-option ${selected ? "active" : ""}`}
                                  onClick={() => {
                                    setVoiceModeOpen(false);
                                    void persistConfigPatch(
                                      { polish_template: item.value },
                                      wt.voiceModeUpdated(item.label),
                                    );
                                  }}
                                >
                                  <div className="voice-mode-option-top">
                                    <span className="voice-mode-option-label">{item.label}</span>
                                    {selected && <AppIcon name="check" size={13} />}
                                  </div>
                                  <div className="voice-mode-option-hint">{item.hint}</div>
                                </button>
                              );
                            })}
                          </div>
                        )}
                      </div>
                    </div>
                    <div className="shion-hero-kbd-row">
                      <button
                        type="button"
                        className="shion-kbd"
                        onClick={() => setRecordingTarget("hold")}
                        title={wt.keyPillTooltip}
                      >
                        <AppIcon name="keyboard" size={14} />
                        <span>{formatHotkeyLocalized(cfg.quick_hotkey, resolvedLang, IS_MAC)}</span>
                      </button>
                      <button
                        type="button"
                        className="shion-kbd"
                        onClick={() => setRecordingTarget("toggle")}
                        title={wt.keyPillTooltip}
                      >
                        <AppIcon name="wave" size={14} />
                        <span>{formatHotkeyLocalized(cfg.toggle_hotkey, resolvedLang, IS_MAC)}</span>
                      </button>
                    </div>
                  </div>
                  <AppIcon name="spark" size={20} className="shion-hero-spark" />
                  <ShionAnimatedHero
                    scenario="voice"
                    liveState={
                      snapshot?.phase === "listening"
                        ? "listening"
                        : snapshot?.phase === "polishing"
                          ? "polishing"
                          : "idle"
                    }
                  />
                </div>

                {macPerm?.is_macos &&
                  (!macPerm.accessibility_trusted ||
                    !macPerm.input_monitoring_granted ||
                    !macPerm.hotkey_hook_active ||
                    macPerm.microphone_status !== "authorized") && (
                    <div className="wx-card">
                      <div className="wx-row">
                        <div className="wx-row-text">
                          <div className="wx-row-title">{wt.voice.macPermTitle}</div>
                          <div className="wx-row-desc">{wt.voice.macPermDesc}</div>
                          <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 6 }}>
                            <span
                              className={`wx-badge ${macPerm.microphone_status === "authorized" ? "ok" : ""}`}
                            >
                              {wt.voice.macMicLabel}:{" "}
                              {macPerm.microphone_status === "authorized"
                                ? `✓ ${wt.voice.macMicAuthorized}`
                                : macPerm.microphone_status === "not_determined"
                                  ? `✕ ${wt.voice.macMicNotDetermined}`
                                  : `✕ ${wt.voice.macMicDenied}`}
                            </span>
                            <span className={`wx-badge ${macPerm.accessibility_trusted ? "ok" : ""}`}>
                              {msg.setup.macAccessibility}: {macPerm.accessibility_trusted ? "✓" : "✕"}
                            </span>
                            <span className={`wx-badge ${macPerm.input_monitoring_granted ? "ok" : ""}`}>
                              {msg.setup.macInputMonitoring}: {macPerm.input_monitoring_granted ? "✓" : "✕"}
                            </span>
                            <span className={`wx-badge ${macPerm.hotkey_hook_active ? "ok" : ""}`}>
                              {!macPerm.hotkey_hook_active
                                ? wt.voice.macPermHookPending
                                : macPerm.hotkey_hook_mode.startsWith("listen_only")
                                  ? wt.voice.macPermHookListenOnly
                                  : wt.voice.macPermHookActive}
                            </span>
                          </div>
                        </div>
                        <div className="wx-row-actions">
                          {macPerm.microphone_status !== "authorized" && (
                            <button
                              type="button"
                              className="wx-btn primary"
                              onClick={() => {
                                void invoke("open_macos_privacy_settings", { kind: "mic" });
                                window.setTimeout(() => void refreshMacPerm(), 600);
                              }}
                            >
                              {wt.voice.macPermMic}
                            </button>
                          )}
                          {!macPerm.accessibility_trusted && (
                            <button
                              type="button"
                              className="wx-btn primary"
                              onClick={() => {
                                void invoke("open_macos_privacy_settings", { kind: "accessibility" });
                                window.setTimeout(() => void refreshMacPerm(), 600);
                              }}
                            >
                              {wt.voice.macPermGrant}
                            </button>
                          )}
                          {!macPerm.input_monitoring_granted && (
                            <button
                              type="button"
                              className="wx-btn primary"
                              onClick={() => {
                                void invoke("open_macos_privacy_settings", { kind: "input" });
                                window.setTimeout(() => void refreshMacPerm(), 600);
                              }}
                            >
                              {wt.voice.macPermInput}
                            </button>
                          )}
                          <button
                            type="button"
                            className="wx-btn"
                            onClick={() => void refreshMacPerm()}
                          >
                            {wt.voice.macPermRecheck}
                          </button>
                        </div>
                      </div>
                    </div>
                  )}

                {snapshot?.last_error && (
                  <div
                    className="wx-card-pad"
                    style={{
                      borderColor: "var(--danger-border)",
                      background: "var(--danger-soft)",
                      color: "var(--danger)",
                      display: "flex",
                      alignItems: "flex-start",
                      justifyContent: "space-between",
                      gap: 12,
                    }}
                  >
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div style={{ fontWeight: 600, fontSize: 13.5, marginBottom: 4 }}>
                        {wt.voice.errorBannerTitle}
                      </div>
                      <div style={{ fontSize: 13, lineHeight: 1.5 }}>{snapshot.last_error}</div>
                    </div>
                    <button
                      type="button"
                      className="wx-btn"
                      style={{ flexShrink: 0 }}
                      onClick={handleCopyDiagnostics}
                    >
                      {wt.voice.copyDiagBtn}
                    </button>
                  </div>
                )}

                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="voice" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.voice.manualCardTitle}</div>
                        <div className="wx-row-desc">{wt.voice.manualCardDesc}</div>
                      </div>
                    </div>
                    <div className="wx-row-actions">
                      <button
                        type="button"
                        className={`wx-btn ${snapshot?.phase === "listening" ? "danger" : "primary"}`}
                        disabled={manualPending || snapshot?.phase === "polishing"}
                        onClick={() => {
                          if (manualPending) return;
                          setManualPending(true);
                          void invoke<AppSnapshot>("toggle_manual_listening")
                            .then(() => {
                              if (IS_MAC) void refreshMacPerm();
                            })
                            .catch((err) => {
                              showToast(String(err));
                              if (IS_MAC) void refreshMacPerm();
                            })
                            .finally(() => {
                              setManualPending(false);
                              void invoke<AppSnapshot>("get_snapshot")
                                .then((s) => setSnapshot(s))
                                .catch(() => {});
                            });
                        }}
                      >
                        {snapshot?.phase === "listening"
                          ? wt.voice.manualStopBtn
                          : snapshot?.phase === "polishing"
                            ? wt.voice.manualPolishingBtn
                            : wt.voice.manualStartBtn}
                      </button>
                      {snapshot?.phase === "polishing" && (
                        <>
                          <button
                            type="button"
                            className="wx-btn"
                            disabled={manualPending}
                            onClick={() => {
                              if (manualPending) return;
                              setManualPending(true);
                              void invoke<AppSnapshot>("cancel_listening")
                                .catch((err) => {
                                  showToast(String(err));
                                })
                                .finally(() => {
                                  setManualPending(false);
                                  void invoke<AppSnapshot>("get_snapshot")
                                    .then((s) => setSnapshot(s))
                                    .catch(() => {});
                                });
                            }}
                          >
                            {wt.voice.manualCancelBtn}
                          </button>
                          <button
                            type="button"
                            className="wx-btn"
                            onClick={handleCopyDiagnostics}
                          >
                            {wt.voice.copyDiagBtn}
                          </button>
                        </>
                      )}
                    </div>
                  </div>

                  {snapshot?.phase === "listening" && (
                    <div style={{ padding: "0 18px 14px" }}>
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          fontSize: 12,
                          color: "var(--muted)",
                          marginBottom: 6,
                        }}
                      >
                        <span>{wt.voice.manualMicLevel}</span>
                        <span>{Math.min(100, Math.round(audioLevel * 450))}%</span>
                      </div>
                      <div className="wx-progress-track" style={{ height: 6, marginBottom: 8 }}>
                        <div
                          className="wx-progress-fill"
                          style={{
                            width: `${Math.min(100, Math.round(audioLevel * 450))}%`,
                            transition: "width 70ms linear",
                          }}
                        />
                      </div>
                      <div style={{ fontSize: 13, color: "var(--text)", minHeight: 20 }}>
                        {snapshot.partial_text.trim()
                          ? snapshot.partial_text
                          : wt.voice.manualListeningPlaceholder}
                      </div>
                    </div>
                  )}

                  {snapshot?.phase !== "listening" && snapshot?.polished_text && (
                    <div
                      style={{
                        padding: "0 18px 14px",
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 10,
                      }}
                    >
                      <div style={{ fontSize: 13, color: "var(--muted)", minWidth: 0, flex: 1 }}>
                        <strong style={{ color: "var(--text)", fontWeight: 500 }}>
                          {wt.voice.manualLastResult}:{" "}
                        </strong>
                        <span>{snapshot.polished_text}</span>
                      </div>
                      <button
                        type="button"
                        className="wx-btn-icon"
                        title={resolvedLang === "zh" ? "复制结果" : "Copy"}
                        onClick={() => {
                          void navigator.clipboard.writeText(snapshot.polished_text);
                          showToast(wt.toasts.copiedClipboard);
                        }}
                      >
                        <AppIcon name="copy" size={14} />
                      </button>
                    </div>
                  )}
                </div>

                <div className="wx-card">
                  <div className="wx-row-compact">
                    <div className="wx-iconbox"><AppIcon name="wave" size={18} /></div>
                    <span className="wx-intro-text">{wt.voice.intro1}</span>
                  </div>
                  <div className="wx-row-compact">
                    <div className="wx-iconbox"><AppIcon name="hourglass" size={18} /></div>
                    <span className="wx-intro-text">{wt.voice.intro2}</span>
                  </div>
                  <div className="wx-row-compact">
                    <div className="wx-iconbox"><AppIcon name="language" size={18} /></div>
                    <span className="wx-intro-text">
                      {wt.voice.intro3}
                      <span className="wx-select-wrap">
                        <select
                          className="wx-select-inline"
                          value={cfg.asr_language}
                          onChange={(e) =>
                            void persistConfigPatch(
                              { asr_language: e.target.value },
                              wt.toasts.asrLangSwitched,
                            )
                          }
                        >
                          <option value="auto">{wt.voice.asrAuto}</option>
                          <option value="zh">{wt.voice.asrZh}</option>
                          <option value="yue">{wt.voice.asrYue}</option>
                          <option value="en">{wt.voice.asrEn}</option>
                        </select>
                        <SelectChevron />
                      </span>
                    </span>
                  </div>
                </div>

                <div className="wx-card">
                  <div className="wx-card-group-title">{wt.voice.hotkeysGroup}</div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <Checkbox
                        checked={cfg.toggle_hotkey_enabled}
                        ariaLabel={wt.voice.toggleAria}
                        onToggle={() =>
                          void persistConfigPatch({
                            toggle_hotkey_enabled: !cfg.toggle_hotkey_enabled,
                          })
                        }
                      />
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.voice.toggleTitle}</div>
                        <div className="wx-row-desc">{wt.voice.toggleDesc}</div>
                      </div>
                    </div>
                    {renderKeyPill("toggle", cfg.toggle_hotkey)}
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <Checkbox
                        checked={cfg.hold_hotkey_enabled}
                        ariaLabel={wt.voice.holdAria}
                        onToggle={() =>
                          void persistConfigPatch({
                            hold_hotkey_enabled: !cfg.hold_hotkey_enabled,
                          })
                        }
                      />
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.voice.holdTitle}</div>
                        <div className="wx-row-desc">{wt.voice.holdDesc}</div>
                      </div>
                    </div>
                    {renderKeyPill("hold", cfg.quick_hotkey)}
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <Checkbox
                        checked={cfg.meeting_hotkeys_enabled}
                        ariaLabel={wt.voice.meetingOfflineAria}
                        onToggle={() =>
                          void persistConfigPatch({
                            meeting_hotkeys_enabled: !cfg.meeting_hotkeys_enabled,
                          })
                        }
                      />
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.voice.meetingOfflineTitle}</div>
                        <div className="wx-row-desc">{wt.voice.meetingOfflineDesc}</div>
                      </div>
                    </div>
                    {renderKeyPill("meeting_offline", cfg.meeting_offline_hotkey)}
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <Checkbox
                        checked={cfg.meeting_hotkeys_enabled}
                        ariaLabel={wt.voice.meetingOnlineAria}
                        onToggle={() =>
                          void persistConfigPatch({
                            meeting_hotkeys_enabled: !cfg.meeting_hotkeys_enabled,
                          })
                        }
                      />
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.voice.meetingOnlineTitle}</div>
                        <div className="wx-row-desc">{wt.voice.meetingOnlineDesc}</div>
                      </div>
                    </div>
                    {renderKeyPill("meeting_online", cfg.meeting_online_hotkey)}
                  </div>
                </div>

                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.voice.globalTitle}</div>
                      <div className="wx-row-desc">{wt.voice.globalDesc}</div>
                    </div>
                    <Switch
                      checked={cfg.hotkeys_enabled}
                      ariaLabel={wt.voice.globalTitle}
                      onToggle={() =>
                        void persistConfigPatch(
                          { hotkeys_enabled: !cfg.hotkeys_enabled },
                          !cfg.hotkeys_enabled ? wt.toasts.globalHotkeysOn : wt.toasts.globalHotkeysOff,
                        )
                      }
                    />
                  </div>
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.voice.autoStartTitle}</div>
                      <div className="wx-row-desc">{wt.voice.autoStartDesc}</div>
                    </div>
                    <Switch
                      checked={cfg.auto_start_on_login ?? true}
                      ariaLabel={wt.voice.autoStartTitle}
                      onToggle={() => {
                        const next = !(cfg.auto_start_on_login ?? true);
                        void persistConfigPatch(
                          { auto_start_on_login: next },
                          next ? wt.toasts.autoStartOn : wt.toasts.autoStartOff,
                        );
                      }}
                    />
                  </div>
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.voice.wakeDaemonTitle}</div>
                      <div className="wx-row-desc">{wt.voice.wakeDaemonDesc}</div>
                    </div>
                    <Switch
                      checked={cfg.hotkey_wake_daemon_enabled ?? true}
                      ariaLabel={wt.voice.wakeDaemonTitle}
                      onToggle={() => {
                        const next = !(cfg.hotkey_wake_daemon_enabled ?? true);
                        void persistConfigPatch(
                          { hotkey_wake_daemon_enabled: next },
                          next ? wt.toasts.wakeDaemonOn : wt.toasts.wakeDaemonOff,
                        );
                      }}
                    />
                  </div>
                </div>

                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.voice.micTitle}</div>
                      <div className="wx-row-desc">{wt.voice.micDesc}</div>
                    </div>
                    <div className="wx-select-wrap">
                      <select
                        className="wx-select"
                        value={cfg.selected_mic ?? ""}
                        onFocus={() => void refreshDevices()}
                        onMouseDown={() => void refreshDevices()}
                        onChange={(e) =>
                          void persistConfigPatch(
                            { selected_mic: e.target.value || null },
                            e.target.value
                              ? wt.toasts.micSelected(e.target.value)
                              : wt.toasts.micAutoReset,
                          )
                        }
                      >
                        <option value="">{wt.voice.micAuto}</option>
                        {devices.map((d) => (
                          <option key={d.name} value={d.name}>
                            {d.is_default ? `${d.name}${wt.voice.micSystemDefaultSuffix}` : d.name}
                          </option>
                        ))}
                      </select>
                      <SelectChevron />
                    </div>
                  </div>
                </div>

                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.voice.punctTitle}</div>
                      <div className="wx-row-desc">{wt.voice.punctDesc}</div>
                    </div>
                    <div className="wx-select-wrap">
                      <select
                        className="wx-select"
                        value={cfg.punctuation_style}
                        onChange={(e) =>
                          void persistConfigPatch(
                            { punctuation_style: e.target.value as PunctuationStyle },
                            wt.toasts.punctUpdated,
                          )
                        }
                      >
                        <option value="smart">{wt.voice.punctSmart}</option>
                        <option value="casual_no_period">{wt.voice.punctCasual}</option>
                        <option value="clean_only">{wt.voice.punctCleanOnly}</option>
                        <option value="raw_no_punct">{wt.voice.punctRaw}</option>
                      </select>
                      <SelectChevron />
                    </div>
                  </div>
                </div>

                <div className="wx-group-head">
                  <span className="wx-group-title">{wt.voice.recentTitle}</span>
                  <button
                    type="button"
                    className="wx-link-btn"
                    onClick={() => {
                      setTab("logs");
                      void openLogsWithVaultGuard();
                    }}
                  >
                    <span>{wt.voice.viewAllBtn}</span>
                    <AppIcon name="next" size={14} />
                  </button>
                </div>

                <div className="wx-card">
                  {!vaultStatus?.initialized || !vaultStatus.unlocked ? (
                    <div className="wx-row">
                      <div className="wx-row-left">
                        <div className="wx-iconbox">
                          <AppIcon name="lock" size={18} />
                        </div>
                        <div className="wx-row-text">
                          <div className="wx-row-title">
                            {vaultStatus?.initialized ? wt.logs.lockedTitle : wt.logs.firstSetupTitle}
                          </div>
                          <div className="wx-row-desc">{wt.voice.recentLockedHint}</div>
                        </div>
                      </div>
                      <button
                        type="button"
                        className="wx-btn primary"
                        onClick={() =>
                          setPinModalMode(vaultStatus?.initialized ? "unlock" : "setup")
                        }
                      >
                        {vaultStatus?.initialized ? wt.logs.unlockBtn : wt.logs.setupBtn}
                      </button>
                    </div>
                  ) : recentEntries.length === 0 ? (
                    <div className="wx-row">
                      <div className="wx-row-desc">{wt.voice.recentEmpty}</div>
                    </div>
                  ) : (
                    recentEntries.map((item) => (
                      <div key={item.id} className="wx-recent-row">
                        <span className="wx-recent-time">{item.time.slice(0, 5)}</span>
                        <span className="wx-recent-text">
                          {item.polished_text || item.raw_text}
                        </span>
                        <button
                          type="button"
                          className="wx-btn-icon"
                          title={resolvedLang === "zh" ? "复制结果" : "Copy"}
                          onClick={() => {
                            void navigator.clipboard.writeText(item.polished_text || item.raw_text);
                            showToast(wt.toasts.copiedClipboard);
                          }}
                        >
                          <AppIcon name="copy" size={15} />
                        </button>
                      </div>
                    ))
                  )}
                </div>
              </>
            );
            })()}

            {tab === "meeting" && (
              <>
                <h1 className="wx-page-title">{wt.meeting.title}</h1>

                <div className="shion-hero" style={{ minHeight: 134 }}>
                  <div className="shion-hero-bg" aria-hidden="true" />
                  <div className="shion-hero-content">
                    <h2 className="shion-hero-title">{wt.meeting.noRecordTitle}</h2>
                  </div>
                  <AppIcon name="spark" size={18} className="shion-hero-spark" />
                  <ShionAnimatedHero
                    scenario="meeting"
                    size={136}
                    liveState={
                      isMeetingRecording
                        ? "recording"
                        : isMeetingProcessing
                          ? "processing"
                          : "idle"
                    }
                  />
                </div>

                <div className="wx-card-pad" style={{ marginBottom: 14 }}>
                  <div className="wx-row-actions" style={{ flexWrap: "wrap", gap: 10 }}>
                    {isMeetingRecording ? (
                      <>
                        <button
                          type="button"
                          className="wx-btn danger"
                          onClick={async () => {
                            try {
                              await invoke("stop_meeting");
                              showToast(wt.toasts.meetingStopped);
                            } catch (err) {
                              showToast(wt.toasts.meetingOpFailed(String(err)));
                            }
                          }}
                        >
                          {wt.meeting.stopBtn} ({formatMs((meetingState?.elapsed_sec ?? 0) * 1000)})
                        </button>
                        <span className="wx-row-desc" style={{ marginTop: 0 }}>
                          {meetingState?.mode === "online_dual"
                            ? wt.meeting.modeOnlineLabel
                            : wt.meeting.modeOfflineLabel}{" "}
                          · {wt.meeting.recordingBadge}
                        </span>
                      </>
                    ) : (
                      <>
                        <button
                          type="button"
                          className="wx-btn primary"
                          disabled={isMeetingProcessing}
                          onClick={async () => {
                            try {
                              await invoke("start_meeting", { mode: "offline_mic" satisfies MeetingMode });
                              showToast(wt.toasts.meetingStarted);
                            } catch (err) {
                              showToast(wt.toasts.meetingOpFailed(String(err)));
                            }
                          }}
                        >
                          {wt.meeting.offlineBtn}
                        </button>
                        <button
                          type="button"
                          className="wx-btn"
                          disabled={isMeetingProcessing}
                          onClick={async () => {
                            try {
                              await invoke("start_meeting", { mode: "online_dual" satisfies MeetingMode });
                              showToast(wt.toasts.meetingStarted);
                            } catch (err) {
                              showToast(wt.toasts.meetingOpFailed(String(err)));
                            }
                          }}
                        >
                          {wt.meeting.onlineBtn}
                        </button>
                      </>
                    )}
                  </div>

                  {isMeetingRecording && (
                    <div className="wx-meter-track" style={{ marginTop: 12 }}>
                      <div
                        className="wx-meter-fill"
                        style={{ width: `${Math.min(100, Math.round(audioLevel * 380))}%` }}
                      />
                    </div>
                  )}

                  {isMeetingProcessing && (
                    <div style={{ marginTop: 12 }}>
                      <div className="wx-row-desc" style={{ marginBottom: 6 }}>
                        {wt.meeting.processingBadge} · {meetingState?.progress_detail}
                      </div>
                      <div className="wx-meter-track">
                        <div
                          className="wx-meter-fill"
                          style={{ width: `${Math.min(100, Math.round(meetingState?.progress_percent ?? 0))}%` }}
                        />
                      </div>
                    </div>
                  )}

                  {meetingState?.status === "error" && meetingState.error_message && (
                    <div className="wx-row-desc" style={{ marginTop: 10, color: "#dc2626" }}>
                      {meetingState.error_message}
                    </div>
                  )}
                </div>

                {!vaultStatus?.initialized ? (
                  <div className="wx-card-pad vault-locked-card">
                    <img
                      src={SHION_POSES.peekCover}
                      alt="Shion"
                      style={{ width: 84, height: 84, objectFit: "contain" }}
                      draggable={false}
                    />
                    <h2 className="vault-locked-title">{wt.meeting.firstSetupTitle}</h2>
                    {wt.meeting.firstSetupDesc && (
                      <p className="vault-locked-desc">{wt.meeting.firstSetupDesc}</p>
                    )}
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={() => setPinModalMode("setup")}
                    >
                      {wt.logs.setupBtn}
                    </button>
                  </div>
                ) : !vaultStatus.unlocked ? (
                  <div className="wx-card-pad vault-locked-card">
                    <img
                      src={SHION_POSES.peekCover}
                      alt="Shion"
                      style={{ width: 84, height: 84, objectFit: "contain" }}
                      draggable={false}
                    />
                    <h2 className="vault-locked-title">{wt.meeting.lockedTitle}</h2>
                    <p className="vault-locked-desc">{wt.meeting.lockedDesc}</p>
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={() => setPinModalMode("unlock")}
                    >
                      {wt.logs.unlockBtn}
                    </button>
                  </div>
                ) : (
                  <>
                    <div className="wx-card-pad" style={{ marginBottom: 14 }}>
                      <div className="scope-tabs-bar">
                        <div className="scope-tabs-group" role="tablist">
                          <button
                            type="button"
                            className={`scope-tab-btn ${meetingScope === "local" ? "active" : ""}`}
                            onClick={() => {
                              if (meetingScope !== "local") {
                                setMeetingScope("local");
                                setMeetingState((prev) =>
                                  prev ? { ...prev, current_record: null } : prev,
                                );
                                void refreshMeetingHistory("local");
                              }
                            }}
                          >
                            <AppIcon name="lock" size={14} />
                            <span>{wt.scopeTabs.localMeetings}</span>
                          </button>
                          <button
                            type="button"
                            className={`scope-tab-btn ${meetingScope === "cloud" ? "active" : ""}`}
                            onClick={() => {
                              if (meetingScope !== "cloud") {
                                setMeetingScope("cloud");
                                setMeetingState((prev) =>
                                  prev ? { ...prev, current_record: null } : prev,
                                );
                                void refreshMeetingHistory("cloud");
                              }
                            }}
                          >
                            <AppIcon name="spark" size={14} />
                            <span>{wt.scopeTabs.cloudMeetings}</span>
                          </button>
                        </div>
                        <span
                          className={`scope-isolation-badge ${
                            meetingScope === "cloud" ? "cloud" : ""
                          }`}
                        >
                          <AppIcon name="shield" size={13} />
                          <span>
                            {meetingScope === "cloud"
                              ? wt.scopeTabs.cloudIsolationBadge
                              : wt.scopeTabs.localIsolationBadge}
                          </span>
                        </span>
                      </div>
                    </div>

                    {activeMeetingRec ? (
                  <div className="wx-card-pad" style={{ marginBottom: 14 }}>
                    <div
                      style={{
                        display: "flex",
                        justifyContent: "space-between",
                        alignItems: "center",
                        gap: 12,
                        flexWrap: "wrap",
                        marginBottom: 10,
                      }}
                    >
                      <div>
                        <div className="wx-row-title">{activeMeetingRec.title}</div>
                        <div className="wx-row-desc">
                          {activeMeetingRec.mode === "online_dual"
                            ? wt.meeting.modeOnlineLabel
                            : wt.meeting.modeOfflineLabel}{" "}
                          · {wt.meeting.durationLabel(formatMs(activeMeetingRec.duration_sec * 1000))} ·{" "}
                          {wt.meeting.speakerCountLabel(activeMeetingRec.speaker_count)}
                        </div>
                      </div>
                      <div className="wx-row-actions">
                        <button
                          type="button"
                          className="wx-btn"
                          disabled={busyResummarize}
                          onClick={async () => {
                            setBusyResummarize(true);
                            try {
                              await invoke<MeetingRecord>("resummarize_meeting", {
                                id: activeMeetingRec.id,
                                scope: meetingScope,
                              });
                              await refreshMeetingHistory(meetingScope);
                              showToast(wt.toasts.resummarized);
                            } catch (err) {
                              showToast(wt.toasts.meetingOpFailed(String(err)));
                            } finally {
                              setBusyResummarize(false);
                            }
                          }}
                        >
                          {busyResummarize ? wt.meeting.resummarizingBtn : wt.meeting.resummarizeBtn}
                        </button>
                        <button
                          type="button"
                          className="wx-btn"
                          onClick={() => {
                            void invoke("delete_meeting_record", {
                              id: activeMeetingRec.id,
                              scope: meetingScope,
                            })
                              .then(() => {
                                void refreshMeetingHistory(meetingScope);
                                showToast(wt.toasts.meetingDeleted);
                              })
                              .catch((err) => showToast(wt.toasts.meetingOpFailed(String(err))));
                          }}
                        >
                          {wt.meeting.deleteBtn}
                        </button>
                      </div>
                    </div>

                    {meetingSpeakers.length > 0 && (
                      <div style={{ marginBottom: 12 }}>
                        <div className="wx-row-desc" style={{ marginBottom: 6 }}>
                          {wt.meeting.speakersTitle}
                        </div>
                        <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                          {meetingSpeakers.map(([spkId, spkLabel]) => (
                            <button
                              key={spkId}
                              type="button"
                              className="wx-speaker-chip"
                              onClick={async () => {
                                const nextName = window.prompt(
                                  wt.meeting.speakerRenamePrompt(spkLabel),
                                  spkLabel,
                                );
                                if (!nextName || !nextName.trim() || nextName.trim() === spkLabel) {
                                  return;
                                }
                                try {
                                  await invoke("rename_meeting_speaker", {
                                    id: activeMeetingRec.id,
                                    speakerId: spkId,
                                    newLabel: nextName.trim(),
                                    scope: meetingScope,
                                  });
                                  showToast(wt.toasts.speakerRenamed(nextName.trim()));
                                } catch (err) {
                                  showToast(wt.toasts.meetingOpFailed(String(err)));
                                }
                              }}
                            >
                              <span>{spkLabel}</span>
                            </button>
                          ))}
                        </div>
                      </div>
                    )}

                    <div
                      style={{
                        display: "flex",
                        justifyContent: "space-between",
                        alignItems: "center",
                        marginBottom: 10,
                        gap: 8,
                        flexWrap: "wrap",
                      }}
                    >
                      <div className="wx-tabs">
                        <button
                          type="button"
                          className={`wx-tab-btn ${meetingTab === "summary" ? "active" : ""}`}
                          onClick={() => setMeetingTab("summary")}
                        >
                          {wt.meeting.tabSummary}
                        </button>
                        <button
                          type="button"
                          className={`wx-tab-btn ${meetingTab === "transcript" ? "active" : ""}`}
                          onClick={() => setMeetingTab("transcript")}
                        >
                          {wt.meeting.tabTranscript} ({activeMeetingRec.utterances.length})
                        </button>
                      </div>

                      <button
                        type="button"
                        className="wx-btn"
                        onClick={async () => {
                          const txt =
                            meetingTab === "summary"
                              ? activeMeetingRec.summary_markdown
                              : activeMeetingRec.utterances
                                  .map(
                                    (u) =>
                                      `[${formatMs(u.start_sec * 1000)}] [${u.speaker_label}] ${u.text}`,
                                  )
                                  .join("\n");
                          await navigator.clipboard.writeText(txt);
                          showToast(wt.toasts.copiedClipboard);
                        }}
                      >
                        {meetingTab === "summary"
                          ? wt.meeting.copySummaryBtn
                          : wt.meeting.copyTranscriptBtn}
                      </button>
                    </div>

                    {meetingTab === "summary" ? (
                      <div className="wx-meeting-summary">{activeMeetingRec.summary_markdown}</div>
                    ) : (
                      <div style={{ display: "flex", flexDirection: "column", gap: 8, maxHeight: 360, overflowY: "auto" }}>
                        {activeMeetingRec.utterances.map((u) => (
                          <div key={u.id} className="wx-utterance-item">
                            <div className="wx-utterance-meta">
                              <span className="wx-utterance-time">
                                {formatMs(u.start_sec * 1000)} - {formatMs(u.end_sec * 1000)}
                              </span>
                              <span className="wx-utterance-speaker">{u.speaker_label}</span>
                            </div>
                            <div className="wx-utterance-text">{u.text}</div>
                          </div>
                        ))}
                      </div>
                    )}

                    {activeMeetingRec.markdown_path && (
                      <div className="wx-row-desc" style={{ marginTop: 10 }}>
                        {wt.meeting.savedPathLabel}
                        {activeMeetingRec.markdown_path}
                      </div>
                    )}
                  </div>
                ) : (
                  <div className="wx-card-pad" style={{ marginBottom: 14 }}>
                    <div className="wx-row-title">{wt.meeting.noRecordTitle}</div>
                    <div className="wx-row-desc" style={{ marginTop: 4 }}>
                      {wt.meeting.noRecordDesc}
                    </div>
                  </div>
                )}

                <div className="wx-card">
                  <div className="wx-card-group-title">{wt.meeting.historyTitle}</div>
                  {meetingHistory.length === 0 ? (
                    <div className="wx-row">
                      <div className="wx-row-desc">
                        {meetingScope === "cloud"
                          ? wt.scopeTabs.emptyCloudMeetings
                          : wt.meeting.historyEmpty}
                      </div>
                    </div>
                  ) : (
                    meetingHistory.map((item) => (
                      <div key={item.id} className="wx-row">
                        <div className="wx-row-text">
                          <div className="wx-row-title">{item.title}</div>
                          <div className="wx-row-desc">
                            {item.mode === "online_dual"
                              ? wt.meeting.modeOnlineLabel
                              : wt.meeting.modeOfflineLabel}{" "}
                            · {wt.meeting.durationLabel(formatMs(item.duration_sec * 1000))} ·{" "}
                            {wt.meeting.speakerCountLabel(item.speaker_count)}
                          </div>
                        </div>
                        <button
                          type="button"
                          className="wx-btn"
                          onClick={async () => {
                            try {
                              const loaded = await invoke<MeetingRecord>("load_meeting_record", {
                                id: item.id,
                                scope: meetingScope,
                              });
                              setMeetingState((prev) => ({
                                status: prev?.status ?? "completed",
                                mode: loaded.mode,
                                session_id: loaded.id,
                                elapsed_sec: loaded.duration_sec,
                                progress_percent: 100,
                                progress_detail: "",
                                live_preview: "",
                                current_record: loaded,
                                error_message: null,
                              }));
                            } catch (err) {
                              showToast(wt.toasts.meetingOpFailed(String(err)));
                            }
                          }}
                        >
                          {wt.meeting.tabSummary}
                        </button>
                      </div>
                    ))
                  )}
                </div>
                  </>
                )}
              </>
            )}

            {tab === "snippets" && cfg && (
              <>
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 12,
                    marginBottom: 18,
                  }}
                >
                  <h1 className="wx-page-title" style={{ margin: 0 }}>
                    {wt.snippets.title}
                  </h1>
                  <div className="wx-row-actions">
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={() => triggerGlossaryImport("auto")}
                    >
                      {wt.snippets.importBtn}
                    </button>
                    <button type="button" className="wx-btn" onClick={handleExportGlossaryMd}>
                      {wt.snippets.exportBtn}
                    </button>
                  </div>
                </div>

                <input
                  ref={glossaryFileInputRef}
                  type="file"
                  accept=".md,.markdown,.txt"
                  style={{ display: "none" }}
                  onChange={handleGlossaryFileSelected}
                />

                <div className="wx-card-pad">
                  <div
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: 12,
                    }}
                  >
                    <div className="wx-row-title">{wt.snippets.snippetsTitle}</div>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() => triggerGlossaryImport("snippets")}
                    >
                      {wt.snippets.importSnippetsBtn}
                    </button>
                  </div>
                  {wt.snippets.snippetsDesc && (
                    <div className="wx-row-desc" style={{ marginTop: -6 }}>
                      {wt.snippets.snippetsDesc}
                    </div>
                  )}
                  <div className="wx-row-actions">
                    <input
                      className="wx-input"
                      style={{ flex: "0 0 180px" }}
                      placeholder={wt.snippets.triggerPlaceholder}
                      value={newSnippetTrigger}
                      onChange={(e) => setNewSnippetTrigger(e.target.value)}
                    />
                    <input
                      className="wx-input"
                      style={{ flex: 1, minWidth: 180 }}
                      placeholder={wt.snippets.contentPlaceholder}
                      value={newSnippetContent}
                      onChange={(e) => setNewSnippetContent(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void handleAddSnippet();
                      }}
                    />
                    <button type="button" className="wx-btn primary" onClick={handleAddSnippet}>
                      {wt.snippets.addBtn}
                    </button>
                  </div>

                  {cfg.snippets.length > 0 && (
                    <div style={{ marginTop: 4 }}>
                      {cfg.snippets.map((s) => (
                        <div key={s.trigger} className="wx-row">
                          <div className="wx-row-text">
                            <div className="wx-row-title">{s.trigger}</div>
                            <div className="wx-row-desc">{s.content}</div>
                          </div>
                          <div className="wx-row-actions">
                            <Switch
                              checked={s.enabled}
                              ariaLabel={wt.snippets.enableAria(s.trigger)}
                              onToggle={() => void handleToggleSnippet(s.trigger)}
                            />
                            <button
                              type="button"
                              className="wx-btn"
                              onClick={() => void handleRemoveSnippet(s.trigger)}
                            >
                              {wt.snippets.deleteBtn}
                            </button>
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                </div>

                <div className="wx-card-pad">
                  <div
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: 12,
                    }}
                  >
                    <div className="wx-row-title">{wt.snippets.hotwordsTitle}</div>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() => triggerGlossaryImport("hotwords")}
                    >
                      {wt.snippets.importHotwordsBtn}
                    </button>
                  </div>
                  {wt.snippets.hotwordsDesc && (
                    <div className="wx-row-desc" style={{ marginTop: -6 }}>
                      {wt.snippets.hotwordsDesc}
                    </div>
                  )}
                  <div className="wx-row-actions">
                    <input
                      className="wx-input"
                      style={{ flex: 1 }}
                      placeholder={wt.snippets.hotwordPlaceholder}
                      value={newHotword}
                      onChange={(e) => setNewHotword(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void handleAddHotword();
                      }}
                    />
                    <button type="button" className="wx-btn primary" onClick={handleAddHotword}>
                      {wt.snippets.addBtn}
                    </button>
                  </div>
                  <div className="wx-chip-list">
                    {cfg.hotwords.map((word) => (
                      <span key={word} className="wx-chip">
                        {word}
                        <button type="button" onClick={() => void handleRemoveHotword(word)}>
                          ×
                        </button>
                      </span>
                    ))}
                  </div>
                </div>

                <div className="wx-card">
                  <div className="wx-card-group-title">{wt.snippets.extGroupTitle}</div>

                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.snippets.smartCalcTitle}</div>
                      <div className="wx-row-desc">{wt.snippets.smartCalcDesc}</div>
                    </div>
                    <Switch
                      checked={cfg.smart_calc_enabled}
                      ariaLabel={wt.snippets.smartCalcTitle}
                      onToggle={() =>
                        void persistConfigPatch(
                          { smart_calc_enabled: !cfg.smart_calc_enabled },
                          !cfg.smart_calc_enabled ? wt.toasts.smartCalcOn : wt.toasts.smartCalcOff,
                        )
                      }
                    />
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.snippets.voiceCmdsTitle}</div>
                      <div className="wx-row-desc">{wt.snippets.voiceCmdsDesc}</div>
                    </div>
                    <Switch
                      checked={cfg.smart_voice_commands_enabled ?? true}
                      ariaLabel={wt.snippets.voiceCmdsTitle}
                      onToggle={() => {
                        const next = !(cfg.smart_voice_commands_enabled ?? true);
                        void persistConfigPatch(
                          { smart_voice_commands_enabled: next },
                          next ? wt.toasts.voiceCmdsOn : wt.toasts.voiceCmdsOff,
                        );
                      }}
                    />
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.snippets.weatherTitle}</div>
                      <div className="wx-row-desc">
                        {cfg.weather_enabled
                          ? snapshot?.weather_preview || wt.snippets.weatherFetching
                          : wt.snippets.weatherOffDesc}
                      </div>
                    </div>
                    <Switch
                      checked={cfg.weather_enabled}
                      ariaLabel={wt.snippets.weatherTitle}
                      onToggle={() =>
                        void persistConfigPatch(
                          { weather_enabled: !cfg.weather_enabled },
                          !cfg.weather_enabled ? wt.toasts.weatherOn : wt.toasts.weatherOff,
                        )
                      }
                    />
                  </div>

                  {cfg.weather_enabled && (
                    <div className="wx-row">
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.snippets.weatherCityTitle}</div>
                        <div className="wx-row-desc">{wt.snippets.weatherCityDesc}</div>
                      </div>
                      <div className="wx-row-actions">
                        <input
                          className="wx-input"
                          style={{ width: 120 }}
                          placeholder={wt.snippets.weatherCityPlaceholder}
                          value={draftWeatherCity}
                          onChange={(e) => setDraftWeatherCity(e.target.value)}
                          onBlur={() => {
                            if (draftWeatherCity.trim() !== (cfg.weather_city ?? "")) {
                              void persistConfigPatch(
                                { weather_city: draftWeatherCity.trim() },
                                wt.toasts.weatherCityUpdated,
                              );
                            }
                          }}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") {
                              void persistConfigPatch(
                                { weather_city: draftWeatherCity.trim() },
                                wt.toasts.weatherCityUpdated,
                              );
                            }
                          }}
                        />
                        <button
                          type="button"
                          className="wx-btn"
                          disabled={busyWeather}
                          onClick={async () => {
                            setBusyWeather(true);
                            try {
                              if (draftWeatherCity.trim() !== (cfg.weather_city ?? "")) {
                                await persistConfigPatch({
                                  weather_city: draftWeatherCity.trim(),
                                });
                              }
                              const preview = await invoke<string | null>("refresh_weather_cache");
                              showToast(
                                preview
                                  ? wt.toasts.weatherUpdated(preview)
                                  : wt.toasts.weatherRefreshed,
                              );
                            } catch (err) {
                              showToast(wt.toasts.weatherRefreshFailed(String(err)));
                            } finally {
                              setBusyWeather(false);
                            }
                          }}
                        >
                          {busyWeather
                            ? wt.snippets.weatherRefreshing
                            : wt.snippets.weatherRefreshBtn}
                        </button>
                      </div>
                    </div>
                  )}
                </div>

                <details className="wx-details">
                  <summary>{wt.snippets.guideSummary}</summary>
                  <pre
                    style={{
                      margin: 0,
                      padding: 12,
                      borderRadius: 8,
                      background: "#f6f7f9",
                      fontFamily: "Consolas, monospace",
                      fontSize: 12.5,
                      lineHeight: 1.55,
                      color: "#334155",
                      overflowX: "auto",
                    }}
                  >
                    {wt.snippets.guideSample}
                  </pre>
                </details>
              </>
            )}

            {tab === "appearance" && cfg && (() => {
              const seq = APPEARANCE_PREVIEW_SEQUENCES[previewStage];
              const previewPose = seq[previewTick % seq.length]?.pose ?? "listen";
              return (
              <>
                <h1 className="wx-page-title">{wt.appearance.title}</h1>

                <div className="wx-card-pad" style={{ gap: 14, marginBottom: 14 }}>
                  <div className="day-summary-header">
                    <div className="wx-row-title">{wt.appearance.previewHeader}</div>
                    <div className="wx-seg" role="tablist">
                      {(["listen", "record", "polish", "done", "privacy"] as const).map((st) => (
                        <button
                          key={st}
                          type="button"
                          className={`wx-seg-btn ${previewStage === st ? "active" : ""}`}
                          onClick={() => {
                            setPreviewStage(st);
                            setPreviewTick(0);
                          }}
                        >
                          {wt.appearance.previewStates[st]}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="appearance-stage">
                    <OverlayBubbleView
                      overlayStyle={cfg.overlay_style ?? "shion"}
                      pose={previewPose}
                      kind={
                        previewStage === "listen"
                          ? "listening"
                          : previewStage === "record"
                            ? "recording"
                            : previewStage === "polish"
                              ? "polishing"
                              : "done"
                      }
                      text={
                        previewStage === "listen"
                          ? msg.overlay.listeningHint
                          : previewStage === "record"
                            ? resolvedLang === "zh"
                              ? "帮我把刚才的接口重构成流式输出"
                              : "Refactor that endpoint to streaming output"
                            : previewStage === "polish"
                              ? msg.overlay.polishingShort
                              : previewStage === "privacy"
                                ? resolvedLang === "zh"
                                  ? "6 位隐私锁保护中，闭眼不偷看"
                                  : "Privacy vault protected"
                                : resolvedLang === "zh"
                                  ? "帮我把刚才的接口重构为流式输出。"
                                  : "Refactor that endpoint to streaming output."
                      }
                      badgeText={
                        previewStage === "record" ? msg.overlay.tagDraft : undefined
                      }
                      speakingActive={previewStage === "record"}
                      audioLevel={previewStage === "record" ? 0.28 : 0}
                    />
                  </div>
                </div>

                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="appearance" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.appearance.overlayStyleTitle}</div>
                        <div className="wx-row-desc">{wt.appearance.overlayStyleDesc}</div>
                      </div>
                    </div>
                    <div className="wx-select-wrap">
                      <select
                        className="wx-select"
                        value={cfg.overlay_style ?? "shion"}
                        onChange={(e) =>
                          void persistConfigPatch(
                            { overlay_style: e.target.value as OverlayStyle },
                            wt.toasts.overlayStyleUpdated,
                          )
                        }
                      >
                        <option value="shion">{wt.appearance.overlayStyleShion}</option>
                        <option value="minimal">{wt.appearance.overlayStyleMinimal}</option>
                      </select>
                      <SelectChevron />
                    </div>
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="tray" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.appearance.orbTitle}</div>
                        <div className="wx-row-desc">{wt.appearance.orbDesc}</div>
                      </div>
                    </div>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() => void invoke("toggle_overlay")}
                    >
                      {wt.appearance.orbToggleBtn}
                    </button>
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="language" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.appearance.uiLangTitle}</div>
                        <div className="wx-row-desc">{wt.appearance.uiLangDesc}</div>
                      </div>
                    </div>
                    <div className="wx-select-wrap">
                      <select
                        className="wx-select"
                        value={cfg.ui_language ?? "auto"}
                        onChange={(e) =>
                          void persistConfigPatch(
                            { ui_language: e.target.value as UiLanguage },
                            getMessages(
                              resolveUiLanguage(e.target.value as UiLanguage, systemLang),
                            ).workbench.toasts.uiLangUpdated,
                          )
                        }
                      >
                        <option value="auto">{msg.languageOptions.auto}</option>
                        <option value="zh">{msg.languageOptions.zh}</option>
                        <option value="en">{msg.languageOptions.en}</option>
                      </select>
                      <SelectChevron />
                    </div>
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="edit" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.appearance.deliveryTitle}</div>
                        <div className="wx-row-desc">{wt.appearance.deliveryDesc}</div>
                      </div>
                    </div>
                    <div className="wx-select-wrap">
                      <select
                        className="wx-select"
                        value={cfg.inline_override_experimental ? "inline" : "pill"}
                        onChange={(e) =>
                          void persistConfigPatch(
                            { inline_override_experimental: e.target.value === "inline" },
                            wt.toasts.outputModeUpdated,
                          )
                        }
                      >
                        <option value="inline">{wt.appearance.deliveryInline}</option>
                        <option value="pill">{wt.appearance.deliveryPill}</option>
                      </select>
                      <SelectChevron />
                    </div>
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="keyboard" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.appearance.typingTitle}</div>
                        <div className="wx-row-desc">{wt.appearance.typingDesc}</div>
                      </div>
                    </div>
                    <Switch
                      checked={cfg.use_unicode_typing}
                      ariaLabel={wt.appearance.typingTitle}
                      onToggle={() =>
                        void persistConfigPatch({
                          use_unicode_typing: !cfg.use_unicode_typing,
                        })
                      }
                    />
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="hourglass" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.appearance.delayTitle}</div>
                        <div className="wx-row-desc">{wt.appearance.delayDesc}</div>
                      </div>
                    </div>
                    <input
                      className="wx-input"
                      type="number"
                      style={{ width: 92 }}
                      value={draftDelay}
                      onChange={(e) => setDraftDelay(Number(e.target.value) || 150)}
                      onBlur={() =>
                        void persistConfigPatch({ paste_restore_delay_ms: draftDelay })
                      }
                    />
                  </div>
                </div>
              </>
              );
            })()}

            {tab === "logs" && (
              <>
                <h1 className="wx-page-title">{wt.logs.title}</h1>

                {!vaultStatus?.initialized ? (
                  <div className="wx-card-pad vault-locked-card">
                    <img
                      src={SHION_POSES.peekCover}
                      alt="Shion"
                      style={{ width: 84, height: 84, objectFit: "contain" }}
                      draggable={false}
                    />
                    <h2 className="vault-locked-title">{wt.logs.firstSetupTitle}</h2>
                    <p className="vault-locked-desc">{wt.logs.firstSetupDesc}</p>
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={() => setPinModalMode("setup")}
                    >
                      {wt.logs.setupBtn}
                    </button>
                  </div>
                ) : !vaultStatus.unlocked ? (
                  <div className="wx-card-pad vault-locked-card">
                    <img
                      src={SHION_POSES.peekCover}
                      alt="Shion"
                      style={{ width: 84, height: 84, objectFit: "contain" }}
                      draggable={false}
                    />
                    <h2 className="vault-locked-title">{wt.logs.lockedTitle}</h2>
                    <p className="vault-locked-desc">{wt.logs.lockedDesc}</p>
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={() => setPinModalMode("unlock")}
                    >
                      {wt.logs.unlockBtn}
                    </button>
                  </div>
                ) : (
                  <>
                    <div className="wx-card-pad">
                      <div className="scope-tabs-bar" style={{ marginBottom: 10 }}>
                        <div className="scope-tabs-group" role="tablist">
                          <button
                            type="button"
                            className={`scope-tab-btn ${historyScope === "local" ? "active" : ""}`}
                            onClick={() => {
                              if (historyScope !== "local") {
                                setHistoryScope("local");
                                setHoveredDate(null);
                                setEditingEntryId(null);
                                setTermsExpanded(false);
                                setLastLearnedNotice("");
                                void refreshHistoryTimeline(null, "local");
                              }
                            }}
                          >
                            <AppIcon name="lock" size={14} />
                            <span>{wt.scopeTabs.localLogs}</span>
                          </button>
                          <button
                            type="button"
                            className={`scope-tab-btn ${historyScope === "cloud" ? "active" : ""}`}
                            onClick={() => {
                              if (historyScope !== "cloud") {
                                setHistoryScope("cloud");
                                setHoveredDate(null);
                                setEditingEntryId(null);
                                setTermsExpanded(false);
                                setLastLearnedNotice("");
                                void refreshHistoryTimeline(null, "cloud");
                              }
                            }}
                          >
                            <AppIcon name="spark" size={14} />
                            <span>{wt.scopeTabs.cloudLogs}</span>
                          </button>
                        </div>
                        <div className="history-subtabs-row" role="tablist">
                          <button
                            type="button"
                            className={`history-subtab-btn ${historySubTab === "timeline" ? "active" : ""}`}
                            onClick={() => setHistorySubTab("timeline")}
                          >
                            <span>{wt.logs.subTabTimeline}</span>
                          </button>
                          <button
                            type="button"
                            className={`history-subtab-btn ${historySubTab === "memory" ? "active" : ""}`}
                            onClick={() => {
                              setHistorySubTab("memory");
                              void refreshPersonalMemory(historyScope);
                            }}
                          >
                            <span>{wt.logs.subTabMemory}</span>
                            {(() => {
                              const pendingCount =
                                personalMemory?.correction_rules.filter((r) => r.status === "pending").length ?? 0;
                              return pendingCount > 0 ? (
                                <span className="history-subtab-badge">{pendingCount}</span>
                              ) : null;
                            })()}
                          </button>
                        </div>
                        <span
                          className={`scope-isolation-badge ${
                            historyScope === "cloud" ? "cloud" : ""
                          }`}
                        >
                          <AppIcon name="shield" size={13} />
                          <span>
                            {historyScope === "cloud"
                              ? wt.scopeTabs.cloudIsolationBadge
                              : wt.scopeTabs.localIsolationBadge}
                          </span>
                        </span>
                      </div>

                      <div className="history-toolbar">
                        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                          <span
                            className={`worker-pill ${
                              workerStatus?.state === "running"
                                ? "running"
                                : workerStatus?.state === "paused_busy"
                                  ? "paused"
                                  : ""
                            }`}
                          >
                            {workerStatus?.message || wt.logs.defaultPathHint}
                          </span>
                        </div>
                        <div className="wx-row-actions">
                          <button
                            type="button"
                            className="wx-btn"
                            onClick={() => void refreshHistoryTimeline(selectedDate, historyScope)}
                          >
                            {wt.logs.refreshBtn}
                          </button>
                        </div>
                      </div>
                    </div>

                    {historySubTab === "timeline" ? (
                      <>
                    <div className="wx-card-pad timeline-card" ref={timelineCardRef}>
                      <div style={{ display: "flex", alignItems: "baseline", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                        <div className="wx-row-title">{wt.logs.timelineTitle}</div>
                        <span className="wx-row-desc" style={{ marginTop: 0 }}>
                          {wt.logs.hoverKeywordsHint}
                        </span>
                      </div>

                      {timeline.length === 0 ? (
                        <div className="wx-row-desc" style={{ padding: "8px 0" }}>
                          {historyScope === "cloud"
                            ? wt.scopeTabs.emptyCloudLogs
                            : wt.logs.emptyValue}
                        </div>
                      ) : (
                        <div className="timeline-track-outer" ref={timelineTrackRef}>
                          <div className="timeline-track-wrap">
                            <div className="timeline-axis-line" aria-hidden="true" />
                            {orderedTimeline.map((node, idx) => {
                              const active = node.date === selectedDate;
                              const isTop = idx % 2 === 0;
                              return (
                                <div
                                  key={node.date}
                                  ref={(el) => {
                                    timelineNodeRefs.current[node.date] = el;
                                  }}
                                  className={`timeline-node-slot ${isTop ? "is-top" : "is-bottom"} ${active ? "is-active" : ""}`}
                                >
                                  <div className="timeline-tick-stem" aria-hidden="true" />
                                  <button
                                    ref={(el) => {
                                      timelineBtnRefs.current[node.date] = el;
                                    }}
                                    type="button"
                                    className={`timeline-node-btn ${active ? "active" : ""}`}
                                    onMouseEnter={() => setHoveredDate(node.date)}
                                    onMouseLeave={() =>
                                      setHoveredDate((cur) => (cur === node.date ? null : cur))
                                    }
                                    onFocus={() => setHoveredDate(node.date)}
                                    onBlur={() =>
                                      setHoveredDate((cur) => (cur === node.date ? null : cur))
                                    }
                                    onClick={() => {
                                      setSelectedDate(node.date);
                                      void loadDayDetail(node.date, historyScope);
                                    }}
                                  >
                                    <div className="timeline-node-top">
                                      <span className="timeline-node-date">{node.date.slice(5)}</span>
                                      <span
                                        className={`wx-status-dot ${node.summarized ? "ok" : "warn"}`}
                                        title={node.summarized ? wt.logs.summarizedBadge : wt.logs.pendingBadge}
                                      />
                                    </div>
                                    <span className="timeline-node-meta">
                                      {wt.logs.entriesUnit(node.entry_count)}
                                      {node.project_count > 0
                                        ? ` · ${wt.logs.projectsUnit(node.project_count)}`
                                        : ""}
                                    </span>
                                  </button>
                                </div>
                              );
                            })}
                          </div>
                        </div>
                      )}
                    </div>

                    {selectedDate && dayDetail && (
                      <div className="wx-card-pad" style={{ gap: 14 }}>
                        <div className="day-summary-header">
                          <div>
                            <div className="wx-row-title">{selectedDate}</div>
                            <div className="wx-row-desc" style={{ marginTop: 2 }}>
                              {wt.logs.entriesUnit(dayDetail.entries.length)}
                            </div>
                          </div>
                          <div className="wx-row-actions">
                            <button
                              type="button"
                              className="wx-btn primary"
                              disabled={summarizingDate === selectedDate || dayDetail.entries.length === 0}
                              onClick={() => {
                                const target = selectedDate;
                                setSummarizingDate(target);
                                void invoke<DailyProjectSummary>("summarize_history_day_now", {
                                  date: target,
                                  scope: historyScope,
                                })
                                  .then(async () => {
                                    await refreshHistoryTimeline(target, historyScope);
                                    showToast(wt.logs.summaryDoneToast(target));
                                  })
                                  .catch((e) => showToast(String(e)))
                                  .finally(() => setSummarizingDate(null));
                              }}
                            >
                              {summarizingDate === selectedDate
                                ? wt.logs.summarizingBtn
                                : wt.logs.summarizeDayBtn}
                            </button>
                            <button
                              type="button"
                              className="wx-btn"
                              disabled={dayDetail.entries.length === 0}
                              onClick={() => {
                                const target = selectedDate;
                                void invoke<string>("export_day_log_markdown", {
                                  date: target,
                                  scope: historyScope,
                                })
                                  .then((md) => navigator.clipboard.writeText(md))
                                  .then(() => showToast(wt.toasts.copiedLog))
                                  .catch((e) => showToast(String(e)));
                              }}
                            >
                              {wt.logs.copyAllBtn}
                            </button>
                          </div>
                        </div>

                        {dayDetail.summary ? (
                          <>
                            {dayDetail.summary.keywords.length > 0 && (
                              <div className="kw-chip-row">
                                {dayDetail.summary.keywords.map((kw, i) => (
                                  <span key={i} className="kw-chip">
                                    {kw}
                                  </span>
                                ))}
                              </div>
                            )}

                            <div className="day-overview-box">
                              <div className="wx-row-desc" style={{ marginTop: 0, marginBottom: 4, fontWeight: 600 }}>
                                {wt.logs.overviewTitle}
                              </div>
                              <div>{dayDetail.summary.overview}</div>
                            </div>

                            <div>
                              <div className="wx-row-title" style={{ marginBottom: 8 }}>
                                {wt.logs.projectsTitle}
                              </div>
                              {dayDetail.summary.projects.length === 0 ? (
                                <div className="wx-row-desc">{wt.logs.noProjectsToday}</div>
                              ) : (
                                <div className="project-items-grid">
                                  {dayDetail.summary.projects.map((proj, pIdx) => (
                                    <div key={pIdx} className="project-item-card">
                                      <div className="project-item-head">
                                        <span className="project-item-name">{proj.name}</span>
                                        {proj.summary && (
                                          <span className="project-item-summary">{proj.summary}</span>
                                        )}
                                      </div>
                                      <ul className="project-action-list">
                                        {proj.actions.map((act, aIdx) => (
                                          <li key={aIdx} className="project-action-li">
                                            <span>• {act.detail}</span>
                                            <span className="ts-chip-group">
                                              {act.timestamps.map((ts) => (
                                                <button
                                                  key={ts}
                                                  type="button"
                                                  className="ts-chip"
                                                  onClick={() => {
                                                    const match = dayDetail.entries.find(
                                                      (e) => e.time === ts,
                                                    );
                                                    if (!match) return;
                                                    setHighlightedEntryId(match.id);
                                                    detailRefs.current[match.id]?.scrollIntoView({
                                                      behavior: "smooth",
                                                      block: "center",
                                                    });
                                                    if (highlightTimerRef.current !== null) {
                                                      window.clearTimeout(highlightTimerRef.current);
                                                    }
                                                    highlightTimerRef.current = window.setTimeout(() => {
                                                      setHighlightedEntryId(null);
                                                    }, 2400);
                                                  }}
                                                >
                                                  {ts}
                                                </button>
                                              ))}
                                            </span>
                                          </li>
                                        ))}
                                      </ul>
                                    </div>
                                  ))}
                                </div>
                              )}
                            </div>

                            {dayDetail.summary.misc_items.length > 0 && (
                              <details className="wx-advanced">
                                <summary>{wt.logs.miscTitle} ({dayDetail.summary.misc_items.length})</summary>
                                <div className="wx-advanced-body">
                                  <ul className="project-action-list">
                                    {dayDetail.summary.misc_items.map((m, mIdx) => (
                                      <li key={mIdx} className="project-action-li">
                                        <span>• {m.detail}</span>
                                        <span className="ts-chip-group">
                                          {m.timestamps.map((ts) => (
                                            <button
                                              key={ts}
                                              type="button"
                                              className="ts-chip"
                                              onClick={() => {
                                                const match = dayDetail.entries.find(
                                                  (e) => e.time === ts,
                                                );
                                                if (!match) return;
                                                setHighlightedEntryId(match.id);
                                                detailRefs.current[match.id]?.scrollIntoView({
                                                  behavior: "smooth",
                                                  block: "center",
                                                });
                                                if (highlightTimerRef.current !== null) {
                                                  window.clearTimeout(highlightTimerRef.current);
                                                }
                                                highlightTimerRef.current = window.setTimeout(() => {
                                                  setHighlightedEntryId(null);
                                                }, 2400);
                                              }}
                                            >
                                              {ts}
                                            </button>
                                          ))}
                                        </span>
                                      </li>
                                    ))}
                                  </ul>
                                </div>
                              </details>
                            )}
                          </>
                        ) : (
                          <div className="wx-row-desc">{wt.logs.noSummaryYet}</div>
                        )}

                        <div style={{ borderTop: "1px solid var(--border)", paddingTop: 12 }}>
                          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 10, flexWrap: "wrap", marginBottom: 10 }}>
                            <div className="wx-row-title">{wt.logs.detailsTitle}</div>
                            <label className="wx-logs-search-row">
                              <AppIcon name="search" size={14} />
                              <input
                                type="search"
                                placeholder={wt.logs.searchPlaceholder}
                                value={logSearch}
                                onChange={(e) => setLogSearch(e.target.value)}
                              />
                            </label>
                          </div>
                          {lastLearnedNotice && (
                            <div className="edit-learn-banner" style={{ marginBottom: 10 }}>
                              <span>{lastLearnedNotice}</span>
                              <button
                                type="button"
                                className="wx-btn"
                                style={{ padding: "3px 8px", fontSize: 11.5 }}
                                onClick={() => setHistorySubTab("memory")}
                              >
                                {wt.logs.subTabMemory}
                              </button>
                            </div>
                          )}
                          <div className="detail-entries-list">
                            {dayDetail.entries
                              .filter((entry) => {
                                const q = logSearch.trim().toLowerCase();
                                if (!q) return true;
                                return (
                                  entry.polished_text.toLowerCase().includes(q) ||
                                  entry.raw_text.toLowerCase().includes(q) ||
                                  (entry.app_context || "").toLowerCase().includes(q) ||
                                  entry.time.includes(q)
                                );
                              })
                              .map((entry) => {
                                const isEditingThis = editingEntryId === entry.id;
                                return (
                                  <div
                                    key={entry.id}
                                    ref={(el) => {
                                      detailRefs.current[entry.id] = el;
                                    }}
                                    className={`detail-entry-card ${
                                      highlightedEntryId === entry.id ? "highlighted" : ""
                                    }`}
                                  >
                                    <div className="detail-entry-meta">
                                      <span>
                                        <span className="detail-entry-time">{entry.time}</span> ·{" "}
                                        {entry.mode_label} ({entry.template_label} · {entry.model}
                                        {entry.duration_ms !== null ? ` · ${entry.duration_ms} ms` : ""})
                                        {entry.app_context && (
                                          <span className="detail-app-badge">{entry.app_context}</span>
                                        )}
                                        {entry.edited && (
                                          <span className="detail-edited-badge">{wt.logs.editedBadge}</span>
                                        )}
                                      </span>
                                      <span style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
                                        <span>{entry.delivery_status}</span>
                                        {!isEditingThis && (
                                          <button
                                            type="button"
                                            className="wx-btn"
                                            style={{ padding: "2px 9px", fontSize: 11.5 }}
                                            onClick={() => {
                                              setEditingEntryId(entry.id);
                                              setEditingEntryText(entry.polished_text || entry.raw_text);
                                            }}
                                          >
                                            {wt.logs.editBtn}
                                          </button>
                                        )}
                                      </span>
                                    </div>
                                    {isEditingThis ? (
                                      <div className="detail-entry-edit-box">
                                        <textarea
                                          className="detail-entry-textarea"
                                          value={editingEntryText}
                                          placeholder={wt.logs.editPlaceholder}
                                          onChange={(e) => setEditingEntryText(e.target.value)}
                                        />
                                        <div className="wx-row-actions">
                                          <button
                                            type="button"
                                            className="wx-btn primary"
                                            disabled={savingEntryEdit || !editingEntryText.trim()}
                                            onClick={async () => {
                                              if (!selectedDate) return;
                                              setSavingEntryEdit(true);
                                              try {
                                                const res = await invoke<EditHistoryEntryResult>(
                                                  "edit_history_entry_and_learn",
                                                  {
                                                    date: selectedDate,
                                                    entryId: entry.id,
                                                    newPolishedText: editingEntryText,
                                                    scope: historyScope,
                                                  },
                                                );
                                                setDayDetail((prev) =>
                                                  prev
                                                    ? {
                                                        ...prev,
                                                        entries: prev.entries.map((it) =>
                                                          it.id === res.entry.id ? res.entry : it,
                                                        ),
                                                      }
                                                    : prev,
                                                );
                                                setPersonalMemory(res.memory);
                                                setEditingEntryId(null);
                                                const learnedBits: string[] = [];
                                                for (const r of res.learned.learned_rules) {
                                                  learnedBits.push(`${r.wrong} → ${r.right}`);
                                                }
                                                for (const t of res.learned.learned_terms) {
                                                  learnedBits.push(`+${t.term}`);
                                                }
                                                for (const sn of res.learned.style_notes) {
                                                  learnedBits.push(sn);
                                                }
                                                const msg =
                                                  learnedBits.length > 0
                                                    ? `${wt.logs.editLearnedToast}：${learnedBits.join("；")}`
                                                    : wt.logs.editLearnedToast;
                                                setLastLearnedNotice(msg);
                                                showToast(msg);
                                              } catch (err) {
                                                showToast(String(err));
                                              } finally {
                                                setSavingEntryEdit(false);
                                              }
                                            }}
                                          >
                                            {wt.logs.saveEditBtn}
                                          </button>
                                          <button
                                            type="button"
                                            className="wx-btn"
                                            disabled={savingEntryEdit}
                                            onClick={() => setEditingEntryId(null)}
                                          >
                                            {wt.logs.cancelEditBtn}
                                          </button>
                                        </div>
                                      </div>
                                    ) : (
                                      <div className="detail-entry-polished">
                                        {entry.polished_text || entry.raw_text}
                                      </div>
                                    )}
                                    {entry.raw_text && entry.polished_text && entry.raw_text !== entry.polished_text && (
                                      <div className="detail-entry-raw">
                                        {wt.logs.rawLabel}: {entry.raw_text}
                                      </div>
                                    )}
                                  </div>
                                );
                              })}
                          </div>
                        </div>
                      </div>
                    )}
                      </>
                    ) : (
                      <>
                        {/* Personal Learning & Memory Center */}
                        <div className="wx-card-pad" style={{ gap: 10 }}>
                          <div className="memory-card-head">
                            <div className="memory-card-head-title">
                              <span className="wx-row-title">{wt.logs.subTabMemory}</span>
                              {personalMemory && (
                                <span className="wx-row-desc" style={{ marginTop: 0 }}>
                                  {wt.logs.memoryStats(
                                    personalMemory.style_profile.total_edits_learned,
                                    personalMemory.style_profile.total_entries_analyzed,
                                  )}
                                </span>
                              )}
                            </div>
                            <div className="wx-row-actions" style={{ alignItems: "center" }}>
                              {personalMemory && (
                                <label style={{ display: "inline-flex", alignItems: "center", gap: 6, marginRight: 4 }}>
                                  <span className="wx-row-desc" style={{ marginTop: 0 }}>
                                    {wt.logs.autoLearnTitle}
                                  </span>
                                  <Switch
                                    checked={personalMemory.style_profile.auto_learn_enabled}
                                    ariaLabel={wt.logs.autoLearnTitle}
                                    onToggle={async () => {
                                      const nextStyle: PersonalStyleProfile = {
                                        ...personalMemory.style_profile,
                                        auto_learn_enabled: !personalMemory.style_profile.auto_learn_enabled,
                                      };
                                      const updated = await invoke<PersonalMemoryStore>("update_personal_style_profile", {
                                        scope: historyScope,
                                        styleProfile: nextStyle,
                                      }).catch(() => null);
                                      if (updated) setPersonalMemory(updated);
                                    }}
                                  />
                                </label>
                              )}
                              <button
                                type="button"
                                className="wx-btn primary"
                                disabled={analyzingMemory}
                                onClick={async () => {
                                  setAnalyzingMemory(true);
                                  try {
                                    const mem = await invoke<PersonalMemoryStore>("analyze_history_for_memory", {
                                      scope: historyScope,
                                    });
                                    setPersonalMemory(mem);
                                    await refreshPersonalMemory(historyScope);
                                    showToast(wt.logs.editLearnedToast);
                                  } catch (err) {
                                    showToast(String(err));
                                  } finally {
                                    setAnalyzingMemory(false);
                                  }
                                }}
                              >
                                {analyzingMemory ? wt.logs.analyzingBtn : wt.logs.analyzeNowBtn}
                              </button>
                              <button
                                type="button"
                                className="wx-btn"
                                onClick={async () => {
                                  if (!window.confirm(wt.logs.clearMemoryConfirm)) return;
                                  const mem = await invoke<PersonalMemoryStore>("clear_personal_memory", {
                                    scope: historyScope,
                                  }).catch(() => null);
                                  if (mem) setPersonalMemory(mem);
                                }}
                              >
                                {wt.logs.clearMemoryBtn}
                              </button>
                            </div>
                          </div>
                        </div>

                        {personalMemory && (
                          <>
                            {/* 1. Learned Correction Rules */}
                            <div className="wx-card-pad" style={{ gap: 10 }}>
                              <div className="memory-card-head-title">
                                <span className="wx-row-title">{wt.logs.corrCardTitle}</span>
                                <span className="wx-row-desc" style={{ marginTop: 0 }}>{wt.logs.corrCardDesc}</span>
                              </div>
                              <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                                <input
                                  className="wx-input"
                                  style={{ flex: "1 1 150px" }}
                                  placeholder={wt.logs.corrWrongPlaceholder}
                                  value={newRuleWrong}
                                  onChange={(e) => setNewRuleWrong(e.target.value)}
                                />
                                <input
                                  className="wx-input"
                                  style={{ flex: "1 1 150px" }}
                                  placeholder={wt.logs.corrRightPlaceholder}
                                  value={newRuleRight}
                                  onChange={(e) => setNewRuleRight(e.target.value)}
                                />
                                <button
                                  type="button"
                                  className="wx-btn primary"
                                  disabled={!newRuleWrong.trim() || !newRuleRight.trim()}
                                  onClick={async () => {
                                    const updated = await invoke<PersonalMemoryStore>("upsert_memory_correction_rule", {
                                      scope: historyScope,
                                      wrong: newRuleWrong,
                                      right: newRuleRight,
                                      appContextHint: null,
                                    }).catch((e) => {
                                      showToast(String(e));
                                      return null;
                                    });
                                    if (updated) {
                                      setPersonalMemory(updated);
                                      setNewRuleWrong("");
                                      setNewRuleRight("");
                                    }
                                  }}
                                >
                                  {wt.logs.addRuleBtn}
                                </button>
                              </div>
                              {personalMemory.correction_rules.filter((r) => r.status !== "dismissed").length === 0 ? (
                                <div className="wx-row-desc">{wt.logs.emptyRules}</div>
                              ) : (
                                <div className="memory-list-stack">
                                  {personalMemory.correction_rules
                                    .filter((r) => r.status !== "dismissed")
                                    .map((rule) => (
                                      <div
                                        key={rule.id}
                                        className={`memory-item-row ${rule.status === "pending" ? "pending" : ""}`}
                                      >
                                        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                                          <span className={`memory-status-pill ${rule.status}`}>
                                            {rule.status === "active" ? wt.logs.statusActive : wt.logs.statusPending}
                                          </span>
                                          <strong>{rule.wrong}</strong>
                                          <span style={{ color: "var(--muted)" }}>→</span>
                                          <strong style={{ color: "var(--accent)" }}>{rule.right}</strong>
                                          <span className="wx-row-desc" style={{ marginTop: 0 }}>
                                            ×{rule.occurrences}{rule.app_context_hint ? ` · ${rule.app_context_hint}` : ""}
                                          </span>
                                        </div>
                                        <div className="wx-row-actions">
                                          {rule.status === "pending" ? (
                                            <button
                                              type="button"
                                              className="wx-btn primary"
                                              style={{ padding: "3px 10px", fontSize: 12 }}
                                              onClick={async () => {
                                                const u = await invoke<PersonalMemoryStore>("update_memory_rule_status", {
                                                  scope: historyScope,
                                                  ruleId: rule.id,
                                                  status: "active" as MemoryItemStatus,
                                                  delete: false,
                                                }).catch(() => null);
                                                if (u) setPersonalMemory(u);
                                              }}
                                            >
                                              {wt.logs.adoptBtn}
                                            </button>
                                          ) : (
                                            <button
                                              type="button"
                                              className="wx-btn"
                                              style={{ padding: "3px 10px", fontSize: 12 }}
                                              onClick={async () => {
                                                const u = await invoke<PersonalMemoryStore>("update_memory_rule_status", {
                                                  scope: historyScope,
                                                  ruleId: rule.id,
                                                  status: "pending" as MemoryItemStatus,
                                                  delete: false,
                                                }).catch(() => null);
                                                if (u) setPersonalMemory(u);
                                              }}
                                            >
                                              {wt.logs.pauseBtn}
                                            </button>
                                          )}
                                          <button
                                            type="button"
                                            className="wx-btn"
                                            style={{ padding: "3px 10px", fontSize: 12 }}
                                            onClick={async () => {
                                              const u = await invoke<PersonalMemoryStore>("update_memory_rule_status", {
                                                scope: historyScope,
                                                ruleId: rule.id,
                                                status: "dismissed" as MemoryItemStatus,
                                                delete: true,
                                              }).catch(() => null);
                                              if (u) setPersonalMemory(u);
                                            }}
                                          >
                                            {wt.logs.deleteBtn}
                                          </button>
                                        </div>
                                      </div>
                                    ))}
                                </div>
                              )}
                            </div>

                            {/* 2. Autonomous High-Frequency Terms (Collapsible Tag Cloud) */}
                            {(() => {
                              const visibleTerms = personalMemory.discovered_terms.filter(
                                (t) => t.status !== "dismissed",
                              );
                              return (
                                <div className="wx-card-pad" style={{ gap: 10 }}>
                                  <div className="memory-card-head">
                                    <div className="memory-card-head-title">
                                      <span className="wx-row-title">{wt.logs.termsCardTitle}</span>
                                      <span className="wx-row-desc" style={{ marginTop: 0 }}>
                                        {wt.logs.termsCardDesc}
                                      </span>
                                    </div>
                                    <div className="wx-row-actions" style={{ alignItems: "center" }}>
                                      <span className="memory-status-pill active">
                                        {wt.logs.termsCountBadge(visibleTerms.length)}
                                      </span>
                                      {visibleTerms.length > 0 && (
                                        <button
                                          type="button"
                                          className="wx-btn"
                                          style={{ padding: "3px 10px", fontSize: 12 }}
                                          onClick={() => setTermsExpanded((v) => !v)}
                                        >
                                          {termsExpanded ? wt.logs.collapseBtn : wt.logs.expandBtn}
                                        </button>
                                      )}
                                    </div>
                                  </div>
                                  {termsExpanded && (
                                    visibleTerms.length === 0 ? (
                                      <div className="wx-row-desc">{wt.logs.emptyTerms}</div>
                                    ) : (
                                      <div className="memory-chip-cloud">
                                        {visibleTerms.slice(0, 60).map((term) => (
                                          <span
                                            key={term.id}
                                            className="memory-term-chip"
                                            title={`${term.category} · ${term.days_seen.length}d`}
                                          >
                                            <strong>{term.term}</strong>
                                            <span className="memory-term-freq">×{term.frequency}</span>
                                            <button
                                              type="button"
                                              className="memory-term-del"
                                              aria-label={wt.logs.deleteBtn}
                                              onClick={async () => {
                                                const u = await invoke<PersonalMemoryStore>(
                                                  "update_discovered_term_status",
                                                  {
                                                    scope: historyScope,
                                                    termId: term.id,
                                                    status: "dismissed" as MemoryItemStatus,
                                                    delete: false,
                                                  },
                                                ).catch(() => null);
                                                if (u) setPersonalMemory(u);
                                              }}
                                            >
                                              ×
                                            </button>
                                          </span>
                                        ))}
                                      </div>
                                    )
                                  )}
                                </div>
                              );
                            })()}

                            {/* 3. Per-App Expression Profiles */}
                            <div className="wx-card-pad" style={{ gap: 10 }}>
                              <div className="memory-card-head-title">
                                <span className="wx-row-title">{wt.logs.appCardTitle}</span>
                                <span className="wx-row-desc" style={{ marginTop: 0 }}>{wt.logs.appCardDesc}</span>
                              </div>
                              {personalMemory.app_profiles.length === 0 ? (
                                <div className="wx-row-desc">{wt.logs.emptyApps}</div>
                              ) : (
                                <div className="memory-two-col">
                                  {personalMemory.app_profiles.map((prof) => (
                                    <div key={prof.app_key} className="memory-sub-card">
                                      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                                        <div>
                                          <strong>{prof.display_name}</strong>
                                          <div className="wx-row-desc" style={{ marginTop: 2 }}>
                                            {wt.logs.appSamplesUnit(prof.sample_count)} · {prof.tone_hint} · {prof.punctuation_pref}
                                          </div>
                                        </div>
                                        <Switch
                                          checked={prof.enabled}
                                          ariaLabel={prof.display_name}
                                          onToggle={async () => {
                                            const nextProf: AppStyleProfile = { ...prof, enabled: !prof.enabled };
                                            const u = await invoke<PersonalMemoryStore>("upsert_app_style_profile", {
                                              scope: historyScope,
                                              profile: nextProf,
                                            }).catch(() => null);
                                            if (u) setPersonalMemory(u);
                                          }}
                                        />
                                      </div>
                                      <div style={{ display: "flex", gap: 6 }}>
                                        <input
                                          className="wx-input"
                                          placeholder={wt.logs.appCustomPlaceholder}
                                          value={editingAppCustom[prof.app_key] ?? prof.custom_instruction}
                                          onChange={(e) =>
                                            setEditingAppCustom((prev) => ({
                                              ...prev,
                                              [prof.app_key]: e.target.value,
                                            }))
                                          }
                                        />
                                        <button
                                          type="button"
                                          className="wx-btn"
                                          onClick={async () => {
                                            const nextProf: AppStyleProfile = {
                                              ...prof,
                                              custom_instruction: editingAppCustom[prof.app_key] ?? prof.custom_instruction,
                                            };
                                            const u = await invoke<PersonalMemoryStore>("upsert_app_style_profile", {
                                              scope: historyScope,
                                              profile: nextProf,
                                            }).catch(() => null);
                                            if (u) {
                                              setPersonalMemory(u);
                                              showToast(wt.logs.editLearnedToast);
                                            }
                                          }}
                                        >
                                          {wt.logs.saveBtn}
                                        </button>
                                      </div>
                                    </div>
                                  ))}
                                </div>
                              )}
                            </div>

                            {/* 4. Per-Project Glossaries & Active Focus */}
                            <div className="wx-card-pad" style={{ gap: 10 }}>
                              <div className="memory-card-head-title">
                                <span className="wx-row-title">{wt.logs.projCardTitle}</span>
                                <span className="wx-row-desc" style={{ marginTop: 0 }}>{wt.logs.projCardDesc}</span>
                              </div>
                              <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                                <input
                                  className="wx-input"
                                  style={{ flex: "1 1 150px" }}
                                  placeholder={wt.logs.projNamePlaceholder}
                                  value={newProjName}
                                  onChange={(e) => setNewProjName(e.target.value)}
                                />
                                <input
                                  className="wx-input"
                                  style={{ flex: "2 1 210px" }}
                                  placeholder={wt.logs.projGlossaryPlaceholder}
                                  value={newProjGlossary}
                                  onChange={(e) => setNewProjGlossary(e.target.value)}
                                />
                                <button
                                  type="button"
                                  className="wx-btn primary"
                                  disabled={!newProjName.trim()}
                                  onClick={async () => {
                                    const terms = newProjGlossary
                                      .split(/[,，、;；]/)
                                      .map((s) => s.trim())
                                      .filter(Boolean);
                                    const proj: ProjectMemory = {
                                      id: "",
                                      name: newProjName.trim(),
                                      aliases: [],
                                      glossary: terms,
                                      recent_context: "",
                                      active_dates: [],
                                      enabled: true,
                                      updated_at: "",
                                    };
                                    const u = await invoke<PersonalMemoryStore>("upsert_project_memory", {
                                      scope: historyScope,
                                      project: proj,
                                    }).catch((e) => {
                                      showToast(String(e));
                                      return null;
                                    });
                                    if (u) {
                                      setPersonalMemory(u);
                                      setNewProjName("");
                                      setNewProjGlossary("");
                                    }
                                  }}
                                >
                                  {wt.logs.addProjBtn}
                                </button>
                              </div>
                              {personalMemory.project_memories.length === 0 ? (
                                <div className="wx-row-desc">{wt.logs.emptyProjects}</div>
                              ) : (
                                <div className="memory-two-col">
                                  {personalMemory.project_memories.map((proj) => {
                                    const isFocused = personalMemory.active_focus_project === proj.name;
                                    return (
                                      <div key={proj.id} className="memory-sub-card">
                                        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                                          <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                                            <strong>{proj.name}</strong>
                                            {isFocused && (
                                              <span className="memory-status-pill active">{wt.logs.projFocusActive}</span>
                                            )}
                                          </div>
                                          <div className="wx-row-actions">
                                            <button
                                              type="button"
                                              className={`wx-btn ${isFocused ? "primary" : ""}`}
                                              style={{ padding: "2px 8px", fontSize: 11.5 }}
                                              onClick={async () => {
                                                const u = await invoke<PersonalMemoryStore>("set_active_focus_project", {
                                                  scope: historyScope,
                                                  projectName: isFocused ? null : proj.name,
                                                }).catch(() => null);
                                                if (u) setPersonalMemory(u);
                                              }}
                                            >
                                              {isFocused ? wt.logs.projClearFocusBtn : wt.logs.projFocusBtn}
                                            </button>
                                            <button
                                              type="button"
                                              className="wx-btn"
                                              style={{ padding: "2px 8px", fontSize: 11.5 }}
                                              onClick={async () => {
                                                const u = await invoke<PersonalMemoryStore>("delete_project_memory", {
                                                  scope: historyScope,
                                                  projectId: proj.id,
                                                }).catch(() => null);
                                                if (u) setPersonalMemory(u);
                                              }}
                                            >
                                              {wt.logs.deleteBtn}
                                            </button>
                                          </div>
                                        </div>
                                        {proj.recent_context && (
                                          <div className="wx-row-desc" style={{ marginTop: 0 }}>
                                            {proj.recent_context}
                                          </div>
                                        )}
                                        <div style={{ display: "flex", gap: 6 }}>
                                          <input
                                            className="wx-input"
                                            placeholder={wt.logs.projGlossaryPlaceholder}
                                            value={editingProjGlossary[proj.id] ?? proj.glossary.join(", ")}
                                            onChange={(e) =>
                                              setEditingProjGlossary((prev) => ({
                                                ...prev,
                                                [proj.id]: e.target.value,
                                              }))
                                            }
                                          />
                                          <button
                                            type="button"
                                            className="wx-btn"
                                            onClick={async () => {
                                              const terms = (editingProjGlossary[proj.id] ?? "")
                                                .split(/[,，、;；]/)
                                                .map((s) => s.trim())
                                                .filter(Boolean);
                                              const u = await invoke<PersonalMemoryStore>("upsert_project_memory", {
                                                scope: historyScope,
                                                project: { ...proj, glossary: terms },
                                              }).catch(() => null);
                                              if (u) {
                                                setPersonalMemory(u);
                                                showToast(wt.logs.editLearnedToast);
                                              }
                                            }}
                                          >
                                            {wt.logs.saveBtn}
                                          </button>
                                        </div>
                                      </div>
                                    );
                                  })}
                                </div>
                              )}
                            </div>

                            {/* 5. Personal Formatting & Tone Habit Card */}
                            <div className="wx-card-pad" style={{ gap: 10 }}>
                              <div className="wx-row-title">{wt.logs.styleCardTitle}</div>
                              <div className="memory-check-grid">
                                {(
                                  [
                                    ["avoid_trailing_period_in_chat", wt.logs.styleNoPeriodChat],
                                    ["prefer_bullet_lists_for_long", wt.logs.styleBulletLong],
                                    ["prefer_arabic_numbers", wt.logs.styleArabicNum],
                                    ["prefer_cjk_latin_spacing", wt.logs.styleCjkSpace],
                                  ] as const
                                ).map(([field, label]) => (
                                  <label key={field} className="memory-check-item">
                                    <input
                                      type="checkbox"
                                      checked={personalMemory.style_profile[field]}
                                      onChange={async (e) => {
                                        const nextStyle: PersonalStyleProfile = {
                                          ...personalMemory.style_profile,
                                          [field]: e.target.checked,
                                        };
                                        const u = await invoke<PersonalMemoryStore>("update_personal_style_profile", {
                                          scope: historyScope,
                                          styleProfile: nextStyle,
                                        }).catch(() => null);
                                        if (u) setPersonalMemory(u);
                                      }}
                                    />
                                    <span>{label}</span>
                                  </label>
                                ))}
                              </div>
                              <div>
                                <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                                  {wt.logs.styleNotesLabel}
                                </div>
                                <div style={{ display: "flex", gap: 8 }}>
                                  <input
                                    className="wx-input"
                                    placeholder={wt.logs.styleNotesPlaceholder}
                                    value={draftStyleNotes}
                                    onChange={(e) => setDraftStyleNotes(e.target.value)}
                                  />
                                  <button
                                    type="button"
                                    className="wx-btn primary"
                                    onClick={async () => {
                                      const nextStyle: PersonalStyleProfile = {
                                        ...personalMemory.style_profile,
                                        custom_notes: draftStyleNotes,
                                      };
                                      const u = await invoke<PersonalMemoryStore>("update_personal_style_profile", {
                                        scope: historyScope,
                                        styleProfile: nextStyle,
                                      }).catch(() => null);
                                      if (u) {
                                        setPersonalMemory(u);
                                        showToast(wt.logs.editLearnedToast);
                                      }
                                    }}
                                  >
                                    {wt.logs.saveBtn}
                                  </button>
                                </div>
                              </div>
                            </div>
                          </>
                        )}
                      </>
                    )}
                  </>
                )}
              </>
            )}

            {tab === "engine" && cfg && (
              <>
                <h1 className="wx-page-title">{wt.engine.title}</h1>

                <div className="shion-hero" style={{ minHeight: 138 }}>
                  <div className="shion-hero-bg" aria-hidden="true" />
                  <div className="shion-hero-content">
                    <h2 className="shion-hero-title">{wt.engine.title}</h2>
                    <div className="shion-hero-kbd-row">
                      <span
                        className="worker-pill"
                        style={{
                          background: asrStatus?.ready ? "#e7f8f4" : "#f1f5f9",
                          color: asrStatus?.ready ? "#106e5d" : "var(--muted)",
                          borderColor: "transparent",
                        }}
                      >
                        {asrStatus?.ready ? wt.engine.asrReadyBadge : wt.engine.asrPendingBadge}
                      </span>
                      <span
                        className="worker-pill"
                        style={{
                          background: llmOnline ? "#e7f8f4" : "#eff6ff",
                          color: llmOnline ? "#106e5d" : "var(--accent)",
                          borderColor: "transparent",
                        }}
                      >
                        {isCloudEngine
                          ? cloudHasKey
                            ? wt.engine.cloudStatusReady(
                                cfg.cloud_api?.provider_name || "DeepSeek",
                                cfg.cloud_api?.model || "deepseek-chat",
                              )
                            : wt.engine.cloudStatusNoKey
                          : llmOnline
                            ? wt.engine.llmReadyBadge
                            : snapshot?.llm_server_running
                              ? wt.engine.llmLoadingBadge
                              : wt.engine.llmOfflineBadge}
                      </span>
                    </div>
                  </div>
                  <AppIcon name="spark" size={18} className="shion-hero-spark" />
                  <ShionAnimatedHero scenario="engine" size={136} />
                </div>

                {/* Step 1: Local Prerequisite ASR Engine */}
                <div className="engine-step-header">
                  <span className="engine-step-badge">{wt.engine.step1Badge}</span>
                  <span className="engine-step-title">{wt.engine.step1Title}</span>
                </div>

                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="voice" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-head-inline" style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                          <span className="wx-row-title">{wt.engine.asrTitle}</span>
                          <span className="wx-tier-badge">{wt.engine.asrMandatoryBadge}</span>
                        </div>
                        <div className="wx-row-desc">
                          {asrStatus?.ready
                            ? asrStatus.active_engine_label
                            : asrStatus?.message ?? wt.engine.asrUnchecked}
                        </div>
                      </div>
                    </div>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={async () => {
                        await invoke("reload_asr_engine");
                        void refreshEngines();
                        showToast(wt.toasts.asrReloaded);
                      }}
                    >
                      {wt.engine.reloadBtn}
                    </button>
                  </div>

                  {/* Pass-2 Precision Selector */}
                  <div className="wx-card-pad" style={{ borderTop: "1px solid var(--border)" }}>
                    <div className="wx-row-desc" style={{ marginBottom: 8 }}>
                      {wt.engine.asrPrecisionLabel}
                    </div>
                    <div className="wx-asr-mode-grid">
                      <button
                        type="button"
                        className={`wx-asr-mode-card ${asrEngineMode === "sense_voice" ? "selected" : ""}`}
                        onClick={() => {
                          if (asrEngineMode !== "sense_voice") {
                            void persistConfigPatch(
                              { asr_engine_mode: "sense_voice" },
                              wt.toasts.asrModeSenseVoice,
                            ).then(() => refreshEngines());
                          }
                        }}
                      >
                        <div className="wx-engine-mode-head">
                          <span className="wx-asr-mode-title">{wt.engine.asrSenseVoiceTitle}</span>
                          {asrEngineMode === "sense_voice" && (
                            <span className="wx-tier-badge">{wt.engine.activeBadge}</span>
                          )}
                        </div>
                        <div className="wx-row-desc">{wt.engine.asrSenseVoiceDesc}</div>
                      </button>

                      <button
                        type="button"
                        className={`wx-asr-mode-card ${asrEngineMode === "whisper_turbo" ? "selected" : ""}`}
                        onClick={() => {
                          if (asrEngineMode !== "whisper_turbo") {
                            void persistConfigPatch(
                              { asr_engine_mode: "whisper_turbo" },
                              wt.toasts.asrModeWhisper,
                            ).then(() => refreshEngines());
                          }
                        }}
                      >
                        <div className="wx-engine-mode-head">
                          <span className="wx-asr-mode-title">{wt.engine.asrWhisperTitle}</span>
                          <span className="wx-tier-badge">
                            {asrEngineMode === "whisper_turbo"
                              ? wt.engine.activeBadge
                              : whisperStatus?.installed
                                ? wt.engine.whisperBadgeInstalled
                                : wt.engine.whisperBadgeNotInstalled}
                          </span>
                        </div>
                        <div className="wx-row-desc">{wt.engine.asrWhisperDesc}</div>
                      </button>

                      <button
                        type="button"
                        className={`wx-asr-mode-card ${asrEngineMode === "qwen3_asr_06b" ? "selected" : ""}`}
                        onClick={() => {
                          if (asrEngineMode !== "qwen3_asr_06b") {
                            void persistConfigPatch(
                              { asr_engine_mode: "qwen3_asr_06b" },
                              wt.toasts.asrModeQwen306B,
                            ).then(() => refreshEngines());
                          }
                        }}
                      >
                        <div className="wx-engine-mode-head">
                          <span className="wx-asr-mode-title">{wt.engine.asrQwen306Title}</span>
                          <span className="wx-tier-badge">
                            {asrEngineMode === "qwen3_asr_06b"
                              ? wt.engine.activeBadge
                              : asrStatus?.qwen3_06b_present
                                ? wt.engine.whisperBadgeInstalled
                                : wt.engine.whisperBadgeNotInstalled}
                          </span>
                        </div>
                        <div className="wx-row-desc">{wt.engine.asrQwen306Desc}</div>
                      </button>

                      <button
                        type="button"
                        className={`wx-asr-mode-card ${asrEngineMode === "qwen3_asr_17b" ? "selected" : ""}`}
                        onClick={() => {
                          if (asrEngineMode !== "qwen3_asr_17b") {
                            void persistConfigPatch(
                              { asr_engine_mode: "qwen3_asr_17b" },
                              wt.toasts.asrModeQwen317B,
                            ).then(() => refreshEngines());
                          }
                        }}
                      >
                        <div className="wx-engine-mode-head">
                          <span className="wx-asr-mode-title">{wt.engine.asrQwen317Title}</span>
                          <span className="wx-tier-badge">
                            {asrEngineMode === "qwen3_asr_17b"
                              ? wt.engine.activeBadge
                              : asrStatus?.qwen3_17b_present
                                ? wt.engine.whisperBadgeInstalled
                                : wt.engine.whisperBadgeNotInstalled}
                          </span>
                        </div>
                        <div className="wx-row-desc">{wt.engine.asrQwen317Desc}</div>
                      </button>
                    </div>

                    <div
                      style={{
                        display: "flex",
                        alignItems: "center",
                        gap: 8,
                        flexWrap: "wrap",
                        marginTop: 10,
                        paddingTop: 10,
                        borderTop: "1px dashed var(--border)",
                      }}
                    >
                      <span className="wx-row-desc" style={{ margin: 0 }}>
                        {wt.engine.asrMirrorLabel}：
                      </span>
                      <div className="wx-select-wrap" style={{ minWidth: 250 }}>
                        <select
                          className="wx-select"
                          aria-label={wt.engine.asrMirrorLabel}
                          value={
                            cfg?.download_mirror === "github_official" ||
                            cfg?.download_mirror === "custom"
                              ? cfg.download_mirror
                              : "cn_mirror"
                          }
                          onChange={(e) => {
                            const val = e.target.value as DownloadMirror;
                            void persistConfigPatch(
                              { download_mirror: val },
                              wt.toasts.mirrorSwitched,
                            );
                          }}
                        >
                          <option value="cn_mirror">{wt.engine.mirrorCn}</option>
                          <option value="github_official">{wt.engine.mirrorOfficial}</option>
                          <option value="custom">{wt.engine.mirrorCustom}</option>
                        </select>
                        <SelectChevron />
                      </div>
                      {cfg?.download_mirror === "custom" && (
                        <>
                          <input
                            type="text"
                            className="wx-input"
                            style={{ flex: 1, minWidth: 220 }}
                            placeholder={wt.engine.mirrorCustomPlaceholder}
                            value={draftCustomMirror}
                            onChange={(e) => setDraftCustomMirror(e.target.value)}
                          />
                          <button
                            type="button"
                            className="wx-btn"
                            onClick={() =>
                              void persistConfigPatch(
                                { custom_mirror_base: draftCustomMirror.trim() },
                                wt.toasts.mirrorSwitched,
                              )
                            }
                          >
                            {wt.engine.mirrorCustomSaveBtn}
                          </button>
                        </>
                      )}
                    </div>

                    {(asrEngineMode === "whisper_turbo" || whisperInstalling) && (
                      <div className="wx-whisper-panel">
                        {!whisperStatus?.installed || whisperInstalling ? (
                          <>
                            <div className="wx-row-desc" style={{ marginTop: 0 }}>
                              {wt.engine.whisperInstallHint}
                            </div>
                            {whisperProgress && (whisperInstalling || whisperProgress.failed) && (
                              <div className="wx-whisper-progress-box">
                                <div className="wx-progress-track">
                                  <div
                                    className="wx-progress-fill"
                                    style={{ width: `${Math.max(2, whisperProgress.percent)}%` }}
                                  />
                                </div>
                                <div className="wx-whisper-progress-meta">
                                  <span>{whisperProgress.detail}</span>
                                  <span>
                                    {whisperProgress.total_mb > 0
                                      ? `${whisperProgress.downloaded_mb.toFixed(1)} / ${whisperProgress.total_mb.toFixed(1)} MB`
                                      : `${whisperProgress.percent.toFixed(0)}%`}
                                    {whisperProgress.speed_mb_s > 0
                                      ? ` · ${whisperProgress.speed_mb_s.toFixed(1)} MB/s`
                                      : ""}
                                  </span>
                                </div>
                              </div>
                            )}
                            <div className="wx-row-actions">
                              <button
                                type="button"
                                className="wx-btn primary"
                                disabled={whisperInstalling}
                                onClick={async () => {
                                  setWhisperInstalling(true);
                                  setWhisperProgress(null);
                                  try {
                                    await invoke("install_whisper_turbo");
                                  } catch (err) {
                                    setWhisperInstalling(false);
                                    showToast(wt.toasts.whisperInstallFailed(String(err)));
                                  }
                                }}
                              >
                                <AppIcon name="download" size={14} />
                                {whisperInstalling
                                  ? wt.engine.whisperDownloadingBtn
                                  : wt.engine.whisperInstallBtn}
                              </button>
                              {whisperInstalling && (
                                <button
                                  type="button"
                                  className="wx-btn"
                                  onClick={() => void invoke("cancel_whisper_install")}
                                >
                                  {wt.engine.whisperCancelBtn}
                                </button>
                              )}
                            </div>
                          </>
                        ) : (
                          <div className="wx-whisper-ready-row">
                            <div className="wx-row-text">
                              <div className="wx-row-title" style={{ fontSize: 13 }}>
                                {whisperOnline
                                  ? whisperStatus.cuda_ready
                                    ? wt.engine.whisperReadyGpu
                                    : wt.engine.whisperReadyCpu
                                  : whisperStatus.server_running || snapshot?.whisper_server_running
                                    ? wt.engine.whisperLoading
                                    : wt.engine.whisperStopped}
                              </div>
                              <div className="wx-row-desc" style={{ wordBreak: "break-all" }}>
                                {whisperStatus.model_path}
                              </div>
                            </div>
                            <div className="wx-row-actions">
                              <button
                                type="button"
                                className="wx-btn primary"
                                onClick={async () => {
                                  try {
                                    await invoke("start_whisper_server");
                                    showToast(wt.toasts.whisperStarting);
                                  } catch (err) {
                                    showToast(wt.toasts.whisperStartFailed(String(err)));
                                  }
                                }}
                              >
                                {wt.engine.startBtn}
                              </button>
                              <button
                                type="button"
                                className="wx-btn"
                                onClick={() =>
                                  void invoke("stop_whisper_server").then(() => refreshEngines())
                                }
                              >
                                {wt.engine.stopBtn}
                              </button>
                              <button type="button" className="wx-btn" onClick={refreshEngines}>
                                {wt.engine.checkBtn}
                              </button>
                            </div>
                          </div>
                        )}
                      </div>
                    )}

                    {(asrEngineMode === "qwen3_asr_06b" ||
                      asrEngineMode === "qwen3_asr_17b" ||
                      qwen3InstallingVariant !== null) &&
                      (() => {
                        const activeVariant: "0.6b" | "1.7b" =
                          qwen3InstallingVariant ??
                          (asrEngineMode === "qwen3_asr_17b" ? "1.7b" : "0.6b");
                        const isInstalled =
                          activeVariant === "1.7b"
                            ? Boolean(asrStatus?.qwen3_17b_present)
                            : Boolean(asrStatus?.qwen3_06b_present);
                        const isDownloadingThis = qwen3InstallingVariant !== null;
                        const modelDirDisplay =
                          activeVariant === "1.7b"
                            ? asrStatus?.qwen3_17b_dir || ""
                            : asrStatus?.qwen3_06b_dir || "";

                        return (
                          <div className="wx-whisper-panel">
                            {!isInstalled || isDownloadingThis ? (
                              <>
                                <div className="wx-row-desc" style={{ marginTop: 0 }}>
                                  {activeVariant === "1.7b"
                                    ? wt.engine.qwen3InstallHint17
                                    : wt.engine.qwen3InstallHint06}
                                </div>
                                {qwen3Progress &&
                                  (isDownloadingThis || qwen3Progress.failed) && (
                                    <div className="wx-whisper-progress-box">
                                      <div className="wx-progress-track">
                                        <div
                                          className="wx-progress-fill"
                                          style={{ width: `${Math.max(2, qwen3Progress.percent)}%` }}
                                        />
                                      </div>
                                      <div className="wx-whisper-progress-meta">
                                        <span>{qwen3Progress.detail}</span>
                                        <span>
                                          {qwen3Progress.total_mb > 0
                                            ? `${qwen3Progress.downloaded_mb.toFixed(1)} / ${qwen3Progress.total_mb.toFixed(1)} MB`
                                            : `${qwen3Progress.percent.toFixed(0)}%`}
                                          {qwen3Progress.speed_mb_s > 0
                                            ? ` · ${qwen3Progress.speed_mb_s.toFixed(1)} MB/s`
                                            : ""}
                                        </span>
                                      </div>
                                    </div>
                                  )}
                                <div className="wx-row-actions">
                                  <button
                                    type="button"
                                    className="wx-btn primary"
                                    disabled={isDownloadingThis}
                                    onClick={async () => {
                                      setQwen3InstallingVariant(activeVariant);
                                      setQwen3Progress(null);
                                      try {
                                        await invoke("install_qwen3_asr", {
                                          variant: activeVariant,
                                        });
                                      } catch (err) {
                                        setQwen3InstallingVariant(null);
                                        showToast(wt.toasts.qwen3InstallFailed(String(err)));
                                      }
                                    }}
                                  >
                                    <AppIcon name="download" size={14} />
                                    {isDownloadingThis
                                      ? wt.engine.whisperDownloadingBtn
                                      : activeVariant === "1.7b"
                                        ? wt.engine.qwen3InstallBtn17
                                        : wt.engine.qwen3InstallBtn06}
                                  </button>
                                  {isDownloadingThis && (
                                    <button
                                      type="button"
                                      className="wx-btn"
                                      onClick={() => void invoke("cancel_qwen3_asr_install")}
                                    >
                                      {wt.engine.whisperCancelBtn}
                                    </button>
                                  )}
                                </div>
                              </>
                            ) : (
                              <div className="wx-whisper-ready-row">
                                <div className="wx-row-text">
                                  <div className="wx-row-title" style={{ fontSize: 13 }}>
                                    {activeVariant === "1.7b"
                                      ? wt.engine.asrQwen317Title
                                      : wt.engine.asrQwen306Title}
                                  </div>
                                  <div className="wx-row-desc">{wt.engine.qwen3ReadyDesc}</div>
                                  {modelDirDisplay && (
                                    <div className="wx-row-desc" style={{ wordBreak: "break-all" }}>
                                      {modelDirDisplay}
                                    </div>
                                  )}
                                </div>
                                <div className="wx-row-actions">
                                  <button
                                    type="button"
                                    className="wx-btn"
                                    onClick={async () => {
                                      await invoke("reload_asr_engine");
                                      void refreshEngines();
                                      showToast(wt.toasts.asrReloaded);
                                    }}
                                  >
                                    {wt.engine.reloadBtn}
                                  </button>
                                </div>
                              </div>
                            )}
                          </div>
                        );
                      })()}
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.engine.contextTitle}</div>
                      <div className="wx-row-desc">
                        {snapshot?.context_preview
                          ? wt.engine.contextActive(snapshot.context_preview)
                          : wt.engine.contextEmpty}
                      </div>
                    </div>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() => {
                        void invoke("clear_context");
                        showToast(wt.toasts.contextCleared);
                      }}
                    >
                      {wt.engine.clearBtn}
                    </button>
                  </div>
                </div>

                {/* Step 2: Text Refinement LLM (Local Offline vs Cloud API) */}
                <div className="engine-step-header">
                  <span className="engine-step-badge">{wt.engine.step2Badge}</span>
                  <span className="engine-step-title">{wt.engine.step2Title}</span>
                </div>

                <div className="wx-engine-pair-grid">
                  <button
                    type="button"
                    className={`wx-engine-mode-card ${!isCloudEngine ? "selected" : ""}`}
                    onClick={() => {
                      if (isCloudEngine) {
                        void persistConfigPatch(
                          { engine_source: "local" },
                          wt.toasts.localSwitched,
                        );
                      }
                    }}
                  >
                    <div className="wx-engine-mode-body">
                      <div className="wx-engine-mode-head">
                        <AppIcon name="engine" size={18} />
                        <span className="wx-engine-mode-title">{wt.engine.localCardTitle}</span>
                        {!isCloudEngine && (
                          <span className="wx-tier-badge">{wt.engine.activeBadge}</span>
                        )}
                      </div>
                      <div className="wx-engine-mode-desc">{wt.engine.localCardDesc}</div>
                      <div className="wx-engine-mode-meta">
                        {cfg.llm_model} · {cfg.llm_backend.toUpperCase()}
                      </div>
                    </div>
                    <img
                      src={SHION_POSES.pickUp}
                      alt="Shion Local"
                      className="wx-engine-mode-art"
                    />
                  </button>

                  <button
                    type="button"
                    className={`wx-engine-mode-card ${isCloudEngine ? "selected" : ""}`}
                    onClick={() => {
                      if (!isCloudEngine) {
                        requestCloudActivation((privacyPatch) =>
                          persistConfigPatch(
                            { ...privacyPatch, engine_source: "cloud" },
                            wt.toasts.cloudSwitched,
                          ),
                        );
                      }
                    }}
                  >
                    <div className="wx-engine-mode-body">
                      <div className="wx-engine-mode-head">
                        <AppIcon name="spark" size={18} />
                        <span className="wx-engine-mode-title">{wt.engine.cloudCardTitle}</span>
                        <span className="wx-tier-badge">
                          {isCloudEngine ? wt.engine.activeBadge : wt.engine.recommendedBadge}
                        </span>
                      </div>
                      <div className="wx-engine-mode-desc">{wt.engine.cloudCardDesc}</div>
                      <div className="wx-engine-mode-meta">
                        {cloudHasKey
                          ? `${cfg.cloud_api?.provider_name || detectedCloud?.provider_name || "DeepSeek"} · ${cfg.cloud_api?.model || detectedCloud?.model || "deepseek-chat"}`
                          : wt.engine.cloudStatusNoKey}
                      </div>
                    </div>
                    <img
                      src={SHION_POSES.vibeCode}
                      alt="Shion Cloud"
                      className="wx-engine-mode-art"
                    />
                  </button>
                </div>

                {isCloudEngine ? (
                  <div className="wx-card">
                    <div className="wx-row">
                      <div className="wx-row-left">
                        <div className="wx-iconbox">
                          <AppIcon name="help" size={18} />
                        </div>
                        <div className="wx-row-text">
                          <div className="wx-row-title">{wt.engine.cloudGuideTitle}</div>
                          {wt.engine.cloudGuideDesc && (
                            <div className="wx-row-desc">{wt.engine.cloudGuideDesc}</div>
                          )}
                        </div>
                      </div>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() =>
                          void invoke("open_external_url", {
                            url: "https://platform.deepseek.com/api_keys",
                          })
                        }
                      >
                        {wt.engine.openDeepSeekBtn}
                      </button>
                    </div>

                    <div className="wx-card-pad" style={{ borderTop: "1px solid var(--border)" }}>
                      <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
                        <div>
                          <div className="wx-row-desc" style={{ marginBottom: 6 }}>
                            {wt.engine.presetLabel}
                          </div>
                          <div className="wx-preset-chips">
                            {CLOUD_PROVIDER_PRESETS.map((preset) => {
                              const active =
                                draftCloudApi.base_url
                                  .toLowerCase()
                                  .includes(
                                    preset.baseUrl.replace(/^https?:\/\//, "").split("/")[0],
                                  ) && draftCloudApi.model === preset.model;
                              return (
                                <button
                                  key={preset.id}
                                  type="button"
                                  className={`wx-preset-chip ${active ? "selected" : ""}`}
                                  onClick={() =>
                                    setDraftCloudApi((prev) => ({
                                      ...prev,
                                      provider_name: preset.providerName,
                                      api_format: preset.format,
                                      base_url: preset.baseUrl,
                                      model: preset.model,
                                    }))
                                  }
                                >
                                  {preset.label}
                                </button>
                              );
                            })}
                          </div>
                        </div>

                        <div>
                          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, marginBottom: 4, flexWrap: "wrap" }}>
                            <div className="wx-row-desc" style={{ marginTop: 0 }}>
                              {wt.engine.apiKeyLabel}
                            </div>
                            {cloudKeyEncrypted && (
                              <span className="cloud-key-encrypted-badge">
                                <AppIcon name="lock" size={12} />
                                <span>{wt.engine.apiKeyEncryptedBadge(snapshot?.cloud_api_key_masked || "••••")}</span>
                              </span>
                            )}
                          </div>
                          <div style={{ display: "flex", gap: 8 }}>
                            <input
                              type={showCloudKey ? "text" : "password"}
                              className="wx-input"
                              placeholder={
                                cloudKeyEncrypted
                                  ? wt.engine.apiKeyEncryptedPlaceholder
                                  : wt.engine.apiKeyPlaceholder
                              }
                              value={draftCloudApi.api_key}
                              onChange={(e) =>
                                setDraftCloudApi((prev) => ({ ...prev, api_key: e.target.value }))
                              }
                            />
                            <button
                              type="button"
                              className="wx-btn"
                              onClick={() => setShowCloudKey((v) => !v)}
                            >
                              {showCloudKey ? wt.engine.hideKeyBtn : wt.engine.showKeyBtn}
                            </button>
                            {cloudKeyEncrypted && (
                              <button
                                type="button"
                                className="wx-btn"
                                onClick={() => {
                                  void invoke<AppSnapshot>("clear_cloud_api_key")
                                    .then((snap) => {
                                      setSnapshot(snap);
                                      syncConfigInputs(snap.config);
                                      setCloudTestResult(null);
                                      showToast(wt.engine.clearKeyToast);
                                    })
                                    .catch((e) => showToast(String(e)));
                                }}
                              >
                                {wt.engine.clearKeyBtn}
                              </button>
                            )}
                          </div>
                        </div>

                        <div className="wx-split-grid">
                          <div>
                            <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                              {wt.engine.baseUrlLabel}
                            </div>
                            <input
                              className="wx-input"
                              placeholder={wt.engine.baseUrlPlaceholder}
                              value={draftCloudApi.base_url}
                              onChange={(e) =>
                                setDraftCloudApi((prev) => ({ ...prev, base_url: e.target.value }))
                              }
                            />
                          </div>
                          <div>
                            <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                              {wt.engine.modelLabel}
                            </div>
                            <input
                              className="wx-input"
                              placeholder={wt.engine.modelPlaceholder}
                              value={draftCloudApi.model}
                              onChange={(e) =>
                                setDraftCloudApi((prev) => ({ ...prev, model: e.target.value }))
                              }
                            />
                          </div>
                        </div>

                        <div className="wx-row-compact" style={{ justifyContent: "space-between", padding: 0 }}>
                          <span className="wx-row-desc" style={{ marginTop: 0 }}>
                            {wt.engine.apiFormatLabel}
                          </span>
                          <div className="wx-select-wrap">
                            <select
                              className="wx-select"
                              value={draftCloudApi.api_format}
                              onChange={(e) =>
                                setDraftCloudApi((prev) => ({
                                  ...prev,
                                  api_format: e.target.value as CloudApiFormat,
                                }))
                              }
                            >
                              <option value="auto">{wt.engine.apiFormatAuto}</option>
                              <option value="openai">{wt.engine.apiFormatOpenai}</option>
                              <option value="anthropic">{wt.engine.apiFormatAnthropic}</option>
                            </select>
                            <SelectChevron />
                          </div>
                        </div>

                        {detectedCloud && (
                          <div className="wx-detect-banner">
                            <span>
                              {wt.engine.detectedBanner(
                                detectedCloud.provider_name,
                                detectedCloud.resolved_format === "anthropic"
                                  ? "Anthropic"
                                  : "OpenAI",
                                detectedCloud.endpoint_preview,
                              )}
                            </span>
                          </div>
                        )}

                        {cloudTestResult && (
                          <div
                            className="wx-detect-banner"
                            style={{
                              background: cloudTestResult.reachable ? "#ecfdf5" : "#fef2f2",
                              borderColor: cloudTestResult.reachable ? "#a7f3d0" : "#fecaca",
                              color: cloudTestResult.reachable ? "#065f46" : "#b91c1c",
                            }}
                          >
                            <span>{cloudTestResult.message}</span>
                          </div>
                        )}

                        <div className="wx-row-actions">
                          <button
                            type="button"
                            className="wx-btn"
                            disabled={cloudTesting}
                            onClick={async () => {
                              setCloudTesting(true);
                              setCloudTestResult(null);
                              try {
                                const res = await invoke<LlmHealthStatus>(
                                  "test_cloud_api_connection",
                                  {
                                    cloudApi: {
                                      ...draftCloudApi,
                                      api_key: effectiveCloudApiKey,
                                    },
                                  },
                                );
                                setCloudTestResult(res);
                              } catch (err) {
                                setCloudTestResult({
                                  reachable: false,
                                  status_code: null,
                                  message: String(err),
                                  base_url: draftCloudApi.base_url,
                                  model: draftCloudApi.model,
                                });
                              } finally {
                                setCloudTesting(false);
                              }
                            }}
                          >
                            {cloudTesting ? "..." : wt.engine.testCloudBtn}
                          </button>
                          <button
                            type="button"
                            className="wx-btn primary"
                            onClick={async () => {
                              if (!effectiveCloudApiKey) {
                                showToast(wt.toasts.cloudNeedKeyToast);
                                return;
                              }
                              const det =
                                detectedCloud ??
                                (await invoke<DetectedCloudEndpoint>("detect_cloud_api_config", {
                                  apiKey: effectiveCloudApiKey,
                                  baseUrl: draftCloudApi.base_url,
                                  apiFormat: draftCloudApi.api_format,
                                  model: draftCloudApi.model,
                                }).catch(() => null));
                              const normalized: CloudApiConfig = det
                                ? {
                                    ...draftCloudApi,
                                    api_key: effectiveCloudApiKey,
                                    provider_name: det.provider_name,
                                    base_url: det.base_url,
                                    model: det.model,
                                  }
                                : { ...draftCloudApi, api_key: effectiveCloudApiKey };
                              setDraftCloudApi({ ...normalized, api_key: "" });
                              requestCloudActivation(async (privacyPatch) => {
                                await persistConfigPatch(
                                  { ...privacyPatch, engine_source: "cloud", cloud_api: normalized },
                                  wt.toasts.cloudSaved,
                                );
                                void refreshEngines();
                              });
                            }}
                          >
                            {wt.engine.saveCloudBtn}
                          </button>
                        </div>
                      </div>
                    </div>

                    <div className="wx-row">
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.engine.fallbackLocalTitle}</div>
                        <div className="wx-row-desc">{wt.engine.fallbackLocalDesc}</div>
                      </div>
                      <Switch
                        checked={draftCloudApi.fallback_to_local}
                        ariaLabel={wt.engine.fallbackLocalTitle}
                        onToggle={() => {
                          const next = {
                            ...draftCloudApi,
                            fallback_to_local: !draftCloudApi.fallback_to_local,
                          };
                          setDraftCloudApi(next);
                          void persistConfigPatch({ cloud_api: next });
                        }}
                      />
                    </div>

                    <div className="wx-row">
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.engine.cloudHotwordsTitle}</div>
                        <div className="wx-row-desc">{wt.engine.cloudHotwordsDesc}</div>
                      </div>
                      <Switch
                        checked={Boolean(cfg.cloud_hotwords_authorized)}
                        ariaLabel={wt.engine.cloudHotwordsTitle}
                        onToggle={() =>
                          void persistConfigPatch({
                            cloud_hotwords_authorized: !cfg.cloud_hotwords_authorized,
                          })
                        }
                      />
                    </div>
                  </div>
                ) : (
                  <div className="wx-card">
                    <div className="wx-row">
                      <div className="wx-row-left">
                        <div className="wx-iconbox">
                          <AppIcon name="engine" size={18} />
                        </div>
                        <div className="wx-row-text">
                          <div className="wx-row-title">{wt.engine.llmTitle(cfg.llm_model)}</div>
                          <div className="wx-row-desc">
                            {llmOnline
                              ? wt.engine.llmOnline
                              : snapshot?.llm_server_running
                                ? wt.engine.llmLoading
                                : wt.engine.llmOffline}
                          </div>
                        </div>
                      </div>
                      <div className="wx-row-actions">
                        <button
                          type="button"
                          className="wx-btn primary"
                          onClick={async () => {
                            try {
                              await invoke("start_llm_server");
                              showToast(wt.toasts.llmStarting);
                            } catch (err) {
                              showToast(wt.toasts.llmStartFailed(String(err)));
                            }
                          }}
                        >
                          {wt.engine.startBtn}
                        </button>
                        <button
                          type="button"
                          className="wx-btn"
                          onClick={() => void invoke("stop_llm_server")}
                        >
                          {wt.engine.stopBtn}
                        </button>
                        <button type="button" className="wx-btn" onClick={refreshEngines}>
                          {wt.engine.checkBtn}
                        </button>
                      </div>
                    </div>

                    <div className="wx-row">
                      <div className="wx-row-text">
                        <div className="wx-row-title">
                          {wt.engine.wizardRowTitle(cfg.llm_model, cfg.llm_backend.toUpperCase())}
                        </div>
                        <div className="wx-row-desc">{wt.engine.wizardRowDesc}</div>
                      </div>
                      {onOpenSetupWizard && (
                        <button
                          type="button"
                          className="wx-btn"
                          onClick={() => onOpenSetupWizard("local")}
                        >
                          {wt.engine.wizardBtn}
                        </button>
                      )}
                    </div>

                    <div className="wx-row">
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.engine.autoStartTitle}</div>
                        <div className="wx-row-desc">{wt.engine.autoStartDesc}</div>
                      </div>
                      <Switch
                        checked={cfg.auto_start_llm}
                        ariaLabel={wt.engine.autoStartTitle}
                        onToggle={() =>
                          void persistConfigPatch({ auto_start_llm: !cfg.auto_start_llm })
                        }
                      />
                    </div>
                  </div>
                )}

                <details className="wx-details">
                  <summary>{wt.engine.advancedSummary}</summary>
                  <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                    <div className="wx-row-compact" style={{ justifyContent: "space-between" }}>
                      <span className="wx-row-desc" style={{ marginTop: 0 }}>
                        {wt.engine.reviewHotkeyLabel}
                      </span>
                      {renderKeyPill("review", cfg.review_hotkey)}
                    </div>
                    <div>
                      <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                        {wt.engine.llamaBinLabel}
                      </div>
                      <input
                        className="wx-input"
                        value={draftLlmBin}
                        onChange={(e) => setDraftLlmBin(e.target.value)}
                      />
                    </div>
                    <div>
                      <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                        {wt.engine.ggufPathLabel}
                      </div>
                      <input
                        className="wx-input"
                        value={draftLlmModelPath}
                        onChange={(e) => setDraftLlmModelPath(e.target.value)}
                      />
                    </div>
                    <div className="wx-split-grid">
                      <div>
                        <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                          {wt.engine.asrDirLabel}
                        </div>
                        <input
                          className="wx-input"
                          value={draftAsrDir}
                          onChange={(e) => setDraftAsrDir(e.target.value)}
                        />
                      </div>
                      <div>
                        <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                          {wt.engine.serverUrlLabel}
                        </div>
                        <input
                          className="wx-input"
                          value={draftUrl}
                          onChange={(e) => setDraftUrl(e.target.value)}
                        />
                      </div>
                    </div>
                    <div className="wx-row-actions">
                      <button
                        type="button"
                        className="wx-btn primary"
                        onClick={() =>
                          void persistConfigPatch(
                            {
                              llm_base_url: draftUrl.trim(),
                              llm_model: draftModel.trim(),
                              llm_binary_path: draftLlmBin.trim(),
                              llm_model_path: draftLlmModelPath.trim(),
                              asr_model_dir: draftAsrDir.trim(),
                            },
                            wt.toasts.advancedSaved,
                          )
                        }
                      >
                        {wt.engine.savePathsBtn}
                      </button>
                    </div>
                  </div>
                </details>
              </>
            )}

            {tab === "prompts" && cfg && (() => {
              const scenarioKeys: Array<{ key: PromptScenarioKey; icon: AppIconName }> = [
                { key: "quick_clean", icon: "voice" },
                { key: "longform", icon: "longform" },
                { key: "meeting_minutes", icon: "wave" },
                { key: "history_projects", icon: "logs" },
              ];
              const scenarioMeta = wt.prompts.scenarios[activePromptKey];
              const currentCustom = draftPrompts[activePromptKey] ?? "";
              const currentDefault = defaultPrompts[activePromptKey] ?? "";
              const isCustomized = currentCustom.trim().length > 0;
              const displayedValue = isCustomized ? currentCustom : currentDefault;
              const availableVars =
                activePromptKey === "quick_clean"
                  ? ["{{hotwords}}", "{{punctuation_rule}}"]
                  : activePromptKey === "history_projects"
                    ? []
                    : ["{{hotwords}}"];

              return (
                <>
                  <h1 className="wx-page-title">{wt.prompts.title}</h1>

                  <div className="shion-hero" style={{ minHeight: 132 }}>
                    <div className="shion-hero-bg" aria-hidden="true" />
                    <div className="shion-hero-content">
                      <h2 className="shion-hero-title">{wt.prompts.heroTitle}</h2>
                    </div>
                    <AppIcon name="spark" size={18} className="shion-hero-spark" />
                    <ShionAnimatedHero scenario="prompts" size={132} />
                  </div>

                  <div className="wx-prompt-tabs">
                    {scenarioKeys.map(({ key, icon }) => {
                      const info = wt.prompts.scenarios[key];
                      const active = activePromptKey === key;
                      const custom = Boolean((draftPrompts[key] ?? "").trim());
                      return (
                        <button
                          key={key}
                          type="button"
                          className={`wx-prompt-tab ${active ? "active" : ""}`}
                          onClick={() => setActivePromptKey(key)}
                        >
                          <AppIcon name={icon} size={16} />
                          <span style={{ flex: 1 }}>{info.tab}</span>
                          {custom && <span className="wx-status-dot ok" />}
                        </button>
                      );
                    })}
                  </div>

                  <div className="wx-card-pad" style={{ display: "flex", flexDirection: "column", gap: 12 }}>
                    <div style={{ display: "flex", alignItems: "flex-start", justifyContent: "space-between", gap: 10 }}>
                      <div>
                        <div className="wx-row-title">{scenarioMeta.title}</div>
                        <div className="wx-row-desc">{scenarioMeta.desc}</div>
                      </div>
                      <span
                        className="wx-tier-badge"
                        style={{
                          background: isCustomized ? "var(--accent-soft)" : "#f1f5f9",
                          color: isCustomized ? "var(--accent)" : "var(--muted)",
                          flexShrink: 0,
                        }}
                      >
                        {isCustomized ? wt.prompts.statusCustom : wt.prompts.statusDefault}
                      </span>
                    </div>

                    <textarea
                      className="wx-prompt-editor"
                      value={displayedValue}
                      onChange={(e) => {
                        const val = e.target.value;
                        setDraftPrompts((prev) => ({
                          ...prev,
                          [activePromptKey]: val.trim() === currentDefault.trim() ? "" : val,
                        }));
                      }}
                    />

                    {availableVars.length > 0 && (
                      <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                        <span className="wx-row-desc" style={{ marginTop: 0 }}>
                          {wt.prompts.varsLabel}
                        </span>
                        {availableVars.map((v) => (
                          <button
                            key={v}
                            type="button"
                            className="wx-preset-chip"
                            onClick={() => {
                              const nextVal = displayedValue.includes(v)
                                ? displayedValue
                                : `${displayedValue.trimEnd()}\n${v}`;
                              setDraftPrompts((prev) => ({
                                ...prev,
                                [activePromptKey]: nextVal,
                              }));
                            }}
                          >
                            {v}
                          </button>
                        ))}
                      </div>
                    )}

                    <div className="wx-detect-banner" style={{ background: "#f8fafc", borderColor: "#e2e8f0", color: "var(--muted)" }}>
                      <span>{scenarioMeta.guardrail}</span>
                    </div>

                    <div className="wx-row-actions" style={{ justifyContent: "space-between", flexWrap: "wrap" }}>
                      <div style={{ display: "flex", gap: 8 }}>
                        <button
                          type="button"
                          className="wx-btn"
                          onClick={() => {
                            const updated: SystemPromptConfig = {
                              ...draftPrompts,
                              [activePromptKey]: "",
                            };
                            setDraftPrompts(updated);
                            void persistConfigPatch(
                              { system_prompts: updated },
                              wt.toasts.promptReset,
                            );
                          }}
                        >
                          {wt.prompts.resetOneBtn}
                        </button>
                        <button
                          type="button"
                          className="wx-btn"
                          onClick={() => {
                            const cleared = { ...DEFAULT_SYSTEM_PROMPTS_FALLBACK };
                            setDraftPrompts(cleared);
                            void persistConfigPatch(
                              { system_prompts: cleared },
                              wt.toasts.promptsAllReset,
                            );
                          }}
                        >
                          {wt.prompts.resetAllBtn}
                        </button>
                      </div>
                      <button
                        type="button"
                        className="wx-btn primary"
                        onClick={() =>
                          void persistConfigPatch(
                            { system_prompts: draftPrompts },
                            wt.toasts.promptSaved,
                          )
                        }
                      >
                        {wt.prompts.saveBtn}
                      </button>
                    </div>
                  </div>
                </>
              );
            })()}
          </div>
        </div>
      </div>

      <PinVaultModal
        open={pinModalMode !== null}
        mode={pinModalMode ?? "unlock"}
        vaultStatus={vaultStatus}
        copy={wt.vault}
        onClose={() => setPinModalMode(null)}
        onSuccess={(st) => {
          const prevMode = pinModalMode;
          setVaultStatus(st);
          setPinModalMode(null);
          if (prevMode === "change") {
            showToast(wt.logs.pinChangedToast);
          }
          void refreshHistoryTimeline(selectedDate, historyScope);
          void refreshMeetingHistory(meetingScope);
        }}
        onWiped={(st) => {
          setVaultStatus(st);
          setTimeline([]);
          setSelectedDate(null);
          setDayDetail(null);
          setRecentEntries([]);
          setPersonalMemory(null);
          setEditingEntryId(null);
          setMeetingHistory([]);
          setMeetingState((prev) => (prev ? { ...prev, current_record: null } : prev));
          setPinModalMode("setup");
          showToast(wt.logs.vaultWipedToast);
        }}
      />

      {cloudConsentOpen && (
        <div className="vault-modal-backdrop" role="dialog" aria-modal="true">
          <div className="cloud-consent-modal">
            <div className="cloud-consent-head">
              <div className="vault-locked-icon" style={{ width: 44, height: 44 }}>
                <AppIcon name="shield" size={22} />
              </div>
              <div>
                <h2 className="vault-modal-title" style={{ margin: 0 }}>
                  {wt.cloudConsent.title}
                </h2>
                <p className="vault-modal-desc" style={{ marginTop: 4 }}>
                  {wt.cloudConsent.subtitle}
                </p>
              </div>
            </div>

            <ul className="cloud-consent-points">
              <li>{wt.cloudConsent.point1}</li>
              <li>{wt.cloudConsent.point2}</li>
              <li>{wt.cloudConsent.point3}</li>
            </ul>

            <label className="cloud-consent-check">
              <input
                type="checkbox"
                checked={cloudConsentHotwords}
                onChange={(e) => setCloudConsentHotwords(e.target.checked)}
              />
              <div>
                <div className="wx-row-title" style={{ fontSize: 13 }}>
                  {wt.cloudConsent.hotwordsCheckboxLabel}
                </div>
                <div className="wx-row-desc" style={{ marginTop: 2 }}>
                  {wt.cloudConsent.hotwordsCheckboxHint}
                </div>
              </div>
            </label>

            <div className="wx-row-actions" style={{ justifyContent: "flex-end", marginTop: 4 }}>
              <button
                type="button"
                className="wx-btn"
                onClick={() => {
                  pendingCloudActionRef.current = null;
                  setCloudConsentOpen(false);
                }}
              >
                {wt.cloudConsent.cancelBtn}
              </button>
              <button
                type="button"
                className="wx-btn primary"
                disabled={cloudConsentCountdown > 0}
                onClick={async () => {
                  const action = pendingCloudActionRef.current;
                  pendingCloudActionRef.current = null;
                  setCloudConsentOpen(false);
                  const privacyPatch: Partial<AppConfig> = {
                    cloud_privacy_acknowledged: true,
                    cloud_hotwords_authorized: cloudConsentHotwords,
                  };
                  if (action) {
                    await action(privacyPatch);
                  } else {
                    await persistConfigPatch(privacyPatch);
                  }
                  showToast(wt.cloudConsent.acknowledgedToast);
                }}
              >
                {cloudConsentCountdown > 0
                  ? wt.cloudConsent.waitBtn(cloudConsentCountdown)
                  : wt.cloudConsent.confirmBtn}
              </button>
            </div>
          </div>
        </div>
      )}

      {hoveredTimelineNode && (() => {
        const activePos =
          hoveredBubblePos && hoveredBubblePos.date === hoveredTimelineNode.date
            ? hoveredBubblePos
            : null;
        const placement = activePos?.placement ?? (hoveredTimelinePreferTop ? "top" : "bottom");
        return (
          <div
            key={hoveredTimelineNode.date}
            ref={timelineBubbleRef}
            className={`timeline-hover-bubble ${
              placement === "top" ? "bubble-top" : "bubble-bottom"
            } ${activePos ? "is-ready" : ""}`}
            style={
              {
                left: activePos ? `${activePos.left}px` : "-9999px",
                top: activePos ? `${activePos.top}px` : "-9999px",
                "--bubble-arrow-left": activePos ? `${activePos.arrowLeft}px` : "50%",
              } as CSSProperties
            }
            role="tooltip"
          >
            {hoveredTimelineNode.keywords.length > 0 ? (
              <div className="timeline-bubble-kw-list">
                {hoveredTimelineNode.keywords.map((kw, i) => (
                  <span key={i} className="timeline-bubble-kw">
                    {kw}
                  </span>
                ))}
              </div>
            ) : (
              <span className="timeline-bubble-empty">
                {wt.logs.noKeywordsYet}
              </span>
            )}
          </div>
        );
      })()}

      {notice && <div className="wx-toast">{notice}</div>}
    </div>
  );
}
