#Requires -Version 7.4
[CmdletBinding()]
param(
    [switch]$Install,
    [ValidateSet('Check','Build','Desktop','Scratch','Timing')]
    [string]$Mode = 'Check',
    [string]$ProfileName,
    [string]$TimingLog,
    [string]$Restore,
    [ValidateRange(3,3600)]
    [int]$Seconds = 120,
    [ValidateSet('pool','1080p60','2160p60')]
    [string]$Video = 'pool'
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (!$IsWindows -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    throw 'Use Windows x64 PowerShell 7 for the Windows dependency check.'
}

$cache = Join-Path $env:LOCALAPPDATA 'H-next\tools'
$ffmpeg = 'ffmpeg-n9.1-55-g7b14643730-win64-lgpl-shared-9.1'
$clang = 'libclang.runtime.win-x64.23.1.5'

function Install-CheckedArchive($Url, $Digest, $Destination) {
    $file = Join-Path $cache (Split-Path $Url -Leaf)
    if (!(Test-Path $file) -or (Get-FileHash $file).Hash -ne $Digest) {
        Invoke-WebRequest $Url -OutFile $file
    }
    if ((Get-FileHash $file).Hash -ne $Digest) {
        throw "Unexpected SHA-256 for $file"
    }
    [IO.Compression.ZipFile]::ExtractToDirectory($file, $Destination, $true)
}

if ($Install) {
    New-Item -ItemType Directory -Path $cache -Force | Out-Null
    Install-CheckedArchive "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-12-22-12-44/$ffmpeg.zip" '05e6a1318a8074f6e37cb4b83d0d45e09e4d21ee8156691c471da3a4f5cb7743' $cache
    Install-CheckedArchive "https://api.nuget.org/v3-flatcontainer/libclang.runtime.win-x64/23.1.5/$clang.nupkg" '1eefa8382eabe7c758a9216596582301d04463ee73239e2a8a53cdf7c21e7c10' "$cache\$clang"
}

$options = @()
if ($TimingLog) {
    if ($Mode -notin @('Scratch','Desktop')) {
        throw 'Use -TimingLog with -Mode Scratch or -Mode Desktop.'
    }
    $options += @('--timing-log', [IO.Path]::GetFullPath($TimingLog, $PWD.Path))
}

$oldFixture = $env:H_NEXT_FIXTURE
$oldTiming = $env:H_NEXT_TIMING_SECS
$oldVideo = $env:H_NEXT_TIMING_VIDEO
$oldPath, $oldFFmpeg, $oldClang = $env:PATH, $env:FFMPEG_DIR, $env:LIBCLANG_PATH
Push-Location "$PSScriptRoot\.."
try {
    $env:FFMPEG_DIR = "$cache\$ffmpeg"
    $env:LIBCLANG_PATH = "$cache\$clang\runtimes\win-x64\native"
    if (!(Test-Path "$env:FFMPEG_DIR\lib\avformat.lib") -or !(Test-Path "$env:LIBCLANG_PATH\libclang.dll")) {
        throw 'Run tools/check-native.ps1 -Install to install the native SDKs.'
    }
    $env:PATH = "$env:FFMPEG_DIR\bin;$oldPath"
    if (($ProfileName -or $Restore) -and $Mode -ne 'Desktop') {
        throw 'Use -ProfileName and -Restore with -Mode Desktop.'
    }
    if ($Mode -eq 'Timing') {
        $env:H_NEXT_TIMING_SECS = [string]$Seconds
        $env:H_NEXT_TIMING_VIDEO = $Video.ToLowerInvariant()
        cargo.exe test --locked --release -p h-desktop --features media --lib sustained_caption_presentation -- --ignored --nocapture --test-threads=1
        return
    }
    $env:H_NEXT_TIMING_SECS = '3'
    $env:H_NEXT_TIMING_VIDEO = 'pool'
    if ($Mode -eq 'Desktop') {
        if ($ProfileName) { $options += @('--profile', $ProfileName) }
        if ($Restore) { $options += @('--restore', $Restore) }
        cargo.exe run --locked -p h-desktop --features media -- @options
        return
    }
    if ($Mode -eq 'Scratch') {
        cargo.exe run --locked -p h-desktop --features media --example scratch -- @options
        return
    }
    if ($Mode -eq 'Build') {
        cargo.exe build --locked -p h-desktop --features media --bins --examples
        return
    }
    cargo.exe fmt --all -- --check
    cargo.exe clippy --locked --workspace --all-targets --all-features -- -D warnings
    $env:H_NEXT_FIXTURE = & "$PSScriptRoot\package-binaurals.ps1"
    cargo.exe test --locked --workspace --all-features -- --include-ignored --nocapture
} finally {
    Pop-Location
    $env:H_NEXT_FIXTURE = $oldFixture
    $env:H_NEXT_TIMING_SECS = $oldTiming
    $env:H_NEXT_TIMING_VIDEO = $oldVideo
    $env:PATH, $env:FFMPEG_DIR, $env:LIBCLANG_PATH = $oldPath, $oldFFmpeg, $oldClang
}
