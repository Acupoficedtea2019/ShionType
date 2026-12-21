import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import pkg from "../../package.json";
import { AppIcon, SHION_AVATAR, type ShionPoseKey } from "../components/AppIcon";
import { SpringCollapse } from "../components/CollapsibleCard";
import { ShionSprite } from "../components/ShionSprite";
import { formatHotkeyLocalized, getMessages, resolveUiLanguage, UI_LANGUAGE_LIST } from "../i18n";
import { ipc, listenEvent } from "../services/ipc";
import type {
  AppSnapshot,
  DownloadMirror,
  MacosPermissionStatus,
  ResolvedLanguage,
  SetupProgressEvent,
  SetupStepProgress,
  SystemHardwareInfo,
} from "../types";

export interface SetupOnboardingProps {
  snapshot: AppSnapshot;
  systemLang: ResolvedLanguage;
  onComplete: (targetTab: "voice" | "engine", refreshedSnapshot?: AppSnapshot) => void;
}

type OnboardingPhase = "select" | "installing" | "error" | "done";
type HardwareTier = "legacy_cloud_recommended" | "lightweight_cpu" | "capable_local";

const WRITE_CYCLE: readonly ShionPoseKey[] = ["writeA", "writeMid", "writeB"];

function shortGpuLabel(raw: string): string {
  return raw
    .replace(/^NVIDIA\s+GeForce\s+/i, "")
    .replace(/^NVIDIA\s+/i, "")
    .replace(/^AMD\s+Radeon\s+/i, "Radeon ")
    .replace(/\s+Laptop\s+GPU$/i, " Laptop")
    .trim();
}

function shortCpuLabel(raw: string): string {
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

function formatSizeMb(mb: number): string {
  if (mb >= 1000) {
    return `${(mb / 1024).toFixed(1)} GB`;
  }
  return `${Math.round(mb)} MB`;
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

function computeClientWeightedPercent(
  steps: SetupStepProgress[],
  finished: boolean,
  failed: boolean,
): number {
  if (finished && !failed) return 100;
  const weights: Record<string, number> = {
    env: 3,
    llama: 12,
    asr: 15,
    qwen3_06b: 28,
    llm: 34,
    virtual_audio: 5,
    verify: 8,
  };
  const total = steps.reduce((acc, s) => acc + (weights[s.id] ?? 10), 0);
  if (total <= 0) return 0;
  const done = steps.reduce(
    (acc, s) => acc + (weights[s.id] ?? 10) * (Math.max(0, Math.min(100, s.percent)) / 100),
    0,
  );
  return Math.max(0, Math.min(100, (done / total) * 100));
}

export function SetupOnboarding({ snapshot, systemLang, onComplete }: SetupOnboardingProps) {
  const [lang, setLang] = useState<ResolvedLanguage>(() =>
    resolveUiLanguage(snapshot.config.ui_language, systemLang),
  );
  const msg = getMessages(lang);
  const ob = msg.onboarding;
  const wt = msg.workbench;

  const [phase, setPhase] = useState<OnboardingPhase>("select");
  const [hw, setHw] = useState<SystemHardwareInfo | null>(null);
  const [hwLoading, setHwLoading] = useState<boolean>(true);
  const [macPerm, setMacPerm] = useState<MacosPermissionStatus | null>(null);

  const [includeQwen06b, setIncludeQwen06b] = useState<boolean>(true);
  const [includeLlm17b, setIncludeLlm17b] = useState<boolean>(true);
  const defaultsAppliedRef = useRef<boolean>(false);

  const [modelsDir, setModelsDir] = useState<string>(() => snapshot.config.models_root_dir || "");
  const [mirror, setMirror] = useState<DownloadMirror>(
    () =>
      snapshot.config.download_mirror ||
      (resolveUiLanguage(snapshot.config.ui_language, systemLang) === "zh"
        ? "cn_mirror"
        : "github_official"),
  );
  const [customMirrorBase, setCustomMirrorBase] = useState<string>(
    () => snapshot.config.custom_mirror_base || "",
  );
  const [storageOpen, setStorageOpen] = useState<boolean>(false);
  const [startError, setStartError] = useState<string>("");

  const [progress, setProgress] = useState<SetupProgressEvent | null>(null);
  const [latestSnapshot, setLatestSnapshot] = useState<AppSnapshot>(snapshot);
  const [spriteFrame, setSpriteFrame] = useState<number>(0);
  const lastLaunchRef = useRef<(() => void) | null>(null);
  const installedStackRef = useRef<{ qwen06b: boolean; llm17b: boolean }>({
    qwen06b: true,
    llm17b: true,
  });

  const isMac = hw?.os === "macos" || /Mac/i.test(navigator.userAgent);

  const refreshMacPerm = useCallback(async () => {
    try {
      const st = await ipc.checkMacosPermissions(false);
      setMacPerm(st);
    } catch {
      // Ignore on non-macOS or early probe failure.
    }
  }, []);

  useEffect(() => {
    let active = true;
    void ipc
      .detectSystemHardware()
      .then((info) => {
        if (!active) return;
        setHw(info);
        setModelsDir((prev) => prev || info.default_models_dir);
        if (!defaultsAppliedRef.current) {
          defaultsAppliedRef.current = true;
          const tier: HardwareTier = info.hardware_tier ?? "capable_local";
          if (tier === "capable_local") {
            setIncludeQwen06b(true);
            setIncludeLlm17b(true);
          } else {
            setIncludeQwen06b(false);
            setIncludeLlm17b(false);
          }
        }
        if (info.os === "macos") {
          void refreshMacPerm();
        }
      })
      .catch(() => {
        // Keep safe defaults if hardware probe fails.
      })
      .finally(() => {
        if (active) setHwLoading(false);
      });

    return () => {
      active = false;
    };
  }, [refreshMacPerm]);

  useEffect(() => {
    const unlisten = listenEvent("setup-progress", (payload) => {
      setProgress(payload);
      if (payload.finished) {
        if (payload.failed) {
          setPhase("error");
        } else {
          setPhase("done");
          void ipc
            .getSnapshot()
            .then((fresh) => {
              setLatestSnapshot(fresh);
            })
            .catch(() => {});
          if (isMac) {
            void refreshMacPerm();
          }
        }
      }
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [isMac, refreshMacPerm]);

  useEffect(() => {
    if (phase !== "installing") return;
    const timer = window.setInterval(() => {
      setSpriteFrame((prev) => (prev + 1) % WRITE_CYCLE.length);
    }, 680);
    return () => window.clearInterval(timer);
  }, [phase]);

  const needRuntime = includeQwen06b || includeLlm17b;
  const baseMb = needRuntime ? 310 : 230;
  const totalEstMb = baseMb + (includeQwen06b ? 950 : 0) + (includeLlm17b ? 1500 : 0);

  const hardwareTier: HardwareTier = hw?.hardware_tier ?? "capable_local";
  const hardwareSummary = useMemo(() => {
    if (!hw) return hwLoading ? ob.hwDetecting : ob.hwUnknown;
    const parts: string[] = [];
    if (hw.best_gpu_name) {
      parts.push(shortGpuLabel(hw.best_gpu_name));
    } else if (hw.snapdragon_chipset) {
      parts.push(hw.snapdragon_chipset);
    } else if (hw.cpu_name) {
      parts.push(shortCpuLabel(hw.cpu_name));
    }
    if ((hw.best_gpu_vram_gb ?? 0) >= 1) {
      parts.push(`${Math.round(hw.best_gpu_vram_gb ?? 0)} GB`);
    } else if (hw.total_ram_gb >= 1) {
      parts.push(`${Math.round(hw.total_ram_gb)} GB RAM`);
    }
    return parts.join(" · ") || ob.hwUnknown;
  }, [hw, hwLoading, ob.hwDetecting, ob.hwUnknown]);

  const tierPillLabel =
    hardwareTier === "capable_local"
      ? ob.tierCapable
      : hardwareTier === "lightweight_cpu"
        ? ob.tierLight
        : ob.tierLegacy;

  const showAdvisory =
    Boolean(hw?.legacy_hw_warning) ||
    (hardwareTier !== "capable_local" && (includeQwen06b || includeLlm17b));
  const advisoryText = hw?.legacy_hw_warning ? ob.advisoryLegacy : ob.advisoryLightChecked;

  const mirrorLabel =
    mirror === "cn_mirror"
      ? ob.mirrorCn
      : mirror === "github_official"
        ? ob.mirrorGithub
        : mirror === "custom"
          ? ob.mirrorCustom
          : ob.mirrorOffline;

  const handleSelectLanguage = async (next: ResolvedLanguage) => {
    setLang(next);
    try {
      const updated = await ipc.updateConfig({
        ...latestSnapshot.config,
        ui_language: next,
      });
      setLatestSnapshot(updated);
    } catch {
      // Keep UI switch instant even if IPC write fails.
    }
  };

  const launchInstall = async (options: {
    overrideDir?: string;
    overrideMirror?: DownloadMirror;
    useQwen06b: boolean;
    useLlm17b: boolean;
    paraformerOnlyAsr: boolean;
  }) => {
    const targetDir = (options.overrideDir ?? modelsDir).trim() || hw?.default_models_dir || "";
    if (!targetDir) {
      setStartError(ob.errEmptyDir);
      return;
    }
    const targetMirror = options.overrideMirror ?? mirror;
    const withRuntime = options.useQwen06b || options.useLlm17b;
    const effectiveBackend = withRuntime ? (hw?.recommended_backend ?? "cpu") : "cpu";

    installedStackRef.current = {
      qwen06b: options.useQwen06b,
      llm17b: options.useLlm17b,
    };
    lastLaunchRef.current = () => {
      void launchInstall(options);
    };

    const steps: SetupStepProgress[] = [
      makeStep("env", ob.stepEnvTitle, ob.statusActive),
    ];
    if (withRuntime) {
      steps.push(makeStep("llama", ob.stepRuntimeTitle, ob.statusPending));
    }
    steps.push(
      makeStep(
        "asr",
        options.paraformerOnlyAsr ? ob.stepBaseAsrOnlyTitle : ob.stepBaseAsrDualTitle,
        ob.statusPending,
      ),
    );
    if (options.useQwen06b) {
      steps.push(makeStep("qwen3_06b", ob.qwen06Title, ob.statusPending));
    }
    if (options.useLlm17b) {
      steps.push(makeStep("llm", ob.llm17Title, ob.statusPending));
    }
    steps.push(makeStep("verify", ob.stepVerifyTitle, ob.statusPending));

    setStartError("");
    setPhase("installing");
    setProgress({
      overall_percent: 2,
      current_step_id: "env",
      steps,
      finished: false,
      failed: false,
      error_message: null,
    });

    try {
      await ipc.startSetupInstall({
        models_dir: targetDir,
        tier: "2b",
        backend: effectiveBackend,
        mirror: targetMirror,
        custom_mirror_base: customMirrorBase.trim(),
        engine_source: "local",
        install_virtual_audio: false,
        asr_only: !options.useLlm17b,
        paraformer_only_asr: options.paraformerOnlyAsr,
        include_qwen3_asr_06b: options.useQwen06b,
      });
    } catch (err) {
      setStartError(String(err));
      setPhase("select");
      setProgress(null);
    }
  };

  const handleReuseExisting = () => {
    if (!hw?.existing_models_dir) return;
    setModelsDir(hw.existing_models_dir);
    setMirror("local_offline");
    void launchInstall({
      overrideDir: hw.existing_models_dir,
      overrideMirror: "local_offline",
      useQwen06b: false,
      useLlm17b: true,
      paraformerOnlyAsr: false,
    });
  };

  const activeStep = useMemo(() => {
    if (!progress) return null;
    return (
      progress.steps.find((s) => s.id === progress.current_step_id) ??
      progress.steps.find((s) => s.status === "active") ??
      progress.steps.find((s) => s.status === "error") ??
      progress.steps[0] ??
      null
    );
  }, [progress]);

  const overallPercent = useMemo(() => {
    if (!progress) return 0;
    if (progress.overall_percent > 0 || progress.finished) {
      return Math.round(Math.max(0, Math.min(100, progress.overall_percent)));
    }
    return Math.round(
      computeClientWeightedPercent(progress.steps, progress.finished, progress.failed),
    );
  }, [progress]);

  const activeSpritePose: ShionPoseKey =
    phase === "error"
      ? "confused"
      : phase === "done"
        ? "success"
        : progress?.current_step_id === "verify"
          ? "think"
          : WRITE_CYCLE[spriteFrame];

  const holdHotkeyLabel = formatHotkeyLocalized(
    latestSnapshot.config.quick_hotkey,
    lang,
    isMac,
  );

  const macMicOk = macPerm?.microphone_status === "authorized";
  const macAxOk = Boolean(macPerm?.accessibility_trusted);
  const macInputOk = Boolean(macPerm?.input_monitoring_granted);

  return (
    <div className="wx-shell onboard-shell">
      <div className="wx-titlebar onboard-titlebar" data-tauri-drag-region>
        <div className="onboard-brand" data-tauri-drag-region>
          <img src={SHION_AVATAR} alt="ShionType" className="wx-brand-avatar" data-tauri-drag-region />
          <span className="wx-brand-name" data-tauri-drag-region>
            ShionType
          </span>
          <span className="wx-version-badge" data-tauri-drag-region>
            v{pkg.displayVersion}
          </span>
        </div>
        <div className="onboard-win-controls">
          <select
            className="onboard-lang-select"
            aria-label={wt.appearance.uiLangTitle}
            value={lang}
            onChange={(e) => void handleSelectLanguage(e.target.value as ResolvedLanguage)}
          >
            {UI_LANGUAGE_LIST.map((opt) => (
              <option key={opt.code} value={opt.code}>
                {opt.label}
              </option>
            ))}
          </select>
          <button
            type="button"
            className="wx-win-btn"
            aria-label={ob.btnMinimizeAria}
            onClick={() => void ipc.minimizeMainWindow().catch(() => {})}
          >
            <AppIcon name="minimize" size={13} />
          </button>
          <button
            type="button"
            className="wx-win-btn close"
            aria-label={ob.btnCloseAria}
            onClick={() => void ipc.hideMainWindow().catch(() => window.close())}
          >
            <AppIcon name="close" size={13} />
          </button>
        </div>
      </div>

      <div className="onboard-scroll">
        <div className="onboard-stage">
          {phase === "select" && (
            <>
              <section className="onboard-hero">
                <div className="onboard-hero-left">
                  <h1 className="onboard-hero-title">{ob.welcomeTitle}</h1>
                  <p className="onboard-hero-desc">{ob.welcomeSubtitle}</p>
                  <div className="onboard-hero-pills">
                    <span className="onboard-hw-pill">
                      <AppIcon name="engine" size={13} />
                      <span>{hardwareSummary}</span>
                    </span>
                    <span className={`onboard-tier-pill tier-${hardwareTier}`}>
                      {tierPillLabel}
                    </span>
                    {hw?.existing_models_dir && (
                      <button
                        type="button"
                        className="onboard-reuse-btn"
                        onClick={handleReuseExisting}
                      >
                        {ob.reuseExistingBtn}
                      </button>
                    )}
                  </div>
                </div>
                <div className="onboard-hero-mascot" aria-hidden="true">
                  <ShionSprite pose="faceLeft" size={104} steady />
                </div>
              </section>

              <section className="wx-card onboard-components-card">
                <div className="onboard-card-head">
                  <div className="onboard-card-head-left">
                    <span className="onboard-card-title">{ob.compSectionTitle}</span>
                    <span className="onboard-card-hint">{ob.compSectionHint}</span>
                  </div>
                  <span className="onboard-est-pill">
                    {ob.estSizeFormat(ob.estTotalPrefix, formatSizeMb(totalEstMb))}
                  </span>
                </div>

                <div className="onboard-comp-list">
                  <div className="onboard-comp-row is-selected is-locked">
                    <span className="onboard-check is-checked is-locked" aria-hidden="true">
                      <AppIcon name="check" size={12} />
                    </span>
                    <div className="onboard-comp-body">
                      <div className="onboard-comp-top">
                        <span className="onboard-comp-title">{ob.baseTitle}</span>
                        <span className="onboard-tag required">{ob.pillRequired}</span>
                      </div>
                      <p className="onboard-comp-desc">
                        {needRuntime ? ob.baseDescWithRuntime : ob.baseDescAsrOnly}
                      </p>
                    </div>
                    <span className="onboard-comp-size">~{baseMb} MB</span>
                  </div>

                  <button
                    type="button"
                    className={`onboard-comp-row${includeQwen06b ? " is-selected" : ""}`}
                    aria-pressed={includeQwen06b}
                    onClick={() => setIncludeQwen06b((prev) => !prev)}
                  >
                    <span className={`onboard-check${includeQwen06b ? " is-checked" : ""}`} aria-hidden="true">
                      {includeQwen06b && <AppIcon name="check" size={12} />}
                    </span>
                    <div className="onboard-comp-body">
                      <div className="onboard-comp-top">
                        <span className="onboard-comp-title">{ob.qwen06Title}</span>
                        {hardwareTier === "capable_local" && (
                          <span className="onboard-tag rec">{ob.pillRecommended}</span>
                        )}
                      </div>
                      <p className="onboard-comp-desc">{ob.qwen06Desc}</p>
                    </div>
                    <span className="onboard-comp-size">~950 MB</span>
                  </button>

                  <button
                    type="button"
                    className={`onboard-comp-row${includeLlm17b ? " is-selected" : ""}`}
                    aria-pressed={includeLlm17b}
                    onClick={() => setIncludeLlm17b((prev) => !prev)}
                  >
                    <span className={`onboard-check${includeLlm17b ? " is-checked" : ""}`} aria-hidden="true">
                      {includeLlm17b && <AppIcon name="check" size={12} />}
                    </span>
                    <div className="onboard-comp-body">
                      <div className="onboard-comp-top">
                        <span className="onboard-comp-title">{ob.llm17Title}</span>
                        {hardwareTier === "capable_local" && (
                          <span className="onboard-tag rec">{ob.pillRecommended}</span>
                        )}
                      </div>
                      <p className="onboard-comp-desc">{ob.llm17Desc}</p>
                    </div>
                    <span className="onboard-comp-size">~1.5 GB</span>
                  </button>
                </div>

                {showAdvisory && (
                  <div className="onboard-advisory">
                    <AppIcon name="alert" size={14} />
                    <span>{advisoryText}</span>
                  </div>
                )}
              </section>

              <section className="wx-card wx-collapsible-card onboard-storage-card">
                <button
                  type="button"
                  className="onboard-storage-head"
                  aria-expanded={storageOpen}
                  onClick={() => setStorageOpen((prev) => !prev)}
                >
                  <div className="onboard-storage-summary">
                    <AppIcon name="folder" size={15} />
                    <span className="onboard-storage-title">{ob.storageTitle}</span>
                    <span className="onboard-storage-meta" title={modelsDir}>
                      {modelsDir || hw?.default_models_dir || "—"}
                    </span>
                    <span className="onboard-mirror-pill">{mirrorLabel}</span>
                  </div>
                  <span className="onboard-storage-toggle">
                    {storageOpen ? ob.storageHideBtn : ob.storageEditBtn}
                  </span>
                </button>

                <SpringCollapse open={storageOpen}>
                  <div className="onboard-storage-body">
                    <div className="onboard-field">
                      <label className="onboard-field-label" htmlFor="onboard-models-dir">
                        {ob.storagePathLabel}
                      </label>
                      <input
                        id="onboard-models-dir"
                        type="text"
                        className="wx-input onboard-input"
                        value={modelsDir}
                        onChange={(e) => setModelsDir(e.target.value)}
                      />
                      {hw && hw.drives.length > 0 && (
                        <div className="onboard-drive-pills">
                          {hw.drives.slice(0, 4).map((drive) => {
                            const target =
                              hw.os === "macos"
                                ? `${drive.root === "/" ? hw.default_models_dir : `${drive.root}/ShionType/models`}`
                                : `${drive.root.replace(/\\+$/, "")}\\ShionType\\models`;
                            const active = modelsDir.trim().toLowerCase() === target.toLowerCase();
                            return (
                              <button
                                key={drive.root}
                                type="button"
                                className={`onboard-chip-btn${active ? " active" : ""}`}
                                onClick={() => setModelsDir(target)}
                              >
                                {drive.name} ({Math.round(drive.free_gb)} GB)
                              </button>
                            );
                          })}
                        </div>
                      )}
                    </div>

                    <div className="onboard-field">
                      <span className="onboard-field-label">{ob.storageMirrorLabel}</span>
                      <div className="onboard-mirror-group">
                        {(
                          [
                            ["cn_mirror", ob.mirrorCn],
                            ["github_official", ob.mirrorGithub],
                            ["custom", ob.mirrorCustom],
                            ["local_offline", ob.mirrorOffline],
                          ] as Array<[DownloadMirror, string]>
                        ).map(([val, label]) => (
                          <button
                            key={val}
                            type="button"
                            className={`onboard-chip-btn${mirror === val ? " active" : ""}`}
                            onClick={() => setMirror(val)}
                          >
                            {label}
                          </button>
                        ))}
                      </div>
                      {mirror === "custom" && (
                        <input
                          type="text"
                          className="wx-input onboard-input"
                          placeholder={ob.customMirrorPlaceholder}
                          value={customMirrorBase}
                          onChange={(e) => setCustomMirrorBase(e.target.value)}
                        />
                      )}
                    </div>
                  </div>
                </SpringCollapse>
              </section>

              {startError && <div className="onboard-error-inline">{startError}</div>}

              <div className="onboard-footer">
                <div className="onboard-footer-links">
                  <button
                    type="button"
                    className="onboard-link-btn"
                    onClick={() => onComplete("engine", latestSnapshot)}
                  >
                    {ob.btnUseCloud}
                  </button>
                  <button
                    type="button"
                    className="onboard-link-btn subtle"
                    onClick={() => onComplete("voice", latestSnapshot)}
                  >
                    {ob.btnSkip}
                  </button>
                </div>
                <button
                  type="button"
                  className="wx-btn primary onboard-primary-cta"
                  onClick={() =>
                    void launchInstall({
                      useQwen06b: includeQwen06b,
                      useLlm17b: includeLlm17b,
                      paraformerOnlyAsr: true,
                    })
                  }
                >
                  <AppIcon name="download" size={15} />
                  <span>
                    {ob.btnInstallPrefix}
                    {ob.ctaSizeFormat(ob.estTotalPrefix, formatSizeMb(totalEstMb))}
                  </span>
                </button>
              </div>
            </>
          )}

          {(phase === "installing" || phase === "error") && progress && (
            <>
              <section className={`onboard-hero${phase === "error" ? " is-error" : ""}`}>
                <div className="onboard-hero-left onboard-progress-left">
                  <h1 className="onboard-hero-title">
                    {phase === "error" ? ob.errorTitle : ob.installingTitle}
                  </h1>
                  <p className="onboard-hero-desc">
                    {phase === "error"
                      ? ob.errorSubtitle
                      : progress.current_step_id === "verify"
                        ? ob.verifyingSubtitle
                        : activeStep?.detail || ob.installingSubtitle}
                  </p>

                  <div className="onboard-master-bar-wrap">
                    <div className="onboard-master-bar-head">
                      <span className="onboard-master-pct">{overallPercent}%</span>
                      <div className="onboard-telemetry">
                        {phase === "installing" && activeStep && activeStep.speed_mb_s > 0.05 && (
                          <span className="onboard-telemetry-pill">
                            {activeStep.speed_mb_s.toFixed(1)} MB/s
                          </span>
                        )}
                        {activeStep && activeStep.total_mb > 0 && (
                          <span className="onboard-telemetry-pill">
                            {activeStep.downloaded_mb.toFixed(0)} / {activeStep.total_mb.toFixed(0)} MB
                          </span>
                        )}
                      </div>
                    </div>
                    <div
                      className="onboard-master-track"
                      role="progressbar"
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-valuenow={overallPercent}
                    >
                      <div
                        className={`onboard-master-fill${phase === "installing" ? " is-live" : ""}${
                          phase === "error" ? " is-error" : ""
                        }`}
                        style={{ width: `${Math.max(phase === "error" ? 4 : 3, overallPercent)}%` }}
                      />
                    </div>
                  </div>
                </div>
                <div className="onboard-hero-mascot" aria-hidden="true">
                  <ShionSprite pose={activeSpritePose} size={104} steady={phase === "error"} />
                </div>
              </section>

              <section className="wx-card onboard-stepper-card">
                <div className="onboard-stepper-list">
                  {progress.steps.map((step, idx) => {
                    const statusLabel =
                      step.status === "done"
                        ? ob.statusDone
                        : step.status === "active"
                          ? `${Math.round(step.percent)}%`
                          : step.status === "error"
                            ? ob.statusError
                            : ob.statusPending;
                    return (
                      <div key={step.id} className={`onboard-step-row is-${step.status}`}>
                        <span className={`onboard-step-orb is-${step.status}`} aria-hidden="true">
                          {step.status === "done" ? (
                            <AppIcon name="check" size={12} />
                          ) : step.status === "error" ? (
                            "!"
                          ) : (
                            idx + 1
                          )}
                        </span>
                        <div className="onboard-step-body">
                          <div className="onboard-step-top">
                            <span className="onboard-step-title">{step.title}</span>
                            <span className={`onboard-step-badge is-${step.status}`}>
                              {statusLabel}
                            </span>
                          </div>
                          <div className="onboard-step-detail">{step.detail}</div>
                          {step.status === "active" && (
                            <div className="onboard-step-mini-track">
                              <div
                                className="onboard-step-mini-fill"
                                style={{ width: `${Math.max(4, Math.min(100, step.percent))}%` }}
                              />
                            </div>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </section>

              {phase === "error" && progress.error_message && (
                <div className="onboard-error-inline">{progress.error_message}</div>
              )}

              <div className="onboard-footer">
                <span className="onboard-footer-note">{ob.installingFooterHint}</span>
                <div className="onboard-footer-actions">
                  {phase === "installing" ? (
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={() => void ipc.cancelSetupInstall().catch(() => {})}
                    >
                      {ob.btnCancel}
                    </button>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="wx-btn"
                        onClick={() => {
                          setPhase("select");
                          setProgress(null);
                        }}
                      >
                        {ob.btnBack}
                      </button>
                      <button
                        type="button"
                        className="wx-btn primary"
                        onClick={() => lastLaunchRef.current?.()}
                      >
                        {ob.btnRetry}
                      </button>
                    </>
                  )}
                </div>
              </div>
            </>
          )}

          {phase === "done" && (
            <>
              <section className="onboard-hero is-done">
                <div className="onboard-hero-left">
                  <span className="onboard-done-pill">
                    <AppIcon name="check" size={13} />
                    <span>{ob.doneBadge}</span>
                  </span>
                  <h1 className="onboard-hero-title">{ob.doneTitle}</h1>
                  <p className="onboard-hero-desc">{ob.doneSubtitle}</p>
                </div>
                <div className="onboard-hero-mascot" aria-hidden="true">
                  <ShionSprite pose="success" size={108} steady />
                </div>
              </section>

              <section className="wx-card onboard-ready-card">
                <div className="onboard-ready-row">
                  <span className="onboard-ready-icon">
                    <AppIcon name="voice" size={16} />
                  </span>
                  <div className="onboard-ready-text">
                    <div className="onboard-ready-title">{ob.doneRowAsrTitle}</div>
                    <div className="onboard-ready-desc">
                      {installedStackRef.current.qwen06b ? ob.doneRowAsrQwen : ob.doneRowAsrPara}
                    </div>
                  </div>
                  <span className="onboard-step-badge is-done">{ob.statusDone}</span>
                </div>

                <div className="onboard-ready-row">
                  <span className="onboard-ready-icon">
                    <AppIcon name="spark" size={16} />
                  </span>
                  <div className="onboard-ready-text">
                    <div className="onboard-ready-title">{ob.doneRowLlmTitle}</div>
                    <div className="onboard-ready-desc">
                      {installedStackRef.current.llm17b ? ob.doneRowLlmOn : ob.doneRowLlmOff}
                    </div>
                  </div>
                  <span
                    className={`onboard-step-badge ${installedStackRef.current.llm17b ? "is-done" : "is-pending"}`}
                  >
                    {installedStackRef.current.llm17b ? ob.statusDone : ob.optionalBadge}
                  </span>
                </div>

                <div className="onboard-ready-row">
                  <span className="onboard-ready-icon">
                    <AppIcon name="keyboard" size={16} />
                  </span>
                  <div className="onboard-ready-text">
                    <div className="onboard-ready-title">{ob.doneRowHotkeyTitle}</div>
                    <div className="onboard-ready-desc">{ob.doneRowHotkeyDesc(holdHotkeyLabel)}</div>
                  </div>
                  <span className="onboard-hotkey-kbd">{holdHotkeyLabel}</span>
                </div>

                {macPerm?.is_macos && (
                  <div className="onboard-mac-perm-strip">
                    <div className="onboard-mac-perm-head">
                      <span>{ob.macPermHeading}</span>
                      <button
                        type="button"
                        className="onboard-link-btn subtle"
                        onClick={() => void refreshMacPerm()}
                      >
                        {wt.voice.macPermRecheck}
                      </button>
                    </div>
                    <div className="onboard-mac-perm-pills">
                      {(
                        [
                          ["mic", msg.setup.macMic, macMicOk],
                          ["accessibility", msg.setup.macAccessibility, macAxOk],
                          ["input", msg.setup.macInputMonitoring, macInputOk],
                        ] as const
                      ).map(([kind, label, ok]) => (
                        <button
                          key={kind}
                          type="button"
                          className={`onboard-mac-chip${ok ? " is-ok" : ""}`}
                          onClick={() => {
                            if (!ok) {
                              void ipc.openMacosPrivacySettings(kind);
                              window.setTimeout(() => void refreshMacPerm(), 650);
                            }
                          }}
                        >
                          <span>{ok ? "✓" : "•"}</span>
                          <span>{label}</span>
                        </button>
                      ))}
                    </div>
                  </div>
                )}
              </section>

              <div className="onboard-footer onboard-footer-end">
                <button
                  type="button"
                  className="wx-btn primary onboard-primary-cta"
                  onClick={() => onComplete("voice", latestSnapshot)}
                >
                  <span>{ob.btnStartUsing}</span>
                  <AppIcon name="next" size={15} />
                </button>
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
