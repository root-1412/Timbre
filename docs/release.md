# Release and update pipeline

The app updates itself from **GitHub Releases**. One release publishes
`latest.json` plus the platform artifacts.

## Versioning

- Tag releases `vMAJOR.MINOR.PATCH` (semver).
- Keep the app version in sync across:
  - `Cargo.toml` (`workspace.package.version`)
  - `apps/desktop/src-tauri/Cargo.toml` (`package.version`)
  - `apps/desktop/src-tauri/tauri.conf.json` (`version`)
  - `apps/desktop/package.json` (`version`)
  - the Android shell version name/code (when releasing Android)
- `tafseel-release check-version` verifies the first four files and fails the
  release before building if any version disagrees with the tag.
- Never reuse a version. Never change the Android signing key after the first
  public release, or updates cannot be installed in place.

## Artifacts

| Platform | Artifact | Install/update |
|---|---|---|
| Windows | `Tafseel_<ver>_x64-setup.exe` (NSIS, current-user install) | Download, verify, run installer silently; NSIS stops the running app, installs, and relaunches it |
| Linux | `Tafseel_<ver>_amd64.AppImage` and `Tafseel_<ver>_amd64.deb` | Replace the AppImage in place (keeping `.previous` as rollback); deb upgrades through the package manager |
| Android | `Tafseel-<ver>-arm64.apk` | Download, verify, launch the package installer (user confirms) |

The old repo's Inno Setup script is a useful reference:
`safe to delete/Soundify-old/desktop/package-installer.sh`.

## `latest.json`

Publish it at the release root so this URL is stable:

```
https://github.com/root-1412/Tafseel/releases/latest/download/latest.json
```

Example: [`update-manifest.example.json`](update-manifest.example.json).

The app:

1. fetches `latest.json` (static URL, not the API);
2. compares `version` with the running version;
3. picks the asset for its platform key (`windows-x86_64`, `linux-x86_64`,
   `android-arm64`);
4. downloads to a staging file under `<data>/Tafseel/updates/<version>/`
   and verifies size/SHA-256 before renaming it into place (the Ed25519
   signature field is reserved in the schema and will be verified once signing
   is wired);
5. offers “Update <version>” in the header; downloading and installing are
   separate steps so the user controls when to restart;
6. blocks “Restart to update” while a mix, separation, transcription or other
   active job is running;
7. on Linux replaces the current AppImage atomically and keeps the old one as
   `<name>.previous` for rollback; on Windows launches the NSIS installer
   detached with `/S /UPDATE /R` so it can close the app, replace it, and
   relaunch after installation.

## Packaging Linux bundles

From `apps/desktop`:

```bash
npm run tauri -- build --bundles deb appimage
```

The Linux `beforeBundleCommand` (`scripts/stage-linux-runtime.rs`) runs after
the release build, copies the four CrispASR/GGML SONAME libraries from the
dependency build tree next to the release binary, and rewrites their ELF
`RUNPATH` to `$ORIGIN`. `tauri.linux.conf.json` maps those files into
`/usr/lib/Tafseel` for both the deb and AppImage, and the binary carries
`$ORIGIN/../lib/Tafseel` in its `RUNPATH`. The AppImage target also enables
`bundleMediaFramework` so the GStreamer `asset://` plugin is included and audio
preview works. (`src-tauri/build.rs` also stages libraries for local dev builds
when the CrispASR build tree is already present.)

The AppImage build requires `patchelf` (the CI desktop job installs it).
Verify both artifacts after building:

```bash
rustc scripts/verify-linux-bundle.rs -o /tmp/verify-linux-bundle
/tmp/verify-linux-bundle
```

The verifier extracts each bundle and checks the binary/library `NEEDED`
entries, relative `$ORIGIN` runpaths, CrispASR/GGML libraries and the
GStreamer asset plugin.

## Packaging the Windows installer

From Windows, run this from a Visual Studio Developer PowerShell, or use
`./scripts/build-windows.ps1` from the repo root, which loads the MSVC
developer environment first:

```powershell
npm run tauri -- build --bundles nsis
```

The app itself is Rust/Tauri; FFmpeg and FFprobe are required system tools
(`ffmpeg`/`ffprobe` on `PATH`, or `TAFSEEL_FFMPEG`/`TAFSEEL_FFPROBE` pointing
at them). They are not bundled into the installer.

`tauri.windows.conf.json` runs `scripts/stage-windows-runtime.rs` as
`beforeBundleCommand` after Cargo has built CrispASR. It copies `crispasr.dll`
and the `ggml*.dll` runtime files next to `tafseel-desktop.exe`; the vendored
`ort-sys` patch places `DirectML.dll` from the ONNX Runtime package there too.
CrispASR also needs the MSVC x64 OpenMP runtime, so the staging script copies
`vcomp140.dll` from `VCToolsRedistDir` (x64 folder) or falls back to
`%SystemRoot%\System32`; Tauri's `bundleVCRuntime` does not include it. The
NSIS installer hook (`windows-hooks.nsh`) installs those DLLs beside the
executable after stopping a running copy of the app, and `bundleVCRuntime`
includes the base Visual C++ runtime. The installer is written to
`src-tauri/target/release/bundle/nsis/Tafseel_<ver>_x64-setup.exe`.

## Automated releases

`.github/workflows/release.yml` runs when a `v*` tag is pushed, or manually via
**Actions → Release → Run workflow** with an existing tag. It:

1. **validate** — checks the tag is `vMAJOR.MINOR.PATCH` and runs
   `cargo run -p tafseel-release -- check-version --tag <tag> --root .`.
2. **linux** — installs WebKitGTK/GTK/`patchelf`, builds the frontend, runs
   `npm run tauri -- build --bundles deb appimage`, verifies both bundles and
   uploads the AppImage and deb.
3. **windows** — loads the x64 MSVC developer environment (CrispASR's CMake
   build needs `cl.exe` so Ninja targets MSVC rather than a GNU toolchain from
   `PATH`), builds the NSIS installer, silently installs it into a temp folder
   on the runner to verify `tafseel-desktop.exe` plus the runtime DLLs, and
   uploads the installer.
4. **publish** — downloads both artifact sets, generates a single `latest.json`
   containing the `linux-x86_64` AppImage entry and `windows-x86_64` installer
   entry (SHA-256 and size computed from the built files), creates the GitHub
   Release as a draft if missing, uploads the AppImage, deb, installer and
   `latest.json` (clobbering existing assets), then runs
   `gh release edit --draft=false --prerelease=false --latest` to publish it.
   This also republishes a release that became a hidden draft after its tag was
   moved.

Generate or validate a manifest locally with the release tool:

```bash
# Check versions match a tag
cargo run -p tafseel-release -- check-version --tag v0.1.0 --root .

# Build a manifest for existing Linux and Windows artifacts
cargo run -p tafseel-release -- manifest \
  --version 0.1.0 \
  --tag v0.1.0 \
  --repository root-1412/Tafseel \
  --notes "Tafseel 0.1.0" \
  --asset "linux-x86_64=apps/desktop/src-tauri/target/release/bundle/appimage/Tafseel_0.1.0_amd64.AppImage" \
  --asset "windows-x86_64=apps/desktop/src-tauri/target/release/bundle/nsis/Tafseel_0.1.0_x64-setup.exe" \
  --output latest.json
```

## CI

GitHub Actions (`.github/workflows/ci.yml`):

1. **core** — `cargo fmt --check`, `clippy`, `cargo test --workspace` on Ubuntu
   and Windows.
2. **asr** — format, clippy and tests for `crates/tafseel-asr`.
3. **web** — desktop frontend tests and Vite build.
4. **desktop** — WebKitGTK/Soup/GTK checks, Linux bundle verifier compile and
   clippy for the Tauri shell.
5. **desktop-windows** — clippy, tests and checks for the Windows Tauri shell,
   and compiles/tests the Windows runtime staging script.

The Android release job is not wired yet; add it to
`.github/workflows/release.yml` once its APK pipeline is validated.

## Signing

- **Manifest/artifact:** SHA-256 and size are verified today. Ed25519
  signing/verification is planned (the manifest `signature` field and schema are
  in place); wire it before the first public release.
- **Windows:** Authenticode certificate (optional but strongly recommended to
  avoid SmartScreen warnings).
- **Android:** a stable release keystore; store it in CI secrets, never in git.
- **Linux:** sign the AppImage and the manifest once key management is set up.

## Rollout and rollback

- Use the manifest's `rollout` (0–100) for a staged rollout.
- If a release is broken, publish a fixed `latest.json` pointing at the previous
  version; the app will offer the lower version as a “reinstall previous”
  option.
- Keep the last known-good artifact attached to the release.

## Privacy

The updater sends only the request for `latest.json` and the artifact. No
device identifier, usage data or audio is sent.
