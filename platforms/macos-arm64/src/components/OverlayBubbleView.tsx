import type { RefObject } from "react";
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

const WAVE_WEIGHTS = [0.42, 0.72, 1.0, 0.86, 0.56, 0.92, 0.64, 0.4];

function IceWaveBars({
  speakingActive,
  audioLevel,
}: {
  speakingActive: boolean;
  audioLevel: number;
}) {
  const boost = speakingActive ? Math.min(1.45, 0.75 + audioLevel * 3.8) : 0.45;
  return (
    <span className={`shion-wave ${speakingActive ? "active" : ""}`} aria-hidden="true">
      {WAVE_WEIGHTS.map((w, idx) => {
        const h = speakingActive ? Math.round(6 + w * 12 * boost) : Math.round(4 + w * 4);
        const clampedH = Math.min(20, Math.max(4, h));
        const scale = clampedH / 20;
        return <i key={idx} style={{ transform: `scaleY(${scale.toFixed(3)}) translateZ(0)` }} />;
      })}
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
      <div className={`minimal-bubble kind-${kind}`} title={text}>
        {bubbleContent}
      </div>
    );
  }

  return (
    <div className={`shion-stage kind-${kind}`} title={text}>
      <ShionSprite pose={pose} size={84} mirror={false} className="shion-sprite" />
      <div className={`shion-bubble kind-${kind}`}>{bubbleContent}</div>
    </div>
  );
}
