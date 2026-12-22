import test from "node:test";
import assert from "node:assert/strict";

import { isValidAccent, isValidTheme, resolveTheme } from "../src/app/themes.js";

test("system resolves to light when the OS prefers light", () => {
  assert.equal(resolveTheme("system", true), "light");
});

test("system resolves to dark when the OS prefers dark", () => {
  assert.equal(resolveTheme("system", false), "dark");
});

test("an explicit theme is not overridden by the OS preference", () => {
  assert.equal(resolveTheme("amoled", true), "amoled");
});

test("invalid theme and accent IDs are rejected", () => {
  assert.equal(isValidTheme("bogus"), false);
  assert.equal(isValidTheme("amoled"), true);
  assert.equal(isValidAccent("bogus"), false);
  assert.equal(isValidAccent("mint"), true);
});

import { readFileSync } from "node:fs";
import vm from "node:vm";
import {
  ACCENTS,
  DENSITIES,
  FONT_SCALES,
  MOTIONS,
  RADII,
  STORAGE,
  THEMES,
} from "../src/app/themes.js";
import { createInitialState } from "../src/app/state.js";

function runThemeInit(values, { prefersLight = false } = {}) {
  const source = readFileSync(
    new URL("../public/theme-init.js", import.meta.url),
    "utf8",
  );
  const root = {
    dataset: {},
    style: {
      properties: {},
      setProperty(name, value) {
        this.properties[name] = value;
      },
      removeProperty(name) {
        delete this.properties[name];
      },
    },
  };
  const context = {
    localStorage: {
      getItem: (key) => (key in values ? values[key] : null),
    },
    document: { documentElement: root },
    matchMedia: () => ({ matches: prefersLight }),
  };
  vm.runInNewContext(source, context);
  return { dataset: root.dataset, style: root.style, colorScheme: root.style.colorScheme };
}

test("the pre-paint script accepts every shared theme and resolves system", () => {
  for (const theme of THEMES) {
    const resolved = runThemeInit({ [STORAGE.theme]: theme.id }).dataset.theme;
    assert.equal(resolved, resolveTheme(theme.id, false), `theme ${theme.id}`);
  }
  assert.equal(
    runThemeInit({ [STORAGE.theme]: "system" }, { prefersLight: true }).dataset.theme,
    "light",
  );
  assert.equal(runThemeInit({ [STORAGE.theme]: "system" }).dataset.theme, "dark");
});

test("the pre-paint script accepts every shared accent and custom hex colors", () => {
  for (const accent of ACCENTS) {
    assert.equal(
      runThemeInit({ [STORAGE.accent]: accent.id }).dataset.accent,
      accent.id,
      `accent ${accent.id}`,
    );
  }
  const custom = runThemeInit({ [STORAGE.accent]: "#123abc" });
  assert.equal(custom.dataset.accent, "custom");
  assert.equal(custom.style.properties["--accent"], "#123abc");
  assert.equal(custom.dataset.accent, "custom");
  assert.equal(runThemeInit({ [STORAGE.accent]: "bogus" }).dataset.accent, "mint");
});

test("the pre-paint script accepts the shared density, radius, motion, and font options", () => {
  for (const value of DENSITIES) {
    assert.equal(
      runThemeInit({ [STORAGE.density]: value }).dataset.density,
      value,
      `density ${value}`,
    );
  }
  for (const value of RADII) {
    assert.equal(
      runThemeInit({ [STORAGE.radius]: value }).dataset.radius,
      value,
      `radius ${value}`,
    );
  }
  for (const value of MOTIONS) {
    assert.equal(
      runThemeInit({ [STORAGE.motion]: value }).dataset.motion,
      value,
      `motion ${value}`,
    );
  }
  for (const value of FONT_SCALES) {
    assert.equal(
      runThemeInit({ [STORAGE.fontScale]: value }).dataset.fontScale,
      value,
      `fontScale ${value}`,
    );
  }
  const fallback = runThemeInit({
    [STORAGE.density]: "bogus",
    [STORAGE.radius]: "bogus",
    [STORAGE.motion]: "bogus",
    [STORAGE.fontScale]: "bogus",
    [STORAGE.theme]: "bogus",
  });
  assert.deepEqual(
    {
      theme: fallback.dataset.theme,
      density: fallback.dataset.density,
      radius: fallback.dataset.radius,
      motion: fallback.dataset.motion,
      fontScale: fallback.dataset.fontScale,
    },
    {
      theme: "dark",
      density: "comfortable",
      radius: "soft",
      motion: "full",
      fontScale: "100",
    },
  );
});

test("initial state is created from injected search and storage", () => {
  const storage = {
    values: {
      [STORAGE.tab]: "projects",
      [STORAGE.theme]: "nord",
      [STORAGE.accent]: "rose",
      [STORAGE.density]: "compact",
      [STORAGE.radius]: "round",
      [STORAGE.motion]: "reduced",
      [STORAGE.fontScale]: "110",
    },
    getItem(key) {
      return this.values[key] ?? null;
    },
  };
  const state = createInitialState({
    search: "?theme=solarized&accent=blue&mode=music&input=%2Ftmp%2Fsong.wav&autorun=1",
    storage,
  });
  assert.equal(state.tab, "projects");
  assert.equal(state.theme, "solarized");
  assert.equal(state.accent, "blue");
  assert.equal(state.density, "compact");
  assert.equal(state.radius, "round");
  assert.equal(state.motion, "reduced");
  assert.equal(state.fontScale, "110");
  assert.equal(state.studio.mode, "music");
  assert.equal(state.studio.inputName, "song.wav");
  assert.equal(state.studio.autorun, true);

  const injected = createInitialState({ search: "?theme=invalid", storage });
  assert.equal(injected.theme, "nord");
  const empty = createInitialState();
  assert.equal(empty.theme, "dark");
  assert.equal(empty.tab, "home");
});
