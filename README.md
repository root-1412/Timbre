# Timbre

A local audio studio for **Windows, Linux and Android** — and a bring-your-own-AI
model design.

Timbre is the interface and the tools. The AI models are optional, installed
by the user, and suggested by the app based on the device it is running on.
Nothing is uploaded: audio, video and model files stay on the machine.

The offline-first spirit and the feature set continue the earlier Soundify
project, which is kept in the local `Soundify-Legacy-Archive/` reference snapshot
(outside this repository).

## Status

**Milestone 1 — Rust core.** The root workspace builds the platform-independent
core, audio engine, and release helper crates plus the CLI. The core already:

- detects the local CPU, RAM, disk and instruction sets;
- loads a bundled model catalog with verified SHA-256 hashes;
- ranks models for the device and task;
- verifies and imports downloaded model files into an app-owned store;
- reads and verifies Ed25519-signed update manifests and artifacts against the
  public key pinned at build time.

**Milestone 2 — desktop shell.** `apps/desktop` is a Tauri v2 window with
Home, Studio, Mixer, Editor, Transcribe, Projects, Models and Settings views:
device and recommendation dashboard; model download links, local file/folder
import and installed-model list; dialogue/music/effects separation and 4-stem
music separation; stem mixing with gain/pan/offsets; trim/fade/gain editing;
CrispASR transcription with TXT/SRT/VTT export; local project shelf; persisted
backend settings; and signed in-app updates. The desktop crate is excluded
from the root workspace and has its own lockfile.

**Milestone 3 — engines.** The workspace contains the audio engine
(`timbre-engine`) running Bandit v2 and BS-RoFormer through ONNX Runtime, the
standalone CrispASR transcription wrapper (`timbre-asr`), and the release
helper (`timbre-release`). DeepFilterNet and SAM Audio runtimes are still
pending; their catalog entries stay in the data with `available: false` and
are hidden from default recommendations until a runtime ships. The old
Kotlin app is **not** a runtime dependency; it is only a source of feature
contracts and proven audio math.

## Requirements

- Rust stable (managed by [mise](https://mise.jdx.dev/) via `mise.toml`)
- Node.js 20+ (for the desktop frontend and the Tauri CLI)
- On Linux: `webkit2gtk-4.1`, `gtk3` (already present on Omarchy)
- FFmpeg is shipped/used as an external executable, not linked

## Build and test

```bash
mise install                 # installs the pinned Rust toolchain
mise exec -- cargo test --workspace
mise exec -- cargo build --release
```

## Run the desktop shell

```bash
cd apps/desktop
npm install
npm run tauri dev
```

The first build compiles Tauri and takes a few minutes. It also copies the
CrispASR transcription runtime next to the dev binary, so speech-to-text works
from `npm run tauri dev` as well as from the installed app.

### Install on Linux (launcher + icon)

A dev run has no desktop entry, so the launcher cannot show an icon. Install
the release build once:

```bash
cd apps/desktop
./scripts/install-linux.sh
```

The launcher is `~/.local/bin/timbre-desktop`; it starts the app binary at
`~/.local/lib/Timbre/timbre-desktop.bin` with the CrispASR C++/GGML
libraries beside it. The same directory holds the GStreamer asset plugin used
for audio preview. The script installs the icons under
`~/.local/share/icons/hicolor` and adds
`~/.local/share/applications/com.timbre.desktop`, so Timbre appears in the
app launcher with its icon. Re-run the script after rebuilding.

`npm run tauri -- build --bundles deb appimage` builds Linux packages with the
CrispASR/GGML runtime libraries and Tauri's GStreamer asset plugin included.
The Linux bundle config (`tauri.linux.conf.json`) runs
`scripts/stage-linux-runtime.rs` before bundling to copy the shared libraries
next to the release binary with an `$ORIGIN` runpath, then places them in the
packaged resource directory on machines without the build tree. The AppImage
target enables `bundleMediaFramework` so `asset://` audio preview works, and
needs `patchelf` on the build machine. After building, verify the artifacts
with:

```bash
rustc scripts/verify-linux-bundle.rs -o /tmp/verify-linux-bundle
/tmp/verify-linux-bundle
```

Pushing a `vMAJOR.MINOR.PATCH` tag (or manually running the **Release**
workflow with an existing tag) builds and verifies the Linux bundles and the
Windows NSIS installer, generates a signed `latest.json` (`schema_version: 1`)
with both platform assets, and publishes them to GitHub Releases. Release
builds pin the updater's Ed25519 public key at compile time from
`TIMBRE_UPDATE_PUBLIC_KEY`; the workflow signs the manifest with the
`TIMBRE_UPDATE_SIGNING_KEY` secret. The in-app updater checks
`https://github.com/root-1412/Timbre/releases/latest/download/latest.json`,
verifies the manifest signature before offering an update, and verifies the
downloaded artifact's SHA-256 and signature before installing it. Windows users
need system `ffmpeg`/`ffprobe` on `PATH` (or `TIMBRE_FFMPEG`/
`TIMBRE_FFPROBE`); see `docs/windows-build.md`. See `docs/release.md` for
signing-key setup, the release tool and manual commands.

## Run the Android app

The Android shell is native **Kotlin + Jetpack Compose**. It needs JDK 17 and an
Android SDK (see `docs/android-build.md`).

```bash
cd apps/android
./gradlew :app:assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

It shows the same device-aware model recommendations, opens the model download
page in the browser, and imports/verifies model files through the Storage Access
Framework.

## Try the core CLI

```bash
# What does this device have, and which model fits?
mise exec -- cargo run -p timbre-cli -- doctor

# Inspect the catalog
mise exec -- cargo run -p timbre-cli -- catalog
mise exec -- cargo run -p timbre-cli -- catalog --task music-4stem

# Rank models for one task
mise exec -- cargo run -p timbre-cli -- models recommend --task clean-media

# Verify a downloaded model file, then import it
mise exec -- cargo run -p timbre-cli -- models verify ~/Downloads/bandit-v2-multi-int8.onnx --model bandit-v2-int8
mise exec -- cargo run -p timbre-cli -- models import ~/Downloads/bandit-v2-multi-int8.onnx --model bandit-v2-int8
mise exec -- cargo run -p timbre-cli -- models list

# Check GitHub Releases for an update (verifies the manifest signature)
mise exec -- cargo run -p timbre-cli -- update check \
  --manifest https://github.com/root-1412/Timbre/releases/latest/download/latest.json \
  --public-key "$TIMBRE_UPDATE_PUBLIC_KEY"
```

## How the model flow works

1. Timbre probes the device locally.
2. It shows the catalog entry that fits best, with size, RAM and estimated time.
3. **Open install page** sends the user to the model's download page (GitHub or
   Hugging Face).
4. Back in the app, **Add model file** verifies the SHA-256 and copies the file
   into the app-owned store.
5. The feature becomes available. Models that do not fit are hidden or marked
   “not recommended for this device” with the reason.

The catalog is data (`assets/catalog/models.json`), so new models can be added
without shipping a new app.

## Repository layout

```
Cargo.toml                     Rust workspace (core, CLI, engine, release helper)
crates/timbre-core/            hardware, catalog, recommendations, model store, updates
crates/timbre-engine/          WAV/STFT, separation pipelines, mixing and editing
crates/timbre-asr/             CrispASR transcription wrapper (standalone workspace)
crates/timbre-release/         signed release-manifest helper
crates/timbre-cli/             `timbre` command line
apps/desktop/                  Tauri v2 desktop shell (excluded from root workspace)
apps/android/                  Kotlin + Jetpack Compose Android shell
assets/catalog/models.json     bundled model catalog (verified hashes)
docs/architecture.md           stack, platform plan and decisions
docs/model-catalog.md          catalog schema and current entries
```

The desktop crate is built from `apps/desktop/src-tauri` with its own lockfile.
`crates/timbre-asr` is a standalone crate/workspace because CrispASR's native
build is kept out of the root `cargo test --workspace` run.

## Privacy

Timbre uses the network only to check for and download app updates from
GitHub Releases. Model download links open the vendor page in your browser, so
the download happens in the browser rather than through Timbre. There is no
telemetry, no account, and no upload of audio, video, hardware data or model
files. Hardware detection is local and only used to rank models.

## License

App code: MIT. Models and tools keep their own licenses; each catalog entry
shows its license before installation.
