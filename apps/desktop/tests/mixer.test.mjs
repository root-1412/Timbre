import test from "node:test";
import assert from "node:assert/strict";

import { FakeNode, installFakeDom } from "./helpers/fake-dom.mjs";
import { dbToGain, mixLoopRegion } from "../src/app/audio.js";

installFakeDom();

const toastNode = new FakeNode("div");
toastNode.className = "toast";
const baseGetElementById = document.getElementById;
document.getElementById = (id) => (id === "toast" ? toastNode : baseGetElementById(id));

const realSetTimeout = globalThis.setTimeout;
globalThis.setTimeout = (callback, delay, ...args) => {
  const handle = realSetTimeout(callback, delay, ...args);
  handle?.unref?.();
  return handle;
};

class FakeGainNode {
  constructor() {
    this.gain = { value: 1 };
  }
  connect() {}
  disconnect() {}
}

class FakeSourceNode {
  constructor() {
    this.buffer = null;
  }
  connect() {}
  disconnect() {}
  start() {}
  stop() {}
}

class FakePannerNode {
  constructor() {
    this.pan = { value: 0 };
  }
  connect() {}
  disconnect() {}
}

class FakeAudioContext {
  static instances = [];
  constructor() {
    this.state = "running";
    this.currentTime = 0;
    this.destination = {};
    this.createdGains = [];
    FakeAudioContext.instances.push(this);
  }
  createGain() {
    const gain = new FakeGainNode();
    this.createdGains.push(gain);
    return gain;
  }
  createBufferSource() {
    return new FakeSourceNode();
  }
  createStereoPanner() {
    return new FakePannerNode();
  }
  async resume() {
    this.state = "running";
  }
  async decodeAudioData() {
    return {
      duration: 4,
      numberOfChannels: 1,
      length: 4,
      getChannelData: () => new Float32Array(4),
    };
  }
}

window.AudioContext = FakeAudioContext;
globalThis.requestAnimationFrame = () => 1;
globalThis.cancelAnimationFrame = () => {};
globalThis.fetch = async () => ({
  ok: true,
  arrayBuffer: async () => new ArrayBuffer(8),
});

function installTauri(handlers) {
  const calls = [];
  let nextId = 1;
  window.__TAURI_INTERNALS__ = {
    convertFileSrc: (path) => `asset://${path}`,
    transformCallback: () => nextId++,
    unregisterCallback() {},
    async invoke(command, args, options) {
      calls.push({ command, args, options });
      if (command === "plugin:event|listen") return nextId++;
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
  };
}

const mixer = await import("../src/app/views/mixer.js");

function mixerState() {
  return { tab: "mixer", pendingProject: null, activeJobs: 0 };
}

function findInputByLabel(root, label) {
  return (
    root
      .querySelectorAll("input")
      .find((input) => input.attributes["aria-label"] === label) ?? null
  );
}

test("mixLoopRegion clamps loop bounds within the track duration", () => {
  const stems = [{ buffer: { duration: 4 }, offsetMs: 0 }];

  assert.deepEqual(mixLoopRegion(stems, 1000, 2000), {
    start: 1000,
    end: 2000,
    totalMs: 4000,
  });
  assert.deepEqual(mixLoopRegion(stems, 5000, 9000), {
    start: 3999,
    end: 4000,
    totalMs: 4000,
  });
  assert.deepEqual(mixLoopRegion(stems, 0, 9000), {
    start: 0,
    end: 4000,
    totalMs: 4000,
  });
  assert.deepEqual(mixLoopRegion(stems, 0, 0), {
    start: 0,
    end: 4000,
    totalMs: 4000,
  });
  assert.deepEqual(mixLoopRegion([], 100, 200), { start: 0, end: 0, totalMs: 0 });
});

test("Mixer loop input handlers clamp values to the loaded track duration", async () => {
  installTauri({
    decode_to_cached_wav: async ({ path }) => `/tmp/decoded-${path.split("/").pop()}`,
  });
  const root = new FakeNode("main");
  mixer.render(root, mixerState());
  await mixer.loadProject({
    id: "loop-project",
    name: "Loop",
    data: {
      masterGainDb: 0,
      loop: true,
      loopStartMs: 0,
      loopEndMs: 0,
      stems: [{ sourcePath: "/tmp/a.wav", name: "a.wav" }],
    },
  });

  const loopStart = findInputByLabel(root, "Loop start in milliseconds");
  const loopEnd = findInputByLabel(root, "Loop end in milliseconds");
  assert.ok(loopStart && loopEnd);

  loopStart.value = "9999";
  loopStart.dispatchEvent({ type: "change" });
  assert.equal(loopStart.value, "3999");

  loopEnd.value = "9999";
  loopEnd.dispatchEvent({ type: "change" });
  assert.equal(loopEnd.value, "4000");
});

test("loading a project syncs the existing Web Audio master gain node", async () => {
  installTauri({
    decode_to_cached_wav: async ({ path }) => `/tmp/decoded-${path.split("/").pop()}`,
  });
  const root = new FakeNode("main");
  mixer.render(root, mixerState());

  await mixer.loadProject({
    id: "gain-a",
    name: "Gain A",
    data: {
      masterGainDb: 6,
      stems: [{ sourcePath: "/tmp/a.wav", name: "a.wav" }],
    },
  });
  const context = FakeAudioContext.instances.at(-1);
  assert.ok(context, "loading a decoded stem creates the audio context");
  const masterGain = context.createdGains[0];
  assert.ok(masterGain);
  assert.ok(Math.abs(masterGain.gain.value - dbToGain(6)) < 1e-9);

  await mixer.loadProject({
    id: "gain-b",
    name: "Gain B",
    data: { masterGainDb: -12, stems: [] },
  });

  assert.ok(Math.abs(masterGain.gain.value - dbToGain(-12)) < 1e-9);
});

test("Mixer export invokes render_mix with the current mix and dialog path", async () => {
  const tauri = installTauri({
    decode_to_cached_wav: async ({ path }) => `/tmp/decoded-${path.split("/").pop()}`,
    pick_output_file: async () => "/tmp/mix-export.wav",
    render_mix: async () => null,
  });
  const root = new FakeNode("main");
  const state = mixerState();
  mixer.render(root, state);

  await mixer.loadProject({
    id: "export-project",
    name: "Mix One",
    data: {
      masterGainDb: -3,
      stems: [
        {
          sourcePath: "/tmp/a.wav",
          name: "a.wav",
          gainDb: 6,
          pan: -0.5,
          mute: false,
          solo: false,
          offsetMs: 100,
        },
      ],
    },
  });

  await mixer.exportMix();

  const saveCall = tauri.commands("pick_output_file")[0];
  assert.equal(saveCall.args.defaultName, "Mix One.wav");
  assert.deepEqual(saveCall.args.filters, [{ name: "WAV", extensions: ["wav"] }]);
  const renderCall = tauri.commands("render_mix")[0];
  assert.ok(renderCall, "exportMix invokes render_mix");
  assert.deepEqual(renderCall.args, {
    stems: [
      {
        path: "/tmp/decoded-a.wav",
        gain_db: 6,
        pan: -0.5,
        mute: false,
        offset_ms: 100,
      },
    ],
    masterGainDb: -3,
    outputPath: "/tmp/mix-export.wav",
  });
  assert.equal(state.activeJobs, 0);
});
