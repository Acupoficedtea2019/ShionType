import { useCallback, useEffect, useState } from "react";
import { formatHotkeyLocalized } from "../../i18n";
import { AppIcon, SHION_POSES } from "../../components/AppIcon";
import { ShionAnimatedHero } from "../../components/ShionAnimatedHero";
import { IS_MAC, formatMs } from "../../components/WorkbenchControls";
import { ipc } from "../../services/ipc";
import { useAppStore } from "../../stores/appStore";
import type { SystemAudioCaptureStatus } from "../../types";

export function MeetingTab({ embedded = false }: { embedded?: boolean }) {
  const {
    cfg,
    resolvedLang,
    wt,
    audioLevel,
    vaultStatus,
    setPinModalMode,
    meetingState,
    setMeetingState,
    meetingScope,
    setMeetingScope,
    meetingHistory,
    meetingTab,
    setMeetingTab,
    isMeetingRecording,
    isMeetingPaused,
    isMeetingProcessing,
    activeMeetingRec,
    refreshMeetingHistory,
    showToast,
  } = useAppStore();

  const offlineKeyLabel = formatHotkeyLocalized(
    cfg?.meeting_offline_hotkey ?? { modifiers: ["Alt"], key: "Digit1" },
    resolvedLang,
    IS_MAC,
  );
  const onlineKeyLabel = formatHotkeyLocalized(
    cfg?.meeting_online_hotkey ?? { modifiers: ["Alt"], key: "Digit2" },
    resolvedLang,
    IS_MAC,
  );
  const pauseKeyLabel = formatHotkeyLocalized(
    cfg?.meeting_pause_hotkey ?? { modifiers: ["Alt"], key: "Digit3" },
    resolvedLang,
    IS_MAC,
  );

  const [busyResummarize, setBusyResummarize] = useState<boolean>(false);
  const [sysAudio, setSysAudio] = useState<SystemAudioCaptureStatus | null>(null);
  const [installingVirtualAudio, setInstallingVirtualAudio] = useState<boolean>(false);

  const refreshSystemAudio = useCallback(() => {
    void ipc
      .checkSystemAudioStatus()
      .then((st) => setSysAudio(st))
      .catch(() => {});
  }, []);

  useEffect(() => {
    refreshSystemAudio();
  }, [refreshSystemAudio]);

  const meetingSpeakers = activeMeetingRec
    ? Array.from(
        new Map(
          activeMeetingRec.utterances.map((u) => [u.speaker_id, u.speaker_label]),
        ).entries(),
      )
    : [];

  return (
    <>
      {!embedded && (
        <>
          <h1 className="wx-page-title">{wt.meeting.title}</h1>

          <div className="shion-hero" style={{ minHeight: 134 }}>
            <div className="shion-hero-bg" aria-hidden="true" />
            <div className="shion-hero-content">
              <h2 className="shion-hero-title">{wt.meeting.noRecordTitle}</h2>
            </div>
            <AppIcon name="spark" size={18} className="shion-hero-spark" />
            <ShionAnimatedHero
              scenario="meeting"
              size={136}
              liveState={
                isMeetingRecording
                  ? "recording"
                  : isMeetingProcessing
                    ? "processing"
                    : "idle"
              }
            />
          </div>
        </>
      )}

      <div className="wx-card-pad" style={{ marginBottom: 14 }}>
        <div className="wx-row-actions" style={{ flexWrap: "wrap", gap: 10 }}>
          {isMeetingRecording ? (
            <>
              <button
                type="button"
                className="wx-btn"
                onClick={async () => {
                  try {
                    const next = await ipc.togglePauseMeeting();
                    setMeetingState(next);
                    showToast(
                      next.status === "paused" ? wt.toasts.meetingPaused : wt.toasts.meetingResumed,
                    );
                  } catch (err) {
                    showToast(wt.toasts.meetingOpFailed(String(err)));
                  }
                }}
              >
                {isMeetingPaused ? wt.meeting.resumeBtn : wt.meeting.pauseBtn} ({pauseKeyLabel})
              </button>
              <button
                type="button"
                className="wx-btn danger"
                onClick={async () => {
                  try {
                    await ipc.stopMeeting();
                    showToast(wt.toasts.meetingStopped);
                  } catch (err) {
                    showToast(wt.toasts.meetingOpFailed(String(err)));
                  }
                }}
              >
                {wt.meeting.stopBtn} ({formatMs((meetingState?.elapsed_sec ?? 0) * 1000)})
              </button>
              <span className="wx-row-desc" style={{ marginTop: 0 }}>
                {meetingState?.mode === "online_dual"
                  ? wt.meeting.modeOnlineLabel
                  : wt.meeting.modeOfflineLabel}{" "}
                · {isMeetingPaused ? wt.meeting.pausedBadge : wt.meeting.recordingBadge}
              </span>
            </>
          ) : (
            <>
              <button
                type="button"
                className="wx-btn primary"
                disabled={isMeetingProcessing}
                onClick={async () => {
                  try {
                    await ipc.startMeeting("offline_mic");
                    showToast(wt.toasts.meetingStarted);
                  } catch (err) {
                    showToast(wt.toasts.meetingOpFailed(String(err)));
                  }
                }}
              >
                {wt.meeting.offlineBtnLabel(offlineKeyLabel)}
              </button>
              <button
                type="button"
                className="wx-btn"
                disabled={isMeetingProcessing}
                onClick={async () => {
                  try {
                    await ipc.startMeeting("online_dual");
                    showToast(wt.toasts.meetingStarted);
                  } catch (err) {
                    showToast(wt.toasts.meetingOpFailed(String(err)));
                  }
                }}
              >
                {wt.meeting.onlineBtnLabel(onlineKeyLabel)}
              </button>
            </>
          )}
        </div>

        {isMeetingRecording && (
          <div className="wx-meter-track" style={{ marginTop: 12 }}>
            <div
              className="wx-meter-fill"
              style={{ width: `${Math.min(100, Math.round(audioLevel * 380))}%` }}
            />
          </div>
        )}

        {isMeetingProcessing && (
          <div style={{ marginTop: 12 }}>
            <div className="wx-row-desc" style={{ marginBottom: 6 }}>
              {wt.meeting.processingBadge} · {meetingState?.progress_detail}
            </div>
            <div className="wx-meter-track">
              <div
                className="wx-meter-fill"
                style={{ width: `${Math.min(100, Math.round(meetingState?.progress_percent ?? 0))}%` }}
              />
            </div>
          </div>
        )}

        {meetingState?.status === "error" && meetingState.error_message && (
          <div className="wx-row-desc" style={{ marginTop: 10, color: "#dc2626" }}>
            {meetingState.error_message}
          </div>
        )}

        {IS_MAC && sysAudio && !sysAudio.ready && (
          <div
            className="wx-detect-banner"
            style={{
              marginTop: 12,
              background: "#fffbeb",
              borderColor: "#fde68a",
              color: "#92400e",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              flexWrap: "wrap",
              gap: 10,
            }}
          >
            <span style={{ fontSize: 12.5 }}>{sysAudio.guidance}</span>
            <div className="wx-row-actions">
              <button
                type="button"
                className="wx-btn primary"
                disabled={installingVirtualAudio}
                onClick={async () => {
                  setInstallingVirtualAudio(true);
                  try {
                    const next = await ipc.installVirtualAudioDriver();
                    setSysAudio(next);
                    showToast(next.guidance);
                  } catch (err) {
                    showToast(String(err));
                  } finally {
                    setInstallingVirtualAudio(false);
                  }
                }}
              >
                {installingVirtualAudio ? "..." : wt.meeting.virtualAudioInstallBtn}
              </button>
              <button
                type="button"
                className="wx-btn"
                onClick={() => void ipc.openMacosPrivacySettings("audio_midi")}
              >
                {wt.meeting.openAudioMidiBtn}
              </button>
              <button type="button" className="wx-btn" onClick={refreshSystemAudio}>
                {wt.meeting.recheckAudioBtn}
              </button>
            </div>
          </div>
        )}
      </div>

      {!vaultStatus?.initialized ? (
        <div className="wx-card-pad vault-locked-card">
          <img
            src={SHION_POSES.peekCoverClean}
            alt="Shion"
            style={{ width: 88, height: 88, objectFit: "contain" }}
            draggable={false}
          />
          <h2 className="vault-locked-title">{wt.meeting.firstSetupTitle}</h2>
          {wt.meeting.firstSetupDesc && (
            <p className="vault-locked-desc">{wt.meeting.firstSetupDesc}</p>
          )}
          <button
            type="button"
            className="wx-btn primary"
            onClick={() => setPinModalMode("setup")}
          >
            {wt.logs.setupBtn}
          </button>
        </div>
      ) : !vaultStatus.unlocked ? (
        <div className="wx-card-pad vault-locked-card">
          <img
            src={SHION_POSES.peekCoverClean}
            alt="Shion"
            style={{ width: 88, height: 88, objectFit: "contain" }}
            draggable={false}
          />
          <h2 className="vault-locked-title">{wt.meeting.lockedTitle}</h2>
          <button
            type="button"
            className="wx-btn primary"
            onClick={() => setPinModalMode("unlock")}
          >
            {wt.logs.unlockBtn}
          </button>
        </div>
      ) : (
        <>
          <div className="wx-card-pad" style={{ marginBottom: 14 }}>
            <div className="scope-tabs-bar">
              <div className="scope-tabs-group" role="tablist">
                <button
                  type="button"
                  className={`scope-tab-btn ${meetingScope === "local" ? "active" : ""}`}
                  onClick={() => {
                    if (meetingScope !== "local") {
                      setMeetingScope("local");
                      setMeetingState((prev) =>
                        prev ? { ...prev, current_record: null } : prev,
                      );
                      void refreshMeetingHistory("local");
                    }
                  }}
                >
                  <AppIcon name="lock" size={14} />
                  <span>{wt.scopeTabs.localMeetings}</span>
                </button>
                <button
                  type="button"
                  className={`scope-tab-btn ${meetingScope === "cloud" ? "active" : ""}`}
                  onClick={() => {
                    if (meetingScope !== "cloud") {
                      setMeetingScope("cloud");
                      setMeetingState((prev) =>
                        prev ? { ...prev, current_record: null } : prev,
                      );
                      void refreshMeetingHistory("cloud");
                    }
                  }}
                >
                  <AppIcon name="spark" size={14} />
                  <span>{wt.scopeTabs.cloudMeetings}</span>
                </button>
              </div>
              {meetingScope === "cloud" && wt.scopeTabs.cloudIsolationBadge && (
                <span className="scope-isolation-badge cloud">
                  <AppIcon name="shield" size={13} />
                  <span>{wt.scopeTabs.cloudIsolationBadge}</span>
                </span>
              )}
            </div>
          </div>

          {activeMeetingRec ? (
            <div className="wx-card-pad" style={{ marginBottom: 14 }}>
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: 12,
                  flexWrap: "wrap",
                  marginBottom: 10,
                }}
              >
                <div>
                  <div className="wx-row-title">{activeMeetingRec.title}</div>
                  <div className="wx-row-desc">
                    {activeMeetingRec.mode === "online_dual"
                      ? wt.meeting.modeOnlineLabel
                      : wt.meeting.modeOfflineLabel}{" "}
                    · {wt.meeting.durationLabel(formatMs(activeMeetingRec.duration_sec * 1000))} ·{" "}
                    {wt.meeting.speakerCountLabel(activeMeetingRec.speaker_count)}
                  </div>
                </div>
                <div className="wx-row-actions">
                  <button
                    type="button"
                    className="wx-btn"
                    disabled={busyResummarize}
                    onClick={async () => {
                      setBusyResummarize(true);
                      try {
                        const updated = await ipc.resummarizeMeeting(
                          activeMeetingRec.id,
                          meetingScope,
                        );
                        setMeetingState((prev) =>
                          prev ? { ...prev, current_record: updated } : prev,
                        );
                        await refreshMeetingHistory(meetingScope);
                        showToast(wt.toasts.resummarized);
                      } catch (err) {
                        showToast(wt.toasts.meetingOpFailed(String(err)));
                      } finally {
                        setBusyResummarize(false);
                      }
                    }}
                  >
                    {busyResummarize ? wt.meeting.resummarizingBtn : wt.meeting.resummarizeBtn}
                  </button>
                  <button
                    type="button"
                    className="wx-btn"
                    onClick={() => {
                      void ipc
                        .deleteMeetingRecord(activeMeetingRec.id, meetingScope)
                        .then(() => {
                          setMeetingState((prev) =>
                            prev && prev.current_record?.id === activeMeetingRec.id
                              ? { ...prev, current_record: null }
                              : prev,
                          );
                          void refreshMeetingHistory(meetingScope);
                          showToast(wt.toasts.meetingDeleted);
                        })
                        .catch((err) => showToast(wt.toasts.meetingOpFailed(String(err))));
                    }}
                  >
                    {wt.meeting.deleteBtn}
                  </button>
                </div>
              </div>

              {meetingSpeakers.length > 0 && (
                <div style={{ marginBottom: 12 }}>
                  <div className="wx-row-desc" style={{ marginBottom: 6 }}>
                    {wt.meeting.speakersTitle}
                  </div>
                  <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                    {meetingSpeakers.map(([spkId, spkLabel]) => (
                      <button
                        key={spkId}
                        type="button"
                        className="wx-speaker-chip"
                        onClick={async () => {
                          const nextName = window.prompt(
                            wt.meeting.speakerRenamePrompt(spkLabel),
                            spkLabel,
                          );
                          if (!nextName || !nextName.trim() || nextName.trim() === spkLabel) {
                            return;
                          }
                          try {
                            const updated = await ipc.renameMeetingSpeaker(
                              activeMeetingRec.id,
                              spkId,
                              nextName.trim(),
                              meetingScope,
                            );
                            setMeetingState((prev) =>
                              prev ? { ...prev, current_record: updated } : prev,
                            );
                            void refreshMeetingHistory(meetingScope);
                            showToast(wt.toasts.speakerRenamed(nextName.trim()));
                          } catch (err) {
                            showToast(wt.toasts.meetingOpFailed(String(err)));
                          }
                        }}
                      >
                        <span>{spkLabel}</span>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  marginBottom: 10,
                  gap: 8,
                  flexWrap: "wrap",
                }}
              >
                <div className="wx-tabs">
                  <button
                    type="button"
                    className={`wx-tab-btn ${meetingTab === "summary" ? "active" : ""}`}
                    onClick={() => setMeetingTab("summary")}
                  >
                    {wt.meeting.tabSummary}
                  </button>
                  <button
                    type="button"
                    className={`wx-tab-btn ${meetingTab === "transcript" ? "active" : ""}`}
                    onClick={() => setMeetingTab("transcript")}
                  >
                    {wt.meeting.tabTranscript} ({activeMeetingRec.utterances.length})
                  </button>
                </div>

                <button
                  type="button"
                  className="wx-btn"
                  onClick={async () => {
                    const txt =
                      meetingTab === "summary"
                        ? activeMeetingRec.summary_markdown
                        : activeMeetingRec.utterances
                            .map(
                              (u) =>
                                `[${formatMs(u.start_sec * 1000)}] [${u.speaker_label}] ${u.text}`,
                            )
                            .join("\n");
                    await navigator.clipboard.writeText(txt);
                    showToast(wt.toasts.copiedClipboard);
                  }}
                >
                  {meetingTab === "summary"
                    ? wt.meeting.copySummaryBtn
                    : wt.meeting.copyTranscriptBtn}
                </button>
              </div>

              {meetingTab === "summary" ? (
                <div className="wx-meeting-summary">{activeMeetingRec.summary_markdown}</div>
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: 8, maxHeight: 360, overflowY: "auto" }}>
                  {activeMeetingRec.utterances.map((u) => (
                    <div key={u.id} className="wx-utterance-item">
                      <div className="wx-utterance-meta">
                        <span className="wx-utterance-time">
                          {formatMs(u.start_sec * 1000)} - {formatMs(u.end_sec * 1000)}
                        </span>
                        <span className="wx-utterance-speaker">{u.speaker_label}</span>
                      </div>
                      <div className="wx-utterance-text">{u.text}</div>
                    </div>
                  ))}
                </div>
              )}

              {activeMeetingRec.markdown_path && (
                <div className="wx-row-desc" style={{ marginTop: 10 }}>
                  {wt.meeting.savedPathLabel}
                  {activeMeetingRec.markdown_path}
                </div>
              )}
            </div>
          ) : (
            <div className="wx-card-pad" style={{ marginBottom: 14 }}>
              <div className="wx-row-title">{wt.meeting.noRecordTitle}</div>
              <div className="wx-row-desc" style={{ marginTop: 4 }}>
                {wt.meeting.noRecordDesc}
              </div>
            </div>
          )}

          <div className="wx-card">
            <div className="wx-card-group-title">{wt.meeting.historyTitle}</div>
            {meetingHistory.length === 0 ? (
              <div className="wx-row">
                <div className="wx-row-desc">
                  {meetingScope === "cloud"
                    ? wt.scopeTabs.emptyCloudMeetings
                    : wt.meeting.historyEmpty}
                </div>
              </div>
            ) : (
              meetingHistory.map((item) => (
                <div key={item.id} className="wx-row">
                  <div className="wx-row-text">
                    <div className="wx-row-title">{item.title}</div>
                    <div className="wx-row-desc">
                      {item.mode === "online_dual"
                        ? wt.meeting.modeOnlineLabel
                        : wt.meeting.modeOfflineLabel}{" "}
                      · {wt.meeting.durationLabel(formatMs(item.duration_sec * 1000))} ·{" "}
                      {wt.meeting.speakerCountLabel(item.speaker_count)}
                    </div>
                  </div>
                  <button
                    type="button"
                    className="wx-btn"
                    onClick={async () => {
                      try {
                        const loaded = await ipc.loadMeetingRecord(item.id, meetingScope);
                        setMeetingState((prev) => ({
                          status: prev?.status ?? "completed",
                          mode: loaded.mode,
                          session_id: loaded.id,
                          elapsed_sec: loaded.duration_sec,
                          progress_percent: 100,
                          progress_detail: "",
                          live_preview: "",
                          current_record: loaded,
                          error_message: null,
                        }));
                      } catch (err) {
                        showToast(wt.toasts.meetingOpFailed(String(err)));
                      }
                    }}
                  >
                    {wt.meeting.tabSummary}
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
