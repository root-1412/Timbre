import test from "node:test";
import assert from "node:assert/strict";

test("opening Models requests the dashboard where the app listens for it", async () => {
  const windowTarget = new EventTarget();
  windowTarget.location = { search: "", href: "http://localhost/" };
  windowTarget.history = { replaceState() {} };
  windowTarget.matchMedia = () => ({ matches: false, addEventListener() {} });
  globalThis.window = windowTarget;

  const documentTarget = new EventTarget();
  documentTarget.getElementById = () => null;
  documentTarget.querySelectorAll = () => [];
  globalThis.document = documentTarget;

  const { resetRouterState, setTab } = await import("../src/app/router.js");
  resetRouterState();
  let requests = 0;
  windowTarget.addEventListener("timbre:dashboard-needed", () => {
    requests += 1;
  });

  setTab("models");

  assert.equal(requests, 1);
});
