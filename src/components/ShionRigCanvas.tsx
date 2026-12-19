import { memo, useEffect, useRef, type MutableRefObject } from "react";
import rigBackHairUrl from "../assets/shion/rig/shion-rig-back-hair.png";
import rigTorsoUrl from "../assets/shion/rig/shion-rig-torso.png";
import rigNotebookUrl from "../assets/shion/rig/shion-rig-notebook.png";
import rigHeadUrl from "../assets/shion/rig/shion-rig-head.png";
import rigAhogeUrl from "../assets/shion/rig/shion-rig-ahoge.png";
import rigEyesClosedUrl from "../assets/shion/rig/shion-rig-eyes-closed.png";
import rigFaceListenUrl from "../assets/shion/rig/shion-rig-face-listen.png";
import rigFaceThinkUrl from "../assets/shion/rig/shion-rig-face-think.png";
import rigFaceHappyUrl from "../assets/shion/rig/shion-rig-face-happy.png";
import rigArmListenUrl from "../assets/shion/rig/shion-rig-arm-listen.png";
import rigArmWriteUrl from "../assets/shion/rig/shion-rig-arm-write.png";
import rigArmThinkUrl from "../assets/shion/rig/shion-rig-arm-think.png";
import rigArmDoneUrl from "../assets/shion/rig/shion-rig-arm-done.png";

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

type RigLayerKey =
  | "backHair"
  | "torso"
  | "notebook"
  | "head"
  | "ahoge"
  | "eyesClosed"
  | "faceListen"
  | "faceThink"
  | "faceHappy"
  | "armListen"
  | "armWrite"
  | "armThink"
  | "armDone";

type ExpressionKey = "listen" | "write" | "think" | "happy";
type ArmKey = "listen" | "write" | "think" | "done";
type DecodedTex = HTMLImageElement | ImageBitmap;

const RIG_SOURCES: Record<RigLayerKey, string> = {
  backHair: rigBackHairUrl,
  torso: rigTorsoUrl,
  notebook: rigNotebookUrl,
  head: rigHeadUrl,
  ahoge: rigAhogeUrl,
  eyesClosed: rigEyesClosedUrl,
  faceListen: rigFaceListenUrl,
  faceThink: rigFaceThinkUrl,
  faceHappy: rigFaceHappyUrl,
  armListen: rigArmListenUrl,
  armWrite: rigArmWriteUrl,
  armThink: rigArmThinkUrl,
  armDone: rigArmDoneUrl,
};

// Exact measured pivots normalized to 480x480 master canvas.
const NECK_PIVOT = { x: 252.0 / 480, y: 340.0 / 480 };
const SHOULDER_PIVOT = { x: 176.0 / 480, y: 362.0 / 480 };
const NOTEBOOK_PIVOT = { x: 310.0 / 480, y: 420.0 / 480 };
const AHOGE_PIVOT = { x: 233.5 / 480, y: 81.5 / 480 };
const PEN_NIB_IN_ARM = { x: 254.0 / 480, y: 364.0 / 480 };
const BOTTOM_CLIP_Y = 438.0 / 480;
const STAGE_SCALE = 0.93;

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

function expressionForState(state: ShionRigState): ExpressionKey {
  if (state === "listening") return "listen";
  if (state === "polishing") return "think";
  if (state === "done") return "happy";
  return "write";
}

function armForState(state: ShionRigState): ArmKey {
  if (state === "listening") return "listen";
  if (state === "polishing") return "think";
  if (state === "done") return "done";
  return "write";
}

function expressionTexture(expr: ExpressionKey): DecodedTex | undefined {
  if (expr === "listen") return rigTextures.get("faceListen");
  if (expr === "think") return rigTextures.get("faceThink");
  if (expr === "happy") return rigTextures.get("faceHappy");
  return undefined;
}

function armTexture(arm: ArmKey): DecodedTex | undefined {
  if (arm === "listen") return rigTextures.get("armListen");
  if (arm === "think") return rigTextures.get("armThink");
  if (arm === "done") return rigTextures.get("armDone");
  return rigTextures.get("armWrite");
}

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
 * Full multi-part Live2D-style 60-240Hz VSync rig:
 * - Articulated hierarchy: Back Hair (lag spring) -> Torso (0px X drift) -> Notebook -> Head + Face + Ahoge -> Full Right-Arm Gesture.
 * - Dramatic posture distinctions across Listening (cup ear + tilt), Writing (lean in + notebook lift + bold cursive sweep),
 *   Polishing (ponder tilt + pen-to-cheek tap), and Done (happy bounce + raised Thumbs-Up).
 * - Atomic blink-masked expression switching & smooth shoulder retract-and-deploy gesture swaps (zero flicker, zero ghosting).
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
  const headImpulseRef = useRef<{ deg: number; dy: number }>({ deg: 0, dy: 0 });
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
        ahogeImpulseRef.current = 14.0 * DEG_TO_RAD;
        headImpulseRef.current = { deg: -26.0, dy: -55.0 };
      } else if (state === "speaking" || state === "meeting") {
        ahogeImpulseRef.current = 5.5 * DEG_TO_RAD;
        headImpulseRef.current = { deg: 14.0, dy: 24.0 };
      } else if (state === "listening") {
        ahogeImpulseRef.current = 4.2 * DEG_TO_RAD;
        headImpulseRef.current = { deg: -12.0, dy: -16.0 };
      } else if (state === "polishing") {
        ahogeImpulseRef.current = 4.0 * DEG_TO_RAD;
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

    // Blink & atomic expression swap controller.
    let shownExpr: ExpressionKey = expressionForState(stateRef.current);
    let pendingExpr: ExpressionKey | null = null;
    let isTransitionBlink = false;

    let nextBlinkInSec = 2.6 + Math.random() * 1.8;
    let blinkTimerSec = -1;
    const IDLE_CLOSE_S = 0.065;
    const IDLE_HOLD_S = 0.04;
    const IDLE_OPEN_S = 0.095;
    const TX_CLOSE_S = 0.05;
    const TX_HOLD_S = 0.025;
    const TX_OPEN_S = 0.072;

    // Smooth retract-and-deploy arm gesture swapper.
    let shownArm: ArmKey = armForState(stateRef.current);
    let pendingArm: ArmKey | null = null;
    let armPhase: "deployed" | "retracting" | "deploying" = "deployed";
    let armDeploy = 1.0; // 1 = full pose, 0 = tucked into shoulder
    let armDeployVel = 0;

    // Articulated hierarchy spring states (480px master coordinates & radians).
    let headDeg = stateRef.current === "listening" ? -10.5 : stateRef.current === "speaking" ? 8.5 : 0;
    let headDegVel = 0;
    let headDy = stateRef.current === "listening" ? -7 : 0;
    let headDyVel = 0;

    let hairDeg = headDeg * 0.68;
    let hairDegVel = 0;
    let hairDy = headDy * 0.55;
    let hairDyVel = 0;

    let nbDeg = 0;
    let nbDegVel = 0;
    let nbDx = 0;
    let nbDxVel = 0;
    let nbDy = 0;
    let nbDyVel = 0;

    let armDx = 0;
    let armDxVel = 0;
    let armDy = 0;
    let armDyVel = 0;
    let armRot = 0;
    let armRotVel = 0;

    let ahogeAngleRad = 0;
    let ahogeVelRad = 0;

    let torsoHopDy = 0;

    // Voice-driven writing kinematics.
    let writeEnergy = 0;
    let writePhase = 0;
    let lineProgress = 0;
    let lineForward = true;

    const syncCanvas = () => {
      const s = sizeRef.current;
      const dpr = Math.min(Math.max(1, window.devicePixelRatio || 1), 4);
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
      const curState = stateRef.current;
      const exprTex = expressionTexture(expressionForState(curState));
      const armTex = armTexture(armForState(curState));
      const bhTex = rigTextures.get("backHair");
      const torsoTex = rigTextures.get("torso");
      const nbTex = rigTextures.get("notebook");
      const headTex = rigTextures.get("head");
      const ahogeTex = rigTextures.get("ahoge");
      ctx.clearRect(0, 0, s, s);
      ctx.save();
      ctx.translate(s * 0.5, s * 0.96);
      ctx.scale(STAGE_SCALE, STAGE_SCALE);
      ctx.translate(-s * 0.5, -s * 0.96);
      if (bhTex) ctx.drawImage(bhTex, 0, 0, s, s);
      if (torsoTex) ctx.drawImage(torsoTex, 0, 0, s, s);
      if (nbTex) ctx.drawImage(nbTex, 0, 0, s, s);
      if (headTex) ctx.drawImage(headTex, 0, 0, s, s);
      if (exprTex) ctx.drawImage(exprTex, 0, 0, s, s);
      if (ahogeTex) ctx.drawImage(ahogeTex, 0, 0, s, s);
      if (armTex) ctx.drawImage(armTex, 0, 0, s, s);
      ctx.restore();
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
      const rawRms = Math.max(
        0,
        extLevelRef.current ? extLevelRef.current.current : levelRef.current,
      );
      const perceptual = Math.min(1, Math.log1p(rawRms * 46) / Math.log1p(4.8));

      const targetEnergy = isWritingMode
        ? clamp(0.35 + perceptual * 0.65, 0.32, 1.0)
        : 0;
      writeEnergy = expLerp(
        writeEnergy,
        targetEnergy,
        targetEnergy > writeEnergy ? 12.0 : 6.0,
        dt,
      );

      // Consume pending rotational/vertical impulses cleanly.
      if (ahogeImpulseRef.current !== 0) {
        ahogeVelRad += ahogeImpulseRef.current * 9.5;
        ahogeImpulseRef.current = 0;
      }
      if (headImpulseRef.current.deg !== 0 || headImpulseRef.current.dy !== 0) {
        headDegVel += headImpulseRef.current.deg;
        headDyVel += headImpulseRef.current.dy;
        headImpulseRef.current = { deg: 0, dy: 0 };
      }

      // 1. Atomic Blink-Masked Expression Switcher (0% ghosting, 0% alpha dip).
      const desiredExpr = expressionForState(curState);
      if (desiredExpr !== (pendingExpr ?? shownExpr)) {
        pendingExpr = desiredExpr;
        if (blinkTimerSec < 0) {
          blinkTimerSec = 0;
          isTransitionBlink = true;
          doubleBlinkPendingRef.current = false;
        } else if (isTransitionBlink && blinkTimerSec > TX_CLOSE_S + TX_HOLD_S) {
          blinkTimerSec = 0;
        }
      }

      const closeS = isTransitionBlink ? TX_CLOSE_S : IDLE_CLOSE_S;
      const holdS = isTransitionBlink ? TX_HOLD_S : IDLE_HOLD_S;
      const openS = isTransitionBlink ? TX_OPEN_S : IDLE_OPEN_S;
      const totalBlinkS = closeS + holdS + openS;

      let blinkAlpha = 0;
      if (blinkTimerSec >= 0) {
        blinkTimerSec += dt;
        if (blinkTimerSec < closeS) {
          blinkAlpha = 1 - Math.pow(1 - blinkTimerSec / closeS, 2.2);
        } else if (blinkTimerSec < closeS + holdS) {
          blinkAlpha = 1;
          if (pendingExpr !== null) {
            shownExpr = pendingExpr;
            pendingExpr = null;
          }
        } else if (blinkTimerSec < totalBlinkS) {
          if (pendingExpr !== null) {
            shownExpr = pendingExpr;
            pendingExpr = null;
          }
          blinkAlpha = Math.pow(1 - (blinkTimerSec - closeS - holdS) / openS, 2.0);
        } else {
          if (pendingExpr !== null) {
            shownExpr = pendingExpr;
            pendingExpr = null;
          }
          blinkTimerSec = -1;
          isTransitionBlink = false;
          if (doubleBlinkPendingRef.current && shownExpr !== "happy") {
            doubleBlinkPendingRef.current = false;
            nextBlinkInSec = 0.09;
          } else {
            nextBlinkInSec = 3.0 + Math.random() * 2.2;
          }
        }
      } else if (shownExpr !== "happy" && pendingExpr === null) {
        nextBlinkInSec -= dt;
        if (nextBlinkInSec <= 0) {
          blinkTimerSec = 0;
          isTransitionBlink = false;
          doubleBlinkPendingRef.current = Math.random() < 0.22;
        }
      }

      // 2. Smooth Shoulder Retract-and-Deploy Right-Arm Choreography.
      const desiredArm = armForState(curState);
      if (desiredArm !== (pendingArm ?? shownArm)) {
        pendingArm = desiredArm;
        armPhase = "retracting";
      }

      if (armPhase === "retracting") {
        const fastSwap =
          (shownArm === "listen" && pendingArm === "write") ||
          (shownArm === "write" && pendingArm === "listen");
        armDeploy = expLerp(armDeploy, 0, fastSwap ? 24.0 : 20.0, dt);
        if (armDeploy <= 0.06 || pendingArm === shownArm) {
          armDeploy = 0.04;
          armDeployVel = 12.5;
          if (pendingArm !== null) {
            shownArm = pendingArm;
            pendingArm = null;
          }
          armPhase = "deploying";
        }
      }

      // 3. Advance continuous voice-driven writing phase.
      let writeArmDx = 0;
      let writeArmDy = 0;
      let writeArmRotDeg = 0;
      let writeScan = 0;
      if (shownArm === "write" && curState !== "error") {
        if (isWritingMode || writeEnergy > 0.02) {
          writePhase += dt * (5.4 + 15.0 * writeEnergy);
          const lineSpeed = (0.36 + 0.64 * writeEnergy) * dt;
          let returnLiftY = 0;
          if (lineForward) {
            lineProgress += lineSpeed;
            if (lineProgress >= 1) {
              lineProgress = 1;
              lineForward = false;
            }
          } else {
            lineProgress -= dt * 3.1;
            returnLiftY = -Math.sin(clamp(lineProgress, 0, 1) * Math.PI) * 11.0;
            if (lineProgress <= 0) {
              lineProgress = 0;
              lineForward = true;
            }
          }
          writeScan = lineProgress - 0.35; // [-0.35 .. +0.65]
          const env = clamp(writeEnergy, 0.2, 1.0);
          writeArmRotDeg = clamp(
            (-writeScan * 22.0 + Math.sin(writePhase) * 10.5 + (lineForward ? 1.5 : -6.0)) *
              env,
            -16.0,
            16.5,
          );
          writeArmDx = clamp((writeScan * 7.5 + Math.sin(writePhase) * 3.2) * env, -6.5, 8.5);
          writeArmDy = clamp(
            (-writeScan * 4.5 + Math.sin(writePhase * 2.0 + 0.45) * 3.4 + returnLiftY * 0.72) *
              env,
            -12.0,
            7.0,
          );
        }
      }

      // 4. Compute Dramatic Per-State Posture Targets (Head, Notebook, Arm, Ahoge).
      let dstHeadDeg = 0;
      let dstHeadDy = 0;
      let dstNbDeg = 0;
      let dstNbDx = 0;
      let dstNbDy = 0;
      let dstArmDx = 0;
      let dstArmDy = 0;
      let dstArmRotDeg = 0;
      let dstAhogeDeg = 3.0;
      let dstTorsoHopDy = 0;

      if (curState === "listening") {
        dstHeadDeg = -10.5 + Math.sin(clockSec * 1.6) * 1.8;
        dstHeadDy = -7.0 + Math.sin(clockSec * 2.0) * 2.0;
        dstNbDeg = 6.0 + Math.sin(clockSec * 1.5) * 1.0;
        dstNbDx = 1.0;
        dstNbDy = 8.0;
        dstAhogeDeg = 4.0 + Math.sin(clockSec * 1.9) * 2.4 + perceptual * 2.4;
      } else if (curState === "speaking" || curState === "meeting") {
        dstHeadDeg =
          8.5 + Math.sin(writePhase * 0.45) * (1.5 + 1.8 * writeEnergy);
        dstHeadDy = 6.0 + Math.sin(writePhase * 0.9) * 1.8;
        dstNbDeg = -7.0 + Math.sin(writePhase * 0.6) * 1.2 * writeEnergy;
        dstNbDx = -6.0;
        dstNbDy = -7.0 + Math.sin(writePhase * 1.1) * 1.3 * writeEnergy;
        dstAhogeDeg =
          3.2 + writeEnergy * 7.5 + Math.sin(clockSec * 6.2) * (2.0 + 3.0 * writeEnergy);
      } else if (curState === "polishing") {
        dstHeadDeg = -12.0 + Math.sin(clockSec * 1.7) * 2.6;
        dstHeadDy = -5.0 + Math.sin(clockSec * 1.9) * 1.8;
        dstNbDeg = 7.0;
        dstNbDx = 1.0;
        dstNbDy = 9.0;
        dstAhogeDeg = 5.6 + Math.sin(clockSec * 1.9) * 2.8;
      } else if (curState === "done") {
        const sinceDoneSec = Math.max(0, (now - doneEnterAtRef.current) * 0.001);
        const hopPulse =
          sinceDoneSec < 0.42 ? -Math.sin((sinceDoneSec / 0.42) * Math.PI) * 5.0 : 0;
        dstTorsoHopDy = hopPulse;
        dstHeadDeg = -7.5 + Math.sin(clockSec * 2.6) * 1.6;
        dstHeadDy = -9.0 + hopPulse * 1.1;
        dstNbDeg = -5.0;
        dstNbDx = 0;
        dstNbDy = 2.0 + hopPulse * 0.6;
        dstAhogeDeg = 6.0 + Math.sin(clockSec * 2.8) * 2.0;
      } else {
        // Error state: calm lowered head & resting arm.
        dstHeadDeg = 11.0;
        dstHeadDy = 8.0;
        dstNbDeg = 8.0;
        dstNbDx = 0;
        dstNbDy = 10.0;
        dstAhogeDeg = -9.0 + Math.sin(clockSec * 1.2) * 0.8;
      }

      // Right arm active pose targets (computed for `shownArm` so retracting/deploying stays cohesive).
      if (shownArm === "listen") {
        dstArmRotDeg = -4.0 + Math.sin(clockSec * 2.1) * 4.5;
        dstArmDx = 0;
        dstArmDy = -2.5 + Math.sin(clockSec * 1.8) * 3.0;
      } else if (shownArm === "write") {
        if (curState === "error") {
          dstArmRotDeg = 11.0;
          dstArmDx = -2.0;
          dstArmDy = 6.0;
        } else {
          dstArmRotDeg = writeArmRotDeg;
          dstArmDx = writeArmDx;
          dstArmDy = writeArmDy;
        }
      } else if (shownArm === "think") {
        const tap = Math.pow(0.5 + 0.5 * Math.sin(clockSec * 5.0), 2.2);
        dstArmRotDeg = -5.0 - tap * 5.5 + Math.sin(clockSec * 1.8) * 2.0;
        dstArmDx = 0;
        dstArmDy = -3.0 - tap * 4.5;
      } else if (shownArm === "done") {
        const sinceDoneSec = Math.max(0, (now - doneEnterAtRef.current) * 0.001);
        const pop =
          sinceDoneSec < 0.36 ? Math.sin((sinceDoneSec / 0.36) * Math.PI) : 0;
        dstArmRotDeg = -5.0 - pop * 8.5 + Math.sin(clockSec * 3.2) * 3.5;
        dstArmDx = -1.5 - pop * 2.0;
        dstArmDy = -4.0 - pop * 7.0 + Math.sin(clockSec * 3.2) * 2.5;
      }

      torsoHopDy = expLerp(torsoHopDy, dstTorsoHopDy, 18.0, dt);

      // 5. Sub-stepped Second-Order Spring Integration (<= 8ms step).
      const headStiff = 125;
      const headDamp = 18;
      const hairStiff = 85;
      const hairDamp = 13;
      const nbStiff = 140;
      const nbDamp = 20;
      const armPosStiff = isWritingMode && shownArm === "write" ? 360 : 210;
      const armPosDamp = isWritingMode && shownArm === "write" ? 31 : 23;
      const armRotStiff = isWritingMode && shownArm === "write" ? 340 : 195;
      const armRotDamp = isWritingMode && shownArm === "write" ? 30 : 22;
      const ahogeStiff = 155;
      const ahogeDamp = 13;

      const dstArmRotRad = dstArmRotDeg * DEG_TO_RAD;
      const dstAhogeRad = dstAhogeDeg * DEG_TO_RAD;

      let rem = dt;
      while (rem > 0) {
        const sub = rem > 0.008 ? 0.008 : rem;

        // Deploy overshoot spring when bringing a new arm gesture up.
        if (armPhase === "deploying") {
          const aDep = 320 * (1.0 - armDeploy) - 24 * armDeployVel;
          armDeployVel += aDep * sub;
          armDeploy = clamp(armDeploy + armDeployVel * sub, 0, 1.1);
          if (Math.abs(1.0 - armDeploy) < 0.006 && Math.abs(armDeployVel) < 0.06) {
            armDeploy = 1.0;
            armDeployVel = 0;
            armPhase = "deployed";
          }
        }

        // Head tilt & vertical nod.
        headDegVel += (headStiff * (dstHeadDeg - headDeg) - headDamp * headDegVel) * sub;
        headDeg = clamp(headDeg + headDegVel * sub, -16, 14);
        headDyVel += (headStiff * (dstHeadDy - headDy) - headDamp * headDyVel) * sub;
        headDy = clamp(headDy + headDyVel * sub, -14, 12);

        // Back hair lag inertia following head.
        const dstHairDeg = headDeg * 0.68;
        const dstHairDy = headDy * 0.55;
        hairDegVel += (hairStiff * (dstHairDeg - hairDeg) - hairDamp * hairDegVel) * sub;
        hairDeg = clamp(hairDeg + hairDegVel * sub, -12, 11);
        hairDyVel += (hairStiff * (dstHairDy - hairDy) - hairDamp * hairDyVel) * sub;
        hairDy = clamp(hairDy + hairDyVel * sub, -10, 9);

        // Notebook lift & tilt.
        nbDegVel += (nbStiff * (dstNbDeg - nbDeg) - nbDamp * nbDegVel) * sub;
        nbDeg = clamp(nbDeg + nbDegVel * sub, -12, 12);
        nbDxVel += (nbStiff * (dstNbDx - nbDx) - nbDamp * nbDxVel) * sub;
        nbDx = clamp(nbDx + nbDxVel * sub, -10, 8);
        nbDyVel += (nbStiff * (dstNbDy - nbDy) - nbDamp * nbDyVel) * sub;
        nbDy = clamp(nbDy + nbDyVel * sub, -12, 14);

        // Right arm continuous sweep/bob.
        armDxVel += (armPosStiff * (dstArmDx - armDx) - armPosDamp * armDxVel) * sub;
        armDx = clamp(armDx + armDxVel * sub, -12, 14);
        armDyVel += (armPosStiff * (dstArmDy - armDy) - armPosDamp * armDyVel) * sub;
        armDy = clamp(armDy + armDyVel * sub, -16, 12);
        armRotVel += (armRotStiff * (dstArmRotRad - armRot) - armRotDamp * armRotVel) * sub;
        armRot = clamp(armRot + armRotVel * sub, -22 * DEG_TO_RAD, 22 * DEG_TO_RAD);

        // Ahoge spring whip/bounce.
        ahogeVelRad += (ahogeStiff * (dstAhogeRad - ahogeAngleRad) - ahogeDamp * ahogeVelRad) * sub;
        ahogeAngleRad = clamp(ahogeAngleRad + ahogeVelRad * sub, -16 * DEG_TO_RAD, 18 * DEG_TO_RAD);

        rem -= sub;
      }

      // 6. Composite All Layers Cleanly at Full 100% Character Opacity.
      const bhTex = rigTextures.get("backHair");
      const torsoTex = rigTextures.get("torso");
      const nbTex = rigTextures.get("notebook");
      const headTex = rigTextures.get("head");
      const ahogeTex = rigTextures.get("ahoge");
      const eyesClosedTex = rigTextures.get("eyesClosed");
      const exprTex = expressionTexture(shownExpr);
      const activeArmTex = armTexture(shownArm);

      const pxScale = s / 480;
      const nx = s * NECK_PIVOT.x;
      const ny = s * NECK_PIVOT.y;
      const bx = s * NOTEBOOK_PIVOT.x;
      const by = s * NOTEBOOK_PIVOT.y;
      const sx = s * SHOULDER_PIVOT.x;
      const sy = s * SHOULDER_PIVOT.y;
      const ax = s * AHOGE_PIVOT.x;
      const ay = s * AHOGE_PIVOT.y;

      ctx.clearRect(0, 0, s, s);

      ctx.save();
      // Unified slight 0.93 framing zoom so tilted head/ahoge/Thumbs-Up stay 100% unclipped.
      ctx.translate(s * 0.5, s * 0.96);
      ctx.scale(STAGE_SCALE, STAGE_SCALE);
      ctx.translate(-s * 0.5, -s * 0.96);

      // Clip bottom edge cleanly along hem line (y <= 438/480) so lifting arms never exposes a flat hem notch.
      ctx.save();
      ctx.beginPath();
      ctx.rect(-s * 0.25, -s * 0.25, s * 1.5, s * (0.25 + BOTTOM_CLIP_Y));
      ctx.clip();

      // Layer 1: Back Hair + Twin Ribbons (lagging head tilt/nod cleanly around neck pivot).
      if (bhTex) {
        ctx.save();
        ctx.translate(nx, ny + hairDy * pxScale);
        ctx.rotate(hairDeg * DEG_TO_RAD);
        ctx.translate(-nx, -ny);
        ctx.drawImage(bhTex, 0, 0, s, s);
        ctx.restore();
      }

      // Layer 2: Torso + Collar + Bow (strict 0px X drift; gentle breath + tiny done hop).
      if (torsoTex) {
        const breathY = 1 + Math.sin(clockSec * 2.1) * 0.006;
        const hemY = s * BOTTOM_CLIP_Y;
        ctx.save();
        ctx.translate(0, hemY + torsoHopDy * pxScale);
        ctx.scale(1, breathY);
        ctx.translate(0, -hemY);
        ctx.drawImage(torsoTex, 0, 0, s, s);
        ctx.restore();
      }

      // Layer 3: Blue Spiral Notebook + Left Hand.
      if (nbTex) {
        ctx.save();
        ctx.translate(bx + nbDx * pxScale, by + nbDy * pxScale);
        ctx.rotate(nbDeg * DEG_TO_RAD);
        ctx.translate(-bx, -by);
        ctx.drawImage(nbTex, 0, 0, s, s);
        ctx.restore();
      }

      // Layer 4: Articulated Head + Atomic Facial Expression + Spring Ahoge.
      ctx.save();
      ctx.translate(nx, ny + headDy * pxScale);
      ctx.rotate(headDeg * DEG_TO_RAD);
      ctx.translate(-nx, -ny);

      if (headTex) {
        ctx.globalAlpha = 1;
        ctx.drawImage(headTex, 0, 0, s, s);
      }
      if (exprTex && shownExpr !== "write") {
        ctx.globalAlpha = 1;
        ctx.drawImage(exprTex, 0, 0, s, s);
      }
      if (
        eyesClosedTex &&
        blinkAlpha > 0.004 &&
        (shownExpr !== "happy" || pendingExpr !== null)
      ) {
        ctx.save();
        ctx.globalAlpha = clamp(blinkAlpha, 0, 1);
        ctx.drawImage(eyesClosedTex, 0, 0, s, s);
        ctx.restore();
      }
      if (ahogeTex) {
        ctx.save();
        ctx.translate(ax, ay);
        if (ahogeAngleRad !== 0) ctx.rotate(ahogeAngleRad);
        ctx.drawImage(ahogeTex, -ax, -ay, s, s);
        ctx.restore();
      }
      ctx.restore();

      // Layer 5: Active Right-Arm Gesture around Shoulder Pivot (with retract-and-deploy tuck).
      const tuck = 1 - armDeploy; // 0 when deployed, 1 when tucked, negative briefly on deploy overshoot
      const tuckDropPx = tuck * 22.0;
      const tuckRotRad = tuck * 16.0 * DEG_TO_RAD;
      const tuckScale = clamp(1.0 - Math.max(0, tuck) * 0.14, 0.85, 1.04);

      const finalArmTx = sx + armDx * pxScale;
      const finalArmTy = sy + (armDy + tuckDropPx) * pxScale;
      const finalArmRot = armRot + tuckRotRad;

      if (activeArmTex) {
        ctx.save();
        ctx.translate(finalArmTx, finalArmTy);
        if (finalArmRot !== 0) ctx.rotate(finalArmRot);
        if (tuckScale !== 1) ctx.scale(tuckScale, tuckScale);
        ctx.translate(-sx, -sy);
        ctx.drawImage(activeArmTex, 0, 0, s, s);
        ctx.restore();
      }

      ctx.restore(); // end bottom hem clip

      // Layer 6: Pure-GPU Crisp Vector Micro-VFX (outside hem clip, zero shadowBlur):
      if (curState === "listening") {
        // Gentle sky-blue acoustic ripple arcs beside cupped ear hand (viewer's left).
        ctx.save();
        ctx.strokeStyle = "#3b82f6";
        ctx.lineCap = "round";
        ctx.lineWidth = Math.max(1.1, 1.45 * (s / 84));
        for (let k = 0; k < 2; k += 1) {
          const waveP = (clockSec * 0.72 + k * 0.5) % 1;
          const r = s * (0.048 + waveP * 0.06);
          const alpha = Math.sin(waveP * Math.PI) * (0.3 + perceptual * 0.18);
          if (alpha > 0.02) {
            ctx.globalAlpha = clamp(alpha, 0, 0.44);
            ctx.beginPath();
            ctx.arc(s * 0.24, s * 0.62, r, Math.PI * 0.78, Math.PI * 1.28);
            ctx.stroke();
          }
        }
        ctx.restore();
      } else if (
        (curState === "speaking" || curState === "meeting") &&
        shownArm === "write" &&
        armDeploy > 0.75 &&
        writeEnergy > 0.25 &&
        lineForward
      ) {
        // Ink-tip glint locked to transformed nib position during forward cursive stroke.
        const localNibX = s * PEN_NIB_IN_ARM.x - sx;
        const localNibY = s * PEN_NIB_IN_ARM.y - sy;
        const cosA = Math.cos(finalArmRot);
        const sinA = Math.sin(finalArmRot);
        const nibX = finalArmTx + (localNibX * cosA - localNibY * sinA) * tuckScale;
        const nibY = finalArmTy + (localNibX * sinA + localNibY * cosA) * tuckScale;
        const pulse = 0.55 + 0.45 * Math.sin(writePhase * 1.5);
        drawSparkle(
          ctx,
          nibX + s * 0.014,
          nibY + s * 0.01,
          s * (0.016 + 0.009 * writeEnergy * pulse),
          "#3b82f6",
          (0.32 + 0.36 * writeEnergy) * pulse,
          writePhase * 0.3,
        );
      } else if (curState === "polishing") {
        // Orbiting sky-blue & indigo thinking stars above her tilted head.
        const p1 = 0.5 + 0.5 * Math.sin(clockSec * 3.6);
        const p2 = 0.5 + 0.5 * Math.sin(clockSec * 4.4 + 2.0);
        const p3 = 0.5 + 0.5 * Math.sin(clockSec * 3.1 + 4.2);
        drawSparkle(
          ctx,
          s * 0.82 + Math.cos(clockSec * 1.6) * s * 0.025,
          s * 0.26 + Math.sin(clockSec * 1.6) * s * 0.02,
          s * (0.024 + 0.008 * p1),
          "#3b82f6",
          0.44 + 0.42 * p1,
          clockSec * 0.6,
        );
        drawSparkle(
          ctx,
          s * 0.88 + Math.sin(clockSec * 1.3) * s * 0.02,
          s * 0.38 + Math.cos(clockSec * 1.3) * s * 0.02,
          s * (0.016 + 0.006 * p2),
          "#60a5fa",
          0.36 + 0.4 * p2,
          -clockSec * 0.5,
        );
        drawSparkle(
          ctx,
          s * 0.20,
          s * 0.56 + Math.sin(clockSec * 2.2) * s * 0.02,
          s * (0.018 + 0.007 * p3),
          "#818cf8",
          0.32 + 0.38 * p3,
          clockSec * 0.4,
        );
      } else if (curState === "done") {
        // Radiant blue & gold sparkles blooming around her raised Thumbs-Up & smile over 1050ms.
        const k = clamp((now - doneEnterAtRef.current) / 1050, 0, 1);
        if (k < 1) {
          const ease = 1 - Math.pow(1 - k, 2.2);
          const alpha = Math.sin(k * Math.PI) * 0.92;
          drawSparkle(
            ctx,
            s * 0.14 - ease * s * 0.05,
            s * 0.36 - ease * s * 0.08,
            s * (0.036 * (0.65 + 0.35 * alpha)),
            "#f59e0b",
            alpha,
            k * 1.3,
          );
          drawSparkle(
            ctx,
            s * 0.84 + ease * s * 0.04,
            s * 0.40 - ease * s * 0.09,
            s * (0.036 * (0.65 + 0.35 * alpha)),
            "#3b82f6",
            alpha,
            -k * 1.4,
          );
          drawSparkle(
            ctx,
            s * 0.26 - ease * s * 0.03,
            s * 0.20 - ease * s * 0.05,
            s * 0.024,
            "#60a5fa",
            alpha * 0.88,
            k * 1.8,
          );
          drawSparkle(
            ctx,
            s * 0.76 + ease * s * 0.03,
            s * 0.22 - ease * s * 0.06,
            s * 0.022,
            "#fbbf24",
            alpha * 0.85,
            -k * 1.6,
          );
        }
      }

      ctx.restore(); // end STAGE_SCALE transform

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

    let dprMql: MediaQueryList | null = null;
    const onDprOrResize = () => {
      if (!document.hidden) {
        const s = syncCanvas();
        if (media?.matches) {
          drawStill(s);
        } else {
          start();
        }
      }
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

    rigListeners.add(onReady);
    start();
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      rigListeners.delete(onReady);
      dprMql?.removeEventListener("change", onDprOrResize);
      window.removeEventListener("resize", onDprOrResize);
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
