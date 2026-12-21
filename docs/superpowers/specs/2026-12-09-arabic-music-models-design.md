# Arabic-first models and music stems — design

Date: 2026-12-09
Status: draft for approval
Scope: Phase A (music stems), with Phase B and C defined for context.

## Intent

The user's current results are poor because the catalog pairs the wrong models with the wrong jobs:

- The song test used **Bandit**, a clean-media model for dialogue / music / effects. It is not a music 4-stem separator.
- The only transcription models are **Whisper Tiny/Base `.en`**, which are English-only and cannot serve Arabic.

The user wants the weak models replaced, Arabic treated as the primary language, and Bandit kept only as a fast low-spec clean-media fallback.

The user chose **order A**: fix music stems first with BS-RoFormer, then add Cohere Arabic transcription, then add MossFormer2 speech separation.

## Goals

- Give music a real 4-stem separator: **BS-RoFormer 4-stem rhythm**, with drums, bass, other, and vocals.
- Remove the weak music models (Demucs v4 ONNX and Open-Unmix XL) from the catalog.
- Keep **Bandit** as the clean-media fallback for low-RAM machines.
- Add a **Music Stems** mode to Studio that is clearly separate from Clean Media.
- Make music-stem results saveable/reopenable as Projects and playable in the app.
- Leave the architecture ready for Cohere (Phase B) and MossFormer2 (Phase C) without another catalog rewrite.

## Non-goals

- No cloud inference, telemetry, rehosting, or automatic model download.
- No PyTorch/Python sidecar.
- No Windows/Android packaging work in Phase A; Linux desktop first.
- No full audio-editor or mixer changes.
- No MossFormer2 UI or speech-separation task in Phase A.
- No attempt to make BS-RoFormer real-time; it is an offline worker.

## Anti-goals

- Shipping a catalog entry that no tool can use.
- Removing Bandit and leaving low-RAM machines with no clean-media option.
- Pretending a 269 MB model is a drop-in replacement for Bandit; they solve different tasks.
- Showing “Ready” for legacy installed models that the current build cannot run.
- Hiding a failed model load behind a generic progress bar.

## Constraints

- Rust/Tauri desktop app at `/run/media/moaaz/Data/Projects/Tafseel`.
- ONNX inference through the existing `ort` crate; no Python.
- Catalog at `assets/catalog/models.json`, with the Android copy at `apps/android/app/src/main/assets/catalog/models.json`.
- No git push, no remote, no release uploads. Everything stays local.
- 8 GB RAM is the practical target; the model must fit and be usable on CPU.
- The app must remain usable while separation runs; progress updates must not rerender the whole app.
- Model files are downloaded by the user from the model's official page, then imported and SHA-256 verified by the existing ModelStore.

## Approaches considered

### A — Staged: music first, then Arabic transcription, then speech separation (chosen)

Phase A replaces the music models and adds a BS-RoFormer pipeline. Phase B adds Cohere and the Transcribe screen. Phase C adds MossFormer2 and a speaker-separation screen.

Why: it fixes the immediate song-separation complaint first, proves the new 44.1 kHz host-STFT ONNX path before adding a second new runtime, and keeps each release testable.

Trade-off: Arabic transcription waits for Phase B. The English-only Whisper entries remain temporarily until Cohere is usable, because removing them now would leave the Transcribe task with no model and no working tool.

### B — Arabic transcription first

Add Cohere and the Transcribe screen first, then BS-RoFormer.

Why not: the user's immediate complaint is bad stem separation, and Cohere adds both a new runtime and a new screen. It delays the visible fix.

### C — Big-bang

Add Cohere, BS-RoFormer, MossFormer2, and all screens before testing.

Why not: three new runtimes at once, much harder to isolate failures, and a long period with no usable build.

## Phases

### Phase A — music stems (this design)

- Add BS-RoFormer 4-stem to the catalog.
- Remove Demucs and Open-Unmix from the catalog.
- Keep Bandit as clean-media fallback.
- Add Studio **Clean Media / Music Stems** mode switch.
- Add `run_music_separation` Tauri command and a 44.1 kHz host-STFT/iSTFT engine.
- Save/open music-stem projects.
- Verify with a real music fixture and playback.

### Phase B — Arabic transcription

- Add Cohere 2 Nano Q8 (default) and Cohere 2B Q5 (quality option).
- Add a Transcribe view; remove Whisper Tiny/Base `.en`.
- Use the `crispasr` Rust crate; no PyTorch.
- Add language display, timestamps, copy/export text, and progress.

### Phase C — overlapping speech

- Add MossFormer2 and a speech-separation/speaker view.
- Add a `speech-separation` task and 16 kHz mono pipeline.
- Keep the FP32 model for quality on 8 GB; evaluate INT8 later.

## Phase A architecture

### Catalog

Add:

```json
{
  "id": "bs-roformer-4stem-onnx",
  "name": "BS-RoFormer 4-Stem",
  "version": "1.0.0",
  "task": "music-4stem",
  "engine": "onnx",
  "description": "Music stem separation for drums, bass, other, and vocals. Offline desktop model; 8-second windows at 44.1 kHz.",
  "homepage": "https://huggingface.co/silverdaw/bs-roformer-rhythm-onnx",
  "download_page": "https://huggingface.co/silverdaw/bs-roformer-rhythm-onnx",
  "license": "MIT (export); trained on MUSDB18-HQ",
  "files": [
    {
      "name": "bs_roformer_4stem_rhythm_fp16.onnx",
      "url": "https://huggingface.co/silverdaw/bs-roformer-rhythm-onnx/resolve/main/bs_roformer_4stem_rhythm_fp16.onnx",
      "sha256": "4bac38e42c085b5d69964e2b7ff161318a1315122c10b025c718b20e94d85d6b",
      "size_bytes": 269457840
    }
  ],
  "requirements": {
    "platforms": ["linux-x86_64", "windows-x86_64"],
    "min_ram_mb": 4096,
    "recommended_ram_mb": 6144,
    "min_free_disk_mb": 512,
    "cpu_features": ["AVX2"],
    "estimated_rtf": 4.0,
    "stems": ["drums", "bass", "other", "vocals"]
  },
  "quality": 5,
  "speed": 2,
  "tags": ["recommended", "desktop", "music", "44khz"]
}
```

Remove `demucs-v4-htdemucs-onnx` and `umxl-4stem-onnx` from both catalog copies.

Keep:
- `bandit-v2-int8` as clean-media fallback.
- Whisper Tiny/Base until Phase B removes them.
- DeepFilterNet3 and SAM entries unchanged for now.

Catalog behavior:
- Only models present in the current catalog are actionable.
- Installed legacy music models (Demucs/UMXL) are shown under “Legacy installed” with Remove, but are not selectable in Studio.
- An empty music group on Android is allowed; the Models view must not crash or show a dead install button.

### Engine: BS-RoFormer

New module `crates/tafseel-engine/src/bs_roformer.rs`:

```rust
pub struct BsRoformerModel { session: ort::session::Session }

pub struct MusicStems {
    pub drums: Audio,
    pub bass: Audio,
    pub other: Audio,
    pub vocals: Audio,
}

pub struct MusicSeparationOptions {
    pub threads: usize,
    pub chunk_seconds: f64, // fixed at 8.0
    pub hop_seconds: f64,   // 4.0
}

impl BsRoformerModel {
    pub fn load(path: &Path, threads: usize) -> Result<Self>;
    pub fn separate(
        &self,
        input: &Audio,
        options: &MusicSeparationOptions,
    ) -> Result<MusicStems>;
}
```

Contract:
- Input audio must be 44.1 kHz stereo; the command resamples/decodes through FFmpeg before calling.
- Host STFT: `n_fft=2048`, `hop_length=441`, `win_length=2048`, Hann window, `center=True`, `normalized=False`.
- Model inputs: `spec_real`, `spec_imag`, each float32 `[1, 2, 1025, 801]`.
- Model outputs: `out_spec_real`, `out_spec_imag`, each `[1, 4, 2, 1025, 801]`.
- Stem order is **drums, bass, other, vocals**.
- Reconstruct each stem with the same host iSTFT and windowed overlap-add, normalized by the accumulated window counter.
- Chunking: 8-second windows, 4-second hop, crossfade overlap. Pad the final chunk and trim to the original length.
- Zero the DC bin before reconstruction, matching the model card.
- Reject NaN/Inf samples; if any stem peak exceeds 0.99, apply one common scale to all four stems so relative levels are preserved.
- Write four PCM16 WAVs at 44.1 kHz stereo.

STFT changes:
- Extend `Stft` with an explicit scale mode (`Orthonormal` for Bandit, `Unnormalized` for BS-RoFormer), or add a separate host-STFT helper. Do not change Bandit's existing 48 kHz behavior.
- Add `inverse_from_spectrum(real, imag, length)` for models that return masked spectra rather than masks.
- Add tests for 44.1 kHz round-trip, frame count (801 for 8 s), and silence.

### Backend command

New Tauri command in `apps/desktop/src-tauri/src/main.rs`:

```rust
#[tauri::command]
async fn run_music_separation(
    app: AppHandle,
    model_path: String,
    input_path: String,
    output_dir: Option<String>,
) -> Result<MusicSeparationOutcome, String>;
```

Behavior:
- Load `TafseelSettings`; use `settings.output_dir` as the root if set, else `data_dir/Tafseel/separations`.
- Create `music-run-<epoch>` under the root.
- Decode input with FFmpeg to 44.1 kHz stereo float WAV in the cache.
- Call `BsRoformerModel::separate` with `settings.effective_threads()`.
- Emit `music-separation-progress` `{ fraction, stage }` when the integer percent changes.
- Delete the temp WAV in all paths.
- Return:

```rust
struct MusicStemFile { label: String, path: String, peak: f32 }
struct MusicSeparationOutcome {
    output_dir: String,
    files: Vec<MusicStemFile>, // drums, bass, other, vocals
}
```

Error handling:
- Missing model: “Install the BS-RoFormer music model first.”
- Decode failure: surface FFmpeg's stderr tail, not a generic error.
- Model load failure: say the model could not be loaded and name the file.
- Empty/short input: reject with a clear message.
- Cancellation is not required in Phase A, but the progress event must stop on failure.

### Studio UI

Add a mode switch at the top of Studio:

```text
[ Clean Media ] [ Music Stems ]
```

State changes in `apps/desktop/src/app/state.js`:

```js
studio: {
  mode: "clean", // or "music"
  inputPath, inputName, autorun, modelId, running, progress, stage, result
}
```

Clean Media:
- Existing behavior unchanged; filters installed `clean-media` models (Bandit).
- Existing result schema and Save to Projects `kind: "clean"`.

Music Stems:
- Filters installed models with id `bs-roformer-4stem-onnx` (not every `music-4stem` model).
- Run button invokes `run_music_separation`.
- Progress listens to `music-separation-progress`; update only Studio status/progress nodes.
- Result rows: **Drums, Bass, Other, Vocals** with audio players; show each peak.
- Save to Projects uses `kind: "music"` and `{ output_dir, files }`.
- Opening a music project switches Studio to `mode: "music"` and restores the result.
- Result cache must be scoped to the mounted DOM, as the current clean result cache already is.

Models page:
- `visibleTaskGroups()` keeps `clean-media`, `music-4stem`, `transcription`; after Phase B add `speech-separation`.
- Music 4-stem card shows BS-RoFormer as recommended; Demucs/UMXL are gone.
- Bandit remains under Clean Media with a “low-spec fallback” note.
- Installed legacy music models show “Legacy installed — remove” and no Open action.

Home:
- Keep the existing “Clean audio” card. The Studio mode switch makes music stems reachable without adding a fourth Home card in Phase A.
- Optional later: add “Split music” as a fourth card if the layout remains clean.

### Projects

Projects store already uses `kind`; add `"music"`:

```json
{
  "id": "...",
  "name": "Song stems",
  "kind": "music",
  "updated_at": 0,
  "data": {
    "output_dir": "/.../music-run-...",
    "files": [
      { "label": "drums", "path": "...", "peak": 0.8 }
    ]
  }
}
```

Opening a project:
- `clean` -> Studio Clean Media, restore files.
- `music` -> Studio Music Stems, restore files and mode.
- `mixer`/`editor` -> existing behavior.

## Validation

### Unit tests

- Catalog parses with BS-RoFormer; `for_task(Music4Stem)` returns only BS-RoFormer.
- Recommender includes BS-RoFormer for 8 GB and excludes Demucs/UMXL.
- 44.1 kHz STFT/iSTFT round-trip within tolerance.
- 8 s chunk produces 801 frames; padding/trimming preserves length.
- Music stem peak normalization keeps relative levels.
- Studio music model filter excludes legacy Demucs/UMXL.
- Project save/open round-trips a music result.

### Integration test

- Use a 30–60 second music fixture with clear vocals, drums, bass, and other.
- Run `run_music_separation` with the real ONNX model.
- Assert four WAVs, 44.1 kHz stereo, expected lengths, finite samples, and non-zero energy.
- Verify the vocals stem reduces the instrumental and the instrumental stems reduce vocals by ear/peak comparison.
- Measure RTF and peak RAM on this machine; record the numbers.

### Manual smoke

- Models: BS-RoFormer install page opens; import and SHA verify; Remove works.
- Studio: switch Clean Media / Music Stems without losing the selected input; separate a song; four stems play; save project; reopen from Projects; stems restore.
- Clean Media: Bandit still separates and plays; existing clean projects still open.
- Progress: switching tabs during a run does not rerender the whole app or lose the run.
- Failure: missing model, bad file, and FFmpeg failure each show a clear message.

## Risks

1. **FP16 ONNX on CPU.** The model is fp16; ONNX Runtime CPU may not execute every op efficiently or at all. Validate first with a short fixture. If it fails, look for an fp32 export or a CPU-compatible variant before building the UI around it. This is the first spike.
2. **MUSDB18-HQ training data terms.** The export is MIT, but the dataset is research-oriented. The app does not redistribute the model; the user downloads it from Hugging Face. Keep the license text visible in the model card. If this is unacceptable, swap to a model with clearer terms before release.
3. **44.1 kHz host STFT correctness.** A wrong hop/window/normalization produces smeared or silent stems. Pin the contract with unit tests and a fixture.
4. **Memory on 8 GB.** Eight-second stereo chunks plus ORT should fit, but measure. If peak is too high, reduce concurrent channels or process mono for preview, then stereo for export.
5. **Model download size.** 269 MB is much larger than Bandit. The Models page must show size and minimum RAM before install, and the user must import it manually.
6. **Legacy models.** Removing Demucs/UMXL from the catalog does not delete installed files. Show them as legacy and let the user remove them; do not offer a broken action.

## What is left to the builder

- Exact `ort` tensor creation and session options for the BS-RoFormer graph.
- Exact overlap-add normalization and crossfade implementation.
- Whether to extend `Stft` or add a separate host-STFT module.
- The music fixture and the measured RTF/RAM.
- The final copy and compact layout for the Studio mode switch and music result rows.
- Any refactor needed to keep the clean and music result renderers shared without breaking the existing clean cache fix.

## Approval

Phase A starts only after this design is approved. Phase B and C each get their own implementation plan after Phase A is verified.
