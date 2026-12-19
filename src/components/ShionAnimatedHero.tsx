import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useAppStore } from "../stores/appStore";
import { playRubberDuckSqueak } from "../utils/rubberDuckSfx";
import type { ShionPoseKey } from "./AppIcon";
import { ShionSprite } from "./ShionSprite";

export type ShionHeroScenario = "voice" | "meeting" | "engine" | "prompts";
export type ShionHeroLiveState = "idle" | "listening" | "polishing" | "recording" | "processing";

export interface ShionTimelineFrame {
  pose: ShionPoseKey;
  ms: number;
}

const SCENARIO_SEQUENCES: Record<ShionHeroScenario, ShionTimelineFrame[]> = {
  voice: [
    { pose: "faceFront", ms: 5200 },
    { pose: "faceFrontBlink", ms: 140 },
    { pose: "faceFront", ms: 4200 },
    { pose: "faceFrontBlink", ms: 140 },
  ],
  meeting: [
    { pose: "faceLeft", ms: 5800 },
    { pose: "faceLeftBlink", ms: 120 },
    { pose: "pause", ms: 5200 },
    { pose: "listenNod", ms: 2600 },
    { pose: "blink", ms: 120 },
  ],
  engine: [
    { pose: "faceLeft", ms: 6000 },
    { pose: "faceLeftBlink", ms: 120 },
    { pose: "think", ms: 4600 },
    { pose: "success", ms: 4400 },
    { pose: "blink", ms: 120 },
  ],
  prompts: [
    { pose: "faceLeft", ms: 6000 },
    { pose: "faceLeftBlink", ms: 120 },
    { pose: "think", ms: 4800 },
    { pose: "vibeCode", ms: 4600 },
    { pose: "vibeCodeBlink", ms: 120 },
  ],
};

const LIVE_SEQUENCES: Record<Exclude<ShionHeroLiveState, "idle">, ShionTimelineFrame[]> = {
  listening: [
    { pose: "listenNod", ms: 520 },
    { pose: "writeA", ms: 220 },
    { pose: "writeMid", ms: 180 },
    { pose: "writeB", ms: 220 },
    { pose: "writeMid", ms: 180 },
    { pose: "writeC", ms: 280 },
    { pose: "writeFlip", ms: 420 },
    { pose: "pause", ms: 700 },
  ],
  recording: [
    { pose: "writeA", ms: 240 },
    { pose: "writeMid", ms: 190 },
    { pose: "writeB", ms: 240 },
    { pose: "writeMid", ms: 190 },
    { pose: "writeC", ms: 300 },
    { pose: "writeFlip", ms: 460 },
    { pose: "pause", ms: 900 },
  ],
  polishing: [
    { pose: "pickUp", ms: 520 },
    { pose: "vibeCode", ms: 1800 },
    { pose: "vibeCodeBlink", ms: 120 },
    { pose: "think", ms: 1800 },
  ],
  processing: [
    { pose: "pickUp", ms: 560 },
    { pose: "think", ms: 2000 },
    { pose: "vibeCode", ms: 2000 },
    { pose: "vibeCodeBlink", ms: 120 },
  ],
};

export function ShionAnimatedHero({
  scenario,
  liveState = "idle",
  size = 152,
  className = "",
}: {
  scenario: ShionHeroScenario;
  liveState?: ShionHeroLiveState;
  size?: number;
  className?: string;
}) {
  const { snapshot, wt, isMeetingRecording } = useAppStore();
  const frames =
    liveState !== "idle" ? LIVE_SEQUENCES[liveState] : SCENARIO_SEQUENCES[scenario];
  const [frameIdx, setFrameIdx] = useState<number>(0);

  const [squishActive, setSquishActive] = useState(false);
  const [squishLane, setSquishLane] = useState<0 | 1>(0);
  const [bubbleVisible, setBubbleVisible] = useState(false);
  const squishTimerRef = useRef<number | null>(null);
  const bubbleTimerRef = useRef<number | null>(null);

  useEffect(() => {
    setFrameIdx(0);
  }, [scenario, liveState]);

  useEffect(() => {
    return () => {
      if (squishTimerRef.current !== null) window.clearTimeout(squishTimerRef.current);
      if (bubbleTimerRef.current !== null) window.clearTimeout(bubbleTimerRef.current);
    };
  }, []);

  useEffect(() => {
    if (frames.length <= 1 || typeof window === "undefined") return;

    let rafId: number | null = null;
    let idx = 0;
    let elapsed = 0;
    let lastTs = performance.now();

    const tick = (now: number) => {
      if (document.hidden) {
        rafId = null;
        return;
      }

      const dt = Math.min(100, Math.max(0, now - lastTs));
      lastTs = now;
      elapsed += dt;

      const currentDur = frames[idx % frames.length]?.ms ?? 1000;
      if (elapsed >= currentDur) {
        elapsed = elapsed % currentDur;
        idx = (idx + 1) % frames.length;
        setFrameIdx(idx);
      }

      rafId = window.requestAnimationFrame(tick);
    };

    const start = () => {
      if (rafId !== null || document.hidden) return;
      lastTs = performance.now();
      rafId = window.requestAnimationFrame(tick);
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
  }, [frames]);

  const handleBoop = () => {
    const canSqueak =
      liveState === "idle" && snapshot?.phase !== "listening" && !isMeetingRecording;
    if (canSqueak) {
      playRubberDuckSqueak();
    }

    setSquishActive(true);
    setSquishLane((prev) => (prev === 0 ? 1 : 0));
    setBubbleVisible(true);

    if (squishTimerRef.current !== null) window.clearTimeout(squishTimerRef.current);
    squishTimerRef.current = window.setTimeout(() => {
      setSquishActive(false);
    }, 1250);

    if (bubbleTimerRef.current !== null) window.clearTimeout(bubbleTimerRef.current);
    bubbleTimerRef.current = window.setTimeout(() => {
      setBubbleVisible(false);
    }, 2600);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      handleBoop();
    }
  };

  const basePose = frames[frameIdx % frames.length]?.pose ?? "faceLeft";
  const currentPose: ShionPoseKey = squishActive ? "faceFrontSquish" : basePose;
  const todayCount = snapshot?.today_utterance_count ?? 0;

  return (
    <div
      role="button"
      tabIndex={0}
      aria-label={wt.duckAriaLabel}
      className={`shion-duck-stage ${className}`.trim()}
      style={{ width: size, height: size }}
      onClick={handleBoop}
      onKeyDown={handleKeyDown}
    >
      <div
        className={`shion-duck-bubble ${bubbleVisible ? "is-visible" : ""}`}
        aria-live="polite"
      >
        {wt.duckBubble(todayCount)}
      </div>
      <div
        className={`shion-duck-body ${
          squishActive ? (squishLane === 0 ? "is-squish-a" : "is-squish-b") : ""
        }`}
      >
        <ShionSprite pose={currentPose} size={size} mirror className="shion-duck-sprite" />
      </div>
    </div>
  );
}
