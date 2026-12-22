# Timbre Desktop

The Tauri v2 shell around `timbre-core`, `timbre-engine`, and `timbre-asr`. It
provides device-aware model recommendations and installation, audio separation,
mixing, editing, transcription, settings, and updates.

## Run

```bash
npm install
npm run tauri dev
```

The first build compiles Tauri and takes a few minutes; on Linux the
`beforeDevCommand` wrapper builds CrispASR first and stages its runtime libraries
next to the dev binary. Frontend tests run with `npm test`, and `npm run build`
builds the Vite assets.

## Commands exposed to the UI

| Command | Purpose |
|---|---|
| `get_dashboard` | Combined hardware, catalog, recommendations, and installed models |
| `probe_hardware` | Local CPU / RAM / disk / feature detection |
| `preflight_separation` | Check resources and paths before a separation job |
| `get_catalog` | Bundled model catalog |
| `recommend_models` | Rank models for the device (optional task filter) |
| `list_installed_models` | Models in the app-owned store |
| `get_settings` | Load persisted desktop settings |
| `app_version` | Return the desktop app version |
| `save_settings` | Validate and persist settings |
| `pick_output_folder` | Choose and approve an output directory |
| `verify_model` | SHA-256 check without importing |
| `import_model` | Verify and copy a file/folder into the store |
| `remove_model` | Delete an installed model |
| `check_update` | Fetch and inspect the latest release manifest |
| `download_update` | Download and verify an update asset |
| `install_update` | Apply a downloaded update |
| `restart_app` | Relaunch the desktop app |
| `open_download_page` | Open a validated model page in the default browser |
| `run_separation` | Run clean-media separation and write stems |
| `run_music_separation` | Run 4-stem music separation and write stems |
| `decode_to_cached_wav` | Decode an input file to a cached WAV for preview/transcription |
| `render_mix` | Mix stems into a WAV with master gain |
| `render_editor` | Trim, fade, and gain a rendered WAV |
| `transcribe_audio` | Transcribe audio through CrispASR |
| `export_transcript` | Write transcript exports selected by the user |
| `open_path` | Open an app-owned output path |

## Layout

```
index.html                 shell
src/main.js                bootstrap
src/app/                   state, router, shell, audio/format helpers
src/app/views/             home, models, studio, mixer, editor, transcribe, projects, settings
src/styles.css             dark studio theme
src-tauri/src/main.rs      Thin Tauri entry point, setup, and command registration
src-tauri/src/commands/    Domain command modules (app, models, files, update, audio, transcription)
src-tauri/src/             state, paths, media, platform modules, build script, Tauri config
scripts/                   Linux/Windows build, staging, install, and verification scripts
tests/                     Node frontend unit tests
```

The frontend is intentionally framework-free: Vite + plain DOM, so the app stays
small and there is no UI runtime to ship beyond the system webview.
