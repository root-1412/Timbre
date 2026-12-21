import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

import { createAsyncGuard } from "../async.js";
import { clamp, dbToGain, formatDuration, monoPeaks, trimRegion } from "../audio.js";
import { button, h, toast } from "../dom.js";
import { baseName } from "../format.js";
import { saveProject } from "../projects.js";
import { state } from "../state.js";

const AUDIO_EXTENSIONS = ["wav", "flac", "mp3", "m4a", "aac", "mp4", "mkv", "mov", "webm"];
const GAIN_MIN = -24;
const GAIN_MAX = 24;
const CANVAS_HEIGHT = 168;

const editor = {
  projectId: null,
  projectName: "",
  sourcePath: null,
  name: null,
  decodedPath: null,
  buffer: null,
  trimStartMs: 0,
  trimEndMs: 0,
  fadeIn: 0,
  fadeOut: 0,
  gainDb: 0,
  playing: false,
};

let ctx = null;
let source = null;
let startedAt = 0;
let raf = 0;
let peaks = null;
let refs = null;
let activeState = null;
const importGuard = createAsyncGuard();

export function resetEditorForFile(editor, path, name) {
  editor.projectId = null;
  editor.projectName = "";
  editor.sourcePath = path;
  editor.name = name;
  editor.decodedPath = null;
  editor.buffer = null;
  editor.trimStartMs = 0;
  editor.trimEndMs = 0;
  editor.fadeIn = 0;
  editor.fadeOut = 0;
  editor.gainDb = 0;
}

function durationMs() {
  return (editor.buffer?.duration ?? 0) * 1000;
}

async function ensureContext() {
  if (!ctx) {
    const Ctor = window.AudioContext || window.webkitAudioContext;
    if (!Ctor) throw new Error("Web Audio is not available in this window.");
    ctx = new Ctor();
  }
  if (ctx.state === "suspended") await ctx.resume();
  return ctx;
}

async function decodeFile(decodedPath) {
  const audioContext = await ensureContext();
  const response = await fetch(convertFileSrc(decodedPath));
  if (!response.ok) throw new Error(`could not read the decoded audio (${response.status})`);
  const data = await response.arrayBuffer();
  return audioContext.decodeAudioData(data);
}

function cancelTick() {
  if (raf) cancelAnimationFrame(raf);
  raf = 0;
}

function stopSource() {
  if (!source) return;
  try {
    source.onended = null;
    source.stop();
  } catch {
    // Already stopped.
  }
  try {
    source.disconnect();
  } catch {
    // Node may already be detached.
  }
  source = null;
}

function stopPlayback() {
  cancelTick();
  stopSource();
  editor.playing = false;
  setTransport();
  drawWaveform();
}

function currentPositionMs() {
  if (!editor.playing || !ctx) return editor.trimStartMs;
  const total = editor.trimEndMs;
  return clamp((ctx.currentTime - startedAt) * 1000, editor.trimStartMs, total);
}

async function startPlayback() {
  if (!editor.buffer) {
    toast("Choose an audio or video file first.", "error");
    return;
  }
  const region = trimRegion(editor.trimStartMs, editor.trimEndMs, durationMs());
  const startSec = region.start / 1000;
  const endSec = region.end / 1000;
  const length = endSec - startSec;
  if (length <= 0) {
    toast("Set a trim region longer than zero.", "error");
    return;
  }

  const audioContext = await ensureContext();
  stopPlayback();
  const now = audioContext.currentTime;
  const base = dbToGain(editor.gainDb);

  const gain = audioContext.createGain();
  gain.gain.setValueAtTime(base, now);
  if (editor.fadeIn > 0) {
    gain.gain.setValueAtTime(0, now);
    gain.gain.linearRampToValueAtTime(base, now + Math.min(editor.fadeIn, length));
  }
  if (editor.fadeOut > 0) {
    const fade = Math.min(editor.fadeOut, length);
    gain.gain.setValueAtTime(base, now + length - fade);
    gain.gain.linearRampToValueAtTime(0, now + length);
  }
  gain.connect(audioContext.destination);

  const bufferSource = audioContext.createBufferSource();
  bufferSource.buffer = editor.buffer;
  bufferSource.connect(gain);
  bufferSource.onended = () => {
    if (source !== bufferSource) return;
    cancelTick();
    source = null;
    editor.playing = false;
    setTransport();
    drawWaveform();
  };
  bufferSource.start(now, startSec, length);

  source = bufferSource;
  startedAt = now - startSec;
  editor.playing = true;
  setTransport();
  tick();
}

function tick() {
  if (!editor.playing) return;
  if (refs) {
    refs.position.textContent = `${formatDuration(
      currentPositionMs() / 1000,
    )} / ${formatDuration(editor.trimEndMs / 1000)}`;
  }
  drawWaveform();
  raf = requestAnimationFrame(tick);
}

function togglePlay() {
  if (editor.playing) stopPlayback();
  else void startPlayback();
}

function setTransport() {
  if (!refs) return;
  refs.play.textContent = editor.playing ? "Pause" : "Play";
  refs.position.textContent = `${formatDuration(currentPositionMs() / 1000)} / ${formatDuration(
    editor.trimEndMs / 1000,
  )}`;
}

function drawWaveform() {
  if (!refs) return;
  const canvas = refs.canvas;
  const width = Math.max(1, canvas.clientWidth || canvas.parentElement?.clientWidth || 600);
  const dpr = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * dpr);
  canvas.height = Math.round(CANVAS_HEIGHT * dpr);
  const context = canvas.getContext("2d");
  if (!context) return;
  context.setTransform(dpr, 0, 0, dpr, 0, 0);
  context.clearRect(0, 0, width, CANVAS_HEIGHT);

  const styles = getComputedStyle(document.documentElement);
  const line = styles.getPropertyValue("--line").trim() || "#2a4036";
  const panel = styles.getPropertyValue("--panel-2").trim() || "#192a23";
  const accent = styles.getPropertyValue("--accent").trim() || "#6ee7b7";
  const muted = styles.getPropertyValue("--muted").trim() || "#9bb0a5";

  context.fillStyle = panel;
  context.fillRect(0, 0, width, CANVAS_HEIGHT);
  context.strokeStyle = line;
  context.lineWidth = 1;
  context.beginPath();
  context.moveTo(0, CANVAS_HEIGHT / 2 + 0.5);
  context.lineTo(width, CANVAS_HEIGHT / 2 + 0.5);
  context.stroke();

  const middle = CANVAS_HEIGHT / 2;
  const total = durationMs();

  if (peaks && total > 0) {
    const count = peaks.length;
    const barWidth = width / count;
    context.fillStyle = accent;
    for (let index = 0; index < count; index += 1) {
      const x = index * barWidth;
      const height = Math.max(1, peaks[index] * (CANVAS_HEIGHT - 18));
      context.fillRect(x, middle - height / 2, Math.max(1, barWidth - 1), height);
    }
  } else {
    context.fillStyle = muted;
    context.font = "12px sans-serif";
    context.fillText("Choose a file to see its waveform", 12, middle - 8);
  }

  if (total > 0 && peaks) {
    const startX = (editor.trimStartMs / total) * width;
    const endX = (editor.trimEndMs / total) * width;
    context.fillStyle = panel;
    context.globalAlpha = 0.72;
    context.fillRect(0, 0, startX, CANVAS_HEIGHT);
    context.fillRect(endX, 0, width - endX, CANVAS_HEIGHT);
    context.globalAlpha = 1;
    context.strokeStyle = accent;
    context.lineWidth = 2;
    context.beginPath();
    context.moveTo(startX + 0.5, 0);
    context.lineTo(startX + 0.5, CANVAS_HEIGHT);
    context.moveTo(endX - 0.5, 0);
    context.lineTo(endX - 0.5, CANVAS_HEIGHT);
    context.stroke();
  }

  if (editor.playing && total > 0) {
    const x = (currentPositionMs() / total) * width;
    context.strokeStyle = accent;
    context.lineWidth = 1;
    context.beginPath();
    context.moveTo(x, 0);
    context.lineTo(x, CANVAS_HEIGHT);
    context.stroke();
  }
}

function syncTrimControls() {
  if (!refs) return;
  const total = durationMs();
  const region = trimRegion(editor.trimStartMs, editor.trimEndMs, total);
  editor.trimStartMs = region.start;
  editor.trimEndMs = region.end;
  refs.trimStart.max = String(Math.max(0, Math.round(total)));
  refs.trimEnd.max = String(Math.max(0, Math.round(total)));
  refs.trimStart.value = String(Math.round(editor.trimStartMs));
  refs.trimEnd.value = String(Math.round(editor.trimEndMs));
  refs.trimStartValue.textContent = `${Math.round(editor.trimStartMs)} ms`;
  refs.trimEndValue.textContent = `${Math.round(editor.trimEndMs)} ms`;
  refs.fadeIn.max = String(Math.max(0, total / 1000));
  refs.fadeOut.max = String(Math.max(0, total / 1000));
  refs.fadeIn.value = String(editor.fadeIn);
  refs.fadeOut.value = String(editor.fadeOut);
  refs.fadeValue.textContent = `${editor.fadeIn.toFixed(2)} s`;
  refs.fadeOutValue.textContent = `${editor.fadeOut.toFixed(2)} s`;
  refs.gain.value = String(editor.gainDb);
  refs.gainValue.textContent = `${editor.gainDb > 0 ? "+" : ""}${editor.gainDb.toFixed(1)} dB`;
  refs.export.disabled = !editor.decodedPath;
  setTransport();
}

function setSourceLabel() {
  if (!refs) return;
  refs.fileValue.textContent = editor.name || "No file selected";
  refs.fileValue.title = editor.sourcePath || "";
}

async function importFile(path) {
  if (!path) return false;
  stopPlayback();
  const current = importGuard.begin();
  resetEditorForFile(editor, path, baseName(path));
  peaks = null;
  if (refs) refs.nameInput.value = "";
  setSourceLabel();
  syncTrimControls();
  drawWaveform();

  let decoded;
  try {
    decoded = await invoke("prepare_audio", { path });
  } catch (error) {
    if (current()) toast(`${editor.name}: ${String(error)}`, "error");
    return false;
  }
  if (!current()) return false;
  editor.decodedPath = decoded;

  let buffer;
  try {
    buffer = await decodeFile(decoded);
  } catch (error) {
    if (current()) toast(`${editor.name}: ${String(error)}`, "error");
    return false;
  }
  if (!current()) return false;
  editor.buffer = buffer;
  const total = durationMs();
  editor.trimStartMs = 0;
  editor.trimEndMs = total;
  peaks = monoPeaks(editor.buffer, 900);
  syncTrimControls();
  drawWaveform();
  return true;
}

async function chooseFile() {
  let selected;
  try {
    selected = await open({
      multiple: false,
      filters: [{ name: "Audio or video", extensions: AUDIO_EXTENSIONS }],
    });
  } catch (error) {
    toast(String(error), "error");
    return;
  }
  if (!selected || Array.isArray(selected)) return;
  await importFile(selected);
}

async function exportEdit() {
  if (!editor.decodedPath) {
    toast("Choose a file first.", "error");
    return;
  }
  const region = trimRegion(editor.trimStartMs, editor.trimEndMs, durationMs());
  if (region.end - region.start < 1) {
    toast("The trim region is empty.", "error");
    return;
  }
  let outputPath;
  try {
    outputPath = await save({
      defaultPath: `${(editor.name || "edit").replace(/\.[^.]+$/, "")}-edit.wav`,
      filters: [{ name: "WAV", extensions: ["wav"] }],
    });
  } catch (error) {
    toast(String(error), "error");
    return;
  }
  if (!outputPath) return;

  state.activeJobs += 1;
  try {
    await invoke("render_editor", {
      sourcePath: editor.decodedPath,
      outputPath,
      trimStart: region.start / 1000,
      trimEnd: region.end / 1000,
      fadeIn: editor.fadeIn,
      fadeOut: editor.fadeOut,
      gainDb: editor.gainDb,
    });
    toast("Edit exported.", "success");
  } catch (error) {
    toast(String(error), "error");
  } finally {
    state.activeJobs = Math.max(0, state.activeJobs - 1);
  }
}

function saveEditProject() {
  if (!refs || !editor.sourcePath) {
    toast("Choose a file before saving a project.", "error");
    return;
  }
  const fallback = editor.projectName || `Edit ${editor.name || new Date().toLocaleString()}`;
  const name = (refs.nameInput.value || "").trim() || fallback;
  const project = saveProject({
    id: editor.projectId,
    kind: "editor",
    name,
    data: {
      sourcePath: editor.sourcePath,
      trimStartMs: editor.trimStartMs,
      trimEndMs: editor.trimEndMs,
      fadeIn: editor.fadeIn,
      fadeOut: editor.fadeOut,
      gainDb: editor.gainDb,
    },
  });
  editor.projectId = project.id;
  editor.projectName = project.name;
  refs.nameInput.value = project.name;
  toast(`Saved “${project.name}”.`, "success");
}

async function loadProject(project) {
  stopPlayback();
  const data = project.data ?? {};
  if (!data.sourcePath) {
    toast("This project has no source file.", "error");
    return;
  }
  // importFile resets the trim/fade values and project identity, so apply the
  // saved settings after a successful, still-current import.
  const loaded = await importFile(data.sourcePath);
  if (!loaded || !editor.buffer) return;
  const region = trimRegion(
    Math.max(0, Number(data.trimStartMs) || 0),
    Number(data.trimEndMs) || durationMs(),
    durationMs(),
  );
  editor.trimStartMs = region.start;
  editor.trimEndMs = region.end;
  editor.fadeIn = Math.max(0, Number(data.fadeIn) || 0);
  editor.fadeOut = Math.max(0, Number(data.fadeOut) || 0);
  editor.gainDb = clamp(data.gainDb ?? 0, GAIN_MIN, GAIN_MAX);
  editor.projectId = project.id;
  editor.projectName = project.name;
  if (refs) refs.nameInput.value = project.name;
  syncTrimControls();
  drawWaveform();
}

function slider({ min, max, step, value, label, onInput }) {
  const input = h("input", {
    type: "range",
    min: String(min),
    max: String(max),
    step: String(step),
    value: String(value),
    "aria-label": label,
  });
  input.value = String(value);
  input.addEventListener("input", () => onInput(Number(input.value)));
  return input;
}

function build() {
  const root = h("section", { class: "view-editor editor-page" });

  const nameInput = h("input", {
    type: "text",
    class: "mixer-name",
    placeholder: "Project name",
    "aria-label": "Project name",
    value: editor.projectName,
  });
  nameInput.value = editor.projectName;

  const fileValue = h("span", { class: "studio-value" }, "No file selected");
  const chooseButton = button("Choose file", "secondary", () => void chooseFile());
  const saveButton = button("Save project", "secondary", saveEditProject);
  const exportButton = button("Export WAV", "secondary", () => void exportEdit());
  exportButton.disabled = true;

  const canvas = h("canvas", { class: "editor-canvas", "aria-label": "Waveform and trim region" });
  const trimStartValue = h("span", { class: "editor-value" }, "0 ms");
  const trimEndValue = h("span", { class: "editor-value" }, "0 ms");
  const fadeValue = h("span", { class: "editor-value" }, "0.00 s");
  const fadeOutValue = h("span", { class: "editor-value" }, "0.00 s");
  const gainValue = h("span", { class: "editor-value" }, "0.0 dB");

  const trimStart = slider({
    min: 0,
    max: 1,
    step: 1,
    value: 0,
    label: "Trim start",
    onInput: (value) => {
      const region = trimRegion(value, editor.trimEndMs, durationMs());
      editor.trimStartMs = region.start;
      editor.trimEndMs = region.end;
      if (editor.playing) stopPlayback();
      syncTrimControls();
      drawWaveform();
    },
  });
  const trimEnd = slider({
    min: 0,
    max: 1,
    step: 1,
    value: 0,
    label: "Trim end",
    onInput: (value) => {
      const region = trimRegion(editor.trimStartMs, value, durationMs());
      editor.trimStartMs = region.start;
      editor.trimEndMs = region.end;
      if (editor.playing) stopPlayback();
      syncTrimControls();
      drawWaveform();
    },
  });
  const fadeIn = h("input", {
    type: "number",
    min: "0",
    step: "0.05",
    value: String(editor.fadeIn),
    "aria-label": "Fade in seconds",
  });
  fadeIn.value = String(editor.fadeIn);
  fadeIn.addEventListener("change", () => {
    editor.fadeIn = Math.max(0, Number(fadeIn.value) || 0);
    fadeIn.value = String(editor.fadeIn);
    syncTrimControls();
  });
  const fadeOut = h("input", {
    type: "number",
    min: "0",
    step: "0.05",
    value: String(editor.fadeOut),
    "aria-label": "Fade out seconds",
  });
  fadeOut.value = String(editor.fadeOut);
  fadeOut.addEventListener("change", () => {
    editor.fadeOut = Math.max(0, Number(fadeOut.value) || 0);
    fadeOut.value = String(editor.fadeOut);
    syncTrimControls();
  });
  const gain = slider({
    min: GAIN_MIN,
    max: GAIN_MAX,
    step: 0.5,
    value: editor.gainDb,
    label: "Gain",
    onInput: (value) => {
      editor.gainDb = clamp(value, GAIN_MIN, GAIN_MAX);
      syncTrimControls();
    },
  });

  const play = button("Play", "primary", togglePlay);
  const stop = button("Stop", "secondary", stopPlayback);
  const position = h("span", { class: "transport-time" }, "0:00.00 / 0:00.00");

  root.append(
    h(
      "header",
      { class: "view-head" },
      h("p", { class: "eyebrow" }, "Single track"),
      h("h2", {}, "Editor"),
      h(
        "p",
        { class: "muted" },
        "Trim a file, shape fades, adjust gain, preview the region, then export a WAV.",
      ),
    ),
    h(
      "div",
      { class: "mixer-bar" },
      nameInput,
      h("div", { class: "editor-source" }, fileValue, chooseButton),
      saveButton,
      exportButton,
    ),
    h(
      "section",
      { class: "panel editor-panel" },
      h("div", { class: "editor-canvas-wrap" }, canvas),
      h(
        "div",
        { class: "transport editor-transport" },
        h("div", { class: "transport-buttons" }, play, stop),
        position,
      ),
      h(
        "div",
        { class: "editor-controls" },
        h(
          "label",
          { class: "editor-field" },
          h("span", {}, "Trim start"),
          trimStart,
          trimStartValue,
        ),
        h(
          "label",
          { class: "editor-field" },
          h("span", {}, "Trim end"),
          trimEnd,
          trimEndValue,
        ),
        h(
          "label",
          { class: "editor-field" },
          h("span", {}, "Fade in"),
          fadeIn,
          fadeValue,
        ),
        h(
          "label",
          { class: "editor-field" },
          h("span", {}, "Fade out"),
          fadeOut,
          fadeOutValue,
        ),
        h(
          "label",
          { class: "editor-field editor-gain" },
          h("span", {}, "Gain"),
          gain,
          gainValue,
        ),
      ),
    ),
  );

  refs = {
    root,
    nameInput,
    fileValue,
    chooseButton,
    export: exportButton,
    canvas,
    trimStart,
    trimEnd,
    trimStartValue,
    trimEndValue,
    fadeIn,
    fadeOut,
    fadeValue,
    fadeOutValue,
    gain,
    gainValue,
    play,
    stop,
    position,
  };
  return root;
}

export function render(container, appState) {
  activeState = appState;
  const pending = appState.pendingProject?.kind === "editor" ? appState.pendingProject : null;
  if (pending) appState.pendingProject = null;

  if (!refs || !container.contains(refs.root)) {
    container.replaceChildren(build());
    setSourceLabel();
    syncTrimControls();
    drawWaveform();
    if (typeof ResizeObserver === "function") {
      if (refs.resizeObserver) refs.resizeObserver.disconnect();
      refs.resizeObserver = new ResizeObserver(() => drawWaveform());
      refs.resizeObserver.observe(refs.canvas.parentElement ?? refs.canvas);
    }
    window.addEventListener("resize", drawWaveform);
  }
  if (pending) void loadProject(pending);
}

export function unmount() {
  cancelTick();
  stopSource();
  editor.playing = false;
  if (refs?.resizeObserver) {
    refs.resizeObserver.disconnect();
    refs.resizeObserver = null;
  }
  window.removeEventListener("resize", drawWaveform);
}

export function dispose() {
  unmount();
}

export function debugState() {
  return {
    hasBuffer: Boolean(editor.buffer),
    trimStartMs: editor.trimStartMs,
    trimEndMs: editor.trimEndMs,
    fadeIn: editor.fadeIn,
    fadeOut: editor.fadeOut,
    gainDb: editor.gainDb,
    playing: editor.playing,
  };
}
