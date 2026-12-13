import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { formatHotkeyLocalized, getMessages, resolveUiLanguage } from "../i18n";
import pkg from "../../package.json";
import type {
  AppConfig,
  AppSnapshot,
  AsrModelStatus,
  AudioDeviceInfo,
  AudioStopResult,
  GlossaryImportResult,
  GlossaryImportTarget,
  HotkeyBinding,
  LlmHealthStatus,
  MacosPermissionStatus,
  PolishResult,
  PolishTemplate,
  PunctuationStyle,
  ResolvedLanguage,
  UiLanguage,
  VoiceSnippet,
} from "../types";

type NavTab = "voice" | "longform" | "snippets" | "appearance" | "logs" | "engine";
type RecordTarget = "toggle" | "hold" | "review";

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
  const props = {
    width: 17,
    height: 17,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.85,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    style: { flexShrink: 0 },
  };
  switch (tab) {
    case "voice":
      return (
        <svg {...props}>
          <rect x="9" y="2.5" width="6" height="11" rx="3" />
          <path d="M5 10.5a7 7 0 0 0 14 0" />
          <line x1="12" y1="17.5" x2="12" y2="21.5" />
        </svg>
      );
    case "longform":
      return (
        <svg {...props}>
          <path d="M12 20h9" />
          <path d="M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4Z" />
        </svg>
      );
    case "snippets":
      return (
        <svg {...props}>
          <path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z" />
          <polyline points="3.27 6.96 12 12.01 20.73 6.96" />
          <line x1="12" y1="22.08" x2="12" y2="12" />
        </svg>
      );
    case "appearance":
      return (
        <svg {...props}>
          <circle cx="9.5" cy="12" r="5" />
          <circle cx="14.5" cy="12" r="5" />
        </svg>
      );
    case "logs":
      return (
        <svg {...props}>
          <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
          <polyline points="14 2 14 8 20 8" />
          <line x1="8" y1="13" x2="16" y2="13" />
          <line x1="8" y1="17" x2="13" y2="17" />
        </svg>
      );
    case "engine":
      return (
        <svg {...props}>
          <rect x="4" y="4" width="16" height="16" rx="2.5" />
          <rect x="9" y="9" width="6" height="6" rx="1" />
          <line x1="9" y1="1.5" x2="9" y2="4" />
          <line x1="15" y1="1.5" x2="15" y2="4" />
          <line x1="9" y1="20" x2="9" y2="22.5" />
          <line x1="15" y1="20" x2="15" y2="22.5" />
        </svg>
      );
  }
}

function SelectChevron() {
  return (
    <span className="wx-select-chevron" aria-hidden="true">
      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.1">
        <path d="M8 9l4-4 4 4" strokeLinecap="round" strokeLinejoin="round" />
        <path d="M8 15l4 4 4-4" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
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
  onOpenSetupWizard?: () => void;
}) {
  const [tab, setTab] = useState<NavTab>("voice");
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const resolvedLang = resolveUiLanguage(snapshot?.config.ui_language, systemLang);
  const msg = getMessages(resolvedLang);
  const wt = msg.workbench;
  const [audioLevel, setAudioLevel] = useState<number>(0);

  const [rawText, setRawText] = useState<string>("");
  const [polishedText, setPolishedText] = useState<string>("");
  const [template, setTemplate] = useState<PolishTemplate>("detailed_proofread");
  const [busyPolish, setBusyPolish] = useState<boolean>(false);
  const [notice, setNotice] = useState<string>("");
  const [lastCapture, setLastCapture] = useState<AudioStopResult | null>(null);

  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [llmHealth, setLlmHealth] = useState<LlmHealthStatus | null>(null);
  const [asrStatus, setAsrStatus] = useState<AsrModelStatus | null>(null);
  const [newHotword, setNewHotword] = useState<string>("");
  const [newSnippetTrigger, setNewSnippetTrigger] = useState<string>("");
  const [newSnippetContent, setNewSnippetContent] = useState<string>("");

  const [draftUrl, setDraftUrl] = useState<string>("http://127.0.0.1:18080");
  const [draftModel, setDraftModel] = useState<string>("Qwen3.5-4B");
  const [draftLlmBin, setDraftLlmBin] = useState<string>("models/bin/llama-server/llama-server.exe");
  const [draftLlmModelPath, setDraftLlmModelPath] = useState<string>("models/llm/Qwen3.5-4B-Q4_K_M.gguf");
  const [draftAsrDir, setDraftAsrDir] = useState<string>("models/asr");
  const [draftDelay, setDraftDelay] = useState<number>(150);
  const [draftWeatherCity, setDraftWeatherCity] = useState<string>("");
  const [busyWeather, setBusyWeather] = useState<boolean>(false);
  const [macPerm, setMacPerm] = useState<MacosPermissionStatus | null>(null);

  const [recordingTarget, setRecordingTarget] = useState<RecordTarget | null>(null);
  const pendingSoloModRef = useRef<string | null>(null);
  const noticeTimerRef = useRef<number | null>(null);
  const glossaryFileInputRef = useRef<HTMLInputElement | null>(null);
  const importTargetRef = useRef<GlossaryImportTarget>("auto");
  const [todayLog, setTodayLog] = useState<string>("");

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
    setDraftDelay(cfg.paste_restore_delay_ms);
    setDraftWeatherCity(cfg.weather_city ?? "");
  }, []);

  const refreshDevices = useCallback(async () => {
    const devs = await invoke<AudioDeviceInfo[]>("list_audio_devices").catch(() => []);
    setDevices(devs);
  }, []);

  const refreshTodayLog = useCallback(async () => {
    const content = await invoke<string>("get_today_log").catch(() => "");
    setTodayLog(content);
  }, []);

  const refreshEngines = useCallback(async () => {
    const [devs, llm, asr] = await Promise.all([
      invoke<AudioDeviceInfo[]>("list_audio_devices").catch(() => []),
      invoke<LlmHealthStatus>("check_llm_health").catch(() => null),
      invoke<AsrModelStatus>("check_asr_status").catch(() => null),
    ]);
    setDevices(devs);
    if (llm) setLlmHealth(llm);
    if (asr) setAsrStatus(asr);
  }, []);

  useEffect(() => {
    void invoke<AppSnapshot>("get_snapshot").then((snap) => {
      setSnapshot(snap);
      syncConfigInputs(snap.config);
      if (snap.partial_text) setRawText(snap.partial_text);
      if (snap.polished_text) setPolishedText(snap.polished_text);
    });
    void refreshEngines();
    void refreshTodayLog();
    if (IS_MAC) {
      void invoke<MacosPermissionStatus>("check_macos_permissions")
        .then((perm) => setMacPerm(perm))
        .catch(() => {});
    }

    const unlistenSnap = listen<AppSnapshot>("state-changed", (event) => {
      setSnapshot(event.payload);
      syncConfigInputs(event.payload.config);
      if (event.payload.config.mode === "review" && event.payload.partial_text) {
        setRawText(event.payload.partial_text);
      }
      if (event.payload.polished_text) {
        setPolishedText(event.payload.polished_text);
      }
    });
    const unlistenLevel = listen<number>("audio-level", (event) => {
      setAudioLevel(event.payload);
    });

    return () => {
      void unlistenSnap.then((fn) => fn());
      void unlistenLevel.then((fn) => fn());
      if (noticeTimerRef.current !== null) {
        window.clearTimeout(noticeTimerRef.current);
      }
    };
  }, [refreshEngines, refreshTodayLog, syncConfigInputs]);

  const llmOnline = Boolean(llmHealth?.reachable || snapshot?.llm_ready);

  useEffect(() => {
    if (!snapshot?.llm_server_running || llmOnline) return;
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

  useEffect(() => {
    if (!recordingTarget || !snapshot) return;
    pendingSoloModRef.current = null;
    void invoke("set_hotkey_capture_mode", { enabled: true });

    const finishRecording = (binding: HotkeyBinding | null) => {
      const target = recordingTarget;
      setRecordingTarget(null);
      pendingSoloModRef.current = null;
      void invoke("set_hotkey_capture_mode", { enabled: false });
      if (!binding) return;

      const patch: Partial<AppConfig> =
        target === "toggle"
          ? { toggle_hotkey: binding }
          : target === "hold"
            ? { quick_hotkey: binding }
            : { review_hotkey: binding };

      void persistConfigPatch(
        patch,
        wt.toasts.hotkeyUpdated(formatHotkeyLocalized(binding, resolvedLang, IS_MAC)),
      );
    };

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (e.code === "Escape") {
        finishRecording(null);
        showToast(wt.toasts.hotkeyCancelled);
        return;
      }

      const canonicalKey = normalizeBrowserKeyCode(e.code);
      if (MODIFIER_KEYS.has(canonicalKey)) {
        pendingSoloModRef.current = canonicalKey;
        return;
      }

      pendingSoloModRef.current = null;
      const modifiers: string[] = [];
      if (e.ctrlKey) modifiers.push("Ctrl");
      if (e.altKey) modifiers.push("Alt");
      if (e.shiftKey) modifiers.push("Shift");
      if (e.metaKey) modifiers.push("Win");

      finishRecording({ modifiers, key: canonicalKey });
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (!pendingSoloModRef.current) return;
      const canonicalKey = normalizeBrowserKeyCode(e.code);
      if (canonicalKey === pendingSoloModRef.current) {
        e.preventDefault();
        e.stopPropagation();
        finishRecording({ modifiers: [], key: canonicalKey });
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      void invoke("set_hotkey_capture_mode", { enabled: false });
    };
  }, [recordingTarget, snapshot, persistConfigPatch, showToast, resolvedLang, wt.toasts]);

  const isListening = snapshot?.phase === "listening";
  const cfg = snapshot?.config;

  const handleToggleLongformRecording = async () => {
    try {
      if (isListening) {
        const res = await invoke<AudioStopResult>("stop_listening");
        setLastCapture(res);
        showToast(wt.toasts.captureEnded((res.duration_ms / 1000).toFixed(1)));
      } else {
        setLastCapture(null);
        await invoke("set_mode", { mode: "review" });
        await invoke("start_listening");
        showToast(wt.toasts.longformStarted);
      }
    } catch (err) {
      showToast(wt.toasts.captureFailed(String(err)));
    }
  };

  const handlePolish = async () => {
    if (!rawText.trim()) {
      showToast(wt.toasts.needInputBeforePolish);
      return;
    }
    setBusyPolish(true);
    try {
      const res = await invoke<PolishResult>("polish_raw_text", {
        rawText,
        template,
      });
      setPolishedText(res.cleaned_text);
      void refreshTodayLog();
      showToast(wt.toasts.polishDone(res.duration_ms));
    } catch (err) {
      showToast(wt.toasts.polishFailed(String(err)));
    } finally {
      setBusyPolish(false);
    }
  };

  const handlePasteResult = async () => {
    const text = polishedText.trim() || rawText.trim();
    if (!text) return;
    try {
      await invoke("paste_to_active_window", { text });
      showToast(wt.toasts.pastedToCursor);
    } catch (err) {
      showToast(wt.toasts.pasteFailed(String(err)));
    }
  };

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
    { id: "longform", label: wt.nav.longform },
    { id: "snippets", label: wt.nav.snippets },
    { id: "appearance", label: wt.nav.appearance },
    { id: "logs", label: wt.nav.logs },
    { id: "engine", label: wt.nav.engine },
  ];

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
          {isRec ? wt.keyPillRecording : formatHotkeyLocalized(binding, resolvedLang, IS_MAC)}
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
          <div className="wx-brand-icon" data-tauri-drag-region>
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#ffffff" strokeWidth="2.3">
              <rect x="9" y="3" width="6" height="10" rx="3" fill="#ffffff" />
              <path d="M5 10.5a7 7 0 0 0 14 0" strokeLinecap="round" />
              <line x1="12" y1="17.5" x2="12" y2="21" strokeLinecap="round" />
            </svg>
          </div>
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
                if (item.id === "logs") void refreshTodayLog();
                if (item.id === "voice" || item.id === "engine") void refreshEngines();
              }}
            >
              <NavIcon tab={item.id} />
              <span className="wx-nav-label">{item.label}</span>
              {item.id === "engine" && tab !== "engine" && (
                <span className={`wx-status-dot ${engineDotClass}`} />
              )}
            </button>
          ))}
        </nav>
      </aside>

      <div className="wx-main">
        <div className="wx-titlebar" data-tauri-drag-region>
          <span
            className="wx-version-badge"
            data-tauri-drag-region
            title={`ShionType v${pkg.version}`}
          >
            v{pkg.version}
          </span>
          <button
            type="button"
            className="wx-win-btn"
            aria-label={wt.winMinimize}
            onClick={() => void invoke("minimize_main_window")}
          >
            <svg width="12" height="12" viewBox="0 0 12 12" stroke="currentColor" strokeWidth="1.4">
              <line x1="2" y1="6" x2="10" y2="6" strokeLinecap="round" />
            </svg>
          </button>
          <button
            type="button"
            className="wx-win-btn close"
            aria-label={wt.winHideToTray}
            title={wt.winHideTooltip}
            onClick={() => void invoke("hide_main_window")}
          >
            <svg width="12" height="12" viewBox="0 0 12 12" stroke="currentColor" strokeWidth="1.4">
              <line x1="2.5" y1="2.5" x2="9.5" y2="9.5" strokeLinecap="round" />
              <line x1="9.5" y1="2.5" x2="2.5" y2="9.5" strokeLinecap="round" />
            </svg>
          </button>
        </div>

        <div className="wx-scroll">
          <div className="wx-container">
            {tab === "voice" && cfg && (
              <>
                <h1 className="wx-page-title">{wt.voice.title}</h1>

                {macPerm?.is_macos && !macPerm.accessibility_trusted && (
                  <div className="wx-card">
                    <div className="wx-row">
                      <div className="wx-row-text">
                        <div className="wx-row-title">{wt.voice.macPermTitle}</div>
                        <div className="wx-row-desc">{wt.voice.macPermDesc}</div>
                      </div>
                      <div className="wx-row-actions">
                        <button
                          type="button"
                          className="wx-btn primary"
                          onClick={() =>
                            void invoke("open_macos_privacy_settings", { kind: "accessibility" })
                          }
                        >
                          {wt.voice.macPermGrant}
                        </button>
                        <button
                          type="button"
                          className="wx-btn"
                          onClick={() =>
                            void invoke<MacosPermissionStatus>("check_macos_permissions").then(
                              (p) => setMacPerm(p),
                            )
                          }
                        >
                          {wt.voice.macPermRecheck}
                        </button>
                      </div>
                    </div>
                  </div>
                )}

                <div className="wx-card">
                  <div className="wx-row-compact">
                    <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="#4e5969" strokeWidth="1.8">
                      <line x1="5" y1="9" x2="5" y2="15" strokeLinecap="round" />
                      <line x1="9.5" y1="5" x2="9.5" y2="19" strokeLinecap="round" />
                      <line x1="14" y1="7.5" x2="14" y2="16.5" strokeLinecap="round" />
                      <line x1="18.5" y1="10" x2="18.5" y2="14" strokeLinecap="round" />
                    </svg>
                    <span className="wx-intro-text">{wt.voice.intro1}</span>
                  </div>
                  <div className="wx-row-compact">
                    <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="#4e5969" strokeWidth="1.8">
                      <path d="M7 3h10M7 21h10M8 3v4l4 5-4 5v4M16 3v4l-4 5 4 5v4" strokeLinecap="round" strokeLinejoin="round" />
                    </svg>
                    <span className="wx-intro-text">{wt.voice.intro2}</span>
                  </div>
                  <div className="wx-row-compact">
                    <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="#4e5969" strokeWidth="1.8">
                      <circle cx="12" cy="12" r="9" />
                      <line x1="3.6" y1="9" x2="20.4" y2="9" />
                      <line x1="3.6" y1="15" x2="20.4" y2="15" />
                      <ellipse cx="12" cy="12" rx="4" ry="9" />
                    </svg>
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
              </>
            )}

            {tab === "longform" && (
              <>
                <h1 className="wx-page-title">{wt.longform.title}</h1>

                <div className="wx-card-pad">
                  <div className="wx-row-actions">
                    <button
                      type="button"
                      className={`wx-btn ${isListening ? "danger" : "primary"}`}
                      onClick={handleToggleLongformRecording}
                    >
                      {isListening ? wt.longform.stopRec : wt.longform.startRec}
                    </button>

                    <div className="wx-meter-track">
                      <div
                        className="wx-meter-fill"
                        style={{ width: `${Math.min(100, Math.round(audioLevel * 380))}%` }}
                      />
                    </div>

                    <div className="wx-select-wrap">
                      <select
                        className="wx-select"
                        value={template}
                        onChange={(e) => setTemplate(e.target.value as PolishTemplate)}
                      >
                        {wt.templates.map((item) => (
                          <option key={item.value} value={item.value}>
                            {item.label}
                          </option>
                        ))}
                      </select>
                      <SelectChevron />
                    </div>

                    <button
                      type="button"
                      className="wx-btn primary"
                      disabled={busyPolish || !rawText.trim()}
                      onClick={handlePolish}
                    >
                      {busyPolish ? wt.longform.polishingBtn : wt.longform.polishBtn}
                    </button>
                  </div>

                  <div className="wx-split-grid">
                    <div>
                      <div className="wx-row-desc" style={{ marginBottom: 6 }}>
                        {wt.longform.rawLabel}
                        {lastCapture ? ` · ${(lastCapture.duration_ms / 1000).toFixed(1)}s` : ""}
                      </div>
                      <textarea
                        className="wx-textarea"
                        placeholder={wt.longform.rawPlaceholder}
                        value={rawText}
                        onChange={(e) => setRawText(e.target.value)}
                      />
                    </div>
                    <div>
                      <div className="wx-row-desc" style={{ marginBottom: 6 }}>
                        {wt.longform.outputLabel}
                        {snapshot?.last_duration_ms !== null &&
                        snapshot?.last_duration_ms !== undefined
                          ? ` · ${snapshot.last_duration_ms} ms`
                          : ""}
                      </div>
                      <textarea
                        className="wx-textarea"
                        placeholder={wt.longform.outputPlaceholder}
                        value={polishedText}
                        onChange={(e) => setPolishedText(e.target.value)}
                      />
                    </div>
                  </div>

                  <div className="wx-row-actions">
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() => {
                        const txt = polishedText.trim() || rawText.trim();
                        if (!txt) return;
                        void navigator.clipboard.writeText(txt);
                        showToast(wt.toasts.copiedClipboard);
                      }}
                    >
                      {wt.longform.copyBtn}
                    </button>
                    <button type="button" className="wx-btn" onClick={handlePasteResult}>
                      {wt.longform.pasteBtn}
                    </button>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() => {
                        setRawText("");
                        setPolishedText("");
                      }}
                    >
                      {wt.longform.clearBtn}
                    </button>
                  </div>
                </div>

                {snapshot && snapshot.segments.length > 0 && (
                  <div className="wx-card-pad">
                    <div className="wx-row-title">
                      {wt.longform.segmentsTitle(snapshot.segments.length)}
                    </div>
                    <div className="wx-segment-list">
                      {snapshot.segments.map((seg) => (
                        <div key={seg.seq} className="wx-segment-item">
                          <span className="wx-segment-time">
                            [{formatMs(seg.start_ms)}-{formatMs(seg.end_ms)}]
                          </span>
                          <span>{seg.raw_text}</span>
                        </div>
                      ))}
                    </div>
                  </div>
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
                  <div className="wx-row-desc" style={{ marginTop: -6 }}>
                    {wt.snippets.snippetsDesc}
                  </div>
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
                  <div className="wx-row-desc" style={{ marginTop: -6 }}>
                    {wt.snippets.hotwordsDesc}
                  </div>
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

            {tab === "appearance" && cfg && (
              <>
                <h1 className="wx-page-title">{wt.appearance.title}</h1>

                <div className="wx-card-pad">
                  <div style={{ display: "flex", alignItems: "center", gap: 16 }}>
                    <div className="wx-orb-preview-box">
                      <div className="orb-sphere" style={{ cursor: "default", width: 56, height: 56 }}>
                        <svg viewBox="0 0 48 30" width="38" height="24" aria-hidden="true">
                          <rect x="7.5" y="4" width="7.2" height="11.8" rx="3.6" fill="#ffffff" />
                          <path
                            d="M4.8 11.8a6.3 6.3 0 0 0 12.6 0"
                            fill="none"
                            stroke="#ffffff"
                            strokeWidth="2"
                            strokeLinecap="round"
                          />
                          <line x1="11.1" y1="18.2" x2="11.1" y2="23.2" stroke="#ffffff" strokeWidth="2" strokeLinecap="round" />
                          <line x1="7.8" y1="23.2" x2="14.4" y2="23.2" stroke="#ffffff" strokeWidth="2" strokeLinecap="round" />
                          <rect x="24" y="10.5" width="2.6" height="8" rx="1.3" fill="#ffffff" />
                          <rect x="29" y="6" width="2.6" height="17" rx="1.3" fill="#ffffff" />
                          <rect x="34" y="8.5" width="2.6" height="12" rx="1.3" fill="#ffffff" />
                          <rect x="39" y="11.5" width="2.6" height="6" rx="1.3" fill="#ffffff" />
                        </svg>
                      </div>
                    </div>
                    <div style={{ flex: 1 }}>
                      <div className="wx-row-title">{wt.appearance.orbTitle}</div>
                      <div className="wx-row-desc" style={{ marginBottom: 10 }}>
                        {wt.appearance.orbDesc}
                      </div>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => void invoke("toggle_overlay")}
                      >
                        {wt.appearance.orbToggleBtn}
                      </button>
                    </div>
                  </div>
                </div>

                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.appearance.uiLangTitle}</div>
                      <div className="wx-row-desc">{wt.appearance.uiLangDesc}</div>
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
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.appearance.deliveryTitle}</div>
                      <div className="wx-row-desc">{wt.appearance.deliveryDesc}</div>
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
                        <option value="pill">{wt.appearance.deliveryPill}</option>
                        <option value="inline">{wt.appearance.deliveryInline}</option>
                      </select>
                      <SelectChevron />
                    </div>
                  </div>

                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.appearance.typingTitle}</div>
                      <div className="wx-row-desc">{wt.appearance.typingDesc}</div>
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
                    <div className="wx-row-text">
                      <div className="wx-row-title">{wt.appearance.delayTitle}</div>
                      <div className="wx-row-desc">{wt.appearance.delayDesc}</div>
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
            )}

            {tab === "logs" && (
              <>
                <h1 className="wx-page-title">{wt.logs.title}</h1>

                <div className="wx-card-pad">
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
                    <span className="wx-row-desc" style={{ marginTop: 0 }}>
                      {snapshot?.today_log_path || wt.logs.defaultPathHint}
                    </span>
                    <div className="wx-row-actions">
                      <button type="button" className="wx-btn" onClick={refreshTodayLog}>
                        {wt.logs.refreshBtn}
                      </button>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => {
                          if (!todayLog) return;
                          void navigator.clipboard.writeText(todayLog);
                          showToast(wt.toasts.copiedLog);
                        }}
                      >
                        {wt.logs.copyAllBtn}
                      </button>
                    </div>
                  </div>
                  <textarea
                    className="wx-textarea"
                    style={{ minHeight: 390, fontFamily: "Consolas, monospace", fontSize: 12.5 }}
                    readOnly
                    value={todayLog || wt.logs.emptyValue}
                  />
                </div>
              </>
            )}

            {tab === "engine" && cfg && (
              <>
                <h1 className="wx-page-title">{wt.engine.title}</h1>

                <div className="wx-card">
                  <div className="wx-row">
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
                      <div className="wx-row-title">{wt.engine.asrTitle}</div>
                      <div className="wx-row-desc">
                        {asrStatus?.ready
                          ? asrStatus.active_engine_label
                          : asrStatus?.message ?? wt.engine.asrUnchecked}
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

                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">
                        {wt.engine.wizardRowTitle(cfg.llm_model, cfg.llm_backend.toUpperCase())}
                      </div>
                      <div className="wx-row-desc">{wt.engine.wizardRowDesc}</div>
                    </div>
                    {onOpenSetupWizard && (
                      <button type="button" className="wx-btn" onClick={onOpenSetupWizard}>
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
          </div>
        </div>
      </div>

      {notice && <div className="wx-toast">{notice}</div>}
    </div>
  );
}
