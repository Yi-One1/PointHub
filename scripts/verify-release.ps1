# Pre-release check: does the artifact sitting in dist\ really contain the
# source you are about to ship?
#
# Checks, in order:
#   1. version agrees across Cargo.toml / tauri.conf.json / package.json / package-lock.json
#   2. the setup and the portable zip exist under the new names
#   3. the setup carries the version; the zip holds pointhub.exe + README.txt +
#      LICENSE, and the exe inside the zip also carries the version
#   4. the artifacts are newer than every source file
#   5. dist\release\ has the ASCII upload copies and their bytes match the local ones
#   6. the one-off legacy alias (when present, or required by -LegacyAlias)
#      is byte-identical to the setup
#   7. with -Remote: the GitHub release asset digest equals the local file
#
# Pure ASCII on purpose: Windows PowerShell 5.1 parses .ps1 files with the ANSI
# code page unless a BOM is present, so non-ASCII text can break the script.

param(
    # Version to check. Defaults to [workspace.package] version in Cargo.toml.
    [string]$Version,
    # Also compare against the GitHub release assets (needs gh + network).
    [switch]$Remote,
    # Require the one-off old-name setup for 0.28.0 (skipped on later releases).
    [switch]$LegacyAlias
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root "dist"
$releaseDir = Join-Path $dist "release"
. (Join-Path $root "scripts\lib\artifact-names.ps1")

$failures = New-Object System.Collections.ArrayList

function Add-Check([string]$name, [bool]$ok, [string]$detail) {
    $tag = if ($ok) { "PASS" } else { "FAIL" }
    $color = if ($ok) { "Green" } else { "Red" }
    Write-Host ("[{0}] {1}" -f $tag, $name) -ForegroundColor $color
    if ($detail) { Write-Host ("       {0}" -f $detail) -ForegroundColor DarkGray }
    if (-not $ok) { [void]$failures.Add($name) }
}

# --- 1. version consistency -------------------------------------------------
if (-not $Version) { $Version = Read-PointHubVersion $root }
$arch = Get-ArtifactArch
$names = Get-PointHubNames -Version $Version -Arch $arch

$pkg = ([System.IO.File]::ReadAllText((Join-Path $root "apps\desktop\ui\package.json"), [System.Text.Encoding]::UTF8) | ConvertFrom-Json).version
$tauri = ([System.IO.File]::ReadAllText((Join-Path $root "apps\desktop\src-tauri\tauri.conf.json"), [System.Text.Encoding]::UTF8) | ConvertFrom-Json).version
$lockText = [System.IO.File]::ReadAllText((Join-Path $root "apps\desktop\ui\package-lock.json"), [System.Text.Encoding]::UTF8)
$lock = if ($lockText -match '"name"\s*:\s*"pointhub-ui"\s*,\s*"version"\s*:\s*"([^"]+)"') { $Matches[1] } else { "" }
$same = ($pkg -eq $Version) -and ($tauri -eq $Version) -and ($lock -eq $Version)
Add-Check "version agrees" $same ("cargo={0}  tauri.conf.json={1}  package.json={2}  package-lock.json={3}" -f $Version, $tauri, $pkg, $lock)

# --- 2. artifacts exist -----------------------------------------------------
$setupPath = Join-Path $dist $names.LocalSetup
$zipPath = Join-Path $dist $names.LocalPortable
Add-Check "setup exists" (Test-Path $setupPath) $names.LocalSetup
Add-Check "portable zip exists" (Test-Path $zipPath) $names.LocalPortable

# --- 3. artifacts carry the version, zip has the expected contents ----------
if (Test-Path $setupPath) {
    $fv = (Get-Item $setupPath).VersionInfo.FileVersion
    Add-Check ("FileVersion of " + $names.LocalSetup) ($fv -eq $Version) ("file={0}  expected={1}" -f $fv, $Version)
}

if (Test-Path $zipPath) {
    if (-not ("System.IO.Compression.ZipFile" -as [type])) {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
    }
    $zip = [System.IO.Compression.ZipFile]::OpenRead($zipPath)
    try {
        $entries = @($zip.Entries | ForEach-Object { $_.FullName })
        Add-Check "zip has no wrapper folder" (-not ($entries | Where-Object { $_ -like "*/*" -or $_ -like "*\*" })) ($entries -join ", ")
        foreach ($want in @("pointhub.exe", "README.txt", "LICENSE")) {
            Add-Check ("zip contains " + $want) ($entries -contains $want) ""
        }
        $entry = $zip.Entries | Where-Object { $_.FullName -eq "pointhub.exe" } | Select-Object -First 1
        if ($entry) {
            $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("pointhub-zipcheck-{0}.exe" -f $PID)
            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $tmp, $true)
            $fv = (Get-Item $tmp).VersionInfo.FileVersion
            Add-Check "zip exe FileVersion" ($fv -eq $Version) ("file={0}  expected={1}" -f $fv, $Version)
            Remove-Item -LiteralPath $tmp -Force
        }
    } finally {
        $zip.Dispose()
    }
}

# --- 4. artifacts are newer than every source file --------------------------
$src = @()
$src += Get-ChildItem (Join-Path $root "crates") -Recurse -File -Include *.rs, *.toml -ErrorAction SilentlyContinue
$src += Get-ChildItem (Join-Path $root "apps\desktop\src-tauri\src") -Recurse -File -ErrorAction SilentlyContinue
$src += Get-ChildItem (Join-Path $root "apps\desktop\ui\src") -Recurse -File -ErrorAction SilentlyContinue
$src += Get-ChildItem (Join-Path $root "apps\desktop\ui") -File -Filter "index.html" -ErrorAction SilentlyContinue
$src += Get-ChildItem (Join-Path $root "packaging") -Recurse -File -ErrorAction SilentlyContinue
$src += Get-Item (Join-Path $root "Cargo.toml") -ErrorAction SilentlyContinue
$src += Get-Item (Join-Path $root "LICENSE") -ErrorAction SilentlyContinue
$newest = $src | Sort-Object LastWriteTime -Descending | Select-Object -First 1

foreach ($a in @($setupPath, $zipPath) | Where-Object { Test-Path $_ } | ForEach-Object { Get-Item $_ }) {
    $fresh = $a.LastWriteTime -ge $newest.LastWriteTime
    Add-Check ("artifact newer than source: " + $a.Name) $fresh (
        "artifact={0:yyyy-MM-dd HH:mm:ss}  newest source={1} {2:yyyy-MM-dd HH:mm:ss}" -f `
            $a.LastWriteTime, $newest.Name, $newest.LastWriteTime)
}

# --- 5. ASCII release copies match the local bytes --------------------------
$pairs = @(
    @{ Local = $names.LocalSetup; Release = $names.ReleaseSetup },
    @{ Local = $names.LocalPortable; Release = $names.ReleasePortable }
)
foreach ($p in $pairs) {
    $localPath = Join-Path $dist $p.Local
    $relPath = Join-Path $releaseDir $p.Release
    if (-not (Test-Path $localPath)) { continue }
    $copied = Test-Path $relPath
    Add-Check ("release copy: " + $p.Release) $copied ""
    if ($copied) {
        $h1 = (Get-FileHash $localPath -Algorithm SHA256).Hash.ToLower()
        $h2 = (Get-FileHash $relPath -Algorithm SHA256).Hash.ToLower()
        Add-Check ("release bytes match: " + $p.Release) ($h1 -eq $h2) ("local={0}  release={1}" -f $h1.Substring(0, 12), $h2.Substring(0, 12))
    }
}

# --- 6. one-off legacy alias ------------------------------------------------
$legacyPath = Join-Path $releaseDir $names.LegacySetup
$legacy = Test-Path $legacyPath
if ($LegacyAlias) {
    Add-Check ("legacy alias: " + $names.LegacySetup) $legacy "0.28.0 only; rebuild with -LegacySetup"
}
if ($legacy -and (Test-Path $setupPath)) {
    $h1 = (Get-FileHash $setupPath -Algorithm SHA256).Hash.ToLower()
    $h2 = (Get-FileHash $legacyPath -Algorithm SHA256).Hash.ToLower()
    Add-Check "legacy alias bytes match setup" ($h1 -eq $h2) $names.LegacySetup
}

# --- 7. optional: remote assets match the local bytes -----------------------
if ($Remote) {
    # Read gh output as UTF-8: PS 5.1 decodes child-process stdout with the ANSI
    # code page, so a Chinese asset label turned into mojibake and broke JSON
    # parsing (hit on 0.22.1). Encoding is the only fix needed.
    $prevEnc = [Console]::OutputEncoding
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
    try {
        $release = gh release view ("v" + $Version) --json assets 2>$null | ConvertFrom-Json
    } finally {
        [Console]::OutputEncoding = $prevEnc
    }
    $remoteAssets = @()
    if ($release) { $remoteAssets = @($release.assets) }
    if (-not $remoteAssets) {
        Add-Check "remote release v$Version" $false "release not found or gh not available"
    } else {
        foreach ($p in $pairs) {
            $localPath = Join-Path $dist $p.Local
            if (-not (Test-Path $localPath)) { continue }
            $remoteAsset = $remoteAssets | Where-Object { $_.name -eq $p.Release }
            if (-not $remoteAsset) {
                Add-Check ("remote has " + $p.Release) $false "asset missing on the release"
                continue
            }
            $localHash = (Get-FileHash $localPath -Algorithm SHA256).Hash.ToLower()
            $digest = ($remoteAsset.digest -replace "^sha256:", "").ToLower()
            $hit = ($digest -and ($localHash -eq $digest) -and ($remoteAsset.size -eq (Get-Item $localPath).Length))
            Add-Check ("remote bytes match: " + $p.Release) $hit ("local={0}  remote={1}  size={2}" -f $localHash.Substring(0, 12), $digest.Substring(0, [Math]::Min(12, $digest.Length)), $remoteAsset.size)
        }
    }
}

Write-Host ""
if ($failures.Count -eq 0) {
    Write-Host "ALL CHECKS PASSED (v$Version, $arch)" -ForegroundColor Green
    exit 0
}
Write-Host ("{0} CHECK(S) FAILED: {1}" -f $failures.Count, ($failures -join "; ")) -ForegroundColor Red
exit 1