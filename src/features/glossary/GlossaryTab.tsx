import { useRef, useState } from "react";
import { Switch } from "../../components/WorkbenchControls";
import { ipc } from "../../services/ipc";
import { useAppStore } from "../../stores/appStore";
import type { GlossaryImportTarget, VoiceSnippet } from "../../types";

export function GlossaryTab() {
  const {
    cfg,
    snapshot,
    wt,
    resolvedLang,
    draftWeatherCity,
    setDraftWeatherCity,
    persistConfigPatch,
    showToast,
  } = useAppStore();

  const [newHotword, setNewHotword] = useState<string>("");
  const [newSnippetTrigger, setNewSnippetTrigger] = useState<string>("");
  const [newSnippetContent, setNewSnippetContent] = useState<string>("");
  const [busyWeather, setBusyWeather] = useState<boolean>(false);

  const glossaryFileInputRef = useRef<HTMLInputElement | null>(null);
  const importTargetRef = useRef<GlossaryImportTarget>("auto");

  if (!cfg) return null;

  const handleAddHotword = async () => {
    const word = newHotword.trim();
    if (!word) return;
    if (cfg.hotwords.includes(word)) {
      setNewHotword("");
      return;
    }
    setNewHotword("");
    await persistConfigPatch({ hotwords: [...cfg.hotwords, word] }, wt.toasts.hotwordAdded(word));
  };

  const handleRemoveHotword = async (word: string) => {
    await persistConfigPatch({
      hotwords: cfg.hotwords.filter((w) => w !== word),
    });
  };

  const handleAddSnippet = async () => {
    const trigger = newSnippetTrigger.trim();
    const content = newSnippetContent.trim();
    if (!trigger || !content) {
      showToast(wt.toasts.needSnippetFields);
      return;
    }
    const next: VoiceSnippet[] = [
      ...cfg.snippets.filter((s) => s.trigger !== trigger),
      { trigger, content, enabled: true },
    ];
    setNewSnippetTrigger("");
    setNewSnippetContent("");
    await persistConfigPatch({ snippets: next }, wt.toasts.snippetAdded(trigger));
  };

  const handleToggleSnippet = async (trigger: string) => {
    const next = cfg.snippets.map((s) =>
      s.trigger === trigger ? { ...s, enabled: !s.enabled } : s,
    );
    await persistConfigPatch({ snippets: next });
  };

  const handleRemoveSnippet = async (trigger: string) => {
    const next = cfg.snippets.filter((s) => s.trigger !== trigger);
    await persistConfigPatch({ snippets: next });
  };

  const triggerGlossaryImport = (target: GlossaryImportTarget) => {
    importTargetRef.current = target;
    if (glossaryFileInputRef.current) {
      glossaryFileInputRef.current.value = "";
      glossaryFileInputRef.current.click();
    }
  };

  const handleGlossaryFileSelected = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    try {
      const content = await file.text();
      const res = await ipc.importGlossaryText(content, importTargetRef.current, false);
      const parts: string[] = [];
      if (res.added_hotwords > 0) parts.push(wt.toasts.importAddedHotwords(res.added_hotwords));
      if (res.skipped_hotwords > 0) parts.push(wt.toasts.importSkippedHotwords(res.skipped_hotwords));
      if (res.added_snippets > 0) parts.push(wt.toasts.importAddedSnippets(res.added_snippets));
      if (res.updated_snippets > 0) parts.push(wt.toasts.importUpdatedSnippets(res.updated_snippets));
      if (parts.length === 0) {
        showToast(wt.toasts.importEmpty);
      } else {
        showToast(wt.toasts.importDone(parts.join(resolvedLang === "zh" || resolvedLang === "ja" ? "、" : ", ")));
      }
    } catch (err) {
      showToast(wt.toasts.importFailed(String(err)));
    }
  };

  const handleExportGlossaryMd = async () => {
    try {
      const md = await ipc.exportGlossaryMarkdown();
      const blob = new Blob([md], { type: "text/markdown;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "shion-type-glossary.md";
      document.body.appendChild(link);
      link.click();
      link.remove();
      URL.revokeObjectURL(url);
      showToast(wt.toasts.exportedMd);
    } catch (err) {
      showToast(wt.toasts.exportFailed(String(err)));
    }
  };

  return (
    <>
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 12,
          marginBottom: 18,
        }}
      >
        <h1 className="wx-page-title" style={{ margin: 0 }}>
          {wt.snippets.title}
        </h1>
        <div className="wx-row-actions">
          <button
            type="button"
            className="wx-btn primary"
            onClick={() => triggerGlossaryImport("auto")}
          >
            {wt.snippets.importBtn}
          </button>
          <button type="button" className="wx-btn" onClick={handleExportGlossaryMd}>
            {wt.snippets.exportBtn}
          </button>
        </div>
      </div>

      <input
        ref={glossaryFileInputRef}
        type="file"
        accept=".md,.markdown,.txt"
        style={{ display: "none" }}
        onChange={handleGlossaryFileSelected}
      />

      <div className="wx-card-pad">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
          }}
        >
          <div className="wx-row-title">{wt.snippets.snippetsTitle}</div>
          <button
            type="button"
            className="wx-btn"
            onClick={() => triggerGlossaryImport("snippets")}
          >
            {wt.snippets.importSnippetsBtn}
          </button>
        </div>
        {wt.snippets.snippetsDesc && (
          <div className="wx-row-desc" style={{ marginTop: -6 }}>
            {wt.snippets.snippetsDesc}
          </div>
        )}
        <div className="wx-row-actions">
          <input
            className="wx-input"
            style={{ flex: "0 0 180px" }}
            placeholder={wt.snippets.triggerPlaceholder}
            value={newSnippetTrigger}
            onChange={(e) => setNewSnippetTrigger(e.target.value)}
          />
          <input
            className="wx-input"
            style={{ flex: 1, minWidth: 180 }}
            placeholder={wt.snippets.contentPlaceholder}
            value={newSnippetContent}
            onChange={(e) => setNewSnippetContent(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void handleAddSnippet();
            }}
          />
          <button type="button" className="wx-btn primary" onClick={handleAddSnippet}>
            {wt.snippets.addBtn}
          </button>
        </div>

        {cfg.snippets.length > 0 && (
          <div style={{ marginTop: 4 }}>
            {cfg.snippets.map((s) => (
              <div key={s.trigger} className="wx-row">
                <div className="wx-row-text">
                  <div className="wx-row-title">{s.trigger}</div>
                  <div className="wx-row-desc">{s.content}</div>
                </div>
                <div className="wx-row-actions">
                  <Switch
                    checked={s.enabled}
                    ariaLabel={wt.snippets.enableAria(s.trigger)}
                    onToggle={() => void handleToggleSnippet(s.trigger)}
                  />
                  <button
                    type="button"
                    className="wx-btn"
                    onClick={() => void handleRemoveSnippet(s.trigger)}
                  >
                    {wt.snippets.deleteBtn}
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>

      <div className="wx-card-pad">
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
          }}
        >
          <div className="wx-row-title">{wt.snippets.hotwordsTitle}</div>
          <button
            type="button"
            className="wx-btn"
            onClick={() => triggerGlossaryImport("hotwords")}
          >
            {wt.snippets.importHotwordsBtn}
          </button>
        </div>
        {wt.snippets.hotwordsDesc && (
          <div className="wx-row-desc" style={{ marginTop: -6 }}>
            {wt.snippets.hotwordsDesc}
          </div>
        )}
        <div className="wx-row-actions">
          <input
            className="wx-input"
            style={{ flex: 1 }}
            placeholder={wt.snippets.hotwordPlaceholder}
            value={newHotword}
            onChange={(e) => setNewHotword(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void handleAddHotword();
            }}
          />
          <button type="button" className="wx-btn primary" onClick={handleAddHotword}>
            {wt.snippets.addBtn}
          </button>
        </div>
        <div className="wx-chip-list">
          {cfg.hotwords.map((word) => (
            <span key={word} className="wx-chip">
              {word}
              <button type="button" onClick={() => void handleRemoveHotword(word)}>
                ×
              </button>
            </span>
          ))}
        </div>
      </div>

      <div className="wx-card">
        <div className="wx-card-group-title">{wt.snippets.extGroupTitle}</div>

        <div className="wx-row">
          <div className="wx-row-text">
            <div className="wx-row-title">{wt.snippets.smartCalcTitle}</div>
            <div className="wx-row-desc">{wt.snippets.smartCalcDesc}</div>
          </div>
          <Switch
            checked={cfg.smart_calc_enabled}
            ariaLabel={wt.snippets.smartCalcTitle}
            onToggle={() =>
              void persistConfigPatch(
                { smart_calc_enabled: !cfg.smart_calc_enabled },
                !cfg.smart_calc_enabled ? wt.toasts.smartCalcOn : wt.toasts.smartCalcOff,
              )
            }
          />
        </div>

        <div className="wx-row">
          <div className="wx-row-text">
            <div className="wx-row-title">{wt.snippets.voiceCmdsTitle}</div>
            <div className="wx-row-desc">{wt.snippets.voiceCmdsDesc}</div>
          </div>
          <Switch
            checked={cfg.smart_voice_commands_enabled ?? true}
            ariaLabel={wt.snippets.voiceCmdsTitle}
            onToggle={() => {
              const next = !(cfg.smart_voice_commands_enabled ?? true);
              void persistConfigPatch(
                { smart_voice_commands_enabled: next },
                next ? wt.toasts.voiceCmdsOn : wt.toasts.voiceCmdsOff,
              );
            }}
          />
        </div>

        <div className="wx-row">
          <div className="wx-row-text">
            <div className="wx-row-title">{wt.snippets.weatherTitle}</div>
            <div className="wx-row-desc">
              {cfg.weather_enabled
                ? snapshot?.weather_preview || wt.snippets.weatherFetching
                : wt.snippets.weatherOffDesc}
            </div>
          </div>
          <Switch
            checked={cfg.weather_enabled}
            ariaLabel={wt.snippets.weatherTitle}
            onToggle={() =>
              void persistConfigPatch(
                { weather_enabled: !cfg.weather_enabled },
                !cfg.weather_enabled ? wt.toasts.weatherOn : wt.toasts.weatherOff,
              )
            }
          />
        </div>

        {cfg.weather_enabled && (
          <div className="wx-row">
            <div className="wx-row-text">
              <div className="wx-row-title">{wt.snippets.weatherCityTitle}</div>
              <div className="wx-row-desc">{wt.snippets.weatherCityDesc}</div>
            </div>
            <div className="wx-row-actions">
              <input
                className="wx-input"
                style={{ width: 120 }}
                placeholder={wt.snippets.weatherCityPlaceholder}
                value={draftWeatherCity}
                onChange={(e) => setDraftWeatherCity(e.target.value)}
                onBlur={() => {
                  if (draftWeatherCity.trim() !== (cfg.weather_city ?? "")) {
                    void persistConfigPatch(
                      { weather_city: draftWeatherCity.trim() },
                      wt.toasts.weatherCityUpdated,
                    );
                  }
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    void persistConfigPatch(
                      { weather_city: draftWeatherCity.trim() },
                      wt.toasts.weatherCityUpdated,
                    );
                  }
                }}
              />
              <button
                type="button"
                className="wx-btn"
                disabled={busyWeather}
                onClick={async () => {
                  setBusyWeather(true);
                  try {
                    if (draftWeatherCity.trim() !== (cfg.weather_city ?? "")) {
                      await persistConfigPatch({
                        weather_city: draftWeatherCity.trim(),
                      });
                    }
                    const preview = await ipc.refreshWeatherCache();
                    showToast(
                      preview
                        ? wt.toasts.weatherUpdated(preview)
                        : wt.toasts.weatherRefreshed,
                    );
                  } catch (err) {
                    showToast(wt.toasts.weatherRefreshFailed(String(err)));
                  } finally {
                    setBusyWeather(false);
                  }
                }}
              >
                {busyWeather
                  ? wt.snippets.weatherRefreshing
                  : wt.snippets.weatherRefreshBtn}
              </button>
            </div>
          </div>
        )}
      </div>

      <details className="wx-details">
        <summary>{wt.snippets.guideSummary}</summary>
        <pre
          style={{
            margin: 0,
            padding: 12,
            borderRadius: 8,
            background: "#f6f7f9",
            fontFamily: "Consolas, monospace",
            fontSize: 12.5,
            lineHeight: 1.55,
            color: "#334155",
            overflowX: "auto",
          }}
        >
          {wt.snippets.guideSample}
        </pre>
      </details>
    </>
  );
}
