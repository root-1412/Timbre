import { baseName } from "./format.js";
import { parseTab } from "./nav.js";
import {
  ACCENTS,
  isHexColor,
  isValidAccent,
  isValidTheme,
  readSetting,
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

const DENSITIES = ["compact", "comfortable"];
const RADII = ["soft", "round"];
const MOTIONS = ["full", "reduced"];
const FONT_SCALES = ["90", "100", "110"];

const initialTheme = queryParam("theme");
const initialAccent = queryParam("accent");
const initialDensity = queryParam("density");
const initialRadius = queryParam("radius");
const initialMotion = queryParam("motion");
const initialFontScale = queryParam("fontScale");
const initialInput = queryParam("input");
const autorun = queryParam("autorun") === "1";
const initialStudioMode = queryParam("mode") === "music" ? "music" : "clean";

export const state = {
  tab: parseTab(readSetting(STORAGE.tab, "home")),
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
  theme: isValidTheme(initialTheme) ? initialTheme : readSetting(STORAGE.theme, "dark"),
  accent: isValidAccent(initialAccent) ? initialAccent : readSetting(STORAGE.accent, "mint"),
  density: DENSITIES.includes(initialDensity) ? initialDensity : readSetting(STORAGE.density, "comfortable"),
  radius: RADII.includes(initialRadius) ? initialRadius : readSetting(STORAGE.radius, "soft"),
  motion: MOTIONS.includes(initialMotion) ? initialMotion : readSetting(STORAGE.motion, "full"),
  fontScale: FONT_SCALES.includes(initialFontScale) ? initialFontScale : readSetting(STORAGE.fontScale, "100"),
  activeJobs: 0,
  loading: true,
  dashboardLoadedAt: 0,
  dashboardLoading: false,
  error: null,
};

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
