import { useEffect, useRef, useState, type MutableRefObject } from "react";
import type { OverlayStyle } from "../types";
import {
  AppIcon,
  TRAY_MARK_SVG,
  type ShionPoseKey,
} from "./AppIcon";
import { BlueRibbonWave, type WaveVisualMode } from "./BlueRibbonWave";
import { ShionOverlayAvatar } from "./ShionOverlayAvatar";
import type { ShionRigState } from "./ShionRigCanvas";
import { ShionSprite } from "./ShionSprite";

const PRIVACY_PEEK_POSES: ReadonlySet<ShionPoseKey> = new Set([
  "peekCover",
  "peekGap",
  "peekCoverClean",
  "peekGapClean",
]);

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
  audioLevel?: number;
  audioLevelRef?: MutableRefObject<number>;
}

interface TextChunk {
  id: number;
  text: string;
  fresh: boolean;
}

function commonPrefixLen(a: string, b: string): number {
  const aArr = Array.from(a);
  const bArr = Array.from(b);
  const limit = Math.min(aArr.length, bArr.length);
  let k = 0;
  while (k < limit && aArr[k] === bArr[k]) k += 1;
  return aArr.slice(0, k).join("").length;
}

/**
 * Gemini / ChatGPT-style progressive opacity fade-in text renderer.
 * Only newly emitted words fade smoothly from soft mist to crisp contrast
 * without slow horizontal scrolling lag.
 */
function StreamingFadeText({
  text,
  toneClass,
}: {
  text: string;
  toneClass: string;
}) {
  const prevTextRef = useRef<string>(text);
  const nextIdRef = useRef<number>(1);
  const outerRef = useRef<HTMLDivElement | null>(null);
  const innerRef = useRef<HTMLSpanElement | null>(null);
  const [overflowing, setOverflowing] = useState<boolean>(false);
  const [chunks, setChunks] = useState<TextChunk[]>(() =>
    text ? [{ id: 0, text, fresh: false }] : [],
  );

  useEffect(() => {
    const prev = prevTextRef.current;
    if (text === prev) return;
    prevTextRef.current = text;

    if (!text) {
      setChunks([]);
      return;
    }

    if (prev && text.startsWith(prev)) {
      const added = text.slice(prev.length);
      setChunks((cur) => {
        const merged = [...cur];
        if (merged.length > 8) {
          const headText = merged
            .slice(0, merged.length - 7)
            .map((c) => c.text)
            .join("");
          const tail = merged.slice(merged.length - 7);
          return [
            { id: 0, text: headText, fresh: false },
            ...tail,
            { id: nextIdRef.current++, text: added, fresh: true },
          ];
        }
        merged.push({ id: nextIdRef.current++, text: added, fresh: true });
        return merged;
      });
      return;
    }

    const prefixBytes = prev ? commonPrefixLen(prev, text) : 0;
    const stableHead = prefixBytes > 0 ? text.slice(0, prefixBytes) : "";
    const changedTail = text.slice(prefixBytes);
    const nextChunks: TextChunk[] = [];
    if (stableHead) {
      nextChunks.push({ id: 0, text: stableHead, fresh: false });
    }
    if (changedTail) {
      nextChunks.push({ id: nextIdRef.current++, text: changedTail, fresh: true });
    }
    setChunks(nextChunks);
  }, [text]);

  useEffect(() => {
    const outer = outerRef.current;
    const inner = innerRef.current;
    if (!outer || !inner) return;
    setOverflowing(inner.scrollWidth > outer.clientWidth + 2);
  }, [chunks, text]);

  return (
    <div
      ref={outerRef}
      className={`shion-stream-viewport ${overflowing ? "is-overflow" : ""} ${toneClass}`.trim()}
    >
      <span ref={innerRef} className="shion-stream-track">
        {chunks.map((chunk) => (
          <span
            key={chunk.id}
            className={chunk.fresh ? "shion-stream-fresh" : "shion-stream-stable"}
          >
            {chunk.text}
          </span>
        ))}
      </span>
    </div>
  );
}

export function OverlayBubbleView({
  overlayStyle,
  pose,
  kind,
  text,
  badgeText,
  speakingActive,
  audioLevel = 0,
  audioLevelRef,
}: OverlayBubbleViewProps) {
  const showWave =
    kind === "listening" ||
    kind === "recording" ||
    kind === "polishing" ||
    kind === "meeting_rec" ||
    kind === "meeting_proc";
  const waveMode: WaveVisualMode =
    kind === "polishing" || kind === "meeting_proc"
      ? "polishing"
      : kind === "meeting_rec"
        ? "meeting"
        : speakingActive
          ? "speaking"
          : "listening";
  const isSuccess = kind === "done" || kind === "copied";
  const isError = kind === "error";
  const toneClass = isError ? "err" : isSuccess ? "strong" : "";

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
      {showWave && (
        <BlueRibbonWave
          speakingActive={speakingActive}
          audioLevel={audioLevel}
          audioLevelRef={audioLevelRef}
          variant={kind === "meeting_rec" ? "meeting" : "blue"}
          mode={waveMode}
          width={94}
          height={34}
        />
      )}
      {badgeText && <span className="bubble-meta-pill">{badgeText}</span>}
      <StreamingFadeText text={text} toneClass={toneClass} />
    </>
  );

  if (overlayStyle === "minimal") {
    return (
      <div className={`minimal-bubble kind-${kind} ${speakingActive ? "speaking" : ""}`}>
        {bubbleContent}
      </div>
    );
  }

  const rigState: ShionRigState = isError
    ? "error"
    : isSuccess
      ? "done"
      : kind === "polishing" || kind === "meeting_proc"
        ? "polishing"
        : kind === "meeting_rec"
          ? speakingActive
            ? "meeting"
            : "listening"
          : speakingActive
            ? "speaking"
            : "listening";

  return (
    <div className={`shion-stage kind-${kind}`}>
      {PRIVACY_PEEK_POSES.has(pose) ? (
        <ShionSprite pose={pose} size={84} mirror={false} steady className="shion-sprite" />
      ) : (
        <ShionOverlayAvatar
          state={rigState}
          speakingActive={speakingActive}
          audioLevel={audioLevel}
          audioLevelRef={audioLevelRef}
          size={84}
          className="shion-sprite"
        />
      )}
      <div className={`shion-bubble kind-${kind} ${speakingActive ? "speaking" : ""}`}>
        {bubbleContent}
      </div>
    </div>
  );
}
