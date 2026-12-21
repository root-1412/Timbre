# Tafseel Linux Studio Redesign

**Date:** 2026-12-09  
**Status:** Proposed — awaiting approval  
**Scope:** Linux desktop only. Android and Windows stay out of this phase.

## Intent

Tafseel is a local audio workspace: the user brings their own models, and the app helps them clean audio, work with stems, and finish a project without sending media anywhere.

The current Linux build works, but it feels slow and looks like a generic AI dashboard. It exposes hardware diagnostics as a wall of stats, has no real home screen, and only exposes model management plus one Clean Media screen. The user wants a calm, fast, workstation-like app that starts clean, hides the machinery, and gives them the tools they actually use.

This design covers the whole Linux studio pass: the new shell, the performance work, the theme/customization system, and the six approved tools.

## Goals

- Make first paint fast and tab switching immediate. No full hardware scan should block the first screen.
- Give the app a real Home screen with the logo, name, and a clean starting point.
- Keep the header to Home, Models, Studio, a Tools menu, and the Settings gear.
- Hide the hardware stat wall. Show a short "this machine" summary and the models that actually fit it.
- Remove the generic AI-dashboard look: no gradient glows, floating marketing cards, AI badges, or vague "powered by AI" copy.
- Add deeper themes and real customization: theme, accent, density, corner radius, motion, font scale, processing threads.
- Add the approved tools: Stem Mixer, Audio Editor, Loudness/Batch/Silence, Transcribe + subtitles, Spectrogram + inspector, and a Karaoke preset.
- Keep everything local. No telemetry, no cloud processing, no model rehosting.
- Preserve the tested Rust core: hardware probe, catalog, recommendations, model store, update check, Bandit separation.

## Non-goals

- No PyTorch/Python sidecar. New research models such as BS-RoFormer, AudioSR, VoiceFixer, and Resemble Enhance are out of scope for this pass unless the user explicitly approves a separate sidecar project.
- No Android or Windows work in this phase.
- No full DAW: no MIDI, automation lanes, VST hosting, or multitrack recording.
- No video editing beyond the existing Clean Media audio path.
- No cloud accounts, sync, telemetry, or crash reporting.
- No bundled or rehosted models. The catalog remains a recommendation and verification layer.

## Anti-goals

These would make the work a failure even if it technically runs:

- A Home screen that is just another dashboard with cards and gradients.
- A first screen that waits on `System::new_all()` before it can paint.
- Hiding hardware by deleting the information entirely; the user still needs to know why a model is or is not recommended.
- Adding tools as dead menu items that cannot complete a real export.
- Breaking model import, verification, or separation while redesigning the shell.
- Making the app heavier by adding a UI framework or a Python runtime.

## Constraints

- Tauri v2 with the existing Rust workspace. The desktop app stays outside the root workspace and builds with its own lockfile.
- Frontend stays plain HTML/CSS/ES modules with Vite. No Preact/React/Slint rewrite.
- ONNX Runtime stays the inference runtime for ONNX models. FFmpeg stays a separate executable. Whisper uses a Rust binding when transcription lands.
- Linux data lives under `~/.local/share/Tafseel`:
  - `models/` — verified model store
  - `separations/` — Clean Media runs
  - `projects/` — mixer and editor projects
  - `cache/` — waveform peaks, converted audio, spectrogram tiles
  - `settings.json` — backend preferences (processing threads, output folder, update behavior)
- Preference ownership is split deliberately:
  - **localStorage** owns visual preferences that must apply before the first paint to avoid a theme flash: theme, accent, density, radius, motion, font scale, last tab.
  - **settings.json** owns preferences the Rust side needs: processing threads, default output folder, and update behavior.
  - There is no duplicate key. Existing localStorage keys (`tafseel.theme`, `tafseel.accent`, `tafseel.tab`) are kept and read as-is; no migration is needed.
  - If localStorage is unavailable, the app uses the default visual theme and continues.
- Network is only for update checks and pages the user explicitly opens. No background model downloads.
- Nothing is pushed to a remote. The app is built and installed locally.
- The existing Bandit pipeline, catalog schema, and model store behavior are contracts; refactors must keep their tests green.

## Approaches Considered

### A. Modular vanilla Tauri studio — chosen

Keep Tauri and the Rust backend. Split the frontend into ES modules per workspace, keep CSS variables as the theme system, use Web Audio for playback and Rust/FFmpeg for rendering/export. Add one cached dashboard command and lazy-load heavy tool modules.

**Why chosen:** lowest risk, preserves the tested core, no new runtime, smallest startup cost, and full control over the workstation look. The trade-off is more manual UI code and a need for clear module boundaries.

### B. Same backend with Preact

A small component framework would make seven tools easier to state-manage. It adds a few KB and a build convention, but it is a migration before any user-visible work and the app is still small enough to structure with modules. Rejected for this pass.

### C. Native UI rewrite with Slint or egui

Best possible startup and memory, but it throws away the current UI, makes waveform/timeline editing much harder, and loses the CSS theme system. Rejected.

## Architecture

### Frontend modules

`apps/desktop/index.html` becomes one shell:

```html
<header id="app-header">...</header>
<main id="view"></main>
<div id="toast-host"></div>
```

`apps/desktop/src/main.js` becomes a small bootstrap:

- create the state store
- install the router
- render the shell
- load the initial dashboard payload
- register global shortcuts

New modules under `apps/desktop/src/`:

- `app/state.js` — tiny observable store: `get()`, `set(patch)`, `subscribe(fn)`.
- `app/router.js` — tab state, query-string deep links, history, keyboard navigation.
- `app/shell.js` — header, nav, settings/update actions, toast host.
- `app/views/home.js`
- `app/views/models.js`
- `app/views/studio.js`
- `app/views/mixer.js`
- `app/views/editor.js`
- `app/views/loudness.js` (Loudness, Silence, and Batch modes in one workspace)
- `app/views/transcribe.js`
- `app/views/inspector.js`
- `app/views/karaoke.js`
- `app/views/settings.js`
- `app/components/` — reusable pieces: transport, meter, slider, select, dialog, empty state, progress.
- `audio/web-audio.js` — decode, schedule, transport, per-stem gain/pan.
- `audio/waveform.js` — canvas drawing and hit testing.
- `format.js` — bytes, time, dB, LUFS, durations.

Heavy views are dynamically imported when first opened:

```js
const { renderMixer } = await import("./app/views/mixer.js");
```

This keeps the Home/Models path light. The shell renders immediately; each view can show a skeleton while its data arrives.

### Navigation

Primary header: **Home · Models · Studio · Tools ▾ · ⚙**.

`Tools` is a menu, not a seventh permanent tab. It lists all six approved tools:

- Stem Mixer
- Audio Editor
- Loudness & Batch — one workspace with **Loudness**, **Silence**, and **Batch** modes
- Transcribe
- Inspector
- Karaoke

This keeps the header readable and matches the user's request for Home, Models, Studio, and Settings in the header. Each tool opens as its own workspace with a Home/back control. Karaoke is its own screen, not a hidden Studio preset; it is simply gated on the 4-stem engine being ready.

Keyboard:

- `1` Home, `2` Models, `3` Studio
- `←` / `→` move through the primary tabs
- `t` cycles the theme
- `Esc` closes menus/dialogs; `Space` toggles transport when a transport is focused

Deep links remain supported:

- `?tab=home|models|studio|mixer|editor|loudness|transcribe|inspector|karaoke|settings`
- `?theme=amoled&accent=cyan`
- `?tab=studio&input=/path/file&autorun=1` for smoke tests
- `?debug=1` shows timing and state diagnostics

`loudness` opens the Loudness & Batch workspace; `?mode=loudness|silence|batch` selects its mode. Unknown tabs fall back to Home instead of erroring.

### Backend state and commands

Add one dashboard command and cache the expensive work.

- `AppState` holds:
  - `hardware: OnceLock<HardwareProfile>` (or `Mutex<Option<...>>`)
  - `catalog: OnceLock<ModelCatalog>`
  - `platform_key: &'static str` from `std::env::consts`
- `get_dashboard` is `async`, runs the first hardware probe on `spawn_blocking`, and returns one payload:
  - `hardware` summary (not the full stat wall)
  - `catalog`
  - `tasks` / recommendations
  - `installed`
- `probe_hardware` remains available for diagnostics/CLI but is not called by the boot path.
- `recommend_models(task)` reuses the cached hardware and catalog.
- `check_update` uses the compile-time platform key, not a new hardware probe.
- `list_installed_models` stays cheap; the dashboard includes it so the first render needs one call.

Hardware detection itself becomes cheaper:

- Use `System::new()` plus the specific refreshes needed for CPU brand/RAM, not `new_all()` plus `refresh_all()`.
- Get free disk space for the data directory with `fs2::available_space` instead of enumerating every disk.
- Keep the full profile for CLI/doctor and diagnostics, but send only the summary the UI needs.

### Data and project files

- Backend settings: `settings.json` in the app data dir, with defaults if missing or invalid. Visual preferences stay in localStorage.
- Mixer project JSON:
  - version, created/updated, name
  - stem entries: source path, display name, role, gain dB, pan, mute, solo, offset ms
  - master gain, loop start/end
- Editor project JSON:
  - source entries and content hashes
  - clip list: source, in/out ms, timeline start, gain, fades
  - playhead, zoom
- Autosave after edits, with an explicit Save and recent-project list.
- Never overwrite source audio. Exports go to a chosen folder with a suffix.

### Audio playback

Use Web Audio in the webview:

- `AudioContext` with one master gain.
- Every imported format (WAV/FLAC/MP3/M4A) is decoded through FFmpeg to a cached 48 kHz stereo float WAV first, then loaded into an `AudioBuffer`. This avoids depending on webview/GStreamer codec support and gives one consistent sample clock.
- One `AudioBufferSourceNode` per stem, all started against the same `startTime`, with per-stem offset and gain/pan nodes.
- Transport owns play/pause/seek/loop; each source is rescheduled on seek.
- Stop and disconnect sources cleanly on view exit.
- Full-buffer playback is capped at **10 minutes per stem** and 8 stems. That is roughly 0.22 GB per stem and 1.8 GB at the worst case; the app warns before reaching it.
- Beyond the cap, the mixer offers **Preview mixdown**: Rust renders the current settings to one stereo preview file, which the webview plays as a single buffer. Live per-stem controls remain available; changes are re-rendered on demand, not continuously.
- A streaming/segmented engine is a later improvement, not part of this pass.

### Rendering and export

Export and analysis are Rust/FFmpeg work, not Web Audio offline rendering:

- `tafseel-engine` gains:
  - `mix.rs` — sample-aligned stem mix, gain/pan/mute/solo/offset, master gain, loop render, WAV output.
  - `edit.rs` — trim, split, fade, gain, clip sequence rendering.
  - `analysis.rs` — peaks, RMS, true peak, silence ranges, loudness, spectrogram tiles.
- Desktop commands:
  - `mix_stems(project, output_path, format)`
  - `export_edit(project, output_path, format)`
  - `analyze_audio(path, options)`
  - `normalize_loudness(paths, target, output_dir)`
  - `trim_silence(paths, threshold, output_dir)`
  - `batch_convert(paths, format, output_dir)`
  - `transcribe(path, model_path, language, output_path)`
  - `karaoke(path, model_path, output_dir)`
- Decode through FFmpeg to 48 kHz stereo float WAV for processing unless a source-rate path is needed. Encode WAV/FLAC/MP3/M4A through FFmpeg.
- Long-running commands run on `spawn_blocking`, stream progress events, and expose a cancel flag. A separate worker process remains the long-term isolation plan if ONNX Runtime instability appears; it is not required for the first shell/performance phase.

### Audio analysis cache

Waveforms and spectrograms are computed once and cached by source identity:

- key: canonical path + size + modified time + analysis options
- value: peak buckets, RMS, loudness, silence ranges, spectrogram tile data
- store under `cache/`; invalidate when the source changes
- the editor and inspector request only the resolution they need (e.g., 2048 peak buckets, 1200 spectrogram columns)

## Screen design

### Home

The opening screen is deliberately sparse:

```text
┌──────────────────────────────────────────────┐
│  ▮ Tafseel      Home  Models  Studio  Tools ⚙│
│                                              │
│                                              │
│                 Tafseel                     │
│          Your local audio workspace          │
│                                              │
│                                              │
│                        Start a project  →    │
│                        Clean audio      →    │
└──────────────────────────────────────────────┘
```

- No stat cards, no model cards, no marketing sections.
- The logo/name is the visual anchor.
- The only start controls sit bottom-right: **Start a project** opens the Mixer/Editor project chooser; **Clean audio** opens Studio.
- A small recent-projects line may appear bottom-left only when projects exist, and stays visually quiet.
- Header and Home use flat, solid surfaces.

### Models

- One short machine line: e.g. `32 GB RAM · 8 cores · 180 GB free`.
- A short sentence explaining that recommendations are filtered for this machine.
- Models are grouped by whether a tool in this build can use them:
  - **Ready now:** Clean media models used by Studio.
  - **Arrives with its tool:** Music stems for Karaoke, and Whisper for Transcribe. These may be installed ahead of the tool because the tool is part of this pass.
  - **Not in this build:** Denoise (DeepFilterNet) and Isolation (SAM Audio) are collapsed and have no install action. They stay in the catalog/CLI but are not presented as usable until their engines exist.
- Each ready/arriving card shows: model name, size, RAM requirement, relative speed, license, and one action:
  - **Install page** opens the model's page.
  - **Add model file/folder** verifies and imports.
- No card is a dead end: every install action leads to a tool that exists in this pass, or is explicitly marked as arriving with a named tool.
- Installed models are shown as a compact list with verify/remove.
- "Why this model?" expands to the compatibility reasons and warnings.
- Hardware details (CPU brand, features, exact detection) move to Settings > About / Diagnostics.
- Low-RAM/low-disk warnings stay visible but short.

### Studio

Existing Clean Media flow, restyled:

- Choose source, choose installed clean-media model, Separate.
- Progress with stage and percentage.
- Result: output folder, four stem rows with playback, peak clean.
- Actions: Open folder, Send stems to Mixer, Open clean in Editor, Reveal in Files.
- **Send stems to Mixer** opens a new mixer project with the three component stems only: dialogue, music, effects. `clean` is not included by default because it already contains dialogue + effects; the user can add it manually as a fourth stem if they want it.
- If no model is installed, show the install/add path cleanly.

### Stem Mixer

- Import 2–8 stems (WAV/FLAC/MP3/M4A).
- Role detection from filenames: vocals, drums, bass, guitar, keys, other.
- Track strip: name, role, mini waveform, mute, solo, gain, pan, offset.
- Transport: play/pause, seek, loop region, master gain.
- Sample-aligned playback; offset range ±500 ms.
- Export: WAV 16/24-bit; FLAC/MP3/M4A via FFmpeg.
- Save/load project; recent projects.
- No new model required.

### Audio Editor

- Single-track clip sequence.
- Waveform with trim handles and exact millisecond fields.
- Split at playhead, delete, reorder.
- Fade in/out, per-clip gain, clip gain envelope optional later.
- Undo/redo (target 50 steps).
- Speed 0.5–2.0 is a **clip property that affects export**, not a preview-only control.
- In this first cut, speed is varispeed: it changes duration and pitch together. Preview uses Web Audio `playbackRate`; export uses the matching FFmpeg rate/resample path, so what you hear is what you export.
- Pitch shift independent of speed is deferred. Do not offer a pitch control that silently does nothing on export.
- Export WAV/FLAC/MP3/M4A.
- Source files are copied content-addressed or referenced with a hash; never modified in place.

### Loudness & Batch

One workspace with three modes:

- **Loudness:** normalize to -14 / -16 / -23 LUFS, true peak -1.5 dBTP. Two-pass FFmpeg `loudnorm`; show before/after loudness.
- **Silence:** trim silence with threshold and minimum-duration controls; preview the detected ranges.
- **Batch:** convert a file list or folder to WAV/FLAC/MP3/M4A.
- Outputs use a suffix and never overwrite originals.
- Batch progress and per-file results.
- Deep link: `?tab=loudness&mode=loudness|silence|batch`.

### Transcribe + Subtitles

- Choose audio and an installed Whisper Tiny/Base model.
- This pass is **English-only** because the catalog ships `ggml-tiny.en.bin` and `ggml-base.en.bin`. The UI shows "English" rather than a language dropdown that cannot be honored.
- Run with progress; show segments with timestamps.
- Export SRT, VTT, or plain text.
- No editing of the audio here; "Open in Editor" is a link.
- Multilingual Whisper models and language selection are a later catalog addition, not part of this pass.

### Spectrogram + Inspector

- Waveform and STFT spectrogram on one timeline.
- Playhead, seek, zoom.
- Readouts: duration, sample rate, channels, peak, RMS, approximate LUFS, clipping count.
- Silence map and optional silence trimming shortcut.
- This is an inspector, not a claim of AI/lossless detection.

### Karaoke

- Uses an installed music-4stem model. The reference path is **Open-Unmix XL (UMXL)** because it is MIT-licensed and small enough for the 8 GB target; Demucs is an optional second path if its ONNX export validates.
- Produces vocals and instrumental stems; preview and export.
- This requires a 4-stem engine. The current engine only runs Bandit's 3-stem clean-media pipeline, so Karaoke is last and gated on validating the 4-stem ONNX path.
- **Karaoke is best-effort, not a blocker.** If UMXL validation fails or quality/latency is unacceptable, the other five tools ship and Karaoke stays hidden behind a "not available in this build" state. It is not allowed to delay the rest of the pass indefinitely.
- Validation bar: a 30–60 s music fixture produces four stems with no NaNs/clipping, the vocal stem contains the lead vocal, the instrumental stem audibly reduces it, and runtime is usable on this machine (target RTF ≤ 10). One reference model is enough; both UMXL and Demucs are not required.
- If the model is not installed, show the same install/add flow as Models.

## Themes and customization

The theme system uses CSS variables on `<html>`:

```css
:root[data-theme="dark"] { --bg: ...; --panel: ...; --line: ...; --text: ...; --muted: ...; }
:root[data-accent="cyan"] { --accent: ...; --accent-soft: ...; }
:root[data-density="compact"] { --space: ...; --row-height: ...; }
:root[data-radius="square"] { --radius: ...; }
:root[data-motion="reduced"] { --transition: 0ms; }
```

Themes:

- Existing: System, Dark, AMOLED, Midnight, Light.
- Add: Nord, Gruvbox, Catppuccin Mocha, Tokyo Night, Rosé Pine, Solarized Light, Paper, High Contrast.
- Accents: existing mint/blue/violet/amber/rose/cyan/lime/orange, plus a custom hex color.
- Customization controls: density (compact/comfortable), corner radius (square/soft/round), motion (full/reduced), font scale (90/100/110%).
- Theme cards show a real preview surface and accent swatch; selecting applies immediately.
- Store under localStorage keys `tafseel.theme`, `tafseel.accent`, `tafseel.density`, `tafseel.radius`, `tafseel.motion`, `tafseel.fontScale`, `tafseel.tab`.
- These are applied synchronously before the first render so the chosen theme does not flash.
- Deep links and keyboard `t` remain.

Design language:

- Flat matte surfaces, 1px lines, restrained shadows.
- No radial background glows, no floating gradient blobs, no glassmorphism.
- One accent used for focus/action/playhead, not for decoration everywhere.
- Monospace for time, dB, and technical readouts; humanist sans for labels.
- Real audio-workstation vocabulary: transport, gain, pan, loop, render, export. Avoid "AI magic" language.

## Performance plan

### Startup

1. Replace the four boot invocations with one `get_dashboard`.
2. Cache hardware and catalog in backend state.
3. Make the dashboard command async and move the probe to `spawn_blocking`.
4. Render the shell and Home immediately; show a quiet skeleton for model data.
5. Lazy-load heavy views and defer update checking until after first paint (and only silently).
6. Remove CSS gradients/glows; keep transitions ≤150 ms; no backdrop filters.
7. Avoid full re-render on progress; update only the progress node and status text, throttled to animation frames.

### Hardware probe

- `System::new()` + targeted refreshes rather than `new_all()` + `refresh_all()`.
- Free disk via `fs2::available_space(data_dir)`.
- Store the profile once; `check_update` uses compile-time OS/arch.

### Separation / processing

- Default processing threads: 4, matching the measured best on this machine; expose Auto/2/4/6/8 in Settings.
- Verify ONNX session graph optimization settings and avoid re-loading the model per run.
- Keep chunk/overlap options configurable for diagnosis; default 6 s / 1 s.
- Reuse decoded WAV/peaks from cache where safe.
- Measure release builds, not debug, before claiming speed improvements.

### Budgets

- Cold start to Home: under ~1.2 s on this machine.
- Warm start to Home: under ~500 ms.
- Tab switch: under ~100 ms for already-loaded views; skeleton under ~50 ms for new ones.
- Separation: no regression from the current release; target at least 10% faster after session/caching work.
- UI stays responsive during processing; progress updates at least twice per second.

## Testing and verification

- `cargo test` for core, engine, mixer, editor, analysis, settings.
- `cargo clippy` and `cargo fmt --check`.
- `npm run build` for the frontend.
- Tauri build through `apps/desktop/scripts/install-linux.sh`.
- Manual smoke tests:
  - Home/header/tabs/keyboard/deep links.
  - Theme/accent/density/radius/motion persistence.
  - Models recommendations, install page, add file/folder, verify, remove.
  - Studio separation end-to-end and playback of all four stems.
  - Mixer: import 2–8 stems, align, mute/solo/gain/pan/offset, loop, export, reload project.
  - Editor: trim/split/fade/gain/reorder/undo/redo/export.
  - Loudness/batch/silence on a folder, with before/after readouts.
  - Transcribe on a short clip, SRT/VTT validity.
  - Inspector: waveform/spectrogram/readouts/clipping.
  - Karaoke only after the 4-stem engine is validated.
- Audio assertions use synthetic fixtures with known peak/RMS/gain so exports can be checked numerically.
- No claim of completion without command output and a running-app check.

## Delivery order

1. **Foundation:** design approval, performance refactor, `get_dashboard`, cached state, shell, Home, header, router, themes/customization, Settings.
2. **No-model tools:** Stem Mixer, Inspector, Loudness & Batch (Loudness/Silence/Batch modes).
3. **Editor:** clip model, waveform canvas, trim/split/fades/gain/undo/export.
4. **Transcribe:** English Whisper runtime, segment UI, SRT/VTT export.
5. **Karaoke:** 4-stem engine validation and the karaoke screen; best-effort, never blocks phases 1–4.

Each phase should leave the app buildable and usable. Do not merge a phase that breaks the existing model/separation flows.

## Risks and mitigations

- **Web Audio memory with long stems.** Full-buffer cap at 10 minutes per stem; warn; offer a rendered preview mixdown; a streaming engine is later work.
- **UMXL/Demucs ONNX validation.** Gate Karaoke on a real file test; UMXL is the reference path; do not advertise it before the engine works.
- **Whisper model/runtime format.** Use ggml models from the catalog and a Rust binding; validate Tiny before Base.
- **FFmpeg availability and codecs.** Detect FFmpeg at startup; disable unsupported export formats with a clear message.
- **Vanilla JS growth.** Keep views isolated behind a small store and component helpers; no cross-view DOM reaching.
- **Theme sprawl.** Themes are token sets only; no per-theme component overrides.
- **ONNX Runtime crash isolation.** The first pass uses `spawn_blocking`; if instability appears, move inference to a worker process without changing the UI contract.

## What is left to the builder

- Exact palettes and preview styling for the new themes.
- Exact component layout inside each tool (within the described behavior).
- Whether the first release uses a worker process for inference or keeps `spawn_blocking`.
- Test fixture details and the precise numeric tolerances for audio assertions.
- The final visual polish pass after the functional tools are in place.

## Builder-check decisions

These were the open points after the reviewer read the document; they are settled here as the builder's calls:

- **Navigation:** all six tools live under the Tools menu. Loudness & Batch is one workspace with three modes. Karaoke has its own screen.
- **Preferences:** localStorage owns visual preferences for no-flash startup; `settings.json` owns backend preferences. No duplicate keys.
- **Models:** only models with a tool in this pass are actionable. Denoise and Isolation are collapsed and have no install action until their engines exist.
- **Mixer envelope:** full-buffer playback is capped at 10 minutes per stem; longer material uses a rendered preview mixdown.
- **Karaoke:** best-effort and last. UMXL is the reference model; failure hides Karaoke instead of blocking the other tools.
- **Studio handoff:** sends dialogue, music, and effects; `clean` is not included by default.
- **Editor speed:** varispeed, rendered into export, with matching preview; independent pitch shift is deferred.
- **Transcription:** English-only in this pass, matching the `.en` catalog models.
- **Playback codecs:** all imported formats decode through FFmpeg to a cached WAV, so playback does not depend on webview codec support.
