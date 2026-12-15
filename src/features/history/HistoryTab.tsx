import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { createPortal } from "react-dom";
import { AppIcon, SHION_POSES } from "../../components/AppIcon";
import { Switch } from "../../components/WorkbenchControls";
import { ipc } from "../../services/ipc";
import { useAppStore } from "../../stores/appStore";
import type {
  AppStyleProfile,
  MemoryItemStatus,
  PersonalStyleProfile,
  ProjectMemory,
} from "../../types";

function sanitizeHistoryBadge(raw: string): string {
  const s = (raw || "").trim();
  if (!s) return "";
  const lower = s.toLowerCase();
  if (lower.includes("401") || lower.includes("403") || lower.includes("unauthorized") || s.includes("认证")) {
    return "云端认证失败";
  }
  if (lower.includes("402") || lower.includes("balance") || lower.includes("quota") || s.includes("余额")) {
    return "云端余额不足";
  }
  if (lower.includes("429") || lower.includes("rate limit")) {
    return "请求限流";
  }
  if (lower.includes("timeout") || lower.includes("timed out") || s.includes("超时")) {
    return s.includes("直出") ? "整理超时 · 已直出" : "整理超时";
  }
  if (
    lower.includes("connection refused") ||
    lower.includes("error sending request") ||
    lower.includes("127.0.0.1") ||
    lower.includes("localhost") ||
    s.includes("未连接") ||
    s.includes("连接失败")
  ) {
    return s.includes("直出") ? "模型未连接 · 已直出" : "模型未连接";
  }
  if (s.startsWith("整理失败:") || s.startsWith("整理失败：")) {
    return "整理失败";
  }
  if (s.startsWith("上屏失败:") || s.startsWith("上屏任务异常:")) {
    return "上屏受阻";
  }
  if (s.startsWith("等待重试:") || s.startsWith("等待重试：")) {
    return "等待重试（服务异常）";
  }
  if (s.length > 26 || lower.includes("http://") || lower.includes("https://") || s.includes("{")) {
    return `${s.slice(0, 18)}…`;
  }
  return s;
}

function sanitizeTemplateBadge(raw: string): string {
  const s = (raw || "").trim();
  if (!s) return "语音整理";
  if (s.startsWith("降级直出")) {
    return "语音整理（直出）";
  }
  return s;
}

export function HistoryTab({ shellEl }: { shellEl: HTMLDivElement | null }) {
  const {
    wt,
    vaultStatus,
    setPinModalMode,
    historyScope,
    setHistoryScope,
    historySubTab,
    setHistorySubTab,
    personalMemory,
    setPersonalMemory,
    editingAppCustom,
    setEditingAppCustom,
    editingProjGlossary,
    setEditingProjGlossary,
    draftStyleNotes,
    setDraftStyleNotes,
    timeline,
    selectedDate,
    setSelectedDate,
    dayDetail,
    setDayDetail,
    workerStatus,
    loadDayDetail,
    refreshPersonalMemory,
    refreshHistoryTimeline,
    showToast,
  } = useAppStore();

  const [termsExpanded, setTermsExpanded] = useState<boolean>(false);
  const [analyzingMemory, setAnalyzingMemory] = useState<boolean>(false);
  const [editingEntryId, setEditingEntryId] = useState<string | null>(null);
  const [editingEntryText, setEditingEntryText] = useState<string>("");
  const [savingEntryEdit, setSavingEntryEdit] = useState<boolean>(false);
  const [lastLearnedNotice, setLastLearnedNotice] = useState<string>("");
  const [newRuleWrong, setNewRuleWrong] = useState<string>("");
  const [newRuleRight, setNewRuleRight] = useState<string>("");
  const [newProjName, setNewProjName] = useState<string>("");
  const [newProjGlossary, setNewProjGlossary] = useState<string>("");
  const [hoveredDate, setHoveredDate] = useState<string | null>(null);
  const [hoveredBubblePos, setHoveredBubblePos] = useState<{
    date: string;
    left: number;
    top: number;
    placement: "top" | "bottom";
    arrowLeft: number;
  } | null>(null);
  const [highlightedEntryId, setHighlightedEntryId] = useState<string | null>(null);
  const [summarizingDate, setSummarizingDate] = useState<string | null>(null);
  const [logSearch, setLogSearch] = useState<string>("");

  const detailRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const highlightTimerRef = useRef<number | null>(null);
  const timelineCardRef = useRef<HTMLDivElement | null>(null);
  const timelineNodeRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const timelineTrackRef = useRef<HTMLDivElement | null>(null);
  const timelineBtnRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const timelineBubbleRef = useRef<HTMLDivElement | null>(null);
  const wheelLockRef = useRef<number>(0);

  useEffect(() => {
    if (!vaultStatus?.unlocked) {
      setHoveredDate(null);
      setEditingEntryId(null);
    }
  }, [vaultStatus?.unlocked]);

  useEffect(() => {
    return () => {
      if (highlightTimerRef.current !== null) {
        window.clearTimeout(highlightTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    const el = timelineCardRef.current;
    if (!el || timeline.length <= 1) return;

    const orderedDates = [...timeline].reverse().map((n) => n.date);
    const onWheel = (e: WheelEvent) => {
      const delta = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      if (delta === 0) return;
      e.preventDefault();
      const now = performance.now();
      if (now - wheelLockRef.current < 115) return;
      wheelLockRef.current = now;

      const curIdx = selectedDate ? orderedDates.indexOf(selectedDate) : orderedDates.length - 1;
      const baseIdx = curIdx >= 0 ? curIdx : orderedDates.length - 1;
      const nextIdx =
        delta > 0
          ? Math.min(orderedDates.length - 1, baseIdx + 1)
          : Math.max(0, baseIdx - 1);
      const nextDate = orderedDates[nextIdx];
      if (!nextDate || nextDate === selectedDate) return;

      setSelectedDate(nextDate);
      void loadDayDetail(nextDate, historyScope);
      window.requestAnimationFrame(() => {
        timelineNodeRefs.current[nextDate]?.scrollIntoView({
          behavior: "smooth",
          inline: "center",
          block: "nearest",
        });
      });
    };

    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [timeline, selectedDate, historyScope, loadDayDetail, setSelectedDate]);

  const orderedTimeline = timeline.length > 0 ? [...timeline].reverse() : [];
  const hoveredTimelineIdx = hoveredDate
    ? orderedTimeline.findIndex((n) => n.date === hoveredDate)
    : -1;
  const hoveredTimelineNode =
    hoveredTimelineIdx >= 0 ? orderedTimeline[hoveredTimelineIdx] : null;
  const hoveredTimelinePreferTop = hoveredTimelineIdx % 2 === 0;

  const updateTimelineBubblePos = useCallback(() => {
    if (!hoveredTimelineNode) {
      setHoveredBubblePos(null);
      return;
    }
    const anchorEl = timelineBtnRefs.current[hoveredTimelineNode.date];
    const bubbleEl = timelineBubbleRef.current;
    if (!anchorEl || !bubbleEl) return;

    const anchorRect = anchorEl.getBoundingClientRect();
    const trackRect = timelineTrackRef.current?.getBoundingClientRect();
    if (
      trackRect &&
      (anchorRect.right < trackRect.left + 4 || anchorRect.left > trackRect.right - 4)
    ) {
      setHoveredDate(null);
      return;
    }

    const bubbleWidth = bubbleEl.offsetWidth || bubbleEl.getBoundingClientRect().width;
    const bubbleHeight = bubbleEl.offsetHeight || bubbleEl.getBoundingClientRect().height;
    if (bubbleWidth <= 0 || bubbleHeight <= 0) return;

    const viewportW = window.innerWidth;
    const viewportH = window.innerHeight;
    const cardRect = timelineCardRef.current?.getBoundingClientRect();

    let minX = cardRect ? Math.max(12, cardRect.left + 4) : 12;
    let maxX = cardRect ? Math.min(viewportW - 12, cardRect.right - 4) : viewportW - 12;
    if (maxX - minX < bubbleWidth) {
      minX = 12;
      maxX = viewportW - 12;
    }

    const anchorCenterX = anchorRect.left + anchorRect.width / 2;
    const rawLeft = anchorCenterX - bubbleWidth / 2;
    const left = Math.max(minX, Math.min(rawLeft, maxX - bubbleWidth));
    const arrowLeft = Math.max(16, Math.min(anchorCenterX - left, bubbleWidth - 16));

    const gap = 10;
    const topBound = 42;
    const bottomBound = viewportH - 12;
    const spaceAbove = anchorRect.top - topBound;
    const spaceBelow = bottomBound - anchorRect.bottom;
    const needed = bubbleHeight + gap;

    const placement: "top" | "bottom" = hoveredTimelinePreferTop
      ? spaceAbove >= needed || spaceAbove >= spaceBelow
        ? "top"
        : "bottom"
      : spaceBelow >= needed || spaceBelow >= spaceAbove
        ? "bottom"
        : "top";

    let top =
      placement === "top"
        ? anchorRect.top - bubbleHeight - gap
        : anchorRect.bottom + gap;
    top = Math.max(topBound, Math.min(top, bottomBound - bubbleHeight));

    setHoveredBubblePos({
      date: hoveredTimelineNode.date,
      left: Math.round(left),
      top: Math.round(top),
      placement,
      arrowLeft: Math.round(arrowLeft),
    });
  }, [hoveredTimelineNode, hoveredTimelinePreferTop]);

  useLayoutEffect(() => {
    if (!hoveredTimelineNode) {
      setHoveredBubblePos(null);
      return;
    }
    updateTimelineBubblePos();
  }, [hoveredTimelineNode, updateTimelineBubblePos]);

  useEffect(() => {
    if (!hoveredTimelineNode) return;
    const onReposition = () => updateTimelineBubblePos();
    window.addEventListener("scroll", onReposition, true);
    window.addEventListener("resize", onReposition);
    return () => {
      window.removeEventListener("scroll", onReposition, true);
      window.removeEventListener("resize", onReposition);
    };
  }, [hoveredTimelineNode, updateTimelineBubblePos]);

  const hoverBubble =
    hoveredTimelineNode && shellEl
      ? createPortal(
          (() => {
            const activePos =
              hoveredBubblePos && hoveredBubblePos.date === hoveredTimelineNode.date
                ? hoveredBubblePos
                : null;
            const placement = activePos?.placement ?? (hoveredTimelinePreferTop ? "top" : "bottom");
            return (
              <div
                key={hoveredTimelineNode.date}
                ref={timelineBubbleRef}
                className={`timeline-hover-bubble ${
                  placement === "top" ? "bubble-top" : "bubble-bottom"
                } ${activePos ? "is-ready" : ""}`}
                style={
                  {
                    left: activePos ? `${activePos.left}px` : "-9999px",
                    top: activePos ? `${activePos.top}px` : "-9999px",
                    "--bubble-arrow-left": activePos ? `${activePos.arrowLeft}px` : "50%",
                  } as CSSProperties
                }
                role="tooltip"
              >
                {hoveredTimelineNode.keywords.length > 0 ? (
                  <div className="timeline-bubble-kw-list">
                    {hoveredTimelineNode.keywords.map((kw, i) => (
                      <span key={i} className="timeline-bubble-kw">
                        {kw}
                      </span>
                    ))}
                  </div>
                ) : (
                  <span className="timeline-bubble-empty">
                    {wt.logs.noKeywordsYet}
                  </span>
                )}
              </div>
            );
          })(),
          shellEl,
        )
      : null;

  return (
    <>
      <h1 className="wx-page-title">{wt.logs.title}</h1>

      {!vaultStatus?.initialized ? (
        <div className="wx-card-pad vault-locked-card">
          <img
            src={SHION_POSES.peekCoverClean}
            alt="Shion"
            style={{ width: 88, height: 88, objectFit: "contain" }}
            draggable={false}
          />
          <h2 className="vault-locked-title">{wt.logs.firstSetupTitle}</h2>
          <p className="vault-locked-desc">{wt.logs.firstSetupDesc}</p>
          <button
            type="button"
            className="wx-btn primary"
            onClick={() => setPinModalMode("setup")}
          >
            {wt.logs.setupBtn}
          </button>
        </div>
      ) : !vaultStatus.unlocked ? (
        <div className="wx-card-pad vault-locked-card">
          <img
            src={SHION_POSES.peekCoverClean}
            alt="Shion"
            style={{ width: 88, height: 88, objectFit: "contain" }}
            draggable={false}
          />
          <h2 className="vault-locked-title">{wt.logs.lockedTitle}</h2>
          <p className="vault-locked-desc">{wt.logs.lockedDesc}</p>
          <button
            type="button"
            className="wx-btn primary"
            onClick={() => setPinModalMode("unlock")}
          >
            {wt.logs.unlockBtn}
          </button>
        </div>
      ) : (
        <>
          <div className="wx-card-pad">
            <div className="scope-tabs-bar" style={{ marginBottom: 10 }}>
              <div className="scope-tabs-group" role="tablist">
                <button
                  type="button"
                  className={`scope-tab-btn ${historyScope === "local" ? "active" : ""}`}
                  onClick={() => {
                    if (historyScope !== "local") {
                      setHistoryScope("local");
                      setHoveredDate(null);
                      setEditingEntryId(null);
                      setTermsExpanded(false);
                      setLastLearnedNotice("");
                      void refreshHistoryTimeline(null, "local");
                    }
                  }}
                >
                  <AppIcon name="lock" size={14} />
                  <span>{wt.scopeTabs.localLogs}</span>
                </button>
                <button
                  type="button"
                  className={`scope-tab-btn ${historyScope === "cloud" ? "active" : ""}`}
                  onClick={() => {
                    if (historyScope !== "cloud") {
                      setHistoryScope("cloud");
                      setHoveredDate(null);
                      setEditingEntryId(null);
                      setTermsExpanded(false);
                      setLastLearnedNotice("");
                      void refreshHistoryTimeline(null, "cloud");
                    }
                  }}
                >
                  <AppIcon name="spark" size={14} />
                  <span>{wt.scopeTabs.cloudLogs}</span>
                </button>
              </div>
              <div className="history-subtabs-row" role="tablist">
                <button
                  type="button"
                  className={`history-subtab-btn ${historySubTab === "timeline" ? "active" : ""}`}
                  onClick={() => setHistorySubTab("timeline")}
                >
                  <span>{wt.logs.subTabTimeline}</span>
                </button>
                <button
                  type="button"
                  className={`history-subtab-btn ${historySubTab === "memory" ? "active" : ""}`}
                  onClick={() => {
                    setHistorySubTab("memory");
                    void refreshPersonalMemory(historyScope);
                  }}
                >
                  <span>{wt.logs.subTabMemory}</span>
                  {(() => {
                    const pendingCount =
                      personalMemory?.correction_rules.filter((r) => r.status === "pending").length ?? 0;
                    return pendingCount > 0 ? (
                      <span className="history-subtab-badge">{pendingCount}</span>
                    ) : null;
                  })()}
                </button>
              </div>
              {historyScope === "cloud" && wt.scopeTabs.cloudIsolationBadge && (
                <span className="scope-isolation-badge cloud">
                  <AppIcon name="shield" size={13} />
                  <span>{wt.scopeTabs.cloudIsolationBadge}</span>
                </span>
              )}
            </div>

            <div className="history-toolbar">
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <span
                  className={`worker-pill ${
                    workerStatus?.state === "running"
                      ? "running"
                      : workerStatus?.state === "paused_busy"
                        ? "paused"
                        : ""
                  }`}
                >
                  {sanitizeHistoryBadge(workerStatus?.message || wt.logs.defaultPathHint)}
                </span>
              </div>
              <div className="wx-row-actions">
                <button
                  type="button"
                  className="wx-btn"
                  onClick={() => void refreshHistoryTimeline(selectedDate, historyScope)}
                >
                  {wt.logs.refreshBtn}
                </button>
              </div>
            </div>
          </div>

          {historySubTab === "timeline" ? (
            <>
              <div className="wx-card-pad timeline-card" ref={timelineCardRef}>
                <div className="wx-row-title">{wt.logs.timelineTitle}</div>

                {timeline.length === 0 ? (
                  <div className="wx-row-desc" style={{ padding: "8px 0" }}>
                    {historyScope === "cloud"
                      ? wt.scopeTabs.emptyCloudLogs
                      : wt.logs.emptyValue}
                  </div>
                ) : (
                  <div className="timeline-track-outer" ref={timelineTrackRef}>
                    <div className="timeline-track-wrap">
                      <div className="timeline-axis-rail" aria-hidden="true">
                        <span className="timeline-axis-origin" />
                        <span className="timeline-axis-beam" />
                        <svg
                          className="timeline-axis-arrow"
                          width="18"
                          height="14"
                          viewBox="0 0 18 14"
                          fill="none"
                        >
                          <path
                            d="M1 7H15.5M15.5 7L10.5 2M15.5 7L10.5 12"
                            stroke="url(#timelineArrowGrad)"
                            strokeWidth="2.2"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                          />
                          <defs>
                            <linearGradient id="timelineArrowGrad" x1="1" y1="7" x2="16" y2="7" gradientUnits="userSpaceOnUse">
                              <stop offset="0%" stopColor="#60a5fa" />
                              <stop offset="100%" stopColor="#2563eb" />
                            </linearGradient>
                          </defs>
                        </svg>
                      </div>
                      {orderedTimeline.map((node, idx) => {
                        const active = node.date === selectedDate;
                        const isTop = idx % 2 === 0;
                        return (
                          <div
                            key={node.date}
                            ref={(el) => {
                              timelineNodeRefs.current[node.date] = el;
                            }}
                            className={`timeline-node-slot ${isTop ? "is-top" : "is-bottom"} ${active ? "is-active" : ""}`}
                          >
                            <div className="timeline-tick-stem" aria-hidden="true" />
                            <button
                              ref={(el) => {
                                timelineBtnRefs.current[node.date] = el;
                              }}
                              type="button"
                              className={`timeline-node-btn ${active ? "active" : ""}`}
                              onMouseEnter={() => setHoveredDate(node.date)}
                              onMouseLeave={() =>
                                setHoveredDate((cur) => (cur === node.date ? null : cur))
                              }
                              onFocus={() => setHoveredDate(node.date)}
                              onBlur={() =>
                                setHoveredDate((cur) => (cur === node.date ? null : cur))
                              }
                              onClick={() => {
                                setSelectedDate(node.date);
                                void loadDayDetail(node.date, historyScope);
                              }}
                            >
                              <div className="timeline-node-top">
                                <span className="timeline-node-date">{node.date.slice(5)}</span>
                                <span
                                  className={`wx-status-dot ${node.summarized ? "ok" : "warn"}`}
                                  title={node.summarized ? wt.logs.summarizedBadge : wt.logs.pendingBadge}
                                />
                              </div>
                              <span className="timeline-node-meta">
                                {wt.logs.entriesUnit(node.entry_count)}
                                {node.project_count > 0
                                  ? ` · ${wt.logs.projectsUnit(node.project_count)}`
                                  : ""}
                              </span>
                            </button>
                          </div>
                        );
                      })}
                    </div>
                  </div>
                )}
              </div>

              {selectedDate && dayDetail && (
                <div className="wx-card-pad" style={{ gap: 14 }}>
                  <div className="day-summary-header">
                    <div>
                      <div className="wx-row-title">{selectedDate}</div>
                      <div className="wx-row-desc" style={{ marginTop: 2 }}>
                        {wt.logs.entriesUnit(dayDetail.entries.length)}
                      </div>
                    </div>
                    <div className="wx-row-actions">
                      <button
                        type="button"
                        className="wx-btn primary"
                        disabled={summarizingDate === selectedDate || dayDetail.entries.length === 0}
                        onClick={() => {
                          const target = selectedDate;
                          setSummarizingDate(target);
                          void ipc
                            .summarizeHistoryDayNow(target, historyScope)
                            .then(async () => {
                              await refreshHistoryTimeline(target, historyScope);
                              showToast(wt.logs.summaryDoneToast(target));
                            })
                            .catch((e) => showToast(String(e)))
                            .finally(() => setSummarizingDate(null));
                        }}
                      >
                        {summarizingDate === selectedDate
                          ? wt.logs.summarizingBtn
                          : wt.logs.summarizeDayBtn}
                      </button>
                      <button
                        type="button"
                        className="wx-btn"
                        disabled={dayDetail.entries.length === 0}
                        onClick={() => {
                          const target = selectedDate;
                          void ipc
                            .exportDayLogMarkdown(target, historyScope)
                            .then((md) => navigator.clipboard.writeText(md))
                            .then(() => showToast(wt.toasts.copiedLog))
                            .catch((e) => showToast(String(e)));
                        }}
                      >
                        {wt.logs.copyAllBtn}
                      </button>
                    </div>
                  </div>

                  {(() => {
                    const dayExternalRules = (personalMemory?.correction_rules ?? []).filter(
                      (r) =>
                        r.source === "external_edit" &&
                        r.status !== "dismissed" &&
                        (r.captured_date === selectedDate ||
                          (!r.captured_date && r.updated_at.startsWith(selectedDate))),
                    );
                    if (dayExternalRules.length === 0) return null;
                    const hasAutoTomorrow = dayExternalRules.some(
                      (r) => r.status === "pending" && r.auto_approve_eligible,
                    );
                    return (
                      <div className="day-capture-strip">
                        <div className="day-capture-head">
                          <span>
                            {wt.logs.externalCaptureTitle} ({dayExternalRules.length})
                          </span>
                          {hasAutoTomorrow && (
                            <span className="day-capture-hint">
                              {wt.logs.externalAutoTomorrowHint}
                            </span>
                          )}
                        </div>
                        <div className="capture-chip-row">
                          {dayExternalRules.map((rule) => {
                            const isAdopted = rule.status === "active";
                            const tag = isAdopted
                              ? rule.auto_approved
                                ? wt.logs.captureAutoAdoptedTag
                                : wt.logs.statusActive
                              : rule.auto_approve_eligible
                                ? wt.logs.captureAutoTag
                                : wt.logs.captureManualTag;
                            return (
                              <span
                                key={rule.id}
                                className={`capture-chip ${isAdopted ? "adopted" : ""}`}
                                title={rule.app_context_hint ?? undefined}
                              >
                                <span className="capture-chip-pair">
                                  {rule.wrong} → <strong>{rule.right}</strong>
                                </span>
                                <span className="capture-chip-tag">{tag}</span>
                                {rule.status === "pending" && (
                                  <button
                                    type="button"
                                    className="capture-chip-btn accept"
                                    title={wt.logs.captureAdoptTitle}
                                    onClick={async () => {
                                      const u = await ipc
                                        .updateMemoryRuleStatus(
                                          historyScope,
                                          rule.id,
                                          "active" as MemoryItemStatus,
                                          false,
                                        )
                                        .catch(() => null);
                                      if (u) setPersonalMemory(u);
                                    }}
                                  >
                                    ✓
                                  </button>
                                )}
                                <button
                                  type="button"
                                  className="capture-chip-btn dismiss"
                                  title={wt.logs.captureDismissTitle}
                                  onClick={async () => {
                                    const u = await ipc
                                      .updateMemoryRuleStatus(
                                        historyScope,
                                        rule.id,
                                        "dismissed" as MemoryItemStatus,
                                        false,
                                      )
                                      .catch(() => null);
                                    if (u) setPersonalMemory(u);
                                  }}
                                >
                                  ×
                                </button>
                              </span>
                            );
                          })}
                        </div>
                      </div>
                    );
                  })()}

                  {dayDetail.summary ? (
                    <>
                      {dayDetail.summary.keywords.length > 0 && (
                        <div className="kw-chip-row">
                          {dayDetail.summary.keywords.map((kw, i) => (
                            <span key={i} className="kw-chip">
                              {kw}
                            </span>
                          ))}
                        </div>
                      )}

                      <div className="day-overview-box">
                        <div className="wx-row-desc" style={{ marginTop: 0, marginBottom: 4, fontWeight: 600 }}>
                          {wt.logs.overviewTitle}
                        </div>
                        <div>{dayDetail.summary.overview}</div>
                      </div>

                      <div>
                        <div className="wx-row-title" style={{ marginBottom: 8 }}>
                          {wt.logs.projectsTitle}
                        </div>
                        {dayDetail.summary.projects.length === 0 ? (
                          <div className="wx-row-desc">{wt.logs.noProjectsToday}</div>
                        ) : (
                          <div className="project-items-grid">
                            {dayDetail.summary.projects.map((proj, pIdx) => (
                              <div key={pIdx} className="project-item-card">
                                <div className="project-item-head">
                                  <span className="project-item-name">{proj.name}</span>
                                  {proj.summary && (
                                    <span className="project-item-summary">{proj.summary}</span>
                                  )}
                                </div>
                                <ul className="project-action-list">
                                  {proj.actions.map((act, aIdx) => (
                                    <li key={aIdx} className="project-action-li">
                                      <span>• {act.detail}</span>
                                      <span className="ts-chip-group">
                                        {act.timestamps.map((ts) => (
                                          <button
                                            key={ts}
                                            type="button"
                                            className="ts-chip"
                                            onClick={() => {
                                              const match = dayDetail.entries.find(
                                                (e) => e.time === ts,
                                              );
                                              if (!match) return;
                                              setHighlightedEntryId(match.id);
                                              detailRefs.current[match.id]?.scrollIntoView({
                                                behavior: "smooth",
                                                block: "center",
                                              });
                                              if (highlightTimerRef.current !== null) {
                                                window.clearTimeout(highlightTimerRef.current);
                                              }
                                              highlightTimerRef.current = window.setTimeout(() => {
                                                setHighlightedEntryId(null);
                                              }, 2400);
                                            }}
                                          >
                                            {ts}
                                          </button>
                                        ))}
                                      </span>
                                    </li>
                                  ))}
                                </ul>
                              </div>
                            ))}
                          </div>
                        )}
                      </div>

                      {dayDetail.summary.misc_items.length > 0 && (
                        <details className="wx-advanced">
                          <summary>{wt.logs.miscTitle} ({dayDetail.summary.misc_items.length})</summary>
                          <div className="wx-advanced-body">
                            <ul className="project-action-list">
                              {dayDetail.summary.misc_items.map((m, mIdx) => (
                                <li key={mIdx} className="project-action-li">
                                  <span>• {m.detail}</span>
                                  <span className="ts-chip-group">
                                    {m.timestamps.map((ts) => (
                                      <button
                                        key={ts}
                                        type="button"
                                        className="ts-chip"
                                        onClick={() => {
                                          const match = dayDetail.entries.find(
                                            (e) => e.time === ts,
                                          );
                                          if (!match) return;
                                          setHighlightedEntryId(match.id);
                                          detailRefs.current[match.id]?.scrollIntoView({
                                            behavior: "smooth",
                                            block: "center",
                                          });
                                          if (highlightTimerRef.current !== null) {
                                            window.clearTimeout(highlightTimerRef.current);
                                          }
                                          highlightTimerRef.current = window.setTimeout(() => {
                                            setHighlightedEntryId(null);
                                          }, 2400);
                                        }}
                                      >
                                        {ts}
                                      </button>
                                    ))}
                                  </span>
                                </li>
                              ))}
                            </ul>
                          </div>
                        </details>
                      )}
                    </>
                  ) : (
                    <div className="wx-row-desc">{wt.logs.noSummaryYet}</div>
                  )}

                  <div style={{ borderTop: "1px solid var(--border)", paddingTop: 12 }}>
                    <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 10, flexWrap: "wrap", marginBottom: 10 }}>
                      <div className="wx-row-title">{wt.logs.detailsTitle}</div>
                      <label className="wx-logs-search-row">
                        <AppIcon name="search" size={14} />
                        <input
                          type="search"
                          placeholder={wt.logs.searchPlaceholder}
                          value={logSearch}
                          onChange={(e) => setLogSearch(e.target.value)}
                        />
                      </label>
                    </div>
                    {lastLearnedNotice && (
                      <div className="edit-learn-banner" style={{ marginBottom: 10 }}>
                        <span>{lastLearnedNotice}</span>
                        <button
                          type="button"
                          className="wx-btn"
                          style={{ padding: "3px 8px", fontSize: 11.5 }}
                          onClick={() => setHistorySubTab("memory")}
                        >
                          {wt.logs.subTabMemory}
                        </button>
                      </div>
                    )}
                    <div className="detail-entries-list">
                      {dayDetail.entries
                        .filter((entry) => {
                          if (!entry.polished_text?.trim() && !entry.raw_text?.trim()) {
                            return false;
                          }
                          const q = logSearch.trim().toLowerCase();
                          if (!q) return true;
                          return (
                            entry.polished_text.toLowerCase().includes(q) ||
                            entry.raw_text.toLowerCase().includes(q) ||
                            (entry.app_context || "").toLowerCase().includes(q) ||
                            entry.time.includes(q)
                          );
                        })
                        .map((entry) => {
                          const isEditingThis = editingEntryId === entry.id;
                          return (
                            <div
                              key={entry.id}
                              ref={(el) => {
                                detailRefs.current[entry.id] = el;
                              }}
                              className={`detail-entry-card ${
                                highlightedEntryId === entry.id ? "highlighted" : ""
                              }`}
                            >
                              <div className="detail-entry-meta">
                                <span>
                                  <span className="detail-entry-time">{entry.time}</span> ·{" "}
                                  {entry.mode_label} ({sanitizeTemplateBadge(entry.template_label)} · {entry.model}
                                  {entry.duration_ms !== null ? ` · ${entry.duration_ms} ms` : ""})
                                  {entry.app_context && (
                                    <span className="detail-app-badge">{entry.app_context}</span>
                                  )}
                                  {entry.edited && (
                                    <span className="detail-edited-badge">{wt.logs.editedBadge}</span>
                                  )}
                                </span>
                                <span style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
                                  <span>{sanitizeHistoryBadge(entry.delivery_status)}</span>
                                  {!isEditingThis && (
                                    <button
                                      type="button"
                                      className="wx-btn"
                                      style={{ padding: "2px 9px", fontSize: 11.5 }}
                                      onClick={() => {
                                        setEditingEntryId(entry.id);
                                        setEditingEntryText(entry.polished_text || entry.raw_text);
                                      }}
                                    >
                                      {wt.logs.editBtn}
                                    </button>
                                  )}
                                </span>
                              </div>
                              {isEditingThis ? (
                                <div className="detail-entry-edit-box">
                                  <textarea
                                    className="detail-entry-textarea"
                                    value={editingEntryText}
                                    placeholder={wt.logs.editPlaceholder}
                                    onChange={(e) => setEditingEntryText(e.target.value)}
                                  />
                                  <div className="wx-row-actions">
                                    <button
                                      type="button"
                                      className="wx-btn primary"
                                      disabled={savingEntryEdit || !editingEntryText.trim()}
                                      onClick={async () => {
                                        if (!selectedDate) return;
                                        setSavingEntryEdit(true);
                                        try {
                                          const res = await ipc.editHistoryEntryAndLearn(
                                            selectedDate,
                                            entry.id,
                                            editingEntryText,
                                            historyScope,
                                          );
                                          setDayDetail((prev) =>
                                            prev
                                              ? {
                                                  ...prev,
                                                  entries: prev.entries.map((it) =>
                                                    it.id === res.entry.id ? res.entry : it,
                                                  ),
                                                }
                                              : prev,
                                          );
                                          setPersonalMemory(res.memory);
                                          setEditingEntryId(null);
                                          const learnedBits: string[] = [];
                                          for (const r of res.learned.learned_rules) {
                                            learnedBits.push(`${r.wrong} → ${r.right}`);
                                          }
                                          for (const t of res.learned.learned_terms) {
                                            learnedBits.push(`+${t.term}`);
                                          }
                                          for (const sn of res.learned.style_notes) {
                                            learnedBits.push(sn);
                                          }
                                          const msg =
                                            learnedBits.length > 0
                                              ? `${wt.logs.editLearnedToast}：${learnedBits.join("；")}`
                                              : wt.logs.editLearnedToast;
                                          setLastLearnedNotice(msg);
                                          showToast(msg);
                                        } catch (err) {
                                          showToast(String(err));
                                        } finally {
                                          setSavingEntryEdit(false);
                                        }
                                      }}
                                    >
                                      {wt.logs.saveEditBtn}
                                    </button>
                                    <button
                                      type="button"
                                      className="wx-btn"
                                      disabled={savingEntryEdit}
                                      onClick={() => setEditingEntryId(null)}
                                    >
                                      {wt.logs.cancelEditBtn}
                                    </button>
                                  </div>
                                </div>
                              ) : (
                                <div className="detail-entry-polished">
                                  {entry.polished_text || entry.raw_text}
                                </div>
                              )}
                              {entry.raw_text && entry.polished_text && entry.raw_text !== entry.polished_text && (
                                <div className="detail-entry-raw">
                                  {wt.logs.rawLabel}: {entry.raw_text}
                                </div>
                              )}
                            </div>
                          );
                        })}
                    </div>
                  </div>
                </div>
              )}
            </>
          ) : (
            <>
              {/* Personal Learning & Memory Center */}
              <div className="wx-card-pad" style={{ gap: 10 }}>
                <div className="memory-card-head">
                  <div className="memory-card-head-title">
                    <span className="wx-row-title">{wt.logs.subTabMemory}</span>
                    {personalMemory && (
                      <span className="wx-row-desc" style={{ marginTop: 0 }}>
                        {wt.logs.memoryStats(
                          personalMemory.style_profile.total_edits_learned,
                          personalMemory.style_profile.total_entries_analyzed,
                        )}
                      </span>
                    )}
                  </div>
                  <div className="wx-row-actions" style={{ alignItems: "center" }}>
                    {personalMemory && (
                      <label style={{ display: "inline-flex", alignItems: "center", gap: 6, marginRight: 4 }}>
                        <span className="wx-row-desc" style={{ marginTop: 0 }}>
                          {wt.logs.autoLearnTitle}
                        </span>
                        <Switch
                          checked={personalMemory.style_profile.auto_learn_enabled}
                          ariaLabel={wt.logs.autoLearnTitle}
                          onToggle={async () => {
                            const nextStyle: PersonalStyleProfile = {
                              ...personalMemory.style_profile,
                              auto_learn_enabled: !personalMemory.style_profile.auto_learn_enabled,
                            };
                            const updated = await ipc
                              .updatePersonalStyleProfile(historyScope, nextStyle)
                              .catch(() => null);
                            if (updated) setPersonalMemory(updated);
                          }}
                        />
                      </label>
                    )}
                    <button
                      type="button"
                      className="wx-btn primary"
                      disabled={analyzingMemory}
                      onClick={async () => {
                        setAnalyzingMemory(true);
                        try {
                          const mem = await ipc.analyzeHistoryForMemory(historyScope);
                          setPersonalMemory(mem);
                          await refreshPersonalMemory(historyScope);
                          showToast(wt.logs.editLearnedToast);
                        } catch (err) {
                          showToast(String(err));
                        } finally {
                          setAnalyzingMemory(false);
                        }
                      }}
                    >
                      {analyzingMemory ? wt.logs.analyzingBtn : wt.logs.analyzeNowBtn}
                    </button>
                    <button
                      type="button"
                      className="wx-btn"
                      onClick={async () => {
                        if (!window.confirm(wt.logs.clearMemoryConfirm)) return;
                        const mem = await ipc.clearPersonalMemory(historyScope).catch(() => null);
                        if (mem) setPersonalMemory(mem);
                      }}
                    >
                      {wt.logs.clearMemoryBtn}
                    </button>
                  </div>
                </div>
              </div>

              {personalMemory && (
                <>
                  {/* 1. Learned Correction Rules */}
                  <div className="wx-card-pad" style={{ gap: 10 }}>
                    <div className="memory-card-head-title">
                      <span className="wx-row-title">{wt.logs.corrCardTitle}</span>
                      <span className="wx-row-desc" style={{ marginTop: 0 }}>{wt.logs.corrCardDesc}</span>
                    </div>
                    <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                      <input
                        className="wx-input"
                        style={{ flex: "1 1 150px" }}
                        placeholder={wt.logs.corrWrongPlaceholder}
                        value={newRuleWrong}
                        onChange={(e) => setNewRuleWrong(e.target.value)}
                      />
                      <input
                        className="wx-input"
                        style={{ flex: "1 1 150px" }}
                        placeholder={wt.logs.corrRightPlaceholder}
                        value={newRuleRight}
                        onChange={(e) => setNewRuleRight(e.target.value)}
                      />
                      <button
                        type="button"
                        className="wx-btn primary"
                        disabled={!newRuleWrong.trim() || !newRuleRight.trim()}
                        onClick={async () => {
                          const updated = await ipc
                            .upsertMemoryCorrectionRule(historyScope, newRuleWrong, newRuleRight, null)
                            .catch((e) => {
                              showToast(String(e));
                              return null;
                            });
                          if (updated) {
                            setPersonalMemory(updated);
                            setNewRuleWrong("");
                            setNewRuleRight("");
                          }
                        }}
                      >
                        {wt.logs.addRuleBtn}
                      </button>
                    </div>
                    {personalMemory.correction_rules.filter((r) => r.status !== "dismissed").length === 0 ? (
                      <div className="wx-row-desc">{wt.logs.emptyRules}</div>
                    ) : (
                      <div className="memory-list-stack">
                        {personalMemory.correction_rules
                          .filter((r) => r.status !== "dismissed")
                          .map((rule) => (
                            <div
                              key={rule.id}
                              className={`memory-item-row ${rule.status === "pending" ? "pending" : ""}`}
                            >
                              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                                <span className={`memory-status-pill ${rule.status}`}>
                                  {rule.status === "active"
                                    ? rule.auto_approved
                                      ? wt.logs.captureAutoAdoptedTag
                                      : wt.logs.statusActive
                                    : rule.auto_approve_eligible
                                      ? wt.logs.captureAutoTag
                                      : wt.logs.statusPending}
                                </span>
                                <strong>{rule.wrong}</strong>
                                <span style={{ color: "var(--muted)" }}>→</span>
                                <strong style={{ color: "var(--accent)" }}>{rule.right}</strong>
                                <span className="wx-row-desc" style={{ marginTop: 0 }}>
                                  ×{rule.occurrences}{rule.app_context_hint ? ` · ${rule.app_context_hint}` : ""}
                                </span>
                              </div>
                              <div className="wx-row-actions">
                                {rule.status === "pending" ? (
                                  <button
                                    type="button"
                                    className="wx-btn primary"
                                    style={{ padding: "3px 10px", fontSize: 12 }}
                                    onClick={async () => {
                                      const u = await ipc
                                        .updateMemoryRuleStatus(
                                          historyScope,
                                          rule.id,
                                          "active" as MemoryItemStatus,
                                          false,
                                        )
                                        .catch(() => null);
                                      if (u) setPersonalMemory(u);
                                    }}
                                  >
                                    {wt.logs.adoptBtn}
                                  </button>
                                ) : (
                                  <button
                                    type="button"
                                    className="wx-btn"
                                    style={{ padding: "3px 10px", fontSize: 12 }}
                                    onClick={async () => {
                                      const u = await ipc
                                        .updateMemoryRuleStatus(
                                          historyScope,
                                          rule.id,
                                          "pending" as MemoryItemStatus,
                                          false,
                                        )
                                        .catch(() => null);
                                      if (u) setPersonalMemory(u);
                                    }}
                                  >
                                    {wt.logs.pauseBtn}
                                  </button>
                                )}
                                <button
                                  type="button"
                                  className="wx-btn"
                                  style={{ padding: "3px 10px", fontSize: 12 }}
                                  onClick={async () => {
                                    const u = await ipc
                                      .updateMemoryRuleStatus(
                                        historyScope,
                                        rule.id,
                                        "dismissed" as MemoryItemStatus,
                                        rule.source !== "external_edit",
                                      )
                                      .catch(() => null);
                                    if (u) setPersonalMemory(u);
                                  }}
                                >
                                  {wt.logs.deleteBtn}
                                </button>
                              </div>
                            </div>
                          ))}
                      </div>
                    )}
                  </div>

                  {/* 2. Autonomous High-Frequency Terms (Collapsible Tag Cloud) */}
                  {(() => {
                    const visibleTerms = personalMemory.discovered_terms.filter(
                      (t) => t.status !== "dismissed",
                    );
                    return (
                      <div className="wx-card-pad" style={{ gap: 10 }}>
                        <div className="memory-card-head">
                          <div className="memory-card-head-title">
                            <span className="wx-row-title">{wt.logs.termsCardTitle}</span>
                            <span className="wx-row-desc" style={{ marginTop: 0 }}>
                              {wt.logs.termsCardDesc}
                            </span>
                          </div>
                          <div className="wx-row-actions" style={{ alignItems: "center" }}>
                            <span className="memory-status-pill active">
                              {wt.logs.termsCountBadge(visibleTerms.length)}
                            </span>
                            {visibleTerms.length > 0 && (
                              <button
                                type="button"
                                className="wx-btn"
                                style={{ padding: "3px 10px", fontSize: 12 }}
                                onClick={() => setTermsExpanded((v) => !v)}
                              >
                                {termsExpanded ? wt.logs.collapseBtn : wt.logs.expandBtn}
                              </button>
                            )}
                          </div>
                        </div>
                        {termsExpanded && (
                          visibleTerms.length === 0 ? (
                            <div className="wx-row-desc">{wt.logs.emptyTerms}</div>
                          ) : (
                            <div className="memory-chip-cloud">
                              {visibleTerms.slice(0, 60).map((term) => (
                                <span
                                  key={term.id}
                                  className="memory-term-chip"
                                  title={`${term.category} · ${term.days_seen.length}d`}
                                >
                                  <strong>{term.term}</strong>
                                  <span className="memory-term-freq">×{term.frequency}</span>
                                  <button
                                    type="button"
                                    className="memory-term-del"
                                    aria-label={wt.logs.deleteBtn}
                                    onClick={async () => {
                                      const u = await ipc
                                        .updateDiscoveredTermStatus(
                                          historyScope,
                                          term.id,
                                          "dismissed" as MemoryItemStatus,
                                          false,
                                        )
                                        .catch(() => null);
                                      if (u) setPersonalMemory(u);
                                    }}
                                  >
                                    ×
                                  </button>
                                </span>
                              ))}
                            </div>
                          )
                        )}
                      </div>
                    );
                  })()}

                  {/* 3. Per-App Expression Profiles */}
                  <div className="wx-card-pad" style={{ gap: 10 }}>
                    <div className="memory-card-head-title">
                      <span className="wx-row-title">{wt.logs.appCardTitle}</span>
                      <span className="wx-row-desc" style={{ marginTop: 0 }}>{wt.logs.appCardDesc}</span>
                    </div>
                    {personalMemory.app_profiles.length === 0 ? (
                      <div className="wx-row-desc">{wt.logs.emptyApps}</div>
                    ) : (
                      <div className="memory-two-col">
                        {personalMemory.app_profiles.map((prof) => (
                          <div key={prof.app_key} className="memory-sub-card">
                            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                              <div>
                                <strong>{prof.display_name}</strong>
                                <div className="wx-row-desc" style={{ marginTop: 2 }}>
                                  {wt.logs.appSamplesUnit(prof.sample_count)} · {prof.tone_hint} · {prof.punctuation_pref}
                                </div>
                              </div>
                              <Switch
                                checked={prof.enabled}
                                ariaLabel={prof.display_name}
                                onToggle={async () => {
                                  const nextProf: AppStyleProfile = { ...prof, enabled: !prof.enabled };
                                  const u = await ipc
                                    .upsertAppStyleProfile(historyScope, nextProf)
                                    .catch(() => null);
                                  if (u) setPersonalMemory(u);
                                }}
                              />
                            </div>
                            <div style={{ display: "flex", gap: 6 }}>
                              <input
                                className="wx-input"
                                placeholder={wt.logs.appCustomPlaceholder}
                                value={editingAppCustom[prof.app_key] ?? prof.custom_instruction}
                                onChange={(e) =>
                                  setEditingAppCustom((prev) => ({
                                    ...prev,
                                    [prof.app_key]: e.target.value,
                                  }))
                                }
                              />
                              <button
                                type="button"
                                className="wx-btn"
                                onClick={async () => {
                                  const nextProf: AppStyleProfile = {
                                    ...prof,
                                    custom_instruction: editingAppCustom[prof.app_key] ?? prof.custom_instruction,
                                  };
                                  const u = await ipc
                                    .upsertAppStyleProfile(historyScope, nextProf)
                                    .catch(() => null);
                                  if (u) {
                                    setPersonalMemory(u);
                                    showToast(wt.logs.editLearnedToast);
                                  }
                                }}
                              >
                                {wt.logs.saveBtn}
                              </button>
                            </div>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>

                  {/* 4. Per-Project Glossaries & Active Focus */}
                  <div className="wx-card-pad" style={{ gap: 10 }}>
                    <div className="memory-card-head-title">
                      <span className="wx-row-title">{wt.logs.projCardTitle}</span>
                      <span className="wx-row-desc" style={{ marginTop: 0 }}>{wt.logs.projCardDesc}</span>
                    </div>
                    <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                      <input
                        className="wx-input"
                        style={{ flex: "1 1 150px" }}
                        placeholder={wt.logs.projNamePlaceholder}
                        value={newProjName}
                        onChange={(e) => setNewProjName(e.target.value)}
                      />
                      <input
                        className="wx-input"
                        style={{ flex: "2 1 210px" }}
                        placeholder={wt.logs.projGlossaryPlaceholder}
                        value={newProjGlossary}
                        onChange={(e) => setNewProjGlossary(e.target.value)}
                      />
                      <button
                        type="button"
                        className="wx-btn primary"
                        disabled={!newProjName.trim()}
                        onClick={async () => {
                          const terms = newProjGlossary
                            .split(/[,，、;；]/)
                            .map((s) => s.trim())
                            .filter(Boolean);
                          const proj: ProjectMemory = {
                            id: "",
                            name: newProjName.trim(),
                            aliases: [],
                            glossary: terms,
                            recent_context: "",
                            active_dates: [],
                            enabled: true,
                            updated_at: "",
                          };
                          const u = await ipc
                            .upsertProjectMemory(historyScope, proj)
                            .catch((e) => {
                              showToast(String(e));
                              return null;
                            });
                          if (u) {
                            setPersonalMemory(u);
                            setNewProjName("");
                            setNewProjGlossary("");
                          }
                        }}
                      >
                        {wt.logs.addProjBtn}
                      </button>
                    </div>
                    {personalMemory.project_memories.length === 0 ? (
                      <div className="wx-row-desc">{wt.logs.emptyProjects}</div>
                    ) : (
                      <div className="memory-two-col">
                        {personalMemory.project_memories.map((proj) => {
                          const isFocused = personalMemory.active_focus_project === proj.name;
                          return (
                            <div key={proj.id} className="memory-sub-card">
                              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                                <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                                  <strong>{proj.name}</strong>
                                  {isFocused && (
                                    <span className="memory-status-pill active">{wt.logs.projFocusActive}</span>
                                  )}
                                </div>
                                <div className="wx-row-actions">
                                  <button
                                    type="button"
                                    className={`wx-btn ${isFocused ? "primary" : ""}`}
                                    style={{ padding: "2px 8px", fontSize: 11.5 }}
                                    onClick={async () => {
                                      const u = await ipc
                                        .setActiveFocusProject(historyScope, isFocused ? null : proj.name)
                                        .catch(() => null);
                                      if (u) setPersonalMemory(u);
                                    }}
                                  >
                                    {isFocused ? wt.logs.projClearFocusBtn : wt.logs.projFocusBtn}
                                  </button>
                                  <button
                                    type="button"
                                    className="wx-btn"
                                    style={{ padding: "2px 8px", fontSize: 11.5 }}
                                    onClick={async () => {
                                      const u = await ipc
                                        .deleteProjectMemory(historyScope, proj.id)
                                        .catch(() => null);
                                      if (u) setPersonalMemory(u);
                                    }}
                                  >
                                    {wt.logs.deleteBtn}
                                  </button>
                                </div>
                              </div>
                              {proj.recent_context && (
                                <div className="wx-row-desc" style={{ marginTop: 0 }}>
                                  {proj.recent_context}
                                </div>
                              )}
                              <div style={{ display: "flex", gap: 6 }}>
                                <input
                                  className="wx-input"
                                  placeholder={wt.logs.projGlossaryPlaceholder}
                                  value={editingProjGlossary[proj.id] ?? proj.glossary.join(", ")}
                                  onChange={(e) =>
                                    setEditingProjGlossary((prev) => ({
                                      ...prev,
                                      [proj.id]: e.target.value,
                                    }))
                                  }
                                />
                                <button
                                  type="button"
                                  className="wx-btn"
                                  onClick={async () => {
                                    const terms = (editingProjGlossary[proj.id] ?? "")
                                      .split(/[,，、;；]/)
                                      .map((s) => s.trim())
                                      .filter(Boolean);
                                    const u = await ipc
                                      .upsertProjectMemory(historyScope, { ...proj, glossary: terms })
                                      .catch(() => null);
                                    if (u) {
                                      setPersonalMemory(u);
                                      showToast(wt.logs.editLearnedToast);
                                    }
                                  }}
                                >
                                  {wt.logs.saveBtn}
                                </button>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>

                  {/* 5. Personal Formatting & Tone Habit Card */}
                  <div className="wx-card-pad" style={{ gap: 10 }}>
                    <div className="wx-row-title">{wt.logs.styleCardTitle}</div>
                    <div className="memory-check-grid">
                      {(
                        [
                          ["avoid_trailing_period_in_chat", wt.logs.styleNoPeriodChat],
                          ["prefer_bullet_lists_for_long", wt.logs.styleBulletLong],
                          ["prefer_arabic_numbers", wt.logs.styleArabicNum],
                          ["prefer_cjk_latin_spacing", wt.logs.styleCjkSpace],
                        ] as const
                      ).map(([field, label]) => (
                        <label key={field} className="memory-check-item">
                          <input
                            type="checkbox"
                            checked={personalMemory.style_profile[field]}
                            onChange={async (e) => {
                              const nextStyle: PersonalStyleProfile = {
                                ...personalMemory.style_profile,
                                [field]: e.target.checked,
                              };
                              const u = await ipc
                                .updatePersonalStyleProfile(historyScope, nextStyle)
                                .catch(() => null);
                              if (u) setPersonalMemory(u);
                            }}
                          />
                          <span>{label}</span>
                        </label>
                      ))}
                    </div>
                    <div>
                      <div className="wx-row-desc" style={{ marginBottom: 4 }}>
                        {wt.logs.styleNotesLabel}
                      </div>
                      <div style={{ display: "flex", gap: 8 }}>
                        <input
                          className="wx-input"
                          placeholder={wt.logs.styleNotesPlaceholder}
                          value={draftStyleNotes}
                          onChange={(e) => setDraftStyleNotes(e.target.value)}
                        />
                        <button
                          type="button"
                          className="wx-btn primary"
                          onClick={async () => {
                            const nextStyle: PersonalStyleProfile = {
                              ...personalMemory.style_profile,
                              custom_notes: draftStyleNotes,
                            };
                            const u = await ipc
                              .updatePersonalStyleProfile(historyScope, nextStyle)
                              .catch(() => null);
                            if (u) {
                              setPersonalMemory(u);
                              showToast(wt.logs.editLearnedToast);
                            }
                          }}
                        >
                          {wt.logs.saveBtn}
                        </button>
                      </div>
                    </div>
                  </div>
                </>
              )}
            </>
          )}
        </>
      )}
      {hoverBubble}
    </>
  );
}
