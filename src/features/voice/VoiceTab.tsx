import { useCallback, useState } from "react";
import { formatHotkeyLocalized } from "../../i18n";
import { AppIcon } from "../../components/AppIcon";
import { ShionAnimatedHero } from "../../components/ShionAnimatedHero";
import {
  Checkbox,
  IS_MAC,
  KeyPill,
  SelectChevron,
  Switch,
} from "../../components/WorkbenchControls";
import { ipc } from "../../services/ipc";
import { useAppStore } from "../../stores/appStore";
import type { PunctuationStyle } from "../../types";
import { MeetingTab } from "../meeting/MeetingTab";

export function VoiceTab() {
  const {
    cfg,
    snapshot,
    msg,
    wt,
    resolvedLang,
    audioLevel,
    devices,
    macPerm,
    vaultStatus,
    recentEntries,
    voiceSubTab,
    setVoiceSubTab,
    isMeetingRecording,
    isMeetingProcessing,
    recordingTarget,
    setRecordingTarget,
    recordingPreview,
    clearHotkey,
    navigateToTab,
    setSnapshot,
    setPinModalMode,
    showToast,
    refreshDevices,
    refreshMacPerm,
    persistConfigPatch,
  } = useAppStore();

  const [manualPending, setManualPending] = useState<boolean>(false);
  const [dismissedErrorText, setDismissedErrorText] = useState<string | null>(null);

  const handleCopyDiagnostics = useCallback(() => {
    void ipc
      .getRecentStartupLog()
      .then((text) => navigator.clipboard.writeText(text))
      .then(() => {
        showToast(wt.voice.diagCopiedToast);
      })
      .catch((err) => {
        showToast(String(err));
      });
  }, [showToast, wt.voice.diagCopiedToast]);

  if (!cfg) return null;

  return (
    <>
      <h1 className="wx-page-title">{wt.voice.title}</h1>

      <div className="shion-hero">
        <div className="shion-hero-bg" aria-hidden="true" />
        <div className="shion-hero-content">
          <h2 className="shion-hero-title">{wt.voice.heroTitle}</h2>
          <div className="shion-hero-kbd-row">
            <button
              type="button"
              className="shion-kbd"
              onClick={() => setRecordingTarget("hold")}
              title={wt.keyPillTooltip}
            >
              <AppIcon name="keyboard" size={14} />
              <span>{formatHotkeyLocalized(cfg.quick_hotkey, resolvedLang, IS_MAC)}</span>
            </button>
            <button
              type="button"
              className="shion-kbd"
              onClick={() => setRecordingTarget("toggle")}
              title={wt.keyPillTooltip}
            >
              <AppIcon name="wave" size={14} />
              <span>{formatHotkeyLocalized(cfg.toggle_hotkey, resolvedLang, IS_MAC)}</span>
            </button>
          </div>
        </div>
        <AppIcon name="spark" size={20} className="shion-hero-spark" />
        <ShionAnimatedHero
          scenario="voice"
          liveState={
            snapshot?.phase === "listening"
              ? "listening"
              : snapshot?.phase === "polishing"
                ? "polishing"
                : isMeetingRecording
                  ? "recording"
                  : isMeetingProcessing
                    ? "processing"
                    : "idle"
          }
        />
      </div>

      <div className="voice-subtabs-wrap">
        <div className="voice-subtabs-seg" role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={voiceSubTab === "dictation"}
            className={`voice-subtab-btn ${voiceSubTab === "dictation" ? "active" : ""}`}
            onClick={() => setVoiceSubTab("dictation")}
          >
            <AppIcon name="voice" size={14} />
            <span>{wt.voice.subTabDictation}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={voiceSubTab === "meeting"}
            className={`voice-subtab-btn ${voiceSubTab === "meeting" ? "active" : ""}`}
            onClick={() => setVoiceSubTab("meeting")}
          >
            <AppIcon name="wave" size={14} />
            <span>{wt.voice.subTabMeeting}</span>
            {(isMeetingRecording || isMeetingProcessing) && (
              <span className={`wx-status-dot ${isMeetingRecording ? "err" : "warn"}`} />
            )}
          </button>
        </div>
      </div>

      {voiceSubTab === "meeting" ? (
        <MeetingTab embedded />
      ) : (
        <>

      {macPerm?.is_macos &&
        (!macPerm.accessibility_trusted ||
          !macPerm.input_monitoring_granted ||
          !macPerm.hotkey_hook_active ||
          !macPerm.event_tap_enabled ||
          !macPerm.mach_port_valid ||
          macPerm.microphone_status !== "authorized") && (
          <div className="wx-card">
            <div className="wx-row">
              <div className="wx-row-text">
                <div className="wx-row-title">{wt.voice.macPermTitle}</div>
                <div className="wx-row-desc">{wt.voice.macPermDesc}</div>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 6 }}>
                  <span
                    className={`wx-badge ${macPerm.microphone_status === "authorized" ? "ok" : ""}`}
                  >
                    {wt.voice.macMicLabel}:{" "}
                    {macPerm.microphone_status === "authorized"
                      ? `✓ ${wt.voice.macMicAuthorized}`
                      : macPerm.microphone_status === "not_determined"
                        ? `✕ ${wt.voice.macMicNotDetermined}`
                        : `✕ ${wt.voice.macMicDenied}`}
                  </span>
                  <span className={`wx-badge ${macPerm.accessibility_trusted ? "ok" : ""}`}>
                    {msg.setup.macAccessibility}: {macPerm.accessibility_trusted ? "✓" : "✕"}
                  </span>
                  <span className={`wx-badge ${macPerm.input_monitoring_granted ? "ok" : ""}`}>
                    {msg.setup.macInputMonitoring}: {macPerm.input_monitoring_granted ? "✓" : "✕"}
                  </span>
                  <span className={`wx-badge ${macPerm.hotkey_hook_active ? "ok" : ""}`}>
                    {!macPerm.hotkey_hook_active
                      ? wt.voice.macPermHookPending
                      : macPerm.hotkey_hook_mode.startsWith("listen_only")
                        ? wt.voice.macPermHookListenOnly
                        : wt.voice.macPermHookActive}
                  </span>
                </div>
              </div>
              <div className="wx-row-actions">
                {macPerm.microphone_status !== "authorized" && (
                  <button
                    type="button"
                    className="wx-btn primary"
                    onClick={() => {
                      void ipc.openMacosPrivacySettings("mic");
                      window.setTimeout(() => void refreshMacPerm(), 600);
                    }}
                  >
                    {wt.voice.macPermMic}
                  </button>
                )}
                {!macPerm.accessibility_trusted && (
                  <button
                    type="button"
                    className="wx-btn primary"
                    onClick={() => {
                      void ipc.openMacosPrivacySettings("accessibility");
                      window.setTimeout(() => void refreshMacPerm(), 600);
                    }}
                  >
                    {wt.voice.macPermGrant}
                  </button>
                )}
                {!macPerm.input_monitoring_granted && (
                  <button
                    type="button"
                    className="wx-btn primary"
                    onClick={() => {
                      void ipc.openMacosPrivacySettings("input");
                      window.setTimeout(() => void refreshMacPerm(), 600);
                    }}
                  >
                    {wt.voice.macPermInput}
                  </button>
                )}
                <button
                  type="button"
                  className="wx-btn"
                  onClick={() => void refreshMacPerm()}
                >
                  {wt.voice.macPermRecheck}
                </button>
              </div>
            </div>
          </div>
        )}

      {snapshot?.last_error && dismissedErrorText !== snapshot.last_error && (
        <div
          className="wx-card-pad"
          style={{
            borderColor: "var(--danger-border)",
            background: "var(--danger-soft)",
            color: "var(--danger)",
            display: "flex",
            alignItems: "flex-start",
            justifyContent: "space-between",
            gap: 12,
          }}
        >
          <div style={{ minWidth: 0, flex: 1 }}>
            <div style={{ fontWeight: 600, fontSize: 13.5, marginBottom: 4 }}>
              {wt.voice.errorBannerTitle}
            </div>
            <div style={{ fontSize: 13, lineHeight: 1.5 }}>{snapshot.last_error}</div>
          </div>
          <div style={{ display: "inline-flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
            <button
              type="button"
              className="wx-btn"
              onClick={handleCopyDiagnostics}
            >
              {wt.voice.copyDiagBtn}
            </button>
            <button
              type="button"
              className="wx-btn"
              aria-label="Close"
              onClick={() => setDismissedErrorText(snapshot.last_error ?? null)}
              style={{ padding: "6px 10px" }}
            >
              ×
            </button>
          </div>
        </div>
      )}

      <div className="wx-card">
        <div className="wx-row">
          <div className="wx-row-left">
            <div className="wx-iconbox">
              <AppIcon name="voice" size={18} />
            </div>
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.voice.manualCardTitle}</div>
              <div className="wx-row-desc">{wt.voice.manualCardDesc}</div>
            </div>
          </div>
          <div className="wx-row-actions">
            <button
              type="button"
              className={`wx-btn ${snapshot?.phase === "listening" ? "danger" : "primary"}`}
              disabled={manualPending || snapshot?.phase === "polishing"}
              onClick={() => {
                if (manualPending) return;
                setManualPending(true);
                void ipc
                  .toggleManualListening()
                  .then(() => {
                    if (IS_MAC) void refreshMacPerm();
                  })
                  .catch((err) => {
                    showToast(String(err));
                    if (IS_MAC) void refreshMacPerm();
                  })
                  .finally(() => {
                    setManualPending(false);
                    void ipc
                      .getSnapshot()
                      .then((s) => setSnapshot(s))
                      .catch(() => {});
                  });
              }}
            >
              {snapshot?.phase === "listening"
                ? wt.voice.manualStopBtn
                : snapshot?.phase === "polishing"
                  ? wt.voice.manualPolishingBtn
                  : wt.voice.manualStartBtn}
            </button>
            {snapshot?.phase === "polishing" && (
              <>
                <button
                  type="button"
                  className="wx-btn"
                  disabled={manualPending}
                  onClick={() => {
                    if (manualPending) return;
                    setManualPending(true);
                    void ipc
                      .cancelListening()
                      .catch((err) => {
                        showToast(String(err));
                      })
                      .finally(() => {
                        setManualPending(false);
                        void ipc
                          .getSnapshot()
                          .then((s) => setSnapshot(s))
                          .catch(() => {});
                      });
                  }}
                >
                  {wt.voice.manualCancelBtn}
                </button>
                <button
                  type="button"
                  className="wx-btn"
                  onClick={handleCopyDiagnostics}
                >
                  {wt.voice.copyDiagBtn}
                </button>
              </>
            )}
          </div>
        </div>

        {snapshot?.phase === "listening" && (
          <div style={{ padding: "0 18px 14px" }}>
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                fontSize: 12,
                color: "var(--muted)",
                marginBottom: 6,
              }}
            >
              <span>{wt.voice.manualMicLevel}</span>
              <span>{Math.min(100, Math.round(audioLevel * 450))}%</span>
            </div>
            <div className="wx-progress-track" style={{ height: 6, marginBottom: 8 }}>
              <div
                className="wx-progress-fill"
                style={{
                  width: `${Math.min(100, Math.round(audioLevel * 450))}%`,
                  transition: "width 70ms linear",
                }}
              />
            </div>
            <div style={{ fontSize: 13, color: "var(--text)", minHeight: 20 }}>
              {snapshot.partial_text.trim()
                ? snapshot.partial_text
                : wt.voice.manualListeningPlaceholder}
            </div>
          </div>
        )}

        {snapshot?.phase !== "listening" && snapshot?.polished_text && (
          <div
            style={{
              padding: "0 18px 14px",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
            }}
          >
            <div style={{ fontSize: 13, color: "var(--muted)", minWidth: 0, flex: 1 }}>
              <strong style={{ color: "var(--text)", fontWeight: 500 }}>
                {wt.voice.manualLastResult}:{" "}
              </strong>
              <span>{snapshot.polished_text}</span>
            </div>
            <button
              type="button"
              className="wx-btn-icon"
              title={resolvedLang === "zh" ? "复制结果" : "Copy"}
              onClick={() => {
                void navigator.clipboard.writeText(snapshot.polished_text);
                showToast(wt.toasts.copiedClipboard);
              }}
            >
              <AppIcon name="copy" size={14} />
            </button>
          </div>
        )}
      </div>

      <div className="wx-card">
        <div className="wx-row-compact">
          <div className="wx-iconbox"><AppIcon name="wave" size={18} /></div>
          <span className="wx-intro-text">{wt.voice.intro1}</span>
        </div>
        <div className="wx-row-compact">
          <div className="wx-iconbox"><AppIcon name="hourglass" size={18} /></div>
          <span className="wx-intro-text">{wt.voice.intro2}</span>
        </div>
        <div className="wx-row-compact">
          <div className="wx-iconbox"><AppIcon name="language" size={18} /></div>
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
          <KeyPill
            target="toggle"
            binding={cfg.toggle_hotkey}
            recordingTarget={recordingTarget}
            recordingPreview={recordingPreview}
            resolvedLang={resolvedLang}
            wt={wt}
            onStartRecord={setRecordingTarget}
            onClear={clearHotkey}
          />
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
          <KeyPill
            target="hold"
            binding={cfg.quick_hotkey}
            recordingTarget={recordingTarget}
            recordingPreview={recordingPreview}
            resolvedLang={resolvedLang}
            wt={wt}
            onStartRecord={setRecordingTarget}
            onClear={clearHotkey}
          />
        </div>

        <div className="wx-row">
          <div className="wx-row-left">
            <Checkbox
              checked={cfg.meeting_hotkeys_enabled}
              ariaLabel={wt.voice.meetingOfflineAria}
              onToggle={() =>
                void persistConfigPatch({
                  meeting_hotkeys_enabled: !cfg.meeting_hotkeys_enabled,
                })
              }
            />
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.voice.meetingOfflineTitle}</div>
              <div className="wx-row-desc">{wt.voice.meetingOfflineDesc}</div>
            </div>
          </div>
          <KeyPill
            target="meeting_offline"
            binding={cfg.meeting_offline_hotkey}
            recordingTarget={recordingTarget}
            recordingPreview={recordingPreview}
            resolvedLang={resolvedLang}
            wt={wt}
            onStartRecord={setRecordingTarget}
            onClear={clearHotkey}
          />
        </div>

        <div className="wx-row">
          <div className="wx-row-left">
            <Checkbox
              checked={cfg.meeting_hotkeys_enabled}
              ariaLabel={wt.voice.meetingOnlineAria}
              onToggle={() =>
                void persistConfigPatch({
                  meeting_hotkeys_enabled: !cfg.meeting_hotkeys_enabled,
                })
              }
            />
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.voice.meetingOnlineTitle}</div>
              <div className="wx-row-desc">{wt.voice.meetingOnlineDesc}</div>
            </div>
          </div>
          <KeyPill
            target="meeting_online"
            binding={cfg.meeting_online_hotkey}
            recordingTarget={recordingTarget}
            recordingPreview={recordingPreview}
            resolvedLang={resolvedLang}
            wt={wt}
            onStartRecord={setRecordingTarget}
            onClear={clearHotkey}
          />
        </div>

        <div className="wx-row">
          <div className="wx-row-left">
            <Checkbox
              checked={cfg.meeting_hotkeys_enabled}
              ariaLabel={wt.voice.meetingPauseAria}
              onToggle={() =>
                void persistConfigPatch({
                  meeting_hotkeys_enabled: !cfg.meeting_hotkeys_enabled,
                })
              }
            />
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.voice.meetingPauseTitle}</div>
              <div className="wx-row-desc">{wt.voice.meetingPauseDesc}</div>
            </div>
          </div>
          <KeyPill
            target="meeting_pause"
            binding={cfg.meeting_pause_hotkey ?? { modifiers: ["Alt"], key: "Digit3" }}
            recordingTarget={recordingTarget}
            recordingPreview={recordingPreview}
            resolvedLang={resolvedLang}
            wt={wt}
            onStartRecord={setRecordingTarget}
            onClear={clearHotkey}
          />
        </div>
      </div>

      <div className="wx-card">
        <div className="wx-row">
          <div className="wx-row-text">
            <div className="wx-row-title">{wt.voice.globalTitle}</div>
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
        <div className="wx-row">
          <div className="wx-row-text">
            <div className="wx-row-title">{wt.voice.autoStartTitle}</div>
          </div>
          <Switch
            checked={cfg.auto_start_on_login ?? true}
            ariaLabel={wt.voice.autoStartTitle}
            onToggle={() => {
              const next = !(cfg.auto_start_on_login ?? true);
              void persistConfigPatch(
                { auto_start_on_login: next },
                next ? wt.toasts.autoStartOn : wt.toasts.autoStartOff,
              );
            }}
          />
        </div>
        <div className="wx-row">
          <div className="wx-row-text">
            <div className="wx-row-title">{wt.voice.wakeDaemonTitle}</div>
          </div>
          <Switch
            checked={cfg.hotkey_wake_daemon_enabled ?? true}
            ariaLabel={wt.voice.wakeDaemonTitle}
            onToggle={() => {
              const next = !(cfg.hotkey_wake_daemon_enabled ?? true);
              void persistConfigPatch(
                { hotkey_wake_daemon_enabled: next },
                next ? wt.toasts.wakeDaemonOn : wt.toasts.wakeDaemonOff,
              );
            }}
          />
        </div>
      </div>

      {macPerm?.is_macos && (
        <details className="wx-advanced" style={{ marginBottom: 14 }}>
          <summary>{wt.voice.macDiagTitle}</summary>
          <div className="wx-advanced-body" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
            <div className="memory-check-grid">
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagAx}</span>
                <strong>{macPerm.accessibility_trusted ? "✓" : "✕"}</strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagInput}</span>
                <strong>{macPerm.input_monitoring_granted ? "✓" : "✕"}</strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagMode}</span>
                <strong>{macPerm.hotkey_hook_mode}</strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagTapEnabled}</span>
                <strong>{macPerm.event_tap_enabled ? "✓" : "✕"}</strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagPortValid}</span>
                <strong>{macPerm.mach_port_valid ? "✓" : "✕"}</strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagKbdSeen}</span>
                <strong>
                  {macPerm.received_keyboard_event
                    ? `✓ (${macPerm.keyboard_event_count})`
                    : "✕ (0)"}
                </strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagMatchCount}</span>
                <strong>{macPerm.hotkey_match_count}</strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagDispatch}</span>
                <strong>
                  {macPerm.dispatch_success_count} / {macPerm.dispatch_failure_count}
                </strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagSwitches}</span>
                <strong>
                  {macPerm.global_hotkeys_enabled ? "ON" : "OFF"} /{" "}
                  {macPerm.hotkey_capture_mode ? "CAP" : "IDLE"}
                </strong>
              </div>
              <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
                <span>{wt.voice.macDiagRebuild}</span>
                <strong>
                  {macPerm.last_rebuild_reason} ({macPerm.rebuild_count})
                </strong>
              </div>
            </div>
            <div className="wx-row-actions">
              <button
                type="button"
                className="wx-btn"
                onClick={() => void refreshMacPerm(false)}
              >
                {wt.voice.macPermRecheck}
              </button>
              <button
                type="button"
                className="wx-btn primary"
                onClick={() => void refreshMacPerm(true)}
              >
                {wt.voice.macPermRebuild}
              </button>
              <button
                type="button"
                className="wx-btn"
                onClick={handleCopyDiagnostics}
              >
                {wt.voice.copyDiagBtn}
              </button>
            </div>
          </div>
        </details>
      )}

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

      <div className="wx-group-head">
        <span className="wx-group-title">{wt.voice.recentTitle}</span>
        <button
          type="button"
          className="wx-link-btn"
          onClick={() => navigateToTab("logs")}
        >
          <span>{wt.voice.viewAllBtn}</span>
          <AppIcon name="next" size={14} />
        </button>
      </div>

      <div className="wx-card">
        {!vaultStatus?.initialized || !vaultStatus.unlocked ? (
          <div className="wx-row">
            <div className="wx-row-left">
              <div className="wx-iconbox">
                <AppIcon name="lock" size={18} />
              </div>
              <div className="wx-row-text">
                <div className="wx-row-title">
                  {vaultStatus?.initialized ? wt.logs.lockedTitle : wt.logs.firstSetupTitle}
                </div>
                <div className="wx-row-desc">{wt.voice.recentLockedHint}</div>
              </div>
            </div>
            <button
              type="button"
              className="wx-btn primary"
              onClick={() =>
                setPinModalMode(vaultStatus?.initialized ? "unlock" : "setup")
              }
            >
              {vaultStatus?.initialized ? wt.logs.unlockBtn : wt.logs.setupBtn}
            </button>
          </div>
        ) : recentEntries.length === 0 ? (
          <div className="wx-row">
            <div className="wx-row-desc">{wt.voice.recentEmpty}</div>
          </div>
        ) : (
          recentEntries.map((item) => (
            <div key={item.id} className="wx-recent-row">
              <span className="wx-recent-time">{item.time.slice(0, 5)}</span>
              <span className="wx-recent-text">
                {item.polished_text || item.raw_text}
              </span>
              <button
                type="button"
                className="wx-btn-icon"
                title={resolvedLang === "zh" ? "复制结果" : "Copy"}
                onClick={() => {
                  void navigator.clipboard.writeText(item.polished_text || item.raw_text);
                  showToast(wt.toasts.copiedClipboard);
                }}
              >
                <AppIcon name="copy" size={15} />
              </button>
            </div>
          ))
        )}
      </div>
        </>
      )}
    </>
  );
}
