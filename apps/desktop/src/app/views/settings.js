import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

import { button, h, toast } from "../dom.js";
import { applyAppearance } from "../state.js";
import { ACCENTS, STORAGE, THEMES, isHexColor, writeSetting } from "../themes.js";

const THREADS = [
  { value: "0", label: "Auto" },
  { value: "2", label: "2 threads" },
  { value: "4", label: "4 threads" },
  { value: "6", label: "6 threads" },
  { value: "8", label: "8 threads" },
];

const DENSITIES = [
  { value: "compact", label: "Compact" },
  { value: "comfortable", label: "Comfortable" },
];

const RADII = [
  { value: "soft", label: "Soft" },
  { value: "round", label: "Round" },
];

const MOTIONS = [
  { value: "full", label: "Full" },
  { value: "reduced", label: "Reduced" },
];

const FONT_SCALES = [
  { value: "90", label: "90%" },
  { value: "100", label: "100%" },
  { value: "110", label: "110%" },
];

let activeState = null;
let refs = null;
let draft = null;

function defaultSettings() {
  return { processing_threads: 4, output_dir: null };
}

function currentSettings() {
  return activeState.settings ?? defaultSettings();
}

function settingsSignature(settings) {
  return `${settings.processing_threads}|${settings.output_dir ?? ""}`;
}

function optionList(options) {
  return options.map((option) => h("option", { value: option.value }, option.label));
}

function field(labelText, control, note) {
  return h(
    "label",
    { class: "setting-field" },
    h("span", {}, labelText),
    control,
    note ? h("small", { class: "muted tiny" }, note) : null,
  );
}

function build() {
  const themeGrid = h("div", { class: "theme-grid" });
  const accentRow = h("div", { class: "accent-row" });
  const customAccent = h("input", {
    type: "color",
    class: "custom-accent",
    title: "Custom accent color",
    value: isHexColor(activeState.accent) ? activeState.accent : "#6ee7b7",
  });

  const density = h("select", { class: "studio-select" }, ...optionList(DENSITIES));
  const radius = h("select", { class: "studio-select" }, ...optionList(RADII));
  const motion = h("select", { class: "studio-select" }, ...optionList(MOTIONS));
  const fontScale = h("select", { class: "studio-select" }, ...optionList(FONT_SCALES));

  const threads = h(
    "select",
    { class: "studio-select" },
    ...optionList(THREADS),
  );
  const outputDir = h("span", { class: "studio-value muted tiny" }, "App data folder");
  const chooseOutput = button("Choose folder", "secondary", pickOutputFolder);
  const saveBackend = button("Save", "primary", saveBackendSettings);
  const backendStatus = h("span", { class: "muted tiny" }, "");
  const versionValue = h("span", { class: "about-version" }, "…");

  const root = h(
    "section",
    { class: "view-settings" },
    h(
      "header",
      { class: "view-head" },
      h("p", { class: "eyebrow" }, "Preferences"),
      h("h2", {}, "Settings"),
      h("p", { class: "muted" }, "Appearance, output, and processing for this machine."),
    ),
    h(
      "section",
      { class: "panel setting-block" },
      h("div", { class: "panel-heading" }, h("h3", {}, "Appearance")),
      h("p", { class: "muted small" }, "Theme"),
      themeGrid,
      h("p", { class: "muted small" }, "Accent"),
      accentRow,
      h(
        "div",
        { class: "setting-grid" },
        field("Density", density),
        field("Corners", radius),
        field("Motion", motion),
        field("Text size", fontScale),
      ),
    ),
    h(
      "section",
      { class: "panel setting-block" },
      h("div", { class: "panel-heading" }, h("h3", {}, "Processing")),
      h(
        "div",
        { class: "setting-grid" },
        field("CPU threads", threads, "Auto uses 4 threads."),
        h(
          "label",
          { class: "setting-field" },
          h("span", {}, "Output folder"),
          h("div", { class: "studio-value-row" }, outputDir, chooseOutput),
          h("small", { class: "muted tiny" }, "Each run gets its own run folder."),
        ),
      ),
      h("div", { class: "studio-actions" }, saveBackend, backendStatus),
    ),
    h(
      "section",
      { class: "panel setting-block" },
      h("div", { class: "panel-heading" }, h("h3", {}, "About")),
      h(
        "div",
        { class: "about-grid" },
        h("span", { class: "muted" }, "Version"),
        versionValue,
        h("span", { class: "muted" }, "Catalog"),
        h("span", {}, activeState.catalog?.updated_at || "—"),
        h("span", { class: "muted" }, "Updates"),
        h("span", {}, "GitHub Releases"),
      ),
      h(
        "p",
        { class: "about-note muted tiny" },
        "Tafseel does not send usage data. The app checks GitHub Releases for updates, and model download links open the vendor page in your browser.",
      ),
      h(
        "details",
        { class: "diagnostics" },
        h("summary", {}, "Diagnostics"),
        h("p", { class: "muted tiny" }, activeState.hardware?.cpu_brand || "Unknown CPU"),
        h(
          "p",
          { class: "muted tiny" },
          featureSummary(activeState.hardware?.cpu_features),
        ),
      ),
    ),
  );

  for (const theme of THEMES) {
    themeGrid.append(
      h(
        "button",
        {
          type: "button",
          class: "theme-card",
          "data-theme": theme.id,
          onClick: () => setTheme(theme.id),
        },
        h("span", { class: "theme-swatch", style: `background:${theme.swatch}` }),
        h("strong", {}, theme.label),
        h("span", { class: "muted tiny" }, theme.description),
      ),
    );
  }

  for (const accent of ACCENTS) {
    accentRow.append(
      h("button", {
        type: "button",
        class: "accent-swatch",
        "data-accent": accent.id,
        title: accent.label,
        "aria-label": accent.label,
        style: `--swatch:${accent.color}`,
        onClick: () => setAccent(accent.id),
      }),
    );
  }
  accentRow.append(customAccent);

  density.addEventListener("change", () => setPreference("density", STORAGE.density, density.value));
  radius.addEventListener("change", () => setPreference("radius", STORAGE.radius, radius.value));
  motion.addEventListener("change", () => setPreference("motion", STORAGE.motion, motion.value));
  fontScale.addEventListener("change", () =>
    setPreference("fontScale", STORAGE.fontScale, fontScale.value),
  );
  customAccent.addEventListener("input", () => setAccent(customAccent.value));

  threads.addEventListener("change", () => {
    draft.processing_threads = Number(threads.value) || 0;
    backendStatus.textContent = "Unsaved";
  });
  customAccent.addEventListener("change", () => setAccent(customAccent.value));

  refs = {
    root,
    themeGrid,
    accentRow,
    customAccent,
    density,
    radius,
    motion,
    fontScale,
    threads,
    outputDir,
    saveBackend,
    backendStatus,
  };
  loadAppVersion(versionValue);
  return root;
}

function loadAppVersion(node) {
  invoke("app_version")
    .then((version) => {
      node.textContent = typeof version === "string" ? version : "";
    })
    .catch(() => {
      node.textContent = "";
    });
}

function featureSummary(features) {
  if (!features) return "CPU feature detection unavailable.";
  const list = [];
  if (features.avx2) list.push("AVX2");
  if (features.avx512f) list.push("AVX-512");
  if (features.fma) list.push("FMA");
  if (features.neon) list.push("NEON");
  return list.length ? list.join(" · ") : "baseline";
}

function refreshAppearanceControls() {
  refs.themeGrid.querySelectorAll("[data-theme]").forEach((card) => {
    card.classList.toggle("selected", card.dataset.theme === activeState.theme);
  });
  refs.accentRow.querySelectorAll("[data-accent]").forEach((swatch) => {
    swatch.classList.toggle("selected", swatch.dataset.accent === activeState.accent);
  });
  refs.customAccent.value = isHexColor(activeState.accent) ? activeState.accent : "#6ee7b7";
  refs.density.value = activeState.density;
  refs.radius.value = activeState.radius;
  refs.motion.value = activeState.motion;
  refs.fontScale.value = activeState.fontScale;
}

function refreshBackendControls() {
  const settings = currentSettings();
  if (!draft || (settingsSignature(draft) !== settingsSignature(settings) && !refs.backendStatus.textContent)) {
    draft = {
      processing_threads: settings.processing_threads ?? 4,
      output_dir: settings.output_dir ?? null,
    };
  }
  refs.threads.value = String(draft.processing_threads ?? 0);
  refs.outputDir.textContent = draft.output_dir || "App data folder";
}

function setTheme(theme) {
  activeState.theme = theme;
  writeSetting(STORAGE.theme, theme);
  applyAppearance();
  refreshAppearanceControls();
}

function setAccent(accent) {
  if (!isHexColor(accent) && !ACCENTS.some((entry) => entry.id === accent)) return;
  activeState.accent = accent;
  writeSetting(STORAGE.accent, accent);
  if (isHexColor(accent)) writeSetting(STORAGE.accentCustom, accent);
  applyAppearance();
  refreshAppearanceControls();
}

function setPreference(key, storageKey, value) {
  activeState[key] = value;
  writeSetting(storageKey, value);
  applyAppearance();
  refreshAppearanceControls();
}

async function pickOutputFolder() {
  try {
    const selected = await open({ directory: true, multiple: false });
    if (!selected || Array.isArray(selected)) return;
    draft.output_dir = selected;
    refs.outputDir.textContent = selected;
    refs.backendStatus.textContent = "Unsaved";
  } catch (error) {
    toast(String(error), "error");
  }
}

export async function saveBackendSettings() {
  if (!activeState) return;
  refs.saveBackend.disabled = true;
  try {
    const settings = {
      processing_threads: Number(draft.processing_threads) || 0,
      output_dir: draft.output_dir || null,
    };
    await invoke("save_settings", { settings });
    activeState.settings = settings;
    refs.backendStatus.textContent = "Saved";
    toast("Settings saved.");
  } catch (error) {
    refs.backendStatus.textContent = "Save failed";
    toast(String(error), "error");
  } finally {
    refs.saveBackend.disabled = false;
  }
}

export function renderSettings(container, appState) {
  activeState = appState;
  draft = {
    processing_threads: currentSettings().processing_threads ?? 4,
    output_dir: currentSettings().output_dir ?? null,
  };
  refs = null;
  container.replaceChildren(build());
  refreshAppearanceControls();
  refreshBackendControls();
}

export const render = renderSettings;
