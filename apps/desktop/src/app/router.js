import { applyAppearance, queryParam, state } from "./state.js";
import { nextTab, parseTab, TABS } from "./nav.js";
import { THEMES, writeSetting, STORAGE } from "./themes.js";

const VIEWS = {
  home: () => import("./views/home.js"),
  projects: () => import("./views/projects.js"),
  models: () => import("./views/models.js"),
  studio: () => import("./views/studio.js"),
  mixer: () => import("./views/mixer.js"),
  editor: () => import("./views/editor.js"),
  settings: () => import("./views/settings.js"),
  transcribe: () => import("./views/transcribe.js"),
};

const viewCache = new Map();
const viewHistory = [];
let activeView = null;
let renderToken = 0;

export function resetRouterState() {
  viewCache.clear();
  viewHistory.length = 0;
  activeView = null;
  renderToken = 0;
}

function loadView(tab) {
  const key = VIEWS[tab] ? tab : "home";
  if (!viewCache.has(key)) {
    const promise = VIEWS[key]();
    viewCache.set(key, promise);
    // A failed chunk should be retryable instead of cached forever.
    promise.catch(() => viewCache.delete(key));
  }
  return viewCache.get(key);
}

// Warm every view chunk after first paint so tab clicks never wait on a network
// or chunk request. Safe to call more than once.
export function preloadViews() {
  const warm = () => {
    for (const tab of Object.keys(VIEWS)) {
      void loadView(tab);
    }
  };
  if (typeof window !== "undefined" && typeof window.requestIdleCallback === "function") {
    window.requestIdleCallback(warm, { timeout: 1500 });
  } else {
    setTimeout(warm, 60);
  }
}

export function syncNav() {
  document.querySelectorAll(".tab[data-tab]").forEach((tab) => {
    tab.classList.toggle("active", tab.dataset.tab === state.tab);
  });
  const subbar = document.getElementById("subbar");
  if (subbar) {
    subbar.classList.toggle("hidden", state.tab === "home");
  }
}

export function unmountView(view) {
  if (view && typeof view.unmount === "function") {
    try {
      view.unmount();
    } catch {
      // A view failing to clean up should not block navigation.
    }
  }
}

export async function renderCurrentView() {
  const container = document.getElementById("view");
  if (!container) return;
  const token = ++renderToken;
  const module = await loadView(state.tab);
  if (token !== renderToken) return;
  unmountView(activeView);
  container.dataset.tab = state.tab;
  container.replaceChildren();
  activeView = module;
  module.render(container, state);
}

export function setTab(tab, { updateUrl = true, remember = true } = {}) {
  const next = parseTab(tab);
  if (remember && next !== state.tab) {
    viewHistory.push(state.tab);
    if (viewHistory.length > 40) viewHistory.shift();
  }
  state.tab = next;
  writeSetting(STORAGE.tab, next);
  syncNav();
  if (updateUrl) {
    try {
      const url = new URL(window.location.href);
      url.searchParams.set("tab", next);
      window.history.replaceState(null, "", url);
    } catch {
      // History is optional in a locked-down webview.
    }
  }
  void renderCurrentView();
  if (next === "models" || next === "settings") {
    window.dispatchEvent(new CustomEvent("timbre:dashboard-needed"));
  }
}

export function goBack() {
  const previous = viewHistory.pop();
  setTab(previous ?? "home", { remember: false });
}

export function cycleTheme() {
  const index = THEMES.findIndex((theme) => theme.id === state.theme);
  const next = THEMES[(index + 1) % THEMES.length];
  state.theme = next.id;
  writeSetting(STORAGE.theme, next.id);
  applyAppearance();
  document.dispatchEvent(new CustomEvent("timbre:appearance"));
}

function tabFromUrl() {
  return parseTab(queryParam("tab"));
}

function isTyping(target) {
  return (
    target instanceof HTMLElement &&
    (target.matches("input, textarea, select, audio, video") || target.isContentEditable)
  );
}

export function setupRouter() {
  const queryTab = tabFromUrl();
  if (queryParam("tab") !== null) state.tab = queryTab;
  syncNav();

  document.getElementById("back-button")?.addEventListener("click", () => {
    goBack();
  });

  window.addEventListener("popstate", () => {
    state.tab = tabFromUrl();
    syncNav();
    void renderCurrentView();
  });

  window.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey || isTyping(event.target)) return;

    const digit = Number(event.key) - 1;
    if (event.key.length === 1 && Number.isInteger(digit) && digit >= 0 && digit < TABS.length) {
      setTab(TABS[digit]);
    } else if (event.key === "ArrowRight") setTab(nextTab(state.tab, 1));
    else if (event.key === "ArrowLeft") setTab(nextTab(state.tab, -1));
    else if (event.key.toLowerCase() === "t") cycleTheme();
    else if (event.key === "Escape") {
      document.dispatchEvent(new CustomEvent("timbre:escape"));
    }
  });

  window.matchMedia?.("(prefers-color-scheme: light)").addEventListener?.("change", () => {
    if (state.theme === "system") applyAppearance();
  });
}
