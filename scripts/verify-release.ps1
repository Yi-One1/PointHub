# Pre-release check: does the artifact sitting in dist\ really contain the
# source you are about to ship?
#
# Three mechanical checks, no judgement calls:
#   1. version agrees across Cargo.toml / package.json / tauri.conf.json / artifact
#   2. the artifact is newer than every source file
#      (this is the check that catches "packaged from yesterday's code")
#   3. with -Remote: the GitHub release asset digest equals the local file
#
# Pure ASCII on purpose: Windows PowerShell 5.1 parses .ps1 files with the ANSI
# code page unless a BOM is present, so non-ASCII text can break the script.

param(
    # Version to check. Defaults to [workspace.package] version in Cargo.toml.
    [string]$Version,
    # Also compare against the GitHub release assets (needs gh + network).
    [switch]$Remote
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root "dist"

$failures = New-Object System.Collections.ArrayList

function Add-Check([string]$name, [bool]$ok, [string]$detail) {
    $tag = if ($ok) { "PASS" } else { "FAIL" }
    $color = if ($ok) { "Green" } else { "Red" }
    Write-Host ("[{0}] {1}" -f $tag, $name) -ForegroundColor $color
    if ($detail) { Write-Host ("       {0}" -f $detail) -ForegroundColor DarkGray }
    if (-not $ok) { [void]$failures.Add($name) }
}

# --- 1. version consistency -------------------------------------------------
if (-not $Version) {
    $cargoText = Get-Content (Join-Path $root "Cargo.toml") -Raw
    $m = [regex]::Match($cargoText, '(?m)^version\s*=\s*"([^"]+)"')
    if (-not $m.Success) { throw "Cannot read version from Cargo.toml" }
    $Version = $m.Groups[1].Value
}

$pkg = ([System.IO.File]::ReadAllText((Join-Path $root "apps\desktop\ui\package.json"), [System.Text.Encoding]::UTF8) | ConvertFrom-Json).version
$tauri = ([System.IO.File]::ReadAllText((Join-Path $root "apps\desktop\src-tauri\tauri.conf.json"), [System.Text.Encoding]::UTF8) | ConvertFrom-Json).version
$same = ($pkg -eq $Version) -and ($tauri -eq $Version)
Add-Check "version agrees" $same ("Cargo.toml={0}  package.json={1}  tauri.conf.json={2}" -f $Version, $pkg, $tauri)

# --- 2. artifact exists, carries the version, and is newer than the source --
$names = @(
    (Join-Path $dist ("PointHub_v{0}.exe" -f $Version)),
    (Join-Path $dist ("PointHub_v{0}_Setup.exe" -f $Version))
)
# Local delivery copies carry the Chinese product name; both are the same bytes.
Get-ChildItem $dist -Filter ("*PointHub_v{0}*.exe" -f $Version) -ErrorAction SilentlyContinue |
    ForEach-Object { $names += $_.FullName }
$artifacts = $names | Select-Object -Unique | Where-Object { Test-Path $_ } |
    ForEach-Object { Get-Item $_ }

Add-Check "artifact exists" ($artifacts.Count -gt 0) (($artifacts | ForEach-Object { $_.Name }) -join ", ")

foreach ($a in $artifacts) {
    $fv = $a.VersionInfo.FileVersion
    Add-Check ("FileVersion of " + $a.Name) ($fv -eq $Version) ("file={0}  expected={1}" -f $fv, $Version)
}

$src = @()
$src += Get-ChildItem (Join-Path $root "crates") -Recurse -File -Include *.rs, *.toml -ErrorAction SilentlyContinue
$src += Get-ChildItem (Join-Path $root "apps\desktop\src-tauri\src") -Recurse -File -ErrorAction SilentlyContinue
$src += Get-ChildItem (Join-Path $root "apps\desktop\ui\src") -Recurse -File -ErrorAction SilentlyContinue
$src += Get-ChildItem (Join-Path $root "apps\desktop\ui") -File -Filter "index.html" -ErrorAction SilentlyContinue
$src += Get-Item (Join-Path $root "Cargo.toml") -ErrorAction SilentlyContinue
$newest = $src | Sort-Object LastWriteTime -Descending | Select-Object -First 1

foreach ($a in $artifacts) {
    $fresh = $a.LastWriteTime -ge $newest.LastWriteTime
    Add-Check ("artifact newer than source: " + $a.Name) $fresh (
        "artifact={0:yyyy-MM-dd HH:mm:ss}  newest source={1} {2:yyyy-MM-dd HH:mm:ss}" -f `
            $a.LastWriteTime, $newest.Name, $newest.LastWriteTime)
}

# --- 3. optional: remote assets match the local bytes -----------------------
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
        # Only the ASCII-name copies are uploaded; the Chinese-name files are
        # local delivery copies with identical bytes.
        foreach ($a in ($artifacts | Where-Object { $_.Name -match '^[A-Za-z0-9._-]+$' })) {
            $remoteAsset = $remoteAssets | Where-Object { $_.name -eq $a.Name }
            if (-not $remoteAsset) {
                Add-Check ("remote has " + $a.Name) $false "asset missing on the release"
                continue
            }
            $localHash = (Get-FileHash $a.FullName -Algorithm SHA256).Hash.ToLower()
            $digest = ($remoteAsset.digest -replace "^sha256:", "").ToLower()
            $hit = ($digest -and ($localHash -eq $digest) -and ($remoteAsset.size -eq $a.Length))
            Add-Check ("remote bytes match: " + $a.Name) $hit ("local={0}  remote={1}  size={2}" -f $localHash.Substring(0, 12), $digest.Substring(0, [Math]::Min(12, $digest.Length)), $remoteAsset.size)
        }
    }
}

Write-Host ""
if ($failures.Count -eq 0) {
    Write-Host "ALL CHECKS PASSED (v$Version)" -ForegroundColor Green
    exit 0
}
Write-Host ("{0} CHECK(S) FAILED: {1}" -f $failures.Count, ($failures -join "; ")) -ForegroundColor Red
exit 1
