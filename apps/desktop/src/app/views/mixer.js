import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

import {
  buildMixExportStems,
  clamp,
  dbToGain,
  effectiveMute,
  formatDuration,
  MIX_GAIN_MAX,
  MIX_GAIN_MIN,
  MIX_OFFSET_MAX,
  MIX_OFFSET_MIN,
  MIX_PAN_MAX,
  MIX_PAN_MIN,
  mixDurationSeconds,
} from "../audio.js";
import { button, h, toast } from "../dom.js";
import { baseName } from "../format.js";
import { saveProject } from "../projects.js";
import { state } from "../state.js";

const AUDIO_EXTENSIONS = ["wav", "flac", "mp3", "m4a", "aac", "mp4", "mkv", "mov", "webm"];
const MAX_STEMS = 8;

function emptyMix() {
  return {
    projectId: null,
    projectName: "",
    masterGainDb: 0,
    loop: false,
    loopStartMs: 0,
    loopEndMs: 0,
    stems: [],
  };
}

const mix = emptyMix();
const playback = { playing: false, startedAt: 0, positionMs: 0, raf: 0 };

let ctx = null;
let masterGain = null;
let entries = [];
let refs = null;
let activeState = null;
let stemSeq = 0;

function newStemId() {
  stemSeq += 1;
  return `stem-${Date.now().toString(36)}-${stemSeq}`;
}

async function ensureContext() {
  if (!ctx) {
    const Ctor = window.AudioContext || window.webkitAudioContext;
    if (!Ctor) throw new Error("Web Audio is not available in this window.");
    ctx = new Ctor();
    masterGain = ctx.createGain();
    masterGain.gain.value = dbToGain(mix.masterGainDb);
    masterGain.connect(ctx.destination);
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

function durationSeconds() {
  return mixDurationSeconds(mix.stems);
}

function anySolo() {
  return mix.stems.some((stem) => stem.solo);
}

function stopSources() {
  for (const entry of entries) {
    try {
      entry.source.stop();
    } catch {
      // Already stopped.
    }
    try {
      entry.source.disconnect();
      entry.gain.disconnect();
      entry.panner?.disconnect();
    } catch {
      // Nodes may already be detached.
    }
  }
  entries = [];
}

function cancelTick() {
  if (playback.raf) cancelAnimationFrame(playback.raf);
  playback.raf = 0;
}

function currentPositionMs() {
  if (!playback.playing || !ctx) return playback.positionMs;
  const total = durationSeconds() * 1000;
  return clamp((ctx.currentTime - playback.startedAt) * 1000, 0, total);
}

function loopRegion() {
  const totalMs = durationSeconds() * 1000;
  const start = clamp(mix.loopStartMs, 0, totalMs);
  const end = mix.loopEndMs > start ? clamp(mix.loopEndMs, 0, totalMs) : totalMs;
  return { start, end: Math.max(start + 1, end), totalMs };
}

async function startPlayback(fromMs = 0) {
  cancelTick();
  const total = durationSeconds();
  if (!total) {
    toast("Add at least one file before playing.", "error");
    return;
  }
  if (mix.stems.every((stem) => !stem.buffer)) {
    toast("Stems are still decoding.", "info");
    return;
  }

  const audioContext = await ensureContext();
  stopSources();

  const { start: loopStart, end: loopEnd } = loopRegion();
  let positionMs = clamp(fromMs, 0, total * 1000);
  if (mix.loop && positionMs >= loopEnd - 1) positionMs = loopStart;
  const fromSec = positionMs / 1000;

  const soloing = anySolo();
  for (const stem of mix.stems) {
    if (!stem.buffer || effectiveMute(stem, soloing)) continue;
    const stemStart = stem.offsetMs / 1000;
    const offset = Math.max(0, fromSec - stemStart);
    if (offset >= stem.buffer.duration) continue;

    const source = audioContext.createBufferSource();
    source.buffer = stem.buffer;
    const gain = audioContext.createGain();
    gain.gain.value = dbToGain(stem.gainDb);
    let tail = gain;
    let panner = null;
    if (typeof audioContext.createStereoPanner === "function") {
      panner = audioContext.createStereoPanner();
      panner.pan.value = clamp(stem.pan, MIX_PAN_MIN, MIX_PAN_MAX);
      gain.connect(panner);
      tail = panner;
    }
    tail.connect(masterGain);
    source.connect(gain);

    const when = audioContext.currentTime + Math.max(0, stemStart - fromSec);
    source.start(when, offset);
    entries.push({ source, gain, panner, stem });
  }

  playback.startedAt = audioContext.currentTime - fromSec;
  playback.positionMs = positionMs;
  playback.playing = true;
  tick();
  updateTransport();
}

function tick() {
  if (!playback.playing) return;
  const positionMs = currentPositionMs();
  playback.positionMs = positionMs;
  if (refs) {
    refs.time.textContent = `${formatDuration(positionMs / 1000)} / ${formatDuration(
      durationSeconds(),
    )}`;
    if (!playback.dragging && refs.seek) {
      refs.seek.value = String(Math.round(positionMs));
    }
  }

  if (mix.loop) {
    const region = loopRegion();
    if (positionMs >= region.end) {
      void startPlayback(region.start);
      return;
    }
  } else if (positionMs >= durationSeconds() * 1000) {
    stopPlayback();
    return;
  }
  playback.raf = requestAnimationFrame(tick);
}

function stopPlayback() {
  cancelTick();
  playback.playing = false;
  playback.positionMs = 0;
  stopSources();
  updateTransport();
}

function pausePlayback() {
  const position = currentPositionMs();
  cancelTick();
  playback.playing = false;
  playback.positionMs = position;
  stopSources();
  updateTransport();
}

function togglePlay() {
  if (playback.playing) pausePlayback();
  else void startPlayback(playback.positionMs);
}

function applyLiveControls() {
  const soloing = anySolo();
  for (const entry of entries) {
    const silent = effectiveMute(entry.stem, soloing);
    entry.gain.gain.value = silent ? 0 : dbToGain(entry.stem.gainDb);
    if (entry.panner) entry.panner.pan.value = clamp(entry.stem.pan, MIX_PAN_MIN, MIX_PAN_MAX);
  }
  if (masterGain) masterGain.gain.value = dbToGain(mix.masterGainDb);
  if (refs) {
    refs.master.valueLabel.textContent = `${mix.masterGainDb > 0 ? "+" : ""}${mix.masterGainDb.toFixed(1)} dB`;
  }
}

function restartIfPlaying() {
  if (playback.playing) {
    const position = currentPositionMs();
    void startPlayback(position);
  }
}

function addStemRow(stem) {
  const gainValue = h("span", { class: "mixer-value" }, `${stem.gainDb.toFixed(1)} dB`);
  const panValue = h("span", { class: "mixer-value" }, stem.pan.toFixed(2));
  const gain = h("input", {
    type: "range",
    min: String(MIX_GAIN_MIN),
    max: String(MIX_GAIN_MAX),
    step: "0.5",
    value: String(stem.gainDb),
    "aria-label": `${stem.name} gain`,
  });
  gain.value = String(stem.gainDb);
  gain.addEventListener("input", () => {
    stem.gainDb = clamp(Number(gain.value), MIX_GAIN_MIN, MIX_GAIN_MAX);
    gainValue.textContent = `${stem.gainDb.toFixed(1)} dB`;
    applyLiveControls();
  });

  const pan = h("input", {
    type: "range",
    min: String(MIX_PAN_MIN),
    max: String(MIX_PAN_MAX),
    step: "0.05",
    value: String(stem.pan),
    "aria-label": `${stem.name} pan`,
  });
  pan.value = String(stem.pan);
  pan.addEventListener("input", () => {
    stem.pan = clamp(Number(pan.value), MIX_PAN_MIN, MIX_PAN_MAX);
    panValue.textContent = stem.pan.toFixed(2);
    applyLiveControls();
  });

  const mute = h("input", { type: "checkbox", "aria-label": `${stem.name} mute` });
  mute.checked = stem.mute;
  mute.addEventListener("change", () => {
    stem.mute = mute.checked;
    applyLiveControls();
  });

  const solo = h("input", { type: "checkbox", "aria-label": `${stem.name} solo` });
  solo.checked = stem.solo;
  solo.addEventListener("change", () => {
    stem.solo = solo.checked;
    applyLiveControls();
  });

  const offset = h("input", {
    type: "number",
    min: String(MIX_OFFSET_MIN),
    max: String(MIX_OFFSET_MAX),
    step: "10",
    value: String(stem.offsetMs),
    "aria-label": `${stem.name} offset in milliseconds`,
  });
  offset.value = String(stem.offsetMs);
  offset.addEventListener("change", () => {
    stem.offsetMs = clamp(Number(offset.value) || 0, MIX_OFFSET_MIN, MIX_OFFSET_MAX);
    offset.value = String(stem.offsetMs);
    restartIfPlaying();
    updateTransport();
  });

  const status = stem.error
    ? h("span", { class: "stem-state danger-text" }, "Failed")
    : stem.loading
      ? h("span", { class: "stem-state" }, "Decoding…")
      : h("span", { class: "stem-state muted" }, formatDuration(stem.buffer?.duration ?? 0));

  return h(
    "div",
    { class: "mixer-stem", dataset: { stemId: stem.id } },
    h(
      "div",
      { class: "mixer-stem-title" },
      h("strong", { title: stem.name }, stem.name),
      status,
    ),
    h("label", { class: "mixer-control" }, h("span", {}, "Gain"), gain, gainValue),
    h("label", { class: "mixer-control" }, h("span", {}, "Pan"), pan, panValue),
    h("label", { class: "stem-toggle" }, mute, "Mute"),
    h("label", { class: "stem-toggle" }, solo, "Solo"),
    h(
      "label",
      { class: "mixer-control mixer-offset" },
      h("span", {}, "Offset"),
      offset,
      h("span", { class: "mixer-value muted" }, "ms"),
    ),
    button("Remove", "ghost danger-text", () => removeStem(stem)),
  );
}

function renderStems() {
  if (!refs) return;
  if (!mix.stems.length) {
    refs.stemList.replaceChildren(
      h(
        "div",
        { class: "mixer-empty" },
        h("p", { class: "muted" }, `Add 2–${MAX_STEMS} audio or video files to build a mix.`),
        h(
          "p",
          { class: "muted small" },
          "Each file is decoded to 48 kHz stereo, then played on one transport clock.",
        ),
        button("Add stems", "primary", () => void addFiles()),
      ),
    );
    return;
  }
  refs.stemList.replaceChildren(...mix.stems.map(addStemRow));
}

function updateTransport() {
  if (!refs) return;
  const totalMs = durationSeconds() * 1000;
  refs.seek.max = String(Math.max(1, Math.round(totalMs)));
  if (!playback.dragging) refs.seek.value = String(Math.round(playback.positionMs));
  refs.time.textContent = `${formatDuration(playback.positionMs / 1000)} / ${formatDuration(
    totalMs / 1000,
  )}`;
  refs.playPause.textContent = playback.playing ? "Pause" : "Play";
  refs.loopStart.max = String(Math.max(0, Math.round(totalMs)));
  refs.loopEnd.max = String(Math.max(0, Math.round(totalMs)));
  refs.loopStart.disabled = !mix.loop;
  refs.loopEnd.disabled = !mix.loop;
  refs.export.disabled = !mix.stems.some((stem) => stem.decodedPath);
  refs.master.value = String(mix.masterGainDb);
  refs.master.valueLabel.textContent = `${mix.masterGainDb > 0 ? "+" : ""}${mix.masterGainDb.toFixed(1)} dB`;
  refs.count.textContent = `${mix.stems.length} / ${MAX_STEMS} stems`;
}

async function addFiles() {
  if (mix.stems.length >= MAX_STEMS) {
    toast(`The mixer holds up to ${MAX_STEMS} stems. Remove one first.`, "error");
    return;
  }
  let selected;
  try {
    selected = await open({
      multiple: true,
      filters: [{ name: "Audio or video", extensions: AUDIO_EXTENSIONS }],
    });
  } catch (error) {
    toast(String(error), "error");
    return;
  }
  const paths = (Array.isArray(selected) ? selected : selected ? [selected] : []).filter(Boolean);
  if (!paths.length) return;
  const room = MAX_STEMS - mix.stems.length;
  if (paths.length > room) {
    toast(`Only ${room} more stem${room === 1 ? "" : "s"} fit in the mixer.`, "error");
  }
  for (const path of paths.slice(0, room)) {
    await importStem(path);
  }
}

async function importStem(sourcePath, overrides = {}) {
  if (mix.stems.length >= MAX_STEMS) return;
  const stem = {
    id: newStemId(),
    sourcePath,
    name: overrides.name || baseName(sourcePath),
    decodedPath: null,
    buffer: null,
    gainDb: clamp(overrides.gainDb ?? 0, MIX_GAIN_MIN, MIX_GAIN_MAX),
    pan: clamp(overrides.pan ?? 0, MIX_PAN_MIN, MIX_PAN_MAX),
    mute: Boolean(overrides.mute),
    solo: Boolean(overrides.solo),
    offsetMs: clamp(overrides.offsetMs ?? 0, MIX_OFFSET_MIN, MIX_OFFSET_MAX),
    loading: true,
    error: null,
  };
  mix.stems.push(stem);
  renderStems();
  updateTransport();

  try {
    const decoded = await invoke("prepare_audio", { path: sourcePath });
    if (!mix.stems.includes(stem)) return;
    stem.decodedPath = decoded;
    stem.buffer = await decodeFile(decoded);
    stem.loading = false;
  } catch (error) {
    stem.error = String(error);
    stem.loading = false;
    toast(`${stem.name}: ${String(error)}`, "error");
  }
  renderStems();
  updateTransport();
}

function removeStem(stem) {
  const index = mix.stems.indexOf(stem);
  if (index < 0) return;
  stopSources();
  playback.playing = false;
  cancelTick();
  mix.stems.splice(index, 1);
  renderStems();
  updateTransport();
}

async function exportMix() {
  const stems = buildMixExportStems(mix.stems, anySolo());
  if (!stems.length) {
    toast("Add at least one audible stem before exporting.", "error");
    return;
  }

  let outputPath;
  try {
    outputPath = await save({
      defaultPath: `${mix.projectName || "mix"}.wav`,
      filters: [{ name: "WAV", extensions: ["wav"] }],
    });
  } catch (error) {
    toast(String(error), "error");
    return;
  }
  if (!outputPath) return;

  state.activeJobs += 1;
  try {
    await invoke("render_mix", {
      stems,
      masterGainDb: mix.masterGainDb,
      outputPath,
    });
    toast("Mix exported.", "success");
  } catch (error) {
    toast(String(error), "error");
  } finally {
    state.activeJobs = Math.max(0, state.activeJobs - 1);
  }
}

function saveMixProject() {
  if (!refs) return;
  const fallback = mix.projectName || `Mix ${new Date().toLocaleString()}`;
  const name = (refs.nameInput.value || "").trim() || fallback;
  const project = saveProject({
    id: mix.projectId,
    kind: "mixer",
    name,
    data: {
      masterGainDb: mix.masterGainDb,
      loop: mix.loop,
      loopStartMs: mix.loopStartMs,
      loopEndMs: mix.loopEndMs,
      stems: mix.stems.map((stem) => ({
        sourcePath: stem.sourcePath,
        name: stem.name,
        gainDb: stem.gainDb,
        pan: stem.pan,
        mute: stem.mute,
        solo: stem.solo,
        offsetMs: stem.offsetMs,
      })),
    },
  });
  mix.projectId = project.id;
  mix.projectName = project.name;
  refs.nameInput.value = project.name;
  toast(`Saved “${project.name}”.`, "success");
}

async function loadProject(project) {
  stopPlayback();
  stopSources();
  mix.stems = [];
  mix.projectId = project.id;
  mix.projectName = project.name;
  const data = project.data ?? {};
  mix.masterGainDb = clamp(data.masterGainDb ?? 0, MIX_GAIN_MIN, MIX_GAIN_MAX);
  mix.loop = Boolean(data.loop);
  mix.loopStartMs = Math.max(0, Number(data.loopStartMs) || 0);
  mix.loopEndMs = Math.max(0, Number(data.loopEndMs) || 0);
  if (refs) {
    refs.nameInput.value = project.name;
    refs.loop.checked = mix.loop;
    refs.loopStart.value = String(Math.round(mix.loopStartMs));
    refs.loopEnd.value = String(Math.round(mix.loopEndMs));
    refs.master.value = String(mix.masterGainDb);
  }
  renderStems();
  updateTransport();
  for (const spec of (data.stems ?? []).slice(0, MAX_STEMS)) {
    if (!spec || !spec.sourcePath) continue;
    await importStem(spec.sourcePath, spec);
  }
  updateTransport();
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
  const root = h("section", { class: "view-mixer mixer-page" });

  const nameInput = h("input", {
    type: "text",
    class: "mixer-name",
    placeholder: "Project name",
    "aria-label": "Project name",
    value: mix.projectName,
  });
  nameInput.value = mix.projectName;
  const count = h("span", { class: "muted tiny" }, "");
  const addButton = button("Add stems", "primary", () => void addFiles());
  const saveButton = button("Save project", "secondary", saveMixProject);
  const exportButton = button("Export WAV", "secondary", () => void exportMix());
  exportButton.disabled = true;

  const playPause = button("Play", "primary", togglePlay);
  const stop = button("Stop", "secondary", () => stopPlayback());
  const time = h("span", { class: "transport-time" }, "0:00.00 / 0:00.00");
  const seek = slider({
    min: 0,
    max: 1,
    step: 1,
    value: 0,
    label: "Playback position",
    onInput: (value) => {
      playback.positionMs = value;
      updateTransport();
      restartIfPlaying();
    },
  });
  seek.className = "transport-seek";
  seek.addEventListener("pointerdown", () => {
    playback.dragging = true;
  });
  const endDrag = () => {
    if (!playback.dragging) return;
    playback.dragging = false;
    if (playback.playing) void startPlayback(playback.positionMs);
  };
  seek.addEventListener("pointerup", endDrag);
  seek.addEventListener("pointercancel", endDrag);
  seek.addEventListener("change", () => {
    playback.dragging = false;
    if (playback.playing) void startPlayback(playback.positionMs);
  });

  const loop = h("input", { type: "checkbox", "aria-label": "Loop the mix" });
  loop.checked = mix.loop;
  loop.addEventListener("change", () => {
    mix.loop = loop.checked;
    updateTransport();
  });
  const loopStart = h("input", {
    type: "number",
    min: "0",
    step: "10",
    value: String(Math.round(mix.loopStartMs)),
    "aria-label": "Loop start in milliseconds",
  });
  loopStart.value = String(Math.round(mix.loopStartMs));
  loopStart.addEventListener("change", () => {
    mix.loopStartMs = Math.max(0, Number(loopStart.value) || 0);
    loopStart.value = String(Math.round(mix.loopStartMs));
    updateTransport();
  });
  const loopEnd = h("input", {
    type: "number",
    min: "0",
    step: "10",
    value: String(Math.round(mix.loopEndMs)),
    "aria-label": "Loop end in milliseconds",
  });
  loopEnd.value = String(Math.round(mix.loopEndMs));
  loopEnd.addEventListener("change", () => {
    mix.loopEndMs = Math.max(0, Number(loopEnd.value) || 0);
    loopEnd.value = String(Math.round(mix.loopEndMs));
    updateTransport();
  });

  const masterValue = h("span", { class: "mixer-value" }, "0.0 dB");
  const master = slider({
    min: MIX_GAIN_MIN,
    max: MIX_GAIN_MAX,
    step: 0.5,
    value: mix.masterGainDb,
    label: "Master gain",
    onInput: (value) => {
      mix.masterGainDb = clamp(value, MIX_GAIN_MIN, MIX_GAIN_MAX);
      applyLiveControls();
    },
  });
  master.valueLabel = masterValue;

  const stemList = h("div", { class: "mixer-stems" });

  root.append(
    h(
      "header",
      { class: "view-head" },
      h("p", { class: "eyebrow" }, "Multi-track"),
      h("h2", {}, "Mixer"),
      h(
        "p",
        { class: "muted" },
        "Layer up to eight stems with gain, pan, mute, solo, and nudges, then export a WAV.",
      ),
    ),
    h(
      "div",
      { class: "mixer-bar" },
      nameInput,
      addButton,
      saveButton,
      exportButton,
      count,
    ),
    h(
      "section",
      { class: "transport", "aria-label": "Transport" },
      h("div", { class: "transport-buttons" }, playPause, stop),
      seek,
      time,
      h(
        "div",
        { class: "transport-group" },
        h("label", { class: "stem-toggle" }, loop, "Loop"),
        h("span", {}, "In"),
        loopStart,
        h("span", {}, "Out"),
        loopEnd,
      ),
      h(
        "label",
        { class: "transport-group transport-master" },
        h("span", {}, "Master"),
        master,
        masterValue,
      ),
    ),
    h(
      "section",
      { class: "mixer-stem-section" },
      h(
        "div",
        { class: "section-head" },
        h("h3", {}, "Stems"),
        h("span", { class: "muted small" }, "Files are decoded on import; source paths are saved."),
      ),
      stemList,
    ),
  );

  refs = {
    root,
    nameInput,
    addButton,
    saveButton,
    export: exportButton,
    count,
    playPause,
    stop,
    seek,
    time,
    loop,
    loopStart,
    loopEnd,
    master,
    stemList,
  };
  return root;
}

export function render(container, appState) {
  activeState = appState;
  const pending = appState.pendingProject?.kind === "mixer" ? appState.pendingProject : null;
  if (pending) appState.pendingProject = null;

  if (!refs || !container.contains(refs.root)) {
    container.replaceChildren(build());
    renderStems();
    updateTransport();
  }
  if (pending) void loadProject(pending);
}

export function unmount() {
  cancelTick();
  playback.playing = false;
  playback.positionMs = 0;
  stopSources();
}

export function dispose() {
  unmount();
}

// Exposed for debugging and lightweight state tests.
export function debugState() {
  return {
    stems: mix.stems.length,
    loop: mix.loop,
    masterGainDb: mix.masterGainDb,
    playing: playback.playing,
  };
}
