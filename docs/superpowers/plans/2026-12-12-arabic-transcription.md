# Arabic Transcription Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a local, Arabic-first transcription tool using Cohere Transcribe 2 Nano, remove the English-only Whisper models, and expose transcription in the desktop app with timestamps and subtitle export.

**Architecture:** A new standalone `tafseel-asr` crate wraps CrispASR (`crispasr`) over the Cohere 2 GGUF model. The Tauri backend decodes any input with FFmpeg to 16 kHz mono float WAV, runs transcription on a blocking worker, and returns serializable segments. A new Transcribe view renders segments, copies text, and exports TXT/SRT/VTT.

**Tech Stack:** Rust, `crispasr` (CrispASR/ggml), Tauri v2, vanilla Vite frontend, `tafseel-engine` WAV helpers.

**Spec:** `docs/superpowers/specs/2026-12-09-arabic-music-models-design.md`

## Global Constraints

- Linux desktop first; do not add Android or Windows packaging work in this phase.
- No Python, PyTorch, cloud inference, telemetry, model rehosting, or automatic download.
- Models are downloaded by the user from the official page, then imported and SHA-256 verified by `ModelStore`.
- Arabic is the primary language; the default language mode is auto-detect, with Arabic and English hints available.
- 8 GB RAM is the practical target; Cohere 2 Nano Q8 is the default, Cohere 2B Q5 is optional.
- No git push, no remote, no release uploads. Everything stays local.
- Transcription must not block the UI; progress events update only the Transcribe view.
- Existing Clean Media and Music Stems flows must keep working.

## Review Focus

- **Long or quiet audio loses text.** Cohere must use its long-audio path and return all segments for a 30+ second file; verify no silent truncation.
- **Arabic text is mangled or reversed in the UI/export.** RTL text, punctuation, and timestamps must survive DOM rendering and SRT/VTT export.
- **A missing or incompatible model crashes the app.** Model load failure must return a clear error, not panic or close the window.
- **Progress is misleading.** Cohere may not emit per-window callbacks; the UI must show a truthful indeterminate state, never a fake percentage.
- **Transcription blocks or rerenders the app.** A running transcription must leave navigation and playback usable, and progress must not rebuild the whole view.

---

### Task 1: Validate and add the ASR runtime

**Files:**
- Create: `crates/tafseel-asr/Cargo.toml`
- Create: `crates/tafseel-asr/src/lib.rs`
- Modify: `apps/desktop/src-tauri/Cargo.toml`

**Interfaces:**
- Produces: `tafseel_asr::TranscribeModel`, `tafseel_asr::TranscribeOptions`, `tafseel_asr::Transcript`, `tafseel_asr::TranscriptSegment`.
- Consumes: `crispasr::Session`, `tafseel_engine::Audio`.

- [ ] **Step 1: Build a throwaway CrispASR spike**

```bash
mkdir -p /tmp/opencode/crispasr-spike/src
# Cargo.toml: crispasr = { git = "https://github.com/CrispStrobe/CrispASR", tag = "v0.8.59" }
# main.rs: open /tmp/opencode/models/cohere-transcribe-2-nano-q8_0.gguf
# and transcribe 16 kHz mono samples.
```

Run: `mise x rust@stable -- cargo run --release`
Expected: model opens, backend reports `cohere_v2`, and Arabic text is returned.

- [ ] **Step 2: Create the crate manifest**

`crates/tafseel-asr/Cargo.toml`:

```toml
[package]
name = "tafseel-asr"
version = "0.1.0"
edition = "2024"
license = "MIT"

[dependencies]
anyhow = "1"
tafseel-engine = { path = "../tafseel-engine" }
crispasr = { git = "https://github.com/CrispStrobe/CrispASR", tag = "v0.8.59" }
```

- [ ] **Step 3: Register the path dependency in the desktop shell**

Add to `apps/desktop/src-tauri/Cargo.toml`:

```toml
tafseel-asr = { path = "../../../crates/tafseel-asr" }
```

- [ ] **Step 4: Verify the crate builds**

Run: `cd apps/desktop/src-tauri && mise exec -- cargo check`
Expected: `Finished` with no errors. The first build compiles the CrispASR native library and may take several minutes.

- [ ] **Step 5: Commit**

```bash
git add crates/tafseel-asr apps/desktop/src-tauri/Cargo.toml apps/desktop/src-tauri/Cargo.lock
git commit -m "build: add CrispASR transcription runtime"
```

---

### Task 2: Catalog Cohere models and remove Whisper

**Files:**
- Modify: `crates/tafseel-core/src/catalog.rs`
- Modify: `assets/catalog/models.json`
- Modify: `apps/android/app/src/main/assets/catalog/models.json`
- Modify: `crates/tafseel-core/src/recommend.rs`
- Test: inline tests in `catalog.rs` and `recommend.rs`

**Interfaces:**
- Produces: `Engine::Cohere` (`cohere` in JSON, label `CrispASR (Cohere GGUF)`).
- Produces catalog ids `cohere-transcribe-2-nano-q8` and `cohere-transcribe-2-q5`.
- Consumes: `Task::Transcription`.

- [ ] **Step 1: Write the failing catalog test**

Add to `catalog.rs` tests:

```rust
#[test]
fn catalog_contains_arabic_cohere_models() {
    let catalog = ModelCatalog::builtin().unwrap();
    let ids: Vec<_> = catalog.models.iter().map(|model| model.id.as_str()).collect();
    assert!(ids.contains(&"cohere-transcribe-2-nano-q8"));
    assert!(ids.contains(&"cohere-transcribe-2-q5"));
    assert!(!ids.iter().any(|id| id.starts_with("whisper-")));
    let nano = catalog.find("cohere-transcribe-2-nano-q8").unwrap();
    assert_eq!(nano.engine, Engine::Cohere);
    assert_eq!(nano.task, Task::Transcription);
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `mise exec -- cargo test -p tafseel-core catalog_contains_arabic_cohere_models -v`
Expected: FAIL because the models and `Engine::Cohere` do not exist.

- [ ] **Step 3: Add `Engine::Cohere`**

Add the variant with serde name `cohere`, label `CrispASR (Cohere GGUF)`, and Display `cohere`.

- [ ] **Step 4: Replace the Whisper catalog entries**

Remove `whisper-tiny-en` and `whisper-base-en` from both catalog copies.
Add:

`cohere-transcribe-2-nano-q8`:
- name `Cohere Transcribe 2 Nano`
- version `1.0.0`
- task `transcription`
- engine `cohere`
- license `Apache-2.0`
- file `cohere-transcribe-2-nano-q8_0.gguf`
- URL `https://huggingface.co/cstr/cohere-transcribe-2.0-nano-GGUF/resolve/main/cohere-transcribe-2-nano-q8_0.gguf`
- size `504498240`
- SHA `190d17c4cc5eb57cea55d4b8dae41ec1c033c6f7e8a7bd1efcd526d0cc4e9037`
- platforms `["linux-x86_64", "windows-x86_64"]`
- min RAM 2048, recommended 4096, disk 700, RTF 0.35
- stems `["text"]`, quality 5, speed 4
- tags `["recommended", "arabic", "desktop"]`

`cohere-transcribe-2-q5`:
- name `Cohere Transcribe 2`
- version `1.0.0`
- same task/engine/license/platforms
- file `cohere-transcribe-2-q5_k.gguf`
- URL `https://huggingface.co/cstr/cohere-transcribe-2.0-GGUF/resolve/main/cohere-transcribe-2-q5_k.gguf`
- size `1517371360`
- SHA `f13ebce25f139a2cff7055b185a54238bc63f47f849ca41cedc5592a9761bb41`
- min RAM 4096, recommended 8192, disk 1800, RTF 0.8
- quality 5, speed 3, tags `["arabic", "desktop", "quality"]`

- [ ] **Step 5: Update recommendation tests**

Replace Whisper recommendation assertions with Cohere Nano on 8 GB and Cohere 2B as optional. Keep Bandit/BS assertions.

- [ ] **Step 6: Run the core suite**

Run: `mise exec -- cargo test -p tafseel-core -v`
Expected: all tests pass.

- [ ] **Step 7: Commit**

```bash
git add crates/tafseel-core/src/catalog.rs crates/tafseel-core/src/recommend.rs assets/catalog/models.json apps/android/app/src/main/assets/catalog/models.json
git commit -m "feat: replace English Whisper models with Arabic Cohere"
```

---

### Task 3: Add mono conversion for ASR input

**Files:**
- Modify: `crates/tafseel-engine/src/wav.rs`
- Test: inline test in `wav.rs`

- [ ] **Step 1: Write the failing mono test**

```rust
#[test]
fn mono_averages_stereo_channels() {
    let audio = Audio::from_channels(16_000, vec![vec![1.0, 0.5], vec![0.0, 0.5]]).unwrap();
    let mono = audio.mono().unwrap();
    assert_eq!(mono.channel_count(), 1);
    assert_eq!(mono.channels[0], vec![0.5, 0.5]);
}
```

Run: `mise exec -- cargo test -p tafseel-engine mono_averages_stereo_channels -v`
Expected: FAIL because `Audio::mono` does not exist.

- [ ] **Step 2: Implement `Audio::mono`**

Average all channels sample-by-sample; keep the sample rate. Reject audio with no channels via `bail!`.

- [ ] **Step 3: Run the engine tests**

Run: `mise exec -- cargo test -p tafseel-engine -v`
Expected: all tests pass.

- [ ] **Step 4: Commit**

```bash
git add crates/tafseel-engine/src/wav.rs
git commit -m "feat: add mono conversion for speech input"
```

---

### Task 4: Implement the transcription wrapper

**Files:**
- Create/Modify: `crates/tafseel-asr/src/lib.rs`
- Test: inline tests in `lib.rs`

**Interfaces:**
- Produces:

```rust
pub struct TranscribeOptions {
    pub threads: usize,
    pub language: Option<String>, // None = auto, "ar" = Arabic
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscriptSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Transcript {
    pub language: String,
    pub segments: Vec<TranscriptSegment>,
    pub text: String,
}

pub struct TranscribeModel { /* crispasr::Session */ }

impl TranscribeModel {
    pub fn load(path: &Path, threads: usize) -> Result<Self>;
    pub fn transcribe(&self, audio: &Audio, options: &TranscribeOptions) -> Result<Transcript>;
}
```

- [ ] **Step 1: Write failing pure tests**

```rust
#[test]
fn builds_srt_with_arabic_text() {
    let transcript = Transcript {
        language: "ar".into(),
        segments: vec![TranscriptSegment { start: 0.0, end: 2.5, text: "مرحبا".into() }],
        text: "مرحبا".into(),
    };
    let srt = transcript.to_srt();
    assert!(srt.starts_with("1\n00:00:00,000 --> 00:00:02,500\nمرحبا"));
}

#[test]
fn builds_vtt_timestamp() {
    let transcript = Transcript {
        language: "ar".into(),
        segments: vec![TranscriptSegment { start: 1.25, end: 3.0, text: "اختبار".into() }],
        text: "اختبار".into(),
    };
    assert!(transcript.to_vtt().contains("00:00:01.250 --> 00:00:03.000"));
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cd crates/tafseel-asr && mise x rust@stable -- cargo test -v`
Expected: compile failure because the types do not exist.

- [ ] **Step 3: Implement the wrapper**

- `Session::open_with_backend(path, "cohere_v2", threads as i32)`.
- Call `session.transcribe_with_language(&audio.channels[0], options.language.as_deref())`.
- Map each `SessionSegment` to `TranscriptSegment` in order.
- Join segment text with `\n` for `text`.
- Use `session.detected_language()` when available; otherwise `"unknown"`.
- Do not include word-level data in the first pass; segments carry timestamps.
- `to_srt` and `to_vtt` use `HH:MM:SS,mmm` / `HH:MM:SS.mmm`.

- [ ] **Step 4: Run the crate tests**

Run: `cd crates/tafseel-asr && mise x rust@stable -- cargo test -v`
Expected: all tests pass.

- [ ] **Step 5: Commit**

```bash
git add crates/tafseel-asr/src/lib.rs
git commit -m "feat: wrap Cohere transcription and subtitle export"
```

---

### Task 5: Add Tauri transcription commands

**Files:**
- Modify: `apps/desktop/src-tauri/src/main.rs`
- Test: `apps/desktop/src-tauri` `cargo check`/clippy

**Interfaces:**
- Produces commands `transcribe_audio` and `export_transcript`.
- Produces event `transcription-progress` with `{ fraction: f32, stage: String }`.
- Returns `Transcript` serialized by `tafseel-asr`.

- [ ] **Step 1: Write the failing command signature**

Add the structs and register placeholders:

```rust
#[tauri::command]
async fn transcribe_audio(
    app: tauri::AppHandle,
    model_path: String,
    input_path: String,
    language: Option<String>,
) -> Result<tafseel_asr::Transcript, String> { todo!() }

#[tauri::command]
fn export_transcript(path: String, contents: String) -> Result<(), String> { todo!() }
```

Run: `cd apps/desktop/src-tauri && mise exec -- cargo check`
Expected: compiles with `todo!()` placeholders and the handlers registered.

- [ ] **Step 2: Implement `transcribe_audio`**

- `spawn_blocking`.
- Load `TafseelSettings`.
- Decode with `decode_to_wav(&input_path, &temporary, 16_000)`.
- Read WAV, `mono()`, delete temp.
- Emit `transcription-progress` `0.05` stage `Loading model`.
- `TranscribeModel::load(Path::new(&model_path), settings.effective_threads())`.
- Emit `0.15` stage `Transcribing`.
- `transcribe(&audio, &TranscribeOptions { threads, language })`.
- Emit `1.0` stage `Done`.
- On error emit stage `Failed` and return the error.

- [ ] **Step 3: Implement `export_transcript`**

Create parent directories if needed and write `contents` as UTF-8 to `path`. Return a readable error with the path on failure.

- [ ] **Step 4: Register both commands**

Add `transcribe_audio` and `export_transcript` to `tauri::generate_handler!`.

- [ ] **Step 5: Verify the backend**

Run: `cd apps/desktop/src-tauri && mise exec -- cargo clippy -- -D warnings`
Expected: clean.

- [ ] **Step 6: Commit**

```bash
git add apps/desktop/src-tauri/src/main.rs apps/desktop/src-tauri/Cargo.lock
git commit -m "feat: add local transcription commands"
```

---

### Task 6: Build the Transcribe view

**Files:**
- Create: `apps/desktop/src/app/transcript.js`
- Create: `apps/desktop/src/app/views/transcribe.js`
- Test: `apps/desktop/tests/transcript.test.mjs`
- Modify: `apps/desktop/src/app/state.js`
- Modify: `apps/desktop/src/app/router.js`
- Modify: `apps/desktop/src/app/nav.js`
- Modify: `apps/desktop/src/app/views/home.js`
- Modify: `apps/desktop/src/styles.css`

**Interfaces:**
- Consumes: `invoke("transcribe_audio")`, `invoke("export_transcript")`, `listen("transcription-progress")`, `open` dialog/save.
- Produces: `formatTimestamp`, `toSrt`, `toVtt`, `plainText`.

- [ ] **Step 1: Write failing frontend helper tests**

In `tests/transcript.test.mjs`, assert:
- `formatTimestamp(65.5)` is `01:05.5`.
- `toSrt([{start:0,end:2.5,text:"مرحبا"}])` contains `00:00:00,000 --> 00:00:02,500` and the text.
- `toVtt` starts with `WEBVTT` and uses a dot in the timestamp.
- `plainText` joins segment text with newlines.

Run: `cd apps/desktop && npm test`
Expected: FAIL because `transcript.js` does not exist.

- [ ] **Step 2: Implement `transcript.js`**

Pure functions only; no Tauri imports. Use the same timestamp formatting as the Rust wrapper.

- [ ] **Step 3: Add state**

`state.transcribe = { inputPath, inputName, modelId, language: "auto", running: false, stage: "", progress: 0, result: null }`.

- [ ] **Step 4: Add the view**

`views/transcribe.js`:
- Header `Transcribe`, description “Speech to text, local and private.”
- Source file row with Choose file (`wav/flac/mp3/m4a/aac/mp4/mkv/mov/webm`).
- Model select from installed `transcription` models; note if none.
- Language select: Auto detect, Arabic, English.
- Run button; disabled without file/model or while running.
- Stage line; indeterminate progress while running when `progress` is 0 or 1.
- Result: language label, segment list with `formatTimestamp` and text, total segments; Copy, Export TXT, Export SRT, Export VTT.
- `export` uses `open({ save: true, defaultPath })` and `invoke("export_transcript", { path, contents })`.
- `listen("transcription-progress")` updates only status/progress nodes when the tab is `transcribe`.

- [ ] **Step 5: Wire navigation and Home**

- Add `transcribe` to `VIEW_TABS` in `nav.js`.
- Add `transcribe` to router `VIEWS`.
- Add a fourth Home action **Transcribe** with caption “Speech to text”, calling `setTab("transcribe")`.
- Keep Home free of vertical scrolling at 749×814 and 1440×900.

- [ ] **Step 6: Add styles**

Add `.transcribe-*`, `.segment-list`, `.segment-row`, `.segment-time`, `.segment-text`, `.transcript-actions`, `.transcript-language` using existing flat tokens. Do not add gradients or shadows.

- [ ] **Step 7: Run frontend tests and build**

Run: `cd apps/desktop && npm test && npm run build`
Expected: all tests pass; build includes a `transcribe` chunk.

- [ ] **Step 8: Commit**

```bash
git add apps/desktop/src/app/transcript.js apps/desktop/src/app/views/transcribe.js apps/desktop/tests/transcript.test.mjs apps/desktop/src/app/state.js apps/desktop/src/app/router.js apps/desktop/src/app/nav.js apps/desktop/src/app/views/home.js apps/desktop/src/styles.css
git commit -m "feat: add Transcribe view with subtitle export"
```

---

### Task 7: Documentation, real Arabic verification, and install

**Files:**
- Modify: `docs/model-catalog.md`
- Modify: `docs/architecture.md`
- Modify: `THIRD_PARTY_LICENSES.md`
- Modify: `README.md` only if the model list appears there
- Install: `apps/desktop/scripts/install-linux.sh`

- [ ] **Step 1: Update docs**

- Model catalog: Cohere nano and 2B replace Whisper; record Arabic WER and sizes.
- Architecture: transcription path is FFmpeg → 16 kHz mono → CrispASR Cohere.
- Licenses: Cohere weights Apache-2.0; CrispASR MIT.

- [ ] **Step 2: Import the real model and run the installed app**

```bash
mise exec -- cargo run -p tafseel-cli -- models import \
  --model cohere-transcribe-2-nano-q8 \
  /tmp/opencode/models/cohere-transcribe-2-nano-q8_0.gguf
cd apps/desktop && ./scripts/install-linux.sh
```

- [ ] **Step 3: Verify a real Arabic clip**

Use `/home/moaaz/Downloads/run-1796838318111549871/vocals.wav` (Arabic song vocal stem) or another Arabic speech clip.

- Open Transcribe, choose the file, select Arabic, run.
- Confirm Arabic text appears, segments have timestamps, and copy/export work.
- Confirm Clean Media and Music Stems still work.
- Record runtime and peak memory.

- [ ] **Step 4: Run the full gate**

```bash
mise exec -- cargo fmt --check
mise exec -- cargo clippy --workspace --all-targets -- -D warnings
mise exec -- cargo test -p tafseel-core -p tafseel-engine
cd apps/desktop && npm test && npm run build
cd apps/desktop/src-tauri && mise exec -- cargo clippy -- -D warnings
```

Expected: clean.

- [ ] **Step 5: Commit**

```bash
git add docs/model-catalog.md docs/architecture.md THIRD_PARTY_LICENSES.md
git commit -m "docs: document Arabic transcription models"
```

---

## Self-Review

- Spec coverage: Phase B model replacement, runtime, Transcribe view, timestamps, copy/export, and removal of Whisper are covered.
- Type consistency: `Transcript`/`TranscriptSegment` names are shared by the ASR crate, Tauri command, and frontend helpers.
- Review Focus: long audio, RTL, missing model, truthful progress, and non-blocking UI each have a task or verification step.
- Out of scope: Phase C speech separation, Android transcription UI, Windows packaging, and automatic model download.
