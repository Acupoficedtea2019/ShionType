import { useEffect, useState } from "react";
import { AppIcon, type AppIconName } from "../../components/AppIcon";
import { SpringCollapse } from "../../components/CollapsibleCard";
import { ShionAnimatedHero } from "../../components/ShionAnimatedHero";
import {
  DEFAULT_SYSTEM_PROMPTS_FALLBACK,
  type PromptScenarioKey,
} from "../../components/WorkbenchControls";
import { useAppStore } from "../../stores/appStore";
import type { SystemPromptConfig } from "../../types";

export function PromptsTab() {
  const {
    cfg,
    wt,
    defaultPrompts,
    draftPrompts,
    setDraftPrompts,
    activePromptKey,
    setActivePromptKey,
    persistConfigPatch,
  } = useAppStore();

  const [editingText, setEditingText] = useState<string | null>(null);
  const [editorOpen, setEditorOpen] = useState<boolean>(false);

  useEffect(() => {
    setEditingText(null);
    setEditorOpen(false);
    if (activePromptKey === "longform") {
      setActivePromptKey("quick_clean");
    }
  }, [activePromptKey, setActivePromptKey]);

  if (!cfg) return null;

  const effectivePromptKey: PromptScenarioKey =
    activePromptKey === "longform" ? "quick_clean" : activePromptKey;
  const scenarioKeys: Array<{ key: PromptScenarioKey; icon: AppIconName }> = [
    { key: "quick_clean", icon: "voice" },
    { key: "meeting_minutes", icon: "wave" },
    { key: "history_projects", icon: "logs" },
  ];
  const scenarioMeta = wt.prompts.scenarios[effectivePromptKey];
  const currentCustom = draftPrompts[effectivePromptKey] ?? "";
  const currentDefault = defaultPrompts[effectivePromptKey] ?? "";
  const activeValue = editingText !== null ? editingText : currentCustom;
  const isCustomized =
    editingText !== null
      ? activeValue.trim().length > 0 && activeValue.trim() !== currentDefault.trim()
      : currentCustom.trim().length > 0;
  const displayedValue =
    editingText !== null ? editingText : isCustomized ? currentCustom : currentDefault;
  const availableVars =
    effectivePromptKey === "quick_clean"
      ? ["{{hotwords}}", "{{punctuation_rule}}"]
      : effectivePromptKey === "history_projects"
        ? []
        : ["{{hotwords}}"];

  return (
    <>
      <h1 className="wx-page-title">{wt.prompts.title}</h1>

      <div className="shion-hero" style={{ minHeight: 132 }}>
        <div className="shion-hero-bg" aria-hidden="true" />
        <div className="shion-hero-content">
          <h2 className="shion-hero-title">{wt.prompts.heroTitle}</h2>
        </div>
        <AppIcon name="spark" size={18} className="shion-hero-spark" />
        <ShionAnimatedHero scenario="prompts" size={132} />
      </div>

      <div className="wx-prompt-tabs">
        {scenarioKeys.map(({ key, icon }) => {
          const info = wt.prompts.scenarios[key];
          const active = effectivePromptKey === key;
          const custom = Boolean((draftPrompts[key] ?? "").trim());
          return (
            <button
              key={key}
              type="button"
              className={`wx-prompt-tab ${active ? "active" : ""}`}
              onClick={() => setActivePromptKey(key)}
            >
              <AppIcon name={icon} size={16} />
              <span style={{ flex: 1 }}>{info.tab}</span>
              {custom && <span className="wx-status-dot ok" />}
            </button>
          );
        })}
      </div>

      <div className="wx-card wx-collapsible-card">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            padding: "16px 20px",
          }}
        >
          <div style={{ minWidth: 0, flex: 1 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <div className="wx-row-title">{scenarioMeta.title}</div>
              <span
                className="wx-tier-badge"
                style={{
                  background: isCustomized ? "var(--accent-soft)" : "#f1f5f9",
                  color: isCustomized ? "var(--accent)" : "var(--muted)",
                  borderColor: isCustomized ? "#bfdbfe" : "#e2e8f0",
                  flexShrink: 0,
                }}
              >
                {isCustomized ? wt.prompts.statusCustom : wt.prompts.statusDefault}
              </span>
            </div>
            {scenarioMeta.desc && (
              <div className="wx-row-desc" style={{ marginTop: 4 }}>
                {scenarioMeta.desc}
              </div>
            )}
          </div>
          <button
            type="button"
            className={`wx-btn ${editorOpen ? "" : "primary"}`}
            aria-expanded={editorOpen}
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: 6,
              flexShrink: 0,
              whiteSpace: "nowrap",
            }}
            onClick={() => setEditorOpen((v) => !v)}
          >
            <AppIcon name="edit" size={14} />
            <span>{editorOpen ? wt.prompts.collapseBtn : wt.prompts.editBtn}</span>
          </button>
        </div>

        <SpringCollapse open={editorOpen}>
          <div
            className="wx-collapsible-content"
            style={{
              padding: "14px 20px 18px",
              display: "flex",
              flexDirection: "column",
              gap: 12,
            }}
          >
            <textarea
              className="wx-prompt-editor"
              value={displayedValue}
              onChange={(e) => {
                const val = e.target.value;
                setEditingText(val);
                setDraftPrompts((prev) => ({
                  ...prev,
                  [effectivePromptKey]: val,
                }));
              }}
            />

            {availableVars.length > 0 && (
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span className="wx-row-desc" style={{ marginTop: 0 }}>
                  {wt.prompts.varsLabel}
                </span>
                {availableVars.map((v) => (
                  <button
                    key={v}
                    type="button"
                    className="wx-preset-chip"
                    onClick={() => {
                      const nextVal = displayedValue.includes(v)
                        ? displayedValue
                        : `${displayedValue.trimEnd()}\n${v}`;
                      setEditingText(nextVal);
                      setDraftPrompts((prev) => ({
                        ...prev,
                        [effectivePromptKey]: nextVal,
                      }));
                    }}
                  >
                    {v}
                  </button>
                ))}
              </div>
            )}

            <div className="wx-detect-banner" style={{ background: "#f8fafc", borderColor: "#e2e8f0", color: "var(--muted)" }}>
              <span>{scenarioMeta.guardrail}</span>
            </div>

            <div className="wx-row-actions" style={{ justifyContent: "space-between", flexWrap: "wrap" }}>
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="wx-btn"
                  onClick={() => {
                    setEditingText(null);
                    const updated: SystemPromptConfig = {
                      ...draftPrompts,
                      [effectivePromptKey]: "",
                    };
                    setDraftPrompts(updated);
                    void persistConfigPatch(
                      { system_prompts: updated },
                      wt.toasts.promptReset,
                    );
                  }}
                >
                  {wt.prompts.resetOneBtn}
                </button>
                <button
                  type="button"
                  className="wx-btn"
                  onClick={() => {
                    setEditingText(null);
                    const cleared = { ...DEFAULT_SYSTEM_PROMPTS_FALLBACK };
                    setDraftPrompts(cleared);
                    void persistConfigPatch(
                      { system_prompts: cleared },
                      wt.toasts.promptsAllReset,
                    );
                  }}
                >
                  {wt.prompts.resetAllBtn}
                </button>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button
                  type="button"
                  className="wx-btn"
                  onClick={() => setEditorOpen(false)}
                >
                  {wt.prompts.collapseBtn}
                </button>
                <button
                  type="button"
                  className="wx-btn primary"
                  onClick={() => {
                    const rawVal =
                      editingText !== null ? editingText : (draftPrompts[effectivePromptKey] ?? "");
                    const normalizedVal =
                      rawVal.trim() === "" || rawVal.trim() === currentDefault.trim() ? "" : rawVal;
                    const nextPrompts: SystemPromptConfig = {
                      ...draftPrompts,
                      [effectivePromptKey]: normalizedVal,
                    };
                    setDraftPrompts(nextPrompts);
                    setEditingText(null);
                    setEditorOpen(false);
                    void persistConfigPatch(
                      { system_prompts: nextPrompts },
                      wt.toasts.promptSaved,
                    );
                  }}
                >
                  {wt.prompts.saveBtn}
                </button>
              </div>
            </div>
          </div>
        </SpringCollapse>
      </div>
    </>
  );
}
