import test from "node:test";
import assert from "node:assert/strict";

class FakeNode {
  constructor(tag) {
    this.tagName = tag;
    this.children = [];
    this.attributes = {};
    this.dataset = {};
    this.className = "";
    this.textContent = "";
    this.value = "";
    this.disabled = false;
    this.checked = false;
    this.clientWidth = 600;
    this.width = 0;
    this.height = 0;
    this.style = { width: "", setProperty() {}, removeProperty() {} };
    this.classList = { toggle() {}, add() {}, remove() {} };
  }

  append(...nodes) {
    for (const node of nodes.flat()) {
      if (node === null || node === undefined || node === false) continue;
      if (node instanceof FakeNode || node instanceof FakeText) this.children.push(node);
      else this.children.push(new FakeText(String(node)));
    }
  }

  replaceChildren(...nodes) {
    this.children = [];
    this.append(...nodes);
  }

  contains(node) {
    if (this === node) return true;
    return this.children.some((child) => child instanceof FakeNode && child.contains(node));
  }

  addEventListener() {}
  removeEventListener() {}
  querySelectorAll() {
    return [];
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value);
  }

  getContext() {
    return {
      setTransform() {},
      clearRect() {},
      fillRect() {},
      beginPath() {},
      moveTo() {},
      lineTo() {},
      stroke() {},
      fillText() {},
      fillStyle: "",
      strokeStyle: "",
      lineWidth: 1,
      globalAlpha: 1,
      font: "",
    };
  }
}

class FakeText {
  constructor(text) {
    this.textContent = text;
  }
}

globalThis.Node = FakeNode;
globalThis.document = {
  documentElement: new FakeNode("html"),
  createElement: (tag) => new FakeNode(tag),
  createTextNode: (text) => new FakeText(text),
  getElementById: () => null,
};
globalThis.getComputedStyle = () => ({ getPropertyValue: () => "#2a4036" });
globalThis.window = {
  location: { search: "" },
  devicePixelRatio: 1,
  addEventListener() {},
  removeEventListener() {},
  matchMedia: () => ({ matches: false }),
  history: { replaceState() {} },
};

function findByClass(node, className) {
  if (!(node instanceof FakeNode)) return null;
  if (String(node.className).split(/\s+/).includes(className)) return node;
  for (const child of node.children) {
    const found = findByClass(child, className);
    if (found) return found;
  }
  return null;
}

function countByClass(node, className) {
  if (!(node instanceof FakeNode)) return 0;
  let total = String(node.className).split(/\s+/).includes(className) ? 1 : 0;
  for (const child of node.children) total += countByClass(child, className);
  return total;
}

function collectByClass(node, className) {
  const found = [];
  if (!(node instanceof FakeNode)) return found;
  if (String(node.className).split(/\s+/).includes(className)) found.push(node);
  for (const child of node.children) found.push(...collectByClass(child, className));
  return found;
}

function nodeText(node) {
  if (node instanceof FakeText) return node.textContent;
  if (!(node instanceof FakeNode)) return String(node ?? "");
  return node.children.map(nodeText).join("");
}

function findButton(node, text) {
  if (!(node instanceof FakeNode)) return null;
  if (node.tagName === "button" && nodeText(node) === text) return node;
  for (const child of node.children) {
    const found = findButton(child, text);
    if (found) return found;
  }
  return null;
}

const home = await import("../src/app/views/home.js");
const mixer = await import("../src/app/views/mixer.js");
const editor = await import("../src/app/views/editor.js");
const transcribe = await import("../src/app/views/transcribe.js");
const { getProject, saveProject } = await import("../src/app/projects.js");

function transcribeState(overrides = {}) {
  return {
    tab: "transcribe",
    installed: [],
    transcribe: {
      inputPath: null,
      inputName: null,
      modelId: null,
      language: "auto",
      running: false,
      stage: "",
      progress: 0,
      result: null,
      ...overrides,
    },
  };
}

test("Home renders four working action cards without a disabled Start card", () => {
  const root = new FakeNode("main");
  home.render(root, {});
  assert.equal(countByClass(root, "home-action"), 4);
  assert.equal(countByClass(root, "home-action-disabled"), 0);
  const labels = collectByClass(root, "home-action-label").map(nodeText);
  assert.deepEqual(labels, ["Start a project", "Edit audio", "Clean audio", "Transcribe"]);
  const captions = collectByClass(root, "home-action-caption").map(nodeText);
  assert.deepEqual(captions, [
    "Mix stems on one clock",
    "Trim, fade, and export",
    "Separate dialogue and music",
    "Speech to text",
  ]);
});

test("Mixer starts empty and exposes a renderable transport", () => {
  const root = new FakeNode("main");
  const state = { tab: "mixer", pendingProject: null };
  mixer.render(root, state);
  assert.equal(findByClass(root, "mixer-empty") !== null, true);
  assert.deepEqual(mixer.debugState(), {
    stems: 0,
    loop: false,
    masterGainDb: 0,
    playing: false,
  });
  assert.equal(findByClass(root, "transport") !== null, true);
  mixer.unmount();
});

test("Editor starts with an empty canvas state and disabled export", () => {
  const root = new FakeNode("main");
  const state = { tab: "editor", pendingProject: null };
  editor.render(root, state);
  assert.deepEqual(editor.debugState(), {
    hasBuffer: false,
    trimStartMs: 0,
    trimEndMs: 0,
    fadeIn: 0,
    fadeOut: 0,
    gainDb: 0,
    playing: false,
  });
  assert.equal(findByClass(root, "editor-canvas") !== null, true);
  editor.unmount();
});

test("resetEditorForFile clears project identity and audio settings", () => {
  const draft = {
    projectId: "proj-old",
    projectName: "Old edit",
    sourcePath: "/tmp/old.wav",
    name: "old.wav",
    decodedPath: "/tmp/old-decoded.wav",
    buffer: { duration: 2 },
    trimStartMs: 250,
    trimEndMs: 1500,
    fadeIn: 0.2,
    fadeOut: 0.4,
    gainDb: -6,
  };

  editor.resetEditorForFile(draft, "/tmp/new.wav", "new.wav");

  assert.equal(draft.projectId, null);
  assert.equal(draft.projectName, "");
  assert.equal(draft.sourcePath, "/tmp/new.wav");
  assert.equal(draft.name, "new.wav");
  assert.equal(draft.decodedPath, null);
  assert.equal(draft.buffer, null);
  assert.equal(draft.trimStartMs, 0);
  assert.equal(draft.trimEndMs, 0);
  assert.equal(draft.fadeIn, 0);
  assert.equal(draft.fadeOut, 0);
  assert.equal(draft.gainDb, 0);
});

test("opening a new file after a project saves under a new identity", () => {
  const map = new Map();
  const previousStorage = globalThis.localStorage;
  globalThis.localStorage = {
    getItem: (key) => (map.has(key) ? map.get(key) : null),
    setItem: (key, value) => map.set(key, String(value)),
    removeItem: (key) => map.delete(key),
    clear: () => map.clear(),
  };
  try {
    const loaded = saveProject({
      kind: "editor",
      name: "Existing edit",
      data: { sourcePath: "/tmp/old.wav", trimStartMs: 100 },
    });

    const draft = {
      projectId: loaded.id,
      projectName: loaded.name,
      sourcePath: "/tmp/old.wav",
      name: "old.wav",
      decodedPath: "/tmp/old-decoded.wav",
      buffer: { duration: 2 },
      trimStartMs: 100,
      trimEndMs: 1200,
      fadeIn: 0.1,
      fadeOut: 0.2,
      gainDb: -3,
    };
    editor.resetEditorForFile(draft, "/tmp/new.wav", "new.wav");

    const saved = saveProject({
      id: draft.projectId,
      kind: "editor",
      name: draft.projectName || `Edit ${draft.name}`,
      data: {
        sourcePath: draft.sourcePath,
        trimStartMs: draft.trimStartMs,
        trimEndMs: draft.trimEndMs,
        fadeIn: draft.fadeIn,
        fadeOut: draft.fadeOut,
        gainDb: draft.gainDb,
      },
    });

    assert.notEqual(saved.id, loaded.id);
    assert.equal(saved.name, "Edit new.wav");
    assert.equal(saved.data.trimStartMs, 0);
    const original = getProject(loaded.id);
    assert.equal(original.name, "Existing edit");
    assert.equal(original.data.sourcePath, "/tmp/old.wav");
    assert.equal(original.data.trimStartMs, 100);
  } finally {
    if (previousStorage === undefined) delete globalThis.localStorage;
    else globalThis.localStorage = previousStorage;
  }
});

test("Transcribe lists the installed transcription models only", () => {
  const root = new FakeNode("main");
  const state = transcribeState();
  state.installed = [
    { id: "clean-one", name: "Clean One", version: "1.0", task: "clean-media", engine: "onnx", files: [] },
    {
      id: "cohere-nano",
      name: "Cohere Transcribe 2 Nano",
      version: "1.0.0",
      task: "transcription",
      engine: "cohere",
      files: [],
    },
    {
      id: "cohere-q5",
      name: "Cohere Transcribe 2",
      version: "1.0.0",
      task: "transcription",
      engine: "cohere",
      files: [],
    },
    {
      id: "whisper-old",
      name: "Whisper Tiny (English)",
      version: "1.0.0",
      task: "transcription",
      engine: "whisper",
      files: [],
    },
  ];
  transcribe.render(root, state);
  const select = findByClass(root, "transcribe-select");
  const options = select.children.filter((node) => node.tagName === "option");
  assert.equal(options.length, 2);
  assert.deepEqual(
    options.map((option) => option.children.map(nodeText).join("")),
    ["Cohere Transcribe 2 Nano · 1.0.0", "Cohere Transcribe 2 · 1.0.0"],
  );
});

test("Transcribe shows the segments of a finished transcript", () => {
  const root = new FakeNode("main");
  const state = transcribeState({
    inputPath: "/home/me/talk.wav",
    inputName: "talk.wav",
    result: {
      language: "ar",
      segments: [
        { start: 0, end: 2.5, text: "مرحبا" },
        { start: 65.5, end: 67, text: "بالعالم" },
      ],
      text: "مرحبا\nبالعالم",
    },
  });
  transcribe.render(root, state);

  assert.equal(nodeText(findByClass(root, "transcript-language")), "Arabic");
  const times = collectByClass(root, "segment-time").map(nodeText);
  assert.deepEqual(times, ["00:00.0", "01:05.5"]);
  const texts = collectByClass(root, "segment-text");
  assert.deepEqual(texts.map(nodeText), ["مرحبا", "بالعالم"]);
  for (const text of texts) assert.equal(text.attributes.dir, "auto");
  assert.equal(findByClass(root, "transcript-empty"), null);
  assert.equal(countByClass(root, "transcript-actions") > 0, true);
});

test("Transcribe reports no speech and disables the exports for an empty transcript", () => {
  const root = new FakeNode("main");
  const state = transcribeState({
    result: { language: "ar", segments: [], text: "" },
  });
  transcribe.render(root, state);

  assert.equal(nodeText(findByClass(root, "transcript-empty")), "No speech detected.");
  const actions = collectByClass(root, "transcript-actions")[0];
  const buttons = actions.children.filter((node) => node.tagName === "button");
  assert.equal(buttons.length, 4);
  for (const button of buttons) assert.equal(button.disabled, true);
});

test("Transcribe only offers models the Cohere runtime can load", () => {
  const installed = [
    {
      id: "cohere-nano",
      name: "Cohere Transcribe 2 Nano",
      version: "1.0.0",
      task: "transcription",
      engine: "cohere",
    },
    {
      id: "cohere-q5",
      name: "Cohere Transcribe 2",
      version: "1.0.0",
      task: "transcription",
      engine: "cohere",
    },
    {
      id: "whisper-old",
      name: "Whisper Tiny (English)",
      version: "1.0.0",
      task: "transcription",
      engine: "whisper",
    },
    { id: "clean-one", name: "Clean One", version: "1.0", task: "clean-media", engine: "onnx" },
  ];
  const models = transcribe.transcriptionModels({ installed });
  assert.deepEqual(
    models.map((model) => model.id),
    ["cohere-nano", "cohere-q5"],
  );
});

test("Transcribe locks the source file while a run is in flight", () => {
  const root = new FakeNode("main");
  const state = transcribeState({ inputPath: "/home/me/talk.wav", inputName: "talk.wav" });
  transcribe.render(root, state);
  assert.equal(findButton(root, "Choose file").disabled, false);

  state.transcribe.running = true;
  transcribe.render(root, state);
  assert.equal(findButton(root, "Choose file").disabled, true);

  state.transcribe.running = false;
  transcribe.render(root, state);
  assert.equal(findButton(root, "Choose file").disabled, false);
});

test("Transcribe repaints a result with the same shape but different text", () => {
  const root = new FakeNode("main");
  const state = transcribeState({
    result: {
      language: "ar",
      segments: [{ start: 0, end: 1, text: "أولى" }],
      text: "أولى",
    },
  });
  transcribe.render(root, state);
  assert.deepEqual(collectByClass(root, "segment-text").map(nodeText), ["أولى"]);

  // The same shape with different text is a different result and must be
  // painted again instead of being served from a stale cache.
  state.transcribe.result = {
    language: "ar",
    segments: [{ start: 0, end: 1, text: "ثانية" }],
    text: "ثانية",
  };
  transcribe.render(root, state);
  assert.deepEqual(collectByClass(root, "segment-text").map(nodeText), ["ثانية"]);
});

test("Settings loads the app version from the backend and states the privacy boundary", async () => {
  let resolveVersion;
  const calls = [];
  window.__TAURI_INTERNALS__ = {
    invoke: (command, args, options) => {
      calls.push([command, args, options]);
      if (command === "app_version") {
        return new Promise((resolve) => {
          resolveVersion = resolve;
        });
      }
      return Promise.reject(new Error(`unexpected command ${command}`));
    },
  };
  const state = {
    theme: "dark",
    accent: "mint",
    density: "comfortable",
    radius: "soft",
    motion: "full",
    fontScale: "100",
    settings: { processing_threads: 4, output_dir: null },
    catalog: { updated_at: "2026-12-09" },
    hardware: { cpu_brand: "Test CPU", cpu_features: {} },
  };

  try {
    const settings = await import("../src/app/views/settings.js");
    const root = new FakeNode("main");
    settings.renderSettings(root, state);

    const version = findByClass(root, "about-version");
    assert.equal(nodeText(version), "…");
    assert.deepEqual(calls, [["app_version", {}, undefined]]);

    resolveVersion("9.8.7");
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(version.textContent, "9.8.7");
    assert.equal(
      nodeText(findByClass(root, "about-note")),
      "Tafseel does not send usage data. The app checks GitHub Releases for updates, and model download links open the vendor page in your browser.",
    );

    window.__TAURI_INTERNALS__.invoke = async () => {
      throw new Error("app_version unavailable");
    };
    const fallback = new FakeNode("main");
    settings.renderSettings(fallback, state);
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(findByClass(fallback, "about-version").textContent, "");
  } finally {
    delete window.__TAURI_INTERNALS__;
  }
});
