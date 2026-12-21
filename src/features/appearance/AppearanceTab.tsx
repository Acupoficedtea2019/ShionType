import { useCallback, useEffect, useState } from "react";
import { getMessages, resolveUiLanguage } from "../../i18n";
import { AppIcon } from "../../components/AppIcon";
import { OverlayBubbleView } from "../../components/OverlayBubbleView";
import {
  APPEARANCE_PREVIEW_SEQUENCES,
  IS_MAC,
  SelectChevron,
  Switch,
  type AppearancePreviewStage,
} from "../../components/WorkbenchControls";
import { ipc } from "../../services/ipc";
import { useAppStore } from "../../stores/appStore";
import type { OverlayStyle, UiLanguage } from "../../types";

export function AppearanceTab() {
  const {
    cfg,
    snapshot,
    setSnapshot,
    msg,
    wt,
    systemLang,
    audioLevel,
    draftDelay,
    setDraftDelay,
    refreshMacPerm,
    showToast,
    persistConfigPatch,
  } = useAppStore();

  const [previewStage, setPreviewStage] = useState<AppearancePreviewStage>("listen");
  const [previewTick, setPreviewTick] = useState<number>(0);
  const [manualPending, setManualPending] = useState<boolean>(false);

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

  useEffect(() => {
    if (typeof window === "undefined") return;
    setPreviewTick(0);
    const seq = APPEARANCE_PREVIEW_SEQUENCES[previewStage];
    if (seq.length <= 1) return;

    let rafId: number | null = null;
    let idx = 0;
    let elapsed = 0;
    let lastTs = performance.now();

    const step = (now: number) => {
      if (document.hidden) {
        rafId = null;
        return;
      }
      const dt = Math.min(100, Math.max(0, now - lastTs));
      lastTs = now;
      elapsed += dt;

      const curDur = seq[idx % seq.length]?.ms ?? 1000;
      if (curDur > 0 && elapsed >= curDur) {
        elapsed = elapsed % curDur;
        idx = (idx + 1) % seq.length;
        setPreviewTick(idx);
      }

      rafId = window.requestAnimationFrame(step);
    };

    const start = () => {
      if (rafId !== null || document.hidden) return;
      lastTs = performance.now();
      rafId = window.requestAnimationFrame(step);
    };

    const onVisibility = () => {
      if (document.hidden) {
        if (rafId !== null) {
          window.cancelAnimationFrame(rafId);
          rafId = null;
        }
      } else {
        start();
      }
    };

    start();
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [previewStage]);

  if (!cfg) return null;

  const seq = APPEARANCE_PREVIEW_SEQUENCES[previewStage];
  const previewPose = seq[previewTick % seq.length]?.pose ?? "listen";

  return (
    <>
      <h1 className="wx-page-title">{wt.appearance.title}</h1>

      <div className="wx-card-pad" style={{ gap: 14, marginBottom: 14 }}>
        <div className="day-summary-header">
          <div className="wx-row-title">{wt.appearance.previewHeader}</div>
          <div className="wx-seg" role="tablist">
            {(["listen", "record", "polish", "done", "privacy"] as const).map((st) => (
              <button
                key={st}
                type="button"
                className={`wx-seg-btn ${previewStage === st ? "active" : ""}`}
                onClick={() => {
                  setPreviewStage(st);
                  setPreviewTick(0);
                }}
              >
                {wt.appearance.previewStates[st]}
              </button>
            ))}
          </div>
        </div>

        <div className="appearance-stage">
          <OverlayBubbleView
            overlayStyle={cfg.overlay_style ?? "shion"}
            pose={previewPose}
            kind={
              previewStage === "listen"
                ? "listening"
                : previewStage === "record"
                  ? "recording"
                  : previewStage === "polish"
                    ? "polishing"
                    : "done"
            }
            text={
              previewStage === "listen"
                ? msg.overlay.listeningHint
                : previewStage === "record"
                  ? wt.appearance.previewSampleRecord
                  : previewStage === "polish"
                    ? msg.overlay.polishingShort
                    : previewStage === "privacy"
                      ? wt.appearance.previewSamplePrivacy
                      : wt.appearance.previewSampleDone
            }
            badgeText={
              previewStage === "record" ? msg.overlay.tagDraft : undefined
            }
            speakingActive={previewStage === "record"}
            audioLevel={previewStage === "record" ? 0.56 : 0.14}
          />
        </div>
      </div>

      <div className="wx-card">
        <div className="wx-row">
          <div className="wx-row-left">
            <div className="wx-iconbox">
              <AppIcon name="appearance" size={18} />
            </div>
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.appearance.overlayStyleTitle}</div>
              <div className="wx-row-desc">{wt.appearance.overlayStyleDesc}</div>
            </div>
          </div>
          <div className="wx-select-wrap">
            <select
              className="wx-select"
              value={cfg.overlay_style ?? "shion"}
              onChange={(e) =>
                void persistConfigPatch(
                  { overlay_style: e.target.value as OverlayStyle },
                  wt.toasts.overlayStyleUpdated,
                )
              }
            >
              <option value="shion">{wt.appearance.overlayStyleShion}</option>
              <option value="minimal">{wt.appearance.overlayStyleMinimal}</option>
            </select>
            <SelectChevron />
          </div>
        </div>

        <div className="wx-row">
          <div className="wx-row-left">
            <div className="wx-iconbox">
              <AppIcon name="tray" size={18} />
            </div>
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.appearance.orbTitle}</div>
              <div className="wx-row-desc">{wt.appearance.orbDesc}</div>
            </div>
          </div>
          <button
            type="button"
            className="wx-btn"
            onClick={() => void ipc.toggleOverlay()}
          >
            {wt.appearance.orbToggleBtn}
          </button>
        </div>

        <div className="wx-row">
          <div className="wx-row-left">
            <div className="wx-iconbox">
              <AppIcon name="language" size={18} />
            </div>
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.appearance.uiLangTitle}</div>
              <div className="wx-row-desc">{wt.appearance.uiLangDesc}</div>
            </div>
          </div>
          <div className="wx-select-wrap">
            <select
              className="wx-select"
              value={cfg.ui_language ?? "auto"}
              onChange={(e) =>
                void persistConfigPatch(
                  { ui_language: e.target.value as UiLanguage },
                  getMessages(
                    resolveUiLanguage(e.target.value as UiLanguage, systemLang),
                  ).workbench.toasts.uiLangUpdated,
                )
              }
            >
              <option value="auto">{msg.languageOptions.auto}</option>
              <option value="zh">{msg.languageOptions.zh}</option>
              <option value="en">{msg.languageOptions.en}</option>
              <option value="pl">{msg.languageOptions.pl}</option>
              <option value="ja">{msg.languageOptions.ja}</option>
              <option value="ko">{msg.languageOptions.ko}</option>
              <option value="de">{msg.languageOptions.de}</option>
              <option value="fr">{msg.languageOptions.fr}</option>
            </select>
            <SelectChevron />
          </div>
        </div>

        <div className="wx-row">
          <div className="wx-row-left">
            <div className="wx-iconbox">
              <AppIcon name="edit" size={18} />
            </div>
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.appearance.deliveryTitle}</div>
              <div className="wx-row-desc">{wt.appearance.deliveryDesc}</div>
            </div>
          </div>
          <div className="wx-select-wrap">
            <select
              className="wx-select"
              value={cfg.inline_override_experimental ? "inline" : "pill"}
              onChange={(e) =>
                void persistConfigPatch(
                  { inline_override_experimental: e.target.value === "inline" },
                  wt.toasts.outputModeUpdated,
                )
              }
            >
              <option value="inline">{wt.appearance.deliveryInline}</option>
              <option value="pill">{wt.appearance.deliveryPill}</option>
            </select>
            <SelectChevron />
          </div>
        </div>

        <div className="wx-row">
          <div className="wx-row-left">
            <div className="wx-iconbox">
              <AppIcon name="keyboard" size={18} />
            </div>
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.appearance.typingTitle}</div>
              <div className="wx-row-desc">{wt.appearance.typingDesc}</div>
            </div>
          </div>
          <Switch
            checked={cfg.use_unicode_typing}
            ariaLabel={wt.appearance.typingTitle}
            onToggle={() =>
              void persistConfigPatch({
                use_unicode_typing: !cfg.use_unicode_typing,
              })
            }
          />
        </div>

        <div className="wx-row">
          <div className="wx-row-left">
            <div className="wx-iconbox">
              <AppIcon name="hourglass" size={18} />
            </div>
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.appearance.delayTitle}</div>
              <div className="wx-row-desc">{wt.appearance.delayDesc}</div>
            </div>
          </div>
          <input
            className="wx-input"
            type="number"
            style={{ width: 92 }}
            value={draftDelay}
            onChange={(e) => setDraftDelay(Number(e.target.value) || 150)}
            onBlur={() =>
              void persistConfigPatch({ paste_restore_delay_ms: draftDelay })
            }
          />
        </div>
      </div>

      <div className="wx-card" style={{ marginTop: 14 }}>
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
          <div style={{ padding: "0 0 14px" }}>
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
              padding: "0 0 14px",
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
              title={wt.voice.copyResultTitle}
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

      {snapshot?.build_info && (
        <div className="wx-card-pad" style={{ marginTop: 14, gap: 10 }}>
          <div className="wx-row-title">{wt.appearance.aboutTitle}</div>
          <div className="memory-check-grid">
            <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
              <span>{wt.appearance.versionLabel}</span>
              <strong>v{snapshot.build_info.version}</strong>
            </div>
            <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
              <span>{wt.appearance.commitLabel}</span>
              <strong>{snapshot.build_info.git_commit_sha}</strong>
            </div>
            <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
              <span>{wt.appearance.buildTimeLabel}</span>
              <strong>{snapshot.build_info.build_time_utc}</strong>
            </div>
            <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
              <span>{wt.appearance.bundleIdLabel}</span>
              <strong>{snapshot.build_info.bundle_id}</strong>
            </div>
            <div className="memory-check-item" style={{ justifyContent: "space-between", cursor: "default" }}>
              <span>{wt.appearance.signingLabel}</span>
              <strong>
                {snapshot.build_info.signing_mode === "developer_id"
                  ? wt.appearance.signingDevId
                  : snapshot.build_info.signing_mode === "adhoc"
                    ? wt.appearance.signingAdhoc
                    : wt.appearance.signingLocal}
              </strong>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
