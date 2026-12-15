# Copy the release APK into dist\ with the shared naming rules
# (scripts\lib\artifact-names.ps1):
#   dist\<cn>PointHub-v<version>-arm64.apk
# Artifacts in dist\ are shipped history: never overwrite an existing one.
# Upload this file as-is; GitHub drops the Chinese prefix from the uploaded
# asset name, which is harmless because the updater matches the -arm64.apk
# suffix.
#
# Keep this file pure ASCII (PowerShell 5.1 reads .ps1 with the ANSI code page).

$ErrorActionPreference = "Stop"
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. (Join-Path $root 'scripts\lib\artifact-names.ps1')

$apkRoot = Join-Path $root 'apps\desktop\src-tauri\gen\android\app\build\outputs\apk'
# Only the single-ABI arm64 release is shipped. A universal APK (~27 MB, four
# ABIs) does not match the "-arm64" in the name, so it is not copied under a
# label it would not honor.
$src = Join-Path $apkRoot 'arm64\release\app-arm64-release.apk'
if (-not (Test-Path $src)) {
    Write-Host '  arm64 release APK not found, skip copy'
    Write-Host '  build it first: scripts\build-android.bat release --target aarch64'
    exit 0
}

$version = Read-PointHubVersion $root
$names = Get-PointHubNames -Version $version -Arch 'arm64'
$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null

$dst = Join-Path $dist $names.LocalApk
if (Test-Path $dst) {
    Write-Host "  $($names.LocalApk) already exists in dist\, skipped (artifacts are immutable)"
    exit 0
}

Copy-Item -LiteralPath $src -Destination $dst
$sizeMb = [math]::Round((Get-Item -LiteralPath $dst).Length / 1MB, 1)
Write-Host "  copied -> dist\$($names.LocalApk)  ($sizeMb MB)"
