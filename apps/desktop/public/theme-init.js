(() => {
  try {
    const get = (key, fallback) => {
      try {
        return localStorage.getItem(key) || fallback;
      } catch {
        return fallback;
      }
    };
    const themes = [
      "system",
      "dark",
      "amoled",
      "midnight",
      "light",
      "nord",
      "gruvbox",
      "catppuccin",
      "tokyo",
      "rose-pine",
      "solarized",
      "paper",
      "high-contrast",
    ];
    const accents = ["mint", "blue", "violet", "amber", "rose", "cyan", "lime", "orange"];
    const densities = ["compact", "comfortable"];
    const radii = ["soft", "round"];
    const motions = ["full", "reduced"];
    const fontScales = ["90", "100", "110"];
    const isHex = (value) => /^#[0-9a-f]{6}$/i.test(value || "");
    const theme = get("tafseel.theme", "dark");
    const accent = get("tafseel.accent", "mint");
    const density = get("tafseel.density", "comfortable");
    const radius = get("tafseel.radius", "soft");
    const motion = get("tafseel.motion", "full");
    const fontScale = get("tafseel.fontScale", "100");
    const resolved =
      theme === "system"
        ? matchMedia("(prefers-color-scheme: light)").matches
          ? "light"
          : "dark"
        : themes.includes(theme)
          ? theme
          : "dark";
    const validAccent = accents.includes(accent) || isHex(accent);
    const customAccent = isHex(accent);
    const root = document.documentElement;
    root.dataset.theme = resolved;
    root.dataset.accent = validAccent ? (customAccent ? "custom" : accent) : "mint";
    root.dataset.density = densities.includes(density) ? density : "comfortable";
    root.dataset.radius = radii.includes(radius) ? radius : "soft";
    root.dataset.motion = motions.includes(motion) ? motion : "full";
    root.dataset.fontScale = fontScales.includes(fontScale) ? fontScale : "100";
    root.style.colorScheme = resolved === "light" || resolved === "paper" ? "light" : "dark";
    if (customAccent) {
      const channels = [1, 3, 5].map(
        (offset) => parseInt(accent.slice(offset, offset + 2), 16) / 255,
      );
      const linear = channels.map((channel) =>
        channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4,
      );
      const luminance = 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
      root.style.setProperty("--accent", accent);
      root.style.setProperty("--accent-strong", accent);
      root.style.setProperty("--accent-ink", luminance > 0.45 ? "#07110d" : "#ffffff");
    }
  } catch {
    // Keep the static dark/mint defaults if storage or matchMedia is unavailable.
  }
})();
