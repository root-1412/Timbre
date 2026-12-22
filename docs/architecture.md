# Timbre architecture

## Goals

1. One product on **Windows, Linux and Android**.
2. The app is the **interface and the tools**; AI models are optional and
   installed by the user.
3. The app suggests the model that fits the device, and sends the user to the
   model's download page.
4. Updates come **directly from GitHub Releases** on every platform.
5. Light and fast: no JVM, no Electron, no bundled Python.

## Stack

| Layer | Choice |
|---|---|
| Core logic | **Rust** (`crates/timbre-core`) |
| Audio engine | **Rust** (`crates/timbre-engine`) with ONNX Runtime (`ort`) |
| Transcription | **Rust** wrapper (`crates/timbre-asr`) around CrispASR |
| Release tooling | **Rust** (`crates/timbre-release`) + `timbre` CLI (`crates/timbre-cli`) |
| Desktop UI | **Tauri v2** + system webview + plain HTML/CSS/JS (Vite) |
| Android UI | Native **Kotlin + Jetpack Compose** app (`apps/android`) |
| Model runtime | **ONNX Runtime** (`ort`) first; CrispASR for Cohere transcription; libDF for DeepFilterNet; audio.cpp for GGUF |
| Media decode/encode | WAV I/O in `timbre-engine`; **FFmpeg as an external executable** decodes input media |
| Updates | `latest.json` on GitHub Releases + SHA-256 and Ed25519 signature verification against a build-pinned public key |
| Persistence | JSON + app-owned directories (same spirit as the old app) |

### Why Tauri for desktop

- Small binary: the UI uses the OS webview instead of shipping a browser engine.
- The Rust backend is the same code the CLI tests use.
- A first-class updater on desktop and a mature plugin ecosystem.
- Android is a separate native **Kotlin + Jetpack Compose** app that shares the
  model catalog data and core contracts, not the Tauri window.

Alternatives considered: **Slint** (pure native, lightest, more UI work),
**Flutter + Rust** (best mobile polish, larger runtime), **Compose Multiplatform
+ Rust** (reuses the old UI but keeps the JVM footprint). Tauri is the best
balance for the desktop shell, while the Android shell stays native Kotlin +
Compose.

## Workspace

```
crates/timbre-core/     platform-independent logic: hardware, catalog, store, updates
crates/timbre-engine/   audio I/O, STFT, separation pipelines, mix and edit
crates/timbre-asr/      CrispASR transcription wrapper (standalone workspace)
crates/timbre-release/  latest.json manifest and signing helper
crates/timbre-cli/      `timbre` CLI: doctor, catalog, models, update, separate
apps/desktop/           Tauri shell (Rust + web UI), excluded from root workspace
apps/android/           Native Kotlin + Jetpack Compose shell
assets/catalog/models.json bundled catalog
```

The root `Cargo.toml` workspace contains `timbre-core`, `timbre-engine`,
`timbre-cli`, and `timbre-release`. `apps/desktop/src-tauri` is excluded and
builds with its own lockfile. `crates/timbre-asr` declares its own `[workspace]`
so the native CrispASR build stays out of root workspace builds and tests; the
desktop crate depends on it by path.

### Core modules

| Module | Responsibility |
|---|---|
| `store::paths` | App-data and temp directory layout |
| `hardware` | Probe CPU/RAM/disk/features locally |
| `media::cache` | Own decoded-audio cache paths and pruning |
| `media` | Decode input media through the external FFmpeg executable |
| `catalog` | Parse and query the model catalog |
| `catalog::recommend` | Rank models for a device and task |
| `store::modelstore` | SHA-256 verify, import, list, remove models |
| `update` | Parse update manifests, compare versions, verify artifacts |
| `store::hash` | Shared SHA-256 file hashing |
| `catalog::preflight` | Cheap resource checks before long jobs |
| `store::settings` | Persisted desktop settings with typed errors |

### Engine modules

| Module | Responsibility |
|---|---|
| `wav` | WAV reading/writing and audio buffer conversions |
| `stft` | STFT/iSTFT and chunk fade windows |
| `bandit` | Bandit v2 ONNX session and inference |
| `bs_roformer` | BS-RoFormer 4-stem streaming inference |
| `pipeline` | End-to-end clean-media separation and stem paths |
| `mix` | Stem mixing |
| `edit` | Trim, fade, and gain rendering |
| `onnx` | Shared ONNX Runtime session loader |
| `error` | Typed engine error contract |

The core has no Tauri dependency, so it is unit-tested on every platform and
reused by the CLI, release helper, and desktop shell. The audio engine is
intentionally independent of `timbre-core` and does not depend on it. The
Android app is native Kotlin and does not link `timbre-core`; it shares the
catalog JSON and mirrors the catalog/recommendation flow in Kotlin.

### Persistence names

Timbre stores settings and models under the `Timbre` app-data directory and
frontend preferences and projects under `timbre.*` storage keys. The earlier
Soundify/Tafseel names are an intentional clean break: nothing is read from or
migrated out of those old directories or keys. Legacy `?tab=installed` links
continue to open Models.

## Data flow: model recommendation

```
HardwareProfile::detect()
        │
        ▼
ModelCatalog::builtin()  ──►  Recommender::evaluate(catalog, hardware, task)
        │                                   │
        │                                   ▼
        │                          ranked recommendations
        ▼                                   │
UI: "Recommended for this device"           │
        │                                   │
        ├── Open install page ──► browser (GitHub / Hugging Face)
        │                                   │
        └── Add model file ◄────────────────┘
                    │
                    ▼
        ModelStore::verify (SHA-256)
                    │
                    ▼
        ModelStore::import → app-owned models/<id>/
                    │
                    ▼
              feature enabled
```

Models that do not fit are shown as **Not recommended** with the reason
(“needs at least 5 GB RAM”, “not available for android-arm64”) instead of being
silently hidden. Tasks without a runtime owner are marked `available: false`
in the catalog (`denoise`, `text-prompt-separation`) and are excluded from
default recommendations by `Task::ACTIONABLE`.

## Engines

| Task | Engine | Crate / tool | Status |
|---|---|---|---|
| Clean Media | ONNX | `ort` (ONNX Runtime) in `timbre-engine::bandit` | shipped (CLI, desktop Studio, Mixer) |
| Music 4-stem | ONNX | `ort` (ONNX Runtime) in `timbre-engine::bs_roformer` | shipped (CLI, desktop Studio) |
| Denoise | Native | DeepFilterNet `libDF` (Rust) | planned (`available: false`) |
| Transcription | Cohere (GGUF) | CrispASR (`cohere_v2` backend) in `timbre-asr` | shipped (desktop Transcribe) |
| Text-prompt isolation | GGUF | audio.cpp (sidecar process) | planned (`available: false`) |

### Transcription path

```
input file (any format)
        │
        ▼
FFmpeg (external executable)
        │  -ac 1 -ar 16000  →  16 kHz mono PCM
        ▼
CrispASR `cohere_v2` session  (Cohere Transcribe 2 GGUF)
        │
        ▼
timestamped segments → transcript text → SRT / VTT subtitles
```

FFmpeg decodes and resamples to **16 kHz mono**, the format the Cohere
backend expects; the desktop shell runs the session on a blocking worker so
the window stays responsive, and the segments are split into readable
subtitle cues on the way out.

**Inference runs off the UI thread.** Today the desktop shell dispatches model
work to blocking workers so the window stays responsive. A separate process is
still planned for the ONNX worker: the old build crashed when ONNX Runtime
shared a process with the UI on Linux, and a worker makes Cancel clean (kill
the worker and delete partial files).

**FFmpeg is never linked.** It ships/uses as a separate executable so the app
remains MIT while FFmpeg keeps its own license.

## Updates

Each release publishes one `latest.json`:

```json
{
  "schema_version": 1,
  "version": "0.2.0",
  "notes": "…",
  "published_at": "2026-12-09T00:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "url": "…", "sha256": "…", "size_bytes": 1, "signature": "…"
    },
    "linux-x86_64": {
      "url": "…", "sha256": "…", "size_bytes": 1, "signature": "…"
    },
    "android-arm64": {
      "url": "…", "sha256": "…", "size_bytes": 1, "signature": "…"
    }
  }
}
```

The manifest is schema version 1 (`schema_version: 1`); each platform asset
carries an Ed25519 signature over `timbre-update-v1\n<sha256>`.

- Static URL: `https://github.com/root-1412/Timbre/releases/latest/download/latest.json`
  (not the API, to avoid rate limits).
- Verify SHA-256 and the Ed25519 artifact signature against the public key
  pinned at build time (`TIMBRE_UPDATE_PUBLIC_KEY`).
- Download in the background, then prompt to restart.
- Never restart during an export or separation.
- Keep the previous version for manual rollback (the updater itself only offers
  newer versions; there is no downgrade flow).
- The **model catalog updates separately** from the app, so adding a model does
  not require an app release.

Android note: Android update support is not implemented yet. When added, the app
will be able to download the APK and launch the installer, but Android always
shows an install confirmation. Fully silent updates require Play Store or
device-owner provisioning.

## Privacy

- Hardware detection is local; it is never uploaded.
- The desktop app's network is used only to check for and download app updates
  from GitHub Releases. Model download links open the vendor page in the
  user's browser.
- No accounts, ads, analytics or crash reporting that transmits data.

## Milestones

1. **Core** — hardware probe, catalog, recommendation, model store, update
   manifest; CLI; tests. *(done)*
2. **Desktop shell** — Tauri window with Home, Studio, Mixer, Editor,
   Transcribe, Projects, Models and Settings views, model import and installed
   list, persisted settings, and in-app updates. *(done)*
3. **Engines** — ONNX Runtime Bandit v2 and BS-RoFormer 4-stem separation in
   `timbre-engine`; CrispASR Cohere transcription in `timbre-asr`. *(shipped;
   DeepFilterNet and audio.cpp SAM Audio runtimes still planned)*
4. **Updates + CI** — GitHub Actions builds, signed manifest, in-app updater.
   *(done)*
5. **Android** — native Kotlin + Jetpack Compose shell, SAF import, foreground
   service, APK update.
6. **Packaging** — Windows installer, Linux AppImage/Flatpak, APK.
