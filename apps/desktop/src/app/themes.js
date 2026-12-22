export const THEMES = [
  {
    id: "system",
    label: "System",
    description: "Follow the OS",
    swatch: "linear-gradient(90deg, #0e1714 50%, #f4f7f5 50%)",
  },
  {
    id: "dark",
    label: "Dark",
    description: "Dark green studio",
    swatch: "linear-gradient(90deg, #0e1714 50%, #1b2b25 50%)",
  },
  {
    id: "amoled",
    label: "AMOLED",
    description: "True black",
    swatch: "linear-gradient(90deg, #000000 50%, #101010 50%)",
  },
  {
    id: "midnight",
    label: "Midnight",
    description: "Deep blue",
    swatch: "linear-gradient(90deg, #070b16 50%, #121c33 50%)",
  },
  {
    id: "light",
    label: "Light",
    description: "Daylight",
    swatch: "linear-gradient(90deg, #f4f7f5 50%, #dfe8e3 50%)",
  },
  {
    id: "nord",
    label: "Nord",
    description: "Cool arctic blue",
    swatch: "linear-gradient(90deg, #2e3440 50%, #434c5e 50%)",
  },
  {
    id: "gruvbox",
    label: "Gruvbox",
    description: "Warm retro",
    swatch: "linear-gradient(90deg, #282828 50%, #3c3836 50%)",
  },
  {
    id: "catppuccin",
    label: "Catppuccin",
    description: "Soft mocha",
    swatch: "linear-gradient(90deg, #1e1e2e 50%, #313244 50%)",
  },
  {
    id: "tokyo",
    label: "Tokyo Night",
    description: "Ink and neon",
    swatch: "linear-gradient(90deg, #1a1b26 50%, #292e42 50%)",
  },
  {
    id: "rose-pine",
    label: "Rosé Pine",
    description: "Muted plum",
    swatch: "linear-gradient(90deg, #191724 50%, #26233a 50%)",
  },
  {
    id: "solarized",
    label: "Solarized",
    description: "Deep teal",
    swatch: "linear-gradient(90deg, #002b36 50%, #073642 50%)",
  },
  {
    id: "paper",
    label: "Paper",
    description: "Warm daylight",
    swatch: "linear-gradient(90deg, #f6f1e7 50%, #e6ddcd 50%)",
  },
  {
    id: "high-contrast",
    label: "High contrast",
    description: "Maximum legibility",
    swatch: "linear-gradient(90deg, #000000 50%, #ffffff 50%)",
  },
];

export const ACCENTS = [
  { id: "mint", label: "Mint", color: "#6ee7b7" },
  { id: "blue", label: "Blue", color: "#7dd3fc" },
  { id: "violet", label: "Violet", color: "#c4b5fd" },
  { id: "amber", label: "Amber", color: "#fcd34d" },
  { id: "rose", label: "Rose", color: "#fda4af" },
  { id: "cyan", label: "Cyan", color: "#67e8f9" },
  { id: "lime", label: "Lime", color: "#bef264" },
  { id: "orange", label: "Orange", color: "#fdba74" },
];

export const DENSITY_OPTIONS = [
  { id: "compact", label: "Compact" },
  { id: "comfortable", label: "Comfortable" },
];

export const RADIUS_OPTIONS = [
  { id: "soft", label: "Soft" },
  { id: "round", label: "Round" },
];

export const MOTION_OPTIONS = [
  { id: "full", label: "Full" },
  { id: "reduced", label: "Reduced" },
];

export const FONT_SCALE_OPTIONS = [
  { id: "90", label: "90%" },
  { id: "100", label: "100%" },
  { id: "110", label: "110%" },
];

export const DENSITIES = DENSITY_OPTIONS.map((option) => option.id);
export const RADII = RADIUS_OPTIONS.map((option) => option.id);
export const MOTIONS = MOTION_OPTIONS.map((option) => option.id);
export const FONT_SCALES = FONT_SCALE_OPTIONS.map((option) => option.id);

export const STORAGE = {
  theme: "timbre.theme",
  accent: "timbre.accent",
  density: "timbre.density",
  radius: "timbre.radius",
  motion: "timbre.motion",
  fontScale: "timbre.fontScale",
  tab: "timbre.tab",
  accentCustom: "timbre.accentCustom",
};

export function readSetting(key, fallback) {
  try {
    return localStorage.getItem(key) ?? fallback;
  } catch {
    return fallback;
  }
}

export function writeSetting(key, value) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // A locked-down webview may reject storage; the current session still works.
  }
}

export function isValidTheme(id) {
  return THEMES.some((theme) => theme.id === id);
}

export function isHexColor(value) {
  return typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value);
}

export function isValidAccent(id) {
  return ACCENTS.some((accent) => accent.id === id) || isHexColor(id);
}

export function resolveTheme(theme, prefersLight = false) {
  if (theme === "system") return prefersLight ? "light" : "dark";
  return isValidTheme(theme) ? theme : "dark";
}
