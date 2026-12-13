import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { detectBrowserLanguage, getMessages, resolveUiLanguage } from "../i18n";
import type {
  AppPhase,
  AppSnapshot,
  ResolvedLanguage,
  TriggerMode,
  UiLanguage,
} from "../types";

const SPEECH_RMS_THRESHOLD = 0.018;
const SILENCE_HANGOVER_MS = 260;

export function OverlayBar() {
  const [phase, setPhase] = useState<AppPhase>("idle");
  const [triggerMode, setTriggerMode] = useState<TriggerMode | null>(null);
  const [partialText, setPartialText] = useState<string>("");
  const [inlineOverride, setInlineOverride] = useState<boolean>(false);
  const [uiLangPref, setUiLangPref] = useState<UiLanguage>("auto");
  const [systemLang, setSystemLang] = useState<ResolvedLanguage>(() => detectBrowserLanguage());
  const [isSpeaking, setIsSpeaking] = useState<boolean>(false);
  const [audioLevel, setAudioLevel] = useState<number>(0);
  const silenceTimerRef = useRef<number | null>(null);
  const draftTextRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    void invoke<string>("get_system_language")
      .then((lang) => {
        setSystemLang(lang === "zh" ? "zh" : "en");
      })
      .catch(() => {});

    void invoke<AppSnapshot>("get_snapshot").then((snap) => {
      setPhase(snap.phase);
      setTriggerMode(snap.active_trigger_mode);
      setPartialText(snap.partial_text);
      setInlineOverride(snap.config.inline_override_experimental);
      setUiLangPref(snap.config.ui_language ?? "auto");
    });

    const unlistenSnap = listen<AppSnapshot>("state-changed", (event) => {
      const snap = event.payload;
      setPhase(snap.phase);
      setTriggerMode(snap.active_trigger_mode);
      setPartialText(snap.partial_text);
      setInlineOverride(snap.config.inline_override_experimental);
      setUiLangPref(snap.config.ui_language ?? "auto");
      if (snap.phase !== "listening") {
        setIsSpeaking(false);
        setAudioLevel(0);
      }
    });

    const unlistenLevel = listen<number>("audio-level", (event) => {
      const level = event.payload;
      setAudioLevel(level);
      if (level > SPEECH_RMS_THRESHOLD) {
        setIsSpeaking(true);
        if (silenceTimerRef.current !== null) {
          window.clearTimeout(silenceTimerRef.current);
        }
        silenceTimerRef.current = window.setTimeout(() => {
          setIsSpeaking(false);
          silenceTimerRef.current = null;
        }, SILENCE_HANGOVER_MS);
      }
    });

    return () => {
      if (silenceTimerRef.current !== null) {
        window.clearTimeout(silenceTimerRef.current);
      }
      void unlistenSnap.then((fn) => fn());
      void unlistenLevel.then((fn) => fn());
    };
  }, []);

  useEffect(() => {
    if (draftTextRef.current) {
      draftTextRef.current.scrollLeft = draftTextRef.current.scrollWidth;
    }
  }, [partialText]);

  const activeLang = resolveUiLanguage(uiLangPref, systemLang);
  const ot = getMessages(activeLang).overlay;

  const speakingActive = phase === "listening" && isSpeaking;
  const polishing = phase === "polishing";
  const isContinuousToggle = triggerMode === "toggle" && phase === "listening";
  const showDraftPill =
    (!inlineOverride || isContinuousToggle) &&
    (Boolean(partialText.trim()) || polishing || isContinuousToggle);
  const energyScale = speakingActive ? Math.min(1.36, 0.8 + audioLevel * 3.2) : 1;

  return (
    <div className="orb-stage">
      <div
        className={`voice-capsule ${speakingActive ? "speaking" : ""} ${polishing ? "polishing" : ""} ${showDraftPill ? "expanded" : ""}`}
        title={
          polishing
            ? ot.titlePolishing
            : speakingActive
              ? ot.titleSpeaking
              : ot.titleIdle
        }
      >
        <div className="capsule-badge">
          {polishing ? (
            <span className="capsule-spinner" aria-hidden="true" />
          ) : (
            <svg
              className="capsule-glyph"
              viewBox="0 0 48 30"
              width="32"
              height="18"
              aria-hidden="true"
            >
              <rect x="7.5" y="4" width="7.2" height="11.8" rx="3.6" fill="#ffffff" />
              <path
                d="M4.8 11.8a6.3 6.3 0 0 0 12.6 0"
                fill="none"
                stroke="#ffffff"
                strokeWidth="2.1"
                strokeLinecap="round"
              />
              <line
                x1="11.1"
                y1="18.2"
                x2="11.1"
                y2="23.2"
                stroke="#ffffff"
                strokeWidth="2.1"
                strokeLinecap="round"
              />
              <line
                x1="7.8"
                y1="23.2"
                x2="14.4"
                y2="23.2"
                stroke="#ffffff"
                strokeWidth="2.1"
                strokeLinecap="round"
              />

              <g
                className={`voiceprint-group ${speakingActive ? "animate" : "paused"}`}
                style={
                  speakingActive
                    ? { transform: `scaleY(${energyScale.toFixed(2)})`, transformOrigin: "33.5px 14.5px" }
                    : undefined
                }
              >
                <rect className="vp-bar vp-1" x="24" y="10.5" width="2.6" height="8" rx="1.3" fill="#ffffff" />
                <rect className="vp-bar vp-2" x="29" y="6" width="2.6" height="17" rx="1.3" fill="#ffffff" />
                <rect className="vp-bar vp-3" x="34" y="8.5" width="2.6" height="12" rx="1.3" fill="#ffffff" />
                <rect className="vp-bar vp-4" x="39" y="11.5" width="2.6" height="6" rx="1.3" fill="#ffffff" />
              </g>
            </svg>
          )}
        </div>

        {showDraftPill && (
          <div className="capsule-draft">
            <div className="capsule-draft-text" ref={draftTextRef}>
              {partialText.trim() ||
                (polishing ? ot.polishingPlaceholder : ot.continuousPlaceholder)}
            </div>
            <span className={`capsule-draft-tag ${polishing ? "polishing" : ""}`}>
              {polishing ? ot.tagPolishing : isContinuousToggle ? ot.tagContinuous : ot.tagDraft}
            </span>
          </div>
        )}
      </div>
    </div>
  );
}
