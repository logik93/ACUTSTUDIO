# AutoCut Studio

AutoCut Studio is a Rust desktop video editor with the original v1.0.0 interface. It runs locally and uses FFmpeg and FFprobe for media processing. The portable Windows executable includes both tools and displays the interface in Microsoft Edge WebView2.

## Windows

Download `AutoCut-Studio-Windows-x64.exe` from the [latest release](https://github.com/logik93/ACUTSTUDIO/releases/latest). Open it on 64-bit Windows 10 or 11 with the Microsoft Edge WebView2 Runtime installed. The executable is unsigned. It extracts the media tools on first launch under `%APPDATA%\AutoCut Studio\tools`.

Drop or import footage, choose a style, and click **Auto Edit**. Adjust trim points, clip order, transitions, or privacy masks. **Render preview** plays the low-resolution draft in the editor. **Export MP4** renders an H.264/AAC file that you can download from the export list.

Existing Rust projects and earlier AutoCut projects load from the same application data folder. New imports are stored as local working copies.

Supported inputs include MP4, MOV, M4V, WebM, MKV, AVI, MTS, M2TS, M2T, TS, MPG, MPEG, M2V, WMV, ASF, FLV, 3GP, 3G2, OGV, VOB, and MXF. Interlaced inputs with known field order are deinterlaced before rendering.

## Projects and editing tools

- **Save project** downloads an `.autocut` session file. **Open project** restores footage references, timeline edits, redactions, and variants on the same machine. Keep the local media library available. The project file does not embed copies of videos.
- **Generate variants** builds 30-, 60-, and 120-second target edits. The variant bar shows the actual duration. Footage length, locked shots, and transitions can affect it. **Lock clip** keeps its source and trim points during automatic editing.
- Preview transport supports play/pause, one-frame stepping for rendered previews, seeking, speed and mute. Use **Space** and **Left/Right Arrow** when a form control does not have focus.
- **Track face** samples the selected clip and sets a portrait crop path around a visible frontal face. If tracking is unsuitable, use **Custom portrait framing** to adjust the start and end manually.
- **Transcript** accepts an SRT associated with the selected source. Search passages, click a cue's timestamp to preview it, choose **Keep** to lock that excerpt or **Cut** to remove it from the timeline. For optional offline speech recognition, install a compatible [whisper.cpp](https://github.com/ggml-org/whisper.cpp) CLI and local model, then set the `AUTOCUT_WHISPER` and `AUTOCUT_WHISPER_MODEL` environment variables to their paths before starting AutoCut.
- **Sync audio and switch angle** aligns two recordings using matching audio in their first 90 seconds, searching within ±30 seconds. It keeps the original audio. **Switch from playhead** splits an unlocked clip in the current timeline preview and changes the angle from that point onward.
- **Batch export** snapshots the current edit and queues landscape, portrait, and square files. Each format can override portrait framing with a centered crop or embed optional subtitles as a selectable MP4 track. The job list shows the encoder and links to completed files.

## Hardware acceleration

Open **Hardware acceleration** in the left panel.

- **Auto (GPU preferred)** tries NVIDIA NVDEC and Windows Direct3D 11 hardware decoding during analysis and render. Preview and export try NVIDIA NVENC, AMD AMF, Intel Quick Sync, and the Windows Media Foundation hardware encoder. If needed, they retry with software decoding or encoding.
- **Require GPU** requires hardware decoding during video analysis and hardware encoding for preview and export. If an input format cannot be decoded in hardware during a render, the editor can still use software decoding with a hardware encoder.
- **CPU only** decodes in software and encodes with libx264.

Imported clips show the decoder used for analysis. Preview and export completion messages identify both the decoder and encoder. Open **Hardware acceleration** for detailed driver and encoder errors. On a GeForce GTX 1070 with a compatible driver, supported H.264/HEVC clips can use NVDEC and H.264 output can use NVENC. Input codec profiles affect hardware decoding support. Scene comparison, audio analysis, and timeline effects still run on the CPU.

## Build and test

On Windows with the MSVC Rust toolchain, run `cargo test --locked` and then `./scripts/build-windows.ps1` in PowerShell. The build downloads and verifies the FFmpeg archive before embedding it. The standalone deliverable is `dist/AutoCut-Studio-Windows-x64.exe`.

On Linux, install FFmpeg and FFprobe and put them on PATH. Use `cargo test --locked` for unit tests, `cargo run --locked -- --serve` to open the interface from the printed localhost URL, or `cargo run --locked -- --smoke-test` to exercise AVCHD analysis, timeline assembly, preview and MP4 export.

## Credits and licenses

Based on [AutoCut Studio](https://github.com/tina1yan/autocut-studio/tree/a6d5c901a71004682bbe71c2933e58439e77329f), licensed under the MIT license. The separate FFmpeg and FFprobe executables come from [Gyan's FFmpeg 7.1.1 release](https://github.com/GyanD/codexffmpeg/releases/tag/7.1.1). The app extracts that distribution's GPLv3 license, configuration, and [FFmpeg source reference](https://github.com/FFmpeg/FFmpeg/commit/db69d06eee) alongside the binaries.

Portrait face tracking uses the [SeetaFace model bundled by Rustface](https://github.com/atomashpolskiy/rustface) under the [BSD-2-Clause license](assets/SeetaFace-LICENSE.txt).
