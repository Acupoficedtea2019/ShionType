import type {
  BidirectionalTranslatePair,
  HotkeyBinding,
  ResolvedLanguage,
  UiLanguage,
} from "./types";
import { ZH_MESSAGES, type AppMessages, type TierCopy } from "./locales/zh";
import { EN_MESSAGES } from "./locales/en";
import { PL_MESSAGES } from "./locales/pl";
import { JA_MESSAGES } from "./locales/ja";
import { KO_MESSAGES } from "./locales/ko";
import { DE_MESSAGES } from "./locales/de";
import { FR_MESSAGES } from "./locales/fr";

export type { AppMessages, TierCopy };

export const UI_LANGUAGE_LIST: ReadonlyArray<{ code: ResolvedLanguage; label: string }> = [
  { code: "zh", label: "简体中文" },
  { code: "en", label: "English" },
  { code: "pl", label: "Polski" },
  { code: "ja", label: "日本語" },
  { code: "ko", label: "한국어" },
  { code: "de", label: "Deutsch" },
  { code: "fr", label: "Français" },
];

export const BI_TRANSLATE_PAIRS: ReadonlyArray<BidirectionalTranslatePair> = [
  "zh_en",
  "zh_pl",
  "zh_ja",
  "zh_ko",
  "zh_de",
  "zh_fr",
];

function matchSupportedLocale(raw: string): ResolvedLanguage | null {
  const n = raw.trim().toLowerCase();
  if (n === "zh" || n.startsWith("zh-") || n.startsWith("zh_")) return "zh";
  if (n === "en" || n.startsWith("en-") || n.startsWith("en_")) return "en";
  if (n === "pl" || n.startsWith("pl-") || n.startsWith("pl_")) return "pl";
  if (n === "ja" || n.startsWith("ja-") || n.startsWith("ja_")) return "ja";
  if (n === "ko" || n.startsWith("ko-") || n.startsWith("ko_")) return "ko";
  if (n === "de" || n.startsWith("de-") || n.startsWith("de_")) return "de";
  if (n === "fr" || n.startsWith("fr-") || n.startsWith("fr_")) return "fr";
  return null;
}

export function detectBrowserLanguage(): ResolvedLanguage {
  if (typeof navigator === "undefined") return "en";
  const langs =
    Array.isArray(navigator.languages) && navigator.languages.length > 0
      ? navigator.languages
      : [navigator.language || "en"];
  for (const l of langs) {
    if (typeof l === "string") {
      const matched = matchSupportedLocale(l);
      if (matched) return matched;
    }
  }
  return "en";
}

export function resolveUiLanguage(
  pref: UiLanguage | string | undefined | null,
  systemLang: ResolvedLanguage,
): ResolvedLanguage {
  const normalized = (pref ?? "auto").toString().trim().toLowerCase();
  if (!normalized || normalized === "auto") return systemLang;
  return matchSupportedLocale(normalized) ?? systemLang;
}

export function formatModifierLabelLocalized(
  mod: string,
  _lang: ResolvedLanguage,
  isMac: boolean,
): string {
  if (isMac) {
    const macMap: Record<string, string> = {
      Alt: "⌥",
      Ctrl: "⌃",
      Shift: "⇧",
      Win: "⌘",
    };
    return macMap[mod] ?? mod;
  }
  return mod;
}

const NOT_SET_LABELS: Record<ResolvedLanguage, string> = {
  zh: "未设置",
  en: "Not set",
  pl: "Nie ustawiono",
  ja: "未設定",
  ko: "설정 안 됨",
  de: "Nicht belegt",
  fr: "Non défini",
};

const SIDE_WORDS: Record<ResolvedLanguage, { left: string; right: string }> = {
  zh: { left: "左", right: "右" },
  en: { left: "Left ", right: "Right " },
  pl: { left: "Lewy ", right: "Prawy " },
  ja: { left: "左", right: "右" },
  ko: { left: "왼쪽 ", right: "오른쪽 " },
  de: { left: "Links ", right: "Rechts " },
  fr: { left: "G ", right: "D " },
};

export function formatKeyLabelLocalized(
  key: string,
  lang: ResolvedLanguage,
  isMac: boolean,
): string {
  const side = SIDE_WORDS[lang] ?? SIDE_WORDS.en;
  if (isMac) {
    const macMap: Record<string, string> = {
      RightAlt: `${side.right}Option ⌥`,
      LeftAlt: `${side.left}Option ⌥`,
      RightCtrl: `${side.right}Control ⌃`,
      LeftCtrl: `${side.left}Control ⌃`,
      RightShift: `${side.right}Shift ⇧`,
      LeftShift: `${side.left}Shift ⇧`,
      LeftWin: `${side.left}Command ⌘`,
      RightWin: `${side.right}Command ⌘`,
      CapsLock: "CapsLock",
      Space: "Space",
      Backquote: "`",
      Minus: "-",
      Equal: "=",
    };
    if (macMap[key]) return macMap[key];
  } else {
    const winMap: Record<string, string> = {
      RightAlt: `${side.right}Alt`,
      LeftAlt: `${side.left}Alt`,
      RightCtrl: `${side.right}Ctrl`,
      LeftCtrl: `${side.left}Ctrl`,
      RightShift: `${side.right}Shift`,
      LeftShift: `${side.left}Shift`,
      LeftWin: `${side.left}Win`,
      RightWin: `${side.right}Win`,
      CapsLock: "CapsLock",
      Space: "Space",
      Backquote: "`",
      Minus: "-",
      Equal: "=",
    };
    if (winMap[key]) return winMap[key];
  }

  const commonMap: Record<string, string> = {
    BracketLeft: "[",
    BracketRight: "]",
    Backslash: "\\",
    Semicolon: ";",
    Quote: "'",
    Comma: ",",
    Period: ".",
    Slash: "/",
    ArrowLeft: "←",
    ArrowRight: "→",
    ArrowUp: "↑",
    ArrowDown: "↓",
  };
  if (commonMap[key]) return commonMap[key];

  if (key.startsWith("Key") && key.length === 4) return key.slice(3);
  if (key.startsWith("Digit") && key.length === 6) return key.slice(5);
  if (key.startsWith("Numpad") && key.length === 7) return `Num${key.slice(6)}`;
  return key;
}

export function formatHotkeyLocalized(
  binding: HotkeyBinding | null | undefined,
  lang: ResolvedLanguage,
  isMac: boolean,
): string {
  if (!binding || !binding.key) {
    return NOT_SET_LABELS[lang] ?? NOT_SET_LABELS.en;
  }
  const parts = [
    ...binding.modifiers.map((m) => formatModifierLabelLocalized(m, lang, isMac)),
    formatKeyLabelLocalized(binding.key, lang, isMac),
  ];
  return parts.join(" ");
}

const MESSAGES_MAP: Record<ResolvedLanguage, AppMessages> = {
  zh: ZH_MESSAGES,
  en: EN_MESSAGES,
  pl: PL_MESSAGES,
  ja: JA_MESSAGES,
  ko: KO_MESSAGES,
  de: DE_MESSAGES,
  fr: FR_MESSAGES,
};

export function getMessages(lang: ResolvedLanguage): AppMessages {
  return MESSAGES_MAP[lang] ?? EN_MESSAGES;
}
