const state = {
  currentView: "overview",
  currentTaskId: "",
  scanStatus: null,
  scanResult: null,
  history: [],
  aiConfig: null,
  selectedPaths: new Set(),
  pollTimer: null,
};

const els = {
  tabs: [...document.querySelectorAll(".tab")],
  panels: [...document.querySelectorAll("[data-panel]")],
  scanFull: document.querySelector("#scan-full"),
  scanHome: document.querySelector("#scan-home"),
  customPath: document.querySelector("#custom-path"),
  chooseFolder: document.querySelector("#choose-folder"),
  scanCustom: document.querySelector("#scan-custom"),
  scanFeedback: document.querySelector("#scan-feedback"),
  statusLabel: document.querySelector("#scan-status-label"),
  statusMessage: document.querySelector("#scan-status-message"),
  progressBar: document.querySelector("#scan-progress-bar"),
  metricSize: document.querySelector("#metric-size"),
  metricFiles: document.querySelector("#metric-files"),
  metricDirs: document.querySelector("#metric-dirs"),
  metricReclaim: document.querySelector("#metric-reclaim"),
  directoryList: document.querySelector("#directory-list"),
  typeList: document.querySelector("#type-list"),
  largeFileList: document.querySelector("#large-file-list"),
  inactiveFileList: document.querySelector("#inactive-file-list"),
  duplicateGroups: document.querySelector("#duplicate-groups"),
  cleanupCandidates: document.querySelector("#cleanup-candidates"),
  previewCleanup: document.querySelector("#preview-cleanup"),
  runCleanup: document.querySelector("#run-cleanup"),
  selectionCount: document.querySelector("#selection-count"),
  selectionSize: document.querySelector("#selection-size"),
  cleanupPreview: document.querySelector("#cleanup-preview"),
  historyList: document.querySelector("#history-list"),
  aiConfig: document.querySelector("#ai-config"),
  aiQuestion: document.querySelector("#ai-question"),
  askAi: document.querySelector("#ask-ai"),
  aiAnswer: document.querySelector("#ai-answer"),
};

function formatBytes(value = 0) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let size = Number(value) || 0;
  let unitIndex = 0;
  while (size >= 1024 && unitIndex < units.length - 1) {
    size /= 1024;
    unitIndex += 1;
  }
  const decimals = unitIndex === 0 ? 0 : size < 10 ? 1 : 0;
  return `${size.toFixed(decimals)} ${units[unitIndex]}`;
}

function formatDate(value) {
  if (!value) return "Unknown";
  return new Date(value * 1000).toLocaleString();
}

function describeError(error) {
  if (typeof error === "string") return error;
  if (error?.message) return error.message;
  try {
    return JSON.stringify(error);
  } catch {
    return "Unknown error";
  }
}

async function invoke(command, payload = {}) {
  if (window.__TAURI__?.core?.invoke) {
    return window.__TAURI__.core.invoke(command, { payload });
  }
  return mockInvoke(command, payload);
}

function updateView(view) {
  state.currentView = view;
  els.tabs.forEach((tab) => tab.classList.toggle("active", tab.dataset.view === view));
  els.panels.forEach((panel) => panel.classList.toggle("hidden", panel.dataset.panel !== view));
}

function setStatus(status = null) {
  state.scanStatus = status;
  els.statusLabel.textContent = status ? status.status.toUpperCase() : "Idle";
  els.statusMessage.textContent = status?.message || "Start a scan to inspect your disk usage.";
  els.progressBar.style.width = `${Math.round((status?.progress || 0) * 100)}%`;
  els.scanFeedback.textContent = status?.current_path || status?.message || "No scan running.";
}

function renderList(container, items, builder) {
  if (!items?.length) {
    container.className = `${container.className.replace(" empty-state", "")} empty-state`;
    container.textContent = "Nothing to show here yet.";
    return;
  }
  container.classList.remove("empty-state");
  container.innerHTML = items.map(builder).join("");
}

function computeSelectionSize() {
  const sizeIndex = new Map();
  for (const group of state.scanResult?.duplicate_groups || []) {
    for (const file of group.files) sizeIndex.set(file.path, file.size);
  }
  for (const item of state.scanResult?.large_files || []) sizeIndex.set(item.path, item.size);
  for (const item of state.scanResult?.inactive_files || []) sizeIndex.set(item.path, item.size);
  let total = 0;
  for (const path of state.selectedPaths) total += sizeIndex.get(path) || 0;
  return total;
}

function refreshSelectionSummary() {
  els.selectionCount.textContent = `${state.selectedPaths.size} selected`;
  els.selectionSize.textContent = formatBytes(computeSelectionSize());
}

function togglePath(path, checked) {
  if (checked) {
    state.selectedPaths.add(path);
  } else {
    state.selectedPaths.delete(path);
  }
  refreshSelectionSummary();
}

function bindSelectionControls() {
  document.querySelectorAll("[data-path-toggle]").forEach((input) => {
    input.addEventListener("change", () => togglePath(input.dataset.pathToggle, input.checked));
  });
}

function renderOverview() {
  const result = state.scanResult;
  els.metricSize.textContent = formatBytes(result?.summary?.total_size || 0);
  els.metricFiles.textContent = `${result?.summary?.total_files || 0}`;
  els.metricDirs.textContent = `${result?.summary?.total_dirs || 0}`;
  els.metricReclaim.textContent = formatBytes(result?.summary?.reclaimable_size_estimate || 0);

  renderList(
    els.directoryList,
    result?.directory_stats,
    (item) => `
      <article class="row-card">
        <header><strong>${item.path}</strong><span class="pill">${formatBytes(item.size)}</span></header>
        <div class="meta-line"><small>${item.file_count} files</small></div>
      </article>
    `,
  );

  renderList(
    els.typeList,
    result?.type_stats,
    (item) => `
      <article class="row-card">
        <header><strong>.${item.extension}</strong><span class="pill">${formatBytes(item.size)}</span></header>
        <div class="meta-line"><small>${item.file_count} files</small></div>
      </article>
    `,
  );
}

function renderFiles() {
  renderList(
    els.largeFileList,
    state.scanResult?.large_files,
    (item) => `
      <article class="row-card">
        <header><strong>${item.path}</strong><span class="pill">${formatBytes(item.size)}</span></header>
        <div class="meta-line">
          <small>Modified ${formatDate(item.modified_at)}</small>
          <small>Type .${item.extension}</small>
        </div>
      </article>
    `,
  );

  renderList(
    els.inactiveFileList,
    state.scanResult?.inactive_files,
    (item) => `
      <article class="row-card">
        <header><strong>${item.path}</strong><span class="pill warn">${formatBytes(item.size)}</span></header>
        <div class="meta-line">
          <small>Last seen ${formatDate(item.last_accessed_at || item.modified_at)}</small>
          <small>Type .${item.extension}</small>
        </div>
      </article>
    `,
  );
}

function renderDuplicates() {
  renderList(
    els.duplicateGroups,
    state.scanResult?.duplicate_groups,
    (group) => `
      <article class="group-card">
        <header>
          <div>
            <strong>${group.files.length} exact duplicates</strong>
            <div class="path-line">Estimated waste ${formatBytes(group.wasted_size)}</div>
          </div>
          <span class="pill">${formatBytes(group.total_size)}</span>
        </header>
        ${group.files
          .map(
            (file, index) => `
            <div class="option-row">
              <label>
                <input data-path-toggle="${file.path}" type="checkbox" ${index > 0 ? "checked" : ""} />
                <span>${file.path}</span>
              </label>
            </div>
          `,
          )
          .join("")}
      </article>
    `,
  );

  for (const group of state.scanResult?.duplicate_groups || []) {
    group.files.slice(1).forEach((file) => state.selectedPaths.add(file.path));
  }
  bindSelectionControls();
  refreshSelectionSummary();
}

function renderCleanupCandidates() {
  renderList(
    els.cleanupCandidates,
    state.scanResult?.cleanup_candidates,
    (candidate) => `
      <article class="candidate-card">
        <header>
          <div>
            <strong>${candidate.title}</strong>
            <div class="path-line">${candidate.reason}</div>
          </div>
          <span class="pill ${candidate.risk_level === "medium" ? "warn" : ""}">${candidate.risk_level}</span>
        </header>
        <div class="meta-line">
          <small>${candidate.path_count} paths</small>
          <small>${formatBytes(candidate.total_size)}</small>
          <small>${candidate.category}</small>
        </div>
        ${candidate.paths
          .slice(0, 10)
          .map(
            (path) => `
            <div class="option-row">
              <label>
                <input data-path-toggle="${path}" type="checkbox" />
                <span>${path}</span>
              </label>
            </div>
          `,
          )
          .join("")}
      </article>
    `,
  );
  bindSelectionControls();
  refreshSelectionSummary();
}

function renderHistory() {
  renderList(
    els.historyList,
    state.history,
    (entry) => `
      <article class="history-card">
        <header><strong>${formatDate(entry.timestamp)}</strong><span class="pill">${formatBytes(entry.total_size)}</span></header>
        ${entry.results
          .slice(0, 8)
          .map(
            (result) => `
            <div class="history-result">
              <small>${result.status}</small>
              <small>${result.path}</small>
            </div>
          `,
          )
          .join("")}
      </article>
    `,
  );
}

function renderAi() {
  const config = state.aiConfig;
  els.aiConfig.textContent = config
    ? `${config.enabled ? "Configured" : "Reserved"} provider: ${config.provider}. ${config.summary}`
    : "Provider unavailable.";
}

function renderAll() {
  renderOverview();
  renderFiles();
  renderDuplicates();
  renderCleanupCandidates();
  renderHistory();
  renderAi();
}

async function refreshHistory() {
  try {
    const response = await invoke("list_cleanup_history");
    state.history = response.entries || [];
    renderHistory();
  } catch (error) {
    els.historyList.textContent = describeError(error);
  }
}

async function refreshAiConfig() {
  try {
    state.aiConfig = await invoke("get_ai_config");
    renderAi();
  } catch (error) {
    els.aiConfig.textContent = describeError(error);
  }
}

async function pollScan(taskId) {
  if (!taskId) return;
  clearInterval(state.pollTimer);
  state.pollTimer = setInterval(async () => {
    try {
      const status = await invoke("get_scan_status", { task_id: taskId });
      setStatus(status);
      if (status.status === "completed") {
        clearInterval(state.pollTimer);
        state.scanResult = await invoke("get_scan_result", { task_id: taskId });
        renderAll();
      }
      if (status.status === "failed") {
        clearInterval(state.pollTimer);
      }
    } catch (error) {
      clearInterval(state.pollTimer);
      setStatus({ status: "failed", progress: 1, message: describeError(error), current_path: "" });
    }
  }, 1000);
}

async function startScan(mode, path = null) {
  try {
    state.selectedPaths.clear();
    refreshSelectionSummary();
    els.cleanupPreview.textContent = "Nothing selected.";
    const status = await invoke("start_scan", { mode, path });
    state.currentTaskId = status.task_id;
    setStatus(status);
    await pollScan(status.task_id);
  } catch (error) {
    setStatus({ status: "failed", progress: 1, message: describeError(error), current_path: "" });
  }
}

async function chooseFolder() {
  if (window.__TAURI__?.dialog?.open) {
    const selected = await window.__TAURI__.dialog.open({ directory: true, multiple: false });
    if (selected) els.customPath.value = String(selected);
    return;
  }
  const entered = window.prompt("Enter a folder path to scan");
  if (entered) els.customPath.value = entered;
}

async function previewCleanup() {
  if (!state.selectedPaths.size) {
    els.cleanupPreview.textContent = "Select at least one file first.";
    return;
  }
  try {
    const preview = await invoke("preview_cleanup", { paths: [...state.selectedPaths] });
    els.cleanupPreview.textContent = `Diska will move ${preview.path_count} paths to Trash, freeing about ${formatBytes(preview.total_size)}. Sample: ${preview.sample_paths.join(" | ")}`;
  } catch (error) {
    els.cleanupPreview.textContent = describeError(error);
  }
}

async function runCleanup() {
  if (!state.selectedPaths.size) {
    els.cleanupPreview.textContent = "Nothing selected.";
    return;
  }
  if (!window.confirm(`Move ${state.selectedPaths.size} selected paths to Trash?`)) return;
  try {
    const results = await invoke("move_to_trash", { paths: [...state.selectedPaths] });
    const successful = results.filter((item) => item.status === "trashed");
    els.cleanupPreview.textContent = `${successful.length} path(s) moved to Trash.`;
    state.selectedPaths.clear();
    refreshSelectionSummary();
    await refreshHistory();
  } catch (error) {
    els.cleanupPreview.textContent = describeError(error);
  }
}

async function askAi() {
  try {
    const response = await invoke("analyze_with_ai", {
      task_id: state.currentTaskId || null,
      question: els.aiQuestion.value.trim() || "What should I review first?",
    });
    els.aiAnswer.innerHTML = `
      <strong>${response.answer}</strong>
      <div class="meta-line">${response.insights.map((item) => `<small>${item}</small>`).join("")}</div>
      <div class="meta-line">${response.safeguards.map((item) => `<small>${item}</small>`).join("")}</div>
    `;
  } catch (error) {
    els.aiAnswer.textContent = describeError(error);
  }
}

els.tabs.forEach((tab) => tab.addEventListener("click", () => updateView(tab.dataset.view)));
els.scanFull.addEventListener("click", () => startScan("full_disk"));
els.scanHome.addEventListener("click", () => startScan("custom", window.__DISKA_HOME__ || "/Users"));
els.chooseFolder.addEventListener("click", chooseFolder);
els.scanCustom.addEventListener("click", () => startScan("custom", els.customPath.value.trim()));
els.previewCleanup.addEventListener("click", previewCleanup);
els.runCleanup.addEventListener("click", runCleanup);
els.askAi.addEventListener("click", askAi);

refreshSelectionSummary();
refreshHistory();
refreshAiConfig();
updateView("overview");

const mockResult = {
  summary: { total_size: 8425300000, total_files: 1832, total_dirs: 237, reclaimable_size_estimate: 2140000000 },
  directory_stats: [
    { path: "/Users/demo/Downloads", size: 3420000000, file_count: 48 },
    { path: "/Users/demo/Movies", size: 2110000000, file_count: 11 },
  ],
  type_stats: [
    { extension: "dmg", size: 1800000000, file_count: 3 },
    { extension: "mov", size: 2400000000, file_count: 5 },
  ],
  large_files: [
    { path: "/Users/demo/Downloads/xcode.dmg", size: 1800000000, extension: "dmg", modified_at: 1710000000, last_accessed_at: 1710000000 },
  ],
  inactive_files: [
    { path: "/Users/demo/Library/Caches/sample.cache", size: 480000000, extension: "cache", modified_at: 1700000000, last_accessed_at: 1700000000 },
  ],
  duplicate_groups: [
    {
      key: "group-1",
      total_size: 900000000,
      wasted_size: 600000000,
      files: [
        { path: "/Users/demo/Desktop/report.mov", size: 300000000, extension: "mov", modified_at: 1712000000, last_accessed_at: 1712000000 },
        { path: "/Users/demo/Downloads/report-copy.mov", size: 300000000, extension: "mov", modified_at: 1711000000, last_accessed_at: 1711000000 },
        { path: "/Users/demo/Documents/report-backup.mov", size: 300000000, extension: "mov", modified_at: 1710000000, last_accessed_at: 1710000000 },
      ],
    },
  ],
  cleanup_candidates: [
    {
      id: "duplicate-group-1",
      category: "duplicates",
      title: "3 exact duplicates",
      risk_level: "low",
      total_size: 600000000,
      path_count: 2,
      paths: ["/Users/demo/Downloads/report-copy.mov", "/Users/demo/Documents/report-backup.mov"],
      reason: "Keep the newest copy and move the other exact matches to Trash.",
    },
  ],
};

async function mockInvoke(command, payload = {}) {
  switch (command) {
    case "start_scan":
      return { task_id: "mock-scan", status: "running", progress: 0.1, message: "Mock scan running", current_path: payload.path || "/" };
    case "get_scan_status":
      return { task_id: payload.task_id, status: "completed", progress: 1, message: "Mock scan complete", current_path: "" };
    case "get_scan_result":
      return mockResult;
    case "preview_cleanup":
      return {
        total_size: [...new Set(payload.paths)].length * 300000000,
        path_count: [...new Set(payload.paths)].length,
        sample_paths: payload.paths.slice(0, 3),
      };
    case "move_to_trash":
      return payload.paths.map((path) => ({ path, size: 300000000, status: "trashed", error: null }));
    case "list_cleanup_history":
      return { entries: [] };
    case "get_ai_config":
      return { enabled: false, provider: "disabled", summary: "AI provider abstraction is reserved for future integration." };
    case "analyze_with_ai":
      return {
        enabled: false,
        provider: "disabled",
        answer: `Mock AI placeholder for: ${payload.question}`,
        insights: ["AI is decision support only.", "Review duplicates before Downloads and cache suggestions."],
        safeguards: ["AI cannot delete files."],
      };
    default:
      throw new Error(`Unhandled mock command: ${command}`);
  }
}

window.__diska_test_hooks = {
  state,
  startScan,
  previewCleanup,
  runCleanup,
  askAi,
  renderAll,
  togglePath,
};
