import { useEffect, useState } from "react";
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
    { pose: "faceLeft", ms: 6000 },
    { pose: "faceLeftBlink", ms: 120 },
    { pose: "faceLeft", ms: 5000 },
    { pose: "vibeCode", ms: 5200 },
    { pose: "vibeCodeBlink", ms: 120 },
    { pose: "vibeCode", ms: 3500 },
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
  const frames =
    liveState !== "idle" ? LIVE_SEQUENCES[liveState] : SCENARIO_SEQUENCES[scenario];
  const [frameIdx, setFrameIdx] = useState<number>(0);

  useEffect(() => {
    setFrameIdx(0);
  }, [scenario, liveState]);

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

  const currentPose = frames[frameIdx % frames.length]?.pose ?? "faceLeft";

  return (
    <ShionSprite
      pose={currentPose}
      size={size}
      mirror
      className={`shion-hero-art ${className}`.trim()}
    />
  );
}
