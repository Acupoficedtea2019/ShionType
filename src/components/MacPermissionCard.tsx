import { useEffect } from "react";
import { ipc } from "../services/ipc";
import { useAppStore } from "../stores/appStore";

interface MacPermissionCardProps {
  /** Hide completely once all 3 permissions and the active hotkey tap are healthy. */
  hideWhenReady?: boolean;
  /** Keep visible during first-run setup even before initial macPerm probe finishes. */
  forceVisible?: boolean;
}

/**
 * Clean 3-row macOS permission checklist shared by EngineDeployCard and VoiceTab.
 */
export function MacPermissionCard({
  hideWhenReady = false,
  forceVisible = false,
}: MacPermissionCardProps) {
  const { macPerm, refreshMacPerm, msg, wt } = useAppStore();

  useEffect(() => {
    if (forceVisible && !macPerm) {
      void refreshMacPerm(false);
    }
  }, [forceVisible, macPerm, refreshMacPerm]);

  if (!forceVisible && !macPerm?.is_macos) {
    return null;
  }

  const micOk = macPerm?.microphone_status === "authorized";
  const axOk = Boolean(macPerm?.accessibility_trusted);
  const inputOk = Boolean(macPerm?.input_monitoring_granted);
  const tapHealthy = Boolean(
    macPerm?.hotkey_hook_active && macPerm?.event_tap_enabled && macPerm?.mach_port_valid,
  );
  const isListenOnly = Boolean(
    macPerm?.hotkey_hook_active && macPerm.hotkey_hook_mode.startsWith("listen_only"),
  );
  const allPermsOk = micOk && axOk && inputOk;
  const allReady = Boolean(macPerm && allPermsOk && tapHealthy && !isListenOnly);

  if (hideWhenReady && allReady) {
    return null;
  }

  const grantedCount = Number(micOk) + Number(axOk) + Number(inputOk);
  const items: Array<{
    kind: "mic" | "accessibility" | "input";
    label: string;
    ok: boolean;
    missingText: string;
  }> = [
    {
      kind: "mic",
      label: msg.setup.macMic,
      ok: micOk,
      missingText:
        macPerm?.microphone_status === "denied" ? wt.voice.macMicDenied : wt.voice.macPermMissing,
    },
    {
      kind: "accessibility",
      label: msg.setup.macAccessibility,
      ok: axOk,
      missingText: wt.voice.macPermMissing,
    },
    {
      kind: "input",
      label: msg.setup.macInputMonitoring,
      ok: inputOk,
      missingText: wt.voice.macPermMissing,
    },
  ];

  const showTapFooter = Boolean(macPerm && ((allPermsOk && !tapHealthy) || (axOk && isListenOnly)));

  return (
    <div className="wx-card mac-perm-card">
      <div className="mac-perm-head">
        <div className="mac-perm-head-left">
          <span className={`wx-status-dot ${allReady ? "ok" : "warn"}`} />
          <span className="mac-perm-title">{wt.voice.macPermTitle}</span>
          <span className={`mac-perm-pill ${allReady ? "ok" : "pending"}`}>
            {allReady ? wt.voice.macPermAllReady : `${grantedCount}/3`}
          </span>
        </div>
        <button
          type="button"
          className="wx-btn mac-perm-btn"
          onClick={() => void refreshMacPerm(false)}
        >
          {wt.voice.macPermRecheck}
        </button>
      </div>

      <div className="mac-perm-list">
        {items.map((item) => (
          <div key={item.kind} className="mac-perm-item">
            <div className="mac-perm-label">
              <span className={`wx-status-dot ${item.ok ? "ok" : macPerm ? "warn" : ""}`} />
              <span>{item.label}</span>
            </div>
            <div className="mac-perm-right">
              {!macPerm ? (
                <span className="mac-perm-pill checking">{wt.voice.macPermChecking}</span>
              ) : item.ok ? (
                <span className="mac-perm-pill ok">✓ {wt.voice.macPermGranted}</span>
              ) : (
                <span className="mac-perm-pill pending">{item.missingText}</span>
              )}
              {!item.ok && (
                <button
                  type="button"
                  className="wx-btn primary mac-perm-btn"
                  onClick={() => {
                    void ipc.openMacosPrivacySettings(item.kind);
                    window.setTimeout(() => void refreshMacPerm(false), 600);
                  }}
                >
                  {wt.voice.macPermGoGrant}
                </button>
              )}
            </div>
          </div>
        ))}
      </div>

      {showTapFooter && (
        <div className="mac-perm-footer">
          <span className="mac-perm-hint">
            {isListenOnly ? wt.voice.macPermListenOnlyHint : wt.voice.macPermTapHint}
          </span>
          <button
            type="button"
            className="wx-btn mac-perm-btn"
            onClick={() => void refreshMacPerm(true)}
          >
            {wt.voice.macPermRebuild}
          </button>
        </div>
      )}
    </div>
  );
}
