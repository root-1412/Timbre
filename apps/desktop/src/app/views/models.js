import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

import { button, chip, h, retryDashboard, toast } from "../dom.js";
import { estimateTranscriptionMinutes, formatMb, modelSizeMb } from "../format.js";

const ACTIONABLE_TASKS = ["clean-media", "music-4stem", "transcription"];

export const TASK_META = {
  "clean-media": {
    title: "Clean Media",
    subtitle: "Dialogue · Music · Sound effects",
  },
  "music-4stem": {
    title: "Music Stems",
    subtitle: "Vocals · Drums · Bass · Other",
    note: "Use Studio → Music Stems after installing.",
  },
  transcription: {
    title: "Transcribe",
    subtitle: "Speech to text",
    note: "Used by the Transcribe tool to turn speech into text.",
  },
};

let activeContainer = null;
let activeState = null;

export function visibleTaskGroups(groups) {
  const byTask = new Map((groups ?? []).map((group) => [group.task, group]));
  return ACTIONABLE_TASKS.map((task) => byTask.get(task)).filter(Boolean);
}

function findBest(recommendations) {
  return recommendations.find((recommendation) => recommendation.verdict !== "not-recommended");
}

function verdictTone(verdict) {
  return verdict === "best-quality" ? "violet" : verdict;
}

function verdictLabel(verdict) {
  switch (verdict) {
    case "recommended":
      return "Recommended";
    case "fastest":
      return "Fastest";
    case "best-quality":
      return "Best quality";
    case "compatible":
      return "Compatible";
    default:
      return "Not recommended";
  }
}

function machineLine(hardware) {
  if (!hardware) return "Checking what this machine can run…";
  const disk =
    hardware.free_disk_mb == null ? "disk space unknown" : `${formatMb(hardware.free_disk_mb)} free`;
  return `${formatMb(hardware.total_ram_mb)} RAM · ${hardware.logical_cores} cores · ${disk}`;
}

function refreshDashboard() {
  window.dispatchEvent(new Event("timbre:refresh-dashboard"));
}

function renderTaskGroup({ task, recommendations }) {
  const meta = TASK_META[task] ?? { title: task, subtitle: "" };
  const best = findBest(recommendations);
  const card = h("article", { class: "task-card" });

  card.append(
    h(
      "div",
      { class: "task-heading" },
      h("div", {}, h("h3", {}, meta.title), h("p", { class: "muted small" }, meta.subtitle)),
      best ? chip(verdictLabel(best.verdict), verdictTone(best.verdict)) : chip("No fit", "danger"),
    ),
  );

  if (!best) {
    const rejected = recommendations[0];
    card.append(
      h(
        "p",
        { class: "muted" },
        rejected?.reasons?.[0] ?? "No model in the catalog fits this device.",
      ),
    );
    return card;
  }

  const model = best.model;
  const metaChips = [
    chip(`${formatMb(model.requirements.min_ram_mb)} RAM`),
    chip(model.license),
    estimateTranscriptionMinutes(model.requirements.estimated_rtf)
      ? chip(`${estimateTranscriptionMinutes(model.requirements.estimated_rtf)} / 4-min file`)
      : null,
    model.files.length > 1 ? chip(`${model.files.length} files`) : null,
  ].filter(Boolean);

  card.append(
    h(
      "div",
      { class: "model-line" },
      h(
        "div",
        { class: "model-name" },
        h("strong", {}, model.name),
        h("span", { class: "muted small" }, model.version),
      ),
      h("span", { class: "download-size" }, formatMb(modelSizeMb(model))),
    ),
    h("p", { class: "model-description" }, model.description),
    h("div", { class: "chips" }, ...metaChips),
  );

  if (meta.note) {
    card.append(h("p", { class: "muted tiny model-note" }, meta.note));
  }

  if (best.warnings.length) {
    card.append(
      h("ul", { class: "warnings" }, ...best.warnings.map((warning) => h("li", {}, warning))),
    );
  }

  card.append(
    h(
      "div",
      { class: "card-actions" },
      button("Open install page", "primary", () => openDownloadPage(model)),
      button(
        model.files.length > 1 ? "Add model folder" : "Add model file",
        "secondary",
        () => addModel(model),
      ),
    ),
  );

  if (model.files.length > 1) {
    card.append(
      h(
        "p",
        { class: "muted tiny" },
        "Download all files into one folder, then select that folder.",
      ),
    );
  }

  const alternatives = recommendations.filter(
    (recommendation) => recommendation !== best && recommendation.verdict !== "not-recommended",
  );
  if (alternatives.length) {
    card.append(
      h(
        "details",
        { class: "alternatives" },
        h("summary", {}, `Other options (${alternatives.length})`),
        ...alternatives.map((recommendation) => {
          const alternative = recommendation.model;
          return h(
            "div",
            { class: "alternative-row" },
            h(
              "div",
              {},
              h("strong", {}, alternative.name),
              h(
                "span",
                { class: "muted small" },
                ` · ${formatMb(modelSizeMb(alternative))} · ${alternative.license}`,
              ),
            ),
            h(
              "div",
              { class: "chips" },
              chip(verdictLabel(recommendation.verdict), verdictTone(recommendation.verdict)),
            ),
            button("Get", "tiny", () => openDownloadPage(alternative)),
          );
        }),
      ),
    );
  }

  card.dataset.modelId = model.id;
  card.dataset.engine = model.engine;
  return card;
}

function renderInstalled(appState) {
  const installed = appState.installed ?? [];
  const count = installed.length
    ? `${installed.length} installed`
    : "No models installed yet";

  const list = installed.length
    ? installed.map((model) =>
        h(
          "div",
          { class: "installed-row" },
          h(
            "div",
            {},
            h("strong", {}, model.name),
            h(
              "span",
              { class: "muted small" },
              ` · ${model.task} · ${model.files.length} file${
                model.files.length === 1 ? "" : "s"
              } · ${model.engine}`,
            ),
          ),
          h("div", { class: "chips" }, chip("Ready", "recommended")),
          button("Remove", "ghost danger-text", () => removeModel(model)),
        ),
      )
    : [
        h(
          "p",
          { class: "muted" },
          "No models yet. Pick a recommendation above, download it, then add the file.",
        ),
      ];

  return h(
    "section",
    { class: "installed-section" },
    h(
      "div",
      { class: "section-head" },
      h("h2", {}, "Installed"),
      h("span", { class: "muted small" }, count),
    ),
    h("div", { class: "installed-list" }, ...list),
  );
}

export function renderModels(container, appState) {
  activeContainer = container;
  activeState = appState;

  const groups = visibleTaskGroups(appState.tasks);
  const hardware = appState.hardware;
  const content = [];

  content.push(
    h(
      "div",
      { class: "page-head models-head" },
      h(
        "div",
        {},
        h("p", { class: "eyebrow" }, "Local models"),
        h("h2", {}, "Models"),
        h(
          "p",
          { class: "muted" },
          "Timbre runs models on this device. Choose the best fit, download it, then add the file.",
        ),
      ),
      h(
        "div",
        { class: "models-machine" },
        h("p", { class: "machine-line" }, machineLine(hardware)),
        button("Refresh", "ghost small", refreshDashboard),
      ),
    ),
  );

  if (hardware?.is_low_ram_device) {
    content.push(
      h(
        "p",
        { class: "notice" },
        "This machine is low on RAM. Timbre will prefer the lighter models.",
      ),
    );
  }

  if (appState.error) {
    content.push(
      h(
        "div",
        { class: "notice error-notice" },
        h("p", {}, appState.error),
        button("Retry", "secondary", retryDashboard),
      ),
    );
  } else if (!groups.length) {
    content.push(
      h(
        "p",
        { class: "muted empty-state" },
        appState.dashboardLoading
          ? "Reading this machine…"
          : appState.loading
            ? "Loading model recommendations…"
            : "No model recommendations yet.",
      ),
    );
  } else {
    content.push(h("div", { class: "task-grid" }, ...groups.map(renderTaskGroup)));
  }

  content.push(renderInstalled(appState));
  container.replaceChildren(h("section", { class: "models-page" }, ...content));
}

export function render(container, appState) {
  renderModels(container, appState);
}

function refreshInstalled() {
  if (activeContainer && activeState && activeState.tab === "models") {
    renderModels(activeContainer, activeState);
  }
}

export async function openDownloadPage(model) {
  try {
    await invoke("open_download_page", { url: model.download_page });
    toast("Opened the download page in your browser.", "info");
  } catch (error) {
    toast(String(error), "error");
  }
}

export async function addModel(model) {
  try {
    const multiple = model.files.length > 1;
    const selected = await open({
      multiple: false,
      directory: multiple,
      title: multiple ? `Select the folder with ${model.name}` : `Select ${model.name}`,
    });
    if (!selected) return;

    toast("Verifying SHA-256…", "info");
    const installed = await invoke("import_model", { path: selected, modelId: model.id });
    if (activeState) activeState.installed = await invoke("list_installed_models");
    refreshInstalled();
    toast(`${installed.name} is ready.`, "success");
  } catch (error) {
    toast(String(error), "error");
  }
}

export async function removeModel(model) {
  try {
    await invoke("remove_model", { id: model.id });
    if (activeState) activeState.installed = await invoke("list_installed_models");
    refreshInstalled();
    toast(`${model.name} removed.`, "info");
  } catch (error) {
    toast(String(error), "error");
  }
}
