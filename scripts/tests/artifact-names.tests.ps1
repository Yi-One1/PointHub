# Unit tests for scripts\lib\artifact-names.ps1.
#
# Plain asserts, no Pester: the repo has no test runner for scripts and the
# naming rules are small enough to check directly. Run with:
#   pwsh -NoProfile -File scripts/tests/artifact-names.tests.ps1
#
# Keep this file pure ASCII: the Chinese product name is compared through code
# points so PS 5.1's ANSI .ps1 parsing cannot corrupt the expectations.

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "..\lib\artifact-names.ps1")

$script:failed = 0
function Assert-Equal($Expected, $Actual, [string]$Label) {
    if ($Expected -ne $Actual) {
        Write-Host ("FAIL {0}`n  expected: {1}`n  actual:   {2}" -f $Label, $Expected, $Actual) -ForegroundColor Red
        $script:failed++
    } else {
        Write-Host ("ok   " + $Label) -ForegroundColor DarkGray
    }
}

function Assert-Throws([scriptblock]$Block, [string]$Label) {
    try {
        & $Block | Out-Null
        Write-Host ("FAIL {0}: expected an error" -f $Label) -ForegroundColor Red
        $script:failed++
    } catch {
        Write-Host ("ok   " + $Label) -ForegroundColor DarkGray
    }
}

$cn = -join ([char[]](0x79EF, 0x5206, 0x67A2, 0x7EBD))

# --- architecture marker ----------------------------------------------------
Assert-Equal "x64" (ConvertTo-ArtifactArch "X64") "X64 -> x64"
Assert-Equal "arm64" (ConvertTo-ArtifactArch "Arm64") "Arm64 -> arm64"
Assert-Throws { ConvertTo-ArtifactArch "X86" } "X86 is rejected"

# --- Windows names ----------------------------------------------------------
$n = Get-PointHubNames -Version "1.2.3" -Arch "x64"
Assert-Equal "${cn}PointHub-v1.2.3-x64-setup.exe" $n.LocalSetup "local setup"
Assert-Equal "${cn}PointHub-v1.2.3-x64-portable.zip" $n.LocalPortable "local portable"
Assert-Equal "PointHub-v1.2.3-x64-setup.exe" $n.ReleaseSetup "release setup"
Assert-Equal "PointHub-v1.2.3-x64-portable.zip" $n.ReleasePortable "release portable"
Assert-Equal "PointHub_v1.2.3_Setup.exe" $n.LegacySetup "legacy alias"

# --- Android names ----------------------------------------------------------
$a = Get-PointHubNames -Version "1.2.3" -Arch "arm64"
Assert-Equal "${cn}PointHub-v1.2.3-arm64.apk" $a.LocalApk "local apk"
Assert-Equal "PointHub-v1.2.3-arm64.apk" $a.ReleaseApk "release apk"
Assert-Equal $true ($a.ReleaseApk -match '^[A-Za-z0-9._-]+$') "release apk is pure ASCII"

# --- version comes from Cargo.toml ------------------------------------------
$root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$cargo = [System.IO.File]::ReadAllText((Join-Path $root "Cargo.toml"))
$m = [regex]::Match($cargo, '(?m)^version\s*=\s*"([^"]+)"')
Assert-Equal $m.Groups[1].Value (Read-PointHubVersion $root) "Read-PointHubVersion matches Cargo.toml"

Write-Host ""
if ($script:failed -eq 0) {
    Write-Host "ALL NAMING TESTS PASSED" -ForegroundColor Green
    exit 0
}
Write-Host ("{0} NAMING TEST(S) FAILED" -f $script:failed) -ForegroundColor Red
exit 1