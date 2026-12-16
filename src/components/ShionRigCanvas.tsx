import { memo, useEffect, useRef, type MutableRefObject } from "react";
import rigBaseUrl from "../assets/shion/rig/shion-rig-base.png";
import rigAhogeUrl from "../assets/shion/rig/shion-rig-ahoge.png";
import rigEyesClosedUrl from "../assets/shion/rig/shion-rig-eyes-closed.png";
import rigPenHandUrl from "../assets/shion/rig/shion-rig-pen-hand.png";

export type ShionRigState =
  | "listening"
  | "speaking"
  | "polishing"
  | "done"
  | "error"
  | "meeting";

export interface ShionRigCanvasProps {
  state: ShionRigState;
  speakingActive: boolean;
  audioLevel?: number;
  audioLevelRef?: MutableRefObject<number>;
  size?: number;
  className?: string;
  alt?: string;
}

type RigLayerKey = "base" | "ahoge" | "eyesClosed" | "penHand";
type DecodedTex = HTMLImageElement | ImageBitmap;

const RIG_SOURCES: Record<RigLayerKey, string> = {
  base: rigBaseUrl,
  ahoge: rigAhogeUrl,
  eyesClosed: rigEyesClosedUrl,
  penHand: rigPenHandUrl,
};

// Measured exact anchors normalized to 480x480 master canvas.
const AHOGE_PIVOT = { x: 233.5 / 480, y: 81.5 / 480 };
const WRIST_PIVOT = { x: 204.0 / 480, y: 384.0 / 480 };
const PEN_NIB = { x: 254.0 / 480, y: 364.0 / 480 };

const DEG_TO_RAD = Math.PI / 180;
const clamp = (v: number, lo: number, hi: number) => (v < lo ? lo : v > hi ? hi : v);
const expLerp = (cur: number, dst: number, speed: number, dt: number) =>
  cur + (dst - cur) * (1 - Math.exp(-speed * dt));

const rigTextures = new Map<RigLayerKey, DecodedTex>();
const rigLoading = new Set<RigLayerKey>();
const rigListeners = new Set<() => void>();
let rigPreloadStarted = false;

function notifyRigListeners(): void {
  rigListeners.forEach((fn) => {
    try {
      fn();
    } catch {
      // Ignore unmounted listener.
    }
  });
}

function loadRigLayer(key: RigLayerKey): void {
  if (typeof window === "undefined" || rigTextures.has(key) || rigLoading.has(key)) return;
  rigLoading.add(key);

  const img = new Image();
  img.decoding = "sync";

  const onReady = () => {
    rigLoading.delete(key);
    if (!rigTextures.has(key)) {
      rigTextures.set(key, img);
      notifyRigListeners();
    }
    if (typeof createImageBitmap === "function") {
      void createImageBitmap(img)
        .then((bmp) => {
          rigTextures.set(key, bmp);
          notifyRigListeners();
        })
        .catch(() => {});
    }
  };

  img.onload = onReady;
  img.onerror = () => {
    rigLoading.delete(key);
  };
  img.src = RIG_SOURCES[key];

  if (img.complete && img.naturalWidth > 0) {
    onReady();
  }
}

export function preloadShionRigLayers(): void {
  if (rigPreloadStarted || typeof window === "undefined") return;
  rigPreloadStarted = true;
  (Object.keys(RIG_SOURCES) as RigLayerKey[]).forEach(loadRigLayer);
}

preloadShionRigLayers();

function drawSparkle(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  r: number,
  color: string,
  alpha: number,
  rotRad: number,
): void {
  if (alpha <= 0.01 || r <= 0.35) return;
  ctx.save();
  ctx.translate(x, y);
  if (rotRad !== 0) ctx.rotate(rotRad);
  ctx.scale(r, r);
  ctx.globalAlpha = clamp(alpha, 0, 1);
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
 * True 60-240Hz VSync articulated 4-layer character rig.
 * - Base (head, hair, torso, notebook, left hand) stays 100.0% opaque and rock-steady (0px sway, 0% flicker).
 * - Eyelids blink natively by alpha-compositing over opaque base (total opacity stays 100%).
 * - Pen + right hand articulate around wrist pivot in real time with voice energy.
 * - Ahoge cowlick responds with a damped second-order rotational spring around its crown stem pivot.
 */
export const ShionRigCanvas = memo(function ShionRigCanvas({
  state,
  speakingActive,
  audioLevel = 0,
  audioLevelRef,
  size = 84,
  className = "",
  alt = "Shion",
}: ShionRigCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const stateRef = useRef<ShionRigState>(state);
  const speakingRef = useRef<boolean>(speakingActive);
  const levelRef = useRef<number>(audioLevel);
  const extLevelRef = useRef<MutableRefObject<number> | undefined>(audioLevelRef);
  const sizeRef = useRef<number>(size);

  const prevStateRef = useRef<ShionRigState>(state);
  const doneEnterAtRef = useRef<number>(0);
  const ahogeImpulseRef = useRef<number>(0);
  const doubleBlinkPendingRef = useRef<boolean>(false);

  stateRef.current = state;
  speakingRef.current = speakingActive;
  levelRef.current = audioLevel;
  extLevelRef.current = audioLevelRef;
  sizeRef.current = size;

  useEffect(() => {
    preloadShionRigLayers();
    if (prevStateRef.current !== state) {
      prevStateRef.current = state;
      if (state === "done") {
        doneEnterAtRef.current = performance.now();
        ahogeImpulseRef.current = 8.0 * DEG_TO_RAD;
      } else if (state === "speaking" || state === "meeting") {
        ahogeImpulseRef.current = 4.2 * DEG_TO_RAD;
      }
    }
  }, [state]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof window === "undefined") return;
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) return;

    const media = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    let rafId: number | null = null;
    let lastTs = performance.now();
    let clockSec = 0;

    // Blink scheduler state.
    let nextBlinkInSec = 2.6 + Math.random() * 1.8;
    let blinkTimerSec = -1; // >= 0 while a 200ms blink envelope is active
    const BLINK_CLOSE_S = 0.065;
    const BLINK_HOLD_S = 0.04;
    const BLINK_OPEN_S = 0.095;
    const BLINK_TOTAL_S = BLINK_CLOSE_S + BLINK_HOLD_S + BLINK_OPEN_S;

    // Continuous spring & writing states.
    let writeEnergy = 0;
    let writePhase = 0;
    let lineProgress = 0;
    let lineForward = true;
    let penDxPx = 0;
    let penDyPx = 0;
    let penRotRad = 0;

    let ahogeAngleRad = 0;
    let ahogeVelRad = 0;

    const syncCanvas = () => {
      const s = sizeRef.current;
      const dpr = Math.min(window.devicePixelRatio || 1, 2.5);
      const tw = Math.max(1, Math.round(s * dpr));
      const th = Math.max(1, Math.round(s * dpr));
      if (canvas.width !== tw || canvas.height !== th) {
        canvas.width = tw;
        canvas.height = th;
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.imageSmoothingEnabled = true;
      ctx.imageSmoothingQuality = "high";
      return s;
    };

    const drawStill = (s: number) => {
      const baseTex = rigTextures.get("base");
      const penTex = rigTextures.get("penHand");
      const ahogeTex = rigTextures.get("ahoge");
      ctx.clearRect(0, 0, s, s);
      if (baseTex) ctx.drawImage(baseTex, 0, 0, s, s);
      if (penTex) ctx.drawImage(penTex, 0, 0, s, s);
      if (ahogeTex) ctx.drawImage(ahogeTex, 0, 0, s, s);
    };

    const tick = (now: number) => {
      if (document.hidden) {
        rafId = null;
        return;
      }

      const reduced = Boolean(media?.matches);
      const s = syncCanvas();
      if (reduced) {
        drawStill(s);
        rafId = null;
        return;
      }

      const dt = clamp((now - lastTs) * 0.001, 0.0005, 0.05);
      lastTs = now;
      clockSec += dt;

      const curState = stateRef.current;
      const isWritingMode =
        curState === "speaking" || curState === "meeting" || speakingRef.current;
      const rawRms = Math.max(0, extLevelRef.current ? extLevelRef.current.current : levelRef.current);
      const perceptual = Math.min(1, Math.log1p(rawRms * 46) / Math.log1p(4.8));

      const targetEnergy = isWritingMode
        ? clamp(0.28 + perceptual * 0.72, 0.25, 1.0)
        : 0;
      writeEnergy = expLerp(writeEnergy, targetEnergy, targetEnergy > writeEnergy ? 11.0 : 5.5, dt);

      // Consume pending rotational impulse on ahoge.
      if (ahogeImpulseRef.current !== 0) {
        ahogeVelRad += ahogeImpulseRef.current * 8.5;
        ahogeImpulseRef.current = 0;
      }

      // Compute blink envelope alpha (0 = open, 1 = closed).
      let blinkAlpha = 0;
      if (blinkTimerSec >= 0) {
        blinkTimerSec += dt;
        if (blinkTimerSec < BLINK_CLOSE_S) {
          const u = blinkTimerSec / BLINK_CLOSE_S;
          blinkAlpha = 1 - Math.pow(1 - u, 2.2);
        } else if (blinkTimerSec < BLINK_CLOSE_S + BLINK_HOLD_S) {
          blinkAlpha = 1;
        } else if (blinkTimerSec < BLINK_TOTAL_S) {
          const u = (blinkTimerSec - BLINK_CLOSE_S - BLINK_HOLD_S) / BLINK_OPEN_S;
          blinkAlpha = Math.pow(1 - u, 2.0);
        } else {
          blinkTimerSec = -1;
          if (doubleBlinkPendingRef.current) {
            doubleBlinkPendingRef.current = false;
            nextBlinkInSec = 0.09;
          } else {
            nextBlinkInSec = 3.0 + Math.random() * 2.2;
          }
        }
      } else {
        nextBlinkInSec -= dt;
        if (nextBlinkInSec <= 0) {
          blinkTimerSec = 0;
          doubleBlinkPendingRef.current = Math.random() < 0.22;
        }
      }

      // Gentle happy squint flash right after entering `done`.
      if (curState === "done") {
        const sinceDoneSec = (now - doneEnterAtRef.current) * 0.001;
        if (sinceDoneSec >= 0.04 && sinceDoneSec <= 0.34) {
          const u = (sinceDoneSec - 0.04) / 0.3;
          blinkAlpha = Math.max(blinkAlpha, Math.sin(u * Math.PI) * 0.92);
        }
      }

      // Compute continuous pen + wrist articulation targets (in 480px master coordinates -> scale by s/480).
      let dstDx = 0;
      let dstDy = 0;
      let dstPenRot = 0;

      if (curState === "polishing") {
        // Lift pen gently and hover with slow calm breathing.
        dstDx = -1.2;
        dstDy = -3.4 + Math.sin(clockSec * 2.4) * 0.9;
        dstPenRot = (-5.5 + Math.sin(clockSec * 2.0) * 1.4) * DEG_TO_RAD;
      } else if (curState === "done") {
        dstDx = -1.0;
        dstDy = -2.2;
        dstPenRot = -3.6 * DEG_TO_RAD;
      } else if (curState === "error") {
        dstDx = 0;
        dstDy = 1.6;
        dstPenRot = 2.4 * DEG_TO_RAD;
      } else if (writeEnergy > 0.02) {
        // Continuous audio-driven cursive motion across the notebook (~-18 deg line slant).
        writePhase += dt * (2.4 + 10.5 * writeEnergy);
        const lineSpeed = (0.16 + 0.38 * writeEnergy) * dt;
        if (lineForward) {
          lineProgress += lineSpeed;
          if (lineProgress >= 1) {
            lineProgress = 1;
            lineForward = false;
          }
        } else {
          // Crisp smooth carriage return sweep back to line start.
          lineProgress -= dt * 2.4;
          if (lineProgress <= 0) {
            lineProgress = 0;
            lineForward = true;
          }
        }
        const scan = lineProgress - 0.35; // [-0.35 .. +0.65] -> gentle right-up sweep along notebook
        const curlX = Math.sin(writePhase) * 1.45 + Math.cos(writePhase * 2.1) * 0.55;
        const curlY = Math.sin(writePhase * 2.0 + 0.5) * 1.55;
        const env = writeEnergy;
        dstDx = clamp((scan * 3.8 + curlX) * env, -4.4, 4.4);
        dstDy = clamp((-scan * 1.2 + curlY) * env, -4.2, 4.2);
        dstPenRot = clamp((Math.sin(writePhase) * 4.2 + scan * 2.2) * env, -5.5, 5.5) * DEG_TO_RAD;
      }

      const posSpeed = isWritingMode ? 20.0 : 9.0;
      penDxPx = expLerp(penDxPx, dstDx, posSpeed, dt);
      penDyPx = expLerp(penDyPx, dstDy, posSpeed, dt);
      penRotRad = expLerp(penRotRad, dstPenRot, posSpeed, dt);

      // Second-order spring physics for ahoge rotation (sub-stepped <= 8ms).
      let targetAhogeDeg = Math.sin(clockSec * 1.5) * 1.6;
      if (curState === "speaking" || curState === "meeting") {
        targetAhogeDeg = 1.6 + writeEnergy * 4.6 + Math.sin(clockSec * 5.2) * (1.2 + 1.8 * writeEnergy);
      } else if (curState === "polishing") {
        targetAhogeDeg = 3.4 + Math.sin(clockSec * 1.9) * 1.4;
      } else if (curState === "done") {
        targetAhogeDeg = 2.8 + Math.sin(clockSec * 2.2) * 1.2;
      } else if (curState === "error") {
        targetAhogeDeg = -6.2 + Math.sin(clockSec * 1.2) * 0.6;
      }
      const targetAhogeRad = targetAhogeDeg * DEG_TO_RAD;

      const ahogeStiff = 140;
      const ahogeDamp = 12;
      let rem = dt;
      while (rem > 0) {
        const sub = rem > 0.008 ? 0.008 : rem;
        const acc = ahogeStiff * (targetAhogeRad - ahogeAngleRad) - ahogeDamp * ahogeVelRad;
        ahogeVelRad += acc * sub;
        ahogeAngleRad = clamp(ahogeAngleRad + ahogeVelRad * sub, -14 * DEG_TO_RAD, 14 * DEG_TO_RAD);
        rem -= sub;
      }

      // Composite all 4 layers cleanly onto the canvas.
      const baseTex = rigTextures.get("base");
      const eyesClosedTex = rigTextures.get("eyesClosed");
      const penTex = rigTextures.get("penHand");
      const ahogeTex = rigTextures.get("ahoge");
      const pxScale = s / 480;

      ctx.clearRect(0, 0, s, s);

      // 1. Rock-steady opaque base (0px drift, 100% alpha).
      if (baseTex) {
        ctx.globalAlpha = 1;
        ctx.drawImage(baseTex, 0, 0, s, s);
      }

      // 2. Eyelid overlay at blinkAlpha (composited directly over opaque base -> 100% total opacity).
      if (eyesClosedTex && blinkAlpha > 0.004) {
        ctx.save();
        ctx.globalAlpha = clamp(blinkAlpha, 0, 1);
        ctx.drawImage(eyesClosedTex, 0, 0, s, s);
        ctx.restore();
      }

      // 3. Articulated right hand + silver pen around wrist pivot.
      if (penTex) {
        const wx = s * WRIST_PIVOT.x;
        const wy = s * WRIST_PIVOT.y;
        ctx.save();
        ctx.translate(wx + penDxPx * pxScale, wy + penDyPx * pxScale);
        if (penRotRad !== 0) ctx.rotate(penRotRad);
        ctx.drawImage(penTex, -wx, -wy, s, s);
        ctx.restore();
      }

      // 4. Spring-driven ahoge cowlick around crown stem pivot.
      if (ahogeTex) {
        const ax = s * AHOGE_PIVOT.x;
        const ay = s * AHOGE_PIVOT.y;
        ctx.save();
        ctx.translate(ax, ay);
        if (ahogeAngleRad !== 0) ctx.rotate(ahogeAngleRad);
        ctx.drawImage(ahogeTex, -ax, -ay, s, s);
        ctx.restore();
      }

      // 5. Subtle pure-GPU accent VFX (zero shadowBlur):
      if (curState === "polishing") {
        // Tiny soft sky-blue pulse near pen nib to signal AI thinking without distracting flash.
        const pulse = 0.5 + 0.5 * Math.sin(clockSec * 4.2);
        const nx = s * PEN_NIB.x + penDxPx * pxScale;
        const ny = s * PEN_NIB.y + penDyPx * pxScale - s * 0.03;
        drawSparkle(ctx, nx - s * 0.04, ny, s * (0.022 + 0.008 * pulse), "#3b82f6", 0.45 + 0.4 * pulse, clockSec * 0.5);
      } else if (curState === "done") {
        const k = clamp((now - doneEnterAtRef.current) / 700, 0, 1);
        if (k < 1) {
          const alpha = Math.sin(k * Math.PI) * 0.88;
          const lift = k * s * 0.05;
          drawSparkle(ctx, s * 0.28, s * 0.62 - lift, s * 0.032, "#3b82f6", alpha, k * 1.1);
          drawSparkle(ctx, s * 0.78, s * 0.52 - lift * 0.8, s * 0.036, "#f59e0b", alpha, -k * 1.2);
        }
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

    const onReady = () => {
      if (!document.hidden && media?.matches) {
        drawStill(syncCanvas());
      }
      start();
    };

    rigListeners.add(onReady);
    start();
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      rigListeners.delete(onReady);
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
