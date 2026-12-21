# Third-party licenses

Tafseel's own code is MIT. Models are **not bundled**; the app links to the
official download page and the user installs the file. Each catalog entry shows
its license before installation.

## Models

| Model | License | Notes |
|---|---|---|
| Bandit v2 (INT8 ONNX) | CC BY-SA 4.0 (weights), Apache-2.0 (code) | ONNX conversion by FFmpegGUI |
| BS-RoFormer 4-stem (ONNX) | MIT | ONNX export by silverdaw; trained on MUSDB18-HQ |
| Cohere Transcribe 2 (Nano Q8 / Q5 GGUF) | Apache-2.0 | Weights from the Cohere Transcribe 2 GGUF conversions |
| DeepFilterNet3 | MIT OR Apache-2.0 | Code and weights |
| SAM Audio Small/Large (GGUF) | SAM License | Access to the original weights may be gated |

## Runtimes and tools

| Component | License |
|---|---|
| ONNX Runtime | MIT |
| Tauri / Wry / Tao | Apache-2.0 OR MIT |
| Rust crates (`serde`, `sysinfo`, `sha2`, `ureq`, `clap`, …) | Their respective MIT/Apache-2.0 licenses |
| FFmpeg (external executable) | GPL/LGPL depending on the build |
| CrispASR | MIT |
| ggml (vendored by CrispASR) | MIT |
| audio.cpp | Apache-2.0 |
| DeepFilterNet `libDF` | MIT/Apache-2.0 |

FFmpeg is invoked as a separate executable. It is not linked into Tafseel, so
the app remains MIT while FFmpeg keeps its own license. Packagers must ship the
matching FFmpeg license notices and source offer where required.

The Linux install script copies `libcrispasr.so` and the `libggml*.so` runtime
libraries next to the app binary, so the CrispASR (MIT) and ggml (MIT)
notices ship with them.
