# Verify a locally produced portable folder without starting its executables.
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$PackageDirectory)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$directory = (Resolve-Path -LiteralPath $PackageDirectory).Path
$manifestPath = Join-Path $directory 'manifest.json'
$manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
if ($manifest.target -ne 'x86_64-pc-windows-msvc' -or $manifest.engine -ne 'servo-0.8.0') {
    throw 'Unsupported portable package manifest.'
}
$seen = @{}
foreach ($entry in $manifest.files) {
    $name = [string]$entry.name
    if (-not $name -or $name -eq '.' -or $name -eq '..' -or
        $name -match '[\\/:]' -or $name -eq 'manifest.json' -or $seen.ContainsKey($name)) {
        throw "Invalid or duplicate manifest file: $name"
    }
    $seen[$name] = $true
    $path = Join-Path $directory $name
    $file = Get-Item -LiteralPath $path
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Expected regular file: $name"
    }
    if ($file.Length -ne $entry.bytes -or
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $entry.sha256) {
        throw "Integrity check failed: $name"
    }
}
foreach ($required in @('nova-desktop.exe', 'nova-servo-native.exe', 'PORTABLE-README.txt')) {
    if (-not $seen.ContainsKey($required)) { throw "Required file missing: $required" }
}
foreach ($file in Get-ChildItem -LiteralPath $directory -Force) {
    if ($file.Name -ne 'manifest.json' -and -not $seen.ContainsKey($file.Name)) {
        throw "Unexpected package entry: $($file.Name)"
    }
}
Write-Host "Verified $($seen.Count) files against the local manifest."
Write-Host 'Integrity checks do not verify publisher identity, runtime dependencies or website compatibility.'
