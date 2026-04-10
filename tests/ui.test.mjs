import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import { JSDOM } from "jsdom";

const ROOT = "/Users/zhangbolin/vibe-coding/diska";
const HTML_PATH = path.join(ROOT, "src", "index.html");
const SCRIPT_PATH = path.join(ROOT, "src", "main.js");

async function flush() {
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
}

async function bootstrap(invokeImpl) {
  const html = await fs.readFile(HTML_PATH, "utf8");
  const script = await fs.readFile(SCRIPT_PATH, "utf8");
  const dom = new JSDOM(html, {
    runScripts: "outside-only",
    pretendToBeVisual: true,
    url: "http://127.0.0.1:4173/",
  });
  dom.window.confirm = () => true;
  dom.window.prompt = () => "/Users/test/Downloads";
  dom.window.__TAURI__ = { core: { invoke: invokeImpl } };
  dom.window.eval(script);
  await flush();
  return { window: dom.window, document: dom.window.document, hooks: dom.window.__diska_test_hooks };
}

test("completed scan renders metrics and duplicate selections", async () => {
  const commands = [];
  const result = {
    summary: { total_size: 3000, total_files: 3, total_dirs: 2, reclaimable_size_estimate: 1200 },
    directory_stats: [{ path: "/Users/test/Downloads", size: 2000, file_count: 2 }],
    type_stats: [{ extension: "zip", size: 2000, file_count: 1 }],
    large_files: [],
    inactive_files: [],
    duplicate_groups: [
      {
        key: "dup",
        total_size: 900,
        wasted_size: 600,
        files: [
          { path: "/Users/test/a.mov", size: 300, extension: "mov", modified_at: 1, last_accessed_at: 1 },
          { path: "/Users/test/b.mov", size: 300, extension: "mov", modified_at: 1, last_accessed_at: 1 },
          { path: "/Users/test/c.mov", size: 300, extension: "mov", modified_at: 1, last_accessed_at: 1 }
        ]
      }
    ],
    cleanup_candidates: []
  };

  const { document } = await bootstrap(async (command) => {
    commands.push(command);
    if (command === "list_cleanup_history") return { entries: [] };
    if (command === "get_ai_config") return { enabled: false, provider: "disabled", summary: "reserved" };
    if (command === "start_scan") return { task_id: "scan-1", status: "running", progress: 0.1, message: "running", current_path: "/" };
    if (command === "get_scan_status") return { task_id: "scan-1", status: "completed", progress: 1, message: "done", current_path: "" };
    if (command === "get_scan_result") return result;
    throw new Error(`Unexpected command ${command}`);
  });

  document.querySelector("#scan-full").click();
  await flush();
  await new Promise((resolve) => setTimeout(resolve, 1100));
  await flush();

  assert.equal(document.querySelector("#metric-files").textContent, "3");
  assert.match(document.querySelector("#duplicate-groups").textContent, /exact duplicates/);
  assert.equal(document.querySelector("#selection-count").textContent, "2 selected");
  assert.ok(commands.includes("get_scan_result"));
});

test("preview cleanup and ai placeholder both render", async () => {
  const invoked = [];
  const { document, hooks } = await bootstrap(async (command, { payload } = {}) => {
    invoked.push(command);
    if (command === "list_cleanup_history") return { entries: [] };
    if (command === "get_ai_config") return { enabled: false, provider: "disabled", summary: "reserved" };
    if (command === "preview_cleanup") return { total_size: 512, path_count: payload.paths.length, sample_paths: payload.paths };
    if (command === "move_to_trash") return payload.paths.map((path) => ({ path, size: 256, status: "trashed", error: null }));
    if (command === "analyze_with_ai") return { answer: "Placeholder response", insights: ["Insight"], safeguards: ["No delete"], enabled: false, provider: "disabled" };
    throw new Error(`Unexpected command ${command}`);
  });

  hooks.togglePath("/Users/test/file.bin", true);
  document.querySelector("#preview-cleanup").click();
  await flush();
  assert.match(document.querySelector("#cleanup-preview").textContent, /1 paths/);

  document.querySelector("#run-cleanup").click();
  await flush();
  assert.match(document.querySelector("#cleanup-preview").textContent, /moved to Trash/);

  document.querySelector("[data-view='ai']").click();
  document.querySelector("#ai-question").value = "What should I remove first?";
  document.querySelector("#ask-ai").click();
  await flush();

  assert.match(document.querySelector("#ai-answer").textContent, /Placeholder response/);
  assert.ok(invoked.includes("preview_cleanup"));
  assert.ok(invoked.includes("move_to_trash"));
  assert.ok(invoked.includes("analyze_with_ai"));
});
