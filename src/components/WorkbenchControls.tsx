import { formatHotkeyLocalized, formatModifierLabelLocalized, type AppMessages } from "../i18n";
import { AppIcon, type AppIconName, type ShionPoseKey } from "./AppIcon";
import type {
  CloudApiConfig,
  CloudApiFormat,
  HotkeyBinding,
  ResolvedLanguage,
  SystemPromptConfig,
} from "../types";

export const MASKED_KEY_SENTINEL = "__SHION_ENCRYPTED_KEY_UNCHANGED__";

export type NavTab =
  | "voice"
  | "meeting"
  | "engine"
  | "logs"
  | "snippets"
  | "prompts"
  | "appearance";
export type PromptScenarioKey = keyof SystemPromptConfig;
export type RecordTarget =
  | "toggle"
  | "hold"
  | "review"
  | "meeting_offline"
  | "meeting_online"
  | "meeting_pause";
export type AppearancePreviewStage = "listen" | "record" | "polish" | "done" | "privacy";

export const APPEARANCE_PREVIEW_SEQUENCES: Record<
  AppearancePreviewStage,
  Array<{ pose: ShionPoseKey; ms: number }>
> = {
  listen: [
    { pose: "listen", ms: 2800 },
    { pose: "blink", ms: 140 },
    { pose: "listen", ms: 2200 },
    { pose: "listenNod", ms: 1400 },
  ],
  record: [
    { pose: "writeA", ms: 240 },
    { pose: "writeMid", ms: 220 },
    { pose: "writeB", ms: 240 },
    { pose: "writeMid", ms: 220 },
    { pose: "writeC", ms: 280 },
    { pose: "writeFlip", ms: 300 },
    { pose: "pause", ms: 900 },
  ],
  polish: [
    { pose: "pickUp", ms: 650 },
    { pose: "vibeCode", ms: 1800 },
    { pose: "think", ms: 1800 },
  ],
  done: [{ pose: "success", ms: 0 }],
  privacy: [
    { pose: "peekCover", ms: 3200 },
    { pose: "peekGap", ms: 2400 },
  ],
};

export const DEFAULT_CLOUD_API: CloudApiConfig = {
  provider_name: "DeepSeek",
  api_format: "auto",
  base_url: "https://api.deepseek.com",
  model: "deepseek-chat",
  api_key: "",
  fallback_to_local: true,
};

export const DEFAULT_SYSTEM_PROMPTS_FALLBACK: SystemPromptConfig = {
  quick_clean: "",
  longform: "",
  meeting_minutes: "",
  history_projects: "",
};

export const CLOUD_PROVIDER_PRESETS: Array<{
  id: string;
  label: string;
  format: CloudApiFormat;
  baseUrl: string;
  model: string;
  providerName: string;
}> = [
  {
    id: "deepseek",
    label: "DeepSeek",
    format: "auto",
    baseUrl: "https://api.deepseek.com",
    model: "deepseek-chat",
    providerName: "DeepSeek",
  },
  {
    id: "openai",
    label: "OpenAI",
    format: "openai",
    baseUrl: "https://api.openai.com",
    model: "gpt-4o-mini",
    providerName: "OpenAI",
  },
  {
    id: "anthropic",
    label: "Anthropic (Claude)",
    format: "anthropic",
    baseUrl: "https://api.anthropic.com",
    model: "claude-3-5-haiku-latest",
    providerName: "Anthropic (Claude)",
  },
  {
    id: "dashscope",
    label: "阿里云百炼",
    format: "openai",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    model: "qwen-plus",
    providerName: "阿里云百炼 (Qwen)",
  },
  {
    id: "ark",
    label: "火山豆包",
    format: "openai",
    baseUrl: "https://ark.cn-beijing.volces.com/api/v3",
    model: "doubao-1-5-pro-32k",
    providerName: "火山引擎豆包",
  },
  {
    id: "glm",
    label: "智谱 GLM",
    format: "openai",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    model: "glm-4-flash",
    providerName: "智谱 GLM",
  },
];

export const MODIFIER_KEYS = new Set([
  "RightAlt",
  "LeftAlt",
  "RightCtrl",
  "LeftCtrl",
  "RightShift",
  "LeftShift",
  "LeftWin",
  "RightWin",
]);

export const MODIFIER_KEY_TO_GROUP: Record<string, string> = {
  LeftCtrl: "Ctrl",
  RightCtrl: "Ctrl",
  LeftAlt: "Alt",
  RightAlt: "Alt",
  LeftShift: "Shift",
  RightShift: "Shift",
  LeftWin: "Win",
  RightWin: "Win",
};

export function normalizeBrowserKeyCode(code: string): string {
  const map: Record<string, string> = {
    AltRight: "RightAlt",
    AltLeft: "LeftAlt",
    ControlRight: "RightCtrl",
    ControlLeft: "LeftCtrl",
    ShiftRight: "RightShift",
    ShiftLeft: "LeftShift",
    MetaLeft: "LeftWin",
    MetaRight: "RightWin",
  };
  return map[code] ?? code;
}

export const IS_MAC = typeof navigator !== "undefined" && navigator.userAgent.includes("Mac");

export function formatMs(ms: number): string {
  const totalSec = Math.floor(ms / 1000);
  const m = String(Math.floor(totalSec / 60)).padStart(2, "0");
  const s = String(totalSec % 60).padStart(2, "0");
  return `${m}:${s}`;
}

export function NavIcon({ tab }: { tab: NavTab }) {
  const iconMap: Record<NavTab, AppIconName> = {
    voice: "voice",
    meeting: "wave",
    snippets: "snippets",
    appearance: "appearance",
    logs: "logs",
    engine: "engine",
    prompts: "edit",
  };
  return <AppIcon name={iconMap[tab]} size={17} />;
}

export function SelectChevron() {
  return (
    <span className="wx-select-chevron" aria-hidden="true">
      <AppIcon name="chevron" size={13} />
    </span>
  );
}

export function Checkbox({
  checked,
  onToggle,
  ariaLabel,
}: {
  checked: boolean;
  onToggle: () => void;
  ariaLabel: string;
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={checked}
      aria-label={ariaLabel}
      className={`wx-checkbox ${checked ? "checked" : ""}`}
      onClick={onToggle}
    >
      {checked && (
        <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="#ffffff" strokeWidth="2.4">
          <polyline points="3.2 8.4 6.5 11.6 12.8 4.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      )}
    </button>
  );
}

export function Switch({
  checked,
  onToggle,
  ariaLabel,
}: {
  checked: boolean;
  onToggle: () => void;
  ariaLabel: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      className={`wx-switch ${checked ? "on" : ""}`}
      onClick={onToggle}
    >
      <span className="wx-switch-knob" />
    </button>
  );
}

export function KeyPill({
  target,
  binding,
  recordingTarget,
  recordingPreview,
  resolvedLang,
  wt,
  onStartRecord,
  onClear,
}: {
  target: RecordTarget;
  binding: HotkeyBinding | null | undefined;
  recordingTarget: RecordTarget | null;
  recordingPreview: string[];
  resolvedLang: ResolvedLanguage;
  wt: AppMessages["workbench"];
  onStartRecord: (target: RecordTarget) => void;
  onClear: (target: RecordTarget) => void;
}) {
  const isRec = recordingTarget === target;
  const hasBinding = Boolean(binding && binding.key);
  return (
    <div
      className={`wx-keypill ${isRec ? "recording" : ""} ${!hasBinding && !isRec ? "empty" : ""}`}
      onClick={() => onStartRecord(target)}
      title={wt.keyPillTooltip}
    >
      <span>
        {isRec
          ? recordingPreview.length > 0
            ? `${recordingPreview
                .map((m) => formatModifierLabelLocalized(m, resolvedLang, IS_MAC))
                .join(" ")} + ...`
            : wt.keyPillRecording
          : formatHotkeyLocalized(binding, resolvedLang, IS_MAC)}
      </span>
      {hasBinding && !isRec && (
        <button
          type="button"
          className="wx-keypill-clear"
          aria-label={wt.keyPillClearAria}
          onClick={(e) => {
            e.stopPropagation();
            onClear(target);
          }}
        >
          ×
        </button>
      )}
    </div>
  );
}

export function CloudConsentModal({
  open,
  countdown,
  hotwordsAuthorized,
  onToggleHotwords,
  onCancel,
  onConfirm,
  copy,
}: {
  open: boolean;
  countdown: number;
  hotwordsAuthorized: boolean;
  onToggleHotwords: (checked: boolean) => void;
  onCancel: () => void;
  onConfirm: () => void;
  copy: AppMessages["workbench"]["cloudConsent"];
}) {
  if (!open) return null;
  return (
    <div className="vault-modal-backdrop" role="dialog" aria-modal="true">
      <div className="cloud-consent-modal">
        <div className="cloud-consent-head">
          <div className="vault-locked-icon" style={{ width: 44, height: 44 }}>
            <AppIcon name="shield" size={22} />
          </div>
          <div>
            <h2 className="vault-modal-title" style={{ margin: 0 }}>
              {copy.title}
            </h2>
            <p className="vault-modal-desc" style={{ marginTop: 4 }}>
              {copy.subtitle}
            </p>
          </div>
        </div>

        <ul className="cloud-consent-points">
          <li>{copy.point1}</li>
          <li>{copy.point2}</li>
          <li>{copy.point3}</li>
        </ul>

        <label className="cloud-consent-check">
          <input
            type="checkbox"
            checked={hotwordsAuthorized}
            onChange={(e) => onToggleHotwords(e.target.checked)}
          />
          <div>
            <div className="wx-row-title" style={{ fontSize: 13 }}>
              {copy.hotwordsCheckboxLabel}
            </div>
            <div className="wx-row-desc" style={{ marginTop: 2 }}>
              {copy.hotwordsCheckboxHint}
            </div>
          </div>
        </label>

        <div className="wx-row-actions" style={{ justifyContent: "flex-end", marginTop: 4 }}>
          <button type="button" className="wx-btn" onClick={onCancel}>
            {copy.cancelBtn}
          </button>
          <button
            type="button"
            className="wx-btn primary"
            disabled={countdown > 0}
            onClick={onConfirm}
          >
            {countdown > 0 ? copy.waitBtn(countdown) : copy.confirmBtn}
          </button>
        </div>
      </div>
    </div>
  );
}
