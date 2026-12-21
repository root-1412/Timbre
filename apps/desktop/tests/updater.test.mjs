import test from "node:test";
import assert from "node:assert/strict";

test("updater downloads an available update and installs it on the next click", async () => {
  const { createUpdater } = await import("../src/app/updater.js");
  const calls = [];
  const toasts = [];
  const invoke = async (command, args) => {
    calls.push([command, args]);
    if (command === "check_update") {
      return {
        current: "0.1.0",
        latest: "0.2.0",
        update_available: true,
        notes: "Fixes",
        asset: {
          url: "https://example.test/Tafseel-0.2.0.AppImage",
          sha256: "a".repeat(64),
          size_bytes: 10,
        },
      };
    }
    if (command === "download_update") {
      return { version: "0.2.0", path: "/tmp/Tafseel-0.2.0.AppImage" };
    }
    if (command === "install_update") {
      return { restart_required: true, message: "Installed." };
    }
    if (command === "restart_app") return null;
    throw new Error(`unexpected command ${command}`);
  };
  const updater = createUpdater({
    invoke,
    toast: (message, tone) => toasts.push([message, tone]),
    getState: () => ({}),
  });

  await updater.check({ manual: true });
  assert.equal(updater.snapshot().phase, "available");
  assert.equal(updater.snapshot().label, "Update 0.2.0");

  await updater.activate();
  assert.equal(updater.snapshot().phase, "ready");
  assert.equal(updater.snapshot().label, "Restart to update");
  assert.equal(calls.at(-1)[0], "download_update");

  await updater.activate();
  assert.deepEqual(
    calls.map(([command]) => command),
    ["check_update", "download_update", "install_update", "restart_app"],
  );
  assert.deepEqual(calls[2][1], {
    version: "0.2.0",
    path: "/tmp/Tafseel-0.2.0.AppImage",
    asset: {
      url: "https://example.test/Tafseel-0.2.0.AppImage",
      sha256: "a".repeat(64),
      size_bytes: 10,
    },
  });
  assert.equal(toasts.at(-1)[1], "success");
});

test("updater refuses to restart while a job is running", async () => {
  const { createUpdater } = await import("../src/app/updater.js");
  const calls = [];
  const toasts = [];
  const invoke = async (command) => {
    calls.push(command);
    if (command === "check_update") {
      return {
        current: "0.1.0",
        latest: "0.2.0",
        update_available: true,
        notes: "",
        asset: { url: "https://example.test/Tafseel.AppImage", sha256: "a".repeat(64) },
      };
    }
    if (command === "download_update") return { version: "0.2.0", path: "/tmp/update" };
    throw new Error(`unexpected command ${command}`);
  };
  let state = {};
  const updater = createUpdater({
    invoke,
    toast: (message, tone) => toasts.push([message, tone]),
    getState: () => state,
  });

  await updater.check({ manual: false });
  await updater.activate();
  state = { studio: { running: true } };

  await updater.activate();

  assert.equal(updater.snapshot().phase, "ready");
  assert.ok(!calls.includes("install_update"));
  assert.ok(!calls.includes("restart_app"));
  assert.match(toasts.at(-1)[0], /finish/i);
  assert.equal(toasts.at(-1)[1], "error");
});

test("updater reports jobs active in studio, transcription, or exports", async () => {
  const { isAppBusy } = await import("../src/app/updater.js");
  assert.equal(isAppBusy({}), false);
  assert.equal(isAppBusy({ activeJobs: 1 }), true);
  assert.equal(isAppBusy({ studio: { running: true } }), true);
  assert.equal(isAppBusy({ transcribe: { running: true } }), true);
});

test("updater can retry a failed download", async () => {
  const { createUpdater } = await import("../src/app/updater.js");
  let attempts = 0;
  const toasts = [];
  const invoke = async (command) => {
    if (command === "check_update") {
      return {
        current: "0.1.0",
        latest: "0.2.0",
        update_available: true,
        notes: "",
        asset: { url: "https://example.test/Tafseel.AppImage", sha256: "a".repeat(64) },
      };
    }
    if (command === "download_update") {
      attempts += 1;
      if (attempts === 1) throw new Error("network down");
      return { version: "0.2.0", path: "/tmp/update" };
    }
    throw new Error(`unexpected command ${command}`);
  };
  const updater = createUpdater({
    invoke,
    toast: (message, tone) => toasts.push([message, tone]),
    getState: () => ({}),
  });

  await updater.check({ manual: false });
  await updater.activate();
  assert.equal(updater.snapshot().phase, "available");
  assert.match(toasts.at(-1)[0], /network down/);

  await updater.activate();
  assert.equal(updater.snapshot().phase, "ready");
  assert.equal(attempts, 2);
});

test("updater reports unavailable platform when update exists without asset", async () => {
  const { createUpdater } = await import("../src/app/updater.js");
  const calls = [];
  const toasts = [];
  const updater = createUpdater({
    invoke: async (command, args) => {
      calls.push([command, args]);
      if (command === "check_update") {
        return {
          current: "0.1.0",
          latest: "0.2.0",
          update_available: true,
          notes: "",
          asset: null,
        };
      }
      throw new Error(`unexpected command ${command}`);
    },
    toast: (message, tone) => toasts.push([message, tone]),
    getState: () => ({}),
  });

  await updater.check({ manual: true });

  assert.equal(updater.snapshot().phase, "unavailable");
  assert.equal(updater.snapshot().disabled, true);
  assert.equal(updater.snapshot().label, "Update 0.2.0 unavailable for this platform");
  assert.match(updater.snapshot().label, /unavailable/i);
  assert.match(toasts.at(-1)[0], /no build/i);
  assert.equal(toasts.at(-1)[1], "info");
  assert.equal(toasts.length, 1);

  await updater.activate();

  assert.deepEqual(
    calls.map(([command]) => command),
    ["check_update"],
  );
  assert.equal(updater.snapshot().phase, "unavailable");
});

test("updater reports when the app is up to date on a manual check", async () => {
  const { createUpdater } = await import("../src/app/updater.js");
  const toasts = [];
  const updater = createUpdater({
    invoke: async () => ({
      current: "0.2.0",
      latest: "0.2.0",
      update_available: false,
      notes: "",
      asset: null,
    }),
    toast: (message, tone) => toasts.push([message, tone]),
    getState: () => ({}),
  });

  await updater.check({ manual: true });

  assert.equal(updater.snapshot().phase, "idle");
  assert.match(toasts.at(-1)[0], /up to date/);
  assert.equal(toasts.at(-1)[1], "success");
});
