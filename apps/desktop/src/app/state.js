import { baseName } from "./format.js";
import { parseTab } from "./nav.js";
import {
  ACCENTS,
  DENSITIES,
  FONT_SCALES,
  isHexColor,
  isValidAccent,
  isValidTheme,
  MOTIONS,
  RADII,
  resolveTheme,
  STORAGE,
} from "./themes.js";

function prefersLight() {
  try {
    return window.matchMedia?.("(prefers-color-scheme: light)").matches ?? false;
  } catch {
    return false;
  }
}

export function queryParam(name) {
  return new URLSearchParams(window.location.search).get(name);
}

function accentInk(hex) {
  const value = hex.replace("#", "");
  const channels = [0, 2, 4].map((offset) => parseInt(value.slice(offset, offset + 2), 16) / 255);
  const linear = channels.map((channel) =>
    channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4,
  );
  const luminance = 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
  return luminance > 0.45 ? "#07110d" : "#ffffff";
}

export function createInitialState({ search = "", storage = null } = {}) {
  const params = new URLSearchParams(search ?? "");
  const param = (name) => params.get(name);
  const read = (key, fallback) => {
    try {
      return storage?.getItem(key) ?? fallback;
    } catch {
      return fallback;
    }
  };

  const initialTheme = param("theme");
  const initialAccent = param("accent");
  const initialDensity = param("density");
  const initialRadius = param("radius");
  const initialMotion = param("motion");
  const initialFontScale = param("fontScale");
  const initialInput = param("input");
  const autorun = param("autorun") === "1";
  const initialStudioMode = param("mode") === "music" ? "music" : "clean";

  return {
    tab: parseTab(read(STORAGE.tab, "home")),
    hardware: null,
    catalog: null,
    tasks: [],
    installed: [],
    settings: null,
    pendingProject: null,
    studio: {
      mode: initialStudioMode,
      inputPath: initialInput,
      inputName: initialInput ? baseName(initialInput) : null,
      autorun,
      modelId: null,
      running: false,
      progress: 0,
      stage: "",
      result: null,
    },
    transcribe: {
      inputPath: null,
      inputName: null,
      modelId: null,
      language: "auto",
      running: false,
      stage: "",
      progress: 0,
      result: null,
    },
    theme: isValidTheme(initialTheme) ? initialTheme : read(STORAGE.theme, "dark"),
    accent: isValidAccent(initialAccent) ? initialAccent : read(STORAGE.accent, "mint"),
    density: DENSITIES.includes(initialDensity)
      ? initialDensity
      : read(STORAGE.density, "comfortable"),
    radius: RADII.includes(initialRadius) ? initialRadius : read(STORAGE.radius, "soft"),
    motion: MOTIONS.includes(initialMotion) ? initialMotion : read(STORAGE.motion, "full"),
    fontScale: FONT_SCALES.includes(initialFontScale)
      ? initialFontScale
      : read(STORAGE.fontScale, "100"),
    activeJobs: 0,
    loading: true,
    dashboardLoadedAt: 0,
    dashboardLoading: false,
    error: null,
  };
}

export let state = createInitialState();

export function initializeState(options = {}) {
  let search = options.search;
  let storage = options.storage;
  if (search === undefined) {
    try {
      search = window.location?.search ?? "";
    } catch {
      search = "";
    }
  }
  if (storage === undefined) {
    try {
      storage = window.localStorage;
    } catch {
      storage = null;
    }
  }
  state = createInitialState({ search, storage });
  return state;
}

export function applyAppearance() {
  if (!isValidTheme(state.theme)) state.theme = "dark";
  if (!isValidAccent(state.accent)) state.accent = "mint";
  if (!DENSITIES.includes(state.density)) state.density = "comfortable";
  if (!RADII.includes(state.radius)) state.radius = "soft";
  if (!MOTIONS.includes(state.motion)) state.motion = "full";
  if (!FONT_SCALES.includes(String(state.fontScale))) state.fontScale = "100";

  const resolved = resolveTheme(state.theme, prefersLight());
  const lightTheme = resolved === "light" || resolved === "paper";
  const customAccent = isHexColor(state.accent) && !ACCENTS.some((accent) => accent.id === state.accent);
  const root = document.documentElement;
  root.dataset.theme = resolved;
  root.dataset.accent = customAccent ? "custom" : state.accent;
  root.dataset.density = state.density;
  root.dataset.radius = state.radius;
  root.dataset.motion = state.motion;
  root.dataset.fontScale = state.fontScale;
  root.style.colorScheme = lightTheme ? "light" : "dark";
  if (customAccent) {
    root.style.setProperty("--accent", state.accent);
    root.style.setProperty("--accent-strong", state.accent);
    root.style.setProperty("--accent-ink", accentInk(state.accent));
  } else {
    root.style.removeProperty("--accent");
    root.style.removeProperty("--accent-strong");
    root.style.removeProperty("--accent-ink");
  }
}
