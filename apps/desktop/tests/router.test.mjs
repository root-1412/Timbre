import test from "node:test";
import assert from "node:assert/strict";

import { FakeNode, installFakeDom } from "./helpers/fake-dom.mjs";

installFakeDom();
const container = new FakeNode("main");
document.getElementById = (id) => (id === "view" ? container : null);
globalThis.localStorage = {
  values: new Map(),
  getItem(key) {
    return this.values.has(key) ? this.values.get(key) : null;
  },
  setItem(key, value) {
    this.values.set(key, String(value));
  },
  removeItem(key) {
    this.values.delete(key);
  },
};

const { state } = await import("../src/app/state.js");
const { setTab, goBack, renderCurrentView, unmountView, resetRouterState } =
  await import("../src/app/router.js");

test("router setTab and goBack update the active view in order", async () => {
  resetRouterState();
  setTab("home", { updateUrl: false, remember: false });
  await renderCurrentView();
  assert.equal(state.tab, "home");
  assert.equal(container.dataset.tab, "home");

  setTab("projects", { updateUrl: false });
  await renderCurrentView();
  assert.equal(state.tab, "projects");
  assert.equal(container.dataset.tab, "projects");

  goBack();
  await renderCurrentView();
  assert.equal(state.tab, "home");
  assert.equal(container.dataset.tab, "home");
});

test("router drops stale renders and ignores unmount failures", async () => {
  state.tab = "home";
  const first = renderCurrentView();
  state.tab = "projects";
  const second = renderCurrentView();
  await Promise.all([first, second]);
  assert.equal(container.dataset.tab, "projects");

  assert.doesNotThrow(() =>
    unmountView({
      unmount() {
        throw new Error("cleanup failed");
      },
    }),
  );
});
