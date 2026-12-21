# Tafseel Desktop

The Tauri v2 shell around `tafseel-core`. It shows the local hardware, the
recommended model for each task, the model download link, and the installed
model list.

## Run

```bash
npm install
npm run tauri dev
```

The first build compiles Tauri and takes a few minutes.

## Commands exposed to the UI

| Command | Purpose |
|---|---|
| `probe_hardware` | Local CPU / RAM / disk / feature detection |
| `get_catalog` | Bundled model catalog |
| `recommend_models` | Rank models for the device (optional task filter) |
| `list_installed_models` | Models in the app-owned store |
| `verify_model` | SHA-256 check without importing |
| `import_model` | Verify and copy a file/folder into the store |
| `remove_model` | Delete an installed model |
| `open_download_page` | Open the model page in the default browser |

## Layout

```
index.html          shell
src/main.js         render + invoke commands
src/styles.css      dark studio theme
src-tauri/          Rust shell and Tauri config
```

The frontend is intentionally framework-free: Vite + plain DOM, so the app stays
small and there is no UI runtime to ship beyond the system webview.
