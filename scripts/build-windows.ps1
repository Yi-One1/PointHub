<#
.SYNOPSIS
    Build the Windows artifacts for PointHub.

.DESCRIPTION
    Produces the portable zip; add -Installer for the NSIS setup.

    Names come from scripts\lib\artifact-names.ps1:
      dist\<cn>PointHub-v<version>-<arch>-portable.zip
      dist\<cn>PointHub-v<version>-<arch>-setup.exe

    Upload these files as-is. GitHub drops non-ASCII characters from the
    uploaded asset name (the Chinese prefix becomes PointHub-...), which is
    expected: the updater matches the -<arch>-<type> suffix, so no ASCII copy
    is produced.

    Artifacts in dist\ are treated as shipped history: this script NEVER
    overwrites or deletes them. To ship again, bump the version first
    (Cargo.toml -> [workspace.package] version), then re-run.

    NOTE: keep this file ASCII-only. Tools that read .ps1 without honoring a
    BOM fall back to the ANSI code page and can mangle non-ASCII quotes.
    Users run it with PowerShell 7 (`pwsh`), never Windows PowerShell 5.1.

.EXAMPLE
    pwsh -NoProfile -File scripts/build-windows.ps1

.EXAMPLE
    pwsh -NoProfile -File scripts/build-windows.ps1 -Installer
#>
param(
    [switch]$Installer,
    [switch]$InstallerOnly,
    [switch]$SkipTests,
    # Same-version re-cut. Off by default: dist\ is released history and must not
    # be silently replaced. With -Replace the existing files are moved to
    # dist\_superseded\ (never deleted), then the fresh build takes their place.
    [switch]$Replace
)

$ErrorActionPreference = "Stop"

$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $root
. (Join-Path $root "scripts\lib\artifact-names.ps1")

$version = Read-PointHubVersion $root
$arch = Get-ArtifactArch
$names = Get-PointHubNames -Version $version -Arch $arch
Write-Host "Version: $version ($arch)" -ForegroundColor Cyan

# --- keep the other version fields in sync ----------------------------------
& (Join-Path $root "scripts\sync-version.ps1")

# --- 1. tests ---------------------------------------------------------------
if (-not $SkipTests) {
    Write-Host "[1/4] Running tests..." -ForegroundColor Cyan
    cargo test --workspace --quiet
    if ($LASTEXITCODE -ne 0) { throw "Tests failed, build aborted" }
} else {
    Write-Host "[1/4] Tests skipped (-SkipTests)" -ForegroundColor Yellow
}

# --- 2. frontend ------------------------------------------------------------
Write-Host "[2/4] Building frontend..." -ForegroundColor Cyan
Push-Location (Join-Path $root "apps/desktop/ui")
if (-not (Test-Path "node_modules")) { npm install --no-audit --no-fund }
npm run build
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "Frontend build failed" }
Pop-Location

# --- 3. rust release build --------------------------------------------------
Write-Host "[3/4] Compiling release..." -ForegroundColor Cyan
cargo build --release --manifest-path (Join-Path $root "apps/desktop/src-tauri/Cargo.toml")
if ($LASTEXITCODE -ne 0) { throw "Rust build failed" }

$distDir = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

# -Replace keeps the old artifact instead of destroying it: dist\_superseded\.
function Move-Aside([string]$Path) {
    $dir = Join-Path $distDir "_superseded"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $dest = Join-Path $dir ("{0}.{1}.bak" -f (Split-Path $Path -Leaf), $stamp)
    Move-Item -LiteralPath $Path -Destination $dest
    Write-Host "  moved aside: $dest" -ForegroundColor DarkYellow
}

# dist holds shipped history: never overwrite, never delete.
function Assert-DistSlot([string]$Path) {
    if (-not (Test-Path $Path)) { return }
    if (-not $Replace) {
        throw @"
Refusing to overwrite an existing artifact:
  $Path

Files under dist\ are treated as released history and must not be replaced.
Bump the version first (Cargo.toml -> [workspace.package] version), then rebuild:
  before 1.0.0: new feature = +MINOR, bug fix = +PATCH, breaking change = +MINOR

Re-cutting the same version on purpose? Pass -Replace (old file moves to
dist\_superseded\, it is not deleted).
"@
    }
    Move-Aside $Path
}

# --- 4. artifacts -----------------------------------------------------------
$srcExe = Join-Path $root "apps/desktop/src-tauri/target/release/pointhub.exe"
if (-not (Test-Path $srcExe)) { throw "Build output not found: $srcExe" }

if ($InstallerOnly) {
    Write-Host "[4/4] Portable zip skipped (-InstallerOnly)" -ForegroundColor Yellow
} else {
    Write-Host "[4/4] Packing portable zip..." -ForegroundColor Cyan
    $zipPath = Join-Path $distDir $names.LocalPortable
    Assert-DistSlot $zipPath

    # Stage in a temp dir so the zip has files at its root, no wrapper folder.
    $stage = Join-Path ([System.IO.Path]::GetTempPath()) "pointhub-portable-$version-$arch"
    if (Test-Path $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
    New-Item -ItemType Directory -Path $stage | Out-Null
    Copy-Item $srcExe (Join-Path $stage "pointhub.exe")
    # The template is UTF-8; write the filled copy without a BOM so Notepad
    # and older tools keep the first line intact.
    $readme = Get-Content (Join-Path $root "packaging\README-portable.txt") -Raw -Encoding UTF8
    $readme = $readme.Replace("{version}", $version).Replace("{arch}", $arch)
    [System.IO.File]::WriteAllText(
        (Join-Path $stage "README.txt"),
        $readme,
        (New-Object System.Text.UTF8Encoding($false)))
    Copy-Item (Join-Path $root "LICENSE") (Join-Path $stage "LICENSE")

    Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zipPath -CompressionLevel Optimal
    Remove-Item -LiteralPath $stage -Recurse -Force
    $sizeMb = [math]::Round((Get-Item $zipPath).Length / 1MB, 1)
    Write-Host "  portable: $zipPath ($sizeMb MB)" -ForegroundColor Green
}

if ($Installer -or $InstallerOnly) {
    Write-Host "[4/4] Building installer..." -ForegroundColor Cyan
    Push-Location (Join-Path $root "apps/desktop/src-tauri")
    npx --yes @tauri-apps/cli build --bundles nsis
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "Installer build failed" }
    Pop-Location

    $setup = Get-ChildItem (Join-Path $root "apps/desktop/src-tauri/target/release/bundle/nsis") -Filter "*.exe" |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $setup) { throw "NSIS installer not found" }
    $destSetup = Join-Path $distDir $names.LocalSetup
    Assert-DistSlot $destSetup
    Copy-Item $setup.FullName $destSetup
    Write-Host "  installer: $destSetup" -ForegroundColor Green
} else {
    Write-Host "[4/4] Installer skipped (add -Installer when needed)" -ForegroundColor Yellow
}

# --- 5. summary -------------------------------------------------------------
Write-Host ""
Write-Host "Done. Output directory: $distDir" -ForegroundColor Cyan
Get-ChildItem $distDir -File | Format-Table Name, @{N = "MB"; E = { [math]::Round($_.Length / 1MB, 1) } }
