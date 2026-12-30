//! The emulators VIbeStation5 offers, one console tile each, and the player's
//! library of their own games for each.
//!
//! Every emulator is a libretro core the player keeps in `cores\`; the
//! figures here (file name, extensions, BIOS files) are the cores' own, as
//! the libretro core-info files give them. VIbeStation5 ships no games and
//! no BIOS: the player puts the ones they own in `roms\<system>\` and
//! `system\`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A BIOS or firmware file a core looks for in `system\`.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Bios {
    pub file: &'static str,
    /// The core runs without it (some games may not).
    pub optional: bool,
}

/// One emulator: one tile on the console.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Emulator {
    /// Folder names and the script's key: `roms\<id>\`.
    pub id: &'static str,
    /// The tile's title.
    pub title: &'static str,
    /// What it plays, under the title.
    pub plays: &'static str,
    /// The emulator, as its authors name it.
    pub emulator: &'static str,
    pub authors: &'static str,
    pub homepage: &'static str,
    pub license: &'static str,
    /// The tile's description.
    pub description: &'static str,
    /// The core in `cores\`.
    pub core: &'static str,
    /// Extensions of the games it opens, lower case, without the dot.
    pub extensions: &'static [&'static str],
    pub bios: &'static [Bios],
    /// The core asks for the card's graphics (OpenGL or Vulkan); it runs only
    /// once VIbeStation5 can give it that, or on its software renderer.
    pub hardware_render: bool,
    /// Built-in default core options (`(key, value)`) applied before any user
    /// overrides in `options\<core>.txt`.
    pub default_options: &'static [(&'static str, &'static str)],
}

const fn opt(file: &'static str) -> Bios {
    Bios { file, optional: true }
}

const fn req(file: &'static str) -> Bios {
    Bios { file, optional: false }
}

/// The first wave: cores that draw on the processor.
pub const EMULATORS: &[Emulator] = &[
    Emulator {
        id: "nes",
        title: "Mesen",
        plays: "NES / Famicom / Famicom Disk System",
        emulator: "Mesen",
        authors: "M. Bibaud (Sour)",
        homepage: "https://www.mesen.ca",
        license: "GPL-3.0",
        description: "A highly accurate NES and Famicom emulator.",
        core: "mesen_libretro.dll",
        extensions: &["nes", "fds", "unf", "unif"],
        bios: &[opt("disksys.rom")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "snes",
        title: "bsnes",
        plays: "Super Nintendo / Super Famicom",
        emulator: "bsnes",
        authors: "Near",
        homepage: "https://github.com/bsnes-emu/bsnes",
        license: "GPL-3.0",
        description: "Cycle-accurate Super Nintendo emulation, by the late Near.",
        core: "bsnes_libretro.dll",
        extensions: &["sfc", "smc", "swc", "fig", "bs"],
        bios: &[opt("SGB1.sfc"), opt("SGB2.sfc"), opt("BS-X.bin")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "n64",
        title: "ParaLLEl N64",
        plays: "Nintendo 64",
        emulator: "ParaLLEl N64",
        authors: "Mupen64Plus Team, Themaister, Angrylion, libretro",
        homepage: "https://github.com/libretro/parallel-n64",
        license: "GPL-2.0",
        description: "Nintendo 64 emulation with Angrylion software graphics.",
        core: "parallel_n64_libretro.dll",
        extensions: &["z64", "n64", "v64", "ndd", "u1"],
        bios: &[],
        hardware_render: false,
        default_options: &[
            ("parallel-n64-gfxplugin", "angrylion"),
            ("parallel-n64-rspplugin", "cxd4"),
        ],
    },
    Emulator {
        id: "gb",
        title: "SameBoy",
        plays: "Game Boy / Game Boy Color",
        emulator: "SameBoy",
        authors: "Lior Halphon (LIJI32)",
        homepage: "https://sameboy.github.io",
        license: "MIT",
        description: "An accuracy-focused Game Boy and Game Boy Color emulator.",
        core: "sameboy_libretro.dll",
        extensions: &["gb", "gbc"],
        bios: &[opt("dmg_boot.bin"), opt("cgb_boot.bin")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "gba",
        title: "mGBA",
        plays: "Game Boy Advance",
        emulator: "mGBA",
        authors: "Vicki Pfau (endrift)",
        homepage: "https://mgba.io",
        license: "MPL-2.0",
        description: "A fast and accurate Game Boy Advance emulator.",
        core: "mgba_libretro.dll",
        extensions: &["gba"],
        bios: &[opt("gba_bios.bin")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "sega",
        title: "Genesis Plus GX",
        plays: "Genesis / Mega Drive / Sega CD / Master System / Game Gear",
        emulator: "Genesis Plus GX",
        authors: "Charles MacDonald, Eke-Eke",
        homepage: "https://github.com/ekeeke/Genesis-Plus-GX",
        license: "Non-commercial",
        description: "Sega's 8- and 16-bit consoles and the Sega CD in one accurate emulator.",
        core: "genesis_plus_gx_libretro.dll",
        extensions: &["md", "gen", "smd", "bin", "mdx", "68k", "sms", "gg", "sg", "cue", "iso", "chd", "m3u"],
        bios: &[opt("bios_CD_U.bin"), opt("bios_CD_E.bin"), opt("bios_CD_J.bin")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "psx",
        title: "Beetle PSX",
        plays: "PlayStation",
        emulator: "Beetle PSX (Mednafen PSX)",
        authors: "Mednafen Team",
        homepage: "https://mednafen.github.io",
        license: "GPL-2.0",
        description: "Mednafen's accurate PlayStation emulation, software renderer.",
        core: "mednafen_psx_libretro.dll",
        extensions: &["cue", "chd", "pbp", "m3u", "ccd", "toc", "exe"],
        bios: &[req("scph5501.bin"), opt("scph5500.bin"), opt("scph5502.bin")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "pce",
        title: "Beetle PCE FAST",
        plays: "PC Engine / TurboGrafx-16 / CD",
        emulator: "Beetle PCE FAST (Mednafen PCE Fast)",
        authors: "Mednafen Team",
        homepage: "https://mednafen.github.io",
        license: "GPL-2.0",
        description: "NEC's PC Engine and TurboGrafx, cards and CDs.",
        core: "mednafen_pce_fast_libretro.dll",
        extensions: &["pce", "cue", "ccd", "chd", "toc", "m3u"],
        bios: &[opt("syscard3.pce")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "a2600",
        title: "Stella",
        plays: "Atari 2600",
        emulator: "Stella",
        authors: "Stephen Anthony, Bradford Mott, Eckhard Stolberg, Brian Watson",
        homepage: "https://stella-emu.github.io",
        license: "GPL-2.0",
        description: "The Atari 2600 emulator since 1995.",
        core: "stella_libretro.dll",
        extensions: &["a26", "bin"],
        bios: &[],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "arcade",
        title: "FinalBurn Neo",
        plays: "Arcade / Neo Geo",
        emulator: "FinalBurn Neo",
        authors: "Team FBNeo",
        homepage: "https://neo-source.com",
        license: "Non-commercial",
        description: "Thousands of arcade boards, Neo Geo included. Games are .zip romsets.",
        core: "fbneo_libretro.dll",
        extensions: &["zip", "7z"],
        bios: &[opt("fbneo/neogeo.zip")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "nds",
        title: "melonDS",
        plays: "Nintendo DS",
        emulator: "melonDS",
        authors: "Arisotura and the melonDS team",
        homepage: "https://melonds.kuribo64.net",
        license: "GPL-3.0",
        description: "Nintendo DS emulation; both screens shown side by side.",
        core: "melonds_libretro.dll",
        extensions: &["nds"],
        bios: &[opt("bios7.bin"), opt("bios9.bin"), opt("firmware.bin")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "saturn",
        title: "Beetle Saturn",
        plays: "Sega Saturn",
        emulator: "Beetle Saturn (Mednafen Saturn)",
        authors: "Mednafen Team",
        homepage: "https://mednafen.github.io",
        license: "GPL-2.0",
        description: "Mednafen's high-accuracy Sega Saturn emulation.",
        core: "mednafen_saturn_libretro.dll",
        extensions: &["cue", "chd", "ccd", "m3u", "toc"],
        bios: &[req("mpr-17933.bin"), opt("sega_101.bin")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "s32x",
        title: "PicoDrive",
        plays: "Sega 32X / Mega Drive / Sega CD",
        emulator: "PicoDrive",
        authors: "notaz, irixxxx",
        homepage: "https://github.com/irixxxx/picodrive",
        license: "MAME",
        description: "Fast, accurate Sega 32X, Genesis, and Sega CD emulation.",
        core: "picodrive_libretro.dll",
        extensions: &["32x", "bin", "md", "gen", "smd", "cue", "iso", "chd", "m3u"],
        bios: &[],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "a7800",
        title: "ProSystem",
        plays: "Atari 7800",
        emulator: "ProSystem",
        authors: "Greg Stanton, libretro",
        homepage: "https://github.com/libretro/prosystem-libretro",
        license: "GPL-2.0",
        description: "Classic Atari 7800 ProSystem home console emulation.",
        core: "prosystem_libretro.dll",
        extensions: &["a78", "bin"],
        bios: &[opt("7800 BIOS (U).rom")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "lynx",
        title: "Beetle Lynx",
        plays: "Atari Lynx",
        emulator: "Beetle Lynx (Handy / Mednafen)",
        authors: "K. Wilkins, Mednafen Team",
        homepage: "https://mednafen.github.io",
        license: "GPL-2.0",
        description: "Atari's 16-bit color handheld console, emulated by Mednafen.",
        core: "mednafen_lynx_libretro.dll",
        extensions: &["lnx", "o"],
        bios: &[req("lynxboot.img")],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "jaguar",
        title: "Virtual Jaguar",
        plays: "Atari Jaguar",
        emulator: "Virtual Jaguar",
        authors: "Shamus, David Raingeard, libretro",
        homepage: "https://icculus.org/virtualjaguar",
        license: "GPL-3.0",
        description: "Atari's 64-bit Jaguar console, software-rendered.",
        core: "virtualjaguar_libretro.dll",
        extensions: &["j64", "jag", "rom", "abs", "cof", "bin", "prg"],
        bios: &[],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "c64",
        title: "VICE x64",
        plays: "Commodore 64",
        emulator: "VICE (Versatile Commodore Emulator)",
        authors: "The VICE Team",
        homepage: "https://vice-emu.sourceforge.io",
        license: "GPL-2.0",
        description: "The classic 1982 Commodore 64 home computer, disks and tapes.",
        core: "vice_x64_libretro.dll",
        extensions: &["d64", "d71", "d81", "g64", "t64", "tap", "prg", "crt", "p00", "m3u", "zip"],
        bios: &[],
        hardware_render: false,
        default_options: &[],
    },
    Emulator {
        id: "gc",
        title: "Dolphin GC",
        plays: "Nintendo GameCube",
        emulator: "Dolphin",
        authors: "Dolphin Emulator Project",
        homepage: "https://dolphin-emu.org",
        license: "GPL-2.0",
        description: "Nintendo GameCube emulation powered by Dolphin (OpenGL hardware render).",
        core: "dolphin_libretro.dll",
        extensions: &["rvz", "gcz", "iso", "gcm", "ciso", "wia", "dol", "elf", "m3u"],
        bios: &[],
        hardware_render: true,
        default_options: &[
            ("dolphin_renderer", "Hardware"),
            ("dolphin_cpu_core", "1"),
            ("dolphin_main_cpu_thread", "enabled"),
            ("dolphin_fastmem", "enabled"),
            ("dolphin_fastmem_arena", "enabled"),
            ("dolphin_efb_scale", "1"),
            ("dolphin_shader_compilation_mode", "2"),
            ("dolphin_fast_disc_speed", "enabled"),
            ("dolphin_call_back_audio_method", "1"),
            ("dolphin_dsp_hle", "enabled"),
            ("dolphin_efb_to_texture", "enabled"),
            ("dolphin_xfb_to_texture_enable", "enabled"),
            ("dolphin_defer_efb_copies", "disabled"),
            ("dolphin_immediate_xfb", "enabled"),
            ("dolphin_skip_dupe_frames", "enabled"),
            ("dolphin_early_xfb_output", "enabled"),
            ("dolphin_efb_scaled_copy", "enabled"),
            ("dolphin_efb_emulate_format_changes", "enabled"),
        ],
    },
    Emulator {
        id: "wii",
        title: "Dolphin Wii",
        plays: "Nintendo Wii",
        emulator: "Dolphin",
        authors: "Dolphin Emulator Project",
        homepage: "https://dolphin-emu.org",
        license: "GPL-2.0",
        description: "Nintendo Wii emulation powered by Dolphin (Wiimote + Nunchuk on controller).",
        core: "dolphin_libretro.dll",
        extensions: &["rvz", "wbfs", "gcz", "iso", "ciso", "wia", "wad", "dol", "elf", "m3u"],
        bios: &[],
        hardware_render: true,
        default_options: &[
            ("dolphin_renderer", "Hardware"),
            ("dolphin_cpu_core", "1"),
            ("dolphin_main_cpu_thread", "enabled"),
            ("dolphin_fastmem", "enabled"),
            ("dolphin_fastmem_arena", "enabled"),
            ("dolphin_efb_scale", "1"),
            ("dolphin_shader_compilation_mode", "2"),
            ("dolphin_fast_disc_speed", "enabled"),
            ("dolphin_call_back_audio_method", "1"),
            ("dolphin_dsp_hle", "enabled"),
            ("dolphin_efb_to_texture", "enabled"),
            ("dolphin_xfb_to_texture_enable", "enabled"),
            ("dolphin_defer_efb_copies", "disabled"),
            ("dolphin_immediate_xfb", "enabled"),
            ("dolphin_skip_dupe_frames", "enabled"),
            ("dolphin_early_xfb_output", "enabled"),
            ("dolphin_efb_scaled_copy", "enabled"),
            ("dolphin_efb_emulate_format_changes", "enabled"),
            ("dolphin_ir_mode", "1"),
        ],
    },
    Emulator {
        id: "ps2",
        title: "LRPS2",
        plays: "PlayStation 2",
        emulator: "LRPS2 (PCSX2)",
        authors: "PCSX2 Team, libretro",
        homepage: "https://github.com/libretro/LRPS2",
        license: "GPL-3.0",
        description: "PlayStation 2 emulation via PCSX2/LRPS2 (OpenGL hardware render; place BIOS in system\\pcsx2\\bios).",
        core: "pcsx2_libretro.dll",
        extensions: &["iso", "chd", "cso", "bin", "gz", "mdf", "nrg", "dump", "elf", "m3u"],
        bios: &[],
        hardware_render: true,
        default_options: &[
            ("pcsx2_renderer", "OpenGL"),
            ("pcsx2_upscale_multiplier", "1x (Native)"),
            ("pcsx2_fastboot", "enabled"),
            ("pcsx2_fastcdvd", "enabled"),
            ("pcsx2_fastmem", "enabled"),
            ("pcsx2_mtvu", "enabled"),
            ("pcsx2_instant_vu1", "enabled"),
            ("pcsx2_enable_hw_hacks", "disabled"),
            ("pcsx2_deinterlace_mode", "Automatic"),
            ("pcsx2_pcrtc_antiblur", "enabled"),
            ("pcsx2_blending_accuracy", "Medium"),
            ("pcsx2_hw_download_mode", "Accurate"),
            ("pcsx2_anisotropic_filtering", "4x"),
        ],
    },
    Emulator {
        id: "dc",
        title: "Flycast",
        plays: "Sega Dreamcast",
        emulator: "Flycast",
        authors: "flyinghead, libretro",
        homepage: "https://github.com/flyinghead/flycast",
        license: "GPL-2.0",
        description: "Sega Dreamcast emulation powered by Flycast (OpenGL hardware render; built-in HLE BIOS or optional system\\dc\\dc_boot.bin).",
        core: "flycast_libretro.dll",
        extensions: &["chd", "gdi", "cdi", "cue", "m3u", "elf", "zip", "7z"],
        bios: &[opt("dc/dc_boot.bin")],
        hardware_render: true,
        default_options: &[
            ("reicast_internal_resolution", "640x480"),
            ("reicast_cable_type", "VGA"),
            ("reicast_alpha_sorting", "per-triangle (normal)"),
            ("reicast_anisotropic_filtering", "4"),
            ("reicast_threaded_rendering", "enabled"),
            ("reicast_vblank_pacing", "enabled"),
            ("reicast_upnp", "disabled"),
            ("reicast_dcnet", "disabled"),
            ("reicast_boot_to_bios", "disabled"),
            ("reicast_widescreen_hack", "disabled"),
        ],
    },
    Emulator {
        id: "switch",
        title: "Lichii",
        plays: "Nintendo Switch / Switch 2",
        emulator: "Lichii (Eden)",
        authors: "Lichii / Eden Team",
        homepage: "https://github.com/eden-emulator/Releases",
        license: "GPL-3.0",
        description: "Nintendo Switch / Switch 2 emulation via Lichii out-of-process bridge (cores\\lichii\\eden-cli.exe).",
        core: "lichii/eden-cli.exe",
        extensions: &["nsp", "nsz", "xci", "xcz", "nup", "nca", "nro", "nso", "kip"],
        bios: &[],
        hardware_render: true,
        default_options: &[],
    },
    Emulator {
        id: "wiiu",
        title: "Cemu",
        plays: "Nintendo Wii U",
        emulator: "Cemu",
        authors: "Exzap, Petergov, Cemu Contributors",
        homepage: "https://cemu.info",
        license: "MPL-2.0",
        description: "Nintendo Wii U emulation via Cemu out-of-process bridge (cores\\cemu\\Cemu.exe).",
        core: "cemu/Cemu.exe",
        extensions: &["wua", "wud", "wux", "rpx", "elf"],
        bios: &[],
        hardware_render: true,
        default_options: &[],
    },
    Emulator {
        id: "xbox360",
        title: "Xenia Canary",
        plays: "Xbox 360",
        emulator: "Xenia Canary",
        authors: "Ben Vanik, Xenia Contributors",
        homepage: "https://xenia.jp",
        license: "BSD-3-Clause",
        description: "Xbox 360 emulation via Xenia Canary out-of-process bridge (cores\\xenia\\xenia_canary.exe).",
        core: "xenia/xenia_canary.exe",
        extensions: &["iso", "xex", "zar", "stfs"],
        bios: &[],
        hardware_render: true,
        default_options: &[],
    },
    Emulator {
        id: "xbox",
        title: "xemu",
        plays: "Original Xbox",
        emulator: "xemu",
        authors: "Matt Borgerson, xemu Contributors",
        homepage: "https://xemu.app",
        license: "GPL-2.0",
        description: "Original Xbox emulation via xemu out-of-process bridge (cores\\xemu\\xemu.exe; requires xiso .iso).",
        core: "xemu/xemu.exe",
        extensions: &["iso", "xiso"],
        bios: &[],
        hardware_render: true,
        default_options: &[],
    },
    Emulator {
        id: "pc",
        title: "PC Games",
        plays: "Windows PC / Steam / Ports",
        emulator: "Native PC Bridge",
        authors: "VIbeStation5",
        homepage: "https://github.com/Temerarious/Vibestation",
        license: "GPL-3.0",
        description: "Launch DRM-free PC games, native ports (roms\\pc\\*.lnk/.pc/.exe), and installed Steam titles right on the TV.",
        core: "pc",
        extensions: &["lnk", "pc", "exe", "cmd", "bat"],
        bios: &[],
        hardware_render: true,
        default_options: &[],
    },
];

pub fn find(id: &str) -> Option<&'static Emulator> {
    EMULATORS.iter().find(|e| e.id == id)
}

/// VIbeStation5's folders, all under one root (next to VISE's `plugins\`).
#[derive(Debug, Clone)]
pub struct Folders {
    pub root: PathBuf,
}

impl Folders {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn cores(&self) -> PathBuf {
        self.root.join("cores")
    }
    pub fn roms(&self, e: &Emulator) -> PathBuf {
        self.root.join("roms").join(e.id)
    }
    /// BIOS and firmware: the cores' "system directory".
    pub fn system(&self) -> PathBuf {
        self.root.join("system")
    }
    pub fn saves(&self, e: &Emulator) -> PathBuf {
        self.root.join("saves").join(e.id)
    }
    /// What the player says about their games, with the pictures.
    pub fn library(&self) -> PathBuf {
        self.root.join("library")
    }
    pub fn core(&self, e: &Emulator) -> PathBuf {
        self.cores().join(e.core)
    }
    /// Makes every folder a player puts things in, so they are there to find.
    pub fn make_all(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.cores())?;
        std::fs::create_dir_all(self.system())?;
        for e in EMULATORS {
            std::fs::create_dir_all(self.roms(e))?;
            std::fs::create_dir_all(self.saves(e))?;
        }
        Ok(())
    }
}

/// A game in the player's library.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Game {
    /// The player's name for it, or the file name without its extension.
    pub title: String,
    pub path: PathBuf,
    /// What the player wrote about it.
    pub description: String,
    /// The player's picture for it.
    pub picture: Option<PathBuf>,
}

impl Game {
    fn new(title: String, path: PathBuf) -> Self {
        Self { title, path, description: String::new(), picture: None }
    }
}

/// What the player says about a game: `library\games.json`, which the VIbe
/// launcher's page writes. A game's key is its path in `roms\` with `/`, or
/// its whole path when it is somewhere else (a Steam game).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Details {
    pub title: String,
    pub description: String,
    /// A file name in `library\`.
    pub picture: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DetailsFile {
    games: HashMap<String, Details>,
}

pub fn key(folders: &Folders, game: &Path) -> String {
    let inside = game.strip_prefix(folders.root.join("roms")).unwrap_or(game);
    inside.to_string_lossy().replace('\\', "/")
}

fn details(folders: &Folders) -> HashMap<String, Details> {
    let text = std::fs::read(folders.library().join("games.json")).unwrap_or_default();
    serde_json::from_slice::<DetailsFile>(&text).unwrap_or_default().games
}

fn add_details(folders: &Folders, games: &mut [Game]) {
    let known = details(folders);
    for game in games {
        let Some(d) = known.get(&key(folders, &game.path)) else { continue };
        if !d.title.trim().is_empty() {
            game.title = d.title.trim().to_owned();
        }
        game.description = d.description.trim().to_owned();
        // (A name only: nothing outside the folder.)
        let name = Path::new(&d.picture);
        if name.file_name().is_some_and(|n| n == name.as_os_str()) {
            game.picture = Some(folders.library().join(name)).filter(|p| p.is_file());
        }
    }
}

/// Everything the launcher's page shows.
#[derive(Debug, Serialize)]
pub struct Library {
    /// The form of this answer.
    pub schema: u32,
    pub systems: Vec<System>,
}

#[derive(Debug, Serialize)]
pub struct System {
    #[serde(flatten)]
    pub emulator: Emulator,
    pub core_present: bool,
    pub missing_bios: Vec<&'static str>,
    pub games_folder: PathBuf,
    pub games: Vec<Listed>,
}

#[derive(Debug, Serialize)]
pub struct Listed {
    pub key: String,
    pub file: String,
    #[serde(flatten)]
    pub game: Game,
}

pub fn library(folders: &Folders) -> Library {
    let systems = EMULATORS.iter().map(|e| {
        let s = status(folders, e);
        let listed = |game: Game| Listed {
            key: key(folders, &game.path),
            file: game.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            game,
        };
        System {
            emulator: *e,
            core_present: s.core_present,
            missing_bios: s.missing_bios,
            games_folder: folders.roms(e),
            games: s.games.into_iter().map(listed).collect(),
        }
    });
    Library { schema: 1, systems: systems.collect() }
}

/// Where an emulator stands: whether it can run, and what it is missing.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub id: &'static str,
    pub core_present: bool,
    pub missing_bios: Vec<&'static str>,
    pub games: Vec<Game>,
}

/// Games two folder levels deep at most (a folder per multi-disc game). A
/// `.bin` or `.img` that a `.cue` of the same folder names is a track, not a
/// game; with an `.m3u` beside them, the discs it lists are not shown
/// alone.
pub fn scan(folders: &Folders, e: &Emulator) -> Vec<Game> {
    let mut files = Vec::new();
    collect(&folders.roms(e), 0, &mut files);
    let mut hidden: Vec<PathBuf> = Vec::new();
    for f in &files {
        match ext(f).as_deref() {
            Some("cue") => hidden.extend(referenced(f, "FILE")),
            Some("m3u") => hidden.extend(referenced(f, "")),
            _ => {}
        }
    }
    let mut games: Vec<Game> = files
        .into_iter()
        .filter(|f| ext(f).is_some_and(|x| e.extensions.contains(&x.as_str())))
        .filter(|f| !hidden.iter().any(|h| same_file(h, f)))
        .map(|path| Game::new(path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), path))
        .collect();
    if e.id == "pc" {
        let existing: std::collections::HashSet<String> =
            games.iter().map(|g| g.title.to_lowercase()).collect();
        for sg in scan_steam_library() {
            if !existing.contains(&sg.title.to_lowercase()) {
                games.push(sg);
            }
        }
    }
    add_details(folders, &mut games);
    games.sort_by_key(|g| g.title.to_lowercase());
    games
}

pub fn status(folders: &Folders, e: &'static Emulator) -> Status {
    Status {
        id: e.id,
        core_present: e.id == "pc" || folders.core(e).is_file(),
        missing_bios: e.bios.iter().filter(|b| !b.optional && !folders.system().join(b.file).is_file()).map(|b| b.file).collect(),
        games: scan(folders, e),
    }
}

/// Discovers installed Steam games from `libraryfolders.vdf` + `appmanifest_*.acf`
/// and encodes each as `steam::<appid>::<primary_exe>` so `vs5-host.exe` can
/// launch the executable directly with the official `SteamAppId` environment var.
fn scan_steam_library() -> Vec<Game> {
    let mut libs: Vec<PathBuf> = Vec::new();
    let vdf_candidates = [
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\libraryfolders.vdf"),
        PathBuf::from(r"C:\Program Files\Steam\steamapps\libraryfolders.vdf"),
    ];
    for vdf in &vdf_candidates {
        if let Ok(text) = std::fs::read_to_string(vdf) {
            if let Some(sa) = vdf.parent() {
                libs.push(sa.to_path_buf());
            }
            for line in text.lines() {
                if let Some(val) = vdf_value(line, "path") {
                    let sa = PathBuf::from(val.replace("\\\\", "\\")).join("steamapps");
                    if sa.is_dir() && !libs.iter().any(|p| p == &sa) {
                        libs.push(sa);
                    }
                }
            }
        }
    }
    for drive in ["C", "D", "E", "F"] {
        let sa = PathBuf::from(format!(r"{drive}:\SteamLibrary\steamapps"));
        if sa.is_dir() && !libs.iter().any(|p| p == &sa) {
            libs.push(sa);
        }
    }

    let mut out = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for sa in libs {
        let Ok(rd) = std::fs::read_dir(&sa) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            let Some(fname) = p.file_name().and_then(|s| s.to_str()) else { continue };
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let mut appid = None;
            let mut name = None;
            let mut installdir = None;
            for line in text.lines() {
                if appid.is_none() {
                    appid = vdf_value(line, "appid");
                }
                if name.is_none() {
                    name = vdf_value(line, "name");
                }
                if installdir.is_none() {
                    installdir = vdf_value(line, "installdir");
                }
            }
            let (Some(appid), Some(name), Some(installdir)) = (appid, name, installdir) else {
                continue;
            };
            if !seen_ids.insert(appid.clone()) || is_non_game_steam_app(&name) {
                continue;
            }
            let game_dir = sa.join("common").join(&installdir);
            if let Some(exe) = find_primary_game_exe(&game_dir, &name) {
                out.push(Game::new(name, PathBuf::from(format!("steam::{appid}::{}", exe.display()))));
            }
        }
    }
    out
}

fn vdf_value(line: &str, key: &str) -> Option<String> {
    let mut parts = line.split('"');
    let _pre = parts.next()?;
    let k = parts.next()?;
    if !k.eq_ignore_ascii_case(key) {
        return None;
    }
    let _mid = parts.next()?;
    let v = parts.next()?;
    Some(v.to_string())
}

fn is_non_game_steam_app(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("steamworks")
        || low.contains("redistributable")
        || low.starts_with("proton")
        || low.contains("steam linux runtime")
        || low.contains("steamvr")
        || low.contains("wallpaper engine")
        || low.contains("lossless scaling")
        || low.contains("dedicated server")
}

fn find_primary_game_exe(dir: &Path, game_name: &str) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let mut exes: Vec<(PathBuf, u64)> = Vec::new();
    collect_exes(dir, 0, &mut exes);
    if exes.is_empty() {
        return None;
    }
    let name_low: String = game_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    // Score executables: prefer matching name, top-level, largest binary; skip utilities.
    exes.sort_by_key(|(p, sz)| {
        let stem: String = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let name_bonus: u64 = if !name_low.is_empty() && (stem.contains(&name_low) || name_low.contains(&stem)) {
            1 << 40
        } else {
            0
        };
        let depth_bonus: u64 = if p.parent() == Some(dir) { 1 << 38 } else { 0 };
        std::cmp::Reverse(name_bonus + depth_bonus + *sz)
    });
    exes.into_iter().next().map(|(p, _)| p)
}

fn collect_exes(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if depth < 2 {
                let dname = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
                if !matches!(dname.as_str(), "_commonredist" | "redist" | "directx" | "vcredist" | "support" | "crashreport") {
                    collect_exes(&p, depth + 1, out);
                }
            }
        } else if ext(&p).as_deref() == Some("exe") {
            let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            let skip = fname.contains("unins")
                || fname.contains("crash")
                || fname.contains("redist")
                || fname.contains("setup")
                || fname.contains("prereq")
                || fname.contains("easyanticheat")
                || fname.contains("beservice")
                || fname.contains("battleye")
                || fname.contains("updater")
                || fname.contains("cefprocess")
                || fname.contains("webhelper");
            if !skip {
                let sz = p.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((p, sz));
            }
        }
    }
}

fn collect(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let dname = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            // Keep title updates and DLC folders out of the playable game list.
            if matches!(dname.as_str(), "updates" | "update" | "dlc" | "patches") {
                continue;
            }
            if depth < 1 {
                collect(&p, depth + 1, out);
            }
        } else {
            out.push(p);
        }
    }
}

fn ext(p: &Path) -> Option<String> {
    p.extension().map(|x| x.to_string_lossy().to_lowercase())
}

fn same_file(a: &Path, b: &Path) -> bool {
    a.file_name().map(|n| n.to_string_lossy().to_lowercase()) == b.file_name().map(|n| n.to_string_lossy().to_lowercase())
        && a.parent() == b.parent()
}

/// Files a `.cue` (`FILE "x.bin" BINARY` lines, `keyword` "FILE") or an
/// `.m3u` (one path a line, `keyword` "") names, next to it.
fn referenced(list: &Path, keyword: &str) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(list) else { return Vec::new() };
    let dir = list.parent().unwrap_or(Path::new(""));
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            if keyword.is_empty() {
                return Some(line.to_string());
            }
            let rest = line.strip_prefix(keyword)?.trim();
            let name = if let Some(r) = rest.strip_prefix('"') { r.split('"').next()? } else { rest.split_whitespace().next()? };
            Some(name.to_string())
        })
        .map(|name| dir.join(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vs5-catalog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ids_are_unique_and_every_emulator_credits_its_authors() {
        for (i, a) in EMULATORS.iter().enumerate() {
            assert!(!a.authors.is_empty() && !a.license.is_empty() && a.homepage.starts_with("https://"));
            assert!(a.core.ends_with("_libretro.dll") || a.core.ends_with(".exe") || a.core == "pc");
            for b in &EMULATORS[i + 1..] {
                assert_ne!(a.id, b.id);
            }
        }
    }

    #[test]
    fn scan_hides_cue_tracks_and_m3u_discs_and_sorts() {
        let root = tmp("scan");
        let f = Folders::new(&root);
        f.make_all().unwrap();
        let psx = find("psx").unwrap();
        let dir = f.roms(psx);
        std::fs::write(dir.join("Zeta.cue"), "FILE \"Zeta.bin\" BINARY\n  TRACK 01 MODE2/2352\n").unwrap();
        std::fs::write(dir.join("Zeta.bin"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("Alpha")).unwrap();
        std::fs::write(dir.join("Alpha/Alpha (Disc 1).cue"), "FILE \"Alpha (Disc 1).bin\" BINARY\n").unwrap();
        std::fs::write(dir.join("Alpha/Alpha (Disc 2).cue"), "FILE \"Alpha (Disc 2).bin\" BINARY\n").unwrap();
        std::fs::write(dir.join("Alpha/Alpha.m3u"), "Alpha (Disc 1).cue\nAlpha (Disc 2).cue\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        // The player's own words for a game.
        std::fs::create_dir_all(f.library()).unwrap();
        let k = key(&f, &scan(&f, psx)[0].path);
        assert!(k.starts_with("psx/") && !k.contains('\\'));
        std::fs::write(f.library().join("a.jpg"), "x").unwrap();
        let file = |picture: &str| serde_json::json!({ "games": { k.as_str(): { "title": " My name ", "description": "Mine", "picture": picture } } }).to_string();
        std::fs::write(f.library().join("games.json"), file("a.jpg")).unwrap();
        let mine = scan(&f, psx).into_iter().find(|g| g.title == "My name").unwrap();
        assert!(mine.description == "Mine" && mine.picture == Some(f.library().join("a.jpg")));
        for bad in ["../a.jpg", "C:\\a.jpg", "none.jpg", ""] {
            std::fs::write(f.library().join("games.json"), file(bad)).unwrap();
            assert!(scan(&f, psx).iter().all(|g| g.picture.is_none()), "{bad}");
        }
        let all = library(&f);
        assert!(all.schema == 1 && all.systems.len() == EMULATORS.len());
        assert!(all.systems.iter().find(|s| s.emulator.id == "psx").unwrap().games.iter().any(|g| g.key == k && g.game.title == "My name"));
        std::fs::write(f.library().join("games.json"), "not json").unwrap();
        let games: Vec<String> = scan(&f, psx).into_iter().map(|g| g.title).collect();
        assert_eq!(games, ["Alpha", "Zeta"]);
        let s = status(&f, psx);
        assert!(!s.core_present);
        assert_eq!(s.missing_bios, ["scph5501.bin"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
