# Model catalog

The catalog is `assets/catalog/models.json`. It is data, not code: adding a
model means adding an entry (and, ideally, testing it), not shipping a new app.
Desktop, CLI and Android all bundle this single file; the Android Gradle build
adds the repository `assets/` directory as an asset source set.

## Schema

```json
{
  "schema_version": 1,
  "updated_at": "2026-12-09",
  "models": [
    {
      "id": "stable-id",
      "name": "Display name",
      "version": "1.0.0",
      "task": "clean-media",
      "engine": "onnx",
      "available": true,
      "description": "What it does, in one or two sentences.",
      "homepage": "https://…",
      "download_page": "https://…",
      "license": "MIT",
      "files": [
        {
          "name": "model.onnx",
          "url": "https://…/model.onnx",
          "sha256": "…64 hex chars…",
          "size_bytes": 123456
        }
      ],
      "requirements": {
        "platforms": ["windows-x86_64", "linux-x86_64", "android-arm64"],
        "min_ram_mb": 2560,
        "recommended_ram_mb": 4096,
        "min_free_disk_mb": 128,
        "cpu_features": ["avx2"],
        "estimated_rtf": 1.5,
        "stems": ["dialogue", "music", "effects", "clean"]
      },
      "quality": 4,
      "speed": 4,
      "tags": ["recommended"]
    }
  ]
}
```

### Fields

| Field | Meaning |
|---|---|
| `task` | `clean-media`, `music-4stem`, `denoise`, `transcription`, `text-prompt-separation` |
| `engine` | `onnx`, `gguf`, `native`, `cohere` |
| `available` | Whether this build has a runtime path for the entry (default `true`); planned entries use `false` and are excluded from default recommendations |
| `download_page` | Page opened by **Open install page** |
| `files` | Every file required for the model; hashes are mandatory |
| `requirements.platforms` | Platform keys, or `["any"]` |
| `min_ram_mb` | Hard floor; below it the model is **Not recommended** |
| `recommended_ram_mb` | Below it the app warns “close other apps” |
| `min_free_disk_mb` | Hard floor for the download and temporary files |
| `cpu_features` | Missing features cause a warning, not a rejection |
| `estimated_rtf` | Real-time factor; 1.0 means 1 minute of audio ≈ 1 minute |
| `quality` / `speed` | 1–5, used for ranking |
| `tags` | `recommended`, `light`, `heavy`, `desktop`, `mobile`, … |

## Current entries

| ID | Task | Engine | Size | License | Min RAM | Est. RTF | Status |
|---|---|---|---:|---|---:|---:|---|
| `bandit-v2-int8` | clean-media | ONNX | 38 MB | CC BY-SA 4.0 | 2.5 GB | 1.5 | available |
| `bs-roformer-4stem-onnx` | music-4stem | ONNX | 257 MB | MIT | 4 GB | 8.0 | available |
| `cohere-transcribe-2-nano-q8` | transcription | cohere | 481 MB | Apache-2.0 | 2 GB | 0.35 | available |
| `cohere-transcribe-2-q5` | transcription | cohere | 1.4 GB | Apache-2.0 | 4 GB | 0.8 | available |
| `deepfilternet3` | denoise | native | 7 MB | MIT OR Apache-2.0 | 512 MB | 0.1 | planned (`available: false`) |
| `sam-audio-small-q8` | text-prompt-separation | GGUF | 2.2 GB | SAM License | 6 GB | 5.2 | planned (`available: false`) |
| `sam-audio-large-q8` | text-prompt-separation | GGUF | 4.7 GB | SAM License | 12 GB | 14.7 | planned (`available: false`) |

Task availability owned by the core (`Task::ACTIONABLE`): only actionable,
available entries appear in recommendations and default `doctor` / `models
recommend` output. Planned entries remain in raw catalog metadata so future
builds can enable them without changing the schema.

### Transcription models

Transcription is **Arabic-first**. Both entries are GGUF Cohere Transcribe 2
models, run by the **CrispASR** runtime (`cohere_v2` backend); the app converts
the input to 16 kHz mono with FFmpeg before it reaches the model.

| ID | File | Size (bytes) | License | Arabic WER | Min RAM | Recommended RAM |
|---|---|---:|---|---:|---:|---:|
| `cohere-transcribe-2-nano-q8` | `cohere-transcribe-2-nano-q8_0.gguf` | 504,498,240 | Apache-2.0 | 22.29 % | 2 GB | 4 GB |
| `cohere-transcribe-2-q5` | `cohere-transcribe-2-q5_k.gguf` | 1,517,371,360 | Apache-2.0 | 19.96 % | 4 GB | 8 GB |

- **Cohere Transcribe 2 Nano (Q8)** is the default: it fits in 2 GB of RAM and
  is quick enough for notes, subtitles and search.
- **Cohere Transcribe 2 (Q5)** is the accurate one. It needs 4 GB to run and 8 GB
  to run comfortably, so it is recommended on 8–16 GB machines.
- Both are **Arabic-first** and also handle English and other supported
  languages; the model detects the language when the app does not force one.

### 8 GB / low-CPU guidance

- **Clean Media:** Bandit v2 INT8 (40 MB, ~1.8 GB peak, roughly 1.5× real time
  on a desktop CPU).
- **Music stems:** BS-RoFormer 4-stem on desktop CPUs. It is the quality
  replacement for Demucs/Open-Unmix; expect roughly 8× real time on a modest
  CPU, so long songs take a while. There is no music model for Android in this
  pass.
- **Denoise:** DeepFilterNet3 (8 MB, real-time).
- **Transcription:** Cohere Transcribe 2 Nano Q8 (481 MB, 2 GB minimum,
  4 GB recommended, ~0.35× real time). On an 8–16 GB machine, Cohere
  Transcribe 2 Q5 (1.4 GB) is the better choice: ~19.96 % WER on Arabic versus
  ~22.29 % for Nano.
- **Avoid:** SAM Audio Large (5 GB file / ~7.5 GB peak). SAM Audio Small is
  “advanced” at best on 8 GB.

These are measured on the previous app where possible; see the notes in the
catalog. Real speed depends on CPU, thermals and free memory, so the app shows
the catalog estimate rather than a measured benchmark.

## Adding a model

1. Find a **direct download URL** and a **stable version**. Prefer GitHub
   Releases or a Hugging Face `resolve/main` URL.
2. Record the **size** and **SHA-256**.
3. Check the **license** and whether redistribution/use fits the app. The app
   links to the source; it does not upload or rehost.
4. Test the model with the matching engine on Windows/Linux/Android.
5. Add the entry with realistic `min_ram_mb`, `recommended_ram_mb` and
   `estimated_rtf`.
6. Bump `updated_at`; run `cargo test -p timbre-core` (the bundled catalog is
   parsed by a test).
7. If the catalog is served remotely, publish the new JSON alongside the app
   release.

## Verification

```bash
mise exec -- cargo run -p timbre-cli -- models show bandit-v2-int8
mise exec -- cargo run -p timbre-cli -- models verify ~/Downloads/bandit-v2-multi-int8.onnx --model bandit-v2-int8
```

The app never runs a model from the download folder. It verifies the hash, copies
it into the app-owned store, and only then enables the feature.
