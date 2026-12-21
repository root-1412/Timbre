# Linux Studio Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Tafseel's Linux desktop start instantly, open on a clean Home screen, hide the hardware stat wall, and apply the new theme/customization system without breaking the existing model and Clean Media flows.

**Architecture:** Keep Tauri v2 and the Rust core. Add one cached, async `get_dashboard` command; split the frontend into small ES modules with a shell, router, Home, Models, Studio, and Settings views; replace the gradient dashboard CSS with flat theme-token surfaces. Phase 1 does not add the six tools; it prepares the shell they will plug into.

**Tech Stack:** Rust 2021, Tauri v2, sysinfo 0.37, serde, Vite 7, vanilla ES modules, CSS custom properties, Node's built-in test runner.

**Spec:** `docs/superpowers/specs/2026-12-09-linux-studio-redesign-design.md`

## Global Constraints

- Linux desktop only. Do not start Android or Windows work.
- No new UI framework. No Preact/React/Slint rewrite.
- No PyTorch/Python sidecar.
- Everything local: no telemetry, no remote push, no release upload.
- Visual preferences live in localStorage; backend preferences live in `settings.json`. Do not duplicate a key across both.
- The existing model import/verify/remove and Clean Media separation flows must keep working.
- The header in Phase 1 is Home · Models · Studio · ⚙. The Tools menu arrives with the first tool phase; do not add dead tool links.
- Home is the default tab. Unknown deep-link tabs fall back to Home.
- Remove the radial gradient glows, floating-card look, and “AI” marketing copy.
- Use `mise exec -- cargo ...` for Rust commands.
- Desktop commands run from `apps/desktop`; Tauri Rust commands run from `apps/desktop/src-tauri`.
- Do not claim success without command output and a running-app check.

## Review Focus

These are the failure modes most likely to hurt a real user in this phase. Each has a test or verification step in the owning task.

1. **First paint waits on hardware or model scanning.** Home must render before `get_dashboard` resolves; a failed dashboard must leave a usable Home with an error, not a blank window.
2. **Theme flash or invalid saved preferences.** The chosen theme/accent/density/radius/motion/font scale must apply before the first content render; invalid stored values must fall back to defaults.
3. **The view split breaks existing flows.** Model import/remove and Studio separation/playback must still work after Models and Studio are re-rendered by modules.
4. **Navigation traps.** Unknown `?tab=` values, arrow keys at the ends, and the Settings gear must always land on a real screen.
5. **Progress rerenders the whole app.** Separation progress must update only the Studio status/progress nodes and must not reset the active view or lose the selected model.

---

### Task 1: Fast hardware probe and backend settings

**Files:**
- Modify: `crates/tafseel-core/src/hardware.rs`
- Modify: `crates/tafseel-core/src/lib.rs`
- Modify: `crates/tafseel-core/Cargo.toml`
- Create: `crates/tafseel-core/src/settings.rs`
- Test: `crates/tafseel-core/src/settings.rs` (inline `#[cfg(test)]`)

**Interfaces:**
- Consumes: existing `HardwareProfile`, `CpuFeatures`, `ModelCatalog`.
- Produces:
  - `pub fn current_platform_key() -> String` in `hardware.rs`
  - `pub struct TafseelSettings { pub processing_threads: usize, pub output_dir: Option<String> }`
  - `impl TafseelSettings { pub fn load() -> Self; pub fn save(&self) -> std::io::Result<()>; pub fn load_from(path: &Path) -> Self; pub fn save_to(&self, path: &Path) -> std::io::Result<()>; pub fn effective_threads(&self) -> usize; }`
  - `pub mod settings;` and re-export from `lib.rs`

- [ ] **Step 1: Write failing settings tests**

In `crates/tafseel-core/src/settings.rs`, add tests for:
- default is 4 threads and `output_dir: None`
- `save_to` then `load_from` round-trips both fields
- missing file returns defaults
- malformed JSON returns defaults
- `processing_threads: 0` yields 4 from `effective_threads`
- `processing_threads: 999` clamps to 32 from `effective_threads`

Use `tempfile::tempdir()`.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `mise exec -- cargo test -p tafseel-core settings -v`  
Expected: FAIL because `settings` module/types do not exist.

- [ ] **Step 3: Implement `TafseelSettings`**

Use `serde::{Serialize, Deserialize}`. Default path is `dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("Tafseel").join("settings.json")`. `save_to` creates the parent directory and writes a temporary sibling then renames it. `load_from` returns defaults on read/parse errors. `effective_threads` returns 4 for 0 and clamps to `1..=32`.

- [ ] **Step 4: Optimize `HardwareProfile::detect`**

Replace `System::new_all()` + `refresh_all()` with a targeted refresh: create `System::new()`, call `refresh_memory()` and `refresh_cpu_all()`, and keep `System::physical_core_count()`. Replace `Disks::new_with_refreshed_list()` with `fs2::available_space` on the Tafseel data directory, falling back to 0. Add `fs2 = "0.4"` to `crates/tafseel-core/Cargo.toml`.

Add `pub fn current_platform_key() -> String` using the existing private `current_os()`/`current_arch()` and `normalize_os`/`normalize_arch`; `HardwareProfile::platform_key` may call it or keep its current body. Add a test that `current_platform_key()` equals the profile's key.

- [ ] **Step 5: Run the tests**

Run: `mise exec -- cargo test -p tafseel-core -v`  
Expected: all tests pass, including the existing hardware and catalog tests.

- [ ] **Step 6: Commit**

```bash
git add crates/tafseel-core
git commit -m "perf: cache-friendly hardware probe and app settings"
```

---

### Task 2: Cached dashboard command and settings commands

**Files:**
- Modify: `apps/desktop/src-tauri/src/main.rs`
- Modify: `apps/desktop/src-tauri/Cargo.toml` (only if a dependency is needed)

**Interfaces:**
- Consumes: `HardwareProfile`, `ModelCatalog`, `Recommender`, `ModelStore`, `TafseelSettings`, `current_platform_key`.
- Produces:
  - `struct AppState { hardware: OnceLock<HardwareProfile>, catalog: OnceLock<Result<ModelCatalog, String>> }` (derive `Clone` if `OnceLock` allows; otherwise use `Arc<AppState>`)
  - `#[tauri::command] async fn get_dashboard(state: State<'_, AppState>) -> Result<DashboardPayload, String>`
  - `#[tauri::command] fn get_settings() -> TafseelSettings`
  - `#[tauri::command] fn save_settings(settings: TafseelSettings) -> Result<(), String>`
  - `DashboardPayload { hardware, catalog, tasks, installed }`
  - `recommend_models`, `get_catalog`, `list_installed_models` remain registered for compatibility but reuse the cache where possible.

- [ ] **Step 1: Add the dashboard payload and state**

Define `DashboardPayload` with `hardware: HardwareProfile`, `catalog: ModelCatalog`, `tasks: Vec<TaskRecommendations>`, and `installed: Vec<InstalledModel>`. Implement an `AppState::dashboard()` that:
1. builds the catalog once,
2. probes hardware once,
3. evaluates every catalog task,
4. lists installed models.

Use `OnceLock` so repeated calls do not rescan. If the catalog fails, return the error string.

- [ ] **Step 2: Make `get_dashboard` async and off the UI thread**

Clone the managed state into `tauri::async_runtime::spawn_blocking`, compute the payload, and return it. Do not call `HardwareProfile::detect()` in `recommend_models` or `check_update` after this step.

- [ ] **Step 3: Wire settings into separation**

Load `TafseelSettings` in `run_separation`. Use `SeparationOptions { threads: settings.effective_threads(), ..SeparationOptions::default() }`. If `settings.output_dir` is set, use it as the default output root; otherwise keep `default_separation_dir()`.

- [ ] **Step 4: Register commands and manage state**

In `main()`:
```rust
.manage(AppState::default())
```
Register `get_dashboard`, `get_settings`, and `save_settings` in `generate_handler!`. Keep the existing commands registered.

- [ ] **Step 5: Verify the backend builds and tests**

Run:
```bash
mise exec -- cargo test -p tafseel-core
cd apps/desktop/src-tauri && mise exec -- cargo check
```
Expected: cache/settings tests pass; the Tauri crate checks without errors.

- [ ] **Step 6: Commit**

```bash
git add apps/desktop/src-tauri crates/tafseel-core
git commit -m "perf: serve one cached dashboard payload"
```

---

### Task 3: Frontend pure modules and tests

**Files:**
- Create: `apps/desktop/src/app/format.js`
- Create: `apps/desktop/src/app/themes.js`
- Create: `apps/desktop/src/app/nav.js`
- Create: `apps/desktop/tests/format.test.mjs`
- Create: `apps/desktop/tests/nav.test.mjs`
- Create: `apps/desktop/tests/themes.test.mjs`
- Modify: `apps/desktop/package.json`

**Interfaces:**
- Consumes: nothing from the backend.
- Produces:
  - `formatMb(mb)`, `formatMinutes(rtf)`, `modelSizeMb(model)`, `baseName(path)`
  - `THEMES`, `ACCENTS`, `STORAGE`, `readSetting`, `writeSetting`, `resolveTheme(theme, prefersLight)`, `isValidTheme(id)`, `isValidAccent(id)`
  - `TABS`, `parseTab(value)`, `nextTab(current, direction)`, `isKnownTab(value)`

- [ ] **Step 1: Write failing Node tests**

`format.test.mjs`: 512 MB stays MB, 2048 MB becomes `2.0 GB`, `baseName("/a/b/c.wav") === "c.wav"`, multi-file `modelSizeMb` sums `size_bytes`.

`nav.test.mjs`: `parseTab("settings") === "settings"`, `parseTab("bogus") === "home"`, `parseTab(null) === "home"`, `nextTab("home", 1) === "models"`, `nextTab("settings", 1) === "home"` (or wraps to the first real tab), `nextTab("home", -1)` wraps to the last.

`themes.test.mjs`: `resolveTheme("system", true) === "light"`, `resolveTheme("system", false) === "dark"`, `resolveTheme("amoled", true) === "amoled"`, invalid theme/accent IDs are rejected.

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cd apps/desktop && npm test`  
Expected: FAIL because the modules and `test` script do not exist.

- [ ] **Step 3: Implement the modules**

`format.js`: move the existing helpers from `main.js` unchanged in behavior.

`themes.js`: move `THEMES`, `ACCENTS`, `STORAGE`, `readSetting`, `writeSetting`, and a pure `resolveTheme`. Add `isValidTheme`/`isValidAccent`.

`nav.js`: `TABS = ["home", "models", "studio", "settings"]`; `parseTab` accepts only those and maps legacy `"installed"` to `"models"`; `nextTab` wraps.

Add to `package.json`:
```json
"test": "node --test tests/*.test.mjs"
```

- [ ] **Step 4: Run the tests**

Run: `cd apps/desktop && npm test`  
Expected: all tests pass.

- [ ] **Step 5: Commit**

```bash
git add apps/desktop/src/app apps/desktop/tests apps/desktop/package.json
git commit -m "refactor: split frontend helpers into tested modules"
```

---

### Task 4: App shell, router, and Home

**Files:**
- Replace: `apps/desktop/index.html`
- Replace: `apps/desktop/src/main.js`
- Create: `apps/desktop/src/app/state.js`
- Create: `apps/desktop/src/app/router.js`
- Create: `apps/desktop/src/app/shell.js`
- Create: `apps/desktop/src/app/views/home.js`
- Modify: `apps/desktop/src/styles.css` (structure rules; visual pass in Task 7)

**Interfaces:**
- Consumes: `THEMES`, `ACCENTS`, `STORAGE`, `readSetting`, `writeSetting`, `resolveTheme`, `TABS`, `parseTab`, `nextTab`, `formatMb`.
- Produces:
  - `state` object with `tab`, `hardware`, `catalog`, `tasks`, `installed`, `settings`, `studio`, `theme`, `accent`, `density`, `radius`, `motion`, `fontScale`, `loading`, `error`
  - `setTab(tab)`, `renderCurrentView()`, `applyAppearance()`
  - `renderHome()`, `renderShell()`
  - `boot()` that renders Home before awaiting `invoke("get_dashboard")`

- [ ] **Step 1: Replace `index.html` with the shell**

Keep:
- brand mark and “Tafseel”
- nav buttons: Home, Models, Studio
- actions: hidden Update pill, Check updates, Settings gear
- `<main id="view">`
- toast node

Remove all static Models/Studio/Installed/Settings panels; views render into `#view`.

- [ ] **Step 2: Add state and appearance**

`state.js` initializes `tab` from `parseTab(readSetting(STORAGE.tab, "home"))`, theme/accent/density/radius/motion/fontScale from localStorage, and an empty studio object. `applyAppearance()` sets `document.documentElement.dataset.*`, `color-scheme`, and writes no storage itself.

`main.js` calls `applyAppearance()` synchronously before the first render, then `renderHome()` and `renderShell()`.

- [ ] **Step 3: Add router and shell**

`router.js` maps `TABS` to dynamic view imports, handles `?tab=`, `popstate`, and keyboard:
- `1` Home, `2` Models, `3` Studio
- `←`/`→` move through `TABS`
- `t` cycles themes
- `Esc` closes the Tools menu (when it exists later)

Unknown tabs go Home. `setTab` writes `tafseel.tab` and updates the nav active state without a full page reload.

`shell.js` binds nav buttons, the Settings gear, Check updates, and the hidden Update pill. It must not add tool links in Phase 1.

- [ ] **Step 4: Render Home**

`home.js` renders the centered brand, name, subtitle, and bottom-right actions:
- **Clean audio** navigates to Studio.
- **Start a project** is visible but disabled in Phase 1 with a short caption “Mixer and Editor arrive next”. Do not route it to a fake screen.

Home must render with no network and no backend data.

- [ ] **Step 5: Boot without blocking first paint**

`boot()`:
1. apply appearance
2. render shell + Home
3. `performance.mark("shell")`
4. `await invoke("get_dashboard")`
5. update state and render the active view
6. `performance.mark("dashboard")`
7. schedule the silent update check after 5 s

If `get_dashboard` fails, keep Home usable and show a toast; do not blank the app.

- [ ] **Step 6: Add debug timing**

When `?debug=1`, expose `window.__tafseel = { state, marks: performance.getEntriesByType("mark") }` and log shell/dashboard durations.

- [ ] **Step 7: Verify**

Run: `cd apps/desktop && npm run build`  
Expected: Vite build succeeds.

Manual: launch the app; Home appears before model data; deep links `?tab=settings` and `?tab=bogus` land on Settings and Home respectively; `1/2/3`, arrows, and `t` work.

- [ ] **Step 8: Commit**

```bash
git add apps/desktop/index.html apps/desktop/src
git commit -m "feat: add Home shell and non-blocking dashboard boot"
```

---

### Task 5: Models view without the stat wall

**Files:**
- Create: `apps/desktop/src/app/views/models.js`
- Modify: `apps/desktop/src/app/router.js`
- Modify: `apps/desktop/src/app/shell.js`

**Interfaces:**
- Consumes: `state.hardware`, `state.catalog`, `state.tasks`, `state.installed`, `formatMb`, `modelSizeMb`, `baseName`.
- Produces: `renderModels()`, `openDownloadPage(model)`, `addModel(model)`, `removeModel(model)`, `visibleTaskGroups(tasks)`.

- [ ] **Step 1: Write the failing task-visibility test**

Add `apps/desktop/tests/models.test.mjs`:
- `visibleTaskGroups` includes `clean-media`, `music-4stem`, and `transcription`
- it excludes `denoise` and `text-prompt-separation` from the actionable groups
- it preserves the order `clean-media`, `music-4stem`, `transcription`

Run: `cd apps/desktop && npm test` — expect FAIL.

- [ ] **Step 2: Implement the machine line**

Replace the five stat cards with one line, e.g.:
```text
32 GB RAM · 16 cores · 180 GB free
```
Show a short low-RAM note only when `is_low_ram_device`. Do not show CPU features, physical/logical split, or platform keys on this page.

- [ ] **Step 3: Render actionable groups**

Use the existing recommendation cards and chips. Keep:
- Install page
- Add model file/folder
- warnings
- alternatives

Denoise and Prompt Isolation are not actionable in this pass: either omit them or put them under a collapsed “Not in this build” line with no install button. Do not create a model-only dead end.

- [ ] **Step 4: Move installed models here**

Render the installed list under the recommendations. Each row keeps Verify (if already present) and Remove. Keep the empty state. The old `?tab=installed` deep link maps to Models.

- [ ] **Step 5: Preserve import/remove behavior**

Move `addModel`/`removeModel`/`openDownloadPage` into `models.js`. After import/remove, refresh `state.installed` with `invoke("list_installed_models")` and re-render only Models.

- [ ] **Step 6: Verify**

Run: `cd apps/desktop && npm test && npm run build`  
Manual: Models shows one machine line, recommendations, and installed models; add/remove still works; no CPU-feature wall.

- [ ] **Step 7: Commit**

```bash
git add apps/desktop/src/app/views/models.js apps/desktop/tests/models.test.mjs apps/desktop/src/app/router.js
git commit -m "feat: replace device stats with machine-fit model view"
```

---

### Task 6: Studio and Settings views

**Files:**
- Create: `apps/desktop/src/app/views/studio.js`
- Create: `apps/desktop/src/app/views/settings.js`
- Modify: `apps/desktop/src/app/router.js`
- Modify: `apps/desktop/src/app/state.js`
- Modify: `apps/desktop/src/main.js`

**Interfaces:**
- Consumes: `state.studio`, `state.installed`, `state.settings`, `state.hardware`, `invoke`, `listen`, `open`, `convertFileSrc`, `applyAppearance`.
- Produces: `renderStudio()`, `pickStudioFile()`, `runStudioSeparation()`, `renderSettings()`, `saveBackendSettings()`.

- [ ] **Step 1: Move Studio into its own view**

Preserve the current behavior exactly:
- Choose file (same extensions)
- Model select from installed `clean-media` models
- Separate button and status
- Progress track
- Result: output folder, Open folder, four stem rows with `convertFileSrc` audio, peak clean
- `listen("separation-progress")` updates only Studio state and the Studio status/progress nodes when Studio is active

Do not re-render the whole app on progress.

- [ ] **Step 2: Build Settings — appearance**

Render:
- theme cards for all theme IDs in `themes.js`
- accent swatches plus a custom color input
- density: compact / comfortable
- radius: square / soft / round
- motion: full / reduced
- font scale: 90 / 100 / 110

Each change writes localStorage, calls `applyAppearance()`, and updates only the Settings controls. Selecting a theme must not reset the active tab.

- [ ] **Step 3: Build Settings — backend**

Load `get_settings` after the dashboard. Render:
- processing threads: Auto / 2 / 4 / 6 / 8 (Auto means 4 in this pass)
- default output folder (optional; use the dialog directory picker)
- a Save button that calls `save_settings`
- About: version, catalog date, update source, and a collapsed Diagnostics section with CPU brand/features for the curious user

- [ ] **Step 4: Keep deep links**

`?tab=studio&input=/path&autorun=1` still works. `?tab=settings&theme=amoled&accent=cyan` still applies the theme and accent before render.

- [ ] **Step 5: Verify**

Run: `cd apps/desktop && npm test && npm run build`  
Manual: separate `/tmp/opencode/mix48.wav` with the installed Bandit model; four stems play; settings persist after restart; progress updates do not kick the user out of Studio.

- [ ] **Step 6: Commit**

```bash
git add apps/desktop/src/app/views apps/desktop/src/app/router.js apps/desktop/src/app/state.js apps/desktop/src/main.js
git commit -m "feat: modular Studio and Settings views"
```

---

### Task 7: Themes, customization, and de-slop CSS

**Files:**
- Replace: `apps/desktop/src/styles.css`
- Modify: `apps/desktop/src/app/themes.js`
- Modify: `apps/desktop/src/app/state.js`
- Modify: `apps/desktop/src/app/views/settings.js`

**Interfaces:**
- Consumes: `theme`, `accent`, `density`, `radius`, `motion`, `fontScale`.
- Produces: CSS variables for all tokens and stable class names used by the views.

- [ ] **Step 1: Define the token contract**

On `:root`:
```css
--bg, --panel, --panel-2, --line, --text, --muted, --accent, --accent-strong,
--accent-ink, --danger, --warning, --space, --row-height, --radius,
--transition, --font-scale
```

Every theme sets the surface/text tokens. Every accent sets only accent tokens. Density/radius/motion/font scale set the corresponding tokens.

- [ ] **Step 2: Add themes and accents**

Themes: `dark`, `amoled`, `midnight`, `light`, `nord`, `gruvbox`, `catppuccin`, `tokyo`, `rose-pine`, `solarized`, `paper`, `high-contrast`; `system` resolves to dark/light.

Accents: existing eight plus `custom` (hex from `tafseel.accentCustom`). Ensure text on accent backgrounds uses `--accent-ink`.

- [ ] **Step 3: Remove the AI-dashboard look**

Delete:
- body radial gradients and `--bg-glow`
- panel gradient overlays
- gradient brand mark
- hover transforms
- shadows used as decoration
- glass/backdrop filters (none currently)

Use flat panels, 1px lines, restrained radius, and one accent for action/focus/playhead.

- [ ] **Step 4: Style the shell and Home**

Header is a single row: brand (auto margin), nav, actions. Home fills the space below the header; brand/name centered; actions bottom-right. At narrow widths the header may wrap, but tabs must stay beside the actions rather than becoming a separate full-width row.

- [ ] **Step 5: Style Models, Studio, Settings**

Reuse the existing card/row structure with flat surfaces. Studio progress is a simple bar. Settings uses compact segmented controls and a theme grid with real swatches. No marketing headings.

- [ ] **Step 6: Verify visually**

Run: `cd apps/desktop && npm run build`  
Launch with deep links for at least: `dark`, `amoled`, `light`, `nord`, `paper`, `high-contrast`; accents mint/cyan/custom; density compact; radius square; motion reduced. Check text contrast and that no gradient glow remains.

- [ ] **Step 7: Commit**

```bash
git add apps/desktop/src/styles.css apps/desktop/src/app
git commit -m "style: flat studio surfaces and deep theme customization"
```

---

### Task 8: Performance verification and local install

**Files:**
- Modify: `apps/desktop/scripts/install-linux.sh` only if the build path needs adjustment.
- Test: manual run + timing output.

**Interfaces:**
- Consumes: the built app.
- Produces: a locally installed Linux app and measured timings.

- [ ] **Step 1: Run the full checks**

```bash
mise exec -- cargo fmt --check
mise exec -- cargo clippy --workspace --all-targets -- -D warnings
mise exec -- cargo test -p tafseel-core -p tafseel-engine
cd apps/desktop && npm test && npm run build
cd apps/desktop/src-tauri && mise exec -- cargo clippy -- -D warnings
```

Expected: no failures.

- [ ] **Step 2: Build and install locally**

```bash
cd apps/desktop && ./scripts/install-linux.sh
```

Expected: `~/.local/bin/tafseel-desktop` is replaced and the desktop entry still launches.

- [ ] **Step 3: Measure startup**

Launch with `?debug=1` and record:
- shell mark
- dashboard mark

Targets: shell visible immediately; dashboard under ~1.2 s cold / ~500 ms warm on this machine. If the dashboard is slower, inspect the probe and catalog cache before claiming success.

- [ ] **Step 4: Verify no duplicate scans**

Use the debug timing/state or add temporary counters; confirm one `get_dashboard` call at boot, no `probe_hardware` call from the frontend, and `check_update` does not trigger a hardware probe.

- [ ] **Step 5: Smoke-test the existing flows**

- Models: install page opens, add/verify/remove works.
- Studio: separate `/tmp/opencode/mix48.wav`, four stems written and playable.
- Settings: theme/accent/density/radius/motion/font scale persist after restart.
- Home: Clean audio goes to Studio; Start a project is visibly disabled with its next-phase note.
- Deep links and keyboard navigation.

- [ ] **Step 6: Commit**

```bash
git add apps/desktop/scripts/install-linux.sh
git commit -m "chore: verify and install the Linux foundation build"
```

---

## Self-Review

**Spec coverage:** Phase 1 covers startup performance, one dashboard payload, the Home shell/header, Models without the stat wall, Studio preservation, Settings, themes/customization, and the local install path. Tools, editor, transcription, and karaoke are explicitly out of this plan and get their own plans.

**Type consistency:** `TafseelSettings` fields are `processing_threads` and `output_dir`; the frontend uses those exact names. `get_dashboard` returns `hardware`, `catalog`, `tasks`, `installed`; the frontend state uses the same names. `TABS` uses `home`, `models`, `studio`, `settings`; the legacy `installed` tab maps to `models`.

**Review Focus coverage:** First paint (Task 4 boot order + Task 8 timing), theme flash (Task 4 applyAppearance before render + Task 3 tests), broken flows (Task 5/6 preservation + Task 8 smoke), navigation traps (Task 3 nav tests + Task 4 fallback), progress rerenders (Task 6 Studio-only updates).
