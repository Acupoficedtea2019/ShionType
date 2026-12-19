import type { CSSProperties } from "react";
import wakeImg from "../assets/shion/poses/01-wake.png";
import listenImg from "../assets/shion/poses/02-listen.png";
import writeAImg from "../assets/shion/poses/03-write-a.png";
import writeBImg from "../assets/shion/poses/04-write-b.png";
import pickUpImg from "../assets/shion/poses/05-pick-up.png";
import tossImg from "../assets/shion/poses/06-toss.png";
import blinkImg from "../assets/shion/poses/07-blink.png";
import pauseImg from "../assets/shion/poses/08-pause.png";
import writeCImg from "../assets/shion/poses/09-write-c.png";
import thinkImg from "../assets/shion/poses/10-think.png";
import catchImg from "../assets/shion/poses/11-catch.png";
import successImg from "../assets/shion/poses/12-success.png";
import peekCoverImg from "../assets/shion/poses/13-peek-cover.png";
import peekGapImg from "../assets/shion/poses/14-peek-gap.png";
import vibeCodeImg from "../assets/shion/poses/15-vibe-code.png";
import listenNodImg from "../assets/shion/poses/16-listen-nod.png";
import writeFlipImg from "../assets/shion/poses/17-write-flip.png";
import confusedImg from "../assets/shion/poses/18-confused.png";
import faceLeftImg from "../assets/shion/poses/19-face-left.png";
import faceFrontImg from "../assets/shion/poses/20-face-front.png";
import faceLeftBlinkImg from "../assets/shion/poses/21-face-left-blink.png";
import vibeCodeBlinkImg from "../assets/shion/poses/22-vibe-code-blink.png";
import writeMidImg from "../assets/shion/poses/23-write-mid.png";
import cloudThinkImg from "../assets/shion/poses/24-cloud-think.png";
import peekCoverCleanImg from "../assets/shion/poses/25-peek-cover-clean.png";
import peekGapCleanImg from "../assets/shion/poses/26-peek-gap-clean.png";
import faceFrontBlinkImg from "../assets/shion/poses/27-face-front-blink.png";
import faceFrontSquishImg from "../assets/shion/poses/28-face-front-squish.png";
import avatarImg from "../assets/shion/avatar.png";
import trayMarkSvgUrl from "../assets/shion/tray-mark.svg";

const RAW_ICONS = import.meta.glob<string>("../assets/icons/*.svg", {
  query: "?raw",
  import: "default",
  eager: true,
});

export type AppIconName =
  | "add"
  | "alert"
  | "appearance"
  | "check"
  | "chevron"
  | "close"
  | "copy"
  | "delete"
  | "download"
  | "edit"
  | "engine"
  | "folder"
  | "help"
  | "hourglass"
  | "keyboard"
  | "language"
  | "lock"
  | "logs"
  | "longform"
  | "loop"
  | "maximize"
  | "minimize"
  | "next"
  | "pause"
  | "pin"
  | "play"
  | "refresh"
  | "search"
  | "settings"
  | "shield"
  | "snippets"
  | "spark"
  | "stop"
  | "tray"
  | "unlock"
  | "upload"
  | "voice"
  | "wave";

const ICON_MAP: Record<string, string> = {};
for (const [path, svg] of Object.entries(RAW_ICONS)) {
  const name = path.split("/").pop()?.replace(/\.svg$/i, "") ?? "";
  if (name) {
    ICON_MAP[name] = svg;
  }
}

interface AppIconProps {
  name: AppIconName;
  size?: number;
  className?: string;
  style?: CSSProperties;
}

export function AppIcon({ name, size = 18, className = "", style }: AppIconProps) {
  const raw = ICON_MAP[name] ?? "";
  return (
    <span
      className={`app-ico ${className}`}
      style={{ width: size, height: size, ...style }}
      aria-hidden="true"
      dangerouslySetInnerHTML={{ __html: raw }}
    />
  );
}

export type ShionPoseKey =
  | "wake"
  | "listen"
  | "writeA"
  | "writeB"
  | "pickUp"
  | "toss"
  | "blink"
  | "pause"
  | "writeC"
  | "think"
  | "catch"
  | "success"
  | "peekCover"
  | "peekGap"
  | "vibeCode"
  | "listenNod"
  | "writeFlip"
  | "confused"
  | "faceLeft"
  | "faceFront"
  | "faceLeftBlink"
  | "vibeCodeBlink"
  | "writeMid"
  | "cloudThink"
  | "peekCoverClean"
  | "peekGapClean"
  | "faceFrontBlink"
  | "faceFrontSquish";

export const SHION_POSES: Record<ShionPoseKey, string> = {
  wake: wakeImg,
  listen: listenImg,
  writeA: writeAImg,
  writeB: writeBImg,
  pickUp: pickUpImg,
  toss: tossImg,
  blink: blinkImg,
  pause: pauseImg,
  writeC: writeCImg,
  think: thinkImg,
  catch: catchImg,
  success: successImg,
  peekCover: peekCoverImg,
  peekGap: peekGapImg,
  vibeCode: vibeCodeImg,
  listenNod: listenNodImg,
  writeFlip: writeFlipImg,
  confused: confusedImg,
  faceLeft: faceLeftImg,
  faceFront: faceFrontImg,
  faceLeftBlink: faceLeftBlinkImg,
  vibeCodeBlink: vibeCodeBlinkImg,
  writeMid: writeMidImg,
  cloudThink: cloudThinkImg,
  peekCoverClean: peekCoverCleanImg,
  peekGapClean: peekGapCleanImg,
  faceFrontBlink: faceFrontBlinkImg,
  faceFrontSquish: faceFrontSquishImg,
};

export const SHION_POSE_NO_FLIP: ReadonlySet<ShionPoseKey> = new Set([
  "peekCover",
  "peekGap",
  "peekCoverClean",
  "peekGapClean",
  "cloudThink",
  "vibeCode",
  "vibeCodeBlink",
  "confused",
  "faceLeft",
  "faceLeftBlink",
  "faceFront",
  "faceFrontBlink",
  "faceFrontSquish",
]);

export const SHION_AVATAR = avatarImg;
export const TRAY_MARK_SVG = trayMarkSvgUrl;
