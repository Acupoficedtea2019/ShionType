import { useCallback, useEffect, useRef, useState } from "react";
import { ipc, listenEvent } from "../services/ipc";
import { getMessages, resolveUiLanguage } from "../i18n";
import { AppIcon, SHION_AVATAR, SHION_POSES } from "../components/AppIcon";
import { ShionSprite } from "../components/ShionSprite";
import { Checkbox, MASKED_KEY_SENTINEL } from "../components/WorkbenchControls";
import pkg from "../../package.json";
import type {
  AppConfig,
  CloudApiConfig,
  CloudApiFormat,
  DetectedCloudEndpoint,
  DownloadMirror,
  EngineSource,
  LlmBackend,
  LlmHealthStatus,
  LlmTier,
  ResolvedLanguage,
  SetupProgressEvent,
  SystemHardwareInfo,
  UiLanguage,
} from "../types";

const DEFAULT_CLOUD_API: CloudApiConfig = {
  provider_name: "DeepSeek",
  api_format: "auto",
  base_url: "https://api.deepseek.com",
  model: "deepseek-chat",
  api_key: "",
  fallback_to_local: true,
};

const WIZARD_CLOUD_PRESETS: Array<{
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
    label: "Anthropic",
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
];

interface SetupWizardProps {
  config: AppConfig | null;
  systemLang: ResolvedLanguage;
  initialMode?: EngineSource;
  canReturnToMain: boolean;
  cloudKeyEncrypted?: boolean;
  cloudKeyMasked?: string;
  onCompleted: () => void;
  onCancelReturn?: () => void;
}

export function SetupWizard({
  config,
  systemLang,
  initialMode,
  canReturnToMain,
  cloudKeyEncrypted,
  cloudKeyMasked,
  onCompleted,
  onCancelReturn,
}: SetupWizardProps) {
  const [uiLangPref, setUiLangPref] = useState<UiLanguage>(config?.ui_language ?? "auto");
  const resolvedLang = resolveUiLanguage(uiLangPref, systemLang);
  const messages = getMessages(resolvedLang);
  const t = messages.setup;
  const wtEngine = messages.workbench.engine;
  const langOptions = messages.languageOptions;

  const [engineSource, setEngineSource] = useState<EngineSource>(
    () => initialMode ?? (config?.setup_completed ? config.engine_source ?? "local" : "cloud"),
  );
  const [cloudApi, setCloudApi] = useState<CloudApiConfig>(() =>
    config?.cloud_api
      ? {
          ...DEFAULT_CLOUD_API,
          ...config.cloud_api,
          api_key:
            config.cloud_api.api_key === MASKED_KEY_SENTINEL ? "" : config.cloud_api.api_key,
        }
      : DEFAULT_CLOUD_API,
  );
  const effectiveSetupCloudKey =
    cloudApi.api_key.trim() || (cloudKeyEncrypted ? MASKED_KEY_SENTINEL : "");
  const [showCloudKey, setShowCloudKey] = useState<boolean>(false);
  const [detectedCloud, setDetectedCloud] = useState<DetectedCloudEndpoint | null>(null);
  const [cloudTesting, setCloudTesting] = useState<boolean>(false);
  const [cloudTestResult, setCloudTestResult] = useState<LlmHealthStatus | null>(null);

  const mirrorTouchedRef = useRef<boolean>(false);
  const [hw, setHw] = useState<SystemHardwareInfo | null>(null);
  const [tier, setTier] = useState<LlmTier>(config?.llm_tier ?? "4b");
  const [backend, setBackend] = useState<LlmBackend>(config?.llm_backend ?? "cuda");
  const [mirror, setMirror] = useState<DownloadMirror>(() => {
    if (config?.setup_completed) return config.download_mirror;
    return resolvedLang === "en" ? "github_official" : config?.download_mirror ?? "cn_mirror";
  });
  const [customMirrorBase, setCustomMirrorBase] = useState<string>(config?.custom_mirror_base ?? "");
  const [modelsDir, setModelsDir] = useState<string>(config?.models_root_dir ?? "");
  const [installVirtualAudio, setInstallVirtualAudio] = useState<boolean>(true);
  const [installingVirtualAudio, setInstallingVirtualAudio] = useState<boolean>(false);
  const [virtualAudioNotice, setVirtualAudioNotice] = useState<string>("");

  const [installing, setInstalling] = useState<boolean>(false);
  const [progress, setProgress] = useState<SetupProgressEvent | null>(null);
  const [startError, setStartError] = useState<string>("");

  useEffect(() => {
    if (config?.ui_language) {
      setUiLangPref(config.ui_language);
    }
  }, [config?.ui_language]);

  const handleLanguageChange = (nextPref: UiLanguage) => {
    setUiLangPref(nextPref);
    const nextResolved = resolveUiLanguage(nextPref, systemLang);
    if (!config?.setup_completed && !mirrorTouchedRef.current) {
      setMirror(nextResolved === "en" ? "github_official" : "cn_mirror");
    }
    if (config) {
      void ipc.updateConfig({ ...config, ui_language: nextPref }).catch(() => {});
    }
  };

  const probeHardware = useCallback(async () => {
    try {
      const info = await ipc.detectSystemHardware();
      setHw(info);
      if (info.system_audio) {
        setInstallVirtualAudio(!info.system_audio.ready && info.os === "macos");
      }
      if (!config?.setup_completed) {
        setTier(info.recommended_tier);
        setBackend(info.recommended_backend);
      }
      if (!config?.models_root_dir) {
        setModelsDir(info.default_models_dir);
      }
    } catch {
      // Fallback safely if probe fails.
    }
  }, [config]);

  useEffect(() => {
    void probeHardware();
    const unlisten = listenEvent("setup-progress", (payload) => {
      setProgress(payload);
      if (payload.finished) {
        setInstalling(false);
      }
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [probeHardware]);

  useEffect(() => {
    if (initialMode) {
      setEngineSource(initialMode);
    }
  }, [initialMode]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void ipc
        .detectCloudApiConfig({
          apiKey: effectiveSetupCloudKey,
          baseUrl: cloudApi.base_url,
          apiFormat: cloudApi.api_format,
          model: cloudApi.model,
        })
        .then((res) => setDetectedCloud(res))
        .catch(() => {});
    }, 120);
    return () => window.clearTimeout(timer);
  }, [effectiveSetupCloudKey, cloudApi.base_url, cloudApi.api_format, cloudApi.model]);

  const isMac = hw?.os === "macos" || navigator.userAgent.includes("Mac");
  const isWinArm64 = hw?.os === "windows" && hw?.arch === "aarch64";
  const isSnapdragonNpu = Boolean(hw?.has_snapdragon_npu);
  const isQnnSelected = backend === "qnn_npu";
  const selectedTierOpt = t.tiers.find((item) => item.tier === tier) ?? t.tiers[1];
  const modelSizeMb = isQnnSelected ? t.qnnModelCard.sizeMb : selectedTierOpt.sizeMb;
  const backendSizeMb =
    backend === "cuda"
      ? 734
      : backend === "metal"
        ? 36
        : backend === "qnn_npu"
          ? 71
          : backend === "opencl"
            ? 14
            : backend === "vulkan"
              ? isWinArm64
                ? 25
                : 37
              : isWinArm64
                ? 13
                : 25;
  const totalDownloadGb =
    engineSource === "cloud"
      ? (455 / 1024).toFixed(2)
      : ((modelSizeMb + backendSizeMb + 455) / 1024).toFixed(2);

  const handleStartInstall = async (
    overrideModelsDir?: string,
    overrideMirror?: DownloadMirror,
    overrideEngine?: EngineSource,
  ) => {
    setStartError("");
    const activeEngine = overrideEngine ?? engineSource;
    const targetDir = (overrideModelsDir ?? modelsDir).trim();
    const targetMirror = overrideMirror ?? mirror;
    if (!targetDir) {
      setStartError(t.errEmptyDir);
      return;
    }

    let normalizedCloud: CloudApiConfig | undefined;
    if (activeEngine === "cloud") {
      if (!effectiveSetupCloudKey) {
        setStartError(t.cloudNeedKeyErr);
        return;
      }
      const det =
        detectedCloud ??
        (await ipc
          .detectCloudApiConfig({
            apiKey: effectiveSetupCloudKey,
            baseUrl: cloudApi.base_url,
            apiFormat: cloudApi.api_format,
            model: cloudApi.model,
          })
          .catch(() => null));
      normalizedCloud = det
        ? {
            ...cloudApi,
            api_key: effectiveSetupCloudKey,
            provider_name: det.provider_name,
            base_url: det.base_url,
            model: det.model,
          }
        : { ...cloudApi, api_key: effectiveSetupCloudKey };
    }

    if (config && config.ui_language !== uiLangPref) {
      await ipc.updateConfig({ ...config, ui_language: uiLangPref }).catch(() => {});
    }

    setInstalling(true);
    setProgress({
      overall_percent: 2,
      current_step_id: "env",
      steps: t.initialSteps,
      finished: false,
      failed: false,
      error_message: null,
    });

    try {
      await ipc.startSetupInstall({
        models_dir: targetDir,
        tier,
        backend,
        mirror: targetMirror,
        custom_mirror_base: customMirrorBase.trim(),
        engine_source: activeEngine,
        cloud_api: normalizedCloud,
        install_virtual_audio: Boolean(isMac && !hw?.system_audio?.ready && installVirtualAudio),
      });
    } catch (err) {
      setInstalling(false);
      setProgress(null);
      setStartError(String(err));
    }
  };

  const inProgressView = progress !== null;
  const allSuccess = Boolean(progress?.finished && !progress.failed);

  return (
    <div className="wx-wizard-shell">
      <div className="wx-wizard-header" data-tauri-drag-region>
        <div className="wx-brand" style={{ padding: 0 }} data-tauri-drag-region>
          <img
            src={SHION_AVATAR}
            alt="Shion"
            className="wx-brand-avatar"
            style={{ width: 28, height: 28, borderRadius: 8 }}
            data-tauri-drag-region
          />
          <span className="wx-brand-name" data-tauri-drag-region>
            {t.headerTitle}
          </span>
        </div>

        <div className="wx-row-actions">
          <div className="wx-select-wrap">
            <select
              className="wx-select-inline"
              style={{ height: 28, fontSize: 12.5, padding: "0 24px 0 8px" }}
              aria-label="Language"
              disabled={installing}
              value={uiLangPref}
              onChange={(e) => handleLanguageChange(e.target.value as UiLanguage)}
            >
              <option value="auto">{langOptions.auto}</option>
              <option value="zh">{langOptions.zh}</option>
              <option value="en">{langOptions.en}</option>
            </select>
            <span className="wx-select-chevron" aria-hidden="true">
              <AppIcon name="chevron" size={13} />
            </span>
          </div>
          {canReturnToMain && !installing && (
            <button type="button" className="wx-btn" onClick={onCancelReturn}>
              {t.returnMain}
            </button>
          )}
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
            aria-label={t.minimize}
            onClick={() => void ipc.minimizeMainWindow()}
          >
            <AppIcon name="minimize" size={13} />
          </button>
          <button
            type="button"
            className="wx-win-btn close"
            aria-label={t.hideToTray}
            onClick={() => void ipc.hideMainWindow()}
          >
            <AppIcon name="close" size={13} />
          </button>
        </div>
      </div>

      <div className="wx-wizard-scroll">
        <div className="wx-wizard-inner">
          {!inProgressView ? (
            <>
              <div className="shion-hero" style={{ minHeight: 136 }}>
                <div className="shion-hero-bg" aria-hidden="true" />
                <div className="shion-hero-content">
                  <h1 className="shion-hero-title">{t.pageSelectTitle}</h1>
                  <p className="shion-hero-desc">
                    {isMac
                      ? t.hwDescMac
                      : isSnapdragonNpu
                        ? t.hwDescSnapdragonNpu
                        : hw?.has_nvidia
                          ? t.hwDescNvidia
                          : t.hwDescFallback}
                  </p>
                </div>
                <AppIcon name="spark" size={18} className="shion-hero-spark" />
                <ShionSprite
                  pose={engineSource === "cloud" ? "vibeCode" : "think"}
                  size={136}
                  mirror={engineSource !== "cloud"}
                  className="shion-hero-art"
                />
              </div>

              {/* Dual Engine Mode Cards: Cloud (Recommended Default) vs Local Offline */}
              <div className="wx-engine-pair-grid">
                <button
                  type="button"
                  className={`wx-engine-mode-card ${engineSource === "cloud" ? "selected" : ""}`}
                  onClick={() => {
                    setEngineSource("cloud");
                    setStartError("");
                  }}
                >
                  <div className="wx-engine-mode-body">
                    <div className="wx-engine-mode-head">
                      <AppIcon name="spark" size={18} />
                      <span className="wx-engine-mode-title">{t.modeSelectCloudTitle}</span>
                      <span className="wx-tier-badge">{t.modeSelectCloudBadge}</span>
                    </div>
                    <div className="wx-engine-mode-desc">{t.modeSelectCloudDesc}</div>
                  </div>
                  <img src={SHION_POSES.vibeCode} alt="Shion Cloud" className="wx-engine-mode-art" />
                </button>

                <button
                  type="button"
                  className={`wx-engine-mode-card ${engineSource === "local" ? "selected" : ""}`}
                  onClick={() => {
                    setEngineSource("local");
                    setStartError("");
                  }}
                >
                  <div className="wx-engine-mode-body">
                    <div className="wx-engine-mode-head">
                      <AppIcon name="engine" size={18} />
                      <span className="wx-engine-mode-title">{t.modeSelectLocalTitle}</span>
                      <span className="wx-tier-badge" style={{ background: "#f1f5f9", color: "var(--muted)" }}>
                        {t.modeSelectLocalBadge}
                      </span>
                    </div>
                    <div className="wx-engine-mode-desc">{t.modeSelectLocalDesc}</div>
                  </div>
                  <img src={SHION_POSES.think} alt="Shion Local" className="wx-engine-mode-art" />
                </button>
              </div>

              {hw && !hw.is_supported_arch && (
                <div
                  className="wx-card-pad"
                  style={{ borderColor: "#fecaca", background: "#fef2f2", color: "#b91c1c" }}
                >
                  {t.unsupportedArch(hw.os, hw.arch)}
                </div>
              )}

              {isMac && (
                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{t.macPermTitle}</div>
                      <div className="wx-row-desc">{t.macPermDesc}</div>
                    </div>
                    <div className="wx-row-actions">
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => void ipc.openMacosPrivacySettings("accessibility")}
                      >
                        {t.macAccessibility}
                      </button>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => void ipc.openMacosPrivacySettings("input")}
                      >
                        {t.macInputMonitoring}
                      </button>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => void ipc.openMacosPrivacySettings("mic")}
                      >
                        {t.macMic}
                      </button>
                    </div>
                  </div>
                </div>
              )}

              {hw && (
                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">
                        {t.hwDetected(
                          (isSnapdragonNpu ? hw.cpu_name : undefined) ||
                            hw.gpu_names[0] ||
                            t.hwIntegratedGpu,
                          hw.total_ram_gb,
                        )}
                      </div>
                      <div className="wx-row-desc">
                        {isMac
                          ? t.hwDescMac
                          : isSnapdragonNpu
                            ? t.hwDescSnapdragonNpu
                            : isWinArm64
                              ? t.hwDescWinArm64
                              : hw.has_nvidia
                                ? t.hwDescNvidia
                                : t.hwDescFallback}
                      </div>
                    </div>
                    {hw.existing_models_dir && (
                      <button
                        type="button"
                        className="wx-btn primary"
                        onClick={() => {
                          mirrorTouchedRef.current = true;
                          setEngineSource("local");
                          setModelsDir(hw.existing_models_dir!);
                          setMirror("local_offline");
                          void handleStartInstall(hw.existing_models_dir!, "local_offline", "local");
                        }}
                      >
                        {t.reuseExistingBtn}
                      </button>
                    )}
                  </div>
                  {hw.system_audio && (
                    <div className="wx-row" style={{ borderTop: "1px solid var(--border)" }}>
                      <div className="wx-row-left">
                        {isMac && !hw.system_audio.ready && (
                          <Checkbox
                            checked={installVirtualAudio}
                            ariaLabel={t.virtualAudioCheckbox}
                            onToggle={() => setInstallVirtualAudio((v) => !v)}
                          />
                        )}
                        <div className="wx-row-text">
                          <div
                            className="wx-row-title"
                            style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}
                          >
                            <span>{t.virtualAudioTitle}</span>
                            <span
                              className="wx-tier-badge"
                              style={
                                hw.system_audio.ready
                                  ? { background: "#dcfce7", color: "#15803d" }
                                  : { background: "#fef3c7", color: "#b45309" }
                              }
                            >
                              {hw.system_audio.ready ? t.virtualAudioReady : t.virtualAudioPending}
                            </span>
                          </div>
                          <div className="wx-row-desc">
                            {virtualAudioNotice || hw.system_audio.guidance}
                          </div>
                        </div>
                      </div>
                      {isMac && (
                        <div className="wx-row-actions">
                          {!hw.system_audio.ready && (
                            <button
                              type="button"
                              className="wx-btn"
                              disabled={installingVirtualAudio}
                              onClick={async () => {
                                setInstallingVirtualAudio(true);
                                setVirtualAudioNotice("");
                                try {
                                  const st = await ipc.installVirtualAudioDriver();
                                  setHw((prev) => (prev ? { ...prev, system_audio: st } : prev));
                                  setVirtualAudioNotice(st.guidance);
                                } catch (err) {
                                  setVirtualAudioNotice(String(err));
                                } finally {
                                  setInstallingVirtualAudio(false);
                                }
                              }}
                            >
                              {installingVirtualAudio ? "..." : t.virtualAudioInstallNow}
                            </button>
                          )}
                          <button
                            type="button"
                            className="wx-btn"
                            onClick={() => void probeHardware()}
                          >
                            {t.virtualAudioRecheck}
                          </button>
                        </div>
                      )}
                    </div>
                  )}
                </div>
              )}

              {engineSource === "cloud" ? (
                <div className="wx-card">
                  <div className="wx-row">
                    <div className="wx-row-left">
                      <div className="wx-iconbox">
                        <AppIcon name="help" size={18} />
                      </div>
                      <div className="wx-row-text">
                        <div className="wx-row-title">{t.cloudGuideTitle}</div>
                        {t.cloudGuideDesc && <div className="wx-row-desc">{t.cloudGuideDesc}</div>}
                      </div>
                    </div>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() =>
                        void ipc.openExternalUrl("https://platform.deepseek.com/api_keys")
                      }
                    >
                      {t.cloudOpenDeepSeekBtn}
                    </button>
                  </div>

                  <div className="wx-card-pad" style={{ borderTop: "1px solid var(--border)" }}>
                    <div style={{ display: "flex", flexDirection: "column", gap: 11 }}>
                      <div>
                        <div className="wx-row-desc" style={{ marginBottom: 6 }}>
                          {t.cloudPresetLabel}
                        </div>
                        <div className="wx-preset-chips">
                          {WIZARD_CLOUD_PRESETS.map((preset) => {
                            const active =
                              cloudApi.base_url
                                .toLowerCase()
                                .includes(
                                  preset.baseUrl.replace(/^https?:\/\//, "").split("/")[0],
                                ) && cloudApi.model === preset.model;
                            return (
                              <button
                                key={preset.id}
                                type="button"
                                className={`wx-preset-chip ${active ? "selected" : ""}`}
                                onClick={() =>
                                  setCloudApi((prev) => ({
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
                        <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                          {t.cloudApiKeyLabel} ·{" "}
                          <span style={{ color: "#0f766e", fontWeight: 500 }}>
                            {cloudKeyEncrypted
                              ? wtEngine.apiKeyEncryptedBadge(cloudKeyMasked || "••••")
                              : "OS-Encrypted Storage (DPAPI / Keychain)"}
                          </span>
                        </div>
                        <div style={{ display: "flex", gap: 8 }}>
                          <input
                            type={showCloudKey ? "text" : "password"}
                            className="wx-input"
                            placeholder={
                              cloudKeyEncrypted
                                ? wtEngine.apiKeyEncryptedPlaceholder
                                : t.cloudApiKeyPlaceholder
                            }
                            value={cloudApi.api_key}
                            onChange={(e) =>
                              setCloudApi((prev) => ({ ...prev, api_key: e.target.value }))
                            }
                          />
                          <button
                            type="button"
                            className="wx-btn"
                            onClick={() => setShowCloudKey((v) => !v)}
                          >
                            {showCloudKey ? wtEngine.hideKeyBtn : wtEngine.showKeyBtn}
                          </button>
                        </div>
                      </div>

                      <div className="wx-split-grid">
                        <div>
                          <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                            {t.cloudBaseUrlLabel}
                          </div>
                          <input
                            className="wx-input"
                            placeholder={t.cloudBaseUrlPlaceholder}
                            value={cloudApi.base_url}
                            onChange={(e) =>
                              setCloudApi((prev) => ({ ...prev, base_url: e.target.value }))
                            }
                          />
                        </div>
                        <div>
                          <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                            {t.cloudModelLabel}
                          </div>
                          <input
                            className="wx-input"
                            placeholder={t.cloudModelPlaceholder}
                            value={cloudApi.model}
                            onChange={(e) =>
                              setCloudApi((prev) => ({ ...prev, model: e.target.value }))
                            }
                          />
                        </div>
                      </div>

                      <div className="wx-row-compact" style={{ justifyContent: "space-between", padding: 0 }}>
                        <span className="wx-row-desc" style={{ marginTop: 0 }}>
                          {t.cloudFormatLabel}
                        </span>
                        <div className="wx-select-wrap">
                          <select
                            className="wx-select"
                            value={cloudApi.api_format}
                            onChange={(e) =>
                              setCloudApi((prev) => ({
                                ...prev,
                                api_format: e.target.value as CloudApiFormat,
                              }))
                            }
                          >
                            <option value="auto">{t.cloudFormatAuto}</option>
                            <option value="openai">{t.cloudFormatOpenai}</option>
                            <option value="anthropic">{t.cloudFormatAnthropic}</option>
                          </select>
                          <span className="wx-select-chevron" aria-hidden="true">
                            <AppIcon name="chevron" size={13} />
                          </span>
                        </div>
                      </div>

                      {detectedCloud && (
                        <div className="wx-detect-banner">
                          <span>
                            {t.cloudDetectResult(
                              detectedCloud.provider_name,
                              detectedCloud.resolved_format === "anthropic" ? "Anthropic" : "OpenAI",
                              detectedCloud.endpoint_preview,
                              detectedCloud.model,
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
                              const res = await ipc.testCloudApiConnection({
                                ...cloudApi,
                                api_key: effectiveSetupCloudKey,
                              });
                              setCloudTestResult(res);
                            } catch (err) {
                              setCloudTestResult({
                                reachable: false,
                                status_code: null,
                                message: String(err),
                                base_url: cloudApi.base_url,
                                model: cloudApi.model,
                              });
                            } finally {
                              setCloudTesting(false);
                            }
                          }}
                        >
                          {cloudTesting ? "..." : t.cloudTestBtn}
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              ) : isQnnSelected ? (
                <div className="wx-card" style={{ borderColor: "#0b74ff" }}>
                  <div className="wx-tier-top" style={{ marginBottom: 6 }}>
                    <span className="wx-tier-level">{t.qnnModelCard.level}</span>
                    {isSnapdragonNpu && (
                      <span className="wx-tier-badge">{t.recommendedBadge}</span>
                    )}
                  </div>
                  <div className="wx-tier-model">
                    {t.qnnModelCard.modelName} · {t.qnnModelCard.quant}
                  </div>
                  <div className="wx-tier-size">
                    {t.modelSizePrefix}
                    {t.qnnModelCard.sizeLabel}
                  </div>
                  <div className="wx-tier-desc" style={{ marginTop: 4 }}>
                    {t.qnnModelCard.summary}
                  </div>
                  <div className="wx-row-desc" style={{ marginTop: 8 }}>
                    {t.qnnSmartScreenHint}
                  </div>
                </div>
              ) : (
                <div className="wx-tier-grid">
                  {t.tiers.map((opt) => {
                    const selected = tier === opt.tier;
                    const isRec = hw?.recommended_tier === opt.tier;
                    return (
                      <button
                        key={opt.tier}
                        type="button"
                        className={`wx-tier-card ${selected ? "selected" : ""}`}
                        onClick={() => setTier(opt.tier)}
                      >
                        <div className="wx-tier-top">
                          <span className="wx-tier-level">{opt.level}</span>
                          {isRec && <span className="wx-tier-badge">{t.recommendedBadge}</span>}
                        </div>
                        <div className="wx-tier-model">
                          {opt.modelName} · {opt.quant}
                        </div>
                        <div className="wx-tier-size">
                          {t.modelSizePrefix}
                          {opt.sizeLabel}
                        </div>
                        <div className="wx-tier-desc">{opt.summary}</div>
                      </button>
                    );
                  })}
                </div>
              )}

              <div className="wx-card">
                <div className="wx-row">
                  <div className="wx-row-left">
                    <div className="wx-iconbox">
                      <AppIcon name="voice" size={18} />
                    </div>
                    <div className="wx-row-text">
                      <div className="wx-row-title">{t.asrMandatoryTitle}</div>
                      {t.asrMandatoryDesc && <div className="wx-row-desc">{t.asrMandatoryDesc}</div>}
                    </div>
                  </div>
                </div>

                {engineSource === "local" && (
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{t.backendTitle}</div>
                      <div className="wx-row-desc">
                        {isMac
                          ? t.backendDescMac
                          : isSnapdragonNpu
                            ? t.backendDescSnapdragonNpu
                            : isWinArm64
                              ? t.backendDescWinArm64
                              : t.backendDescWin}
                      </div>
                    </div>
                    <div className="wx-select-wrap">
                      <select
                        className="wx-select"
                        value={backend}
                        onChange={(e) => setBackend(e.target.value as LlmBackend)}
                      >
                        {isMac ? (
                          <>
                            <option value="metal">{t.backendOptions.metal}</option>
                            <option value="cpu">{t.backendOptions.cpuMac}</option>
                          </>
                        ) : isWinArm64 ? (
                          <>
                            <option value="qnn_npu">{t.backendOptions.qnnNpu}</option>
                            <option value="cpu">{t.backendOptions.cpuArm64}</option>
                            <option value="opencl">{t.backendOptions.openclAdreno}</option>
                            <option value="vulkan">{t.backendOptions.vulkanArm64}</option>
                          </>
                        ) : (
                          <>
                            <option value="cuda">{t.backendOptions.cuda}</option>
                            <option value="vulkan">{t.backendOptions.vulkan}</option>
                            <option value="cpu">{t.backendOptions.cpuWin}</option>
                          </>
                        )}
                      </select>
                      <span className="wx-select-chevron" aria-hidden="true">
                        <AppIcon name="chevron" size={13} />
                      </span>
                    </div>
                  </div>
                )}

                <div className="wx-row">
                  <div className="wx-row-text">
                    <div className="wx-row-title">{t.mirrorTitle}</div>
                    <div className="wx-row-desc">{t.mirrorDesc}</div>
                  </div>
                  <div className="wx-select-wrap">
                    <select
                      className="wx-select"
                      value={mirror}
                      onChange={(e) => {
                        mirrorTouchedRef.current = true;
                        setMirror(e.target.value as DownloadMirror);
                      }}
                    >
                      <option value="cn_mirror">{t.mirrorOptions.cn_mirror}</option>
                      <option value="github_official">{t.mirrorOptions.github_official}</option>
                      <option value="custom">{t.mirrorOptions.custom}</option>
                      <option value="local_offline">{t.mirrorOptions.local_offline}</option>
                    </select>
                    <span className="wx-select-chevron" aria-hidden="true">
                      <AppIcon name="chevron" size={13} />
                    </span>
                  </div>
                </div>

                {mirror === "custom" && (
                  <div className="wx-row">
                    <div className="wx-row-text">
                      <div className="wx-row-title">{t.customMirrorTitle}</div>
                      <input
                        className="wx-input"
                        style={{ marginTop: 8 }}
                        placeholder={t.customMirrorPlaceholder}
                        value={customMirrorBase}
                        onChange={(e) => setCustomMirrorBase(e.target.value)}
                      />
                    </div>
                  </div>
                )}

                <div className="wx-row">
                  <div className="wx-row-text">
                    <div className="wx-row-title">{t.modelsDirTitle}</div>
                    <input
                      className="wx-input"
                      style={{ marginTop: 8 }}
                      value={modelsDir}
                      onChange={(e) => setModelsDir(e.target.value)}
                    />
                    {hw && hw.drives.length > 0 && (
                      <div className="wx-drive-list">
                        {hw.drives.map((d) => {
                          const candidate = isMac
                            ? d.root === "/"
                              ? hw.default_models_dir
                              : `${d.root}/ShionType/models`
                            : `${d.root.endsWith("\\") ? d.root : `${d.root}\\`}ShionType\\models`;
                          const active = isMac
                            ? modelsDir === candidate || (d.root !== "/" && modelsDir.startsWith(d.root))
                            : modelsDir.toLowerCase().startsWith(d.root.toLowerCase());
                          return (
                            <button
                              key={d.name}
                              type="button"
                              className={`wx-drive-chip ${active ? "selected" : ""}`}
                              onClick={() => setModelsDir(candidate)}
                            >
                              {t.driveFree(d.name, d.free_gb)}
                            </button>
                          );
                        })}
                      </div>
                    )}
                  </div>
                </div>
              </div>

              {startError && (
                <div
                  className="wx-card-pad"
                  style={{ borderColor: "#fecaca", background: "#fef2f2", color: "#b91c1c" }}
                >
                  {startError}
                </div>
              )}

              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 12,
                }}
              >
                <span className="wx-row-desc" style={{ marginTop: 0 }}>
                  {mirror === "local_offline"
                    ? t.offlineModeHint
                    : t.downloadSizeHint(totalDownloadGb)}
                </span>
                <button
                  type="button"
                  className="wx-btn primary"
                  style={{ padding: "9px 22px", fontSize: 14 }}
                  disabled={hw ? !hw.is_supported_arch : false}
                  onClick={() => void handleStartInstall()}
                >
                  {engineSource === "cloud" ? t.cloudStartBtn : t.startBtn}
                </button>
              </div>
            </>
          ) : (
            <>
              <div className="shion-hero" style={{ minHeight: 110, marginBottom: 12 }}>
                <div className="shion-hero-bg" aria-hidden="true" />
                <div className="shion-hero-content">
                  <h1 className="wx-page-title" style={{ marginBottom: 4 }}>
                    {allSuccess
                      ? t.progressTitleDone
                      : progress?.failed
                        ? t.progressTitleFailed
                        : t.progressTitleRunning}
                  </h1>
                  <p className="shion-hero-desc">
                    {t.targetDirLabel(modelsDir)}
                  </p>
                </div>
                <ShionSprite
                  pose={allSuccess ? "success" : "writeB"}
                  size={112}
                  mirror
                  className="shion-hero-art"
                />
              </div>

              <div className="wx-card-pad">
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    fontSize: 13.5,
                    fontWeight: 500,
                  }}
                >
                  <span>{t.overallProgress(progress.overall_percent.toFixed(1))}</span>
                  <span style={{ color: "var(--muted)", fontSize: 12.5 }}>
                    {t.targetDirLabel(modelsDir)}
                  </span>
                </div>
                <div className="wx-progress-track">
                  <div
                    className="wx-progress-fill"
                    style={{ width: `${Math.min(100, progress.overall_percent)}%` }}
                  />
                </div>
              </div>

              <div className="wx-card">
                {progress.steps.map((step, index) => (
                  <div key={step.id} className="wx-step-row">
                    <span className={`wx-step-icon ${step.status}`}>
                      {step.status === "done" ? "✓" : step.status === "error" ? "!" : index + 1}
                    </span>
                    <div style={{ flex: 1, minWidth: 0 }}>
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          gap: 10,
                        }}
                      >
                        <span className="wx-row-title">{step.title}</span>
                        <span style={{ fontSize: 12.5, color: "var(--muted)" }}>
                          {step.speed_mb_s > 0 ? `${step.speed_mb_s.toFixed(1)} MB/s · ` : ""}
                          {step.percent.toFixed(0)}%
                        </span>
                      </div>
                      <div className="wx-row-desc" style={{ marginBottom: 6 }}>
                        {step.detail}
                      </div>
                      <div className="wx-progress-track" style={{ height: 5 }}>
                        <div
                          className="wx-progress-fill"
                          style={{
                            width: `${Math.min(100, step.percent)}%`,
                            background: step.status === "error" ? "var(--danger)" : undefined,
                          }}
                        />
                      </div>
                    </div>
                  </div>
                ))}
              </div>

              {progress.failed && progress.error_message && (
                <div
                  className="wx-card-pad"
                  style={{ borderColor: "#fecaca", background: "#fef2f2", color: "#b91c1c" }}
                >
                  {progress.error_message}
                </div>
              )}

              <div style={{ display: "flex", justifyContent: "flex-end", gap: 10 }}>
                {installing && (
                  <button
                    type="button"
                    className="wx-btn danger"
                    onClick={() => void ipc.cancelSetupInstall()}
                  >
                    {t.cancelBtn}
                  </button>
                )}

                {progress.failed && (
                  <>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() => setProgress(null)}
                    >
                      {t.backToConfigBtn}
                    </button>
                    <button
                      type="button"
                      className="wx-btn primary"
                      onClick={() => void handleStartInstall()}
                    >
                      {t.retryBtn}
                    </button>
                  </>
                )}

                {allSuccess && (
                  <button
                    type="button"
                    className="wx-btn primary"
                    style={{ padding: "9px 24px", fontSize: 14 }}
                    onClick={onCompleted}
                  >
                    {t.enterAppBtn}
                  </button>
                )}
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
