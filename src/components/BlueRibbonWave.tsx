import { useEffect, useRef, type MutableRefObject } from "react";

export type WaveVisualMode = "listening" | "speaking" | "polishing" | "meeting";

interface BlueRibbonWaveProps {
  speakingActive: boolean;
  audioLevel?: number;
  audioLevelRef?: MutableRefObject<number>;
  variant?: "blue" | "meeting";
  mode?: WaveVisualMode;
  width?: number;
  height?: number;
}

const TAU = Math.PI * 2;
const N_STRANDS = 12;
const STEPS = 48;

const clamp = (v: number, lo = 0, hi = 1) => (v < lo ? lo : v > hi ? hi : v);
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const expLerp = (cur: number, dst: number, speed: number, dtSec: number) =>
  cur + (dst - cur) * (1 - Math.exp(-speed * dtSec));

/**
 * Native-refresh-rate 2D canvas multi-strand twisted silk wave (60-240Hz VSync).
 * Uses second-order spring physics, zero-allocation typed geometry tables,
 * zero shadowBlur compositing, and smooth continuous cross-state morphing.
 */
export function BlueRibbonWave({
  speakingActive,
  audioLevel = 0,
  audioLevelRef,
  variant = "blue",
  mode,
  width = 94,
  height = 34,
}: BlueRibbonWaveProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const levelRef = useRef<number>(audioLevel);
  const externalLevelRef = useRef<MutableRefObject<number> | undefined>(audioLevelRef);
  const speakingRef = useRef<boolean>(speakingActive);
  const variantRef = useRef<"blue" | "meeting">(variant);
  const modeRef = useRef<WaveVisualMode | undefined>(mode);

  levelRef.current = audioLevel;
  externalLevelRef.current = audioLevelRef;
  speakingRef.current = speakingActive;
  variantRef.current = variant;
  modeRef.current = mode;

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof window === "undefined") return;
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) return;

    // Precompute resolution-independent geometry lookup tables once to eliminate hot-loop allocations.
    const count = STEPS + 1;
    const xNormTbl = new Float32Array(count);
    const pxTbl = new Float32Array(count);
    const zTbl = new Float32Array(count);
    const envTbl = new Float32Array(count);
    const centerTbl = new Float32Array(count);
    const edgeTbl = new Float32Array(count);
    const reachTbl = new Float32Array(count);
    const s1Tbl = new Float32Array(count);
    const c1Tbl = new Float32Array(count);
    const coreYs = new Float32Array(count);

    for (let i = 0; i <= STEPS; i += 1) {
      const xNorm = i / STEPS;
      const z = Math.sin(Math.PI * xNorm);
      xNormTbl[i] = xNorm;
      zTbl[i] = z;
      envTbl[i] = Math.pow(z, 1.35);
      centerTbl[i] = Math.pow(z, 2.2);
      edgeTbl[i] = Math.pow(z, 1.15);
      reachTbl[i] = Math.sqrt(Math.pow(2 * xNorm - 1, 2) + 0.012) - 0.10954;
      s1Tbl[i] = Math.sin(TAU * 2.25 * (xNorm - 0.21));
      c1Tbl[i] = Math.cos(TAU * 2.25 * (xNorm - 0.21));
    }

    // Per-strand constants.
    const qTbl = new Float32Array(N_STRANDS);
    const pTbl = new Float32Array(N_STRANDS);
    const nearTbl = new Float32Array(N_STRANDS);
    for (let k = 0; k < N_STRANDS; k += 1) {
      const q = k / (N_STRANDS - 1);
      qTbl[k] = q;
      pTbl[k] = -Math.cos(Math.PI * q) * 0.36 + (q * 2 - 1) * 0.64;
      nearTbl[k] = q * q * q;
    }

    let dpr = 1;
    let w = 0;
    let h = 0;
    let minY = 0;
    let maxY = 0;
    let cy = 0;
    let coreLw = 0;
    let haloLw = 0;
    let mainLw = 0;
    let hemLw = 0;
    let midLw = 0;

    const syncResolution = () => {
      const nextDpr = Math.min(4, Math.max(1, window.devicePixelRatio || 1));
      const tw = Math.max(1, Math.round(width * nextDpr));
      const th = Math.max(1, Math.round(height * nextDpr));
      if (canvas.width === tw && canvas.height === th && dpr === nextDpr) return;
      dpr = nextDpr;
      canvas.width = tw;
      canvas.height = th;
      w = tw;
      h = th;
      for (let i = 0; i <= STEPS; i += 1) {
        pxTbl[i] = xNormTbl[i] * w;
      }
      minY = 2 * dpr;
      maxY = h - 2 * dpr;
      cy = h * 0.5;
      coreLw = 2.8 * dpr;
      haloLw = 4.2 * dpr;
      mainLw = 1.65 * dpr;
      hemLw = 1.08 * dpr;
      midLw = 0.84 * dpr;
    };

    syncResolution();
    ctx.shadowBlur = 0;

    const drawFrame = (
      clockSec: number,
      springLvl: number,
      speakMix: number,
      polishMix: number,
      meetingMix: number,
    ) => {
      ctx.clearRect(0, 0, w, h);
      ctx.globalCompositeOperation = "source-over";
      ctx.lineCap = "round";
      ctx.lineJoin = "round";
      ctx.shadowBlur = 0;

      const polishPulse = 0.34 + 0.09 * Math.sin(clockSec * 2.6);
      const voiceOpen = lerp(0.18 + 0.44 * springLvl, 0.38 + 0.62 * springLvl, speakMix);
      const open = clamp(lerp(voiceOpen, polishPulse, polishMix), 0.14, 1.0);
      const spread = h * 0.32 * open;

      // Smoothly modulate travel speed across calm standby, energetic voice, and flowing polish.
      const voiceSpeed = lerp(0.48, 1.04, speakMix);
      const phaseRate = lerp(voiceSpeed, 0.72, polishMix);
      const th = clockSec * 1.48 * phaseRate;
      const t2 = 2.0 * th;
      const cp = Math.cos(t2);
      const sp = Math.sin(t2);
      const yaw =
        0.32 * Math.sin(th) +
        0.38 * Math.sin(2.0 * th) +
        0.11 * Math.sin(3.0 * th) +
        polishMix * 0.14 * Math.sin(clockSec * 1.9);

      // Compute & draw continuous soft ribbon spine core.
      ctx.beginPath();
      for (let i = 0; i <= STEPS; i += 1) {
        const xNorm = xNormTbl[i];
        const env = envTbl[i];
        const travel = s1Tbl[i] * cp - c1Tbl[i] * sp;
        const current = Math.sin(TAU * (xNorm * 3.1 - 0.72) - 3.6 * th);
        const pos =
          centerTbl[i] * (0.58 * travel + 0.045 * current + 0.03 * Math.cos(th)) +
          0.075 * edgeTbl[i] * Math.sin(TAU * 2.6 * xNorm - t2);
        const py = Math.max(minY, Math.min(maxY, cy - spread * pos * env));
        coreYs[i] = pos;
        if (i === 0) ctx.moveTo(pxTbl[i], py);
        else ctx.lineTo(pxTbl[i], py);
      }
      const coreR = Math.round(lerp(37, 235, meetingMix));
      const coreG = Math.round(lerp(132, 68, meetingMix));
      const coreB = Math.round(lerp(238, 98, meetingMix));
      ctx.strokeStyle = `rgba(${coreR}, ${coreG}, ${coreB}, ${(0.18 + 0.05 * polishMix).toFixed(3)})`;
      ctx.lineWidth = coreLw;
      ctx.stroke();

      for (let k = 0; k < N_STRANDS; k += 1) {
        const q = qTbl[k];
        const p = pTbl[k];
        const near = nearTbl[k];
        const oneMinusP2 = 1 - p * p;
        const main = k === N_STRANDS - 1;
        const hem = k === 0 || k === N_STRANDS - 1;

        ctx.beginPath();
        for (let i = 0; i <= STEPS; i += 1) {
          const xNorm = xNormTbl[i];
          const z = zTbl[i];
          const env = envTbl[i];
          const reach = reachTbl[i];
          const twist =
            TAU * 0.92 * (xNorm - 0.5) - yaw + 0.085 * Math.sin(TAU * xNorm * 2.1 - t2);
          const breadth =
            edgeTbl[i] *
            (0.52 * Math.cos(twist) + 0.055 * Math.sin(3.2 * TAU * xNorm - 3.4 * th + 0.9)) *
            (1 + 0.72 * reach * reach);
          const curve =
            0.08 * z * Math.sin(twist + 0.24) * (0.75 + 0.25 * Math.cos(t2 + TAU * xNorm));
          const wave =
            p * breadth +
            oneMinusP2 * curve +
            0.068 * z * oneMinusP2 * Math.sin(2.5 * TAU * xNorm + 2.4 * p - 3.2 * th);

          const py = Math.max(minY, Math.min(maxY, cy - spread * (coreYs[i] + wave) * env));
          if (i === 0) ctx.moveTo(pxTbl[i], py);
          else ctx.lineTo(pxTbl[i], py);
        }

        const shimmer = 0.5 + 0.5 * Math.cos(t2 * 1.4 - q * 2.1 + polishMix * clockSec * 1.2);
        const alpha =
          (main ? 0.88 + 0.1 * shimmer : hem ? 0.46 : 0.19 + 0.25 * q) * (0.68 + 0.32 * open);

        const blueR = Math.min(255, 24 + 54 * (1 - q) + (main ? 12 * shimmer : 0));
        const blueG = Math.min(255, 112 + 72 * (1 - q) + 18 * near);
        const blueB = Math.min(255, 232 + 23 * q);

        const meetR = Math.min(255, 218 + 30 * q);
        const meetG = Math.min(255, 48 + 64 * (1 - q) + 18 * near);
        const meetB = Math.min(255, 82 + 52 * (1 - q));

        const r = Math.round(lerp(blueR, meetR, meetingMix));
        const g = Math.round(lerp(blueG, meetG, meetingMix));
        const b = Math.round(lerp(blueB, meetB, meetingMix));

        if (main) {
          // Pure-GPU soft glow halo stroke instead of expensive 2D shadowBlur.
          ctx.strokeStyle = `rgba(${r}, ${g}, ${b}, 0.16)`;
          ctx.lineWidth = haloLw;
          ctx.stroke();

          ctx.strokeStyle = `rgba(${r}, ${g}, ${b}, ${Math.min(0.96, alpha).toFixed(3)})`;
          ctx.lineWidth = mainLw;
          ctx.stroke();
        } else {
          ctx.strokeStyle = `rgba(${r}, ${g}, ${b}, ${alpha.toFixed(3)})`;
          ctx.lineWidth = hem ? hemLw : midLw;
          ctx.stroke();
        }
      }
    };

    const reduced = Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
    let dprMql: MediaQueryList | null = null;
    const renderStatic = () => {
      syncResolution();
      drawFrame(
        0.4,
        speakingRef.current ? 0.65 : 0.22,
        speakingRef.current ? 1 : 0,
        modeRef.current === "polishing" ? 1 : 0,
        variantRef.current === "meeting" ? 1 : 0,
      );
    };
    const onDprOrResize = () => {
      syncResolution();
      if (reduced) renderStatic();
      bindDprWatcher();
    };
    const bindDprWatcher = () => {
      dprMql?.removeEventListener("change", onDprOrResize);
      if (typeof window.matchMedia === "function") {
        dprMql = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
        dprMql.addEventListener("change", onDprOrResize);
      }
    };
    bindDprWatcher();
    window.addEventListener("resize", onDprOrResize);

    if (reduced) {
      renderStatic();
      return () => {
        dprMql?.removeEventListener("change", onDprOrResize);
        window.removeEventListener("resize", onDprOrResize);
      };
    }

    let rafId: number | null = null;
    let levelPos = 0;
    let levelVel = 0;
    let speakMix = speakingRef.current ? 1 : 0;
    let polishMix = modeRef.current === "polishing" ? 1 : 0;
    let meetingMix = variantRef.current === "meeting" ? 1 : 0;
    let clockSec = 0;
    let lastTs = performance.now();

    const tick = (now: number) => {
      if (document.hidden) {
        rafId = null;
        return;
      }

      const dt = clamp((now - lastTs) * 0.001, 0.0005, 0.05);
      lastTs = now;
      clockSec += dt;

      const activeMode: WaveVisualMode =
        modeRef.current ??
        (variantRef.current === "meeting"
          ? "meeting"
          : speakingRef.current
            ? "speaking"
            : "listening");

      const dstPolish = activeMode === "polishing" ? 1 : 0;
      const dstMeeting = activeMode === "meeting" || variantRef.current === "meeting" ? 1 : 0;
      const dstSpeak = activeMode === "speaking" || speakingRef.current ? 1 : 0;

      polishMix = expLerp(polishMix, dstPolish, 6.5, dt);
      meetingMix = expLerp(meetingMix, dstMeeting, 7.5, dt);
      speakMix = expLerp(speakMix, dstSpeak, 9.5, dt);

      const raw = Math.max(0, externalLevelRef.current ? externalLevelRef.current.current : levelRef.current);
      const perceptual = Math.min(1, Math.log1p(raw * 46) / Math.log1p(4.8));
      const target =
        dstSpeak > 0.5
          ? Math.max(0.42, Math.min(1, 0.32 + perceptual * 0.88))
          : Math.max(0.12, perceptual * 0.72);

      // Critically-damped second-order spring integrated in <=8ms substeps (60Hz-240Hz invariant).
      const stiffness = target > levelPos ? 260 : 120;
      const damping = target > levelPos ? 25 : 18;
      let rem = dt;
      while (rem > 0) {
        const sub = rem > 0.008 ? 0.008 : rem;
        const accel = stiffness * (target - levelPos) - damping * levelVel;
        levelVel += accel * sub;
        levelPos = clamp(levelPos + levelVel * sub, 0, 1.15);
        rem -= sub;
      }

      drawFrame(clockSec, levelPos, speakMix, polishMix, meetingMix);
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
      dprMql?.removeEventListener("change", onDprOrResize);
      window.removeEventListener("resize", onDprOrResize);
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [width, height]);

  return (
    <canvas
      ref={canvasRef}
      className={`shion-ribbon-canvas ${speakingActive ? "active" : ""}`}
      style={{ width, height }}
      aria-hidden="true"
    />
  );
}
