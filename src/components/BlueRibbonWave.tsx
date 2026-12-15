import { useEffect, useRef } from "react";

interface BlueRibbonWaveProps {
  speakingActive: boolean;
  audioLevel: number;
  variant?: "blue" | "meeting";
  width?: number;
  height?: number;
}

const TAU = Math.PI * 2;
const clamp = (v: number, lo = 0, hi = 1) => (v < lo ? lo : v > hi ? hi : v);
const smooth = (a: number, b: number, t: number) => {
  const u = clamp((t - a) / (b - a));
  return u * u * (3 - 2 * u);
};

/**
 * High-FPS 2D canvas multi-strand twisted silk wave inspired by «诗音 · 浅蓝弦波 · V2».
 * Increases displacement amplitude and frequency modulation for crisp live speech feedback.
 */
export function BlueRibbonWave({
  speakingActive,
  audioLevel,
  variant = "blue",
  width = 96,
  height = 30,
}: BlueRibbonWaveProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const levelRef = useRef<number>(audioLevel);
  const speakingRef = useRef<boolean>(speakingActive);
  const variantRef = useRef<"blue" | "meeting">(variant);

  levelRef.current = audioLevel;
  speakingRef.current = speakingActive;
  variantRef.current = variant;

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof window === "undefined") return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const dpr = Math.min(2.5, Math.max(1, window.devicePixelRatio || 1));
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);

    const drawFrame = (clockSec: number, smoothedLvl: number) => {
      const w = canvas.width;
      const h = canvas.height;
      const isMeeting = variantRef.current === "meeting";
      const speaking = speakingRef.current;

      ctx.clearRect(0, 0, w, h);
      ctx.save();
      ctx.globalCompositeOperation = "lighter";

      const nStrands = 11;
      const steps = 42;
      const cy = h * 0.5;
      // Generous open & vigorous displacement amplitude, amplified when speaking.
      const open = speaking ? 0.36 + 0.64 * smoothedLvl : 0.16 + 0.42 * smoothedLvl;
      const spread = h * 0.44 * open;

      // Higher frequency phase drive than static V2 demo for vivid voice agility.
      const rate = speaking ? 1.0 : 0.45;
      const th = clockSec * 1.48 * rate;
      const t2 = 2.0 * th;
      const cp = Math.cos(t2);
      const sp = Math.sin(t2);
      const yaw = 0.32 * Math.sin(th) + 0.38 * Math.sin(2.0 * th) + 0.11 * Math.sin(3.0 * th);

      for (let k = 0; k < nStrands; k += 1) {
        const q = k / (nStrands - 1);
        const p = -Math.cos(Math.PI * q) * 0.36 + (q * 2 - 1) * 0.64;
        const near = q * q * q;
        const main = k === nStrands - 1;
        const hem = k === 0 || k === nStrands - 1;

        ctx.beginPath();
        for (let i = 0; i <= steps; i += 1) {
          const xNorm = i / steps;
          const z = Math.sin(Math.PI * xNorm);
          const center = Math.pow(z, 2.2);
          const edge = Math.pow(z, 1.15);
          const fade = Math.pow(smooth(0, 0.04, Math.min(xNorm, 1 - xNorm)), 0.7);
          const reach = Math.sqrt(Math.pow(2 * xNorm - 1, 2) + 0.012) - 0.10954;

          const s1 = Math.sin(TAU * 2.25 * (xNorm - 0.21));
          const c1 = Math.cos(TAU * 2.25 * (xNorm - 0.21));
          const travel = s1 * cp - c1 * sp;
          const current = Math.sin(TAU * (xNorm * 3.1 - 0.72) - 3.6 * th);
          const pos =
            center * (0.58 * travel + 0.045 * current + 0.03 * Math.cos(th)) +
            0.075 * edge * Math.sin(TAU * 2.6 * xNorm - t2);
          const twist = TAU * 0.92 * (xNorm - 0.5) - yaw + 0.085 * Math.sin(TAU * xNorm * 2.1 - t2);
          const breadth =
            edge *
            (0.52 * Math.cos(twist) + 0.055 * Math.sin(3.2 * TAU * xNorm - 3.4 * th + 0.9)) *
            (1 + 0.72 * reach * reach);
          const curve = 0.08 * z * Math.sin(twist + 0.24) * (0.75 + 0.25 * Math.cos(t2 + TAU * xNorm));
          const wave =
            p * breadth +
            (1 - p * p) * curve +
            0.068 * z * (1 - p * p) * Math.sin(2.5 * TAU * xNorm + 2.4 * p - 3.2 * th);

          const px = xNorm * w;
          const py = cy - spread * (pos + wave) * (0.35 + 0.65 * fade);
          if (i === 0) ctx.moveTo(px, py);
          else ctx.lineTo(px, py);
        }

        const shimmer = 0.5 + 0.5 * Math.cos(t2 * 1.4 - q * 2.1);
        const alpha = (main ? 0.78 + 0.2 * shimmer : hem ? 0.42 : 0.18 + 0.22 * q) * (0.62 + 0.38 * open);

        let r: number;
        let g: number;
        let b: number;
        if (isMeeting) {
          r = Math.round(Math.min(255, 225 + 30 * q + (main ? 25 : 0)));
          g = Math.round(Math.min(255, 72 + 78 * q + 35 * near + (main ? 45 * shimmer : 0)));
          b = Math.round(Math.min(255, 110 + 70 * q + 40 * near + (main ? 40 : 0)));
        } else {
          r = Math.round(Math.min(255, 62 + 52 * q + 48 * near + (main ? 52 * shimmer * shimmer : 0)));
          g = Math.round(Math.min(255, 158 + 56 * q + 26 * near + (main ? 36 : 0)));
          b = Math.round(Math.min(255, 240 + 15 * q + (main ? 15 : 0)));
        }

        ctx.strokeStyle = `rgba(${r}, ${g}, ${b}, ${alpha.toFixed(3)})`;
        ctx.lineWidth = (main ? 1.55 : hem ? 1.05 : 0.78) * dpr;
        ctx.lineCap = "round";
        ctx.lineJoin = "round";
        if (main) {
          ctx.shadowColor = isMeeting
            ? "rgba(251, 113, 133, 0.72)"
            : "rgba(96, 198, 255, 0.85)";
          ctx.shadowBlur = 5.5 * dpr;
        } else {
          ctx.shadowBlur = 0;
        }
        ctx.stroke();
      }
      ctx.restore();
    };

    const reduced = Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
    if (reduced) {
      drawFrame(0.4, speakingRef.current ? 0.65 : 0.22);
      return;
    }

    let rafId: number | null = null;
    let smoothed = 0;
    let clockSec = 0;
    let lastTs = performance.now();

    const tick = (now: number) => {
      const dt = clamp((now - lastTs) * 0.001, 0.001, 0.05);
      lastTs = now;
      clockSec += dt;

      const raw = Math.max(0, levelRef.current);
      const perceptual = Math.min(1, Math.log1p(raw * 42) / Math.log1p(4.6));
      const target = speakingRef.current
        ? Math.max(0.45, Math.min(1, 0.34 + perceptual * 0.86))
        : Math.max(0.12, perceptual * 0.68);
      const rate = target > smoothed ? 0.44 : 0.16;
      smoothed += (target - smoothed) * Math.min(1, rate * (dt * 60));

      drawFrame(clockSec, smoothed);
      rafId = window.requestAnimationFrame(tick);
    };

    rafId = window.requestAnimationFrame(tick);
    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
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
