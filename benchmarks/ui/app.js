const state = {
  status: null,
  dataset: null,
  results: [],
  activeReport: null,
  selectedSampleId: null,
  diffTier: "tier1",
  runPollTimer: null,
  fetchPollTimer: null,
};

function $(id) {
  return document.getElementById(id);
}

function escapeHtml(str) {
  return String(str ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function pct(v, digits = 2) {
  if (v === null || v === undefined || Number.isNaN(v)) return "-";
  return `${(v * 100).toFixed(digits)}%`;
}

function toneClass(val, goodMin = 0.85, warnMin = 0.7) {
  if (val === null || val === undefined) return "";
  if (val >= goodMin) return "ok";
  if (val >= warnMin) return "warn";
  return "err";
}

function fmtDur(sec) {
  const s = Number(sec || 0);
  if (s >= 60) {
    const m = Math.floor(s / 60);
    const rem = Math.round(s % 60);
    return `${m}m${String(rem).padStart(2, "0")}s`;
  }
  return `${s.toFixed(1)}s`;
}

async function apiGet(path) {
  const res = await fetch(path, { cache: "no-store" });
  return res.json();
}

async function apiPost(path, body = {}) {
  const res = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  const data = await res.json();
  if (!res.ok && data.error) throw new Error(data.error);
  return data;
}

function switchTab(tabId) {
  document.querySelectorAll(".wx-nav-item").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.tab === tabId);
  });
  document.querySelectorAll(".tab-panel").forEach((sec) => {
    sec.classList.toggle("active", sec.id === `tab-${tabId}`);
  });
}

function renderStatus(st) {
  state.status = st;

  const engineSel = $("cfg-engine");
  const prevEng = engineSel.value;
  engineSel.innerHTML = (st.engines || [])
    .map(
      (e) =>
        `<option value="${escapeHtml(e.id)}" ${!e.ready ? "disabled" : ""}>${escapeHtml(
          e.label
        )}${e.ready ? "" : " (未下载)"}</option>`
    )
    .join("");
  if (prevEng && st.engines.some((e) => e.id === prevEng && e.ready)) {
    engineSel.value = prevEng;
  } else {
    const firstReady = (st.engines || []).find((e) => e.ready);
    if (firstReady) engineSel.value = firstReady.id;
  }

  const llmSel = $("cfg-llm-model");
  const prevLlm = llmSel.value;
  const llmOptions = [`<option value="">关闭 Tier 2（仅测纯 ASR）</option>`];
  if (st.llm_models && st.llm_models.length > 0) {
    for (const m of st.llm_models) {
      llmOptions.push(
        `<option value="${escapeHtml(m.path)}">${escapeHtml(m.name)} (${m.size_mb} MB)</option>`
      );
    }
  }
  llmSel.innerHTML = llmOptions.join("");
  if (prevLlm && (st.llm_models || []).some((m) => m.path === prevLlm)) {
    llmSel.value = prevLlm;
  } else if (st.llm_models && st.llm_models.length > 0) {
    const preferred = st.llm_models.find((m) => m.name.toLowerCase().includes("1.7b"));
    llmSel.value = preferred ? preferred.path : st.llm_models[0].path;
  }

  const ds = st.dataset || {};
  const dsDot = $("nav-dot-dataset");
  const led = $("sidebar-led");
  const stText = $("sidebar-status-text");
  const stMeta = $("sidebar-dataset-meta");

  if (st.run_state && st.run_state.running) {
    led.className = "wx-led warn";
    stText.textContent = `评测中 ${st.run_state.current_index}/${st.run_state.total_samples}`;
    $("nav-dot-run").style.display = "inline-block";
  } else if (ds.ready) {
    led.className = "wx-led";
    stText.textContent = "评测环境已就绪";
    $("nav-dot-run").style.display = "none";
  } else {
    led.className = "wx-led off";
    stText.textContent = "等待拉取评测集";
    $("nav-dot-run").style.display = "none";
  }

  if (ds.ready) {
    dsDot.className = "wx-status-dot ok";
    stMeta.textContent = `${ds.present_samples}/${ds.total_samples} 条 · ${(
      (ds.total_duration_sec || 0) / 60
    ).toFixed(1)} 分钟`;
  } else {
    dsDot.className = "wx-status-dot warn";
    stMeta.textContent = `数据集 ${ds.present_samples || 0}/${ds.total_samples || 37} 条`;
  }

  state.results = st.results || [];
  renderReportSelector();
  renderHistoryTable();
}

function renderReportSelector() {
  const sel = $("select-active-report");
  const prev = sel.value || (state.activeReport && state.activeReport.run_id) || "";

  if (state.results.length === 0) {
    sel.innerHTML = `<option value="">暂无历史报告</option>`;
    return;
  }

  sel.innerHTML = state.results
    .map((r) => {
      const scorePart =
        r.avg_e2e_accuracy !== null && r.avg_e2e_accuracy !== undefined
          ? `T1 ${pct(r.weighted_asr_accuracy, 1)} / T2 ${pct(r.avg_e2e_accuracy, 1)}`
          : `T1 ${pct(r.weighted_asr_accuracy, 1)}`;
      return `<option value="${escapeHtml(r.run_id)}">${escapeHtml(r.run_id)} (${scorePart})</option>`;
    })
    .join("");

  if (prev && state.results.some((r) => r.run_id === prev)) {
    sel.value = prev;
  } else {
    sel.value = state.results[0].run_id;
  }
}

async function loadReport(runId) {
  const btnMd = $("btn-export-md");
  const btnJson = $("btn-export-json");

  if (!runId) {
    state.activeReport = null;
    btnMd.style.display = "none";
    btnJson.style.display = "none";
    renderOverview();
    renderSamplesTable();
    return;
  }

  const rep = await apiGet(`/api/results/${encodeURIComponent(runId)}`);
  if (rep.error) return;
  state.activeReport = rep;
  state.selectedSampleId = null;

  $("header-active-report").textContent = `${rep.run_id} · ${rep.samples.length} 条 · ${(
    rep.overall.total_duration_sec / 60
  ).toFixed(1)} 分钟`;

  btnMd.href = `/api/results/${encodeURIComponent(rep.run_id)}/markdown`;
  btnMd.download = `${rep.run_id}.md`;
  btnMd.style.display = "inline-flex";

  btnJson.href = `/api/results/${encodeURIComponent(rep.run_id)}`;
  btnJson.download = `${rep.run_id}.json`;
  btnJson.style.display = "inline-flex";

  renderOverview();
  renderSamplesTable();
}

function renderOverview() {
  const rep = state.activeReport;
  if (!rep) {
    $("overview-empty").style.display = "flex";
    $("overview-report").style.display = "none";
    return;
  }
  $("overview-empty").style.display = "none";
  $("overview-report").style.display = "block";

  const ov = rep.overall;
  const wAcc = $("kpi-t1-weighted");
  wAcc.textContent = pct(ov.weighted_asr_accuracy);
  wAcc.className = `bench-kpi-val ${toneClass(ov.weighted_asr_accuracy)}`;
  $("kpi-t1-avg").textContent = `样本均准率 ${pct(ov.avg_asr_accuracy)} · MER ${pct(ov.avg_asr_mer)}`;

  const t2AccEl = $("kpi-t2-acc");
  if (ov.avg_e2e_accuracy !== null && ov.avg_e2e_accuracy !== undefined) {
    t2AccEl.textContent = pct(ov.avg_e2e_accuracy);
    t2AccEl.className = `bench-kpi-val ${toneClass(ov.avg_e2e_accuracy)}`;
    const diff = (ov.avg_e2e_accuracy - ov.avg_asr_accuracy) * 100;
    const diffStr = `${diff >= 0 ? "+" : ""}${diff.toFixed(2)}%`;
    $("kpi-t2-delta").textContent = `相对纯 ASR ${diffStr} · 事实保留 ${pct(ov.avg_fact_retention, 1)}`;
  } else {
    t2AccEl.textContent = "未开启";
    t2AccEl.className = "bench-kpi-val";
    $("kpi-t2-delta").textContent = "仅跑纯 ASR";
  }

  const tailEl = $("kpi-t1-tail");
  tailEl.textContent = pct(ov.avg_tail_recall);
  tailEl.className = `bench-kpi-val ${toneClass(ov.avg_tail_recall, 0.9, 0.78)}`;
  $("kpi-t2-trunc").textContent =
    ov.truncation_pass_rate !== null
      ? `防删守卫通过 ${pct(ov.truncation_pass_rate, 1)}`
      : `标签泄漏 ${pct(ov.tag_leak_rate, 1)}`;

  const rtfEl = $("kpi-t1-rtf");
  rtfEl.textContent = `${ov.avg_rtf.toFixed(3)}x`;
  rtfEl.className = `bench-kpi-val ${ov.avg_rtf <= 0.35 ? "ok" : ov.avg_rtf <= 0.8 ? "warn" : "err"}`;
  $("kpi-t1-dur").textContent = `共 ${ov.count} 条 / ${fmtDur(ov.total_duration_sec)}`;

  const bucketNames = {
    XS: "XS · 3-5s",
    S: "S · 5-15s",
    M: "M · 15-60s",
    L: "L · 1-3m",
    XL: "XL · 3-5m",
    XXL: "XXL · 8-20m",
  };
  $("bucket-chart").innerHTML = ["XS", "S", "M", "L", "XL", "XXL"]
    .filter((b) => rep.by_bucket && rep.by_bucket[b])
    .map((b) => {
      const bs = rep.by_bucket[b];
      const w1 = Math.max(2, Math.min(100, bs.avg_asr_accuracy * 100));
      const w2 =
        bs.avg_e2e_accuracy !== null
          ? Math.max(2, Math.min(100, bs.avg_e2e_accuracy * 100))
          : 0;
      const t2Bar =
        bs.avg_e2e_accuracy !== null
          ? `<div class="bucket-bar-t2" style="width:${w2.toFixed(1)}%" title="Tier 2 ${pct(
              bs.avg_e2e_accuracy
            )}"></div>`
          : "";
      const t2Txt = bs.avg_e2e_accuracy !== null ? ` / T2 ${pct(bs.avg_e2e_accuracy, 1)}` : "";
      return `
        <div class="bucket-bar-row">
          <div class="bucket-bar-name">${bucketNames[b]} (${bs.count})</div>
          <div class="bucket-bar-track">
            <div class="bucket-bar-t1" style="width:${w1.toFixed(1)}%" title="Tier 1 ${pct(
              bs.avg_asr_accuracy
            )}"></div>
            ${t2Bar}
          </div>
          <div class="bucket-bar-nums">T1 ${pct(bs.avg_asr_accuracy, 1)}${t2Txt}</div>
        </div>
      `;
    })
    .join("");
}

function renderSamplesTable() {
  const tbody = $("samples-tbody");
  const rep = state.activeReport;
  if (!rep || !rep.samples) {
    tbody.innerHTML = "";
    $("sample-inspector").style.display = "none";
    return;
  }

  const bucketFilter = $("filter-sample-bucket").value;
  const sortMode = $("sort-samples").value;
  const query = $("search-samples").value.trim().toLowerCase();

  let list = rep.samples.filter((s) => {
    if (bucketFilter !== "ALL" && s.bucket !== bucketFilter) return false;
    if (query) {
      const blob = `${s.id} ${s.title} ${s.reference_text} ${s.asr_raw_text}`.toLowerCase();
      if (!blob.includes(query)) return false;
    }
    return true;
  });

  if (sortMode === "worst_t1") {
    list = [...list].sort((a, b) => a.score.tier1.alignment.accuracy - b.score.tier1.alignment.accuracy);
  } else if (sortMode === "worst_t2") {
    list = [...list].sort((a, b) => {
      const ta = a.score.tier2.alignment ? a.score.tier2.alignment.accuracy : 1;
      const tb = b.score.tier2.alignment ? b.score.tier2.alignment.accuracy : 1;
      return ta - tb;
    });
  } else if (sortMode === "worst_tail") {
    list = [...list].sort((a, b) => a.score.tier1.tail_recall - b.score.tier1.tail_recall);
  }

  tbody.innerHTML = list
    .map((s) => {
      const t1Acc = s.score.tier1.alignment.accuracy;
      const tail = s.score.tier1.tail_recall;
      const t2Acc = s.score.tier2.alignment ? s.score.tier2.alignment.accuracy : null;
      let statusHtml = `<span class="badge-pill ok">正常</span>`;
      if (s.score.tier1.tag_leak_count > 0) statusHtml = `<span class="badge-pill err">标签泄漏</span>`;
      else if (s.score.tier1.repetition_loop_detected) statusHtml = `<span class="badge-pill err">复读循环</span>`;
      else if (s.score.tier2.enabled && !s.score.tier2.truncation_guard_passed)
        statusHtml = `<span class="badge-pill warn">触发防删</span>`;

      const selected = state.selectedSampleId === s.id ? "selected" : "";
      return `
        <tr class="${selected}" data-sample-id="${escapeHtml(s.id)}" style="cursor:pointer;">
          <td>
            <div class="sample-title-cell">
              <span class="sample-id-code">${escapeHtml(s.id)}</span>
              <span class="sample-sub-title" title="${escapeHtml(s.title)}">${escapeHtml(s.title)}</span>
            </div>
          </td>
          <td><span class="badge-pill blue">${escapeHtml(s.bucket)}</span></td>
          <td>${fmtDur(s.duration_sec)}</td>
          <td><span class="badge-pill ${toneClass(t1Acc)}">${pct(t1Acc, 1)}</span></td>
          <td>${
            t2Acc !== null
              ? `<span class="badge-pill ${toneClass(t2Acc)}">${pct(t2Acc, 1)}</span>`
              : "-"
          }</td>
          <td><span class="badge-pill ${toneClass(tail, 0.9, 0.75)}">${pct(tail, 1)}</span></td>
          <td>${s.score.tier1.rtf.toFixed(2)}x</td>
          <td>${statusHtml}</td>
        </tr>
      `;
    })
    .join("");

  tbody.querySelectorAll("tr[data-sample-id]").forEach((tr) => {
    tr.addEventListener("click", () => {
      state.selectedSampleId = tr.dataset.sampleId;
      renderSamplesTable();
      renderSampleInspector(true);
    });
  });

  if (state.selectedSampleId) renderSampleInspector(false);
  else $("sample-inspector").style.display = "none";
}

function renderDiffOpsHtml(ops) {
  if (!ops || ops.length === 0) return "<span style='color:var(--muted)'>暂无对齐片段</span>";
  return ops
    .map((op) => {
      if (op.op === "eq") return `<span class="diff-eq">${escapeHtml(op.ref)}</span>`;
      if (op.op === "sub") {
        return `<span class="diff-sub" title="参考: ${escapeHtml(op.ref)} → 识别: ${escapeHtml(
          op.hyp
        )}"><del>${escapeHtml(op.ref)}</del>→<b>${escapeHtml(op.hyp)}</b></span>`;
      }
      if (op.op === "del") return `<span class="diff-del" title="漏识别">${escapeHtml(op.ref)}</span>`;
      return `<span class="diff-ins" title="多识别">${escapeHtml(op.hyp)}</span>`;
    })
    .join(" ");
}

function renderSampleInspector(scrollIntoView = false) {
  const rep = state.activeReport;
  const s = rep && rep.samples.find((x) => x.id === state.selectedSampleId);
  const box = $("sample-inspector");
  if (!s) {
    box.style.display = "none";
    return;
  }
  box.style.display = "flex";
  $("insp-title").textContent = `${s.id} · ${s.title}`;
  $("insp-meta").textContent = `${s.language} · 时长 ${fmtDur(s.duration_sec)} · ${s.pipeline_used}`;

  const audio = $("insp-audio");
  const expectedSrc = `/api/audio/${encodeURIComponent(s.id)}`;
  if (!audio.src.endsWith(expectedSrc)) audio.src = expectedSrc;

  const t1 = s.score.tier1;
  const t2 = s.score.tier2;
  const pills = [
    `<span class="badge-pill blue">Tier 1 ${pct(t1.alignment.accuracy, 2)}</span>`,
    `<span class="badge-pill ${toneClass(t1.tail_recall)}">尾部召回 ${pct(t1.tail_recall, 1)}</span>`,
    `<span class="badge-pill blue">ASR ${t1.elapsed_ms} ms</span>`,
  ];
  if (t2.enabled && t2.alignment) {
    pills.push(
      `<span class="badge-pill ok">Tier 2 ${pct(t2.alignment.accuracy, 2)}</span>`,
      `<span class="badge-pill blue">事实保留 ${t2.fact_preserved}/${t2.fact_total}</span>`,
      `<span class="badge-pill blue">LLM ${t2.elapsed_ms} ms</span>`
    );
  }
  $("insp-pills").innerHTML = pills.join("");

  const view = $("insp-diff-view");
  if (state.diffTier === "tier1") {
    view.innerHTML = renderDiffOpsHtml(t1.alignment.diff_ops);
  } else if (state.diffTier === "tier2") {
    view.innerHTML =
      t2.enabled && t2.alignment
        ? renderDiffOpsHtml(t2.alignment.diff_ops)
        : `<span style="color:var(--muted)">本次评测未开启 Tier 2 整理。</span>`;
  } else {
    view.innerHTML = `
      <div class="raw-triple-grid">
        <div class="raw-col"><h4>人工参考 CC</h4><p>${escapeHtml(s.reference_text)}</p></div>
        <div class="raw-col"><h4>Tier 1 纯 ASR</h4><p>${escapeHtml(s.asr_raw_text || "(空)")}</p></div>
        <div class="raw-col"><h4>Tier 2 整理输出</h4><p>${escapeHtml(s.polished_text ?? "(未开启)")}</p></div>
      </div>
    `;
  }

  if (scrollIntoView) {
    box.scrollIntoView({ behavior: "smooth", block: "nearest" });
  }
}

async function loadDataset() {
  const ds = await apiGet("/api/dataset");
  state.dataset = ds;
  const tbody = $("dataset-tbody");
  const pills = $("ds-bucket-pills");

  if (ds.missing || !ds.samples || ds.samples.length === 0) {
    $("ds-status-headline").textContent = "尚未拉取评测集";
    pills.innerHTML = "";
    tbody.innerHTML = `<tr><td colspan="6" style="text-align:center;color:var(--muted);padding:20px;">点击右上角「拉取 / 补齐数据集」开始下载。</td></tr>`;
    return;
  }

  const readyCount = ds.samples.filter((s) => s.wav_exists).length;
  $("ds-status-headline").textContent = `已就绪 ${readyCount} / ${ds.total_samples} 条（总时长 ${(
    ds.total_duration_sec / 60
  ).toFixed(1)} 分钟）`;

  const counts = {};
  ds.samples.forEach((s) => (counts[s.bucket] = (counts[s.bucket] || 0) + 1));
  pills.innerHTML = ["XS", "S", "M", "L", "XL", "XXL"]
    .filter((k) => counts[k])
    .map((k) => `<span class="badge-pill blue">${k}: ${counts[k]}</span>`)
    .join("");

  tbody.innerHTML = ds.samples
    .map(
      (s) => `
      <tr>
        <td>
          <div class="sample-title-cell">
            <span class="sample-id-code">${escapeHtml(s.id)}</span>
            <span class="sample-sub-title" title="${escapeHtml(s.title)}">${escapeHtml(s.title)}</span>
          </div>
        </td>
        <td><span class="badge-pill blue">${escapeHtml(s.bucket)}</span></td>
        <td>${escapeHtml(s.language)}</td>
        <td>${fmtDur(s.duration_sec)}</td>
        <td>${
          s.wav_exists
            ? `<span class="badge-pill ok">就绪 (${s.size_kb} KB)</span>`
            : `<span class="badge-pill err">缺失</span>`
        }</td>
        <td>${
          s.wav_exists
            ? `<audio controls preload="none" src="/api/audio/${encodeURIComponent(
                s.id
              )}" style="height:28px;width:150px;"></audio>`
            : "-"
        }</td>
      </tr>
    `
    )
    .join("");
}

function renderHistoryTable() {
  const tbody = $("history-tbody");
  if (!state.results || state.results.length === 0) {
    tbody.innerHTML = `<tr><td colspan="8" style="text-align:center;color:var(--muted);padding:20px;">暂无历史评测记录</td></tr>`;
    return;
  }

  tbody.innerHTML = state.results
    .map(
      (r) => `
      <tr>
        <td><button type="button" class="wx-btn small secondary btn-load-run" data-run="${escapeHtml(
          r.run_id
        )}">${escapeHtml(r.run_id)}</button></td>
        <td style="font-size:12px;color:var(--muted);white-space:nowrap;">${escapeHtml(r.created_at)}</td>
        <td>${escapeHtml(r.engine)}</td>
        <td style="font-size:12px;">${escapeHtml(r.llm_label)}</td>
        <td><span class="badge-pill ${toneClass(r.weighted_asr_accuracy)}">${pct(
        r.weighted_asr_accuracy,
        1
      )}</span></td>
        <td>${
          r.avg_e2e_accuracy !== null && r.avg_e2e_accuracy !== undefined
            ? `<span class="badge-pill ${toneClass(r.avg_e2e_accuracy)}">${pct(
                r.avg_e2e_accuracy,
                1
              )}</span>`
            : "-"
        }</td>
        <td>${r.avg_rtf.toFixed(2)}x</td>
        <td>
          <div class="export-actions">
            <a class="wx-btn small secondary" href="/api/results/${encodeURIComponent(
              r.run_id
            )}/markdown" download="${escapeHtml(r.run_id)}.md">MD</a>
            <a class="wx-btn small secondary" href="/api/results/${encodeURIComponent(
              r.run_id
            )}" download="${escapeHtml(r.run_id)}.json">JSON</a>
          </div>
        </td>
      </tr>
    `
    )
    .join("");

  tbody.querySelectorAll(".btn-load-run").forEach((btn) => {
    btn.addEventListener("click", async () => {
      $("select-active-report").value = btn.dataset.run;
      await loadReport(btn.dataset.run);
      switchTab("run");
    });
  });
}

function pollRunState() {
  if (state.runPollTimer) clearInterval(state.runPollTimer);
  state.runPollTimer = setInterval(async () => {
    try {
      const rs = await apiGet("/api/run/state");
      updateRunProgressUi(rs);
      if (!rs.running) {
        clearInterval(state.runPollTimer);
        state.runPollTimer = null;
        const st = await apiGet("/api/status");
        renderStatus(st);
        if (rs.finished_report_id) {
          $("select-active-report").value = rs.finished_report_id;
          await loadReport(rs.finished_report_id);
        }
      }
    } catch (_) {}
  }, 1000);
}

function updateRunProgressUi(rs) {
  const box = $("run-progress-box");
  const startBtn = $("btn-start-run");
  const cancelBtn = $("btn-cancel-run");

  if (!rs || (!rs.running && !rs.error && rs.phase !== "done")) {
    box.style.display = "none";
    startBtn.disabled = false;
    cancelBtn.style.display = "none";
    return;
  }

  box.style.display = "flex";
  startBtn.disabled = rs.running;
  cancelBtn.style.display = rs.running ? "inline-flex" : "none";

  const pctNum =
    rs.total_samples > 0 ? Math.round((rs.current_index / rs.total_samples) * 100) : 0;
  $("run-progress-fill").style.width = `${pctNum}%`;
  $("run-progress-count").textContent = `${rs.current_index} / ${rs.total_samples}`;

  if (rs.error) {
    $("run-progress-title").textContent = `评测中断 (${rs.phase}): ${rs.error}`;
  } else if (rs.running) {
    $("run-progress-title").textContent = `${rs.current_sample_id || rs.phase} · ${
      rs.current_sample_title || ""
    }`;
  } else {
    $("run-progress-title").textContent = `跑分完成: ${rs.finished_report_id || ""}`;
  }
  $("run-progress-sub").textContent = rs.current_sub_progress || "-";
  const logEl = $("run-progress-log");
  logEl.textContent = (rs.logs || []).join("\n");
  logEl.scrollTop = logEl.scrollHeight;
}

function pollFetchState() {
  if (state.fetchPollTimer) clearInterval(state.fetchPollTimer);
  state.fetchPollTimer = setInterval(async () => {
    try {
      const fsVal = await apiGet("/api/fetch/state");
      const pre = $("fetch-log-pre");
      pre.style.display = "block";
      pre.textContent = (fsVal.logs || []).join("\n");
      pre.scrollTop = pre.scrollHeight;
      if (!fsVal.running) {
        clearInterval(state.fetchPollTimer);
        state.fetchPollTimer = null;
        $("btn-fetch-dataset").disabled = false;
        $("btn-fetch-force").disabled = false;
        await loadDataset();
        renderStatus(await apiGet("/api/status"));
      }
    } catch (_) {}
  }, 1000);
}

async function init() {
  document.querySelectorAll(".wx-nav-item").forEach((btn) => {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  });

  $("select-active-report").addEventListener("change", (e) => loadReport(e.target.value));
  $("filter-sample-bucket").addEventListener("change", renderSamplesTable);
  $("sort-samples").addEventListener("change", renderSamplesTable);
  $("search-samples").addEventListener("input", renderSamplesTable);

  $("btn-close-inspector").addEventListener("click", () => {
    state.selectedSampleId = null;
    renderSamplesTable();
  });

  document.querySelectorAll("[data-diff-tier]").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.diffTier = btn.dataset.diffTier;
      document
        .querySelectorAll("[data-diff-tier]")
        .forEach((b) => b.classList.toggle("active", b === btn));
      renderSampleInspector(false);
    });
  });

  $("btn-start-run").addEventListener("click", async () => {
    const llmPath = $("cfg-llm-model").value || null;
    const includeXxl = $("cfg-include-xxl").checked;
    const buckets = includeXxl ? ["XS", "S", "M", "L", "XL", "XXL"] : ["XS", "S", "M", "L", "XL"];
    try {
      await apiPost("/api/run/start", {
        engine: $("cfg-engine").value,
        lang: "auto",
        with_llm: Boolean(llmPath),
        llm_model_path: llmPath,
        buckets,
        long_mode: "meeting",
      });
      pollRunState();
    } catch (e) {
      alert(e.message);
    }
  });

  $("btn-cancel-run").addEventListener("click", async () => {
    await apiPost("/api/run/cancel");
  });

  const startFetch = async (force) => {
    $("btn-fetch-dataset").disabled = true;
    $("btn-fetch-force").disabled = true;
    try {
      await apiPost("/api/dataset/fetch", { force });
      pollFetchState();
    } catch (e) {
      alert(e.message);
      $("btn-fetch-dataset").disabled = false;
      $("btn-fetch-force").disabled = false;
    }
  };
  $("btn-fetch-dataset").addEventListener("click", () => startFetch(false));
  $("btn-fetch-force").addEventListener("click", () => startFetch(true));

  const st = await apiGet("/api/status");
  renderStatus(st);
  if (st.run_state && st.run_state.running) {
    updateRunProgressUi(st.run_state);
    pollRunState();
  }
  await loadDataset();
  if (state.results.length > 0) {
    await loadReport(state.results[0].run_id);
  }
}

init();
