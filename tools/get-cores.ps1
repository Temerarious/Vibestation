<#
.SYNOPSIS
    Downloads open-source libretro cores and standalone emulators (Cemu, Xenia
    Canary, xemu) and initializes the full VIbeStation5 folder architecture.

.DESCRIPTION
    Designed to be run manually or invoked automatically by a mod launcher
    (via get-cores.cmd or `powershell -ExecutionPolicy Bypass -File`).
    Downloads no games, ROMs, ISOs, or proprietary BIOS files.

.PARAMETER Only
    Optional list of emulator IDs to fetch (e.g. nes, snes, gc, wiiu, xbox360, xbox).
    Omit to fetch all 21 libretro cores plus Cemu, Xenia Canary, and xemu.

.PARAMETER InstallDir
    Target VIbeStation5 data folder (defaults to the folder containing this script).
#>
param(
    [string[]] $Only,
    [string] $InstallDir = $PSScriptRoot
)

$ErrorActionPreference = "Stop"
if ($Only) {
    $Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim().ToLower() } | Where-Object { $_ })
}

$allSystems = @(
    "nes", "snes", "n64", "gb", "gba", "sega", "psx", "pce",
    "a2600", "arcade", "nds", "saturn", "s32x", "a7800", "lynx",
    "jaguar", "c64", "gc", "wii", "ps2", "dc", "switch",
    "wiiu", "xbox360", "xbox", "pc"
)

$cores = [ordered]@{
    nes    = "mesen_libretro"
    snes   = "bsnes_libretro"
    n64    = "parallel_n64_libretro"
    gb     = "sameboy_libretro"
    gba    = "mgba_libretro"
    sega   = "genesis_plus_gx_libretro"
    psx    = "mednafen_psx_libretro"
    pce    = "mednafen_pce_fast_libretro"
    a2600  = "stella_libretro"
    arcade = "fbneo_libretro"
    nds    = "melonds_libretro"
    saturn = "mednafen_saturn_libretro"
    s32x   = "picodrive_libretro"
    a7800  = "prosystem_libretro"
    lynx   = "mednafen_lynx_libretro"
    jaguar = "virtualjaguar_libretro"
    c64    = "vice_x64_libretro"
    gc     = "dolphin_libretro"
    wii    = "dolphin_libretro"
    ps2    = "pcsx2_libretro"
    dc     = "flycast_libretro"
}

$externalEmus = [ordered]@{
    wiiu    = @{
        Name     = "Cemu"
        Subdir   = "cemu"
        ExeName  = "Cemu.exe"
        Repos    = @("cemu-project/Cemu")
        Patterns = @("*windows-x64*.zip", "*windows*.zip")
    }
    xbox360 = @{
        Name     = "Xenia Canary"
        Subdir   = "xenia"
        ExeName  = "xenia_canary.exe"
        Repos    = @("xenia-canary/xenia-canary-releases", "xenia-canary/xenia-canary")
        Patterns = @("*xenia_canary_windows*.zip", "*windows*.zip", "*xenia_canary_windows*.7z", "*windows*.7z")
    }
    xbox    = @{
        Name     = "xemu"
        Subdir   = "xemu"
        ExeName  = "xemu.exe"
        Repos    = @("xemu-project/xemu")
        Patterns = @("xemu-*-windows-x86_64.zip", "*win*x86_64*release*.zip", "*windows*x86_64*.zip")
    }
}

function Install-GitHubRelease {
    param(
        [string] $Id,
        [hashtable] $Spec,
        [string] $CoresDir,
        [string] $TmpDir
    )
    $targetDir = Join-Path $CoresDir $Spec.Subdir
    New-Item -ItemType Directory -Force $targetDir | Out-Null

    $headers = @{ "User-Agent" = "VIbeStation5-CoreInstaller" }
    $asset = $null
    foreach ($repo in $Spec.Repos) {
        try {
            $rel = Invoke-RestMethod -UseBasicParsing -Headers $headers "https://api.github.com/repos/$repo/releases/latest"
            foreach ($pat in $Spec.Patterns) {
                $match = $rel.assets | Where-Object {
                    $_.name -like $pat -and $_.name -notlike "*pdb*" -and $_.name -notlike "*-dbg-*"
                } | Select-Object -First 1
                if ($match) {
                    $asset = $match
                    break
                }
            }
            if ($asset) { break }
        } catch {
            # Try next repo fallback
        }
    }
    if (-not $asset) {
        throw "No matching Windows release archive found on GitHub for $($Spec.Name)"
    }

    Write-Host "[$Id] Downloading $($Spec.Name) ($($asset.name))..."
    $archive = Join-Path $TmpDir $asset.name
    Invoke-WebRequest -UseBasicParsing -Headers $headers $asset.browser_download_url -OutFile $archive

    $extractDir = Join-Path $TmpDir "extract-$Id"
    if (Test-Path $extractDir) { Remove-Item -Recurse -Force $extractDir }
    New-Item -ItemType Directory -Force $extractDir | Out-Null

    if ($archive -like "*.zip") {
        Expand-Archive -Force $archive -DestinationPath $extractDir
    } elseif ($archive -like "*.7z") {
        $tar = Get-Command tar.exe -ErrorAction SilentlyContinue
        if ($tar) {
            & $tar.Source -xf $archive -C $extractDir
            if ($LASTEXITCODE -ne 0) { throw "tar.exe failed to extract $($asset.name)" }
        } else {
            throw "7z archive $($asset.name) requires Windows 11 tar.exe or 7-Zip"
        }
    }

    # If the archive wrapped everything inside a single top-level folder (e.g. Cemu_2.6\),
    # flatten it so the executable sits directly at cores\<subdir>\<ExeName>.
    $topItems = @(Get-ChildItem $extractDir)
    $copyFrom = $extractDir
    if ($topItems.Count -eq 1 -and $topItems[0].PSIsContainer) {
        $copyFrom = $topItems[0].FullName
    }
    Copy-Item -Recurse -Force (Join-Path $copyFrom "*") $targetDir
    $exePath = Join-Path $targetDir $Spec.ExeName
    if (Test-Path $exePath) {
        Write-Host "[$Id] Installed $($Spec.Name) -> $exePath"
    } else {
        Write-Warning "[$Id] Extracted to $targetDir, but $($Spec.ExeName) was not found at top level."
    }
}

$base = "https://buildbot.libretro.com/nightly/windows/x86_64/latest"
$dest = Join-Path $InstallDir "cores"
$sysDest = Join-Path $InstallDir "system"
$romsDest = Join-Path $InstallDir "roms"
$savesDest = Join-Path $InstallDir "saves"
$optsDest = Join-Path $InstallDir "options"

New-Item -ItemType Directory -Force $dest, $sysDest, $romsDest, $savesDest, $optsDest | Out-Null
foreach ($sysId in $allSystems) {
    New-Item -ItemType Directory -Force (Join-Path $romsDest $sysId) | Out-Null
    New-Item -ItemType Directory -Force (Join-Path $savesDest $sysId) | Out-Null
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) "vibestation5-cores"
New-Item -ItemType Directory -Force $tmp | Out-Null

$downloaded = @{}
$failures = 0
$needDolphinSys = $false
$needPs2Dir = $false
$needDcDir = $false

foreach ($id in $cores.Keys) {
    if ($Only -and -not ($Only -contains $id)) { continue }
    $name = $cores[$id]
    if ($name -eq "dolphin_libretro") { $needDolphinSys = $true }
    if ($name -eq "pcsx2_libretro") { $needPs2Dir = $true }
    if ($name -eq "flycast_libretro") { $needDcDir = $true }
    if ($downloaded.ContainsKey($name)) { continue }
    $downloaded[$name] = $true
    $zip = Join-Path $tmp "$name.dll.zip"
    Write-Host "[$id] Downloading $name..."
    try {
        Invoke-WebRequest -UseBasicParsing "$base/$name.dll.zip" -OutFile $zip
        Expand-Archive -Force $zip -DestinationPath $dest
    } catch {
        $failures++
        Write-Warning "  Could not fetch $name ($($_.Exception.Message))"
    }
}

foreach ($id in $externalEmus.Keys) {
    if ($Only -and -not ($Only -contains $id)) { continue }
    try {
        Install-GitHubRelease -Id $id -Spec $externalEmus[$id] -CoresDir $dest -TmpDir $tmp
    } catch {
        $failures++
        Write-Warning "  Could not fetch $($externalEmus[$id].Name) ($($_.Exception.Message))"
    }
}

if ($needDolphinSys) {
    $dolphinSys = Join-Path $sysDest "dolphin-emu\Sys"
    if (-not (Test-Path $dolphinSys)) {
        $sysZip = Join-Path $tmp "Dolphin.zip"
        Write-Host "[dolphin] Fetching system\dolphin-emu\Sys assets..."
        try {
            Invoke-WebRequest -UseBasicParsing "https://buildbot.libretro.com/assets/system/Dolphin.zip" -OutFile $sysZip
            Expand-Archive -Force $sysZip -DestinationPath $sysDest
        } catch {
            $failures++
            Write-Warning "  Could not fetch Dolphin Sys bundle ($($_.Exception.Message))"
        }
    }
}

if ($needPs2Dir) {
    $ps2Bios = Join-Path $sysDest "pcsx2\bios"
    New-Item -ItemType Directory -Force -Path $ps2Bios | Out-Null
    Write-Host "[ps2] Place a compatible PS2 BIOS (.bin, e.g. OpenPS2BIOS) in: $ps2Bios"
}

if ($needDcDir) {
    $dcDir = Join-Path $sysDest "dc"
    New-Item -ItemType Directory -Force -Path $dcDir | Out-Null
    Write-Host "[dc] Flycast includes an HLE BIOS (optional dc_boot.bin/dc_flash.bin go in: $dcDir)"
}

$lichiiDir = Join-Path $dest "lichii"
New-Item -ItemType Directory -Force -Path $lichiiDir | Out-Null
Write-Host "[switch] Optional standalone emulator: place Lichii (eden-cli.exe + DLLs) in: $lichiiDir"
Write-Host "[xbox]   Note: xemu requires your own MCPX ROM, flash BIOS, and HDD image configured in xemu."

Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
Write-Host "VIbeStation5 core setup complete. Cores: $dest | ROM folders: $romsDest"
if ($failures -gt 0) {
    Write-Warning "$failures download(s) failed. Re-run get-cores.cmd to retry."
    exit 1
}
exit 0
