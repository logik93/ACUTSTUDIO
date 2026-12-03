# AutoCut Studio for Windows

AutoCut Studio imports video clips, detects scenes and silence, and builds an editable timeline. It includes six editing styles, draft playback, blur and pixelation for sensitive footage, and H.264/AAC MP4 export. Processing runs locally.

## Use the portable EXE

Open `AutoCut-Studio-Windows-x64.exe` on 64-bit Windows 10 or 11. The executable contains the desktop runtime, FFmpeg and FFprobe. It temporarily extracts the runtime at launch and stores projects, working copies of imported footage, and rendered previews under `%APPDATA%\AutoCut Studio`. Use the export list to save an MP4 to a location you choose.

The executable is unsigned. When downloading a build from GitHub Actions, extract the single EXE from the artifact archive before opening it.

## Import and export formats

Import MP4, MOV, M4V, WebM, MKV, AVI, AVCHD (MTS and M2TS), M2T, TS, MPG, MPEG, M2V, WMV, ASF, FLV, 3GP, 3G2, OGV, VOB, and MXF. The file must contain a playable video stream that the bundled FFmpeg can decode. Interlaced video is deinterlaced when FFprobe identifies its field order.

Exports use H.264 video and AAC audio in MP4. AutoCut tests NVIDIA NVENC, Intel Quick Sync, and AMD AMF with the chosen output size and uses the first working GPU encoder. If the GPU is unavailable or encoding fails, export uses CPU encoding. The completed export shows which encoder was used. Effects, decoding, and draft previews still run on the CPU.

## Build and test

On 64-bit Windows, install Node.js 24 and run these commands from the repository root:

```powershell
npm ci --ignore-scripts
npm run build:win
npm run test:all
```

The packaged deliverable is `dist/AutoCut-Studio-Windows-x64.exe`. The Windows GitHub Actions workflow builds it, checks the editing API against real video, launches the portable EXE for a desktop smoke test, and uploads just the EXE as a build artifact.

To develop the editing engine on Linux, put FFmpeg and FFprobe on your PATH, then run `npm ci --ignore-scripts`, `npm run test:all`, and `npm start`. The development server listens on loopback port 3210.

## Credits and licenses

Based on [AutoCut Studio](https://github.com/tina1yan/autocut-studio/tree/a6d5c901a71004682bbe71c2933e58439e77329f), licensed under the MIT license. The separate FFmpeg and FFprobe executables come from [Gyan's FFmpeg 7.1.1 release](https://github.com/GyanD/codexffmpeg/releases/tag/7.1.1). The Windows package includes that distribution's GPLv3 license, configuration, and [FFmpeg source reference](https://github.com/FFmpeg/FFmpeg/commit/db69d06eee), as well as Electron's license and Chromium notices.
