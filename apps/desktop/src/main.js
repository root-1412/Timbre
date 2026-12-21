import { invoke } from "@tauri-apps/api/core";

import { toast } from "./app/dom.js";
import { isDashboardFresh } from "./app/dashboard.js";
import { preloadViews, renderCurrentView, setupRouter } from "./app/router.js";
import { renderShell, checkForUpdates } from "./app/shell.js";
import { applyAppearance, state } from "./app/state.js";

function exposeDebug() {
  try {
    if (new URLSearchParams(window.location.search).get("debug") !== "1") return;
    window.__tafseel = {
      state,
      marks: performance.getEntriesByType("mark"),
    };
    const marks = Object.fromEntries(
      performance.getEntriesByType("mark").map((mark) => [mark.name, mark.startTime]),
    );
    console.debug("Tafseel timings", marks);
  } catch {
    // Debug helpers are optional.
  }
}

let dashboardRequest = null;

// Cheap calls that every view can rely on. Home renders without waiting.
async function loadBase() {
  try {
    state.installed = await invoke("list_installed_models");
  } catch {
    state.installed = [];
  }
  try {
    state.settings = await invoke("get_settings");
  } catch {
    state.settings = null;
  }
  state.loading = false;
  performance.mark("base");
  await renderCurrentView();
}

// Fetch the hardware/catalog/recommendation dashboard once per TTL. The
// Models and Settings views call this when they are opened.
async function ensureDashboard({ force = false } = {}) {
  if (!window.__TAURI_INTERNALS__) return;
  if (!force && isDashboardFresh(state.dashboardLoadedAt)) return;
  if (dashboardRequest) return dashboardRequest;

  state.dashboardLoading = true;

  dashboardRequest = (async () => {
    try {
      const dashboard = await invoke("get_dashboard");
      Object.assign(state, dashboard);
      state.dashboardLoadedAt = Date.now();
      state.error = null;
      performance.mark("dashboard");
    } catch (error) {
      state.error = String(error);
      toast(String(error), "error");
    } finally {
      state.dashboardLoading = false;
      state.loading = false;
    }
    await renderCurrentView();
  })();

  try {
    await dashboardRequest;
  } finally {
    dashboardRequest = null;
  }
}

async function boot() {
  applyAppearance();
  renderShell();

  const view = document.getElementById("view");
  if (view) {
    view.dataset.tab = "home";
    const { render: renderHome } = await import("./app/views/home.js");
    renderHome(view, state);
  }
  performance.mark("shell");
  preloadViews();

  if (!window.__TAURI_INTERNALS__) {
    state.loading = false;
    toast("Run this window through Tauri (`npm run tauri dev`).", "info");
    await renderCurrentView();
    exposeDebug();
    return;
  }

  if (state.tab === "models") state.dashboardLoading = true;
  try {
    await loadBase();
  } catch (error) {
    state.loading = false;
    state.error = String(error);
    toast(String(error), "error");
    await renderCurrentView();
  }

  if (state.tab === "models" || state.tab === "settings") {
    void ensureDashboard();
  }

  setTimeout(() => checkForUpdates(), 5000);
  exposeDebug();
}

window.addEventListener("tafseel:retry-dashboard", async () => {
  state.error = null;
  await ensureDashboard({ force: true });
  if (!state.error) toast("Dashboard refreshed.");
  exposeDebug();
});

window.addEventListener("tafseel:dashboard-needed", () => {
  void ensureDashboard();
});

window.addEventListener("tafseel:refresh-dashboard", () => {
  void ensureDashboard({ force: true });
});

setupRouter();
boot();
