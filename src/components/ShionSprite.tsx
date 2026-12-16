import { memo, useEffect, useRef } from "react";
import { SHION_POSES, SHION_POSE_NO_FLIP, type ShionPoseKey } from "./AppIcon";

export interface ShionSpriteProps {
  pose: ShionPoseKey;
  size?: number;
  mirror?: boolean;
  steady?: boolean;
  className?: string;
  alt?: string;
}

type DecodedTexture = HTMLImageElement | ImageBitmap;

const WRITE_POSES: ReadonlySet<ShionPoseKey> = new Set([
  "writeA",
  "writeMid",
  "writeB",
  "writeC",
  "writeFlip",
]);

const THINK_POSES: ReadonlySet<ShionPoseKey> = new Set([
  "think",
  "vibeCode",
  "vibeCodeBlink",
  "pickUp",
  "toss",
]);

const BLINK_POSES: ReadonlySet<ShionPoseKey> = new Set([
  "blink",
  "faceLeftBlink",
  "vibeCodeBlink",
]);

const SUCCESS_POSES: ReadonlySet<ShionPoseKey> = new Set(["success", "catch"]);

const textureCache = new Map<ShionPoseKey, DecodedTexture>();
const loadingPoses = new Set<ShionPoseKey>();
const textureReadyListeners = new Set<() => void>();
let preloadStarted = false;

function notifyTextureReady(): void {
  textureReadyListeners.forEach((listener) => {
    try {
      listener();
    } catch {
      // Ignore stale listener errors.
    }
  });
}

function loadSingleTexture(pose: ShionPoseKey, highPriority = false): void {
  if (typeof window === "undefined" || textureCache.has(pose) || loadingPoses.has(pose)) return;
  loadingPoses.add(pose);

  const img = new Image();
  img.decoding = highPriority ? "sync" : "async";

  const onLoaded = () => {
    loadingPoses.delete(pose);
    if (!textureCache.has(pose)) {
      textureCache.set(pose, img);
      notifyTextureReady();
    }
    if (typeof createImageBitmap === "function") {
      void createImageBitmap(img)
        .then((bmp) => {
          textureCache.set(pose, bmp);
          notifyTextureReady();
        })
        .catch(() => {});
    }
  };

  img.onload = onLoaded;
  img.onerror = () => {
    loadingPoses.delete(pose);
  };
  img.src = SHION_POSES[pose];

  if (img.complete && img.naturalWidth > 0) {
    onLoaded();
  }
}

const PRIORITY_POSES: readonly ShionPoseKey[] = ["faceLeft", "vibeCode", "think", "listen"];

/** Preload & GPU-decode Shion sprite bitmaps with priority poses first for instant hero paint. */
export function preloadShionPoses(): void {
  if (preloadStarted || typeof window === "undefined") return;
  preloadStarted = true;

  PRIORITY_POSES.forEach((pose) => loadSingleTexture(pose, true));

  const remaining = (Object.keys(SHION_POSES) as ShionPoseKey[]).filter(
    (pose) => !PRIORITY_POSES.includes(pose),
  );
  const loadRemaining = () => {
    remaining.forEach((pose) => loadSingleTexture(pose, false));
  };

  const ric = (window as Window & { requestIdleCallback?: (cb: () => void) => number })
    .requestIdleCallback;
  if (typeof ric === "function") {
    ric(loadRemaining);
  } else {
    window.setTimeout(loadRemaining, 180);
  }
}

preloadShionPoses();

function drawFourPointStar(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  r: number,
  color: string,
  alpha: number,
  rotRad: number,
): void {
  if (alpha <= 0.01 || r <= 0.4) return;
  ctx.save();
  ctx.translate(x, y);
  if (rotRad !== 0) ctx.rotate(rotRad);
  ctx.scale(r, r);
  ctx.globalAlpha = Math.max(0, Math.min(1, alpha));
  ctx.fillStyle = color;
  ctx.beginPath();
  ctx.moveTo(0, -1);
  ctx.quadraticCurveTo(0.14, -0.16, 0.94, 0);
  ctx.quadraticCurveTo(0.14, 0.14, 0, 1);
  ctx.quadraticCurveTo(-0.14, 0.14, -0.94, 0);
  ctx.quadraticCurveTo(-0.14, -0.16, 0, -1);
  ctx.closePath();
  ctx.fill();
  ctx.restore();
}

/**
 * True 60 FPS HiDPI Canvas 2D sprite & VFX renderer.
 * Draws a single crisp pre-decoded pose per frame (zero double-image ghosting)
 * with grounded elastic transitions, smooth micro-motion, and particle flourishes.
 */
export const ShionSprite = memo(function ShionSprite({
  pose,
  size = 152,
  mirror = false,
  steady = false,
  className = "",
  alt = "Shion",
}: ShionSpriteProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const poseRef = useRef<ShionPoseKey>(pose);
  const prevPoseRef = useRef<ShionPoseKey | null>(null);
  const blendStartRef = useRef<number>(0);
  const mirrorRef = useRef<boolean>(mirror);
  const steadyRef = useRef<boolean>(steady);
  const sizeRef = useRef<number>(size);
  const enterTsRef = useRef<number>(typeof performance !== "undefined" ? performance.now() : 0);
  const wasBlinkRef = useRef<boolean>(false);
  const restartLoopRef = useRef<(() => void) | null>(null);

  mirrorRef.current = mirror;
  steadyRef.current = steady;
  sizeRef.current = size;

  useEffect(() => {
    preloadShionPoses();
    loadSingleTexture(pose, true);
    if (poseRef.current !== pose) {
      const prevWasBlink = BLINK_POSES.has(poseRef.current);
      const nextIsBlink = BLINK_POSES.has(pose);
      prevPoseRef.current = poseRef.current;
      blendStartRef.current = typeof performance !== "undefined" ? performance.now() : 0;
      poseRef.current = pose;
      if (!prevWasBlink && !nextIsBlink) {
        enterTsRef.current = blendStartRef.current;
      }
      wasBlinkRef.current = nextIsBlink;
      restartLoopRef.current?.();
    }
  }, [pose]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof window === "undefined") return;
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) return;

    const media = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    let rafId: number | null = null;
    let timeAccum = 0;
    let lastTs = performance.now();

    const syncCanvasResolution = () => {
      const s = sizeRef.current;
      const dpr = Math.min(window.devicePixelRatio || 1, 2.5);
      const targetW = Math.max(1, Math.round(s * dpr));
      const targetH = Math.max(1, Math.round(s * dpr));
      if (canvas.width !== targetW || canvas.height !== targetH) {
        canvas.width = targetW;
        canvas.height = targetH;
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.imageSmoothingEnabled = true;
      ctx.imageSmoothingQuality = "high";
      return s;
    };

    const drawFrame = (now: number, reducedMotion: boolean): boolean => {
      const s = syncCanvasResolution();
      ctx.clearRect(0, 0, s, s);

      const activePose = poseRef.current;
      const tex = textureCache.get(activePose);
      if (!tex) return true;

      const flip = mirrorRef.current && !SHION_POSE_NO_FLIP.has(activePose) ? -1 : 1;
      const sec = timeAccum * 0.001;
      const sinceEnter = Math.max(0, now - enterTsRef.current);

      if (steadyRef.current) {
        const pivotX = s * 0.5;
        const pivotY = s * 0.925;
        const prevPose = prevPoseRef.current;
        const prevTex = prevPose ? textureCache.get(prevPose) : undefined;
        const isBlinkBlend =
          BLINK_POSES.has(activePose) || (prevPose !== null && BLINK_POSES.has(prevPose));
        const blendMs = isBlinkBlend ? 55 : 140;

        if (!reducedMotion && prevPose && prevPose !== activePose && prevTex) {
          const rawT = Math.min(1, Math.max(0, (now - blendStartRef.current) / blendMs));
          if (rawT < 1) {
            const eased = 1 - Math.pow(1 - rawT, 3);
            ctx.save();
            ctx.translate(pivotX, pivotY);
            ctx.scale(flip, 1);
            ctx.globalAlpha = 1 - eased;
            ctx.drawImage(prevTex, -pivotX, -pivotY, s, s);
            ctx.globalAlpha = eased;
            ctx.drawImage(tex, -pivotX, -pivotY, s, s);
            ctx.restore();
            return true;
          }
        }

        prevPoseRef.current = null;
        ctx.save();
        ctx.translate(pivotX, pivotY);
        ctx.scale(flip, 1);
        ctx.globalAlpha = 1;
        ctx.drawImage(tex, -pivotX, -pivotY, s, s);
        ctx.restore();
        return false;
      }

      let sx = 1;
      let sy = 1;
      let rotRad = 0;
      const shiftX = 0;

      if (!reducedMotion) {
        // Gentle grounded breathing around shared bottom anchor (no vertical/horizontal drift).
        const breath = Math.sin(sec * ((2 * Math.PI) / 4.8));
        sx = 1 - 0.0022 * breath;
        sy = 1 + 0.0052 * breath;

        // Smooth 160ms elastic settle on non-blink pose changes (no cross-fade ghosting).
        if (!BLINK_POSES.has(activePose) && sinceEnter < 160) {
          const p = sinceEnter / 160;
          const settle = Math.sin(p * Math.PI) * (1 - p) * 0.022;
          sx *= 1 + settle * 0.7;
          sy *= 1 - settle * 0.55;
        }

        if (WRITE_POSES.has(activePose)) {
          const wave = Math.sin(sec * ((2 * Math.PI) / 1.1));
          rotRad += 0.015 * wave; // ~0.86 deg smooth pen cadence
        }

        if (activePose === "confused" && sinceEnter < 460) {
          const p = sinceEnter / 460;
          rotRad += -0.042 * Math.sin(p * Math.PI * 2) * (1 - p);
        }
      }

      const pivotX = s * 0.5;
      const pivotY = s * 0.925;

      ctx.save();
      ctx.translate(pivotX + shiftX, pivotY);
      if (rotRad !== 0) ctx.rotate(rotRad);
      ctx.scale(sx * flip, sy);
      ctx.drawImage(tex, -pivotX, -pivotY, s, s);
      ctx.restore();

      if (reducedMotion) return false;

      // Subtle 60fps Canvas VFX layers (calibrated to sprite scale `s`)
      if (WRITE_POSES.has(activePose)) {
        const dir = flip;
        for (let i = 0; i < 3; i++) {
          const k = ((sec * 2.1 + i * 0.31) % 1);
          const alpha = k < 0.06 ? k / 0.06 : Math.sin(k * Math.PI) * 0.72;
          const sxPos = s * (dir > 0 ? 0.25 : 0.75) - dir * s * 0.14 * k;
          const syPos = s * (0.72 + i * 0.065) - s * 0.03 * k;
          const len = s * (0.065 + 0.035 * k);
          ctx.save();
          ctx.translate(sxPos, syPos);
          ctx.rotate((0.46 - i * 0.18) * dir);
          ctx.globalAlpha = Math.max(0, Math.min(1, alpha));
          ctx.strokeStyle = "#4c91fc";
          ctx.lineWidth = Math.max(1.4, s * 0.017);
          ctx.lineCap = "round";
          ctx.beginPath();
          ctx.moveTo(-len, 0);
          ctx.lineTo(0, 0);
          ctx.stroke();
          ctx.restore();
        }
      } else if (THINK_POSES.has(activePose)) {
        const pulseA = 0.5 + 0.5 * Math.sin(sec * 3.1);
        const pulseB = 0.5 + 0.5 * Math.cos(sec * 2.4 + 0.9);
        drawFourPointStar(
          ctx,
          s * (flip > 0 ? 0.8 : 0.2),
          s * 0.24,
          s * (0.036 + 0.014 * pulseA),
          "#6cb8ff",
          0.35 + 0.45 * pulseA,
          sec * 0.35,
        );
        drawFourPointStar(
          ctx,
          s * (flip > 0 ? 0.22 : 0.78),
          s * 0.28,
          s * (0.025 + 0.011 * pulseB),
          "#ffca62",
          0.3 + 0.4 * pulseB,
          -sec * 0.4,
        );
      } else if (SUCCESS_POSES.has(activePose) && sinceEnter < 720) {
        const k = sinceEnter / 720;
        const easeOut = 1 - (1 - k) * (1 - k);
        const alpha = Math.sin(k * Math.PI);
        const sparks = [
          { dx: -0.34, dy: -0.52, col: "#5aa7ff", baseR: 0.045 },
          { dx: 0.34, dy: -0.46, col: "#ffbf4b", baseR: 0.05 },
          { dx: -0.28, dy: -0.2, col: "#7dd3fc", baseR: 0.034 },
          { dx: 0.32, dy: -0.18, col: "#60a5fa", baseR: 0.036 },
        ];
        sparks.forEach((sp, idx) => {
          drawFourPointStar(
            ctx,
            s * (0.5 + sp.dx * (0.55 + 0.55 * easeOut)),
            s * (0.72 + sp.dy * (0.55 + 0.55 * easeOut) + 0.08 * k * k),
            s * sp.baseR * Math.max(0.2, Math.sin(k * Math.PI)),
            sp.col,
            alpha,
            k * 1.4 + idx,
          );
        });
      }
      return true;
    };

    const tick = (now: number) => {
      if (document.hidden) {
        rafId = null;
        return;
      }
      const reduced = Boolean(media?.matches);
      const dt = Math.min(100, Math.max(0, now - lastTs));
      lastTs = now;
      if (!reduced) {
        timeAccum += dt;
      }
      const texReady = textureCache.has(poseRef.current);
      const needsMore = drawFrame(now, reduced);

      if ((reduced && texReady) || (!needsMore && texReady)) {
        rafId = null;
        return;
      }
      rafId = window.requestAnimationFrame(tick);
    };

    const start = () => {
      if (rafId !== null || document.hidden) return;
      lastTs = performance.now();
      rafId = window.requestAnimationFrame(tick);
    };
    restartLoopRef.current = start;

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

    const onTextureReady = () => {
      if (!document.hidden) {
        drawFrame(performance.now(), Boolean(media?.matches));
        start();
      }
    };
    textureReadyListeners.add(onTextureReady);

    start();
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      textureReadyListeners.delete(onTextureReady);
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  return (
    <canvas
      ref={canvasRef}
      role="img"
      aria-label={alt}
      className={`shion-sprite-stage ${className}`.trim()}
      style={{ width: size, height: size }}
    />
  );
});
