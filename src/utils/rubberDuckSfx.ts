let sharedCtx: AudioContext | null = null;

function getAudioContext(): AudioContext | null {
  if (typeof window === "undefined") return null;
  const Ctor =
    window.AudioContext ||
    (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!Ctor) return null;
  if (!sharedCtx || sharedCtx.state === "closed") {
    sharedCtx = new Ctor();
  }
  return sharedCtx;
}

/**
 * Plays a playful, procedural Web Audio dual-stage bath rubber duck squeak
 * (initial squeeze chirp + soft rebound squeak) with slight pitch jitter.
 * Fails silently if autoplay policies or headless browsers block audio.
 */
export function playRubberDuckSqueak(): void {
  try {
    const ctx = getAudioContext();
    if (!ctx) return;
    if (ctx.state === "suspended") {
      void ctx.resume().catch(() => {});
    }

    const now = ctx.currentTime;
    const jitter = 0.94 + Math.random() * 0.12; // ±6%

    const triggerChirp = (
      startOffset: number,
      dur: number,
      fStart: number,
      fPeak: number,
      fEnd: number,
      gainPeak: number,
    ) => {
      const osc = ctx.createOscillator();
      const filter = ctx.createBiquadFilter();
      const gain = ctx.createGain();

      osc.type = "triangle";
      const t0 = now + startOffset;
      const tPeak = t0 + dur * 0.36;
      const tEnd = t0 + dur;

      osc.frequency.setValueAtTime(fStart * jitter, t0);
      osc.frequency.exponentialRampToValueAtTime(fPeak * jitter, tPeak);
      osc.frequency.exponentialRampToValueAtTime(fEnd * jitter, tEnd);

      filter.type = "bandpass";
      filter.frequency.setValueAtTime(1450 * jitter, t0);
      filter.frequency.exponentialRampToValueAtTime(1950 * jitter, tPeak);
      filter.frequency.exponentialRampToValueAtTime(1150 * jitter, tEnd);
      filter.Q.setValueAtTime(3.2, t0);

      gain.gain.setValueAtTime(0.0001, t0);
      gain.gain.linearRampToValueAtTime(gainPeak, t0 + 0.014);
      gain.gain.exponentialRampToValueAtTime(gainPeak * 0.72, tPeak);
      gain.gain.exponentialRampToValueAtTime(0.0001, tEnd);

      osc.connect(filter);
      filter.connect(gain);
      gain.connect(ctx.destination);

      osc.start(t0);
      osc.stop(tEnd + 0.01);
    };

    // Stage 1: squeeze (0..135ms)
    triggerChirp(0.0, 0.135, 620, 1280, 740, 0.16);
    // Stage 2: rubber rebound (148..245ms)
    triggerChirp(0.148, 0.097, 810, 1360, 960, 0.105);
  } catch {
    // Ignore audio errors cleanly in restricted environments.
  }
}
