import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

import { AUDIO_EXTENSIONS } from "../audio.js";
import { button, h, toast } from "../dom.js";
import { baseName } from "../format.js";
import { saveProject } from "../projects.js";
import { setTab } from "../router.js";

const MODES = {
  clean: {
    label: "Clean Media",
    eyebrow: "Clean Media",
    description: "Separate dialogue, music, and effects, then listen to each stem.",
    task: "clean-media",
    modelLabel: "Clean Media",
    command: "run_separation",
    projectKind: "clean",
  },
  music: {
    label: "Music Stems",
    eyebrow: "Music Stems",
    description: "Separate a song into vocals, drums, bass, and other instruments.",
    task: "music-4stem",
    modelLabel: "Music Stems",
    command: "run_music_separation",
    projectKind: "music",
  },
};

let activeState = null;
let refs = null;
let progressListening = false;
let renderedResultKey = null;
let runSeq = 0;

function modeConfig(studio) {
  return MODES[studio?.mode] ?? MODES.clean;
}

function modelsFor(appState, mode) {
  const task = modeConfig({ mode }).task;
  return (appState.installed ?? []).filter((model) => model.task === task);
}

function resultKey(result) {
  if (!result) return "";
  const files = (result.files ?? [])
    .map((file) => `${file.label ?? ""}:${file.path ?? ""}:${file.peak ?? ""}`)
    .join("|");
  return `${result.output_dir}|${result.peak ?? ""}|${files}`;
}

function build() {
  renderedResultKey = null;
  const root = h("section", { class: "view-studio" });
  const eyebrow = h("p", { class: "eyebrow" }, MODES.clean.eyebrow);
  const description = h("p", { class: "muted" }, MODES.clean.description);
  const modeButtons = {};
  const modeTabs = h("div", { class: "studio-mode-tabs" });
  for (const [mode, config] of Object.entries(MODES)) {
    const modeButton = button(config.label, "studio-mode", () => setStudioMode(mode));
    modeButtons[mode] = modeButton;
    modeTabs.append(modeButton);
  }

  const fileValue = h("span", { class: "studio-value" }, "No file selected");
  const chooseButton = button("Choose file", "secondary", pickStudioFile);
  const modelSelect = h("select", { class: "studio-select", "aria-label": "Separation model" });
  const modelNote = h("p", { class: "muted tiny" }, "Install a Clean Media model in Models.");
  const goModels = button("Install a model", "link", () => setTab("models"));
  const runButton = button("Separate", "primary", runStudioSeparation);
  const status = h("p", { class: "studio-status muted" }, "Choose a file");
  const progressFill = h("div", { class: "progress-fill" });
  const progressTrack = h("div", { class: "progress-track" }, progressFill);
  const result = h("div", { class: "studio-result" });

  root.append(
    h(
      "header",
      { class: "view-head" },
      eyebrow,
      h("h2", {}, "Studio"),
      description,
    ),
    modeTabs,
    h(
      "section",
      { class: "panel studio-grid" },
      h(
        "div",
        { class: "studio-field" },
        h("label", {}, "Source file"),
        h("div", { class: "studio-value-row" }, fileValue, chooseButton),
      ),
      h(
        "div",
        { class: "studio-field" },
        h("label", { for: "studio-model" }, "Model"),
        modelSelect,
        modelNote,
        goModels,
      ),
      h(
        "div",
        { class: "studio-actions" },
        runButton,
        h("div", { class: "studio-progress" }, status, progressTrack),
      ),
      result,
    ),
  );

  refs = {
    root,
    eyebrow,
    description,
    modeButtons,
    fileValue,
    chooseButton,
    modelSelect,
    modelNote,
    goModels,
    runButton,
    status,
    progressFill,
    result,
  };
  return root;
}

function updateStatus() {
  const studio = activeState.studio;
  refs.fileValue.textContent = studio.inputName || "No file selected";
  refs.runButton.disabled = studio.running || !studio.inputPath || !studio.modelId;
  refs.status.textContent = studio.running
    ? `${Math.round(studio.progress * 100)}% · ${studio.stage || "Working…"}`
    : studio.result
      ? "Done"
      : studio.inputPath
        ? "Ready"
        : "Choose a file";
  refs.progressFill.style.width = `${studio.result ? 100 : studio.progress * 100}%`;
}

function renderResult() {
  const studio = activeState.studio;
  const config = modeConfig(studio);
  const key = resultKey(studio.result);
  if (key === renderedResultKey) return;
  renderedResultKey = key;

  const result = studio.result;
  if (!result) {
    refs.result.replaceChildren();
    return;
  }

  const openFolder = button("Open folder", "secondary", async () => {
    try {
      await invoke("open_path", { path: result.output_dir });
    } catch (error) {
      toast(String(error), "error");
    }
  });

  const saveResult = button("Save to Projects", "secondary", () => {
    const project = saveProject({
      kind: config.projectKind,
      name: baseName(result.output_dir) || `${config.label} session`,
      data: {
        output_dir: result.output_dir,
        files: result.files ?? [],
        input_path: studio.inputPath,
        peak: result.peak,
      },
    });
    toast(`Saved “${project.name}”.`, "success");
  });

  const files = result.files ?? [];
  refs.result.replaceChildren(
    h(
      "div",
      { class: "studio-result-head" },
      h("strong", {}, "Stems written"),
      h("div", { class: "card-actions" }, saveResult, openFolder),
    ),
    h("p", { class: "studio-path muted tiny" }, result.output_dir),
    h(
      "div",
      { class: "stem-list" },
      ...files.map((file) => {
        const path = file.path;
        const label = file.label || baseName(path);
        return h(
          "div",
          { class: "stem-row" },
          h("span", { class: "stem-name" }, label),
          h("audio", { controls: true, preload: "none", src: convertFileSrc(path) }),
        );
      }),
    ),
    h("p", { class: "muted tiny" }, `Peak ${Number(result.peak).toFixed(3)}`),
  );
}

export function renderStudio() {
  if (!refs || !activeState) return;

  const studio = activeState.studio;
  const config = modeConfig(studio);
  refs.eyebrow.textContent = config.eyebrow;
  refs.description.textContent = config.description;
  for (const [mode, modeButton] of Object.entries(refs.modeButtons)) {
    const active = mode === studio.mode;
    modeButton.classList.toggle("active", active);
    modeButton.setAttribute("aria-pressed", String(active));
    modeButton.disabled = studio.running;
  }
  refs.chooseButton.disabled = studio.running;

  const installed = modelsFor(activeState, studio.mode);
  if (!installed.some((model) => model.id === studio.modelId)) {
    studio.modelId = installed[0]?.id ?? null;
  }

  const previous = refs.modelSelect.value;
  refs.modelSelect.replaceChildren(
    ...installed.map((model) =>
      h("option", { value: model.id }, `${model.name} · ${model.version}`),
    ),
  );
  refs.modelSelect.value = studio.modelId ?? previous;
  refs.modelSelect.disabled = studio.running || installed.length === 0;
  refs.modelSelect.setAttribute("aria-label", `${config.modelLabel} model`);
  refs.modelNote.textContent = installed.length
    ? "Installed model"
    : `Install a ${config.modelLabel} model in Models.`;
  refs.goModels.classList.toggle("hidden", installed.length > 0);

  updateStatus();
  renderResult();
}

export function setStudioMode(mode) {
  if (!activeState || !MODES[mode]) return;
  const studio = activeState.studio;
  if (studio.running || studio.mode === mode) return;
  studio.mode = mode;
  studio.modelId = null;
  studio.result = null;
  studio.progress = 0;
  studio.stage = "";
  renderedResultKey = null;
  renderStudio();
}

export function render(container, appState) {
  activeState = appState;

  if (
    appState.pendingProject?.kind === "clean" ||
    appState.pendingProject?.kind === "music"
  ) {
    const project = appState.pendingProject;
    appState.pendingProject = null;
    const data = project.data ?? {};
    appState.studio.mode = project.kind === "music" ? "music" : "clean";
    if (data.input_path) {
      appState.studio.inputPath = data.input_path;
      appState.studio.inputName = baseName(data.input_path);
    }
    if (data.output_dir) {
      const files = Array.isArray(data.files)
        ? data.files.map((file) =>
            typeof file === "string"
              ? { label: baseName(file), path: file, peak: 0 }
              : {
                  label: String(file.label ?? baseName(String(file.path ?? ""))),
                  path: String(file.path ?? ""),
                  peak: Number(file.peak) || 0,
                },
          )
        : [];
      appState.studio.result = {
        output_dir: data.output_dir,
        files,
        peak: Number(data.peak ?? data.peak_clean) || 0,
      };
      renderedResultKey = null;
    }
  }

  if (!refs || !container.contains(refs.root)) {
    container.replaceChildren(build());
    refs.modelSelect.addEventListener("change", () => {
      activeState.studio.modelId = refs.modelSelect.value;
      updateStatus();
    });
  }
  renderStudio();

  if (!progressListening) {
    progressListening = true;
    const unsubscribe = (eventName) =>
      listen(eventName, (event) => {
        if (!activeState) return;
        activeState.studio.progress = Number(event.payload?.fraction) || 0;
        activeState.studio.stage = String(event.payload?.stage ?? "");
        if (activeState.tab === "studio" && refs) {
          updateStatus();
        }
      }).catch(() => {
        progressListening = false;
      });
    unsubscribe("separation-progress");
    unsubscribe("music-separation-progress");
  }

  if (activeState.studio.autorun && activeState.studio.inputPath && !activeState.studio.running) {
    activeState.studio.autorun = false;
    setTimeout(() => runStudioSeparation(), 100);
  }
}

export async function pickStudioFile() {
  if (activeState?.studio?.running) return;
  try {
    const selected = await open({
      multiple: false,
      filters: [{ name: "Audio or video", extensions: AUDIO_EXTENSIONS }],
    });
    if (!selected || Array.isArray(selected)) return;
    activeState.studio.inputPath = selected;
    activeState.studio.inputName = baseName(selected);
    activeState.studio.result = null;
    activeState.studio.progress = 0;
    activeState.studio.stage = "";
    renderedResultKey = null;
    renderStudio();
  } catch (error) {
    toast(String(error), "error");
  }
}

export async function runStudioSeparation() {
  if (!activeState) return;
  const studio = activeState.studio;
  if (studio.running) return;
  const mode = studio.mode;
  const inputPath = studio.inputPath;
  const config = modeConfig(studio);
  const installed = modelsFor(activeState, mode);
  const model = installed.find((entry) => entry.id === studio.modelId);

  if (!inputPath) {
    toast("Choose an audio or video file first.", "error");
    return;
  }
  if (!model?.files?.[0]?.path) {
    toast(`Install a ${config.modelLabel} model first.`, "error");
    return;
  }

  const runId = ++runSeq;
  const isCurrentRun = () =>
    runId === runSeq && studio.mode === mode && studio.inputPath === inputPath;

  studio.running = true;
  studio.progress = 0;
  studio.stage = "Preflight…";
  studio.result = null;
  renderedResultKey = null;
  renderStudio();

  let report;
  try {
    report = await invoke("preflight_separation", {
      modelId: model.id,
      inputPath,
    });
  } catch (error) {
    if (runId === runSeq) {
      studio.running = false;
      studio.stage = "";
      renderStudio();
    }
    toast(String(error), "error");
    return;
  }

  if (runId !== runSeq || !isCurrentRun()) {
    if (runId === runSeq) {
      studio.running = false;
      renderStudio();
    }
    return;
  }

  const issues = report?.issues ?? [];
  const blocking = issues.filter((issue) => issue.severity === "error");
  if (blocking.length) {
    studio.running = false;
    studio.stage = "";
    renderStudio();
    toast(blocking.map((issue) => issue.message).join(" "), "error");
    return;
  }
  const [warning] = issues.filter((issue) => issue.severity === "warning");
  if (warning) toast(warning.message, "info");

  studio.progress = 0;
  studio.stage = "Starting…";
  renderStudio();

  try {
    const result = await invoke(config.command, {
      modelId: model.id,
      inputPath,
    });
    if (isCurrentRun()) {
      studio.result = result;
      studio.progress = 1;
      studio.stage = "Done";
      toast("Separation finished.");
    }
  } catch (error) {
    if (isCurrentRun()) {
      studio.stage = "Failed";
      toast(String(error), "error");
    }
  } finally {
    if (runId === runSeq) {
      studio.running = false;
      renderStudio();
    }
  }
}
