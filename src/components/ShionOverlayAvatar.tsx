import { memo, useEffect, useRef, useState, type MutableRefObject } from "react";
import { ShionRigCanvas, type ShionRigState } from "./ShionRigCanvas";

export type OverlayAvatarBackend = "rig" | "webm" | "rive";

export interface ShionOverlayAvatarProps {
  state: ShionRigState;
  speakingActive: boolean;
  audioLevel?: number;
  audioLevelRef?: MutableRefObject<number>;
  size?: number;
  className?: string;
  alt?: string;
  backend?: OverlayAvatarBackend;
  webmSources?: Partial<Record<ShionRigState, string>>;
  riveConfig?: { src: string; stateMachine: string };
}

/**
 * Pluggable high-refresh overlay avatar controller.
 * Defaults to the local 60-240Hz 4-layer articulated `ShionRigCanvas` while supporting
 * transparent WebM/Alpha loop clips and future `.riv` state machines with zero call-site churn.
 */
export const ShionOverlayAvatar = memo(function ShionOverlayAvatar({
  state,
  speakingActive,
  audioLevel = 0,
  audioLevelRef,
  size = 84,
  className = "",
  alt = "Shion",
  backend = "rig",
  webmSources,
  riveConfig: _riveConfig,
}: ShionOverlayAvatarProps) {
  const [videoFailed, setVideoFailed] = useState<boolean>(false);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const activeWebmSrc =
    backend === "webm" && !videoFailed
      ? webmSources?.[state] ?? webmSources?.listening
      : undefined;

  useEffect(() => {
    setVideoFailed(false);
  }, [activeWebmSrc]);

  useEffect(() => {
    const vid = videoRef.current;
    if (!vid || !activeWebmSrc) return;
    void vid.play().catch(() => {});
  }, [activeWebmSrc]);

  if (activeWebmSrc) {
    return (
      <video
        ref={videoRef}
        src={activeWebmSrc}
        autoPlay
        loop
        muted
        playsInline
        preload="auto"
        aria-label={alt}
        className={`shion-sprite-stage ${className}`.trim()}
        style={{ width: size, height: size, objectFit: "contain", pointerEvents: "none" }}
        onError={() => setVideoFailed(true)}
      />
    );
  }

  // `backend === "rive"` falls cleanly through to `ShionRigCanvas` until `@rive-app/canvas-lite` + `.riv` asset is attached.
  return (
    <ShionRigCanvas
      state={state}
      speakingActive={speakingActive}
      audioLevel={audioLevel}
      audioLevelRef={audioLevelRef}
      size={size}
      className={className}
      alt={alt}
    />
  );
});
