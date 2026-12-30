<p align="center">
  <img src="logo.png" alt="VIbeStation logo" width="320">
</p>

# VIbeStation

**Play emulators on the television screen inside a newer title.**

VIbeStation5 is a mod that adds a shelf of emulators to the games console in
the base title's living room. Pick a system, pick one of your own games, and it
plays on the in-game television, or full screen, with your controller.

It is a [VISE](https://github.com/letilav0/VISE) plugin and script for VIbe,
and runs on Windows 11.

> VIbeStation5 contains **no games, no BIOS files and no emulators**. You fetch
> the emulators with the included script, and use dumps of games and consoles
> you own.

portwatch-verify-kdrg3ha4yrgk

## Supported systems

| Plays | Emulator | Games go in | BIOS, in `system\` |
|---|---|---|---|
| NES / Famicom / Famicom Disk System | Mesen | `roms\nes` | `disksys.rom` for Disk System games |
| Super Nintendo / Super Famicom | bsnes | `roms\snes` | optional `SGB1.sfc`, `SGB2.sfc`, `BS-X.bin` |
| Nintendo 64 | ParaLLEl N64 | `roms\n64` | none |
| Game Boy / Game Boy Color | SameBoy | `roms\gb` | optional `dmg_boot.bin`, `cgb_boot.bin` |
| Game Boy Advance | mGBA | `roms\gba` | optional `gba_bios.bin` |
| Genesis / Mega Drive / Sega CD / Master System / Game Gear | Genesis Plus GX | `roms\sega` | `bios_CD_U.bin` (or `_E`, `_J`) for Sega CD |
| PlayStation | Beetle PSX (Mednafen PSX) | `roms\psx` | **`scph5501.bin`** |
| PC Engine / TurboGrafx-16 / CD | Beetle PCE FAST (Mednafen PCE Fast) | `roms\pce` | `syscard3.pce` for CD games |
| Atari 2600 | Stella | `roms\a2600` | none |
| Arcade / Neo Geo | FinalBurn Neo | `roms\arcade` | `fbneo\neogeo.zip` for Neo Geo |
| Nintendo DS | melonDS | `roms\nds` | optional `bios7.bin`, `bios9.bin`, `firmware.bin` |
| Sega Saturn | Beetle Saturn (Mednafen Saturn) | `roms\saturn` | **`mpr-17933.bin`**; `sega_101.bin` for Japanese games |
| Sega 32X / Mega Drive / Sega CD | PicoDrive | `roms\s32x` | none |
| Atari 7800 | ProSystem | `roms\a7800` | optional `7800 BIOS (U).rom` |
| Atari Lynx | Beetle Lynx (Handy / Mednafen) | `roms\lynx` | **`lynxboot.img`** |
| Atari Jaguar | Virtual Jaguar | `roms\jaguar` | none |
| Commodore 64 | VICE (Versatile Commodore Emulator) | `roms\c64` | none |
| Nintendo GameCube | Dolphin | `roms\gc` | none |
| Nintendo Wii | Dolphin | `roms\wii` | none |
| PlayStation 2 | LRPS2 (PCSX2) | `roms\ps2` | **a PS2 BIOS** in `pcsx2\bios\` |
| Sega Dreamcast | Flycast | `roms\dc` | optional `dc\dc_boot.bin` |
| Nintendo Switch / Switch 2 | Lichii (Eden) | `roms\switch` | set up in Lichii itself |
| Nintendo Wii U | Cemu | `roms\wiiu` | none |
| Xbox 360 | Xenia Canary | `roms\xbox360` | none |
| Original Xbox | xemu | `roms\xbox` | **MCPX boot ROM, flash BIOS and hard disk image (`.qcow2`)** in `xbox\` |
| Windows PC / Steam / Ports | your PC | `roms\pc` | none |

**Bold** files are required; that system does not start without them.

## Installation

You need VIbe with VISE, and the base title already running in it.

### 1. Get the mod

If the [Releases](https://github.com/Temerarious/Vibestation/releases) page
has a `VIbeStation5-<version>.zip`, download that and go to step 2.

Otherwise build it. Install [Git](https://git-scm.com),
[Rust](https://rustup.rs) and the Visual Studio Build Tools with **Desktop
development with C++**, then in PowerShell:

```powershell
git clone https://github.com/Temerarious/Vibestation
cd Vibestation
cargo build --release -p vibestation5 -p vs5-host -p vs5-xinput
```

### 2. Copy the files

Close VIbe first. The **VIbe folder** below is the one that holds `vise.ini`
and the `plugins` and `scripts` folders. In VIbe 2.0 that is
`bases\vibe-2.0`, inside the folder with `VIbe-launcher.exe`.

- **From the zip:** extract it into the VIbe folder.
- **From your own build:** copy these, making `VIbeStation5` if it is missing:

| From the repository | To the VIbe folder |
|---|---|
| `target\release\vibestation5.dll` | `plugins\vibestation5.asi` (renamed) |
| `target\release\vs5-host.exe` | `VIbeStation5\vs5-host.exe` |
| `target\release\vs5_xinput.dll` | `VIbeStation5\vs5-xinput.dll` (renamed) |
| `scripts\vibestation5.luau` | `scripts\vibestation5.luau` |
| `scripts\vibestation5\` | `scripts\vibestation5\` |
| `tools\get-cores.cmd` and `get-cores.ps1` | `VIbeStation5\` |

When updating, replace all of them together: the plugin and `vs5-host.exe`
must come from the same version.

### 3. Check the overlay

VIbeStation5 draws through VISE's overlay, which newer versions turn on by
themselves. If `vise.ini` has an `enable_overlay` line, or the menu never
appears, set this under `[vise]`:

```ini
enable_overlay = true
```

## Setup

1. **Get the emulators.** Run `VIbeStation5\get-cores.cmd`. It downloads the
   libretro cores, Cemu, Xenia Canary and xemu, and makes the folders for
   games, saves and BIOS files. To fetch only some, name them by their folder:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\get-cores.ps1 -Only snes,psx,xbox360
   ```

   Lichii is not downloaded. Put `eden-cli.exe` and its DLLs in
   `VIbeStation5\cores\lichii\`, and set up its keys and firmware there first.
2. **Add your games** to `VIbeStation5\roms\<system>\`, as in the table above.
   A folder per game is fine. For games on several discs, add an `.m3u` file
   that lists them.
   From VIbe 3.0.2 on, **Tools > VIbeStation** in the launcher adds games for you, and
   gives each one a name, a description and a picture for the television. These are kept
   in `VIbeStation5\library\`; the game files are not changed.
3. **Add the BIOS files** your systems need to `VIbeStation5\system\`, dumped
   from your own console.
4. **Start VIbe,** load in, and use the console in the living room. The
   emulators come after the console's own games. **Delete** opens the same
   library from anywhere.

### PC games

Installed Steam games are listed by themselves. For others, put a shortcut
(`.lnk`), an `.exe`, or a `.pc` text file in `roms\pc`:

```ini
exe=C:\Games\Example\example.exe
args=-windowed
input=native
```

Games that read a controller get it directly. For the rest, the controller
works as keyboard and mouse. If the mod guesses wrong, set `input=native` or
`input=mk`.

## Playing

| To do this | Controller | Keyboard |
|---|---|---|
| Open the emulator menu | **L3+R3** (press both sticks in) | **Esc** (not in PC games) |
| Face buttons | by position | Z, X, A, S |
| D-pad | D-pad | Arrow keys |
| Shoulders | LB, RB | Q, W |
| Start / Select | Start / Back | Enter / right Shift |
| Change the controls, in the game list | Y | Tab |

Start+Select and F10 open VIbe's own menu, not the emulator's.

The emulator menu can resume, save and load states, change the display, change
the aspect ratio, and leave the game. Emulators that run as their own program
(Lichii, Cemu, Xenia Canary, xemu) and PC games have no save states here; use
the game's own saves.

**Display modes**

- **TV (Crisp):** sharp picture laid over the television. The default.
- **TV (In-World):** the picture is part of the television in the scene.
- **Fullscreen:** the picture fills your screen.

## Where things are kept

| What | Where, in `VIbeStation5\` |
|---|---|
| Saves | `saves\<system>\` |
| Controls | `options\<system>.controls.json` |
| Core options | `options\<core>.txt`, one `key=value` a line |

## If something does not work

- **"Core Not Installed":** run `get-cores.cmd` again.
- **A system does not start:** check its BIOS files in the table above.
- **An emulator stops as soon as it starts, after an update:** replace the
  plugin and `vs5-host.exe` together.
- **The controller does nothing in Lichii, Cemu, Xenia Canary or xemu:** check
  that `vs5-xinput.dll` is beside `vs5-host.exe`.

## Credits and licence

Every emulator is its authors' work, under its own licence: see
[CREDITS.md](CREDITS.md). VIbeStation5 is under the GNU GPL v3 or later
([LICENSE](LICENSE)); [NOTICE.md](NOTICE.md) lists the work it builds on.
