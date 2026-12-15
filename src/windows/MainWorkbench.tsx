import { useEffect, useRef, useState } from "react";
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
import type { EngineSource, ResolvedLanguage } from "../types";

function WorkbenchShell({
  onOpenSetupWizard,
}: {
  onOpenSetupWizard?: (initialMode?: EngineSource) => void;
}) {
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
    { id: "appearance", label: wt.nav.appearance },
  ];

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
          {navItems.map((item) => (
            <button
              key={item.id}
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
            {tab === "appearance" && <AppearanceTab />}
            {tab === "logs" && <HistoryTab shellEl={shellRef.current} />}
            {tab === "engine" && <EngineTab onOpenSetupWizard={onOpenSetupWizard} />}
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
  onOpenSetupWizard,
}: {
  systemLang: ResolvedLanguage;
  onOpenSetupWizard?: (initialMode?: EngineSource) => void;
}) {
  return (
    <AppStoreProvider systemLang={systemLang}>
      <WorkbenchShell onOpenSetupWizard={onOpenSetupWizard} />
    </AppStoreProvider>
  );
}
