# Building Timbre for Windows

Timbre's desktop app is Rust + Tauri v2 with a system WebView2 runtime.
FFmpeg/FFprobe remain separate system tools (not bundled), keeping the
installer small.

## Requirements on the Windows machine

- **Windows 10/11 x64**
- **Rust** (rustup, stable, MSVC toolchain)
- **Node.js 20+**
- **Microsoft C++ Build Tools** (Desktop development with C++) and CMake
- **WebView2 runtime** (preinstalled on Windows 11; install the Evergreen
  runtime on Windows 10)
- **FFmpeg and FFprobe** on `PATH`, or set `TIMBRE_FFMPEG` and
  `TIMBRE_FFPROBE` to their executable paths. The app's preflight check
  reports a missing FFmpeg/FFprobe and blocks decode/export until it is
  available.

## Build and package

From PowerShell at the repository root:

```powershell
.\apps\desktop\scripts\build-windows.ps1
```

Or from `apps\desktop` inside a **Visual Studio Developer PowerShell**
(the script above initializes the MSVC environment for you):

```powershell
npm install
npm run tauri -- build --bundles nsis
```

Initialize the MSVC developer environment before a direct `npm run tauri`
build. CrispASR configures CMake with Ninja when it is available; without
`cl.exe` and the Windows SDK on `PATH`, CMake can select a GNU toolchain from
the machine's `PATH`, producing an import library that lacks CrispASR's
microphone exports and fails at link time.

Outputs:

```
apps\desktop\src-tauri\target\release\timbre-desktop.exe
apps\desktop\src-tauri\target\release\bundle\nsis\Timbre_<version>_x64-setup.exe
```

The NSIS installer installs per-user (`currentUser`) and bundles the CrispASR
and ONNX Runtime runtime DLLs next to `timbre-desktop.exe`:

- `crispasr.dll`
- `ggml.dll`
- `ggml-base.dll`
- `ggml-cpu.dll`
- `DirectML.dll` (from the ONNX Runtime package used by the Rust engine)
- `vcomp140.dll` (MSVC x64 OpenMP runtime used by CrispASR)

`tauri.windows.conf.json` runs `scripts/stage-windows-runtime.rs` before
bundling to copy the CrispASR DLLs from the CrispASR build tree into
`src-tauri\target\release`; the vendored `ort-sys` patch places `DirectML.dll`
from the ONNX Runtime package there too. The staging script also copies
`vcomp140.dll` from `VCToolsRedistDir` (preferring the `x64` folder) or
`%SystemRoot%\System32`; `apps/desktop/scripts/build-windows.ps1` loads the MSVC developer
environment so `VCToolsRedistDir` is available. `windows-hooks.nsh` packs those
DLLs into the installer and removes them on uninstall. `bundleVCRuntime`
includes the base Visual C++ runtime DLLs, not OpenMP.

The app itself does not download models. Use the Models page to import or
install the models you want. Transcription runs through CrispASR; clean-media
and music-stem separation run through the ONNX Runtime-based Rust engine
(Bandit v2 and BS-RoFormer), whose runtime DLLs are staged beside the app.

## Updates

The app checks:
`https://github.com/root-1412/Timbre/releases/latest/download/latest.json`

When a new version is published, the header offers an update button. Download
and install are separate clicks; on Windows the updater launches the NSIS
installer detached with `/S /UPDATE /R`, so NSIS closes the running app,
replaces it, and relaunches Timbre. The updater refuses to restart while a
mix, separation, transcription, or export job is active.

## Manual VM checklist

1. Launch the installed app from the Start menu; the device panel should show
   the VM's CPU/RAM.
2. Confirm `ffmpeg -version` and `ffprobe -version` work, or set
   `TIMBRE_FFMPEG`/`TIMBRE_FFPROBE`; verify preflight reports a missing
   tool when it is absent.
3. Run Studio/Mixer or Transcribe on a small file and confirm the result and
   export work.
4. Check the Models page can import a local model and verify its SHA-256.
5. Run **Check updates**; verify it reports up to date or offers the newer
   version from `latest.json`.
6. Check the app runs from a normal user account without admin rights.

## Notes

- Cross-compiling from Linux is not supported for the Windows NSIS bundle;
  build on Windows (CI runs on `windows-latest`).
- Android is a separate milestone.
