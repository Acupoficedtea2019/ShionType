import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getMessages, resolveUiLanguage } from "../i18n";
import pkg from "../../package.json";
import type {
  AppConfig,
  DownloadMirror,
  LlmBackend,
  LlmTier,
  ResolvedLanguage,
  SetupProgressEvent,
  SystemHardwareInfo,
  UiLanguage,
} from "../types";

interface SetupWizardProps {
  config: AppConfig | null;
  systemLang: ResolvedLanguage;
  canReturnToMain: boolean;
  onCompleted: () => void;
  onCancelReturn?: () => void;
}

export function SetupWizard({
  config,
  systemLang,
  canReturnToMain,
  onCompleted,
  onCancelReturn,
}: SetupWizardProps) {
  const [uiLangPref, setUiLangPref] = useState<UiLanguage>(config?.ui_language ?? "auto");
  const resolvedLang = resolveUiLanguage(uiLangPref, systemLang);
  const messages = getMessages(resolvedLang);
  const t = messages.setup;
  const langOptions = messages.languageOptions;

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
      void invoke("update_config", {
        config: { ...config, ui_language: nextPref },
      }).catch(() => {});
    }
  };

  const probeHardware = useCallback(async () => {
    try {
      const info = await invoke<SystemHardwareInfo>("detect_system_hardware");
      setHw(info);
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
    const unlisten = listen<SetupProgressEvent>("setup-progress", (ev) => {
      setProgress(ev.payload);
      if (ev.payload.finished) {
        setInstalling(false);
      }
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [probeHardware]);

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
  const totalDownloadGb = ((modelSizeMb + backendSizeMb + 455) / 1024).toFixed(2);

  const handleStartInstall = async (overrideModelsDir?: string, overrideMirror?: DownloadMirror) => {
    setStartError("");
    const targetDir = (overrideModelsDir ?? modelsDir).trim();
    const targetMirror = overrideMirror ?? mirror;
    if (!targetDir) {
      setStartError(t.errEmptyDir);
      return;
    }

    if (config && config.ui_language !== uiLangPref) {
      await invoke("update_config", {
        config: { ...config, ui_language: uiLangPref },
      }).catch(() => {});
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
      await invoke("start_setup_install", {
        request: {
          models_dir: targetDir,
          tier,
          backend,
          mirror: targetMirror,
          custom_mirror_base: customMirrorBase.trim(),
        },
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
          <div className="wx-brand-icon" data-tauri-drag-region>
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#ffffff" strokeWidth="2.3">
              <rect x="9" y="3" width="6" height="10" rx="3" fill="#ffffff" />
              <path d="M5 10.5a7 7 0 0 0 14 0" strokeLinecap="round" />
              <line x1="12" y1="17.5" x2="12" y2="21" strokeLinecap="round" />
            </svg>
          </div>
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
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.1">
                <path d="M8 9l4-4 4 4" strokeLinecap="round" strokeLinejoin="round" />
                <path d="M8 15l4 4 4-4" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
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
            title={`ShionType v${pkg.version}`}
          >
            v{pkg.version}
          </span>
          <button
            type="button"
            className="wx-win-btn"
            aria-label={t.minimize}
            onClick={() => void invoke("minimize_main_window")}
          >
            <svg width="12" height="12" viewBox="0 0 12 12" stroke="currentColor" strokeWidth="1.4">
              <line x1="2" y1="6" x2="10" y2="6" strokeLinecap="round" />
            </svg>
          </button>
          <button
            type="button"
            className="wx-win-btn close"
            aria-label={t.hideToTray}
            onClick={() => void invoke("hide_main_window")}
          >
            <svg width="12" height="12" viewBox="0 0 12 12" stroke="currentColor" strokeWidth="1.4">
              <line x1="2.5" y1="2.5" x2="9.5" y2="9.5" strokeLinecap="round" />
              <line x1="9.5" y1="2.5" x2="2.5" y2="9.5" strokeLinecap="round" />
            </svg>
          </button>
        </div>
      </div>

      <div className="wx-wizard-scroll">
        <div className="wx-wizard-inner">
          {!inProgressView ? (
            <>
              <h1 className="wx-page-title">{t.pageSelectTitle}</h1>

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
                        onClick={() => void invoke("open_macos_privacy_settings", { kind: "accessibility" })}
                      >
                        {t.macAccessibility}
                      </button>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => void invoke("open_macos_privacy_settings", { kind: "input" })}
                      >
                        {t.macInputMonitoring}
                      </button>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => void invoke("open_macos_privacy_settings", { kind: "mic" })}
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
                          setModelsDir(hw.existing_models_dir!);
                          setMirror("local_offline");
                          void handleStartInstall(hw.existing_models_dir!, "local_offline");
                        }}
                      >
                        {t.reuseExistingBtn}
                      </button>
                    )}
                  </div>
                </div>
              )}

              {isQnnSelected ? (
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
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.1">
                        <path d="M8 9l4-4 4 4" strokeLinecap="round" strokeLinejoin="round" />
                        <path d="M8 15l4 4 4-4" strokeLinecap="round" strokeLinejoin="round" />
                      </svg>
                    </span>
                  </div>
                </div>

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
                      <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.1">
                        <path d="M8 9l4-4 4 4" strokeLinecap="round" strokeLinejoin="round" />
                        <path d="M8 15l4 4 4-4" strokeLinecap="round" strokeLinejoin="round" />
                      </svg>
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
                  {t.startBtn}
                </button>
              </div>
            </>
          ) : (
            <>
              <h1 className="wx-page-title">
                {allSuccess
                  ? t.progressTitleDone
                  : progress?.failed
                    ? t.progressTitleFailed
                    : t.progressTitleRunning}
              </h1>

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
                    onClick={() => void invoke("cancel_setup_install")}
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
