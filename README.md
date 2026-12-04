# AutoCut Studio

AutoCut Studio is a native Rust desktop editor for automatically assembling and editing video. It runs locally and uses FFmpeg and FFprobe for media processing. The portable Windows executable includes both tools.

## Windows

Download `AutoCut-Studio-Windows-x64.exe` from the [latest release](https://github.com/logik93/ACUTSTUDIO/releases/latest). Open it on 64-bit Windows 10 or 11. The executable is unsigned. It extracts the media tools on first launch under `%APPDATA%\AutoCut Studio\tools`.

Import or drop videos, choose a style and output size, and click **Auto Edit**. Adjust trim points, clip order, and transitions in the timeline. **Render preview** provides a low-resolution preview with a frame selector for drawing blur, pixelation, or solid-box redactions. **Play video** opens the rendered preview in the default video player. **Export MP4** saves H.264/AAC video to the location you choose.

The app reads existing AutoCut Studio 1.x projects in `%APPDATA%\AutoCut Studio\state\project.json` and saves edits to `project-rust.json`. New imports reference the source files in place. Keep imported source files accessible while editing.

Supported inputs include MP4, MOV, M4V, WebM, MKV, AVI, MTS, M2TS, M2T, TS, MPG, MPEG, M2V, WMV, ASF, FLV, 3GP, 3G2, OGV, VOB, and MXF. The file needs a usable video stream and timing information. Interlaced inputs with known field order are deinterlaced before rendering.

## GPU encoding

- **Auto (GPU preferred)** tries NVIDIA NVENC, AMD AMF, Intel Quick Sync, and the Windows Media Foundation hardware encoder. If none completes the export successfully, it retries with CPU encoding.
- **Require GPU** tries the same hardware encoders and reports their failures when no GPU can complete the export.
- **CPU only** uses libx264.

The editor shows the encoder used, and **Encoder and media details** shows driver or encoder errors reported by FFmpeg. On NVIDIA, NVENC requires a model that includes an H.264 hardware encoder and a compatible driver. This includes the GTX 1660 and many GTX 10-series models. On AMD, support depends on the GPU's hardware video encoder and AMF driver. Effects, decoding, and draft previews still use the CPU.

## Build and test

On Windows with the MSVC Rust toolchain, run `cargo test --locked` and then `./scripts/build-windows.ps1` in PowerShell. The build downloads and verifies the FFmpeg archive before embedding it. The standalone deliverable is `dist/AutoCut-Studio-Windows-x64.exe`.

On Linux, install FFmpeg and FFprobe and put them on PATH. Use `cargo test --locked` for unit tests, `cargo run --locked` for the desktop app, or `cargo run --locked -- --smoke-test` to test MTS analysis, timeline assembly, redaction, and GPU selection or CPU fallback without opening a desktop window.

## Credits and licenses

Based on [AutoCut Studio](https://github.com/tina1yan/autocut-studio/tree/a6d5c901a71004682bbe71c2933e58439e77329f), licensed under the MIT license. The separate FFmpeg and FFprobe executables come from [Gyan's FFmpeg 7.1.1 release](https://github.com/GyanD/codexffmpeg/releases/tag/7.1.1). The app extracts that distribution's GPLv3 license, configuration, and [FFmpeg source reference](https://github.com/FFmpeg/FFmpeg/commit/db69d06eee) alongside the binaries.
