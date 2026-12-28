import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { AppIcon } from "../../components/AppIcon";
import { SpringCollapse } from "../../components/CollapsibleCard";
import { MacPermissionCard } from "../../components/MacPermissionCard";
import { SelectChevron } from "../../components/WorkbenchControls";
import { ipc, listenEvent } from "../../services/ipc";
import { useAppStore } from "../../stores/appStore";
import type {
  DownloadMirror,
  LlmBackend,
  LlmTier,
  SetupProgressEvent,
  SetupStepProgress,
  SystemHardwareInfo,
} from "../../types";

interface ModelCapabilityHubProps {
  onJumpToCloud: () => void;
  onJumpToLocalLlm: () => void;
}

type HardwareTier = "legacy_cloud_recommended" | "lightweight_cpu" | "capable_local";
type StarterMode = "paraformer_only" | "local_06b_17b";

const PILL_BASE: CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 5,
  padding: "2px 8px",
  borderRadius: 999,
  fontSize: 11,
  fontWeight: 600,
  lineHeight: 1.5,
  whiteSpace: "nowrap",
  border: "1px solid transparent",
};

const TIER_STYLES: Record<HardwareTier, CSSProperties> = {
  capable_local: {
    background: "rgba(16, 185, 129, 0.12)",
    color: "#047857",
    borderColor: "rgba(16, 185, 129, 0.24)",
  },
  lightweight_cpu: {
    background: "rgba(14, 165, 233, 0.11)",
    color: "#0369a1",
    borderColor: "rgba(14, 165, 233, 0.22)",
  },
  legacy_cloud_recommended: {
    background: "rgba(245, 158, 11, 0.12)",
    color: "#92400e",
    borderColor: "rgba(245, 158, 11, 0.26)",
  },
};

const READY_PILL: CSSProperties = {
  ...PILL_BASE,
  background: "rgba(16, 185, 129, 0.12)",
  color: "#047857",
  borderColor: "rgba(16, 185, 129, 0.22)",
};

const ACTIVE_PILL: CSSProperties = {
  ...PILL_BASE,
  background: "rgba(37, 99, 235, 0.12)",
  color: "#1d4ed8",
  borderColor: "rgba(37, 99, 235, 0.22)",
};

const REC_PILL: CSSProperties = {
  ...PILL_BASE,
  background: "rgba(37, 99, 235, 0.10)",
  color: "#1d4ed8",
  borderColor: "rgba(37, 99, 235, 0.18)",
};

const CAP_CARD_STYLE: CSSProperties = {
  display: "flex",
  flexDirection: "column",
  justifyContent: "space-between",
  gap: 10,
  padding: "14px 15px",
  borderRadius: 14,
  background: "#ffffff",
  border: "1px solid #e2e8f0",
  boxShadow: "none",
  minWidth: 0,
};

const CAP_ACTION_BTN: CSSProperties = {
  display: "flex",
  alignItems: "center",
  justifyContent: "space-between",
  gap: 8,
  width: "100%",
  padding: "7px 10px",
  borderRadius: 10,
  border: "1px solid #e2e8f0",
  background: "#f8fafc",
  cursor: "pointer",
  textAlign: "left",
  fontSize: 12,
  fontWeight: 500,
  color: "var(--text)",
  transition: "background-color 150ms ease, border-color 150ms ease",
};

const CAP_ACTION_TEXT: CSSProperties = {
  minWidth: 0,
  flex: "1 1 auto",
  overflowWrap: "anywhere",
  lineHeight: 1.35,
};

const CAP_BADGE_HOLD: CSSProperties = {
  flexShrink: 0,
};

function shortGpuName(raw: string): string {
  return raw
    .replace(/^NVIDIA\s+GeForce\s+/i, "")
    .replace(/^NVIDIA\s+/i, "")
    .replace(/^AMD\s+Radeon\s+/i, "Radeon ")
    .replace(/\s+Laptop\s+GPU$/i, " Laptop")
    .trim();
}

function shortCpuName(raw: string): string {
  const mMatch = raw.match(/Apple\s+M\d+(\s+(?:Pro|Max|Ultra))?/i);
  if (mMatch) return mMatch[0];
  return raw
    .replace(/\b\d{1,2}(?:th|st|nd|rd)\s+Gen\s+/i, "")
    .replace(/Intel\(R\)\s+Core\(TM\)\s+/i, "")
    .replace(/Intel\s+Core\s+/i, "")
    .replace(/\(R\)|\(TM\)/gi, "")
    .replace(/\s+CPU\s*@.*$/i, "")
    .replace(/\s+\d+-Core\s+Processor$/i, "")
    .replace(/\s+with\s+Radeon.*$/i, "")
    .replace(/\s+/g, " ")
    .trim();
}

function formatVramGb(gb: number): string {
  if (gb >= 10) return `${Math.round(gb)}`;
  return Number.isInteger(gb) ? `${gb}` : gb.toFixed(1);
}

function makeStep(id: string, title: string, detail: string): SetupStepProgress {
  return {
    id,
    title,
    status: "pending",
    detail,
    percent: 0,
    downloaded_mb: 0,
    total_mb: 0,
    speed_mb_s: 0,
  };
}

export function ModelCapabilityHub({
  onJumpToCloud,
  onJumpToLocalLlm,
}: ModelCapabilityHubProps) {
  const {
    cfg,
    snapshot,
    setSnapshot,
    syncConfigInputs,
    msg,
    wt,
    asrStatus,
    whisperStatus,
    whisperInstalling,
    setWhisperInstalling,
    setWhisperProgress,
    qwen3Progress,
    qwen3InstallingVariant,
    setQwen3InstallingVariant,
    setQwen3Progress,
    whisperProgress,
    engineSource,
    isPureCodeEngine,
    isCloudEngine,
    cloudHasKey,
    llmOnline,
    asrEngineMode,
    refreshEngines,
    persistConfigPatch,
    showToast,
  } = useAppStore();

  const hub = wt.hub;
  const st = msg.setup;

  const userToggledRef = useRef(false);
  const [expanded, setExpanded] = useState<boolean>(true);
  const [drawerOpen, setDrawerOpen] = useState<boolean>(false);

  const [hw, setHw] = useState<SystemHardwareInfo | null>(null);
  const [hwLoading, setHwLoading] = useState<boolean>(false);
  const [modelsDir, setModelsDir] = useState<string>(() => cfg?.models_root_dir ?? "");
  const [mirror, setMirror] = useState<DownloadMirror>(() => cfg?.download_mirror ?? "cn_mirror");
  const [customMirrorBase, setCustomMirrorBase] = useState<string>(
    () => cfg?.custom_mirror_base ?? "",
  );
  const [installingVirtualAudio, setInstallingVirtualAudio] = useState<boolean>(false);
  const [virtualAudioNotice, setVirtualAudioNotice] = useState<string>("");

  const [installing, setInstalling] = useState<boolean>(false);
  const [progress, setProgress] = useState<SetupProgressEvent | null>(null);
  const [startError, setStartError] = useState<string>("");
  const lastLaunchRef = useRef<(() => void) | null>(null);

  const hasLocalModelPath = Boolean(cfg?.llm_model_path?.trim()) && !snapshot?.setup_required;
  const hasCloudReady = Boolean(isCloudEngine && cloudHasKey && cfg?.cloud_privacy_acknowledged);
  const hasAsrReady = Boolean(asrStatus?.ready && !snapshot?.setup_required);
  const isFullyConfigured =
    hasAsrReady && (isPureCodeEngine || hasLocalModelPath || hasCloudReady || llmOnline);

  useEffect(() => {
    if (userToggledRef.current) return;
    if (snapshot?.setup_required || (asrStatus && !asrStatus.ready) || asrStatus?.ready) {
      setExpanded(true);
    }
  }, [asrStatus, snapshot?.setup_required]);

  useEffect(() => {
    if (cfg?.models_root_dir && !modelsDir) {
      setModelsDir(cfg.models_root_dir);
    }
    if (cfg?.download_mirror) {
      setMirror(cfg.download_mirror);
    }
    if (cfg?.custom_mirror_base !== undefined) {
      setCustomMirrorBase(cfg.custom_mirror_base);
    }
  }, [cfg?.custom_mirror_base, cfg?.download_mirror, cfg?.models_root_dir, modelsDir]);

  const probeHardware = useCallback(async () => {
    setHwLoading(true);
    try {
      const info = await ipc.detectSystemHardware();
      setHw(info);
      setModelsDir((prev) => prev || cfg?.models_root_dir || info.default_models_dir);
    } catch {
      // Safe fallback if probe fails.
    } finally {
      setHwLoading(false);
    }
  }, [cfg?.models_root_dir]);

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
  const isAppleSilicon = Boolean(isMac && hw?.arch === "aarch64");
  const isIntelMac = Boolean(isMac && hw?.arch === "x86_64");
  const isSnapdragonNpu = Boolean(hw?.has_snapdragon_npu);

  const hardwareTier: HardwareTier =
    hw?.hardware_tier ??
    (isAppleSilicon || hw?.has_nvidia || isSnapdragonNpu
      ? "capable_local"
      : isIntelMac
        ? "legacy_cloud_recommended"
        : "lightweight_cpu");

  const starterMode: StarterMode =
    hw?.recommended_starter_mode ??
    (hardwareTier === "capable_local" ? "local_06b_17b" : "paraformer_only");

  const maxLlmTier: LlmTier = hw?.max_recommended_llm_tier ?? hw?.recommended_tier ?? "2b";
  const showLegacyWarning = Boolean(
    hw?.legacy_hw_warning || hardwareTier === "legacy_cloud_recommended",
  );
  const bestGpu = hw?.best_gpu_name ?? hw?.gpu_names[0] ?? null;
  const bestVramGb = hw?.best_gpu_vram_gb ?? 0;

  const recommendQwen17 =
    hardwareTier === "capable_local" &&
    (maxLlmTier === "4b" ||
      maxLlmTier === "9b" ||
      bestVramGb >= 7.5 ||
      (isAppleSilicon && (hw?.total_ram_gb ?? 0) >= 14));
  const recommendQwen06 = hardwareTier === "capable_local" && !recommendQwen17;

  const tierLabel =
    hardwareTier === "capable_local"
      ? hub.tierCapableLocal
      : hardwareTier === "legacy_cloud_recommended"
        ? hub.tierLegacyCloud
        : hub.tierLightweightCpu;

  const hwSummary = (() => {
    if (!hw) return hub.detectingHw;
    if (isAppleSilicon) {
      return `${shortCpuName(hw.cpu_name) || "Apple Silicon"} · ${hub.unifiedRamLabel(hw.total_ram_gb)}`;
    }
    if (isIntelMac) {
      return `${hub.intelMacTag} · ${hub.ramLabel(hw.total_ram_gb)}`;
    }
    if (isSnapdragonNpu) {
      const chip = hw.snapdragon_chipset || shortCpuName(hw.cpu_name) || "Snapdragon X";
      return `${chip} · ${hub.npuTag} · ${hub.ramLabel(hw.total_ram_gb)}`;
    }
    if (hardwareTier === "capable_local" && bestGpu && bestVramGb > 0) {
      return `${shortGpuName(bestGpu)} · ${hub.vramLabel(Number(formatVramGb(bestVramGb)))} · ${hub.ramLabel(hw.total_ram_gb)}`;
    }
    const cpuShort = shortCpuName(hw.cpu_name);
    return `${cpuShort || bestGpu || hub.integratedLaptopTag} · ${hub.integratedLaptopTag} · ${hub.ramLabel(hw.total_ram_gb)}`;
  })();

  const localModelLower = `${cfg.llm_model || ""} ${cfg.llm_model_path || ""}`.toLowerCase();
  const has2bInstalled =
    hasLocalModelPath &&
    (cfg.llm_tier === "2b" || localModelLower.includes("1.7b") || localModelLower.includes("2b"));
  const has4bInstalled =
    hasLocalModelPath && (cfg.llm_tier === "4b" || localModelLower.includes("4b"));
  const has9bInstalled =
    hasLocalModelPath && (cfg.llm_tier === "9b" || localModelLower.includes("9b"));

  const runSetup = async (options: {
    tier: LlmTier;
    backend: LlmBackend;
    asrOnly: boolean;
    paraformerOnlyAsr: boolean;
    includeQwen306b: boolean;
    overrideDir?: string;
    overrideMirror?: DownloadMirror;
    steps: SetupStepProgress[];
  }) => {
    setStartError("");
    const targetDir = (options.overrideDir ?? modelsDir).trim() || hw?.default_models_dir || "";
    const targetMirror = options.overrideMirror ?? mirror;
    if (!targetDir) {
      setStartError(st.errEmptyDir);
      return;
    }

    lastLaunchRef.current = () => {
      void runSetup(options);
    };

    setInstalling(true);
    setExpanded(true);
    setProgress({
      overall_percent: 2,
      current_step_id: "env",
      steps: options.steps,
      finished: false,
      failed: false,
      error_message: null,
    });

    try {
      await ipc.startSetupInstall({
        models_dir: targetDir,
        tier: options.tier,
        backend: options.backend,
        mirror: targetMirror,
        custom_mirror_base: customMirrorBase.trim(),
        engine_source: options.asrOnly ? "pure_code" : "local",
        install_virtual_audio: false,
        asr_only: options.asrOnly,
        paraformer_only_asr: options.paraformerOnlyAsr,
        include_qwen3_asr_06b: options.includeQwen306b,
      });
    } catch (err) {
      setInstalling(false);
      setProgress(null);
      setStartError(String(err));
    }
  };

  const launchParaformerStarter = (overrideDir?: string, overrideMirror?: DownloadMirror) => {
    void runSetup({
      tier: "2b",
      backend: "cpu",
      asrOnly: true,
      paraformerOnlyAsr: true,
      includeQwen306b: false,
      overrideDir,
      overrideMirror,
      steps: [
        makeStep("env", hub.starterStepEnv, hub.starterStepPreparing),
        makeStep("asr", hub.starterStepParaformer, hub.starterStepWaiting),
        makeStep("verify", hub.starterStepVerify, hub.starterStepWaiting),
      ],
    });
  };

  const launchGoldenOfflineStarter = () => {
    void runSetup({
      tier: "2b",
      backend: hw?.recommended_backend ?? "cpu",
      asrOnly: false,
      paraformerOnlyAsr: true,
      includeQwen306b: true,
      steps: [
        makeStep("env", hub.starterStepEnv, hub.starterStepPreparing),
        makeStep("llama", hub.starterStepLlama, hub.starterStepWaiting),
        makeStep("asr", hub.starterStepParaformer, hub.starterStepWaiting),
        makeStep("qwen3_06b", hub.starterStepQwen06, hub.starterStepWaiting),
        makeStep("llm", hub.starterStepLlm17, hub.starterStepWaiting),
        makeStep("verify", hub.starterStepVerify, hub.starterStepWaiting),
      ],
    });
  };

  const launchLlmTierInstall = (tier: LlmTier) => {
    const tierOpt = st.tiers.find((item) => item.tier === tier);
    const llmTitle =
      tier === "2b"
        ? hub.starterStepLlm17
        : hub.starterStepLlmTier(tierOpt?.modelName ?? `Qwen3.5-${tier.toUpperCase()}`);
    void runSetup({
      tier,
      backend: hw?.recommended_backend ?? cfg.llm_backend,
      asrOnly: false,
      paraformerOnlyAsr: true,
      includeQwen306b: false,
      steps: [
        makeStep("env", hub.starterStepEnv, hub.starterStepPreparing),
        makeStep("llama", hub.starterStepLlama, hub.starterStepWaiting),
        makeStep("asr", hub.starterStepParaformer, hub.starterStepWaiting),
        makeStep("llm", llmTitle, hub.starterStepWaiting),
        makeStep("verify", hub.starterStepVerify, hub.starterStepWaiting),
      ],
    });
  };

  const handleReuseExisting = () => {
    if (!hw?.existing_models_dir) return;
    setModelsDir(hw.existing_models_dir);
    setMirror("local_offline");
    void runSetup({
      tier: hw.recommended_tier,
      backend: hw.recommended_backend,
      asrOnly: false,
      paraformerOnlyAsr: false,
      includeQwen306b: false,
      overrideDir: hw.existing_models_dir,
      overrideMirror: "local_offline",
      steps: st.initialSteps,
    });
  };

  const handleQwen3Action = async (variant: "0.6b" | "1.7b") => {
    const present =
      variant === "1.7b" ? Boolean(asrStatus?.qwen3_17b_present) : Boolean(asrStatus?.qwen3_06b_present);
    const targetMode = variant === "1.7b" ? "qwen3_asr_17b" : "qwen3_asr_06b";
    if (present) {
      await persistConfigPatch(
        { asr_engine_mode: targetMode },
        variant === "1.7b" ? wt.toasts.asrModeQwen317B : wt.toasts.asrModeQwen306B,
      );
      void refreshEngines();
      return;
    }
    setQwen3InstallingVariant(variant);
    setQwen3Progress(null);
    try {
      await ipc.installQwen3Asr(variant);
    } catch (err) {
      setQwen3InstallingVariant(null);
      showToast(wt.toasts.qwen3InstallFailed(String(err)));
    }
  };

  const handleWhisperAction = async () => {
    if (whisperStatus?.installed) {
      await persistConfigPatch({ asr_engine_mode: "whisper_turbo" }, wt.toasts.asrModeWhisper);
      void refreshEngines();
      return;
    }
    setWhisperInstalling(true);
    setWhisperProgress(null);
    try {
      await ipc.installWhisperTurbo();
    } catch (err) {
      setWhisperInstalling(false);
      showToast(wt.toasts.whisperInstallFailed(String(err)));
    }
  };

  const handleInstallVirtualAudio = async () => {
    setInstallingVirtualAudio(true);
    setVirtualAudioNotice("");
    try {
      const status = await ipc.installVirtualAudioDriver();
      setHw((prev) => (prev ? { ...prev, system_audio: status } : prev));
      setVirtualAudioNotice(status.guidance);
    } catch (err) {
      setVirtualAudioNotice(String(err));
    } finally {
      setInstallingVirtualAudio(false);
    }
  };

  const allInstallDone = Boolean(progress?.finished && !progress.failed);

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10, marginBottom: 16 }}>
      {/* Section A — Left-Aligned Smart Hardware Profile Card */}
      <div className="wx-card" style={{ padding: 0, overflow: "hidden" }}>
        <div
          style={{
            display: "flex",
            flexDirection: "column",
            alignItems: "flex-start",
            gap: 8,
            padding: "14px 20px",
          }}
        >
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              flexWrap: "wrap",
              width: "100%",
              minWidth: 0,
            }}
          >
            <AppIcon name="engine" size={16} style={{ color: "var(--accent)", flexShrink: 0 }} />
            <span
              title={hwSummary}
              style={{
                fontSize: 13.5,
                fontWeight: 700,
                color: "var(--text)",
                lineHeight: 1.35,
                wordBreak: "break-word",
                minWidth: 0,
              }}
            >
              {hwSummary}
            </span>
          </div>

          {(hw || isFullyConfigured) && (
            <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
              {hw && (
                <span style={{ ...PILL_BASE, ...TIER_STYLES[hardwareTier], flexShrink: 0 }}>
                  {tierLabel}
                </span>
              )}
              {isFullyConfigured && (
                <span style={{ ...READY_PILL, flexShrink: 0 }}>✓ {hub.summaryReadyPill}</span>
              )}
            </div>
          )}

          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 6,
              flexWrap: "wrap",
            }}
          >
            {expanded && (
              <>
                {hw?.existing_models_dir && (
                  <button
                    type="button"
                    className="wx-btn primary"
                    style={{ padding: "5px 10px", fontSize: 12, whiteSpace: "nowrap" }}
                    disabled={installing}
                    onClick={handleReuseExisting}
                  >
                    {hub.reuseExistingBtn}
                  </button>
                )}
                <button
                  type="button"
                  className="wx-btn"
                  style={{ padding: "5px 10px", fontSize: 12, whiteSpace: "nowrap" }}
                  disabled={hwLoading}
                  onClick={() => void probeHardware()}
                >
                  {hub.recheckBtn}
                </button>
                <button
                  type="button"
                  className="wx-btn"
                  style={{
                    padding: "5px 10px",
                    fontSize: 12,
                    whiteSpace: "nowrap",
                    color: drawerOpen ? "var(--accent)" : undefined,
                    borderColor: drawerOpen ? "#93c5fd" : undefined,
                    background: drawerOpen ? "#eff6ff" : undefined,
                  }}
                  onClick={() => setDrawerOpen((v) => !v)}
                >
                  {hub.locationSourceBtn}
                </button>
              </>
            )}
            <button
              type="button"
              className="wx-btn"
              aria-expanded={expanded}
              style={{
                padding: "5px 10px",
                fontSize: 12,
                whiteSpace: "nowrap",
                display: "inline-flex",
                alignItems: "center",
                gap: 5,
              }}
              onClick={() => {
                userToggledRef.current = true;
                setExpanded((v) => !v);
              }}
            >
              <span>{expanded ? hub.collapseHubBtn : hub.expandHubBtn}</span>
              <svg
                width="12"
                height="12"
                viewBox="0 0 16 16"
                fill="none"
                aria-hidden="true"
                style={{
                  transition: "transform 340ms cubic-bezier(0.22, 1.35, 0.36, 1)",
                  transform: expanded ? "rotate(180deg)" : "rotate(0deg)",
                }}
              >
                <path
                  d="M4 6l4 4 4-4"
                  stroke="currentColor"
                  strokeWidth="2"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
              </svg>
            </button>
          </div>
        </div>

        {/* Gentle, non-blocking advisory for Tier 0 legacy CPUs */}
        <SpringCollapse open={expanded && showLegacyWarning}>
          <div
            style={{
              display: "flex",
              alignItems: "flex-start",
              gap: 8,
              padding: "9px 16px",
              borderTop: "1px solid rgba(245, 158, 11, 0.16)",
              background: "rgba(255, 251, 235, 0.65)",
              color: "#92400e",
              fontSize: 12,
              lineHeight: 1.5,
            }}
          >
            <AppIcon name="spark" size={14} style={{ marginTop: 2, flexShrink: 0 }} />
            <span>{hub.legacyAdvisory}</span>
          </div>
        </SpringCollapse>

        {/* Collapsible Directory & Mirror Drawer */}
        <SpringCollapse open={expanded && drawerOpen}>
          <div
            style={{
              display: "flex",
              flexDirection: "column",
              gap: 10,
              padding: "12px 16px",
              borderTop: "1px solid var(--border)",
              background: "rgba(248, 251, 255, 0.55)",
            }}
          >
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "minmax(0, 1.35fr) minmax(215px, 1fr) auto",
                gap: 10,
                alignItems: "end",
              }}
            >
              <div style={{ minWidth: 0 }}>
                <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                  {hub.drawerDirLabel}
                </div>
                <input
                  className="wx-input"
                  style={{ height: 34, boxSizing: "border-box" }}
                  value={modelsDir}
                  onChange={(e) => setModelsDir(e.target.value)}
                />
              </div>
              <div style={{ minWidth: 0 }}>
                <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                  {hub.drawerMirrorLabel}
                </div>
                <div className="wx-select-wrap" style={{ width: "100%", maxWidth: "100%" }}>
                  <select
                    className="wx-select"
                    style={{
                      width: "100%",
                      height: 34,
                      boxSizing: "border-box",
                      whiteSpace: "nowrap",
                      overflow: "hidden",
                      textOverflow: "ellipsis",
                    }}
                    value={mirror}
                    onChange={(e) => setMirror(e.target.value as DownloadMirror)}
                  >
                    <option value="cn_mirror">{st.mirrorOptions.cn_mirror}</option>
                    <option value="github_official">{st.mirrorOptions.github_official}</option>
                    <option value="custom">{st.mirrorOptions.custom}</option>
                    <option value="local_offline">{st.mirrorOptions.local_offline}</option>
                  </select>
                  <SelectChevron />
                </div>
              </div>
              <button
                type="button"
                className="wx-btn primary"
                style={{
                  height: 34,
                  padding: "0 14px",
                  fontSize: 12.5,
                  boxSizing: "border-box",
                  whiteSpace: "nowrap",
                }}
                onClick={() =>
                  void persistConfigPatch(
                    {
                      models_root_dir: modelsDir.trim(),
                      download_mirror: mirror,
                      custom_mirror_base: customMirrorBase.trim(),
                    },
                    wt.toasts.mirrorSwitched,
                  )
                }
              >
                {hub.drawerSaveBtn}
              </button>
            </div>

            {mirror === "custom" && (
              <input
                className="wx-input"
                placeholder={hub.drawerCustomPlaceholder}
                value={customMirrorBase}
                onChange={(e) => setCustomMirrorBase(e.target.value)}
              />
            )}

            {hw && hw.drives.length > 0 && (
              <div className="wx-drive-list" style={{ marginTop: 0 }}>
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
                      {st.driveFree(d.name, d.free_gb)}
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        </SpringCollapse>
      </div>

      <SpringCollapse open={expanded}>
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          {hw && !hw.is_supported_arch && (
            <div
              className="wx-card-pad"
              style={{
                borderColor: "rgba(239, 68, 68, 0.28)",
                background: "rgba(254, 242, 242, 0.78)",
                color: "#b91c1c",
                fontSize: 12.5,
              }}
            >
              {st.unsupportedArch(hw.os, hw.arch)}
            </div>
          )}

          {isMac && <MacPermissionCard forceVisible />}

          {/* Section B — Starter Pack (installs right away without forcing a polish LLM) */}
          <div className="wx-card" style={{ padding: "14px 16px" }}>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 8,
              flexWrap: "wrap",
              marginBottom: 10,
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <span style={{ fontSize: 13.5, fontWeight: 700, color: "var(--text)" }}>
                {hub.starterSectionTitle}
              </span>
              <span style={{ fontSize: 12, color: "var(--muted)" }}>{hub.starterSectionHint}</span>
            </div>
            {hw?.system_audio && isMac && (
              <span
                style={
                  hw.system_audio.ready
                    ? READY_PILL
                    : {
                        ...PILL_BASE,
                        background: "rgba(245, 158, 11, 0.12)",
                        color: "#92400e",
                        borderColor: "rgba(245, 158, 11, 0.22)",
                      }
                }
              >
                {hw.system_audio.ready
                  ? `✓ ${hub.virtualAudioReadyShort}`
                  : hub.virtualAudioPendingShort}
              </span>
            )}
          </div>

          {progress !== null ? (
            <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 10,
                  flexWrap: "wrap",
                }}
              >
                <span className="wx-row-title" style={{ fontSize: 13 }}>
                  {allInstallDone
                    ? st.progressTitleDone
                    : progress.failed
                      ? st.progressTitleFailed
                      : st.progressTitleRunning}
                </span>
                <span style={{ fontSize: 12, color: "var(--muted)" }}>
                  {st.overallProgress(progress.overall_percent.toFixed(1))}
                </span>
              </div>
              <div className="wx-progress-track">
                <div
                  className="wx-progress-fill"
                  style={{ width: `${Math.min(100, Math.max(2, progress.overall_percent))}%` }}
                />
              </div>

              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                {progress.steps.map((step, idx) => (
                  <div
                    key={step.id}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 9,
                      padding: "6px 8px",
                      borderRadius: 10,
                      background: "rgba(255,255,255,0.52)",
                      border: "1px solid rgba(255,255,255,0.75)",
                    }}
                  >
                    <span className={`wx-step-icon ${step.status}`} style={{ width: 22, height: 22, fontSize: 11 }}>
                      {step.status === "done" ? "✓" : step.status === "error" ? "!" : idx + 1}
                    </span>
                    <div style={{ flex: 1, minWidth: 0 }}>
                      <div
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          gap: 8,
                          fontSize: 12.5,
                        }}
                      >
                        <span style={{ fontWeight: 600, color: "var(--text)" }}>{step.title}</span>
                        <span style={{ color: "var(--muted)", fontSize: 11.5 }}>
                          {step.speed_mb_s > 0 ? `${step.speed_mb_s.toFixed(1)} MB/s · ` : ""}
                          {step.percent.toFixed(0)}%
                        </span>
                      </div>
                      <div style={{ fontSize: 11.5, color: "var(--muted)", marginTop: 1 }}>
                        {step.detail}
                      </div>
                    </div>
                  </div>
                ))}
              </div>

              {progress.failed && progress.error_message && (
                <div
                  style={{
                    padding: "8px 10px",
                    borderRadius: 10,
                    background: "rgba(254, 242, 242, 0.85)",
                    border: "1px solid rgba(239, 68, 68, 0.25)",
                    color: "#b91c1c",
                    fontSize: 12,
                  }}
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
                    {st.cancelBtn}
                  </button>
                )}
                {progress.failed && (
                  <>
                    <button type="button" className="wx-btn" onClick={() => setProgress(null)}>
                      {st.backToConfigBtn}
                    </button>
                    {lastLaunchRef.current && (
                      <button
                        type="button"
                        className="wx-btn primary"
                        onClick={() => lastLaunchRef.current?.()}
                      >
                        {st.retryBtn}
                      </button>
                    )}
                  </>
                )}
                {allInstallDone && (
                  <button
                    type="button"
                    className="wx-btn primary"
                    onClick={() => {
                      setProgress(null);
                      void refreshEngines();
                      showToast(st.progressTitleDone);
                    }}
                  >
                    {st.enterAppBtn}
                  </button>
                )}
              </div>
            </div>
          ) : hasAsrReady ? (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 12,
                flexWrap: "wrap",
                padding: "10px 12px",
                borderRadius: 12,
                background: "rgba(16, 185, 129, 0.06)",
                border: "1px solid rgba(16, 185, 129, 0.16)",
              }}
            >
              <div style={{ display: "flex", flexDirection: "column", gap: 3, minWidth: 0, flex: 1 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <span style={READY_PILL}>
                    ✓{" "}
                    {isFullyConfigured
                      ? hub.starterOfflineReadyBadge
                      : hub.starterVoiceReadyBadge}
                  </span>
                  <span style={{ fontSize: 12.5, fontWeight: 600, color: "var(--text)" }}>
                    {asrStatus?.active_engine_label || "Paraformer"}
                  </span>
                </div>
              </div>
              <button
                type="button"
                className="wx-btn"
                style={{ fontSize: 12, padding: "6px 12px" }}
                onClick={() =>
                  starterMode === "local_06b_17b"
                    ? launchGoldenOfflineStarter()
                    : launchParaformerStarter()
                }
              >
                {hub.starterReinstallBtn}
              </button>
            </div>
          ) : starterMode === "paraformer_only" ? (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 14,
                flexWrap: "wrap",
                padding: "12px 14px",
                borderRadius: 12,
                background: "rgba(255, 255, 255, 0.65)",
                border: "1px solid rgba(37, 99, 235, 0.18)",
              }}
            >
              <div style={{ flex: 1, minWidth: 220 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <span style={{ fontSize: 13.5, fontWeight: 700, color: "var(--text)" }}>
                    {hub.starterParaformerTitle}
                  </span>
                  <span style={REC_PILL}>{hub.starterParaformerSize}</span>
                </div>
                <div style={{ fontSize: 12, color: "var(--muted)", marginTop: 4, lineHeight: 1.5 }}>
                  {hub.starterParaformerDesc}
                </div>
              </div>
              <button
                type="button"
                className="wx-btn primary"
                style={{ padding: "8px 16px", fontSize: 12.5, flexShrink: 0 }}
                disabled={Boolean(hw && !hw.is_supported_arch)}
                onClick={() => launchParaformerStarter()}
              >
                <AppIcon name="download" size={14} />
                {hub.starterParaformerBtn}
              </button>
            </div>
          ) : (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 14,
                flexWrap: "wrap",
                padding: "12px 14px",
                borderRadius: 12,
                background: "rgba(255, 255, 255, 0.68)",
                border: "1px solid rgba(37, 99, 235, 0.22)",
              }}
            >
              <div style={{ flex: 1, minWidth: 230 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <span style={{ fontSize: 13.5, fontWeight: 700, color: "var(--text)" }}>
                    {hub.starterGoldenTitle}
                  </span>
                  <span style={REC_PILL}>{hub.badgeRecommended}</span>
                </div>
                <div style={{ fontSize: 12, color: "var(--muted)", marginTop: 4, lineHeight: 1.5 }}>
                  {hub.starterGoldenDesc}
                </div>
              </div>
              <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="wx-btn primary"
                  style={{ padding: "8px 16px", fontSize: 12.5 }}
                  disabled={Boolean(hw && !hw.is_supported_arch)}
                  onClick={launchGoldenOfflineStarter}
                >
                  <AppIcon name="download" size={14} />
                  {hub.starterGoldenBtn}
                </button>
                <button
                  type="button"
                  onClick={() => launchParaformerStarter()}
                  style={{
                    background: "transparent",
                    border: "none",
                    padding: "4px 2px",
                    color: "var(--muted)",
                    fontSize: 12,
                    cursor: "pointer",
                    textDecoration: "underline",
                    textUnderlineOffset: 3,
                  }}
                >
                  {hub.starterLightLink}
                </button>
              </div>
            </div>
          )}

          {startError && (
            <div
              style={{
                marginTop: 8,
                padding: "8px 10px",
                borderRadius: 10,
                background: "rgba(254, 242, 242, 0.85)",
                border: "1px solid rgba(239, 68, 68, 0.25)",
                color: "#b91c1c",
                fontSize: 12,
              }}
            >
              {startError}
            </div>
          )}
        </div>

      {/* Section C — On-Demand Capability Packs (2-column flat grid) */}
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 8,
              flexWrap: "wrap",
              padding: "0 4px",
            }}
          >
            <span style={{ fontSize: 12.5, fontWeight: 700, color: "var(--text)" }}>
              {hub.expandSectionTitle}
            </span>
          </div>

          <div className="hub-cap-grid">
            {/* Card 1: Smart Polish & Filler Removal */}
            <div style={CAP_CARD_STYLE}>
              <div>
                <div style={{ display: "flex", alignItems: "center", gap: 7, marginBottom: 4 }}>
                  <AppIcon name="spark" size={15} style={{ color: "var(--accent)", flexShrink: 0 }} />
                  <span style={{ fontSize: 13, fontWeight: 700, color: "var(--text)" }}>
                    {hub.capPolishTitle}
                  </span>
                </div>
                <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.45 }}>
                  {hub.capPolishDesc}
                </div>
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                <button
                  type="button"
                  style={CAP_ACTION_BTN}
                  onClick={() => {
                    if (!isPureCodeEngine) {
                      void persistConfigPatch(
                        {
                          engine_source: "pure_code",
                          ...(cfg?.bidirectional_translate_enabled
                            ? { bidirectional_translate_enabled: false }
                            : {}),
                        },
                        wt.toasts.pureCodeSwitched,
                      ).then(() => refreshEngines());
                    }
                  }}
                >
                  <span style={{ ...CAP_ACTION_TEXT, display: "flex", flexDirection: "column", gap: 1 }}>
                    <span style={{ fontWeight: 600 }}>{hub.capPolishPureCodeBtn}</span>
                    <span style={{ fontSize: 11, color: "var(--muted)" }}>{hub.capPolishPureCodeSub}</span>
                  </span>
                  <span style={{ ...(isPureCodeEngine ? ACTIVE_PILL : READY_PILL), ...CAP_BADGE_HOLD }}>
                    {isPureCodeEngine ? hub.badgeActive : hub.badgeReady}
                  </span>
                </button>
                <button type="button" style={CAP_ACTION_BTN} onClick={onJumpToCloud}>
                  <span style={{ ...CAP_ACTION_TEXT, fontWeight: 600 }}>
                    {hasCloudReady ? hub.capPolishCloudManageBtn : hub.capPolishCloudBtn}
                  </span>
                  {hasCloudReady ? (
                    <span style={{ ...ACTIVE_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeActive}</span>
                  ) : hardwareTier !== "capable_local" ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeRecommended}</span>
                  ) : (
                    <AppIcon name="chevron" size={13} style={{ color: "var(--muted)", flexShrink: 0 }} />
                  )}
                </button>
                <button
                  type="button"
                  style={CAP_ACTION_BTN}
                  disabled={installing}
                  onClick={() => {
                    if (has2bInstalled) {
                      onJumpToLocalLlm();
                    } else {
                      launchLlmTierInstall("2b");
                    }
                  }}
                >
                  <span style={{ ...CAP_ACTION_TEXT, fontWeight: 600 }}>
                    {has2bInstalled ? hub.capPolishLocalActiveBtn : hub.capPolishLocalBtn}
                  </span>
                  {has2bInstalled ? (
                    <span style={{ ...(engineSource === "local" ? ACTIVE_PILL : READY_PILL), ...CAP_BADGE_HOLD }}>
                      {engineSource === "local" ? hub.badgeActive : hub.badgeReady}
                    </span>
                  ) : hardwareTier === "capable_local" ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeRecommended}</span>
                  ) : (
                    <span style={{ fontSize: 11, color: "var(--muted)", flexShrink: 0 }}>1.32 GB</span>
                  )}
                </button>
              </div>
            </div>

            {/* Card 2: Higher Accuracy & Bilingual ASR */}
            <div style={CAP_CARD_STYLE}>
              <div>
                <div style={{ display: "flex", alignItems: "center", gap: 7, marginBottom: 4 }}>
                  <AppIcon name="voice" size={15} style={{ color: "var(--accent)", flexShrink: 0 }} />
                  <span style={{ fontSize: 13, fontWeight: 700, color: "var(--text)" }}>
                    {hub.capAsrTitle}
                  </span>
                </div>
                <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.45 }}>
                  {hub.capAsrDesc}
                </div>
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                <button
                  type="button"
                  style={CAP_ACTION_BTN}
                  disabled={qwen3InstallingVariant !== null}
                  onClick={() => void handleQwen3Action("0.6b")}
                >
                  <span style={{ ...CAP_ACTION_TEXT, display: "flex", flexDirection: "column", gap: 1 }}>
                    <span style={{ fontWeight: 600 }}>{hub.capAsr06Btn}</span>
                    <span style={{ fontSize: 11, color: "var(--muted)" }}>{hub.capAsr06Sub}</span>
                  </span>
                  {qwen3InstallingVariant === "0.6b" ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>
                      {qwen3Progress ? `${qwen3Progress.percent.toFixed(0)}%` : hub.badgeInstalling}
                    </span>
                  ) : asrEngineMode === "qwen3_asr_06b" && asrStatus?.qwen3_06b_present ? (
                    <span style={{ ...ACTIVE_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeActive}</span>
                  ) : asrStatus?.qwen3_06b_present ? (
                    <span style={{ ...READY_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeReady}</span>
                  ) : recommendQwen06 ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeRecommended}</span>
                  ) : (
                    <AppIcon name="download" size={13} style={{ color: "var(--muted)", flexShrink: 0 }} />
                  )}
                </button>
                <button
                  type="button"
                  style={CAP_ACTION_BTN}
                  disabled={qwen3InstallingVariant !== null}
                  onClick={() => void handleQwen3Action("1.7b")}
                >
                  <span style={{ ...CAP_ACTION_TEXT, display: "flex", flexDirection: "column", gap: 1 }}>
                    <span style={{ fontWeight: 600 }}>{hub.capAsr17Btn}</span>
                    <span style={{ fontSize: 11, color: "var(--muted)" }}>{hub.capAsr17Sub}</span>
                  </span>
                  {qwen3InstallingVariant === "1.7b" ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>
                      {qwen3Progress ? `${qwen3Progress.percent.toFixed(0)}%` : hub.badgeInstalling}
                    </span>
                  ) : asrEngineMode === "qwen3_asr_17b" && asrStatus?.qwen3_17b_present ? (
                    <span style={{ ...ACTIVE_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeActive}</span>
                  ) : asrStatus?.qwen3_17b_present ? (
                    <span style={{ ...READY_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeReady}</span>
                  ) : recommendQwen17 ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeRecommended}</span>
                  ) : (
                    <AppIcon name="download" size={13} style={{ color: "var(--muted)", flexShrink: 0 }} />
                  )}
                </button>
                {qwen3InstallingVariant !== null && qwen3Progress && (
                  <div className="wx-progress-track" style={{ height: 4 }}>
                    <div
                      className="wx-progress-fill"
                      style={{ width: `${Math.max(2, qwen3Progress.percent)}%` }}
                    />
                  </div>
                )}
              </div>
            </div>

            {/* Card 3: Deep Rewrite & Meeting Analysis */}
            <div style={CAP_CARD_STYLE}>
              <div>
                <div style={{ display: "flex", alignItems: "center", gap: 7, marginBottom: 4 }}>
                  <AppIcon name="longform" size={15} style={{ color: "var(--accent)", flexShrink: 0 }} />
                  <span style={{ fontSize: 13, fontWeight: 700, color: "var(--text)" }}>
                    {hub.capRewriteTitle}
                  </span>
                </div>
                <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.45 }}>
                  {hub.capRewriteDesc}
                </div>
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                <button
                  type="button"
                  style={CAP_ACTION_BTN}
                  disabled={installing}
                  onClick={() => (has4bInstalled ? onJumpToLocalLlm() : launchLlmTierInstall("4b"))}
                >
                  <span style={{ ...CAP_ACTION_TEXT, display: "flex", flexDirection: "column", gap: 1 }}>
                    <span style={{ fontWeight: 600 }}>{hub.capRewrite4bBtn}</span>
                    <span style={{ fontSize: 11, color: "var(--muted)" }}>{hub.capRewrite4bSub}</span>
                  </span>
                  {has4bInstalled ? (
                    <span style={{ ...(engineSource === "local" ? ACTIVE_PILL : READY_PILL), ...CAP_BADGE_HOLD }}>
                      {engineSource === "local" ? hub.badgeActive : hub.badgeReady}
                    </span>
                  ) : maxLlmTier === "4b" && hardwareTier === "capable_local" ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeRecommended}</span>
                  ) : (
                    <AppIcon name="download" size={13} style={{ color: "var(--muted)", flexShrink: 0 }} />
                  )}
                </button>
                <button
                  type="button"
                  style={CAP_ACTION_BTN}
                  disabled={installing}
                  onClick={() => (has9bInstalled ? onJumpToLocalLlm() : launchLlmTierInstall("9b"))}
                >
                  <span style={{ ...CAP_ACTION_TEXT, display: "flex", flexDirection: "column", gap: 1 }}>
                    <span style={{ fontWeight: 600 }}>{hub.capRewrite9bBtn}</span>
                    <span style={{ fontSize: 11, color: "var(--muted)" }}>{hub.capRewrite9bSub}</span>
                  </span>
                  {has9bInstalled ? (
                    <span style={{ ...(engineSource === "local" ? ACTIVE_PILL : READY_PILL), ...CAP_BADGE_HOLD }}>
                      {engineSource === "local" ? hub.badgeActive : hub.badgeReady}
                    </span>
                  ) : maxLlmTier === "9b" && hardwareTier === "capable_local" ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeRecommended}</span>
                  ) : (
                    <AppIcon name="download" size={13} style={{ color: "var(--muted)", flexShrink: 0 }} />
                  )}
                </button>
              </div>
            </div>

            {/* Card 4: 99 Languages & Online Dual-Track Audio */}
            <div style={CAP_CARD_STYLE}>
              <div>
                <div style={{ display: "flex", alignItems: "center", gap: 7, marginBottom: 4 }}>
                  <AppIcon name="wave" size={15} style={{ color: "var(--accent)", flexShrink: 0 }} />
                  <span style={{ fontSize: 13, fontWeight: 700, color: "var(--text)" }}>
                    {hub.capMultiTitle}
                  </span>
                </div>
                <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.45 }}>
                  {hub.capMultiDesc}
                </div>
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                <button
                  type="button"
                  style={CAP_ACTION_BTN}
                  disabled={whisperInstalling}
                  onClick={() => void handleWhisperAction()}
                >
                  <span style={{ ...CAP_ACTION_TEXT, display: "flex", flexDirection: "column", gap: 1 }}>
                    <span style={{ fontWeight: 600 }}>{hub.capWhisperBtn}</span>
                    <span style={{ fontSize: 11, color: "var(--muted)" }}>{hub.capWhisperSub}</span>
                  </span>
                  {whisperInstalling ? (
                    <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>
                      {whisperProgress ? `${whisperProgress.percent.toFixed(0)}%` : hub.badgeInstalling}
                    </span>
                  ) : asrEngineMode === "whisper_turbo" && whisperStatus?.installed ? (
                    <span style={{ ...ACTIVE_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeActive}</span>
                  ) : whisperStatus?.installed ? (
                    <span style={{ ...READY_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeReady}</span>
                  ) : (
                    <AppIcon name="download" size={13} style={{ color: "var(--muted)", flexShrink: 0 }} />
                  )}
                </button>
                {whisperInstalling && whisperProgress && (
                  <div className="wx-progress-track" style={{ height: 4 }}>
                    <div
                      className="wx-progress-fill"
                      style={{ width: `${Math.max(2, whisperProgress.percent)}%` }}
                    />
                  </div>
                )}

                {isMac ? (
                  <button
                    type="button"
                    style={CAP_ACTION_BTN}
                    disabled={installingVirtualAudio || Boolean(hw?.system_audio?.ready)}
                    onClick={() => void handleInstallVirtualAudio()}
                  >
                    <span style={{ ...CAP_ACTION_TEXT, fontWeight: 600 }}>
                      {hw?.system_audio?.ready
                        ? hub.capDualAudioMacReady
                        : hub.capDualAudioMacInstall}
                    </span>
                    {hw?.system_audio?.ready ? (
                      <span style={{ ...READY_PILL, ...CAP_BADGE_HOLD }}>{hub.badgeReady}</span>
                    ) : (
                      <span style={{ ...REC_PILL, ...CAP_BADGE_HOLD }}>
                        {installingVirtualAudio ? "..." : hub.virtualAudioInstallBtn}
                      </span>
                    )}
                  </button>
                ) : (
                  <div
                    style={{
                      ...CAP_ACTION_BTN,
                      cursor: "default",
                      background: "rgba(16, 185, 129, 0.06)",
                      borderColor: "rgba(16, 185, 129, 0.14)",
                    }}
                  >
                    <span style={{ ...CAP_ACTION_TEXT, fontWeight: 600, color: "#065f46" }}>
                      {hub.capDualAudioWin}
                    </span>
                    <span style={{ ...READY_PILL, ...CAP_BADGE_HOLD }}>✓ {hub.badgeReady}</span>
                  </div>
                )}
                {virtualAudioNotice && (
                  <div style={{ fontSize: 11, color: "var(--muted)", lineHeight: 1.4 }}>
                    {virtualAudioNotice}
                  </div>
                )}
              </div>
            </div>
          </div>
        </div>
        </div>
      </SpringCollapse>
    </div>
  );
}
