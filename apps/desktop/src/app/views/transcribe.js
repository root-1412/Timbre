import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";

import { AUDIO_EXTENSIONS } from "../audio.js";
import { button, h, toast } from "../dom.js";
import { baseName } from "../format.js";
import { setTab } from "../router.js";
import {
  formatTimestamp,
  languageLabel,
  plainText,
  segmentsOf,
  toSrt,
  toVtt,
} from "../transcript.js";

const LANGUAGES = [
  { id: "auto", label: "Auto detect" },
  { id: "ar", label: "Arabic" },
  { id: "en", label: "English" },
];

// The installed select must only offer models the Cohere/CrispASR runtime can
// load. Older Whisper GGML files are still transcription models in the store,
// but handing one to this backend is a guaranteed failure.
const TRANSCRIPTION_ENGINES = new Set(["cohere"]);

let activeState = null;
let refs = null;
let progressListening = false;
let lastRenderedResult = null;

export function transcriptionModels(appState) {
  return (appState?.installed ?? []).filter(
    (model) => model.task === "transcription" && TRANSCRIPTION_ENGINES.has(model.engine),
  );
}

function exportStem() {
  const name = baseName(activeState?.transcribe?.inputPath ?? "");
  const stem = name.replace(/\.[^.]+$/, "");
  return stem || "transcript";
}

function build() {
  lastRenderedResult = null;
  const root = h("section", { class: "view-transcribe" });

  const fileValue = h("output", { class: "transcribe-value", id: "transcribe-file" }, "No file selected");
  const chooseButton = button("Choose file", "secondary", pickTranscribeFile);
  const modelSelect = h("select", {
    class: "transcribe-select",
    id: "transcribe-model",
    "aria-label": "Transcription model",
  });
  const modelNote = h("p", { class: "muted tiny transcribe-note" }, "Install a transcription model in Models.");
  const goModels = button("Install a model", "secondary", () => setTab("models"));
  const languageSelect = h("select", {
    class: "transcribe-select",
    id: "transcribe-language",
    "aria-label": "Transcript language",
  });
  for (const language of LANGUAGES) {
    languageSelect.append(h("option", { value: language.id }, language.label));
  }
  const runButton = button("Transcribe", "primary", runTranscription);
  const status = h("p", { class: "transcribe-status muted" }, "Choose a file");
  const progressFill = h("div", { class: "transcribe-fill" });
  const progressTrack = h("div", { class: "transcribe-track hidden" }, progressFill);
  const result = h("div", { class: "transcribe-result hidden" });

  root.append(
    h(
      "header",
      { class: "view-head" },
      h("p", { class: "eyebrow" }, "Speech to text"),
      h("h2", {}, "Transcribe"),
      h("p", { class: "muted" }, "Speech to text, local and private."),
    ),
    h(
      "section",
      { class: "panel transcribe-grid" },
      h(
        "div",
        { class: "transcribe-field" },
        h("label", { for: "transcribe-file" }, "Source file"),
        h("div", { class: "transcribe-value-row" }, fileValue, chooseButton),
      ),
      h(
        "div",
        { class: "transcribe-field" },
        h("label", { for: "transcribe-model" }, "Model"),
        modelSelect,
        modelNote,
        goModels,
      ),
      h(
        "div",
        { class: "transcribe-field" },
        h("label", { for: "transcribe-language" }, "Language"),
        languageSelect,
      ),
      h(
        "div",
        { class: "transcribe-actions" },
        runButton,
        h("div", { class: "transcribe-progress" }, status, progressTrack),
      ),
      result,
    ),
  );

  refs = {
    root,
    fileValue,
    chooseButton,
    modelSelect,
    modelNote,
    goModels,
    languageSelect,
    runButton,
    status,
    progressTrack,
    progressFill,
    result,
  };
  return root;
}

/**
 * Update the status line and the progress bar.
 *
 * The backend reports stage markers (`0.05`, `0.15`) rather than a real
 * percentage, so the bar is indeterminate while the run is in flight instead
 * of freezing at a number that means nothing.
 */
function updateStatus() {
  const transcribe = activeState.transcribe;
  refs.fileValue.textContent = transcribe.inputName || "No file selected";
  refs.runButton.disabled = transcribe.running || !transcribe.inputPath || !transcribe.modelId;

  if (transcribe.running) {
    refs.status.textContent = transcribe.stage || "Working…";
  } else if (transcribe.result) {
    const count = segmentsOf(transcribe.result).length;
    refs.status.textContent = count ? `Done · ${count} segment${count === 1 ? "" : "s"}` : "Done";
  } else if (transcribe.stage === "Failed") {
    refs.status.textContent = "Failed";
  } else if (!transcribe.inputPath) {
    refs.status.textContent = "Choose a file";
  } else if (!transcribe.modelId) {
    refs.status.textContent = "Choose a model";
  } else {
    refs.status.textContent = "Ready";
  }

  refs.progressTrack.classList.toggle("hidden", !transcribe.running);
  refs.progressTrack.classList.toggle("indeterminate", transcribe.running);
}

function renderResult() {
  const transcribe = activeState.transcribe;
  const result = transcribe.result;
  if (!result) {
    refs.result.classList.add("hidden");
    refs.result.replaceChildren();
    lastRenderedResult = null;
    return;
  }

  // The result object is the cache key: a new object is always repainted,
  // even when it holds the same segments as the one before it.
  if (result === lastRenderedResult) return;
  lastRenderedResult = result;

  const segments = segmentsOf(result);
  const hasSegments = segments.length > 0;
  const copyButton = button("Copy", "secondary", copyTranscript);
  const exportButtons = [
    button("Export TXT", "secondary", () => exportTranscript("txt")),
    button("Export SRT", "secondary", () => exportTranscript("srt")),
    button("Export VTT", "secondary", () => exportTranscript("vtt")),
  ];
  for (const exportButton of exportButtons) {
    exportButton.disabled = !hasSegments;
  }
  copyButton.disabled = !hasSegments;

  const children = [
    h(
      "div",
      { class: "transcript-head" },
      h(
        "div",
        { class: "transcript-meta" },
        h("strong", { class: "transcript-language" }, languageLabel(result.language)),
        h(
          "span",
          { class: "muted tiny" },
          hasSegments ? `${segments.length} segment${segments.length === 1 ? "" : "s"}` : "No segments",
        ),
      ),
      h("div", { class: "transcript-actions" }, copyButton, ...exportButtons),
    ),
  ];

  if (!hasSegments) {
    children.push(h("p", { class: "transcript-empty muted" }, "No speech detected."));
  } else {
    children.push(
      h(
        "div",
        { class: "segment-list" },
        ...segments.map((segment) =>
          h(
            "div",
            { class: "segment-row" },
            h("span", { class: "segment-time" }, formatTimestamp(segment.start)),
            h("span", { class: "segment-text", dir: "auto" }, String(segment.text ?? "")),
          ),
        ),
      ),
    );
  }

  refs.result.classList.remove("hidden");
  refs.result.replaceChildren(...children);
}

export function renderTranscribe() {
  if (!refs || !activeState) return;
  const transcribe = activeState.transcribe;

  const installed = transcriptionModels(activeState);
  if (!installed.some((model) => model.id === transcribe.modelId)) {
    transcribe.modelId = installed[0]?.id ?? null;
  }

  const previous = refs.modelSelect.value;
  refs.modelSelect.replaceChildren(
    ...installed.map((model) => h("option", { value: model.id }, `${model.name} · ${model.version}`)),
  );
  refs.modelSelect.value = transcribe.modelId ?? previous;
  refs.modelSelect.disabled = transcribe.running || installed.length === 0;
  refs.modelNote.textContent = installed.length
    ? "Installed model"
    : "Install a transcription model in Models.";
  refs.goModels.classList.toggle("hidden", installed.length > 0);

  // The source file cannot change while a run is in flight, so the old
  // transcript can never be shown under a new file name.
  refs.chooseButton.disabled = transcribe.running;
  refs.languageSelect.value = transcribe.language || "auto";
  refs.languageSelect.disabled = transcribe.running;

  updateStatus();
  renderResult();
}

export function render(container, appState) {
  activeState = appState;

  if (!refs || !container.contains(refs.root)) {
    container.replaceChildren(build());
    refs.modelSelect.addEventListener("change", () => {
      activeState.transcribe.modelId = refs.modelSelect.value;
      updateStatus();
    });
    refs.languageSelect.addEventListener("change", () => {
      activeState.transcribe.language = refs.languageSelect.value;
    });
  }
  renderTranscribe();

  if (!progressListening) {
    progressListening = true;
    listen("transcription-progress", (event) => {
      if (!activeState) return;
      const transcribe = activeState.transcribe;
      transcribe.progress = Number(event.payload?.fraction) || 0;
      transcribe.stage = String(event.payload?.stage ?? "");
      // Only the status line and the progress bar change while a run is in
      // flight; the rest of the view stays as it is.
      if (activeState.tab === "transcribe" && refs) {
        updateStatus();
      }
    }).catch(() => {
      progressListening = false;
    });
  }
}

export async function pickTranscribeFile() {
  try {
    const selected = await open({
      multiple: false,
      filters: [{ name: "Audio or video", extensions: AUDIO_EXTENSIONS }],
    });
    if (!selected || Array.isArray(selected)) return;
    const transcribe = activeState.transcribe;
    transcribe.inputPath = selected;
    transcribe.inputName = baseName(selected);
    transcribe.result = null;
    transcribe.progress = 0;
    transcribe.stage = "";
    lastRenderedResult = null;
    renderTranscribe();
  } catch (error) {
    toast(String(error), "error");
  }
}

export async function runTranscription() {
  if (!activeState) return;
  const transcribe = activeState.transcribe;
  const installed = transcriptionModels(activeState);
  const model = installed.find((entry) => entry.id === transcribe.modelId);
  const modelPath = model?.files?.[0]?.path;

  if (!transcribe.inputPath) {
    toast("Choose an audio or video file first.", "error");
    return;
  }
  if (!modelPath) {
    toast("Install a transcription model first.", "error");
    return;
  }

  transcribe.running = true;
  transcribe.progress = 0;
  transcribe.stage = "Starting…";
  transcribe.result = null;
  lastRenderedResult = null;
  renderTranscribe();

  try {
    const result = await invoke("transcribe_audio", {
      modelPath,
      inputPath: transcribe.inputPath,
      language: transcribe.language === "auto" ? null : transcribe.language,
    });
    transcribe.result = result ?? null;
    transcribe.progress = 1;
    transcribe.stage = "Done";
    toast("Transcription finished.");
  } catch (error) {
    transcribe.stage = "Failed";
    toast(String(error), "error");
  } finally {
    transcribe.running = false;
    renderTranscribe();
  }
}

export async function copyTranscript() {
  if (!activeState) return;
  const text = plainText(segmentsOf(activeState.transcribe.result));
  if (!text) {
    toast("There is nothing to copy.", "error");
    return;
  }
  try {
    await navigator.clipboard.writeText(text);
    toast("Transcript copied.", "success");
  } catch (error) {
    toast(String(error), "error");
  }
}

const EXPORTS = {
  txt: {
    label: "Plain text",
    extension: "txt",
    contents: (segments) => plainText(segments),
  },
  srt: {
    label: "SubRip subtitles",
    extension: "srt",
    contents: (segments) => toSrt(segments),
  },
  vtt: {
    label: "WebVTT subtitles",
    extension: "vtt",
    contents: (segments) => toVtt(segments),
  },
};

export async function exportTranscript(kind) {
  if (!activeState) return;
  const format = EXPORTS[kind];
  if (!format) return;
  const segments = segmentsOf(activeState.transcribe.result);
  if (!segments.length) {
    toast("There is nothing to export.", "error");
    return;
  }

  try {
    const path = await save({
      defaultPath: `${exportStem()}.${format.extension}`,
      filters: [{ name: format.label, extensions: [format.extension] }],
    });
    if (!path) return;
    await invoke("export_transcript", { path, contents: format.contents(segments) });
    toast(`Transcript saved to ${baseName(path)}.`, "success");
  } catch (error) {
    toast(String(error), "error");
  }
}
