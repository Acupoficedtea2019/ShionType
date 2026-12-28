import { useEffect, useRef, useState } from "react";
import { AppIcon, SHION_POSES } from "../../components/AppIcon";
import { BubbleExpandButton, SpringCollapse } from "../../components/CollapsibleCard";
import { ShionAnimatedHero } from "../../components/ShionAnimatedHero";
import {
  CLOUD_PROVIDER_PRESETS,
  KeyPill,
  SelectChevron,
  Switch,
} from "../../components/WorkbenchControls";
import { EngineDeployCard } from "./EngineDeployCard";
import { ModelCapabilityHub } from "./ModelCapabilityHub";
import { ipc } from "../../services/ipc";
import { useAppStore } from "../../stores/appStore";
import type {
  CloudApiConfig,
  CloudApiFormat,
  DownloadMirror,
  LlmHealthStatus,
} from "../../types";

export function EngineTab() {
  const {
    cfg,
    snapshot,
    setSnapshot,
    syncConfigInputs,
    wt,
    resolvedLang,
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
    recordingTarget,
    setRecordingTarget,
    recordingPreview,
    clearHotkey,
    isPureCodeEngine,
    isCloudEngine,
    cloudKeyEncrypted,
    cloudHasKey,
    effectiveCloudApiKey,
    llmOnline,
    localLlmAction,
    runLocalLlmAction,
    cloudUsage,
    setCloudUsage,
    refreshCloudUsage,
    asrEngineMode,
    whisperOnline,
    draftCloudApi,
    setDraftCloudApi,
    detectedCloud,
    requestCloudActivation,
    refreshEngines,
    persistConfigPatch,
    showToast,
  } = useAppStore();

  const [showCloudKey, setShowCloudKey] = useState<boolean>(false);
  const [cloudTesting, setCloudTesting] = useState<boolean>(false);
  const [cloudTestResult, setCloudTestResult] = useState<LlmHealthStatus | null>(null);
  const [cloudEditorOpen, setCloudEditorOpen] = useState<boolean>(false);
  const [cloudDeployOpen, setCloudDeployOpen] = useState<boolean>(false);
  const [deployPanelOpen, setDeployPanelOpen] = useState<boolean>(false);
  const cloudSectionRef = useRef<HTMLDivElement | null>(null);
  const llmSectionRef = useRef<HTMLDivElement | null>(null);
  const [inlineCloudRiskAck, setInlineCloudRiskAck] = useState<boolean>(false);
  const [rateEditorOpen, setRateEditorOpen] = useState<boolean>(false);
  const [customInRate, setCustomInRate] = useState<string>("");
  const [customOutRate, setCustomOutRate] = useState<string>("");
  const [customRateCurrency, setCustomRateCurrency] = useState<"CNY" | "USD">("CNY");
  const [step1Open, setStep1Open] = useState<boolean>(false);
  const [step2Open, setStep2Open] = useState<boolean>(false);
  const [advancedOpen, setAdvancedOpen] = useState<boolean>(false);
  const [draftOmniUrl, setDraftOmniUrl] = useState<string>("");
  const [draftOmniModel, setDraftOmniModel] = useState<string>("Qwen/Qwen3-ASR-1.7B");
  const [omniTesting, setOmniTesting] = useState<boolean>(false);
  const [omniStatusText, setOmniStatusText] = useState<string>("");
  const [omniStatusError, setOmniStatusError] = useState<boolean>(false);

  useEffect(() => {
    if (whisperInstalling || qwen3InstallingVariant !== null) {
      setStep1Open(true);
    }
  }, [whisperInstalling, qwen3InstallingVariant]);

  useEffect(() => {
    setDraftOmniUrl(cfg?.asr_omni_base_url ?? "");
    setDraftOmniModel(cfg?.asr_omni_model || "Qwen/Qwen3-ASR-1.7B");
  }, [cfg?.asr_omni_base_url, cfg?.asr_omni_model]);

  if (!cfg) return null;

  const asrSummaryLabel =
    asrEngineMode === "qwen3_asr_17b"
      ? "Qwen3-ASR 1.7B"
      : asrEngineMode === "qwen3_asr_06b"
        ? "Qwen3-ASR 0.6B"
        : asrEngineMode === "whisper_turbo"
          ? "Whisper Turbo"
          : asrStatus?.active_engine_label?.trim() || "SenseVoice-Small";
  const llmSummaryLabel = isPureCodeEngine
    ? wt.engine.pureCodeSummaryLabel
    : isCloudEngine
      ? cloudHasKey
        ? `${cfg.cloud_api?.provider_name || detectedCloud?.provider_name || "Cloud"} · ${cfg.cloud_api?.model || detectedCloud?.model || "deepseek-chat"}`
        : wt.engine.cloudStatusNoKey
      : cfg.llm_model.trim()
        ? `${cfg.llm_model} · ${cfg.llm_backend.toUpperCase()}`
        : cfg.llm_backend.toUpperCase();

  const riskAlreadyAcked = Boolean(cfg.cloud_privacy_acknowledged);
  const showCloudPanel = isCloudEngine || cloudEditorOpen;
  const activePanel: "pure_code" | "local" | "cloud" = showCloudPanel
    ? "cloud"
    : isPureCodeEngine
      ? "pure_code"
      : "local";
  const hasTypedNewKey = draftCloudApi.api_key.trim().length > 0;
  const hasUnsavedCloudChanges =
    hasTypedNewKey ||
    !isCloudEngine ||
    !riskAlreadyAcked ||
    draftCloudApi.base_url.trim() !== (cfg.cloud_api?.base_url ?? "").trim() ||
    draftCloudApi.model.trim() !== (cfg.cloud_api?.model ?? "").trim() ||
    draftCloudApi.api_format !== (cfg.cloud_api?.api_format ?? "auto");
  const showPreSaveRiskNotice =
    showCloudPanel && (hasTypedNewKey || !cloudHasKey || !riskAlreadyAcked || !isCloudEngine);

  return (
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
              {isPureCodeEngine
                ? wt.engine.pureCodeReadyBadge
                : isCloudEngine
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

      <ModelCapabilityHub
        onJumpToCloud={() => {
          setStep2Open(true);
          setCloudEditorOpen(true);
          window.setTimeout(() => {
            cloudSectionRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
          }, 120);
        }}
        onJumpToLocalLlm={() => {
          setStep2Open(true);
          setCloudEditorOpen(false);
          if (isCloudEngine || isPureCodeEngine) {
            void persistConfigPatch({ engine_source: "local" }, wt.toasts.localSwitched).then(
              () => refreshEngines(),
            );
          }
          window.setTimeout(() => {
            llmSectionRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
          }, 120);
        }}
      />

      {/* Step 1: Local Prerequisite ASR Engine (Default Collapsed) */}
      <div className="wx-card wx-collapsible-card">
        <div
          className="wx-collapsible-head"
          onClick={() => setStep1Open((v) => !v)}
        >
          <div className="wx-collapsible-head-left">
            <div className="wx-iconbox">
              <AppIcon name="voice" size={18} />
            </div>
            <div className="wx-row-text">
              <div className="wx-collapsible-title-row">
                <span className="engine-step-badge">{wt.engine.step1Badge}</span>
                <span className="wx-row-title">{wt.engine.step1ShortTitle}</span>
                <span className="wx-summary-chip">
                  <span
                    className={`wx-status-dot ${asrStatus?.ready ? "ok" : "warn"}`}
                    style={{ width: 6, height: 6 }}
                  />
                  <span>{asrSummaryLabel}</span>
                </span>
              </div>
            </div>
          </div>
          <BubbleExpandButton
            open={step1Open}
            onToggle={() => setStep1Open((v) => !v)}
            expandLabel={wt.engine.expandBubbleLabel}
            collapseLabel={wt.engine.collapseBubbleLabel}
          />
        </div>

        <SpringCollapse open={step1Open}>
          <div className="wx-collapsible-content">
        <div className="wx-row">
          <div className="wx-row-left">
            <div className="wx-row-text">
              <div className="wx-row-head-inline" style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span className="wx-row-title">{wt.engine.asrTitle}</span>
                <span className="wx-tier-badge">{wt.engine.asrMandatoryBadge}</span>
              </div>
              {!asrStatus?.ready && asrStatus?.message && (
                <div className="wx-row-desc">{asrStatus.message}</div>
              )}
            </div>
          </div>
          <button
            type="button"
            className="wx-btn"
            onClick={async () => {
              await ipc.reloadAsrEngine();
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
              {wt.engine.asrMirrorLabel}
              {resolvedLang === "en" ? ": " : "："}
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
                          await ipc.installWhisperTurbo();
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
                        onClick={() => void ipc.cancelWhisperInstall()}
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
                  </div>
                  <div className="wx-row-actions">
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={async () => {
                        try {
                          await ipc.startWhisperServer();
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
                        void ipc.stopWhisperServer().then(() => refreshEngines())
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

              if (isInstalled && !isDownloadingThis) {
                return null;
              }

              return (
                <div className="wx-whisper-panel">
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
                              await ipc.installQwen3Asr(activeVariant);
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
                            onClick={() => void ipc.cancelQwen3AsrInstall()}
                          >
                            {wt.engine.whisperCancelBtn}
                          </button>
                        )}
                      </div>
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
              void ipc.clearContext();
              showToast(wt.toasts.contextCleared);
            }}
          >
            {wt.engine.clearBtn}
          </button>
        </div>
          </div>
        </SpringCollapse>
      </div>

      {/* Step 2: Text Refinement LLM (Local Offline vs Cloud API, Default Collapsed) */}
      <div className="wx-card wx-collapsible-card">
        <div
          className="wx-collapsible-head"
          onClick={() => setStep2Open((v) => !v)}
        >
          <div className="wx-collapsible-head-left">
            <div className="wx-iconbox">
              <AppIcon
                name={isCloudEngine ? "spark" : isPureCodeEngine ? "shield" : "engine"}
                size={18}
              />
            </div>
            <div className="wx-row-text">
              <div className="wx-collapsible-title-row">
                <span className="engine-step-badge">{wt.engine.step2Badge}</span>
                <span className="wx-row-title">{wt.engine.step2ShortTitle}</span>
                <span className="wx-summary-chip">
                  {!isCloudEngine && (
                    <span
                      className={`wx-llm-signal ${
                        isPureCodeEngine
                          ? "green"
                          : localLlmAction !== null ||
                              (!llmOnline && snapshot?.llm_server_running)
                            ? "yellow"
                            : llmOnline
                              ? "green"
                              : "red"
                      }`}
                      style={{ width: 7, height: 7 }}
                    />
                  )}
                  <span>{llmSummaryLabel}</span>
                </span>
              </div>
            </div>
          </div>
          <BubbleExpandButton
            open={step2Open}
            onToggle={() => setStep2Open((v) => !v)}
            expandLabel={wt.engine.expandBubbleLabel}
            collapseLabel={wt.engine.collapseBubbleLabel}
          />
        </div>

        <SpringCollapse open={step2Open}>
          <div
            className="wx-collapsible-content"
            style={{
              padding: "14px 16px 16px",
              display: "flex",
              flexDirection: "column",
              gap: 12,
            }}
          >
      <div className="wx-engine-triple-grid">
        <button
          type="button"
          className={`wx-engine-mode-card ${activePanel === "pure_code" ? "selected" : ""}`}
          onClick={() => {
            setCloudEditorOpen(false);
            if (!isPureCodeEngine) {
              void persistConfigPatch(
                {
                  engine_source: "pure_code",
                  ...(cfg.bidirectional_translate_enabled
                    ? { bidirectional_translate_enabled: false }
                    : {}),
                },
                wt.toasts.pureCodeSwitched,
              ).then(() => refreshEngines());
            }
          }}
        >
          <div className="wx-engine-mode-body">
            <div className="wx-engine-mode-head">
              <AppIcon name="shield" size={16} />
              <span className="wx-engine-mode-title">{wt.engine.pureCodeCardTitle}</span>
              <span className="wx-tier-badge">
                {isPureCodeEngine && !cloudEditorOpen
                  ? wt.engine.activeBadge
                  : wt.engine.pureCodeCardBadge}
              </span>
            </div>
            <div className="wx-engine-mode-meta">{wt.engine.pureCodeCardMeta}</div>
          </div>
          <img
            src={SHION_POSES.vibeCode}
            alt="Shion Pure-Code"
            className="wx-engine-mode-art"
          />
        </button>

        <button
          type="button"
          className={`wx-engine-mode-card ${activePanel === "local" ? "selected" : ""}`}
          onClick={() => {
            setCloudEditorOpen(false);
            if (isCloudEngine || isPureCodeEngine) {
              void persistConfigPatch(
                { engine_source: "local" },
                wt.toasts.localSwitched,
              ).then(() => refreshEngines());
            }
          }}
        >
          <div className="wx-engine-mode-body">
            <div className="wx-engine-mode-head">
              <AppIcon name="engine" size={16} />
              <span className="wx-engine-mode-title">{wt.engine.localCardTitle}</span>
              {!isCloudEngine && !isPureCodeEngine && !cloudEditorOpen && (
                <span className="wx-tier-badge">{wt.engine.activeBadge}</span>
              )}
            </div>
            <div className="wx-engine-mode-meta">
              {cfg.llm_model.trim()
                ? `${cfg.llm_model} · ${cfg.llm_backend.toUpperCase()}`
                : cfg.llm_backend.toUpperCase()}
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
          className={`wx-engine-mode-card ${activePanel === "cloud" ? "selected" : ""}`}
          onClick={() => {
            if (cloudHasKey && riskAlreadyAcked) {
              setCloudEditorOpen(false);
              if (!isCloudEngine) {
                void persistConfigPatch(
                  { engine_source: "cloud" },
                  wt.toasts.cloudSwitched,
                );
              }
            } else {
              setCloudEditorOpen(true);
            }
          }}
        >
          <div className="wx-engine-mode-body">
            <div className="wx-engine-mode-head">
              <AppIcon name="spark" size={16} />
              <span className="wx-engine-mode-title">{wt.engine.cloudCardTitle}</span>
              <span className="wx-tier-badge">
                {isCloudEngine && cloudHasKey && riskAlreadyAcked
                  ? wt.engine.activeBadge
                  : showCloudPanel
                    ? wt.engine.cloudDraftBadge
                    : wt.engine.recommendedBadge}
              </span>
            </div>
            <div className="wx-engine-mode-meta">
              {cloudHasKey
                ? `${cfg.cloud_api?.provider_name || detectedCloud?.provider_name || "DeepSeek"} · ${cfg.cloud_api?.model || detectedCloud?.model || "deepseek-chat"}`
                : wt.engine.cloudStatusNoKey}
            </div>
          </div>
          <img
            src={SHION_POSES.cloudThink}
            alt="Shion Cloud"
            className="wx-engine-mode-art"
          />
        </button>
      </div>

      {activePanel === "cloud" ? (
        <div className="wx-engine-nested-card" ref={cloudSectionRef}>
          <div className="wx-card-pad">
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
                        void ipc
                          .clearCloudApiKey()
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

              {showPreSaveRiskNotice && (
                <div
                  className="wx-detect-banner"
                  style={{
                    flexDirection: "column",
                    alignItems: "stretch",
                    gap: 8,
                    background: "#fffbeb",
                    borderColor: "#fcd34d",
                    color: "#78350f",
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 700, fontSize: 13 }}>
                      <AppIcon name="shield" size={15} />
                      <span>{wt.engine.cloudUnsavedRiskTitle}</span>
                    </div>
                    {hasUnsavedCloudChanges && (
                      <span
                        className="wx-tier-badge"
                        style={{ background: "#fef3c7", color: "#92400e", border: "1px solid #f59e0b" }}
                      >
                        {wt.engine.cloudUnsavedBadge}
                      </span>
                    )}
                  </div>
                  <div style={{ fontSize: 12, lineHeight: 1.55 }}>{wt.engine.cloudUnsavedRiskDesc}</div>
                  <ul style={{ margin: "2px 0 2px 18px", padding: 0, fontSize: 12, lineHeight: 1.5, display: "flex", flexDirection: "column", gap: 3 }}>
                    <li>{wt.cloudConsent.point1}</li>
                    <li>{wt.cloudConsent.point2}</li>
                    <li>{wt.cloudConsent.point3}</li>
                  </ul>
                  {!riskAlreadyAcked && (
                    <label
                      style={{
                        display: "flex",
                        alignItems: "center",
                        gap: 8,
                        marginTop: 2,
                        padding: "6px 8px",
                        borderRadius: 8,
                        background: "rgba(255, 255, 255, 0.72)",
                        border: "1px solid #f59e0b",
                        cursor: "pointer",
                        fontSize: 12.5,
                        fontWeight: 600,
                      }}
                    >
                      <input
                        type="checkbox"
                        checked={inlineCloudRiskAck}
                        onChange={(e) => setInlineCloudRiskAck(e.target.checked)}
                      />
                      <span>{wt.engine.cloudInlineAckLabel}</span>
                    </label>
                  )}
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
                      const res = await ipc.testCloudApiConnection({
                        ...draftCloudApi,
                        api_key: effectiveCloudApiKey,
                      });
                      setCloudTestResult(res);
                      void refreshCloudUsage();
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
                      (await ipc
                        .detectCloudApiConfig({
                          apiKey: effectiveCloudApiKey,
                          baseUrl: draftCloudApi.base_url,
                          apiFormat: draftCloudApi.api_format,
                          model: draftCloudApi.model,
                        })
                        .catch(() => null));
                    const normalized: CloudApiConfig = det
                      ? {
                          ...draftCloudApi,
                          api_key: effectiveCloudApiKey,
                          provider_name: det.provider_name,
                          base_url: det.base_url,
                          model: det.model,
                        }
                      : { ...draftCloudApi, api_key: effectiveCloudApiKey };
                    if (riskAlreadyAcked || inlineCloudRiskAck) {
                      setDraftCloudApi({ ...normalized, api_key: "" });
                      setCloudEditorOpen(false);
                      await persistConfigPatch(
                        {
                          cloud_privacy_acknowledged: true,
                          engine_source: "cloud",
                          cloud_api: normalized,
                        },
                        wt.toasts.cloudSaved,
                      );
                      void refreshEngines();
                      return;
                    }
                    requestCloudActivation(async (privacyPatch) => {
                      setDraftCloudApi({ ...normalized, api_key: "" });
                      setCloudEditorOpen(false);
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
              {(snapshot?.setup_required || (asrStatus && !asrStatus.ready)) && (
                <div style={{ marginTop: 8, paddingTop: 10, borderTop: "1px dashed var(--border)" }}>
                  <button
                    type="button"
                    className="wx-btn"
                    onClick={() => setCloudDeployOpen((v) => !v)}
                  >
                    {cloudDeployOpen ? wt.hub.cloudDeployHideBtn : wt.hub.cloudDeployToggleBtn}
                  </button>
                  {cloudDeployOpen && (
                    <div style={{ marginTop: 12 }}>
                      <EngineDeployCard
                        mode="cloud"
                        onDone={() => setCloudDeployOpen(false)}
                      />
                    </div>
                  )}
                </div>
              )}
            </div>
          </div>

          <div className="wx-row">
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.engine.fallbackLocalTitle}</div>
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
                void persistConfigPatch({
                  cloud_api: {
                    ...next,
                    api_key: effectiveCloudApiKey,
                  },
                });
              }}
            />
          </div>

          <div className="wx-row">
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.engine.cloudHotwordsTitle}</div>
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

          <div className="wx-cloud-usage-section" style={{ borderTop: "1px solid var(--border)", padding: "16px 20px", display: "flex", flexDirection: "column", gap: 10 }}>
            <div className="wx-cloud-usage-head">
              <div>
                <div className="wx-row-title">{wt.engine.cloudUsageTitle}</div>
                <div className="wx-row-desc">
                  {wt.engine.cloudUsageRateHint(
                    cloudUsage?.active_pricing.input_per_m ?? 2.0,
                    cloudUsage?.active_pricing.output_per_m ?? 8.0,
                    cloudUsage?.active_pricing.currency ?? "CNY",
                    Boolean(cloudUsage?.active_pricing.is_custom),
                  )}
                </div>
              </div>
              <div className="wx-row-actions">
                <button
                  type="button"
                  className="wx-btn"
                  onClick={() => {
                    if (!rateEditorOpen) {
                      setCustomInRate(
                        cloudUsage?.custom_input_per_m != null
                          ? String(cloudUsage.custom_input_per_m)
                          : "",
                      );
                      setCustomOutRate(
                        cloudUsage?.custom_output_per_m != null
                          ? String(cloudUsage.custom_output_per_m)
                          : "",
                      );
                      setCustomRateCurrency(
                        cloudUsage?.custom_currency === "USD" ? "USD" : "CNY",
                      );
                    }
                    setRateEditorOpen((v) => !v);
                  }}
                >
                  {wt.engine.cloudUsageRateBtn}
                </button>
                <button
                  type="button"
                  className="wx-btn"
                  onClick={async () => {
                    const next = await ipc.resetCloudUsage().catch(() => null);
                    if (next) {
                      setCloudUsage(next);
                      showToast(wt.engine.cloudUsageResetToast);
                    }
                  }}
                >
                  {wt.engine.cloudUsageResetBtn}
                </button>
              </div>
            </div>

            <div className="wx-cloud-usage-grid">
              <div className="wx-cloud-stat-box">
                <div className="wx-cloud-stat-label">{wt.engine.cloudUsageTodayLabel}</div>
                <div className="wx-cloud-stat-value">
                  {(cloudUsage?.today.total_tokens ?? 0).toLocaleString()} Tokens
                </div>
                <div className="wx-cloud-stat-cost">
                  ≈ ¥{(cloudUsage?.today.cost_cny ?? 0).toFixed(4)}
                </div>
              </div>

              <div className="wx-cloud-stat-box">
                <div className="wx-cloud-stat-label">{wt.engine.cloudUsageTotalLabel}</div>
                <div className="wx-cloud-stat-value">
                  {(cloudUsage?.total.total_tokens ?? 0).toLocaleString()} Tokens
                </div>
                <div className="wx-cloud-stat-cost">
                  ≈ ¥{(cloudUsage?.total.cost_cny ?? 0).toFixed(4)}
                </div>
              </div>
            </div>

            {cloudUsage && cloudUsage.by_model.length > 0 && (
              <div className="wx-cloud-model-chips">
                {cloudUsage.by_model.slice(0, 4).map((m) => (
                  <span key={`${m.provider}-${m.model}`} className="wx-cloud-model-chip">
                    {m.model} · {m.total_tokens.toLocaleString()} tok · ¥{m.cost_cny.toFixed(4)}
                  </span>
                ))}
              </div>
            )}

            {rateEditorOpen && (
              <div className="wx-cloud-rate-editor">
                <div className="wx-split-grid">
                  <div>
                    <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                      {wt.engine.cloudUsageInRateLabel}
                    </div>
                    <input
                      type="number"
                      min="0"
                      step="0.01"
                      className="wx-input"
                      placeholder="如 2.0"
                      value={customInRate}
                      onChange={(e) => setCustomInRate(e.target.value)}
                    />
                  </div>
                  <div>
                    <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                      {wt.engine.cloudUsageOutRateLabel}
                    </div>
                    <input
                      type="number"
                      min="0"
                      step="0.01"
                      className="wx-input"
                      placeholder="如 8.0"
                      value={customOutRate}
                      onChange={(e) => setCustomOutRate(e.target.value)}
                    />
                  </div>
                </div>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                  <div className="wx-select-wrap">
                    <select
                      className="wx-select"
                      value={customRateCurrency}
                      onChange={(e) =>
                        setCustomRateCurrency(e.target.value === "USD" ? "USD" : "CNY")
                      }
                    >
                      <option value="CNY">CNY (¥ / 1M Tokens)</option>
                      <option value="USD">USD ($ / 1M Tokens)</option>
                    </select>
                    <SelectChevron />
                  </div>
                  <div className="wx-row-actions">
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={async () => {
                        const res = await ipc.setCloudUsageRates({
                          inputPerM: null,
                          outputPerM: null,
                          currency: "CNY",
                        });
                        setCloudUsage(res);
                        setCustomInRate("");
                        setCustomOutRate("");
                        setRateEditorOpen(false);
                        showToast(wt.engine.cloudUsageRateSaved);
                      }}
                    >
                      {wt.engine.cloudUsageRateDefaultBtn}
                    </button>
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={async () => {
                        const parsedIn = Number(customInRate);
                        const parsedOut = Number(customOutRate);
                        const res = await ipc.setCloudUsageRates({
                          inputPerM:
                            customInRate.trim() !== "" && Number.isFinite(parsedIn)
                              ? parsedIn
                              : null,
                          outputPerM:
                            customOutRate.trim() !== "" && Number.isFinite(parsedOut)
                              ? parsedOut
                              : null,
                          currency: customRateCurrency,
                        });
                        setCloudUsage(res);
                        setRateEditorOpen(false);
                        showToast(wt.engine.cloudUsageRateSaved);
                      }}
                    >
                      {wt.engine.cloudUsageRateSaveBtn}
                    </button>
                  </div>
                </div>
              </div>
            )}
          </div>
        </div>
      ) : activePanel === "pure_code" ? (
        <div
          className="wx-engine-nested-card"
          style={{ padding: "16px 20px", display: "flex", flexDirection: "column", gap: 12 }}
        >
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
              flexWrap: "wrap",
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 0 }}>
              <div className="wx-iconbox">
                <AppIcon name="shield" size={18} />
              </div>
              <span className="wx-row-title">{wt.engine.pureCodePanelTitle}</span>
            </div>
            <span
              className="worker-pill"
              style={{
                background: "#e7f8f4",
                color: "#106e5d",
                borderColor: "transparent",
                fontWeight: 600,
              }}
            >
              {wt.engine.pureCodeCardBadge}
            </span>
          </div>
          <div className="wx-row-desc" style={{ marginTop: 0, lineHeight: 1.6 }}>
            {wt.engine.pureCodePanelDesc}
          </div>
          <div style={{ display: "flex", flexWrap: "wrap", gap: 8 }}>
            {wt.engine.pureCodePanelTags.map((tag) => (
              <span key={tag} className="wx-summary-chip">
                {tag}
              </span>
            ))}
          </div>
          <div
            className="wx-row-desc"
            style={{
              marginTop: 2,
              paddingTop: 10,
              borderTop: "1px dashed var(--border)",
              fontSize: 12,
            }}
          >
            {wt.engine.pureCodePanelBoundaryNote}
          </div>
        </div>
      ) : (
        <div className="wx-engine-nested-card" ref={llmSectionRef}>
          <div className="wx-row">
            <div className="wx-row-left">
              <div className="wx-iconbox">
                <AppIcon name="engine" size={18} />
              </div>
              <div className="wx-row-text">
                <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap", minWidth: 0 }}>
                  <span className="wx-row-title">{wt.engine.llmTitle(cfg.llm_model)}</span>
                  <span
                    className={`wx-llm-signal ${
                      localLlmAction !== null || (!llmOnline && snapshot?.llm_server_running)
                        ? "yellow"
                        : llmOnline
                          ? "green"
                          : "red"
                    }`}
                    title={
                      localLlmAction !== null || (!llmOnline && snapshot?.llm_server_running)
                        ? wt.engine.llmSignalStarting
                        : llmOnline
                          ? wt.engine.llmSignalOnline
                          : wt.engine.llmSignalOffline
                    }
                    aria-label={
                      localLlmAction !== null || (!llmOnline && snapshot?.llm_server_running)
                        ? wt.engine.llmSignalStarting
                        : llmOnline
                          ? wt.engine.llmSignalOnline
                          : wt.engine.llmSignalOffline
                    }
                  />
                </div>
              </div>
            </div>
            <div className="wx-row-actions">
              <button
                type="button"
                className="wx-btn primary"
                disabled={localLlmAction === "starting"}
                onClick={() => void runLocalLlmAction("start")}
              >
                {wt.engine.startBtn}
              </button>
              <button
                type="button"
                className="wx-btn"
                disabled={localLlmAction === "stopping"}
                onClick={() => void runLocalLlmAction("stop")}
              >
                {wt.engine.stopBtn}
              </button>
              <button
                type="button"
                className="wx-btn"
                disabled={localLlmAction === "checking"}
                onClick={() => void runLocalLlmAction("check")}
              >
                {wt.engine.checkBtn}
              </button>
            </div>
          </div>

          <div className="wx-row">
            <div className="wx-row-text">
              <div className="wx-row-title">
                {wt.engine.wizardRowTitle(cfg.llm_model, cfg.llm_backend.toUpperCase())}
              </div>
            </div>
            <button
              type="button"
              className="wx-btn"
              onClick={() => setDeployPanelOpen((v) => !v)}
            >
              {deployPanelOpen ? wt.engine.wizardCollapseBtn : wt.engine.wizardBtn}
            </button>
          </div>

          {deployPanelOpen && (
            <div style={{ padding: "0 20px 18px" }}>
              <EngineDeployCard
                mode="local"
                onDone={() => setDeployPanelOpen(false)}
              />
            </div>
          )}

          <div className="wx-row">
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.engine.autoStartTitle}</div>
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
          </div>
        </SpringCollapse>
      </div>

      {/* Advanced Parameters & Paths (incl. Optional External ASR Server) */}
      <div className="wx-card wx-collapsible-card">
        <div
          className="wx-collapsible-head"
          onClick={() => setAdvancedOpen((v) => !v)}
        >
          <div className="wx-collapsible-head-left">
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.engine.advancedCardTitle}</div>
              <div className="wx-row-desc">{wt.engine.advancedCardDesc}</div>
            </div>
          </div>
          <BubbleExpandButton
            open={advancedOpen}
            onToggle={() => setAdvancedOpen((v) => !v)}
            expandLabel={wt.engine.expandBubbleLabel}
            collapseLabel={wt.engine.collapseBubbleLabel}
          />
        </div>

        <SpringCollapse open={advancedOpen}>
          <div
            className="wx-collapsible-content"
            style={{
              padding: "14px 20px 18px",
              display: "flex",
              flexDirection: "column",
              gap: 12,
            }}
          >
            <div className="wx-row-compact" style={{ justifyContent: "space-between", padding: 0 }}>
              <span className="wx-row-desc" style={{ marginTop: 0 }}>
                {wt.engine.reviewHotkeyLabel}
              </span>
              <KeyPill
                target="review"
                binding={cfg.review_hotkey}
                recordingTarget={recordingTarget}
                recordingPreview={recordingPreview}
                resolvedLang={resolvedLang}
                wt={wt}
                onStartRecord={setRecordingTarget}
                onClear={clearHotkey}
              />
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

            <div
              style={{
                marginTop: 4,
                paddingTop: 14,
                borderTop: "1px dashed var(--border)",
                display: "flex",
                flexDirection: "column",
                gap: 8,
              }}
            >
              <div>
                <div className="wx-row-title" style={{ fontSize: 13.5 }}>
                  {wt.hub.omniToggleTitle}
                </div>
                <div className="wx-row-desc" style={{ marginTop: 3 }}>
                  {wt.hub.omniDesc}
                </div>
              </div>
              <div className="wx-split-grid">
                <input
                  type="text"
                  className="wx-input"
                  aria-label="sglang-omni base URL"
                  placeholder="http://127.0.0.1:8000"
                  value={draftOmniUrl}
                  onChange={(e) => setDraftOmniUrl(e.target.value)}
                />
                <input
                  type="text"
                  className="wx-input"
                  aria-label="sglang-omni model"
                  placeholder="Qwen/Qwen3-ASR-1.7B"
                  value={draftOmniModel}
                  onChange={(e) => setDraftOmniModel(e.target.value)}
                />
              </div>
              <div className="wx-row-actions" style={{ alignItems: "center", flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="wx-btn"
                  disabled={omniTesting}
                  onClick={async () => {
                    const url = draftOmniUrl.trim();
                    const model = draftOmniModel.trim() || "Qwen/Qwen3-ASR-1.7B";
                    setOmniTesting(true);
                    setOmniStatusError(false);
                    setOmniStatusText(wt.hub.omniTesting);
                    try {
                      const msgText = await ipc.testOmniAsrConnection(url, model);
                      setOmniStatusError(false);
                      setOmniStatusText(msgText);
                    } catch (err) {
                      setOmniStatusError(true);
                      setOmniStatusText(String(err));
                    } finally {
                      setOmniTesting(false);
                    }
                  }}
                >
                  {omniTesting ? wt.hub.omniTestingBtn : wt.hub.omniTestBtn}
                </button>
                <button
                  type="button"
                  className="wx-btn primary"
                  onClick={() => {
                    const nextUrl = draftOmniUrl.trim();
                    const nextModel = draftOmniModel.trim() || "Qwen/Qwen3-ASR-1.7B";
                    void persistConfigPatch(
                      {
                        asr_omni_base_url: nextUrl,
                        asr_omni_model: nextModel,
                      },
                      wt.hub.omniSavedToast,
                    ).then(() => {
                      setOmniStatusError(false);
                      setOmniStatusText(
                        nextUrl ? wt.hub.omniSavedText(nextUrl) : wt.hub.omniClearedText,
                      );
                      void refreshEngines();
                    });
                  }}
                >
                  {wt.hub.omniSaveBtn}
                </button>
                {omniStatusText && (
                  <span
                    style={{
                      fontSize: 12,
                      color: omniStatusError ? "#b91c1c" : "#106e5d",
                    }}
                  >
                    {omniStatusText}
                  </span>
                )}
              </div>
            </div>
          </div>
        </SpringCollapse>
      </div>
    </>
  );
}
