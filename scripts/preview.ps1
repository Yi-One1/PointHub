# Fast launcher for the unpackaged build.
#
# Rebuilds only what actually changed, then runs target\debug\pointhub.exe
# directly -- `cargo run` adds a couple of seconds of its own bookkeeping on
# every launch, and `npm run build` is pointless when the UI did not change.
#
# Keep this file pure ASCII: Windows PowerShell 5.1 reads .ps1 files with the
# system ANSI code page unless a BOM is present, so non-ASCII comments can
# corrupt parsing.

param(
    # Run the preview against a copy of the installed app's data instead of
    # dist\data. The copy is what keeps the real account data untouched while
    # the preview sees the same history the installed build sees -- a bug that
    # only appears on real, sparse data then shows up in the preview too.
    [switch]$CloneData,
    # Explicit source folder for -CloneData (defaults to the installed app).
    [string]$DataDir,
    # Throw away the reused preview clone and copy the installed data again.
    # Use when you want the preview to mirror the installed build's current data.
    [switch]$Refresh,
    # Build and prepare the data clone, then return without launching the exe.
    # The root one-click launcher uses this so it can supervise the app itself.
    [switch]$NoRun,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$AppArgs
)

$ErrorActionPreference = "Stop"

function Resolve-InstalledData {
    $hives = @(
        "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"
    )
    $hits = @()
    foreach ($hive in $hives) {
        if (-not (Test-Path $hive)) { continue }
        Get-ChildItem $hive -ErrorAction SilentlyContinue | ForEach-Object {
            $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
            if ($p.DisplayName -like "*PointHub*" -and $p.InstallLocation) {
                $hits += (Join-Path $p.InstallLocation.Trim('"') "data")
            }
        }
    }
    $hits | Where-Object { Test-Path $_ } | Select-Object -First 1
}

# scripts\ -> project root
$root = Split-Path -Parent $PSScriptRoot
$ui = Join-Path $root "apps\desktop\ui"
$crate = Join-Path $root "apps\desktop\src-tauri"
$exe = Join-Path $crate "target\debug\pointhub.exe"

# A running instance (preview or installed) wins the single-instance race and
# would show stale UI. Close it first so this launch always shows the new build.
$running = Get-Process pointhub -ErrorAction SilentlyContinue
if ($running) {
    Write-Host "[0/3] closing running PointHub..." -ForegroundColor DarkGray
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400
}

if (-not (Test-Path (Join-Path $ui "package.json"))) {
    Write-Host "[ERROR] preview.ps1 must live in <project>\scripts" -ForegroundColor Red
    exit 1
}

function Newest($items) {
    $items | Where-Object { $_ } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
}

# --- 1. frontend: rebuild only if a source file is newer than dist ----------
$distDir = Join-Path $ui "dist"
$uiInputs = @()
$uiInputs += Get-Item (Join-Path $ui "index.html") -ErrorAction SilentlyContinue
$uiInputs += Get-Item (Join-Path $ui "package.json") -ErrorAction SilentlyContinue
$uiInputs += Get-Item (Join-Path $ui "vite.config.ts") -ErrorAction SilentlyContinue
$uiInputs += Get-ChildItem (Join-Path $ui "src") -Recurse -File -ErrorAction SilentlyContinue
$uiNewest = Newest $uiInputs
$distNewest = Newest (Get-ChildItem $distDir -Recurse -File -ErrorAction SilentlyContinue)

$needUi = (-not $distNewest) -or ($uiNewest -and $uiNewest.LastWriteTime -gt $distNewest.LastWriteTime)
if ($needUi) {
    Write-Host "[1/3] frontend changed, building..." -ForegroundColor Cyan
    Push-Location $ui
    if (-not (Test-Path "node_modules")) {
        Write-Host "      installing npm packages (first run only)..." -ForegroundColor DarkGray
        npm install --no-audit --no-fund
    }
    npm run build
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "frontend build failed" }
    Pop-Location
    $distNewest = Newest (Get-ChildItem $distDir -Recurse -File)
} else {
    Write-Host "[1/3] frontend unchanged" -ForegroundColor DarkGray
}

# --- 2. rust: rebuild only if a source file is newer than the exe -----------
$rsInputs = @()
$rsInputs += Get-Item (Join-Path $root "Cargo.toml") -ErrorAction SilentlyContinue
$rsInputs += Get-Item (Join-Path $crate "Cargo.toml") -ErrorAction SilentlyContinue
$rsInputs += Get-ChildItem (Join-Path $root "crates") -Recurse -File -Include *.rs, *.toml -ErrorAction SilentlyContinue
$rsInputs += Get-ChildItem (Join-Path $crate "src") -Recurse -File -ErrorAction SilentlyContinue
# Icons are embedded into the exe at compile time; regenerate them and rebuild.
$rsInputs += Get-ChildItem (Join-Path $crate "icons") -Recurse -File -ErrorAction SilentlyContinue
# lan.html 等内嵌资源是 include_str! 编进二进制的，改动同样需要重编。
$rsInputs += Get-ChildItem (Join-Path $crate "assets") -Recurse -File -ErrorAction SilentlyContinue
# Frontend assets are embedded at compile time, so a UI change also needs a rebuild.
$rsInputs += $distNewest
$rsNewest = Newest $rsInputs
$exeFile = Get-Item $exe -ErrorAction SilentlyContinue

$needRs = (-not $exeFile) -or ($rsNewest -and $rsNewest.LastWriteTime -gt $exeFile.LastWriteTime)
if ($needRs) {
    Write-Host "[2/3] rust changed, compiling (about 25s)..." -ForegroundColor Cyan
    Push-Location $crate
    cargo build
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "rust build failed" }
    Pop-Location
} else {
    Write-Host "[2/3] binary up to date" -ForegroundColor DarkGray
}

Write-Host ""

# Preview keeps its data next to the build output (a software path, not
# %LOCALAPPDATA%), so the data directory shown in Settings matches a real
# installed copy. The location record also lives here, so a directory picked
# in the preview never overrides -- and is never overridden by -- the
# installed app's record. Callers can still override with --data-dir.
# Do not create the data folder here: after the user moves the data directory away,
# recreating it would make the old location look like it was not cleaned up.
if ($CloneData -or $DataDir) {
    # Clone root lives under dist\preview-clone inside the project, so neither
    # dist\data (preview history) nor the installed folder is written to, and
    # no C-drive temp is ever created.
    #
    # The clone is created once and then reused, so changes made in the preview
    # (ordering, settings, history) survive the next launch instead of being
    # wiped by a fresh copy. Pass -Refresh to drop it and re-clone the installed
    # data when you want to mirror the installed build again.
    $cloneRoot = Join-Path $root "dist\preview-clone"
    $cloneDataDir = Join-Path $cloneRoot "data"
    $pointerDir = Join-Path $cloneRoot "pointer"
    $complete = Test-Path (Join-Path $cloneDataDir "accounts.json")
    $reuse = (-not $Refresh) -and $complete

    if ($reuse) {
        Write-Host ""
        Write-Host "[3/3] reusing existing preview data at $cloneDataDir" -ForegroundColor Cyan
        Write-Host "      changes are kept; run with -Refresh to re-clone the installed data" -ForegroundColor DarkGray
    } else {
        $source = $DataDir
        if (-not $source) { $source = Resolve-InstalledData }
        if (-not $source) {
            throw "No installed copy found in the registry. Pass -DataDir <installed data folder>."
        }
        if (-not (Test-Path $source)) { throw "Data folder does not exist: $source" }
        $source = (Resolve-Path $source).Path

        Write-Host ""
        Write-Host "[3/3] cloning data from $source" -ForegroundColor Cyan
        if (Test-Path $cloneRoot) { Remove-Item $cloneRoot -Recurse -Force -ErrorAction SilentlyContinue }
        New-Item -ItemType Directory -Force -Path $cloneDataDir | Out-Null
        New-Item -ItemType Directory -Force -Path $pointerDir | Out-Null
        Copy-Item (Join-Path $source "*") $cloneDataDir -Recurse -Force -ErrorAction SilentlyContinue
        if (-not (Test-Path (Join-Path $cloneDataDir "accounts.json"))) {
            throw "Clone incomplete: accounts.json missing under $cloneDataDir"
        }
        Write-Host "      clone at $cloneDataDir (source left untouched)" -ForegroundColor DarkGray
    }
    $env:POINTHUB_POINTER_DIR = $pointerDir
    $env:POINTHUB_DEFAULT_DATA_DIR = $cloneDataDir
} else {
    $env:POINTHUB_POINTER_DIR = Join-Path $root "dist"
    $env:POINTHUB_DEFAULT_DATA_DIR = Join-Path $root "dist\data"
}

if ($NoRun) { return }
Write-Host "Starting PointHub (close this window to quit)..." -ForegroundColor Green
& $exe @AppArgs
