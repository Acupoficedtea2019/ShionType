import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { AppIcon, SHION_AVATAR } from "../components/AppIcon";
import { PinVaultModal } from "../components/PinVaultModal";
import { CloudConsentModal, NavIcon, type NavTab } from "../components/WorkbenchControls";
import { AppearanceTab } from "../features/appearance/AppearanceTab";
import { EngineTab } from "../features/engine/EngineTab";
import { GlossaryTab } from "../features/glossary/GlossaryTab";
import { HistoryTab } from "../features/history/HistoryTab";
import { PromptsTab } from "../features/prompts/PromptsTab";
import { VoiceTab } from "../features/voice/VoiceTab";
import { ipc } from "../services/ipc";
import { AppStoreProvider, useAppStore } from "../stores/appStore";
import pkg from "../../package.json";
import type { ResolvedLanguage } from "../types";

function WorkbenchShell() {
  const {
    tab,
    navigateToTab,
    wt,
    snapshot,
    notice,
    vaultStatus,
    pinModalMode,
    setPinModalMode,
    lockVaultNow,
    handleVaultSuccess,
    handleVaultWiped,
    isCloudEngine,
    llmOnline,
    localLlmAction,
    localLlmBanner,
    engineDotClass,
    isMeetingRecording,
    isMeetingProcessing,
    cloudConsentOpen,
    cloudConsentCountdown,
    cloudConsentHotwords,
    setCloudConsentHotwords,
    cancelCloudConsent,
    confirmCloudConsent,
  } = useAppStore();

  const shellRef = useRef<HTMLDivElement | null>(null);
  const [privacyPopoverOpen, setPrivacyPopoverOpen] = useState<boolean>(false);
  const privacyPopoverRef = useRef<HTMLDivElement | null>(null);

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

  const navItems: Array<{ id: NavTab; label: string }> = [
    { id: "voice", label: wt.nav.voice },
    { id: "engine", label: wt.nav.engine },
    { id: "logs", label: wt.nav.logs },
    { id: "snippets", label: wt.nav.snippets },
    { id: "prompts", label: wt.nav.prompts },
  ];

  const navTrackRef = useRef<HTMLDivElement | null>(null);
  const navBtnRefs = useRef<Partial<Record<NavTab, HTMLButtonElement | null>>>({});
  const pillInitializedRef = useRef<boolean>(false);
  const prevPillYRef = useRef<number | null>(null);
  const prevTabRef = useRef<NavTab>(tab);
  const morphTimerRef = useRef<number | null>(null);
  const morphRafRef = useRef<number | null>(null);
  const readyRafRef = useRef<number | null>(null);

  const [pillState, setPillState] = useState<{
    y: number;
    h: number;
    visible: boolean;
    ready: boolean;
  }>({ y: 0, h: 40, visible: false, ready: false });
  const [pillMorphing, setPillMorphing] = useState<boolean>(false);
  const pillMorphingRef = useRef<boolean>(false);
  pillMorphingRef.current = pillMorphing;

  const triggerLiquidMorph = useCallback(() => {
    if (morphTimerRef.current !== null) {
      window.clearTimeout(morphTimerRef.current);
      morphTimerRef.current = null;
    }
    if (morphRafRef.current !== null) {
      window.cancelAnimationFrame(morphRafRef.current);
      morphRafRef.current = null;
    }

    const startMorph = () => {
      setPillMorphing(true);
      morphTimerRef.current = window.setTimeout(() => {
        setPillMorphing(false);
        morphTimerRef.current = null;
      }, 340);
    };

    if (pillMorphingRef.current) {
      setPillMorphing(false);
      morphRafRef.current = window.requestAnimationFrame(() => {
        morphRafRef.current = null;
        startMorph();
      });
    } else {
      startMorph();
    }
  }, []);

  const measureLiquidPill = useCallback(
    (targetTab: NavTab, allowMorph: boolean) => {
      const btn = navBtnRefs.current[targetTab];
      if (!btn) {
        setPillState((prev) => ({
          ...prev,
          visible: false,
          ready: pillInitializedRef.current,
        }));
        prevPillYRef.current = null;
        return;
      }

      const nextY = btn.offsetTop;
      const nextH = btn.offsetHeight;
      const prevY = prevPillYRef.current;
      const isFirst = !pillInitializedRef.current;

      setPillState((prev) => ({
        y: nextY,
        h: nextH,
        visible: true,
        ready: isFirst ? false : prev.ready || true,
      }));

      if (isFirst) {
        pillInitializedRef.current = true;
        if (readyRafRef.current !== null) {
          window.cancelAnimationFrame(readyRafRef.current);
        }
        readyRafRef.current = window.requestAnimationFrame(() => {
          readyRafRef.current = null;
          setPillState((prev) => (prev.ready ? prev : { ...prev, ready: true }));
        });
      } else if (allowMorph && prevY !== null && Math.abs(prevY - nextY) > 1) {
        triggerLiquidMorph();
      }

      prevPillYRef.current = nextY;
    },
    [triggerLiquidMorph],
  );

  useLayoutEffect(() => {
    const tabChanged = prevTabRef.current !== tab;
    prevTabRef.current = tab;
    measureLiquidPill(tab, tabChanged);
  }, [tab, measureLiquidPill]);

  useEffect(() => {
    const track = navTrackRef.current;
    if (!track || typeof ResizeObserver === "undefined") return;

    const ro = new ResizeObserver(() => {
      measureLiquidPill(prevTabRef.current, false);
    });
    ro.observe(track);
    Object.values(navBtnRefs.current).forEach((el) => {
      if (el) ro.observe(el);
    });

    return () => {
      ro.disconnect();
    };
  }, [measureLiquidPill, wt.nav]);

  useEffect(() => {
    return () => {
      if (morphTimerRef.current !== null) window.clearTimeout(morphTimerRef.current);
      if (morphRafRef.current !== null) window.cancelAnimationFrame(morphRafRef.current);
      if (readyRafRef.current !== null) window.cancelAnimationFrame(readyRafRef.current);
    };
  }, []);

  return (
    <div className="wx-shell" ref={shellRef}>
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
          <div className="wx-nav-track" ref={navTrackRef}>
            <div
              className={`wx-liquid-pill${pillState.ready ? "" : " is-instant"}${
                pillState.visible ? "" : " is-hidden"
              }${pillMorphing ? " is-morphing" : ""}`}
              style={{
                transform: `translate3d(0, ${pillState.y}px, 0)`,
                height: `${pillState.h}px`,
              }}
              aria-hidden="true"
            >
              <span className="wx-liquid-pill-glass" />
            </div>
            {navItems.map((item) => (
              <button
                key={item.id}
                ref={(el) => {
                  navBtnRefs.current[item.id] = el;
                }}
                type="button"
                className={`wx-nav-item ${tab === item.id ? "active" : ""}`}
                onClick={() => navigateToTab(item.id)}
              >
                <NavIcon tab={item.id} />
                <span className="wx-nav-label">{item.label}</span>
                {item.id === "voice" && (isMeetingRecording || isMeetingProcessing) && (
                  <span className={`wx-status-dot ${isMeetingRecording ? "err" : "warn"}`} />
                )}
                {item.id === "engine" && tab !== "engine" && (
                  <span className={`wx-status-dot ${engineDotClass}`} />
                )}
              </button>
            ))}
          </div>
        </nav>

        <div className="wx-sidefoot">
          <button
            type="button"
            className={`wx-nav-item ${tab === "settings" ? "active wx-settings-glass" : ""}`}
            onClick={() => navigateToTab("settings")}
          >
            <NavIcon tab="settings" />
            <span className="wx-nav-label">{wt.nav.settings}</span>
          </button>
          <div className="wx-sidefoot-divider" />
          <div className={`wx-sidefoot-status ${localLlmBanner ? `tone-${localLlmBanner.tone}` : ""}`}>
            <span
              className={`wx-led ${
                localLlmBanner
                  ? localLlmBanner.tone === "warn"
                    ? "warn"
                    : localLlmBanner.tone === "err" || localLlmBanner.tone === "off"
                      ? "red"
                      : ""
                  : isCloudEngine
                    ? llmOnline
                      ? ""
                      : "red"
                    : llmOnline
                      ? ""
                      : localLlmAction || snapshot?.llm_server_running
                        ? "warn"
                        : "red"
              }`}
            />
            <span className="wx-sidefoot-status-text">
              {localLlmBanner
                ? localLlmBanner.text
                : isCloudEngine
                  ? llmOnline
                    ? wt.nav.statusCloudReady
                    : wt.nav.statusStandby
                  : llmOnline
                    ? wt.nav.statusLocalRunning
                    : localLlmAction === "starting" || snapshot?.llm_server_running
                      ? wt.engine.bottomStatusStarting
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
                          lockVaultNow();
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
            title={
              snapshot?.build_info
                ? `ShionType v${pkg.displayVersion || pkg.version} (${snapshot.build_info.git_commit_sha} · ${snapshot.build_info.build_time_utc} · ${snapshot.build_info.signing_mode})`
                : `ShionType v${pkg.displayVersion || pkg.version}`
            }
          >
            v{pkg.displayVersion || pkg.version}
          </span>
          <button
            type="button"
            className="wx-win-btn"
            aria-label={wt.winMinimize}
            onClick={() => void ipc.minimizeMainWindow()}
          >
            <AppIcon name="minimize" size={13} />
          </button>
          <button
            type="button"
            className="wx-win-btn close"
            aria-label={wt.winHideToTray}
            title={wt.winHideTooltip}
            onClick={() => void ipc.hideMainWindow()}
          >
            <AppIcon name="close" size={13} />
          </button>
        </div>

        <div className="wx-scroll">
          <div className="wx-container">
            {tab === "voice" && <VoiceTab />}
            {tab === "snippets" && <GlossaryTab />}
            {tab === "settings" && <AppearanceTab />}
            {tab === "logs" && <HistoryTab shellEl={shellRef.current} />}
            {tab === "engine" && <EngineTab />}
            {tab === "prompts" && <PromptsTab />}
          </div>
        </div>
      </div>

      <PinVaultModal
        open={pinModalMode !== null}
        mode={pinModalMode ?? "unlock"}
        vaultStatus={vaultStatus}
        copy={wt.vault}
        onClose={() => setPinModalMode(null)}
        onSuccess={handleVaultSuccess}
        onWiped={handleVaultWiped}
      />

      <CloudConsentModal
        open={cloudConsentOpen}
        countdown={cloudConsentCountdown}
        hotwordsAuthorized={cloudConsentHotwords}
        onToggleHotwords={setCloudConsentHotwords}
        onCancel={cancelCloudConsent}
        onConfirm={() => void confirmCloudConsent()}
        copy={wt.cloudConsent}
      />

      {notice && <div className="wx-toast">{notice}</div>}
    </div>
  );
}

export function MainWorkbench({
  systemLang,
  initialTab,
}: {
  systemLang: ResolvedLanguage;
  initialTab?: NavTab;
}) {
  return (
    <AppStoreProvider systemLang={systemLang} initialTab={initialTab}>
      <WorkbenchShell />
    </AppStoreProvider>
  );
}
