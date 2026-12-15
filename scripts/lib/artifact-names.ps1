# Single source of truth for artifact names and the build architecture marker.
#
# Every script that writes or checks a package (build-windows, verify-release,
# copy-android-release) must import this file instead of rebuilding names by
# hand; a drifted name is exactly the bug this file exists to prevent.
#
# Naming rules:
#   local delivery (dist\)     <cn>PointHub-v<version>-<arch>-setup.exe / -portable.zip / .apk
#   GitHub release (dist\release\)  PointHub-v<version>-<arch>-setup.exe / -portable.zip / .apk
#   one-off legacy alias        PointHub_v<version>_Setup.exe  (0.28.0 only)
#
# Keep this file pure ASCII: Windows PowerShell 5.1 parses .ps1 with the ANSI
# code page unless a BOM is present, and the Chinese product name is assembled
# from code points on purpose.

$script:PointHubCnName = -join ([char[]](0x79EF, 0x5206, 0x67A2, 0x7EBD))

function Read-PointHubVersion([string]$Root) {
    $cargo = Join-Path $Root 'Cargo.toml'
    $text = [System.IO.File]::ReadAllText($cargo)
    if ($text -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
        throw "Cannot read version from $cargo"
    }
    return $Matches[1]
}

# OSArchitecture string -> the marker used in file names.
function ConvertTo-ArtifactArch([string]$OsArch) {
    switch ($OsArch) {
        'X64' { return 'x64' }
        'Arm64' { return 'arm64' }
        default { throw "Unsupported architecture: $OsArch (only X64 / Arm64 are shipped)" }
    }
}

function Get-ArtifactArch {
    return ConvertTo-ArtifactArch ([string][System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture)
}

function Get-PointHubNames([string]$Version, [string]$Arch) {
    $cn = "$script:PointHubCnName" + "PointHub-v$Version-$Arch"
    $en = "PointHub-v$Version-$Arch"
    return [pscustomobject]@{
        Version         = $Version
        Arch            = $Arch
        LocalSetup      = "$cn-setup.exe"
        LocalPortable   = "$cn-portable.zip"
        LocalApk        = "$cn.apk"
        ReleaseSetup    = "$en-setup.exe"
        ReleasePortable = "$en-portable.zip"
        ReleaseApk      = "$en.apk"
        LegacySetup     = "PointHub_v$Version" + "_Setup.exe"
    }
}