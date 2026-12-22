# Build Timbre Desktop on Windows.
#
# Run from the repository root in PowerShell:
#   .\apps\desktop\scripts\build-windows.ps1
#
# Requirements: Rust stable, Node.js 20+, Visual Studio C++ Build Tools,
# WebView2 runtime, and FFmpeg/FFprobe (on PATH, or TIMBRE_FFMPEG /
# TIMBRE_FFPROBE set to the executables).

$ErrorActionPreference = "Stop"

Write-Host "== Timbre Windows build ==" -ForegroundColor Cyan
rustc --version
node --version
npm --version

# CrispASR configures CMake with Ninja when available, and CMake picks GCC
# instead of MSVC unless the Visual Studio developer environment is active.
$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) {
    throw "vswhere.exe not found. Install Visual Studio 2022 Build Tools with the Desktop development with C++ workload."
}
$vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vsPath) {
    throw "Visual Studio C++ build tools were not found. Install Visual Studio 2022 Build Tools with the Desktop development with C++ workload."
}
$vcvars = Join-Path $vsPath "VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path $vcvars)) {
    throw "vcvars64.bat not found at $vcvars."
}
foreach ($line in (& cmd.exe /c "`"$vcvars`" >nul && set")) {
    $separator = $line.IndexOf("=")
    if ($separator -gt 0) {
        [Environment]::SetEnvironmentVariable($line.Substring(0, $separator), $line.Substring($separator + 1), "Process")
    }
}
if ($LASTEXITCODE -ne 0 -or -not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    throw "Failed to initialize the MSVC developer environment from $vcvars."
}

$ffmpeg = if ($env:TIMBRE_FFMPEG) { $env:TIMBRE_FFMPEG } else { "ffmpeg" }
$ffprobe = if ($env:TIMBRE_FFPROBE) { $env:TIMBRE_FFPROBE } else { "ffprobe" }
foreach ($tool in @($ffmpeg, $ffprobe)) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "Missing $tool. Install FFmpeg and add ffmpeg/ffprobe to PATH, or set TIMBRE_FFMPEG and TIMBRE_FFPROBE."
    }
}

Push-Location (Join-Path $PSScriptRoot "..")
try {
    if (-not (Test-Path "node_modules")) {
        npm install
    }
    npm run tauri -- build --bundles nsis
    Write-Host ""
    Write-Host "Built:" -ForegroundColor Green
    Write-Host "  apps\desktop\src-tauri\target\release\timbre-desktop.exe"
    Write-Host "  apps\desktop\src-tauri\target\release\bundle\nsis\Timbre_<version>_x64-setup.exe"
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "Optional CLI build:" -ForegroundColor Cyan
cargo build --release -p timbre-cli
