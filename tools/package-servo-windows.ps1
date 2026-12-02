# Local Windows x64 portable build. No installer, CI, signing or upload.
[CmdletBinding()]
param(
    [string]$OutputDirectory = "",
    [switch]$SkipChecks
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Windows is required.' }
if (-not [Environment]::Is64BitOperatingSystem) { throw 'Windows x64 is required.' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $OutputDirectory) {
    $OutputDirectory = Join-Path $root ('dist\NovaBrowser-servo-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
}
$destination = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $destination) {
    throw "Output already exists; choose a new directory: $destination"
}
$parent = Split-Path -Parent $destination
New-Item -ItemType Directory -Force -Path $parent | Out-Null
$stage = Join-Path $parent ('.nova-stage-' + [Guid]::NewGuid().ToString('N'))
$target = 'x86_64-pc-windows-msvc'

function Build-Executable {
    param([string]$Binary, [string[]]$CargoArguments)
    Write-Host "Building $Binary..."
    $lines = & cargo @CargoArguments --target $target --release --message-format=json-render-diagnostics
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed for $Binary ($LASTEXITCODE)." }
    $artifacts = @(
        foreach ($line in $lines) {
            try { $item = $line | ConvertFrom-Json -ErrorAction Stop } catch { continue }
            if ($item.reason -eq 'compiler-artifact' -and $item.target.name -eq $Binary -and $item.executable) {
                $item.executable
            }
        }
    )
    if ($artifacts.Count -ne 1 -or -not (Test-Path -LiteralPath $artifacts[0] -PathType Leaf)) {
        throw "Cargo did not report a unique executable for $Binary."
    }
    return [string]$artifacts[0]
}

function Copy-Artifact {
    param([string]$Source)
    $name = Split-Path -Leaf $Source
    $targetFile = Join-Path $stage $name
    if (Test-Path -LiteralPath $targetFile) {
        if ((Get-FileHash -LiteralPath $Source -Algorithm SHA256).Hash -ne
            (Get-FileHash -LiteralPath $targetFile -Algorithm SHA256).Hash) {
            throw "Conflicting runtime file: $name"
        }
        return
    }
    Copy-Item -LiteralPath $Source -Destination $targetFile
}

Push-Location $root
try {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Cargo is not on PATH.' }
    if (-not $SkipChecks) {
        & (Join-Path $root 'check-nova-servo.cmd')
        if ($LASTEXITCODE -ne 0) { throw 'Local verification failed; packaging stopped.' }
    }
    $renderer = Build-Executable -Binary 'nova-servo-native' -CargoArguments @(
        'build', '--manifest-path', 'engines/servo-native/Cargo.toml', '--locked', '--bin', 'nova-servo-native'
    )
    $desktop = Build-Executable -Binary 'nova-desktop' -CargoArguments @(
        'build', '-p', 'nova-desktop', '--locked', '--no-default-features', '--features', 'servo-embed', '--bin', 'nova-desktop'
    )
    New-Item -ItemType Directory -Path $stage | Out-Null
    foreach ($exe in @($renderer, $desktop)) {
        Copy-Artifact $exe
        Get-ChildItem -LiteralPath (Split-Path -Parent $exe) -Filter '*.dll' -File |
            ForEach-Object { Copy-Artifact $_.FullName }
    }
    foreach ($file in @('README.md', 'THIRD_PARTY_NOTICES.md', 'LICENSE')) {
        if (Test-Path -LiteralPath (Join-Path $root $file) -PathType Leaf) {
            Copy-Artifact (Join-Path $root $file)
        }
    }
    Copy-Artifact (Join-Path $root 'crates/nova-desktop/ui/LUCIDE_LICENSE')
    @'
NovaBrowser - experimental Windows x64 portable build

Start nova-desktop.exe. Keep nova-servo-native.exe and runtime DLLs beside it.
Requires Microsoft WebView2 Runtime and applicable Visual C++ runtime libraries.
This package is not a signed installer. Native rendering and website
compatibility must be tested on the target PC. The normal user profile is
still stored in Windows application data, not beside the executable.
For an independent temporary profile: nova-desktop.exe --private
'@ | Set-Content -LiteralPath (Join-Path $stage 'PORTABLE-README.txt') -Encoding UTF8
    $files = @(Get-ChildItem -LiteralPath $stage -File | Sort-Object Name | ForEach-Object {
        [ordered]@{ name = $_.Name; bytes = $_.Length; sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
    })
    [ordered]@{
        target = $target
        engine = 'servo-0.8.0'
        checksSkipped = [bool]$SkipChecks
        createdUtc = [DateTime]::UtcNow.ToString('o')
        files = $files
    } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $stage 'manifest.json') -Encoding UTF8
    if (Test-Path -LiteralPath $destination) { throw 'Output was created during the build; refusing to overwrite.' }
    Move-Item -LiteralPath $stage -Destination $destination
    Write-Host "Portable build: $destination"
    Write-Host 'Run nova-desktop.exe on Windows and verify rendering before distribution.'
} finally {
    Pop-Location
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
}
