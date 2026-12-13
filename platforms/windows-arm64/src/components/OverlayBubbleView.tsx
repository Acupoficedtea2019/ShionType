import { useEffect, useRef, type RefObject } from "react";
import type { OverlayStyle } from "../types";
import {
  AppIcon,
  TRAY_MARK_SVG,
  type ShionPoseKey,
} from "./AppIcon";
import { ShionSprite } from "./ShionSprite";

export type OverlayVisualKind =
  | "listening"
  | "recording"
  | "polishing"
  | "done"
  | "copied"
  | "error"
  | "meeting_rec"
  | "meeting_proc";

interface OverlayBubbleViewProps {
  overlayStyle: OverlayStyle;
  pose: ShionPoseKey;
  kind: OverlayVisualKind;
  text: string;
  badgeText?: string;
  speakingActive: boolean;
  audioLevel: number;
  scrollRef?: RefObject<HTMLDivElement | null>;
}

const WAVE_PROFILE = [0.46, 0.72, 0.92, 1.0, 0.88, 1.0, 0.9, 0.7, 0.44];

function IceWaveBars({
  speakingActive,
  audioLevel,
}: {
  speakingActive: boolean;
  audioLevel: number;
}) {
  const barRefs = useRef<(HTMLElement | null)[]>([]);
  const levelRef = useRef<number>(audioLevel);
  const speakingRef = useRef<boolean>(speakingActive);

  levelRef.current = audioLevel;
  speakingRef.current = speakingActive;

  useEffect(() => {
    if (typeof window === "undefined") return;
    const reduced = Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
    if (reduced) {
      WAVE_PROFILE.forEach((profile, idx) => {
        const el = barRefs.current[idx];
        if (!el) return;
        const perceptual = Math.min(1, Math.log1p(Math.max(0, levelRef.current) * 34) / Math.log1p(5.2));
        const scale = speakingRef.current
          ? Math.min(1, 0.28 + profile * (0.25 + 0.47 * perceptual))
          : 0.16 + profile * 0.16;
        el.style.transform = `scaleY(${scale.toFixed(3)}) translateZ(0)`;
      });
      return;
    }

    let rafId: number | null = null;
    let smoothed = 0;
    let lastTs = performance.now();

    const tick = (now: number) => {
      const dt = Math.min(0.05, Math.max(0.001, (now - lastTs) * 0.001));
      lastTs = now;
      const t = now * 0.001;

      const raw = Math.max(0, levelRef.current);
      const perceptual = Math.min(1, Math.log1p(raw * 34) / Math.log1p(5.2));
      const target = speakingRef.current ? Math.max(0.32, perceptual) : Math.max(0.06, perceptual * 0.6);
      const rate = target > smoothed ? 0.38 : 0.14;
      smoothed += (target - smoothed) * Math.min(1, rate * (dt * 60));

      for (let i = 0; i < WAVE_PROFILE.length; i += 1) {
        const el = barRefs.current[i];
        if (!el) continue;
        const profile = WAVE_PROFILE[i];
        let scale: number;
        if (speakingRef.current) {
          const waveA = 0.5 + 0.5 * Math.sin(t * 11.5 - i * 0.85);
          const waveB = 0.5 + 0.5 * Math.cos(t * 7.2 + i * 1.15);
          const ripple = 0.62 * waveA + 0.38 * waveB;
          const energy = Math.min(1, 0.24 + smoothed * (0.45 + 0.65 * ripple));
          scale = Math.max(0.18, Math.min(1.0, energy * profile));
        } else {
          const idleWave = 0.5 + 0.5 * Math.sin(t * 3.1 - i * 0.55);
          const idleBoost = smoothed * 0.55;
          scale = Math.max(0.14, Math.min(0.46, 0.14 + (0.14 + 0.12 * idleWave + idleBoost) * profile));
        }
        el.style.transform = `scaleY(${scale.toFixed(3)}) translateZ(0)`;
      }

      rafId = window.requestAnimationFrame(tick);
    };

    rafId = window.requestAnimationFrame(tick);
    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
    };
  }, []);

  return (
    <span className={`shion-wave ${speakingActive ? "active" : ""}`} aria-hidden="true">
      {WAVE_PROFILE.map((w, idx) => (
        <i
          key={idx}
          ref={(el) => {
            barRefs.current[idx] = el;
          }}
          style={{ transform: `scaleY(${(0.16 + w * 0.18).toFixed(3)}) translateZ(0)` }}
        />
      ))}
    </span>
  );
}

export function OverlayBubbleView({
  overlayStyle,
  pose,
  kind,
  text,
  badgeText,
  speakingActive,
  audioLevel,
  scrollRef,
}: OverlayBubbleViewProps) {
  const showWave = kind === "listening" || kind === "recording" || kind === "meeting_rec";
  const showSpinner = kind === "polishing" || kind === "meeting_proc";
  const isSuccess = kind === "done" || kind === "copied";
  const isError = kind === "error";

  const bubbleContent = (
    <>
      {kind === "meeting_rec" && <span className="meeting-rec-dot" aria-hidden="true" />}
      {overlayStyle === "minimal" && (kind === "listening" || kind === "recording") && (
        <img src={TRAY_MARK_SVG} alt="" className="minimal-emblem" />
      )}
      {isSuccess && (
        <span className="bubble-status-badge ok" aria-hidden="true">
          <AppIcon name="check" size={13} />
        </span>
      )}
      {isError && (
        <span className="bubble-status-badge err" aria-hidden="true">
          <AppIcon name="alert" size={13} />
        </span>
      )}
      {showSpinner && (
        <span className="shion-dots" aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
      )}
      {showWave && <IceWaveBars speakingActive={speakingActive} audioLevel={audioLevel} />}
      {badgeText && <span className="bubble-meta-pill">{badgeText}</span>}
      <div
        className={`shion-bubble-scroll ${isError ? "err" : isSuccess ? "strong" : ""}`}
        ref={scrollRef}
      >
        {text}
      </div>
    </>
  );

  if (overlayStyle === "minimal") {
    return (
      <div className={`minimal-bubble kind-${kind} ${speakingActive ? "speaking" : ""}`} title={text}>
        {bubbleContent}
      </div>
    );
  }

  return (
    <div className={`shion-stage kind-${kind}`} title={text}>
      <ShionSprite pose={pose} size={84} mirror={false} className="shion-sprite" />
      <div className={`shion-bubble kind-${kind} ${speakingActive ? "speaking" : ""}`}>
        {bubbleContent}
      </div>
    </div>
  );
}
