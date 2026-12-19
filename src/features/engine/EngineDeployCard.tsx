import { useCallback, useEffect, useRef, useState } from "react";
import { getMessages } from "../../i18n";
import { AppIcon } from "../../components/AppIcon";
import { MacPermissionCard } from "../../components/MacPermissionCard";
import { Checkbox, SelectChevron } from "../../components/WorkbenchControls";
import { ipc, listenEvent } from "../../services/ipc";
import { useAppStore } from "../../stores/appStore";
import type {
  CloudApiConfig,
  DownloadMirror,
  EngineSource,
  LlmBackend,
  LlmTier,
  SetupProgressEvent,
  SystemHardwareInfo,
} from "../../types";

export function EngineDeployCard({
  mode,
  onDone,
  defaultAsrOnly,
  recommendedTier,
}: {
  mode: EngineSource;
  onDone?: () => void;
  defaultAsrOnly?: boolean;
  recommendedTier?: LlmTier;
}) {
  const {
    cfg,
    snapshot,
    setSnapshot,
    syncConfigInputs,
    resolvedLang,
    effectiveCloudApiKey,
    draftCloudApi,
    detectedCloud,
    refreshEngines,
    showToast,
  } = useAppStore();

  const t = getMessages(resolvedLang).setup;
  const mirrorTouchedRef = useRef<boolean>(false);

  const [hw, setHw] = useState<SystemHardwareInfo | null>(null);
  const [tier, setTier] = useState<LlmTier>(() => recommendedTier ?? cfg?.llm_tier ?? "4b");
  const [backend, setBackend] = useState<LlmBackend>(() => cfg?.llm_backend ?? "cuda");
  const [mirror, setMirror] = useState<DownloadMirror>(() => {
    if (cfg?.setup_completed) return cfg.download_mirror;
    return resolvedLang === "en" ? "github_official" : cfg?.download_mirror ?? "cn_mirror";
  });
  const [customMirrorBase, setCustomMirrorBase] = useState<string>(
    () => cfg?.custom_mirror_base ?? "",
  );
  const [modelsDir, setModelsDir] = useState<string>(() => cfg?.models_root_dir ?? "");
  const [installVirtualAudio, setInstallVirtualAudio] = useState<boolean>(true);
  const [installingVirtualAudio, setInstallingVirtualAudio] = useState<boolean>(false);
  const [virtualAudioNotice, setVirtualAudioNotice] = useState<string>("");

  const [installing, setInstalling] = useState<boolean>(false);
  const [progress, setProgress] = useState<SetupProgressEvent | null>(null);
  const [startError, setStartError] = useState<string>("");

  const probeHardware = useCallback(async () => {
    try {
      const info = await ipc.detectSystemHardware();
      setHw(info);
      if (info.system_audio) {
        setInstallVirtualAudio(!info.system_audio.ready && info.os === "macos");
      }
      if (!cfg?.setup_completed) {
        setTier(recommendedTier ?? info.recommended_tier);
        setBackend(info.recommended_backend);
      }
      if (!cfg?.models_root_dir && !modelsDir) {
        setModelsDir(info.default_models_dir);
      }
    } catch {
      // Fallback safely if probe fails.
    }
  }, [cfg?.models_root_dir, cfg?.setup_completed, modelsDir, recommendedTier]);

  useEffect(() => {
    void probeHardware();
    const unlisten = listenEvent("setup-progress", (payload) => {
      setProgress(payload);
      if (payload.finished) {
        setInstalling(false);
        if (!payload.failed) {
          void ipc
            .getSnapshot()
            .then((s) => {
              setSnapshot(s);
              syncConfigInputs(s.config);
              void refreshEngines();
            })
            .catch(() => {});
        }
      }
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [probeHardware, refreshEngines, setSnapshot, syncConfigInputs]);

  if (!cfg) return null;

  const isMac = hw?.os === "macos" || navigator.userAgent.includes("Mac");
  const isWinArm64 = hw?.os === "windows" && hw?.arch === "aarch64";
  const isSnapdragonNpu = Boolean(hw?.has_snapdragon_npu);
  const isQnnSelected = mode === "local" && backend === "qnn_npu";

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
    defaultAsrOnly
      ? (227 / 1024).toFixed(2)
      : mode === "cloud"
        ? (455 / 1024).toFixed(2)
        : ((modelSizeMb + backendSizeMb + 455) / 1024).toFixed(2);

  const handleStartInstall = async (
    overrideModelsDir?: string,
    overrideMirror?: DownloadMirror,
    overrideEngine?: EngineSource,
  ) => {
    setStartError("");
    const activeEngine = overrideEngine ?? mode;
    const targetDir = (overrideModelsDir ?? modelsDir).trim();
    const targetMirror = overrideMirror ?? mirror;
    if (!targetDir) {
      setStartError(t.errEmptyDir);
      return;
    }

    let normalizedCloud: CloudApiConfig | undefined;
    if (activeEngine === "cloud") {
      if (!effectiveCloudApiKey) {
        setStartError(t.cloudNeedKeyErr);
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
      normalizedCloud = det
        ? {
            ...draftCloudApi,
            api_key: effectiveCloudApiKey,
            provider_name: det.provider_name,
            base_url: det.base_url,
            model: det.model,
          }
        : { ...draftCloudApi, api_key: effectiveCloudApiKey };
    }

    const llmStepTitle =
      activeEngine === "cloud"
        ? resolvedLang === "en"
          ? "Cloud LLM API Configuration"
          : "云端大模型 API 配置"
        : backend === "qnn_npu"
          ? `${t.qnnModelCard.modelName} (${t.qnnModelCard.quant})`
          : `${selectedTierOpt.modelName} (${selectedTierOpt.quant})`;

    const runtimeStepTitle =
      activeEngine === "cloud"
        ? resolvedLang === "en"
          ? "Local Runtime (Skipped in Cloud Mode)"
          : "本地推理引擎 (按需免下载)"
        : backend === "qnn_npu"
          ? resolvedLang === "en"
            ? "Qualcomm GenieX NPU Runtime"
            : "高通 GenieX NPU 推理运行时"
          : undefined;

    const initialSteps = t.initialSteps.map((step) => {
      if (step.id === "llm") return { ...step, title: llmStepTitle };
      if (step.id === "llama" && runtimeStepTitle) {
        return { ...step, title: runtimeStepTitle };
      }
      return step;
    });

    setInstalling(true);
    setProgress({
      overall_percent: 2,
      current_step_id: "env",
      steps: initialSteps,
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
        ...(defaultAsrOnly !== undefined ? { asr_only: defaultAsrOnly } : {}),
      });
    } catch (err) {
      setInstalling(false);
      setProgress(null);
      setStartError(String(err));
    }
  };

  const allSuccess = Boolean(progress?.finished && !progress.failed);

  if (progress !== null) {
    return (
      <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
        <div className="wx-card-pad" style={{ gap: 10 }}>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
              flexWrap: "wrap",
            }}
          >
            <span className="wx-row-title">
              {allSuccess
                ? t.progressTitleDone
                : progress.failed
                  ? t.progressTitleFailed
                  : t.progressTitleRunning}
            </span>
            <span style={{ fontSize: 12.5, color: "var(--muted)" }}>
              {t.overallProgress(progress.overall_percent.toFixed(1))} · {t.targetDirLabel(modelsDir)}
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

        <div className="wx-row-actions" style={{ justifyContent: "flex-end" }}>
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
              onClick={() => {
                setProgress(null);
                void ipc
                  .getSnapshot()
                  .then((s) => {
                    setSnapshot(s);
                    syncConfigInputs(s.config);
                  })
                  .catch(() => {});
                void refreshEngines();
                showToast(t.progressTitleDone);
                onDone?.();
              }}
            >
              {t.enterAppBtn}
            </button>
          )}
        </div>
      </div>
    );
  }

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      {hw && !hw.is_supported_arch && (
        <div
          className="wx-card-pad"
          style={{ borderColor: "#fecaca", background: "#fef2f2", color: "#b91c1c" }}
        >
          {t.unsupportedArch(hw.os, hw.arch)}
        </div>
      )}

      {isMac && <MacPermissionCard forceVisible />}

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
            <div className="wx-row-actions" style={{ flexShrink: 0 }}>
              <button
                type="button"
                className="wx-btn"
                onClick={() => void probeHardware()}
              >
                {t.recheckHwBtn}
              </button>
              {hw.existing_models_dir && (
                <button
                  type="button"
                  className="wx-btn primary"
                  onClick={() => {
                    mirrorTouchedRef.current = true;
                    setModelsDir(hw.existing_models_dir!);
                    setMirror("local_offline");
                    void handleStartInstall(hw.existing_models_dir!, "local_offline", "local");
                  }}
                >
                  {t.reuseExistingBtn}
                </button>
              )}
            </div>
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
                <div className="wx-row-actions" style={{ flexShrink: 0 }}>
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

      {mode === "local" && (
        isQnnSelected ? (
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
              const isRec = (recommendedTier ?? hw?.recommended_tier) === opt.tier;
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
        )
      )}

      <div className="wx-card">
        {snapshot?.setup_required && (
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
        )}

        {mode === "local" && (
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
              <SelectChevron />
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
            <SelectChevron />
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
          flexWrap: "wrap",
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
          style={{ padding: "8px 18px" }}
          disabled={hw ? !hw.is_supported_arch : false}
          onClick={() => void handleStartInstall()}
        >
          {mode === "cloud" ? t.cloudStartBtn : t.startBtn}
        </button>
      </div>
    </div>
  );
}
