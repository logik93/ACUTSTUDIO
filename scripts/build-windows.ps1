$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

$archiveName = 'ffmpeg-7.1.1-essentials_build'
$sha256 = '04861d3339c5ebe38b56c19a15cf2c0cc97f5de4fa8910e4d47e5e6404e4a2d4'
$work = Join-Path ([System.IO.Path]::GetTempPath()) ([System.Guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $download = Join-Path $work 'ffmpeg-release.zip'
    Invoke-WebRequest -Uri "https://github.com/GyanD/codexffmpeg/releases/download/7.1.1/$archiveName.zip" -OutFile $download
    if ((Get-FileHash -Algorithm SHA256 $download).Hash.ToLowerInvariant() -ne $sha256) {
        throw 'FFmpeg archive checksum did not match.'
    }
    Expand-Archive -Path $download -DestinationPath $work
    $extracted = Join-Path $work $archiveName
    $env:AUTOCUT_TOOLS_ZIP = Join-Path $work 'tools.zip'
    Compress-Archive -CompressionLevel Fastest -DestinationPath $env:AUTOCUT_TOOLS_ZIP -Path @(
        (Join-Path $extracted 'bin/ffmpeg.exe'),
        (Join-Path $extracted 'bin/ffprobe.exe'),
        (Join-Path $extracted 'LICENSE'),
        (Join-Path $extracted 'README.txt')
    )
    cargo build --locked --release --features portable --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed with exit code $LASTEXITCODE." }
    New-Item -ItemType Directory -Force -Path dist | Out-Null
    Copy-Item target/x86_64-pc-windows-msvc/release/autocut-studio.exe dist/AutoCut-Studio-Windows-x64.exe -Force
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
