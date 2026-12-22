import test from "node:test";
import assert from "node:assert/strict";

import {
  FakeNode,
  collectByClass,
  findButton,
  installFakeDom,
  nodeText,
} from "./helpers/fake-dom.mjs";

installFakeDom();

const toastNode = new FakeNode("div");
toastNode.className = "toast";
const baseGetElementById = document.getElementById;
document.getElementById = (id) => (id === "toast" ? toastNode : baseGetElementById(id));

// Toast timers should not keep the short-lived test process alive.
const realSetTimeout = globalThis.setTimeout;
globalThis.setTimeout = (callback, delay, ...args) => {
  const handle = realSetTimeout(callback, delay, ...args);
  handle?.unref?.();
  return handle;
};

const transcribe = await import("../src/app/views/transcribe.js");
const studio = await import("../src/app/views/studio.js");

function installTauri(handlers) {
  const calls = [];
  const callbacks = new Map();
  const eventHandlers = new Map();
  let nextId = 1;
  window.__TAURI_INTERNALS__ = {
    convertFileSrc: (path) => `asset://${path}`,
    transformCallback(callback) {
      const id = nextId++;
      callbacks.set(id, callback);
      return id;
    },
    unregisterCallback(id) {
      callbacks.delete(id);
    },
    async invoke(command, args, options) {
      calls.push({ command, args, options });
      if (command === "plugin:event|listen") {
        eventHandlers.set(args.event, args.handler);
        return nextId++;
      }
      if (command === "plugin:event|unlisten") return null;
      const handler = handlers[command];
      if (!handler) throw new Error(`unexpected command ${command}`);
      return await handler(args);
    },
  };
  return {
    calls,
    commands(name) {
      return calls.filter((call) => call.command === name);
    },
    emit(event, payload) {
      const callback = callbacks.get(eventHandlers.get(event));
      assert.ok(callback, `no listener registered for ${event}`);
      callback({ event, id: eventHandlers.get(event), payload });
    },
  };
}

async function waitFor(predicate) {
  for (let attempt = 0; attempt < 100; attempt += 1) {
    if (predicate()) return;
    await Promise.resolve();
  }
  throw new Error("condition was not met");
}

function transcribeState(overrides = {}) {
  return {
    tab: "transcribe",
    installed: [
      {
        id: "m1",
        name: "Transcribe Model",
        version: "1.0",
        task: "transcription",
        files: [{ path: "/models/m1.onnx" }],
      },
    ],
    transcribe: {
      inputPath: null,
      inputName: null,
      modelId: "m1",
      language: "auto",
      running: false,
      stage: "",
      progress: 0,
      result: null,
      ...overrides,
    },
  };
}

function studioState(overrides = {}) {
  return {
    tab: "studio",
    pendingProject: null,
    installed: [
      {
        id: "clean-model",
        name: "Clean",
        version: "1.0",
        task: "clean-media",
        files: [{ path: "/models/clean.onnx" }],
      },
      {
        id: "music-model",
        name: "Music",
        version: "1.0",
        task: "music-4stem",
        files: [{ path: "/models/music.onnx" }],
      },
    ],
    studio: {
      mode: "clean",
      inputPath: "/tmp/mix.wav",
      inputName: "mix.wav",
      modelId: "clean-model",
      running: false,
      progress: 0,
      stage: "",
      result: null,
      autorun: false,
      ...overrides,
    },
  };
}

test("Transcribe runs through invoke, reports progress events, and renders the result", async () => {
  let resolveTranscription;
  const tauri = installTauri({
    transcribe_audio: () =>
      new Promise((resolve) => {
        resolveTranscription = resolve;
      }),
  });
  const state = transcribeState({
    inputPath: "/tmp/talk.wav",
    inputName: "talk.wav",
    modelId: "m1",
    language: "ar",
  });
  const root = new FakeNode("main");
  transcribe.render(root, state);

  const run = transcribe.runTranscription();
  assert.equal(state.transcribe.running, true);
  assert.equal(findButton(root, "Transcribe").disabled, true);

  tauri.emit("transcription-progress", { fraction: 0.5, stage: "Transcribing" });
  assert.equal(state.transcribe.progress, 0.5);
  assert.equal(state.transcribe.stage, "Transcribing");

  const call = tauri.commands("transcribe_audio")[0];
  assert.ok(call, "runTranscription invokes transcribe_audio");
  assert.deepEqual(call.args, {
    modelId: "m1",
    inputPath: "/tmp/talk.wav",
    language: "ar",
  });

  resolveTranscription({
    language: "ar",
    segments: [{ start: 0, end: 1, text: "مرحبا" }],
    text: "مرحبا",
  });
  await run;

  assert.equal(state.transcribe.running, false);
  assert.equal(state.transcribe.stage, "Done");
  assert.deepEqual(collectByClass(root, "segment-text").map(nodeText), ["مرحبا"]);
  assert.match(toastNode.textContent, /finished/i);
});

test("Transcribe surfaces backend failures and clears the running state", async () => {
  installTauri({
    transcribe_audio: async () => {
      throw new Error("decoder failed");
    },
  });
  const state = transcribeState({
    inputPath: "/tmp/talk.wav",
    inputName: "talk.wav",
    modelId: "m1",
  });
  const root = new FakeNode("main");
  transcribe.render(root, state);

  await transcribe.runTranscription();

  assert.equal(state.transcribe.running, false);
  assert.equal(state.transcribe.stage, "Failed");
  assert.equal(state.transcribe.result, null);
  assert.match(toastNode.textContent, /decoder failed/);
  assert.match(toastNode.className, /error/);
});

test("Transcribe reports missing input or model without invoking the backend", async () => {
  const tauri = installTauri({});
  const noInput = transcribeState();
  transcribe.render(new FakeNode("main"), noInput);
  await transcribe.runTranscription();
  assert.match(toastNode.textContent, /choose an audio or video file/i);

  const noModel = transcribeState({ inputPath: "/tmp/talk.wav" });
  noModel.installed = [];
  transcribe.render(new FakeNode("main"), noModel);
  await transcribe.runTranscription();
  assert.match(toastNode.textContent, /install a transcription model/i);
  assert.equal(tauri.commands("transcribe_audio").length, 0);
});

test("picking a transcription file updates state through the dialog invoke", async () => {
  const tauri = installTauri({
    "plugin:dialog|open": async () => "/tmp/new.flac",
  });
  const state = transcribeState({
    result: { language: "ar", segments: [], text: "" },
    stage: "Done",
  });
  transcribe.render(new FakeNode("main"), state);

  await transcribe.pickTranscribeFile();

  assert.equal(state.transcribe.inputPath, "/tmp/new.flac");
  assert.equal(state.transcribe.inputName, "new.flac");
  assert.equal(state.transcribe.result, null);
  assert.equal(state.transcribe.stage, "");
  const openCall = tauri.commands("plugin:dialog|open")[0];
  assert.equal(openCall.args.options.multiple, false);
  assert.ok(openCall.args.options.filters[0].extensions.includes("wav"));
});

test("exporting a transcript uses the transcript stem and sends formatted contents", async () => {
  const tauri = installTauri({
    pick_output_file: async () => "/tmp/out/talk.srt",
    export_transcript: async () => null,
  });
  const state = transcribeState({
    inputPath: "/home/me/talk.wav",
    inputName: "talk.wav",
    result: {
      language: "ar",
      segments: [{ start: 0, end: 1, text: "مرحبا" }],
      text: "مرحبا",
    },
  });
  const root = new FakeNode("main");
  transcribe.render(root, state);

  await transcribe.exportTranscript("srt");

  const saveCall = tauri.commands("pick_output_file")[0];
  assert.equal(saveCall.args.defaultName, "talk.srt");
  assert.deepEqual(saveCall.args.filters, [
    { name: "SubRip subtitles", extensions: ["srt"] },
  ]);
  const exportCall = tauri.commands("export_transcript")[0];
  assert.equal(exportCall.args.path, "/tmp/out/talk.srt");
  assert.match(exportCall.args.contents, /00:00:00,000 --> 00:00:01,000/);
  assert.match(exportCall.args.contents, /مرحبا/);
  assert.match(toastNode.textContent, /talk\.srt/);
});

test("Studio preflight disables controls, blocks concurrent runs, and completes once", async () => {
  let resolvePreflight;
  const tauri = installTauri({
    preflight_separation: () =>
      new Promise((resolve) => {
        resolvePreflight = resolve;
      }),
    run_separation: async () => ({
      output_dir: "/tmp/sep",
      files: [{ label: "Dialogue", path: "/tmp/sep/dialogue.wav", peak: 0.5 }],
      peak: 0.5,
    }),
  });
  const state = studioState();
  const root = new FakeNode("main");
  studio.render(root, state);

  const first = studio.runStudioSeparation();
  assert.equal(state.studio.running, true);
  assert.equal(findButton(root, "Separate").disabled, true);
  assert.equal(findButton(root, "Choose file").disabled, true);
  assert.equal(findButton(root, "Music Stems").disabled, true);

  const second = studio.runStudioSeparation();
  studio.setStudioMode("music");
  assert.equal(state.studio.mode, "clean");

  await waitFor(() => tauri.commands("preflight_separation").length > 0);
  assert.equal(tauri.commands("preflight_separation").length, 1);
  assert.deepEqual(tauri.commands("preflight_separation")[0].args, {
    modelId: "clean-model",
    inputPath: "/tmp/mix.wav",
  });

  resolvePreflight({ issues: [] });
  await Promise.all([first, second]);

  assert.equal(tauri.commands("run_separation").length, 1);
  assert.deepEqual(tauri.commands("run_separation")[0].args, {
    modelId: "clean-model",
    inputPath: "/tmp/mix.wav",
  });
  assert.equal(state.studio.running, false);
  assert.equal(state.studio.stage, "Done");
  assert.equal(state.studio.result.output_dir, "/tmp/sep");
});

test("Studio ignores a stale completion after the input changes mid-run", async () => {
  let resolvePreflight;
  let resolveRun;
  const tauri = installTauri({
    preflight_separation: () =>
      new Promise((resolve) => {
        resolvePreflight = resolve;
      }),
    run_separation: () =>
      new Promise((resolve) => {
        resolveRun = resolve;
      }),
  });
  const state = studioState();
  const root = new FakeNode("main");
  studio.render(root, state);

  const run = studio.runStudioSeparation();
  await waitFor(() => tauri.commands("preflight_separation").length > 0);
  resolvePreflight({ issues: [] });
  await waitFor(() => tauri.commands("run_separation").length > 0);

  state.studio.mode = "music";
  state.studio.inputPath = "/tmp/other.wav";
  resolveRun({ output_dir: "/tmp/stale", files: [], peak_clean: 0.2 });
  await run;

  assert.equal(state.studio.result, null);
  assert.equal(state.studio.running, false);
});

test("Studio clears running when preflight reports blocking issues or fails", async () => {
  const blocking = installTauri({
    preflight_separation: async () => ({
      issues: [{ severity: "error", message: "Model needs more RAM." }],
    }),
  });
  const state = studioState();
  const root = new FakeNode("main");
  studio.render(root, state);

  await studio.runStudioSeparation();
  assert.equal(state.studio.running, false);
  assert.equal(blocking.commands("run_separation").length, 0);
  assert.match(toastNode.textContent, /more RAM/);

  installTauri({
    preflight_separation: async () => {
      throw new Error("preflight crashed");
    },
  });
  await studio.runStudioSeparation();
  assert.equal(state.studio.running, false);
  assert.match(toastNode.textContent, /preflight crashed/);
});
