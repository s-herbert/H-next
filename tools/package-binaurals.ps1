#Requires -Version 7.4
# Produce a local review folder, separate from all personal profiles.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Push-Location "$PSScriptRoot\.."
try {
    cargo.exe build --locked -p h-binaurals
    $target = (cargo.exe metadata --locked --format-version 1 --no-deps | ConvertFrom-Json).target_directory
    $program = Join-Path $target 'debug\h-binaurals.exe'
    $output = Join-Path $target 'packages\binaurals'
    New-Item -ItemType Directory -Path $output -Force | Out-Null
    $manifest = Join-Path $output 'manifest.hnext'
    & $program --manifest > $manifest
    Copy-Item $program (Join-Path $output 'backend.exe') -Force
    Write-Output $manifest
} finally {
    Pop-Location
}
