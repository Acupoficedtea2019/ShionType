import { useEffect, useRef, useState } from "react";
import { ipc, listenEvent } from "../services/ipc";
import type { ShionPoseKey } from "../components/AppIcon";
import {
  OverlayBubbleView,
  type OverlayVisualKind,
} from "../components/OverlayBubbleView";
import { detectBrowserLanguage, getMessages, resolveUiLanguage } from "../i18n";
import type {
  AppPhase,
  MeetingLiveState,
  OverlayStyle,
  OverlayTransientToast,
  ResolvedLanguage,
  TriggerMode,
  UiLanguage,
} from "../types";

const SPEECH_RMS_THRESHOLD = 0.008;
const SILENCE_HANGOVER_MS = 650;
const LONG_SPEECH_MS = 2500;
const LONG_SPEECH_CHARS = 18;

function formatMeetingClock(totalSec: number): string {
  const m = String(Math.floor(totalSec / 60)).padStart(2, "0");
  const s = String(totalSec % 60).padStart(2, "0");
  return `${m}:${s}`;
}

export function OverlayBar() {
  const [phase, setPhase] = useState<AppPhase>("idle");
  const [triggerMode, setTriggerMode] = useState<TriggerMode | null>(null);
  const [partialText, setPartialText] = useState<string>("");
  const [overlayStyle, setOverlayStyle] = useState<OverlayStyle>("shion");
  const [uiLangPref, setUiLangPref] = useState<UiLanguage>("auto");
  const [systemLang, setSystemLang] = useState<ResolvedLanguage>(() => detectBrowserLanguage());
  const [isSpeaking, setIsSpeaking] = useState<boolean>(false);
  const [audioLevel, setAudioLevel] = useState<number>(0);
  const [meeting, setMeeting] = useState<MeetingLiveState | null>(null);
  const [toast, setToast] = useState<OverlayTransientToast | null>(null);
  const [pose, setPose] = useState<ShionPoseKey>("listen");

  const silenceTimerRef = useRef<number | null>(null);
  const toastTimerRef = useRef<number | null>(null);
  const phaseRef = useRef<AppPhase>("idle");
  const meetingActiveRef = useRef<boolean>(false);
  const hadSpeechRef = useRef<boolean>(false);
  const speechStartMsRef = useRef<number>(0);
  const wasLongRef = useRef<boolean>(false);
  const lastPartialLenRef = useRef<number>(0);

  const markSpeechActive = () => {
    const now = Date.now();
    if (speechStartMsRef.current === 0) {
      speechStartMsRef.current = now;
    }
    if (now - speechStartMsRef.current >= LONG_SPEECH_MS) {
      wasLongRef.current = true;
    }
    hadSpeechRef.current = true;
    setIsSpeaking(true);
    if (silenceTimerRef.current !== null) {
      window.clearTimeout(silenceTimerRef.current);
    }
    silenceTimerRef.current = window.setTimeout(() => {
      setIsSpeaking(false);
      silenceTimerRef.current = null;
    }, SILENCE_HANGOVER_MS);
  };

  useEffect(() => {
    void ipc
      .getSystemLanguage()
      .then((lang) => {
        setSystemLang(lang === "zh" ? "zh" : "en");
      })
      .catch(() => {});

    void ipc.getSnapshot().then((snap) => {
      setPhase(snap.phase);
      setTriggerMode(snap.active_trigger_mode);
      setPartialText(snap.partial_text);
      setOverlayStyle(snap.config.overlay_style ?? "shion");
      setUiLangPref(snap.config.ui_language ?? "auto");
      setMeeting(snap.meeting ?? null);
    });

    const unlistenSnap = listenEvent("state-changed", (snap) => {
      setPhase((prevPhase) => {
        if (prevPhase !== "listening" && snap.phase === "listening") {
          hadSpeechRef.current = false;
          speechStartMsRef.current = 0;
          wasLongRef.current = false;
          lastPartialLenRef.current = 0;
        }
        return snap.phase;
      });
      setTriggerMode(snap.active_trigger_mode);
      setPartialText(snap.partial_text);
      const trimmedLen = snap.partial_text.trim().length;
      if (snap.phase === "listening" && trimmedLen > lastPartialLenRef.current) {
        lastPartialLenRef.current = trimmedLen;
        if (trimmedLen >= LONG_SPEECH_CHARS) {
          wasLongRef.current = true;
        }
        markSpeechActive();
      } else {
        lastPartialLenRef.current = trimmedLen;
      }
      setOverlayStyle(snap.config.overlay_style ?? "shion");
      setUiLangPref(snap.config.ui_language ?? "auto");
      if (snap.meeting) {
        setMeeting((prev) => {
          if (prev?.status === "recording" && snap.meeting.status === "recording") {
            return {
              ...snap.meeting,
              elapsed_sec: snap.meeting.elapsed_sec || prev.elapsed_sec,
              live_preview: snap.meeting.live_preview || prev.live_preview,
            };
          }
          return snap.meeting;
        });
      }
      if (snap.phase !== "listening") {
        setIsSpeaking(false);
        setAudioLevel(0);
      }
      if (snap.phase === "listening" || snap.phase === "polishing") {
        setToast(null);
        if (toastTimerRef.current !== null) {
          window.clearTimeout(toastTimerRef.current);
          toastTimerRef.current = null;
        }
      }
    });

    const unlistenOverlayToast = listenEvent("overlay-toast", (payload) => {
      if (!payload?.kind) return;
      setToast(payload);
      if (toastTimerRef.current !== null) {
        window.clearTimeout(toastTimerRef.current);
      }
      const timeoutMs =
        payload.kind === "preview"
          ? 2200
          : payload.kind === "copied_to_clipboard"
            ? 1850
            : payload.kind === "error"
              ? 1650
              : 1000;
      toastTimerRef.current = window.setTimeout(() => {
        setToast(null);
        toastTimerRef.current = null;
        if (phaseRef.current === "idle" && !meetingActiveRef.current) {
          void ipc.hideOverlay().catch(() => {});
        }
      }, timeoutMs);
    });

    const unlistenMeeting = listenEvent("meeting-updated", (payload) => {
      setMeeting(payload);
    });

    const unlistenTick = listenEvent("meeting-tick", (payload) => {
      setMeeting((prev) =>
        prev ? { ...prev, elapsed_sec: payload.elapsed_sec } : prev,
      );
    });

    const unlistenPreview = listenEvent("meeting-preview", (payload) => {
      setMeeting((prev) =>
        prev ? { ...prev, live_preview: payload.preview } : prev,
      );
    });

    const unlistenLevel = listenEvent("audio-level", (level) => {
      setAudioLevel(level);
      if (level > SPEECH_RMS_THRESHOLD) {
        markSpeechActive();
      }
    });

    return () => {
      if (silenceTimerRef.current !== null) window.clearTimeout(silenceTimerRef.current);
      if (toastTimerRef.current !== null) window.clearTimeout(toastTimerRef.current);
      void unlistenSnap.then((fn) => fn());
      void unlistenOverlayToast.then((fn) => fn());
      void unlistenMeeting.then((fn) => fn());
      void unlistenTick.then((fn) => fn());
      void unlistenPreview.then((fn) => fn());
      void unlistenLevel.then((fn) => fn());
    };
  }, []);

  const isMeetingPaused = meeting?.status === "paused";
  const isMeetingRecording = meeting?.status === "recording" || isMeetingPaused;
  const isMeetingProcessing =
    meeting?.status === "downloading_models" ||
    meeting?.status === "diarizing" ||
    meeting?.status === "transcribing" ||
    meeting?.status === "summarizing";

  phaseRef.current = phase;
  meetingActiveRef.current = isMeetingRecording || isMeetingProcessing;

  // Idle safety watchdog: ensure the overlay window never remains stuck visible once idle.
  useEffect(() => {
    if (phase === "idle" && !toast && !isMeetingRecording && !isMeetingProcessing) {
      const guardTimer = window.setTimeout(() => {
        if (phaseRef.current === "idle" && !meetingActiveRef.current) {
          void ipc.hideOverlay().catch(() => {});
        }
      }, 400);
      return () => window.clearTimeout(guardTimer);
    }
  }, [phase, toast, isMeetingRecording, isMeetingProcessing]);

  const isLongSession =
    isMeetingRecording ||
    wasLongRef.current ||
    partialText.trim().length >= LONG_SPEECH_CHARS ||
    (speechStartMsRef.current > 0 && Date.now() - speechStartMsRef.current >= LONG_SPEECH_MS);

  const hasDraftText = partialText.trim().length > 0;
  const isLongRef = useRef<boolean>(false);
  isLongRef.current = isLongSession;

  // Calm adaptive Shion pose choreography (runs zero timers when idle).
  useEffect(() => {
    if (toast?.kind === "inserted_ok" || toast?.kind === "copied_to_clipboard") {
      if (isLongRef.current) {
        setPose("catch");
        const tId = window.setTimeout(() => setPose("success"), 260);
        return () => window.clearTimeout(tId);
      }
      setPose("success");
      return;
    }
    if (toast?.kind === "error") {
      setPose("confused");
      return;
    }
    if (toast?.kind === "preview") {
      setPose("listen");
      return;
    }
    if (phase === "polishing" || isMeetingProcessing) {
      let stepTimer: number | null = null;
      let cycleTimer: number | null = null;
      if (isLongRef.current) {
        setPose("pickUp");
        stepTimer = window.setTimeout(() => {
          setPose("toss");
          stepTimer = window.setTimeout(() => {
            let toggle = false;
            setPose("vibeCode");
            cycleTimer = window.setInterval(() => {
              toggle = !toggle;
              setPose(toggle ? "think" : "vibeCode");
            }, 1800);
          }, 480);
        }, 480);
      } else {
        setPose("vibeCode");
        stepTimer = window.setTimeout(() => {
          let toggle = true;
          setPose("think");
          cycleTimer = window.setInterval(() => {
            toggle = !toggle;
            setPose(toggle ? "think" : "vibeCode");
          }, 1800);
        }, 1400);
      }
      return () => {
        if (stepTimer !== null) window.clearTimeout(stepTimer);
        if (cycleTimer !== null) window.clearInterval(cycleTimer);
      };
    }
    if (phase === "listening" || (isMeetingRecording && !isMeetingPaused)) {
      if (isSpeaking) {
        let tick = 0;
        let writeInterval: number | null = null;
        setPose("listenNod");
        const leadTimer = window.setTimeout(() => {
          const seq: ShionPoseKey[] = isLongRef.current
            ? ["writeA", "writeMid", "writeB", "writeMid", "writeC", "writeFlip"]
            : ["writeA", "writeMid", "writeB", "writeMid", "writeC"];
          setPose(seq[0]);
          writeInterval = window.setInterval(() => {
            tick = (tick + 1) % seq.length;
            setPose(seq[tick]);
          }, 260);
        }, 260);
        return () => {
          window.clearTimeout(leadTimer);
          if (writeInterval !== null) window.clearInterval(writeInterval);
        };
      }
      if (hadSpeechRef.current || hasDraftText) {
        setPose("pause");
        let blinkTimeout: number | null = null;
        const blinkInterval = window.setInterval(() => {
          setPose("blink");
          blinkTimeout = window.setTimeout(() => setPose("pause"), 140);
        }, 4500);
        return () => {
          if (blinkTimeout !== null) window.clearTimeout(blinkTimeout);
          window.clearInterval(blinkInterval);
        };
      }
      setPose("wake");
      let blinkTimeout: number | null = null;
      const wakeTimer = window.setTimeout(() => setPose("listen"), 260);
      const blinkInterval = window.setInterval(() => {
        setPose("blink");
        blinkTimeout = window.setTimeout(() => setPose("listen"), 140);
      }, 4500);
      return () => {
        window.clearTimeout(wakeTimer);
        if (blinkTimeout !== null) window.clearTimeout(blinkTimeout);
        window.clearInterval(blinkInterval);
      };
    }
  }, [phase, isMeetingRecording, isMeetingProcessing, isSpeaking, hasDraftText, toast]);

  const activeLang = resolveUiLanguage(uiLangPref, systemLang);
  const ot = getMessages(activeLang).overlay;
  const isIdleHidden = phase === "idle" && !toast && !isMeetingRecording && !isMeetingProcessing;

  let kind: OverlayVisualKind = "listening";
  let displayText = ot.listeningHint;
  let badgeText: string | undefined;

  if (isMeetingPaused) {
    kind = "meeting_rec";
    const clock = formatMeetingClock(meeting?.elapsed_sec ?? 0);
    badgeText = ot.meetingPausedBadge(clock);
    displayText = ot.meetingPausedHint;
  } else if (isMeetingRecording) {
    kind = "meeting_rec";
    const clock = formatMeetingClock(meeting?.elapsed_sec ?? 0);
    badgeText =
      meeting?.mode === "online_dual"
        ? ot.meetingOnlineBadge(clock)
        : ot.meetingOfflineBadge(clock);
    displayText = meeting?.live_preview?.trim() || ot.meetingListeningHint;
  } else if (isMeetingProcessing) {
    kind = "meeting_proc";
    badgeText = ot.meetingProcessingTag;
    displayText = meeting?.progress_detail || ot.polishingShort;
  } else if (toast?.kind === "copied_to_clipboard" && phase === "idle") {
    kind = "copied";
    displayText = ot.copiedToast;
  } else if (toast?.kind === "inserted_ok" && phase === "idle") {
    kind = "done";
    displayText = ot.doneToast;
  } else if (toast?.kind === "error" && phase === "idle") {
    kind = "error";
    const rawMsg = toast.message?.trim() || "";
    displayText =
      rawMsg && !rawMsg.includes("http://") && !rawMsg.includes("https://") && rawMsg.length <= 28
        ? rawMsg
        : rawMsg.length > 28
          ? `${rawMsg.slice(0, 26)}…`
          : ot.errorToast;
  } else if (toast?.kind === "preview" && phase === "idle") {
    kind = "listening";
    displayText = toast.message?.trim() || ot.listeningHint;
  } else if (phase === "polishing") {
    kind = "polishing";
    displayText = ot.polishingShort;
  } else if (phase === "listening") {
    const isContinuous = triggerMode === "toggle";
    const hasDraft = Boolean(partialText.trim());
    if (hasDraft) {
      kind = "recording";
      displayText = partialText.trim();
      badgeText = isContinuous ? ot.tagContinuous : undefined;
    } else if (isContinuous) {
      kind = "listening";
      displayText = ot.continuousPlaceholder;
    } else {
      kind = "listening";
      displayText = ot.listeningHint;
    }
  } else {
    kind = "listening";
    displayText = "";
  }

  if (isIdleHidden) {
    return null;
  }

  return (
    <div className="orb-stage">
      <OverlayBubbleView
        overlayStyle={overlayStyle}
        pose={pose}
        kind={kind}
        text={displayText}
        badgeText={badgeText}
        speakingActive={isSpeaking && (phase === "listening" || isMeetingRecording)}
        audioLevel={audioLevel}
      />
    </div>
  );
}
