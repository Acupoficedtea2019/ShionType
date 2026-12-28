import {
  createContext,
  createElement,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { formatHotkeyLocalized, getMessages, resolveUiLanguage } from "../i18n";
import type { PinModalMode } from "../components/PinVaultModal";
import {
  DEFAULT_CLOUD_API,
  DEFAULT_SYSTEM_PROMPTS_FALLBACK,
  IS_MAC,
  MASKED_KEY_SENTINEL,
  MODIFIER_KEY_TO_GROUP,
  MODIFIER_KEYS,
  normalizeBrowserKeyCode,
  type NavTab,
  type PromptScenarioKey,
  type RecordTarget,
} from "../components/WorkbenchControls";
import { ipc, listenEvent } from "../services/ipc";
import type {
  AppConfig,
  AppSnapshot,
  AsrEngineMode,
  AsrModelStatus,
  AudioDeviceInfo,
  CloudApiConfig,
  CloudUsageSummary,
  DayReviewDetail,
  DetectedCloudEndpoint,
  EngineSource,
  HistoryWorkerStatus,
  HotkeyBinding,
  LlmHealthStatus,
  MacosPermissionStatus,
  MeetingLiveState,
  MeetingRecordSummary,
  PersonalMemoryStore,
  Qwen3AsrDownloadProgress,
  RecordScope,
  ResolvedLanguage,
  StoredLogEntry,
  SystemPromptConfig,
  TimelineDayNode,
  VaultStatus,
  WhisperDownloadProgress,
  WhisperStatus,
} from "../types";

function useCreateAppStore(systemLang: ResolvedLanguage, initialTab?: NavTab) {
  const [tab, setTab] = useState<NavTab>(initialTab ?? "voice");
  const [voiceSubTab, setVoiceSubTab] = useState<"dictation" | "meeting">("dictation");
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

  const [draftUrl, setDraftUrl] = useState<string>("http://127.0.0.1:18080");
  const [draftModel, setDraftModel] = useState<string>("Qwen3.5-4B");
  const [draftLlmBin, setDraftLlmBin] = useState<string>("models/bin/llama-server/llama-server.exe");
  const [draftLlmModelPath, setDraftLlmModelPath] = useState<string>(
    "models/llm/Qwen3.5-4B-Q4_K_M.gguf",
  );
  const [draftAsrDir, setDraftAsrDir] = useState<string>("models/asr");
  const [draftCustomMirror, setDraftCustomMirror] = useState<string>("");
  const [draftDelay, setDraftDelay] = useState<number>(150);
  const [draftWeatherCity, setDraftWeatherCity] = useState<string>("");
  const [macPerm, setMacPerm] = useState<MacosPermissionStatus | null>(null);

  const [recordingTarget, setRecordingTarget] = useState<RecordTarget | null>(null);
  const [recordingPreview, setRecordingPreview] = useState<string[]>([]);
  const pendingSoloModRef = useRef<string | null>(null);
  const noticeTimerRef = useRef<number | null>(null);

  const [vaultStatus, setVaultStatus] = useState<VaultStatus | null>(null);
  const [pinModalMode, setPinModalMode] = useState<PinModalMode | null>(null);

  const [historyScope, setHistoryScope] = useState<RecordScope>("local");
  const [historySubTab, setHistorySubTab] = useState<"timeline" | "memory">("timeline");
  const [personalMemory, setPersonalMemory] = useState<PersonalMemoryStore | null>(null);
  const [editingAppCustom, setEditingAppCustom] = useState<Record<string, string>>({});
  const [editingProjGlossary, setEditingProjGlossary] = useState<Record<string, string>>({});
  const [draftStyleNotes, setDraftStyleNotes] = useState<string>("");
  const [timeline, setTimeline] = useState<TimelineDayNode[]>([]);
  const [selectedDate, setSelectedDate] = useState<string | null>(null);
  const [dayDetail, setDayDetail] = useState<DayReviewDetail | null>(null);
  const [workerStatus, setWorkerStatus] = useState<HistoryWorkerStatus | null>(null);
  const [recentEntries, setRecentEntries] = useState<StoredLogEntry[]>([]);

  const [meetingState, setMeetingState] = useState<MeetingLiveState | null>(null);
  const [meetingScope, setMeetingScope] = useState<RecordScope>("local");
  const [meetingHistory, setMeetingHistory] = useState<MeetingRecordSummary[]>([]);
  const [meetingTab, setMeetingTab] = useState<"summary" | "transcript">("summary");

  const [cloudConsentOpen, setCloudConsentOpen] = useState<boolean>(false);
  const [cloudConsentCountdown, setCloudConsentCountdown] = useState<number>(10);
  const [cloudConsentHotwords, setCloudConsentHotwords] = useState<boolean>(false);
  const pendingCloudActionRef = useRef<
    ((privacyPatch: Partial<AppConfig>) => Promise<void>) | null
  >(null);

  const [draftCloudApi, setDraftCloudApi] = useState<CloudApiConfig>(DEFAULT_CLOUD_API);
  const [detectedCloud, setDetectedCloud] = useState<DetectedCloudEndpoint | null>(null);
  const [cloudUsage, setCloudUsage] = useState<CloudUsageSummary | null>(null);
  const [localLlmAction, setLocalLlmAction] = useState<"starting" | "stopping" | "checking" | null>(
    null,
  );
  const [localLlmBanner, setLocalLlmBanner] = useState<{
    tone: "ok" | "warn" | "err" | "off";
    text: string;
  } | null>(null);
  const localBannerTimerRef = useRef<number | null>(null);

  const [defaultPrompts, setDefaultPrompts] = useState<SystemPromptConfig>(
    DEFAULT_SYSTEM_PROMPTS_FALLBACK,
  );
  const [draftPrompts, setDraftPrompts] = useState<SystemPromptConfig>(
    DEFAULT_SYSTEM_PROMPTS_FALLBACK,
  );
  const [activePromptKey, setActivePromptKey] = useState<PromptScenarioKey>("quick_clean");

  const showToast = useCallback((text: string) => {
    setNotice(text);
    if (noticeTimerRef.current !== null) {
      window.clearTimeout(noticeTimerRef.current);
    }
    noticeTimerRef.current = window.setTimeout(() => {
      setNotice("");
      noticeTimerRef.current = null;
    }, 3000);
  }, []);

  const lastSyncedConfigJsonRef = useRef<string>("");

  const syncConfigInputs = useCallback((cfg: AppConfig) => {
    lastSyncedConfigJsonRef.current = JSON.stringify(cfg);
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

  const syncConfigInputsIfChanged = useCallback(
    (cfg: AppConfig, force = false) => {
      const sig = JSON.stringify(cfg);
      if (!force && sig === lastSyncedConfigJsonRef.current) return;
      lastSyncedConfigJsonRef.current = sig;
      syncConfigInputs(cfg);
    },
    [syncConfigInputs],
  );

  const refreshDevices = useCallback(async () => {
    const devs = await ipc.listAudioDevices().catch(() => []);
    setDevices(devs);
  }, []);

  const refreshMacPerm = useCallback(async (forceRebuild?: boolean) => {
    if (!IS_MAC) return;
    const perm = await ipc.checkMacosPermissions(forceRebuild).catch(() => null);
    if (perm) setMacPerm(perm);
  }, []);

  const loadDayDetail = useCallback(
    async (date: string, scopeOverride?: RecordScope) => {
      const targetScope = scopeOverride ?? historyScope;
      try {
        const detail = await ipc.getDayReviewDetail(date, targetScope);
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
        const mem = await ipc.getPersonalMemory(targetScope);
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
          ipc.getHistoryTimeline(targetScope),
          ipc.getHistoryWorkerStatus().catch(() => null),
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
            const latestDetail = await ipc.getDayReviewDetail(latestDate, targetScope).catch(() => null);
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
        ipc.getVaultStatus(),
        ipc.getHistoryWorkerStatus().catch(() => null),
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
      const list = await ipc.listMeetingRecords(targetScope).catch(() => []);
      setMeetingHistory(list);
    },
    [meetingScope],
  );

  const refreshCloudUsage = useCallback(async () => {
    const sum = await ipc.getCloudUsageSummary().catch(() => null);
    if (sum) setCloudUsage(sum);
  }, []);

  const refreshEngines = useCallback(async () => {
    const [devs, llm, asr, whisper, usage] = await Promise.all([
      ipc.listAudioDevices().catch(() => []),
      ipc.checkLlmHealth().catch(() => null),
      ipc.checkAsrStatus().catch(() => null),
      ipc.checkWhisperStatus().catch(() => null),
      ipc.getCloudUsageSummary().catch(() => null),
    ]);
    setDevices(devs);
    if (llm) setLlmHealth(llm);
    if (asr) setAsrStatus(asr);
    if (whisper) setWhisperStatus(whisper);
    if (usage) setCloudUsage(usage);
  }, []);

  const setTimedLocalBanner = useCallback(
    (tone: "ok" | "warn" | "err" | "off", text: string, autoClearMs = 6000) => {
      setLocalLlmBanner({ tone, text });
      if (localBannerTimerRef.current !== null) {
        window.clearTimeout(localBannerTimerRef.current);
        localBannerTimerRef.current = null;
      }
      if (autoClearMs > 0) {
        localBannerTimerRef.current = window.setTimeout(() => {
          setLocalLlmBanner(null);
          localBannerTimerRef.current = null;
        }, autoClearMs);
      }
    },
    [],
  );

  const runLocalLlmAction = useCallback(
    async (kind: "start" | "stop" | "check") => {
      if (kind === "start") {
        setLocalLlmAction("starting");
        setTimedLocalBanner("warn", wt.engine.bottomStatusStarting, 0);
        try {
          await ipc.startLlmServer();
          const st = await ipc.checkLlmHealth().catch(() => null);
          if (st) setLlmHealth(st);
          if (st?.reachable) {
            setLocalLlmAction(null);
            setTimedLocalBanner("ok", wt.engine.bottomStatusOnline, 5000);
          }
        } catch (err) {
          setLocalLlmAction(null);
          setTimedLocalBanner("err", wt.toasts.llmStartFailed(String(err)), 6500);
          showToast(wt.toasts.llmStartFailed(String(err)));
        }
        return;
      }
      if (kind === "stop") {
        setLocalLlmAction("stopping");
        setTimedLocalBanner("warn", wt.engine.bottomStatusStopping, 0);
        try {
          await ipc.stopLlmServer();
          const st = await ipc.checkLlmHealth().catch(() => null);
          if (st) setLlmHealth(st);
          setLocalLlmAction(null);
          setTimedLocalBanner("off", wt.engine.bottomStatusStopped, 5000);
        } catch (err) {
          setLocalLlmAction(null);
          setTimedLocalBanner("err", String(err), 6000);
          showToast(String(err));
        }
        return;
      }
      setLocalLlmAction("checking");
      setTimedLocalBanner("warn", wt.engine.bottomStatusChecking, 0);
      try {
        const st = await ipc.checkLlmHealth();
        setLlmHealth(st);
        setLocalLlmAction(null);
        if (st.reachable) {
          setTimedLocalBanner("ok", wt.engine.bottomStatusOnline, 4500);
        } else {
          setTimedLocalBanner("err", wt.engine.bottomStatusOffline, 5000);
        }
      } catch {
        setLocalLlmAction(null);
        setTimedLocalBanner("err", wt.engine.bottomStatusOffline, 5000);
      }
    },
    [
      setTimedLocalBanner,
      showToast,
      wt.engine.bottomStatusChecking,
      wt.engine.bottomStatusOffline,
      wt.engine.bottomStatusOnline,
      wt.engine.bottomStatusStarting,
      wt.engine.bottomStatusStopped,
      wt.engine.bottomStatusStopping,
      wt.toasts,
    ],
  );

  const persistConfigPatch = useCallback(
    async (patch: Partial<AppConfig>, toastMsg?: string) => {
      if (!snapshot) return;
      const next: AppConfig = { ...snapshot.config, ...patch };
      try {
        const updated = await ipc.updateConfig(next);
        setSnapshot(updated);
        syncConfigInputsIfChanged(updated.config, true);
        if (toastMsg) showToast(toastMsg);
      } catch (err) {
        showToast(wt.toasts.saveFailed(String(err)));
      }
    },
    [snapshot, showToast, syncConfigInputsIfChanged, wt.toasts],
  );

  const persistConfigPatchRef = useRef(persistConfigPatch);
  persistConfigPatchRef.current = persistConfigPatch;
  const showToastRef = useRef(showToast);
  showToastRef.current = showToast;
  const toastsRef = useRef(wt.toasts);
  toastsRef.current = wt.toasts;
  const resolvedLangRef = useRef(resolvedLang);
  resolvedLangRef.current = resolvedLang;
  const snapshotRef = useRef(snapshot);
  snapshotRef.current = snapshot;
  const selectedDateRef = useRef(selectedDate);
  selectedDateRef.current = selectedDate;
  const historyScopeRef = useRef(historyScope);
  historyScopeRef.current = historyScope;
  const meetingScopeRef = useRef(meetingScope);
  meetingScopeRef.current = meetingScope;
  const vaultStatusRef = useRef(vaultStatus);
  vaultStatusRef.current = vaultStatus;
  const prevPhaseRef = useRef<AppSnapshot["phase"] | null>(snapshot?.phase ?? null);
  const refreshEnginesRef = useRef(refreshEngines);
  refreshEnginesRef.current = refreshEngines;
  const refreshHistoryTimelineRef = useRef(refreshHistoryTimeline);
  refreshHistoryTimelineRef.current = refreshHistoryTimeline;
  const refreshMeetingHistoryRef = useRef(refreshMeetingHistory);
  refreshMeetingHistoryRef.current = refreshMeetingHistory;
  const refreshPersonalMemoryRef = useRef(refreshPersonalMemory);
  refreshPersonalMemoryRef.current = refreshPersonalMemory;
  const refreshMacPermRef = useRef(refreshMacPerm);
  refreshMacPermRef.current = refreshMacPerm;
  const syncConfigInputsIfChangedRef = useRef(syncConfigInputsIfChanged);
  syncConfigInputsIfChangedRef.current = syncConfigInputsIfChanged;

  useEffect(() => {
    void ipc.getSnapshot().then((snap) => {
      prevPhaseRef.current = snap.phase;
      setSnapshot(snap);
      syncConfigInputsIfChangedRef.current(snap.config, true);
      if (snap.meeting) setMeetingState(snap.meeting);
    });
    void refreshEnginesRef.current();
    void ipc
      .getVaultStatus()
      .then((st) => {
        setVaultStatus(st);
        if (!st.initialized || st.unlocked) {
          void refreshMeetingHistoryRef.current(meetingScopeRef.current);
          void refreshHistoryTimelineRef.current(null, historyScopeRef.current);
        } else {
          setMeetingHistory([]);
        }
      })
      .catch(() => {});
    void ipc
      .getHistoryWorkerStatus()
      .then((wk) => setWorkerStatus(wk))
      .catch(() => {});
    void ipc
      .getDefaultSystemPrompts()
      .then((defs) => setDefaultPrompts(defs))
      .catch(() => {});
    if (IS_MAC) {
      void refreshMacPermRef.current();
    }

    const unlistenSnap = listenEvent("state-changed", (payload) => {
      const wasPolishing = prevPhaseRef.current === "polishing";
      prevPhaseRef.current = payload.phase;
      setSnapshot(payload);
      syncConfigInputsIfChangedRef.current(payload.config, false);
      if (payload.meeting) {
        setMeetingState((prev) => {
          if (prev?.status === "recording" && payload.meeting.status === "recording") {
            return {
              ...payload.meeting,
              elapsed_sec: payload.meeting.elapsed_sec || prev.elapsed_sec,
              live_preview: payload.meeting.live_preview || prev.live_preview,
            };
          }
          return payload.meeting;
        });
      }
      if (wasPolishing && payload.phase === "idle") {
        void refreshCloudUsage();
        const vst = vaultStatusRef.current;
        if (!vst || !vst.initialized || vst.unlocked) {
          void refreshHistoryTimelineRef.current(
            selectedDateRef.current,
            historyScopeRef.current,
          );
        }
      }
    });
    const unlistenMeeting = listenEvent("meeting-updated", (payload) => {
      setMeetingState((prev) => {
        if (prev?.status === "recording" && payload.status === "recording") {
          return {
            ...payload,
            elapsed_sec: payload.elapsed_sec || prev.elapsed_sec,
            live_preview: payload.live_preview || prev.live_preview,
          };
        }
        return payload;
      });
      if (payload.status === "completed") {
        const curSnap = snapshotRef.current;
        const targetScope: RecordScope =
          curSnap?.config.engine_source === "cloud" &&
          curSnap?.config.cloud_privacy_acknowledged &&
          curSnap?.config.cloud_api?.api_key?.trim()
            ? "cloud"
            : "local";
        const vst = vaultStatusRef.current;
        if (
          (!vst || !vst.initialized || vst.unlocked) &&
          meetingScopeRef.current === targetScope
        ) {
          void refreshMeetingHistoryRef.current(targetScope);
        }
      }
    });
    const unlistenMeetingTick = listenEvent("meeting-tick", (payload) => {
      setMeetingState((prev) =>
        prev ? { ...prev, elapsed_sec: payload.elapsed_sec } : prev,
      );
    });
    const unlistenLevel = listenEvent("audio-level", (payload) => {
      setAudioLevel(payload);
    });
    const unlistenVaultLocked = listenEvent("vault-locked", () => {
      setVaultStatus((prev) => (prev ? { ...prev, unlocked: false } : prev));
      setTimeline([]);
      setSelectedDate(null);
      setDayDetail(null);
      setRecentEntries([]);
      setPersonalMemory(null);
      setMeetingHistory([]);
      setMeetingState((prev) => (prev ? { ...prev, current_record: null } : prev));
    });
    const unlistenMemoryUpdated = listenEvent("personal-memory-updated", (payload) => {
      const curScope = historyScopeRef.current;
      if (payload === curScope) {
        void refreshPersonalMemoryRef.current(curScope);
      }
    });
    const unlistenHistoryUpdated = listenEvent("history-projects-updated", (payload) => {
      void ipc
        .getVaultStatus()
        .then((st) => {
          setVaultStatus(st);
          if (!st.initialized || st.unlocked) {
            void refreshHistoryTimelineRef.current(
              selectedDateRef.current || payload,
              historyScopeRef.current,
            );
          }
        })
        .catch(() => {});
    });
    const unlistenWorkerStatus = listenEvent("history-worker-status", (payload) => {
      setWorkerStatus(payload);
    });
    const unlistenWhisperProgress = listenEvent("whisper-download-progress", (prog) => {
      setWhisperProgress(prog);
      if (prog.finished) {
        setWhisperInstalling(false);
        void refreshEnginesRef.current();
        showToastRef.current(toastsRef.current.whisperInstalled);
      } else if (prog.failed) {
        setWhisperInstalling(false);
        showToastRef.current(
          toastsRef.current.whisperInstallFailed(prog.error_message || prog.detail),
        );
      }
    });
    const unlistenQwen3Progress = listenEvent("qwen3-asr-download-progress", (prog) => {
      setQwen3Progress(prog);
      if (prog.finished) {
        setQwen3InstallingVariant(null);
        void refreshEnginesRef.current();
        showToastRef.current(toastsRef.current.qwen3Installed(prog.variant));
      } else if (prog.failed) {
        setQwen3InstallingVariant(null);
        showToastRef.current(
          toastsRef.current.qwen3InstallFailed(prog.error_message || prog.detail),
        );
      }
    });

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
      if (localBannerTimerRef.current !== null) {
        window.clearTimeout(localBannerTimerRef.current);
      }
    };
  }, [refreshCloudUsage]);

  const macPermIncomplete =
    IS_MAC &&
    (!macPerm ||
      !macPerm.accessibility_trusted ||
      !macPerm.input_monitoring_granted ||
      !macPerm.hotkey_hook_active ||
      !macPerm.event_tap_enabled ||
      !macPerm.mach_port_valid ||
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
      void ipc
        .getSnapshot()
        .then((s) => setSnapshot(s))
        .catch(() => {});
    }, 1500);
    return () => {
      window.clearInterval(pollId);
    };
  }, [snapshot?.phase]);

  const engineSource: EngineSource = snapshot?.config.engine_source ?? "local";
  const isPureCodeEngine = engineSource === "pure_code";
  const isCloudEngine = engineSource === "cloud";
  const cloudKeyEncrypted = Boolean(snapshot?.cloud_api_key_encrypted);
  const cloudHasKey = Boolean(
    cloudKeyEncrypted ||
      (snapshot?.config.cloud_api?.api_key?.trim() &&
        snapshot.config.cloud_api.api_key.trim() !== MASKED_KEY_SENTINEL),
  );
  const cloudPrivacyAck = Boolean(snapshot?.config.cloud_privacy_acknowledged);
  const effectiveCloudApiKey =
    draftCloudApi.api_key.trim() || (cloudKeyEncrypted ? MASKED_KEY_SENTINEL : "");
  const llmOnline = isPureCodeEngine
    ? true
    : isCloudEngine
      ? cloudHasKey && cloudPrivacyAck
      : Boolean(llmHealth?.reachable || snapshot?.llm_ready);
  const asrEngineMode: AsrEngineMode = snapshot?.config.asr_engine_mode ?? "sense_voice";
  const whisperOnline = Boolean(whisperStatus?.server_reachable || snapshot?.whisper_ready);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void ipc
        .detectCloudApiConfig({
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
    if (isPureCodeEngine || isCloudEngine || !snapshot?.llm_server_running || llmOnline) {
      if (llmOnline && localLlmAction === "starting") {
        setLocalLlmAction(null);
        setTimedLocalBanner("ok", wt.engine.bottomStatusOnline, 5000);
      }
      return;
    }
    const timer = window.setInterval(() => {
      void ipc
        .checkLlmHealth()
        .then((status) => {
          setLlmHealth(status);
        })
        .catch(() => {});
    }, 1000);
    return () => {
      window.clearInterval(timer);
    };
  }, [
    isPureCodeEngine,
    isCloudEngine,
    snapshot?.llm_server_running,
    llmOnline,
    localLlmAction,
    setTimedLocalBanner,
    wt.engine.bottomStatusOnline,
  ]);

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

  const cancelCloudConsent = useCallback(() => {
    pendingCloudActionRef.current = null;
    setCloudConsentOpen(false);
  }, []);

  const confirmCloudConsent = useCallback(async () => {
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
  }, [cloudConsentHotwords, persistConfigPatch, showToast, wt.cloudConsent.acknowledgedToast]);

  useEffect(() => {
    if (!cloudConsentOpen || cloudConsentCountdown <= 0) return;
    const timer = window.setTimeout(() => {
      setCloudConsentCountdown((sec) => Math.max(0, sec - 1));
    }, 1000);
    return () => window.clearTimeout(timer);
  }, [cloudConsentOpen, cloudConsentCountdown]);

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
    void ipc.setHotkeyCaptureMode(true);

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
      void ipc.setHotkeyCaptureMode(false);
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
                : target === "meeting_pause"
                  ? { meeting_pause_hotkey: binding }
                  : { review_hotkey: binding };

      void persistConfigPatchRef.current(
        patch,
        toastsRef.current.hotkeyUpdated(
          formatHotkeyLocalized(binding, resolvedLangRef.current, IS_MAC),
        ),
      );
    };

    const unlistenCaptured = listenEvent("hotkey-captured", (payload) => {
      finishRecording(payload);
    });
    const unlistenPreview = listenEvent("hotkey-capture-preview", (payload) => {
      if (!finished) {
        setRecordingPreview(Array.isArray(payload) ? payload : []);
      }
    });
    const unlistenCancelled = listenEvent("hotkey-capture-cancelled", () => {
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

    const onWindowBlur = () => {
      finishRecording(null);
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("blur", onWindowBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("blur", onWindowBlur);
      void unlistenCaptured.then((fn) => fn()).catch(() => {});
      void unlistenPreview.then((fn) => fn()).catch(() => {});
      void unlistenCancelled.then((fn) => fn()).catch(() => {});
      if (!finished) {
        void ipc.setHotkeyCaptureMode(false);
      }
    };
  }, [recordingTarget]);

  const clearHotkey = useCallback(
    (target: RecordTarget) => {
      const patch: Partial<AppConfig> =
        target === "toggle"
          ? { toggle_hotkey: null }
          : target === "hold"
            ? { quick_hotkey: null }
            : target === "meeting_offline"
              ? { meeting_offline_hotkey: null }
              : target === "meeting_online"
                ? { meeting_online_hotkey: null }
                : target === "meeting_pause"
                  ? { meeting_pause_hotkey: null }
                  : { review_hotkey: null };
      void persistConfigPatch(patch, wt.toasts.hotkeyCleared);
    },
    [persistConfigPatch, wt.toasts.hotkeyCleared],
  );

  const refreshMeetingVaultSnapshot = useCallback(() => {
    void ipc
      .getVaultStatus()
      .then((st) => {
        setVaultStatus(st);
        if (st.unlocked) {
          void refreshMeetingHistory(meetingScope);
        } else {
          setMeetingHistory([]);
        }
      })
      .catch(() => {});
  }, [meetingScope, refreshMeetingHistory]);

  const selectVoiceSubTab = useCallback(
    (nextSub: "dictation" | "meeting") => {
      setVoiceSubTab(nextSub);
      if (nextSub === "meeting") {
        refreshMeetingVaultSnapshot();
      }
    },
    [refreshMeetingVaultSnapshot],
  );

  const navigateToTab = useCallback(
    (nextTab: NavTab) => {
      setRecordingTarget(null);
      if (nextTab === "meeting") {
        setTab("voice");
        setVoiceSubTab("meeting");
        refreshMeetingVaultSnapshot();
        void refreshEngines();
        return;
      }
      setTab(nextTab);
      if (nextTab === "logs") void openLogsWithVaultGuard();
      if (nextTab === "voice") {
        if (voiceSubTab === "meeting") {
          refreshMeetingVaultSnapshot();
        }
        void refreshEngines();
      }
      if (nextTab === "engine") void refreshEngines();
    },
    [openLogsWithVaultGuard, refreshEngines, refreshMeetingVaultSnapshot, voiceSubTab],
  );

  const lockVaultNow = useCallback(() => {
    void ipc
      .lockVault()
      .then((st) => {
        setVaultStatus(st);
        setTimeline([]);
        setSelectedDate(null);
        setDayDetail(null);
        setRecentEntries([]);
        setPersonalMemory(null);
        setMeetingHistory([]);
        setMeetingState((prev) => (prev ? { ...prev, current_record: null } : prev));
      })
      .catch(() => {});
  }, []);

  const handleVaultSuccess = useCallback(
    (st: VaultStatus) => {
      const prevMode = pinModalMode;
      setVaultStatus(st);
      setPinModalMode(null);
      if (prevMode === "change") {
        showToast(wt.logs.pinChangedToast);
      }
      void refreshHistoryTimeline(selectedDate, historyScope);
      void refreshMeetingHistory(meetingScope);
    },
    [
      historyScope,
      meetingScope,
      pinModalMode,
      refreshHistoryTimeline,
      refreshMeetingHistory,
      selectedDate,
      showToast,
      wt.logs.pinChangedToast,
    ],
  );

  const handleVaultWiped = useCallback(
    (st: VaultStatus) => {
      setVaultStatus(st);
      setTimeline([]);
      setSelectedDate(null);
      setDayDetail(null);
      setRecentEntries([]);
      setPersonalMemory(null);
      setMeetingHistory([]);
      setMeetingState((prev) => (prev ? { ...prev, current_record: null } : prev));
      setPinModalMode("setup");
      showToast(wt.logs.vaultWipedToast);
    },
    [showToast, wt.logs.vaultWipedToast],
  );

  const cfg = snapshot?.config;
  const engineDotClass = llmOnline ? "ok" : snapshot?.llm_server_running ? "warn" : "err";
  const isMeetingRecording =
    meetingState?.status === "recording" || meetingState?.status === "paused";
  const isMeetingPaused = meetingState?.status === "paused";
  const isMeetingProcessing =
    meetingState?.status === "downloading_models" ||
    meetingState?.status === "diarizing" ||
    meetingState?.status === "transcribing" ||
    meetingState?.status === "summarizing";
  const activeMeetingRec = meetingState?.current_record ?? null;

  return {
    tab,
    setTab,
    voiceSubTab,
    setVoiceSubTab: selectVoiceSubTab,
    navigateToTab,
    systemLang,
    resolvedLang,
    msg,
    wt,
    snapshot,
    setSnapshot,
    cfg,
    audioLevel,
    notice,
    showToast,
    syncConfigInputs,
    devices,
    llmHealth,
    asrStatus,
    whisperStatus,
    whisperProgress,
    setWhisperProgress,
    whisperInstalling,
    setWhisperInstalling,
    qwen3Progress,
    setQwen3Progress,
    qwen3InstallingVariant,
    setQwen3InstallingVariant,
    draftUrl,
    setDraftUrl,
    draftModel,
    draftLlmBin,
    setDraftLlmBin,
    draftLlmModelPath,
    setDraftLlmModelPath,
    draftAsrDir,
    setDraftAsrDir,
    draftCustomMirror,
    setDraftCustomMirror,
    draftDelay,
    setDraftDelay,
    draftWeatherCity,
    setDraftWeatherCity,
    macPerm,
    recordingTarget,
    setRecordingTarget,
    recordingPreview,
    clearHotkey,
    vaultStatus,
    pinModalMode,
    setPinModalMode,
    lockVaultNow,
    handleVaultSuccess,
    handleVaultWiped,
    historyScope,
    setHistoryScope,
    historySubTab,
    setHistorySubTab,
    personalMemory,
    setPersonalMemory,
    editingAppCustom,
    setEditingAppCustom,
    editingProjGlossary,
    setEditingProjGlossary,
    draftStyleNotes,
    setDraftStyleNotes,
    timeline,
    selectedDate,
    setSelectedDate,
    dayDetail,
    setDayDetail,
    workerStatus,
    recentEntries,
    meetingState,
    setMeetingState,
    meetingScope,
    setMeetingScope,
    meetingHistory,
    meetingTab,
    setMeetingTab,
    isMeetingRecording,
    isMeetingPaused,
    isMeetingProcessing,
    activeMeetingRec,
    cloudConsentOpen,
    cloudConsentCountdown,
    cloudConsentHotwords,
    setCloudConsentHotwords,
    requestCloudActivation,
    cancelCloudConsent,
    confirmCloudConsent,
    draftCloudApi,
    setDraftCloudApi,
    detectedCloud,
    defaultPrompts,
    draftPrompts,
    setDraftPrompts,
    activePromptKey,
    setActivePromptKey,
    engineSource,
    isPureCodeEngine,
    isCloudEngine,
    cloudKeyEncrypted,
    cloudHasKey,
    effectiveCloudApiKey,
    llmOnline,
    localLlmAction,
    localLlmBanner,
    runLocalLlmAction,
    cloudUsage,
    setCloudUsage,
    refreshCloudUsage,
    asrEngineMode,
    whisperOnline,
    engineDotClass,
    refreshDevices,
    refreshMacPerm,
    loadDayDetail,
    refreshPersonalMemory,
    refreshHistoryTimeline,
    openLogsWithVaultGuard,
    refreshMeetingHistory,
    refreshEngines,
    persistConfigPatch,
  };
}

export type AppStoreValue = ReturnType<typeof useCreateAppStore>;

const AppStoreContext = createContext<AppStoreValue | null>(null);

export function AppStoreProvider({
  systemLang,
  initialTab,
  children,
}: {
  systemLang: ResolvedLanguage;
  initialTab?: NavTab;
  children: ReactNode;
}) {
  const value = useCreateAppStore(systemLang, initialTab);
  return createElement(AppStoreContext.Provider, { value }, children);
}

export function useAppStore(): AppStoreValue {
  const ctx = useContext(AppStoreContext);
  if (!ctx) {
    throw new Error("useAppStore must be used inside <AppStoreProvider>");
  }
  return ctx;
}
