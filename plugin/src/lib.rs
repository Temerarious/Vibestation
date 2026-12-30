//! VIbeStation5's VISE plugin (`vibestation5.asi`): runs the emulator the
//! player picks on the console, full screen, with their controller.
//!
//! The script (`scripts/vibestation5.luau`) shows the library and keeps the
//! game from the controls while a game runs; it talks to this plugin on
//! VISE's event bus:
//!
//! - `vibestation5:cmd` `{"op":"catalog"}` → `vibestation5:catalog`, every
//!   emulator with its credits, whether its core and BIOS are there, and the
//!   player's games for it.
//! - `vibestation5:cmd` `{"op":"launch","id":..,"path":..}` / `{"op":"stop"}`
//!   → `vibestation5:state` `{"state":"loading"|"running"|"failed"|"stopped",..}`.
//!
//! The emulator menu (and leaving a game): press both sticks in (L3+R3), or
//! Escape outside PC games. Start+Select and F10 belong to the layer.

mod audio;
mod card_art;
mod console_hook;
mod controls;
mod ffi;
mod game_ui;
pub mod pad;
pub mod screen;
mod probe;
mod trace;

use std::{
    ffi::c_void,
    panic::{catch_unwind, AssertUnwindSafe},
    path::PathBuf,
    sync::{atomic::Ordering, Arc, Mutex},
};

use ffi::{HostApi, PluginInfo, StrView};
use serde::Deserialize;
use serde_json::json;
use vs5_catalog::{Folders, EMULATORS};
use vs5_pad::PadShare;
use vs5_retro::{Paths, Session, Shared, Status};

const NAME: &str = "VIbeStation5";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const AUTHOR: &str = "VIbe";

pub const EV_CMD: &str = "vibestation5:cmd";
pub const EV_CATALOG: &str = "vibestation5:catalog";
pub const EV_STATE: &str = "vibestation5:state";
pub const EV_NOTICE: &str = "vibestation5:notice";
pub const EV_CONSOLE: &str = "vibestation5:console";
pub const EV_EMU_MENU: &str = "vibestation5:emu_menu";
pub const EV_STATE_SLOTS: &str = "vibestation5:state_slots";
pub const EV_GAMES: &str = "vibestation5:games";
pub const EV_CONTROLS: &str = "vibestation5:controls";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Command {
    Catalog,
    Launch {
        id: String,
        path: String,
        #[serde(default)]
        tv_mode: bool,
    },
    /// Launch a game by 0-based index in `vs5_catalog::status(&folders, emu).games`.
    LaunchIndex {
        id: String,
        index: usize,
        #[serde(default)]
        tv_mode: bool,
    },
    /// Fetch game titles for one emulator (keeps `catalog` payload well under
    /// VISE's Luau event size limit regardless of library size).
    Games { id: String },
    Stop,
    /// Development: VISE's native tracer, cleared and started.
    TraceStart,
    /// Development: VISE's native tracer, saved to `VIbeStation5\traces\`.
    TraceSave,
    /// Pause or resume controller forwarding while the in-emulator menu is open.
    SetPaused { paused: bool },
    /// Show an emulator card (0-based `emu_index`) directly on the living-room
    /// TV screen, or restore a stock game card (`emu_index = None`).
    ConsoleShow {
        #[serde(default)]
        emu_index: Option<usize>,
        #[serde(default)]
        stock_index: Option<usize>,
    },
    /// Render the ROM selection list directly inside the living-room TV screen.
    TvMenu {
        emu_index: usize,
        #[serde(default)]
        selected: usize,
        #[serde(default)]
        scroll: usize,
    },
    /// Update the highlighted option and savestate slot in the in-TV pause menu.
    TvPauseSel {
        selected: usize,
        #[serde(default)]
        slot: Option<u8>,
    },
    /// Save the current emulator state to slot `1..=5` (per-emulator, per-game).
    SaveState { slot: u8 },
    /// Load a previously saved emulator state from slot `1..=5`.
    LoadState { slot: u8 },
    /// Switch live between `TV (Crisp)`, `TV (In-World)`, and `Fullscreen`.
    SetDisplayMode {
        #[serde(default)]
        tv_mode: bool,
        #[serde(default)]
        mode: Option<String>,
    },
    /// Switch live between Original aspect ratio and Fill Screen (no black bars).
    SetAspect { fill_screen: bool },
    /// Open the per-emulator Control Settings editor inside the TV screen.
    ControlsOpen { emu_index: usize },
    /// Navigate Up (-1) or Down (+1) in the in-TV Control Settings editor.
    ControlsNav { delta: i32 },
    /// Adjust Left (-1) or Right (+1) on a settings row in the Control Settings editor.
    ControlsAdjust { delta: i32 },
    /// Confirm / start rebinding / Save & Exit / Reset / Cancel on the selected row.
    ControlsSelect,
    /// Close the Control Settings editor without saving.
    ControlsCancel,
}

struct ControlsEditor {
    emu_index: usize,
    profile: controls::ControlProfile,
    selected: usize,
    scroll: usize,
    listening: bool,
    status: Option<(bool, String)>,
    dirty: bool,
    prev_pad_mask: u32,
    prev_keys: [bool; 256],
}

impl ControlsEditor {
    fn total_rows(&self) -> usize {
        let emu_id = EMULATORS.get(self.emu_index).map(|e| e.id).unwrap_or("nes");
        2 + controls::console_buttons(emu_id).len() + 3
    }

    fn sync_scroll(&mut self) {
        let rows = card_art::TV_CONTROLS_ROWS;
        if self.selected >= self.scroll + rows {
            self.scroll = self.selected + 1 - rows;
        } else if self.selected < self.scroll {
            self.scroll = self.selected;
        }
    }
}

#[derive(Clone, Copy)]
enum TvShowRequest {
    Emulator(usize),
    Stock(usize),
    RomList { emu_index: usize, selected: usize, scroll: usize },
}

type PrebuiltCards = Arc<Mutex<Option<(card_art::ArtBank, Vec<Vec<u8>>)>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum DisplayMode {
    /// Post-TAA DX12 overlay fitted cleanly inside the living-room TV bezel
    /// (zero temporal smearing, full 60 FPS, native HD, lowest latency).
    TvCrisp = 0,
    /// Classic in-world `TxdStore` 3D TV mesh texture (6-slot ring buffer).
    TvWorld = 1,
    /// Full viewport HD overlay.
    Fullscreen = 2,
}

impl DisplayMode {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::TvCrisp,
            1 => Self::TvWorld,
            _ => Self::Fullscreen,
        }
    }

    fn from_str_or_bool(mode: Option<&str>, tv_mode: bool) -> Self {
        match mode {
            Some("tv_crisp") => Self::TvCrisp,
            Some("tv_world") => Self::TvWorld,
            Some("fullscreen") => Self::Fullscreen,
            _ => {
                if tv_mode {
                    Self::TvCrisp
                } else {
                    Self::Fullscreen
                }
            }
        }
    }

    fn is_tv(self) -> bool {
        matches!(self, Self::TvCrisp | Self::TvWorld)
    }

    fn label(self) -> &'static str {
        match self {
            Self::TvCrisp => "TV (Crisp)",
            Self::TvWorld => "TV (In-World)",
            Self::Fullscreen => "Fullscreen",
        }
    }
}

const TV_LIVE_SLOTS: [&str; 6] = [
    "vs5_tv_live_0",
    "vs5_tv_live_1",
    "vs5_tv_live_2",
    "vs5_tv_live_3",
    "vs5_tv_live_4",
    "vs5_tv_live_5",
];

/// The motors as last set, by pad: the controller's slot and both speeds.
#[derive(Default)]
struct Rumble([Option<(u32, (u16, u16))>; 2]);

impl Rumble {
    fn set(&mut self, pad: usize, slot: Option<u32>, speed: (u16, u16)) {
        let Some(slot) = slot else {
            self.0[pad] = None;
            return;
        };
        if self.0[pad].unwrap_or((slot, (0, 0))) != (slot, speed) {
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::UI::Input::XboxController::{XInputSetState, XINPUT_VIBRATION};
                XInputSetState(slot, &XINPUT_VIBRATION { wLeftMotorSpeed: speed.0, wRightMotorSpeed: speed.1 });
            }
        }
        self.0[pad] = Some((slot, speed));
    }

    fn stop(&mut self) {
        for pad in 0..2 {
            if let Some((slot, _)) = self.0[pad] {
                self.set(pad, Some(slot), (0, 0));
            }
        }
    }
}

impl Drop for Rumble {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Dedicated 250 Hz (4 ms) background input poller for every emulator.
/// Decouples controller/stick/keyboard polling from the base title's ~23-28 Hz script
/// tick rate, cutting ~35 ms of input latency across every emulator.
struct InputPoller {
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl InputPoller {
    /// `share` is where an external emulator reads its pads; `keys` lets the
    /// keyboard act as pad 0 (not for a PC game, which has the keyboard itself).
    fn start(shared: Arc<Shared>, profile: controls::ControlProfile, share: Option<PadShare>, keys: bool) -> Option<Self> {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("vibestation5-input".into())
            .spawn(move || {
                let mut source = pad::Pads::default();
                let mut chords: [pad::ChordFilter; 2] = Default::default();
                let mut rumble = Rumble::default();
                while !flag.load(Ordering::Relaxed) {
                    if EMU_PAUSED.load(Ordering::Acquire) {
                        for i in 0..2 {
                            shared.buttons[i].store(0, Ordering::Relaxed);
                            for axis in &shared.sticks[i] {
                                axis.store(0, Ordering::Relaxed);
                            }
                        }
                        if let Some(share) = &share {
                            share.set(0, Some(Default::default()));
                            rumble.stop();
                        }
                        std::thread::sleep(std::time::Duration::from_millis(12));
                        continue;
                    }
                    let raw = source.read();
                    for i in 0..2 {
                        let held = raw[i].map(|mut r| {
                            r.buttons = chords[i].apply(r.buttons);
                            r
                        });
                        let mut pad = held.map(|r| pad::map_pad(&r, &profile)).unwrap_or_default();
                        if i == 0 && keys {
                            pad.buttons |= profile.eval_keys(pad::key_down);
                        }
                        if let Some(share) = &share {
                            let r = held.unwrap_or_default();
                            let travel = |bit| profile.trigger_travel(bit, r.lt, r.rt);
                            // Pad 0 stays plugged in, for the keyboard and so
                            // that a sleeping controller is not a lost one.
                            let state = (i == 0 || held.is_some())
                                .then(|| vs5_retro::external::xinput_from_retro(pad.buttons, pad.sticks, travel(12), travel(13)));
                            share.set(i, state);
                            rumble.set(i, held.map(|r| r.slot), share.rumble(i));
                        }
                        shared.buttons[i].store(pad.buttons, Ordering::Relaxed);
                        for (k, v) in pad.sticks.iter().enumerate() {
                            shared.sticks[i][k].store(*v, Ordering::Relaxed);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(4));
                }
            })
            .ok()?;
        Some(Self { stop, thread: Some(thread) })
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for InputPoller {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Plugin {
    host: usize,
    folders: Folders,
    shared: Arc<Shared>,
    session: Option<Session>,
    pending_stop: Option<std::thread::JoinHandle<()>>,
    input_poller: Option<InputPoller>,
    audio: Option<audio::Output>,
    tv_audio: Arc<std::sync::atomic::AtomicBool>,
    playing: Option<&'static vs5_catalog::Emulator>,
    active_profile: controls::ControlProfile,
    controls_editor: Option<ControlsEditor>,
    title: String,
    last_status: Status,
    emu_paused: bool,
    menu_combo_was_down: bool,
    menu_pads: pad::Pads,
    tick: ffi::Handle,
    sub: ffi::Handle,
    hud: ffi::Handle,
    console_hooks: Option<console_hook::InstalledHooks>,
    game_ui: Option<game_ui::GameUiApi>,
    art_bank: Option<card_art::ArtBank>,
    /// Background pre-rendered `(ArtBank, Vec<Vec<u8>>)` produced at plugin init
    /// so the first console open never hitches the base title's script thread.
    bg_cards_ready: PrebuiltCards,
    /// Pre-rendered 512x288 RGBA dashboard buffers for every emulator (kept in RAM
    /// and streamed through the 3-slot `TxdStore` ring buffer on demand so we
    /// never exceed VISE's 16-slot picture table).
    tv_card_buffers: Vec<Vec<u8>>,
    tv_live_keys: [u64; 6],
    tv_cards_loaded: bool,
    tv_live_slot: usize,
    display_mode: DisplayMode,
    fill_screen: bool,
    tv_emu_index: Option<usize>,
    tv_frame_buf: Vec<u8>,
    tv_composite_buf: Vec<u8>,
    tv_last_serial: u64,
    tv_shader_anim: f32,
    tv_shader_was_active: bool,
    tv_shader_cache_key: (String, i32),
    tv_shader_cache_bar: Vec<u8>,
    tv_pause_sel: usize,
    tv_pause_slot: u8,
    tv_pause_status: Option<(bool, String)>,
    tv_pause_dirty: bool,
    cached_rom_titles: Option<(usize, Vec<vs5_catalog::Game>)>,
    /// The selected game's picture, if it could be read.
    game_picture: Option<(PathBuf, Option<card_art::GamePicture>)>,
    pending_tv_show: Option<TvShowRequest>,
}

static PLUGIN: Mutex<Option<Plugin>> = Mutex::new(None);
/// Kept apart from [`PLUGIN`]: the HUD callback runs on the render thread.
static SCREEN: Mutex<Option<screen::Screen>> = Mutex::new(None);
static SHARED: Mutex<Option<Arc<Shared>>> = Mutex::new(None);
static EMU_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DISPLAY_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(DisplayMode::Fullscreen as u8);
static FILL_SCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ACTIVE_EMU_IDX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

unsafe fn log(host: *const HostApi, level: i32, text: &str) {
    if let Some(f) = (*host).log {
        f((*host).ctx, level, StrView::of(text));
    }
}

unsafe fn emit(host: *const HostApi, name: &str, payload: &serde_json::Value) {
    let Some(f) = (*host).emit_event else { return };
    let text = payload.to_string();
    f((*host).ctx, StrView::of(name), StrView::of(&text), 0);
}

/// `<VISE root>\VIbeStation5`: the plugin is in `<VISE root>\plugins`.
fn root() -> PathBuf {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::LibraryLoader::{
            GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        };
        let mut module = std::ptr::null_mut();
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, root as *const () as *const u16, &mut module) != 0 {
            let mut buf = [0u16; 1024];
            let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
            if n > 0 && n < buf.len() {
                let dll = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
                if let Some(vise_root) = dll.parent().and_then(|p| p.parent()) {
                    return vise_root.join("VIbeStation5");
                }
            }
        }
    }
    std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("VIbeStation5"))).unwrap_or_else(|| PathBuf::from("VIbeStation5"))
}

/// Compact catalog payload for Luau (omits per-game path arrays and static
/// extension/BIOS specs so it stays well below VISE's Luau event size limit
/// even with 17+ emulators).
fn catalog_payload(folders: &Folders) -> serde_json::Value {
    let list: Vec<_> = EMULATORS
        .iter()
        .map(|e| {
            let s = vs5_catalog::status(folders, e);
            json!({
                "emulator": {
                    "id": e.id,
                    "title": e.title,
                    "plays": e.plays,
                    "emulator": e.emulator,
                    "authors": e.authors,
                    "homepage": e.homepage,
                    "license": e.license,
                    "description": e.description,
                    "core": e.core,
                },
                "core_present": s.core_present,
                "missing_bios": s.missing_bios,
                "game_count": s.games.len(),
                "roms_folder": folders.roms(e),
            })
        })
        .collect();
    json!({ "root": folders.root, "emulators": list })
}

fn state_payload(p: &Plugin, status: &Status) -> serde_json::Value {
    let id = p.playing.map(|e| e.id).unwrap_or("");
    match status {
        Status::Idle | Status::Stopped => json!({ "state": "stopped", "id": id }),
        Status::Loading => json!({ "state": "loading", "id": id, "title": p.title }),
        Status::Running { core, fps } => json!({ "state": "running", "id": id, "title": p.title, "core": core, "fps": fps }),
        Status::Failed(m) => json!({ "state": "failed", "id": id, "title": p.title, "message": m }),
    }
}

impl Plugin {
    fn launch(&mut self, id: &str, path: &str, tv_mode: bool) -> Result<(), String> {
        self.stop();
        if let Some(handle) = self.pending_stop.take() {
            let _ = handle.join();
        }
        let e = vs5_catalog::find(id).ok_or_else(|| format!("no emulator {id}"))?;
        let emu_idx = EMULATORS.iter().position(|x| x.id == e.id);
        let is_pc = e.id == "pc";
        let core = if is_pc { PathBuf::from("pc") } else { self.folders.core(e) };
        if !is_pc && !core.is_file() {
            return Err(format!("{} is not installed: put {} in {}", e.emulator, e.core, self.folders.cores().display()));
        }
        let game = PathBuf::from(path);
        let title = if is_pc {
            let catalog_games = vs5_catalog::scan(&self.folders, e);
            let matched = catalog_games.into_iter().find(|g| g.path == game);
            match matched {
                Some(g) => g.title,
                None => return Err("that game is not in the library".into()),
            }
        } else {
            if !game.starts_with(self.folders.roms(e)) || !game.is_file() {
                return Err("that game is not in the library".into());
            }
            let named = vs5_catalog::scan(&self.folders, e).into_iter().find(|g| g.path == game).map(|g| g.title);
            named.unwrap_or_else(|| game.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
        };
        let stem = e.core.trim_end_matches(".dll");
        let paths = Paths {
            core: core.clone(),
            game: game.clone(),
            system: self.folders.system(),
            saves: self.folders.saves(e),
            options: Some(self.folders.root.join("options").join(format!("{stem}.txt"))),
            default_options: e.default_options.iter().map(|&(k, v)| (k.to_string(), v.to_string())).collect(),
            // Dolphin Wii: RETRO_DEVICE_SUBCLASS(RETRO_DEVICE_JOYPAD, 2) = 513 (Wiimote + Nunchuk)
            port0_device: if e.id == "wii" { Some(513) } else { None },
        };
        self.title = title;
        self.playing = Some(e);
        self.active_profile = controls::ControlProfile::load(&self.folders.root, e.id);
        self.controls_editor = None;
        let mode = if tv_mode { DisplayMode::TvCrisp } else { DisplayMode::Fullscreen };
        self.display_mode = mode;
        self.tv_emu_index = emu_idx;
        ACTIVE_EMU_IDX.store(emu_idx.unwrap_or(0), Ordering::Release);
        self.tv_last_serial = 0;
        self.tv_shader_anim = 0.0;
        self.tv_shader_was_active = false;
        self.tv_pause_sel = 0;
        self.tv_pause_slot = 1;
        self.tv_pause_status = None;
        self.tv_pause_dirty = false;
        // Opaque dark TV backdrop so boot progress bars and TV (Crisp) composite cleanly.
        for px in self.tv_frame_buf.as_chunks_mut::<4>().0 {
            px[0] = 6;
            px[1] = 8;
            px[2] = 14;
            px[3] = 255;
        }
        if mode == DisplayMode::TvCrisp {
            screen::load_tv_rect_override(&self.folders.root.join("tv_rect.txt"));
            let buf = std::mem::take(&mut self.tv_frame_buf);
            let _ = self.push_tv_live_frame(&buf, emu_idx);
            self.tv_frame_buf = buf;
        }
        *self.shared.shader_progress.lock().unwrap() = Default::default();
        *self.shared.state_req.lock().unwrap() = None;
        *self.shared.state_outcome.lock().unwrap() = None;
        DISPLAY_MODE.store(mode as u8, Ordering::Release);
        self.tv_audio.store(mode.is_tv(), Ordering::Release);
        *self.shared.frame.lock().unwrap() = Default::default();
        self.shared.audio.lock().unwrap().clear();
        self.shared.paused.store(false, Ordering::Release);
        EMU_PAUSED.store(false, Ordering::Release);
        let host_exe = {
            let in_root = self.folders.root.join("vs5-host.exe");
            if in_root.is_file() {
                Some(in_root)
            } else {
                let next_to_asi = self.folders.root.parent().map(|p| p.join("plugins").join("vs5-host.exe"));
                next_to_asi.filter(|p| p.is_file())
            }
        };
        let is_external = is_pc || e.core.ends_with(".exe");
        // Before the emulator starts, as it looks for its pads only once.
        let share = is_external.then(|| PadShare::create(vs5_pad::SHM_NAME)).flatten();
        if let Some(share) = &share {
            share.set(0, Some(Default::default()));
        }
        let session = if is_external {
            if let Some(exe) = host_exe {
                unsafe {
                    log(
                        self.host as *const HostApi,
                        ffi::LOG_INFO,
                        &format!("VIbeStation5: launching {} via isolated WGC host {}", e.title, exe.display()),
                    );
                }
                Session::start_external_isolated(core, game, e.emulator.to_string(), self.shared.clone(), &exe)?
            } else {
                unsafe {
                    log(
                        self.host as *const HostApi,
                        ffi::LOG_INFO,
                        &format!("VIbeStation5: launching {} via external bridge {}", e.title, core.display()),
                    );
                }
                Session::start_external(core, game, e.emulator.to_string(), self.shared.clone())?
            }
        } else if e.id == "dc" {
            if let Some(exe) = host_exe {
                unsafe {
                    log(
                        self.host as *const HostApi,
                        ffi::LOG_INFO,
                        &format!("VIbeStation5: launching {} isolated via {}", e.title, exe.display()),
                    );
                }
                Session::start_isolated(paths, self.shared.clone(), &exe)?
            } else {
                Session::start(paths, self.shared.clone())?
            }
        } else {
            Session::start(paths, self.shared.clone())?
        };
        self.session = Some(session);
        self.input_poller = InputPoller::start(self.shared.clone(), self.active_profile.clone(), share, !is_pc);
        if !is_external {
            let host = self.host;
            self.audio = Some(audio::Output::start(
                self.shared.clone(),
                self.tv_audio.clone(),
                move |m| unsafe { log(host as *const HostApi, ffi::LOG_WARN, &m) },
            ));
        }
        Ok(())
    }

    fn stop(&mut self) {
        let restore_tv = if self.display_mode.is_tv() { self.tv_emu_index } else { None };
        let poller = self.input_poller.take();
        let audio = self.audio.take();
        let session = self.session.take();
        self.emu_paused = false;
        self.menu_combo_was_down = false;
        self.display_mode = DisplayMode::Fullscreen;
        self.tv_pause_dirty = false;
        self.tv_last_serial = 0;
        self.tv_shader_was_active = false;
        self.shared.shader_progress.lock().unwrap().active = false;
        DISPLAY_MODE.store(DisplayMode::Fullscreen as u8, Ordering::Release);
        self.tv_audio.store(false, Ordering::Release);
        self.shared.paused.store(false, Ordering::Release);
        EMU_PAUSED.store(false, Ordering::Release);
        if let Some(screen) = SCREEN.lock().unwrap().as_mut() {
            screen.release();
        }
        // Perform process/thread teardown off the base title's script thread so exiting
        // an emulator or closing the console never causes a 1-2s Luau hitch.
        if poller.is_some() || audio.is_some() || session.is_some() {
            let prev = self.pending_stop.take();
            self.pending_stop = std::thread::Builder::new()
                .name("vibestation5-stop".into())
                .spawn(move || {
                    if let Some(mut p) = poller {
                        p.stop();
                    }
                    drop(audio);
                    if let Some(mut s) = session {
                        s.stop();
                    }
                    if let Some(h) = prev {
                        let _ = h.join();
                    }
                })
                .ok();
        }
        if let Some(idx) = restore_tv {
            self.pending_tv_show = Some(TvShowRequest::Emulator(idx));
        }
    }

    /// Uploads a 512x288 RGBA frame into the next 3-slot ring buffer texture in
    /// `TxdStore` and points the living-room TV `UIImage` at it (script thread only).
    fn push_tv_live_frame(&mut self, rgba: &[u8], active_emu: Option<usize>) -> bool {
        if self.game_ui.is_none() {
            self.game_ui = game_ui::GameUiApi::get();
        }
        let Some(api) = self.game_ui.as_ref() else {
            return false;
        };
        let slot_idx = self.tv_live_slot;
        let slot_name = TV_LIVE_SLOTS[slot_idx];
        self.tv_live_slot = (slot_idx + 1) % TV_LIVE_SLOTS.len();
        match api.upload_rgba(slot_name, card_art::CARD_WIDTH, card_art::CARD_HEIGHT, rgba) {
            Ok(key) => {
                self.tv_live_keys[slot_idx] = key;
                console_hook::set_tv_placeholder_key(key);
                console_hook::set_tv_texture_key_quiet(key, active_emu)
            }
            Err(_) => false,
        }
    }

    fn savestate_path(&self, slot: u8) -> Option<PathBuf> {
        let emu = self.playing?;
        let slot = slot.clamp(1, 5);
        Some(self.folders.saves(emu).join("states").join(format!("{}.slot{slot}.state", self.title)))
    }

    fn savestate_slots_mask(&self) -> [bool; 5] {
        let mut mask = [false; 5];
        for (i, exists) in mask.iter_mut().enumerate() {
            *exists = self.savestate_path((i + 1) as u8).is_some_and(|p| p.is_file());
        }
        mask
    }

    fn ensure_art_bank(&mut self) -> &card_art::ArtBank {
        if self.art_bank.is_none() {
            let scripts_art = self
                .folders
                .root
                .parent()
                .map(|p| p.join("scripts").join("vibestation5").join("art"))
                .unwrap_or_else(|| PathBuf::from("scripts").join("vibestation5").join("art"));
            let root_art = self.folders.root.join("art");
            self.art_bank = Some(card_art::ArtBank::load(&[scripts_art.as_path(), root_art.as_path()]));
        }
        self.art_bank.as_ref().unwrap()
    }

    /// Pre-renders all emulator TV dashboard screens into RAM (512x288 RGBA8)
    /// and primes our 3-slot `TxdStore` ring buffer so any number of emulators
    /// (17+) uses at most 3 of VISE's 16 `TxdStore` picture slots.
    fn ensure_tv_cards(&mut self, host: *const HostApi) -> bool {
        if self.tv_cards_loaded && self.tv_card_buffers.len() == EMULATORS.len() {
            return true;
        }
        if self.game_ui.is_none() {
            self.game_ui = game_ui::GameUiApi::get();
        }
        if self.game_ui.is_none() {
            return false;
        }
        let bg_prebuilt = self.bg_cards_ready.lock().unwrap().take();
        let (art_loaded, bufs) = if let Some((bank, prebuilt)) = bg_prebuilt {
            let count = bank.loaded_count();
            self.art_bank = Some(bank);
            (count, prebuilt)
        } else {
            let _ = self.ensure_art_bank();
            let art_loaded = self.art_bank.as_ref().map(|b| b.loaded_count()).unwrap_or(0);
            let art_bank = self.art_bank.as_ref().unwrap();
            let mut bufs = Vec::with_capacity(EMULATORS.len());
            for (i, emu) in EMULATORS.iter().enumerate() {
                let st = vs5_catalog::status(&self.folders, emu);
                bufs.push(card_art::render_emulator_card(i, &st, art_bank));
            }
            (art_loaded, bufs)
        };

        // Prime slot 0 so `detour_notify_field` has a valid `TxdStore` key ready
        // on the very first transition into the emulator carousel.
        let api = self.game_ui.as_ref().unwrap();
        match api.upload_rgba(TV_LIVE_SLOTS[0], card_art::CARD_WIDTH, card_art::CARD_HEIGHT, &bufs[0]) {
            Ok(key) => {
                self.tv_live_keys[0] = key;
                self.tv_live_slot = 1 % TV_LIVE_SLOTS.len();
                console_hook::set_tv_placeholder_key(key);
            }
            Err(code) => {
                unsafe {
                    log(host, ffi::LOG_WARN, &format!("VIbeStation5: TV ring prime deferred (err {code})"));
                }
                return false;
            }
        }

        self.tv_card_buffers = bufs;
        self.tv_cards_loaded = true;
        console_hook::set_emulator_count(self.tv_card_buffers.len());
        unsafe {
            log(
                host,
                ffi::LOG_INFO,
                &format!(
                    "VIbeStation5: prepared {} TV emulator dashboards ({} tabletop arts loaded, 3-slot ring active)",
                    self.tv_card_buffers.len(),
                    art_loaded,
                ),
            );
        }
        true
    }

    fn show_emulator_card(&mut self, host: *const HostApi, idx: usize) {
        if !self.ensure_tv_cards(host) || idx >= self.tv_card_buffers.len() {
            return;
        }
        let buf = std::mem::take(&mut self.tv_card_buffers[idx]);
        let _ = self.push_tv_live_frame(&buf, Some(idx));
        self.tv_card_buffers[idx] = buf;
    }
}

unsafe extern "C" fn on_cmd(_user: *mut c_void, _name: StrView, payload: StrView) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(text) = payload.as_str() else { return };
        let Ok(cmd) = serde_json::from_str::<Command>(text) else { return };
        let mut out: Vec<(&str, serde_json::Value)> = Vec::new();
        let host = {
            let mut guard = PLUGIN.lock().unwrap();
            let Some(p) = guard.as_mut() else { return };
            match cmd {
                Command::Catalog => {
                    let _ = p.folders.make_all();
                    p.cached_rom_titles = None;
                    out.push((EV_CATALOG, catalog_payload(&p.folders)));
                }
                Command::Launch { id, path, tv_mode } => {
                    if let Err(m) = p.launch(&id, &path, tv_mode) {
                        p.playing = vs5_catalog::find(&id);
                        out.push((EV_STATE, state_payload(p, &Status::Failed(m))));
                        p.playing = None;
                    }
                }
                Command::LaunchIndex { id, index, tv_mode } => {
                    let res = vs5_catalog::find(&id)
                        .ok_or_else(|| format!("no emulator {id}"))
                        .and_then(|emu| {
                            let st = vs5_catalog::status(&p.folders, emu);
                            let game = st.games.get(index).ok_or_else(|| "that game is not in the library".to_owned())?;
                            let path = game.path.to_string_lossy().into_owned();
                            p.launch(&id, &path, tv_mode)
                        });
                    if let Err(m) = res {
                        p.playing = vs5_catalog::find(&id);
                        out.push((EV_STATE, state_payload(p, &Status::Failed(m))));
                        p.playing = None;
                    }
                }
                Command::Games { id } => {
                    if let Some(emu) = vs5_catalog::find(&id) {
                        let st = vs5_catalog::status(&p.folders, emu);
                        let (titles, about): (Vec<String>, Vec<String>) = st.games.into_iter().map(|g| (g.title, g.description)).unzip();
                        out.push((EV_GAMES, json!({ "id": id, "titles": titles, "about": about })));
                    }
                }
                Command::Stop => p.stop(),
                Command::SetPaused { paused } => {
                    p.emu_paused = paused;
                    p.shared.paused.store(paused, Ordering::Release);
                    EMU_PAUSED.store(paused, Ordering::Release);
                    if paused {
                        p.tv_pause_sel = 0;
                        p.tv_pause_status = None;
                        if p.display_mode == DisplayMode::TvCrisp {
                            let frame = p.shared.frame.lock().unwrap();
                            if frame.width > 0 && frame.height > 0 {
                                card_art::blit_emu_frame_to_tv(
                                    &frame.rgba,
                                    frame.width,
                                    frame.height,
                                    frame.aspect,
                                    p.fill_screen,
                                    &mut p.tv_frame_buf,
                                );
                            }
                        }
                        p.tv_pause_dirty = p.display_mode.is_tv();
                        out.push((EV_STATE_SLOTS, json!({ "slots": p.savestate_slots_mask() })));
                        for i in 0..2 {
                            p.shared.buttons[i].store(0, Ordering::Relaxed);
                            for axis in &p.shared.sticks[i] {
                                axis.store(0, Ordering::Relaxed);
                            }
                        }
                    } else if p.display_mode == DisplayMode::TvWorld {
                        // Force immediate redraw of the live game frame on resume
                        p.tv_last_serial = 0;
                    } else if p.display_mode == DisplayMode::TvCrisp {
                        // Restore clean dark backdrop behind the post-TAA TV overlay
                        let dark = vec![0u8; p.tv_frame_buf.len()];
                        let _ = p.push_tv_live_frame(&dark, p.tv_emu_index);
                    }
                }
                Command::TraceStart => out.push((EV_NOTICE, json!({ "text": trace::clear() }))),
                Command::TraceSave => {
                    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    let file = p.folders.root.join("traces").join(format!("trace-{secs}.jsonl"));
                    out.push((EV_NOTICE, json!({ "text": trace::dump(&file) })));
                }
                Command::ConsoleShow { emu_index, stock_index } => {
                    p.pending_tv_show = match emu_index {
                        Some(i) => Some(TvShowRequest::Emulator(i)),
                        None => Some(TvShowRequest::Stock(stock_index.unwrap_or(0))),
                    };
                }
                Command::TvMenu { emu_index, selected, scroll } => {
                    p.pending_tv_show = Some(TvShowRequest::RomList { emu_index, selected, scroll });
                }
                Command::TvPauseSel { selected, slot } => {
                    p.tv_pause_sel = selected;
                    if let Some(s) = slot {
                        p.tv_pause_slot = s.clamp(1, 5);
                    }
                    if p.display_mode.is_tv() && p.emu_paused {
                        p.tv_pause_dirty = true;
                    }
                }
                Command::SaveState { slot } => {
                    let slot = slot.clamp(1, 5);
                    p.tv_pause_slot = slot;
                    if p.session.is_some() {
                        if let Some(path) = p.savestate_path(slot) {
                            *p.shared.state_req.lock().unwrap() = Some(vs5_retro::StateRequest::Save { slot, path });
                        }
                    }
                }
                Command::LoadState { slot } => {
                    let slot = slot.clamp(1, 5);
                    p.tv_pause_slot = slot;
                    if p.session.is_some() {
                        if let Some(path) = p.savestate_path(slot) {
                            *p.shared.state_req.lock().unwrap() = Some(vs5_retro::StateRequest::Load { slot, path });
                        }
                    }
                }
                Command::SetDisplayMode { tv_mode, mode } => {
                    if p.session.is_some() {
                        let next_mode = DisplayMode::from_str_or_bool(mode.as_deref(), tv_mode);
                        p.display_mode = next_mode;
                        DISPLAY_MODE.store(next_mode as u8, Ordering::Release);
                        p.tv_audio.store(next_mode.is_tv(), Ordering::Release);
                        if next_mode.is_tv() {
                            if next_mode == DisplayMode::TvWorld {
                                if let Some(screen) = SCREEN.lock().unwrap().as_mut() {
                                    screen.release();
                                }
                            }
                            // Capture current frame into tv_frame_buf so the in-TV pause menu or game shows immediately
                            {
                                let frame = p.shared.frame.lock().unwrap();
                                if frame.width > 0 && frame.height > 0 {
                                    card_art::blit_emu_frame_to_tv(
                                        &frame.rgba,
                                        frame.width,
                                        frame.height,
                                        frame.aspect,
                                        p.fill_screen,
                                        &mut p.tv_frame_buf,
                                    );
                                }
                            }
                            p.tv_last_serial = 0;
                            p.tv_pause_dirty = p.emu_paused;
                            if next_mode == DisplayMode::TvCrisp && !p.emu_paused {
                                let dark = vec![0u8; p.tv_frame_buf.len()];
                                let _ = p.push_tv_live_frame(&dark, p.tv_emu_index);
                            }
                        } else if let Some(idx) = p.tv_emu_index {
                            // Restore the tabletop dashboard card on the TV behind fullscreen mode
                            p.pending_tv_show = Some(TvShowRequest::Emulator(idx));
                        }
                    }
                }
                Command::SetAspect { fill_screen } => {
                    p.fill_screen = fill_screen;
                    FILL_SCREEN.store(fill_screen, Ordering::Release);
                    if p.session.is_some() && p.display_mode.is_tv() {
                        let frame = p.shared.frame.lock().unwrap();
                        if frame.width > 0 && frame.height > 0 {
                            card_art::blit_emu_frame_to_tv(
                                &frame.rgba,
                                frame.width,
                                frame.height,
                                frame.aspect,
                                p.fill_screen,
                                &mut p.tv_frame_buf,
                            );
                        }
                        p.tv_last_serial = 0;
                        p.tv_pause_dirty = p.emu_paused;
                    }
                }
                Command::ControlsOpen { emu_index } => {
                    if let Some(emu) = EMULATORS.get(emu_index) {
                        let profile = controls::ControlProfile::load(&p.folders.root, emu.id);
                        p.controls_editor = Some(ControlsEditor {
                            emu_index,
                            profile,
                            selected: 0,
                            scroll: 0,
                            listening: false,
                            status: None,
                            dirty: true,
                            prev_pad_mask: 0,
                            prev_keys: [false; 256],
                        });
                        out.push((EV_CONTROLS, json!({ "open": true, "listening": false })));
                    }
                }
                Command::ControlsNav { delta } => {
                    if let Some(ed) = p.controls_editor.as_mut() {
                        if !ed.listening {
                            let total = ed.total_rows();
                            if delta < 0 {
                                ed.selected = if ed.selected == 0 { total - 1 } else { ed.selected - 1 };
                            } else if delta > 0 {
                                ed.selected = if ed.selected + 1 >= total { 0 } else { ed.selected + 1 };
                            }
                            ed.sync_scroll();
                            ed.dirty = true;
                        }
                    }
                }
                Command::ControlsAdjust { delta } => {
                    if let Some(ed) = p.controls_editor.as_mut() {
                        if !ed.listening {
                            if ed.selected == 0 {
                                ed.profile.glyph_style = if delta < 0 {
                                    ed.profile.glyph_style.prev()
                                } else {
                                    ed.profile.glyph_style.next()
                                };
                                ed.dirty = true;
                            } else if ed.selected == 1 {
                                ed.profile.mirror_stick_to_dpad = !ed.profile.mirror_stick_to_dpad;
                                ed.dirty = true;
                            }
                        }
                    }
                }
                Command::ControlsSelect => {
                    let mut close_ev: Option<serde_json::Value> = None;
                    let mut listen_ev: Option<serde_json::Value> = None;
                    if let Some(ed) = p.controls_editor.as_mut() {
                        if !ed.listening {
                            let emu_id = EMULATORS[ed.emu_index].id;
                            let btn_count = controls::console_buttons(emu_id).len();
                            let save_row = 2 + btn_count;
                            let reset_row = save_row + 1;
                            let cancel_row = save_row + 2;
                            if ed.selected == 0 {
                                ed.profile.glyph_style = ed.profile.glyph_style.next();
                                ed.dirty = true;
                            } else if ed.selected == 1 {
                                ed.profile.mirror_stick_to_dpad = !ed.profile.mirror_stick_to_dpad;
                                ed.dirty = true;
                            } else if ed.selected < save_row {
                                ed.listening = true;
                                ed.status = None;
                                ed.dirty = true;
                                controls::snapshot_capture_state(&mut ed.prev_pad_mask, &mut ed.prev_keys);
                                listen_ev = Some(json!({ "open": true, "listening": true }));
                            } else if ed.selected == save_row {
                                match ed.profile.save(&p.folders.root, emu_id) {
                                    Ok(()) => {
                                        close_ev = Some(json!({ "open": false, "listening": false, "saved": true }));
                                    }
                                    Err(e) => {
                                        ed.status = Some((false, format!("Save error: {e}")));
                                        ed.dirty = true;
                                    }
                                }
                            } else if ed.selected == reset_row {
                                ed.profile = controls::ControlProfile::default_for(emu_id);
                                ed.status = Some((true, "Reset to defaults".into()));
                                ed.dirty = true;
                            } else if ed.selected == cancel_row {
                                close_ev = Some(json!({ "open": false, "listening": false, "saved": false }));
                            }
                        }
                    }
                    if let Some(ev) = close_ev {
                        p.controls_editor = None;
                        out.push((EV_CONTROLS, ev));
                    } else if let Some(ev) = listen_ev {
                        out.push((EV_CONTROLS, ev));
                    }
                }
                Command::ControlsCancel => {
                    if let Some(ed) = p.controls_editor.as_mut() {
                        if ed.listening {
                            ed.listening = false;
                            ed.dirty = true;
                            out.push((EV_CONTROLS, json!({ "open": true, "listening": false })));
                        } else {
                            p.controls_editor = None;
                            out.push((EV_CONTROLS, json!({ "open": false, "listening": false, "saved": false })));
                        }
                    }
                }
            }
            p.host as *const HostApi
        };
        // Emit with no lock held: the script may answer straight back.
        for (name, payload) in &out {
            emit(host, name, payload);
        }
    }));
}

unsafe extern "C" fn on_tick(_user: *mut c_void, _dt: f64) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut out = None;
        let mut menu_toggle: Option<(bool, [bool; 5])> = None;
        let mut state_slots_ev: Option<serde_json::Value> = None;
        let mut controls_ev: Option<serde_json::Value> = None;
        let mut guard = PLUGIN.lock().unwrap();
        let Some(p) = guard.as_mut() else { return };
        let host = p.host as *const HostApi;
        if p.session.is_some() {
            if let Some(outcome) = p.shared.state_outcome.lock().unwrap().take() {
                p.tv_pause_status = Some((outcome.ok, outcome.message.clone()));
                if !outcome.is_save && outcome.ok {
                    // Refresh the frozen TV frame immediately with the newly loaded state
                    let frame = p.shared.frame.lock().unwrap();
                    if frame.width > 0 && frame.height > 0 {
                        card_art::blit_emu_frame_to_tv(
                            &frame.rgba,
                            frame.width,
                            frame.height,
                            frame.aspect,
                            p.fill_screen,
                            &mut p.tv_frame_buf,
                        );
                        p.tv_last_serial = frame.seq;
                    }
                }
                if p.display_mode.is_tv() && p.emu_paused {
                    p.tv_pause_dirty = true;
                }
                state_slots_ev = Some(json!({
                    "slots": p.savestate_slots_mask(),
                    "ok": outcome.ok,
                    "message": outcome.message,
                }));
            }
            let is_pc_game = p.playing.is_some_and(|e| e.id == "pc");
            // The buttons themselves, whatever the player bound them to.
            let buttons = p.menu_pads.read()[0].map_or(0, |r| r.buttons);
            let combo_down = pad::menu_combo(buttons, pad::key_down(0x1B), is_pc_game);
            if combo_down && !p.menu_combo_was_down {
                p.emu_paused = !p.emu_paused;
                p.shared.paused.store(p.emu_paused, Ordering::Release);
                EMU_PAUSED.store(p.emu_paused, Ordering::Release);
                if p.emu_paused {
                    p.tv_pause_sel = 0;
                    p.tv_pause_status = None;
                    if p.display_mode == DisplayMode::TvCrisp {
                        let frame = p.shared.frame.lock().unwrap();
                        if frame.width > 0 && frame.height > 0 {
                            card_art::blit_emu_frame_to_tv(
                                &frame.rgba,
                                frame.width,
                                frame.height,
                                frame.aspect,
                                p.fill_screen,
                                &mut p.tv_frame_buf,
                            );
                        }
                    }
                    p.tv_pause_dirty = p.display_mode.is_tv();
                } else if p.display_mode == DisplayMode::TvWorld {
                    p.tv_last_serial = 0;
                } else if p.display_mode == DisplayMode::TvCrisp {
                    let dark = vec![0u8; p.tv_frame_buf.len()];
                    let _ = p.push_tv_live_frame(&dark, p.tv_emu_index);
                }
                menu_toggle = Some((p.emu_paused, p.savestate_slots_mask()));
            }
            p.menu_combo_was_down = combo_down;

            if p.emu_paused {
                for i in 0..2 {
                    p.shared.buttons[i].store(0, Ordering::Relaxed);
                    for axis in &p.shared.sticks[i] {
                        axis.store(0, Ordering::Relaxed);
                    }
                }
            }

            // Live in-TV rendering (in-TV pause menu for both TV modes, and live
            // `TxdStore` frame streaming when in classic `TvWorld` mode).
            if p.display_mode.is_tv() {
                let emu_idx = p.tv_emu_index;
                if p.emu_paused {
                    if p.tv_pause_dirty {
                        p.tv_pause_dirty = false;
                        let emu_id = p.playing.map(|e| e.id).unwrap_or("nes");
                        let has_save = p.savestate_path(p.tv_pause_slot).is_some_and(|path| path.is_file());
                        let menu = card_art::TvPauseMenu {
                            emu_id,
                            game_title: &p.title,
                            selected_opt: p.tv_pause_sel,
                            slot: p.tv_pause_slot,
                            slot_has_save: has_save,
                            display_label: p.display_mode.label(),
                            fill_screen: p.fill_screen,
                            status: p.tv_pause_status.as_ref().map(|(ok, s)| (*ok, s.as_str())),
                        };
                        let pause_rgba = card_art::render_tv_pause_menu(&p.tv_frame_buf, &menu);
                        let _ = p.push_tv_live_frame(&pause_rgba, emu_idx);
                    }
                } else if p.display_mode == DisplayMode::TvWorld {
                    let mut updated = false;
                    {
                        let frame = p.shared.frame.lock().unwrap();
                        if frame.seq != p.tv_last_serial && frame.width > 0 && frame.height > 0 {
                            card_art::blit_emu_frame_to_tv(
                                &frame.rgba,
                                frame.width,
                                frame.height,
                                frame.aspect,
                                p.fill_screen,
                                &mut p.tv_frame_buf,
                            );
                            p.tv_last_serial = frame.seq;
                            updated = true;
                        }
                    }
                    let sp = p.shared.shader_progress.lock().unwrap().clone();
                    if sp.active {
                        p.tv_shader_anim = (p.tv_shader_anim + 0.035) % 1.0;
                        let key_step = if sp.fraction >= 0.0 {
                            (sp.fraction.clamp(0.0, 1.0) * 100.0).round() as i32
                        } else {
                            -((p.tv_shader_anim * 24.0) as i32) - 1
                        };
                        let bar_changed =
                            p.tv_shader_cache_key.0 != sp.label || p.tv_shader_cache_key.1 != key_step || p.tv_shader_cache_bar.is_empty();
                        if bar_changed {
                            let emu_id = p.playing.map(|e| e.id).unwrap_or("nes");
                            p.tv_shader_cache_bar = card_art::render_shader_progress_bar(
                                emu_id,
                                &sp.label,
                                sp.fraction,
                                p.tv_shader_anim,
                            );
                            p.tv_shader_cache_key = (sp.label, key_step);
                        }
                        if updated || bar_changed || !p.tv_shader_was_active {
                            p.tv_composite_buf.resize(p.tv_frame_buf.len(), 0);
                            p.tv_composite_buf.copy_from_slice(&p.tv_frame_buf);
                            card_art::composite_shader_bar_on_tv(&mut p.tv_composite_buf, &p.tv_shader_cache_bar);
                            let buf = std::mem::take(&mut p.tv_composite_buf);
                            let _ = p.push_tv_live_frame(&buf, emu_idx);
                            p.tv_composite_buf = buf;
                        }
                        p.tv_shader_was_active = true;
                    } else if updated || p.tv_shader_was_active {
                        p.tv_shader_was_active = false;
                        let buf = std::mem::take(&mut p.tv_frame_buf);
                        let _ = p.push_tv_live_frame(&buf, emu_idx);
                        p.tv_frame_buf = buf;
                    }
                }
            }
        }
        let status = p.shared.status.lock().unwrap().clone();
        let status = if p.session.is_none() && matches!(status, Status::Running { .. } | Status::Loading) { Status::Stopped } else { status };
        if status != p.last_status {
            if matches!(status, Status::Failed(_) | Status::Stopped) {
                if let Some(mut poller) = p.input_poller.take() {
                    poller.stop();
                }
                p.audio = None;
                p.session = None;
            }
            out = Some(state_payload(p, &status));
            if matches!(status, Status::Stopped | Status::Failed(_)) {
                p.playing = None;
            }
            p.last_status = status;
        }
        let console_snap = console_hook::poll_state();
        if let Some(ref snap) = console_snap {
            if snap.open {
                p.ensure_tv_cards(host);
            } else if p.display_mode.is_tv() && p.session.is_some() {
                // Player walked away from the living-room console: stop cleanly.
                p.stop();
            }
        }
        if let Some(idx) = console_hook::take_pending_emu_card() {
            p.show_emulator_card(host, idx);
        }
        // In-TV Control Settings interactive capture & rendering
        if let Some(mut ed) = p.controls_editor.take() {
            if ed.listening {
                if let Some(cap) = controls::poll_capture_input(&mut ed.prev_pad_mask, &mut ed.prev_keys) {
                    let emu_id = EMULATORS[ed.emu_index].id;
                    let btns = controls::console_buttons(emu_id);
                    if ed.selected >= 2 && ed.selected < 2 + btns.len() {
                        let b = &btns[ed.selected - 2];
                        match cap {
                            controls::CapturedInput::Pad(inp) => {
                                ed.profile.pad[b.retro_bit] = Some(inp);
                                ed.status = Some((true, format!("{} -> {}", b.label, inp.label(ed.profile.glyph_style))));
                            }
                            controls::CapturedInput::Key(vk) => {
                                ed.profile.keys[b.retro_bit] = Some(vk);
                                ed.status = Some((true, format!("{} -> {}", b.label, controls::vk_name(vk))));
                            }
                            controls::CapturedInput::Cancel => {
                                ed.status = Some((false, "Rebind cancelled".into()));
                            }
                        }
                    }
                    ed.listening = false;
                    ed.dirty = true;
                    controls_ev = Some(json!({ "open": true, "listening": false }));
                }
            }
            if ed.dirty {
                ed.dirty = false;
                let _ = p.ensure_art_bank();
                let art = p.art_bank.as_ref().unwrap();
                let rgba = card_art::render_controls_menu(
                    ed.emu_index,
                    &ed.profile,
                    ed.selected,
                    ed.scroll,
                    ed.listening,
                    ed.status.as_ref().map(|(ok, s)| (*ok, s.as_str())),
                    art,
                );
                let _ = p.push_tv_live_frame(&rgba, Some(ed.emu_index));
            }
            p.controls_editor = Some(ed);
        }
        if let Some(req) = p.pending_tv_show.take() {
            match req {
                TvShowRequest::Emulator(idx) => {
                    p.show_emulator_card(host, idx);
                }
                TvShowRequest::Stock(idx) => {
                    let key = console_hook::STOCK_GAME_KEYS[idx.min(console_hook::STOCK_GAME_KEYS.len() - 1)];
                    let _ = console_hook::set_tv_texture_key(key, None);
                }
                TvShowRequest::RomList { emu_index, selected, scroll } => {
                    if p.ensure_tv_cards(host) && emu_index < EMULATORS.len() {
                        let needs_scan = p.cached_rom_titles.as_ref().map(|(i, _)| *i != emu_index).unwrap_or(true);
                        if needs_scan {
                            let st = vs5_catalog::status(&p.folders, &EMULATORS[emu_index]);
                            p.cached_rom_titles = Some((emu_index, st.games));
                            p.game_picture = None;
                        }
                        let _ = p.ensure_art_bank();
                        let games = &p.cached_rom_titles.as_ref().unwrap().1;
                        // One picture is kept: the selected game's.
                        let wanted = games.get(selected.min(games.len().saturating_sub(1))).and_then(|g| g.picture.clone());
                        if p.game_picture.as_ref().map(|(path, _)| path) != wanted.as_ref() {
                            p.game_picture = wanted.map(|path| {
                                let picture = card_art::load_game_picture(&path);
                                (path, picture)
                            });
                        }
                        let picture = p.game_picture.as_ref().and_then(|(_, i)| i.as_ref());
                        let art = p.art_bank.as_ref().unwrap();
                        let rgba = card_art::render_rom_list(emu_index, games, selected, scroll, picture, art);
                        let _ = p.push_tv_live_frame(&rgba, Some(emu_index));
                    }
                }
            }
        }
        drop(guard);
        if let Some((open, slots)) = menu_toggle {
            emit(host, EV_EMU_MENU, &json!({ "open": open, "slots": slots }));
        }
        if let Some(ev) = state_slots_ev {
            emit(host, EV_STATE_SLOTS, &ev);
        }
        if let Some(ev) = controls_ev {
            emit(host, EV_CONTROLS, &ev);
        }
        if let Some(snap) = console_snap {
            let stock: Vec<_> = snap
                .stock_games
                .iter()
                .map(|g| json!({ "index": g.index, "key": format!("{:#018x}", g.key), "tag": format!("{:#010x}", g.tag) }))
                .collect();
            emit(
                host,
                EV_CONSOLE,
                &json!({
                    "open": snap.open,
                    "render_target": snap.render_target,
                    "selected_key": format!("{:#018x}", snap.selected_key),
                    "selected_index": snap.selected_index,
                    "active_emu_index": snap.active_emu_index,
                    "play_option_handle": snap.play_option_handle,
                    "group_handle": snap.group_handle,
                    "stock_games": stock,
                }),
            );
        }
        if let Some(msg) = console_hook::take_notice() {
            log(host, ffi::LOG_INFO, &format!("VIbeStation5: {msg}"));
            emit(host, EV_NOTICE, &json!({ "text": msg }));
        }
        if let Some(payload) = out {
            emit(host, EV_STATE, &payload);
        }
    }));
}

unsafe extern "C" fn on_hud(_user: *mut c_void, draw: *const ffi::DrawApi) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // Yield while in classic in-world TV mode (frames render onto the 3D TV
        // `TxdStore` mesh) or while the Pause Menu is open.
        let mode = DisplayMode::from_u8(DISPLAY_MODE.load(Ordering::Acquire));
        if mode == DisplayMode::TvWorld || EMU_PAUSED.load(Ordering::Acquire) {
            return;
        }
        let Some(shared) = SHARED.lock().unwrap().clone() else { return };
        if !matches!(*shared.status.lock().unwrap(), Status::Running { .. } | Status::Loading) {
            return;
        }
        let mut screen = SCREEN.lock().unwrap();
        if screen.is_none() {
            *screen = screen::UiBridge::get().map(screen::Screen::new);
        }
        let Some(screen) = screen.as_mut() else { return };
        let (aspect, viewport) = {
            let frame = shared.frame.lock().unwrap();
            screen.upload(&frame);
            let vp = screen.viewport_size().unwrap_or_else(|| {
                if draw.is_null() {
                    (0.0, 0.0)
                } else {
                    ((*draw).viewport_width, (*draw).viewport_height)
                }
            });
            (frame.aspect, vp)
        };
        let bounds = if mode == DisplayMode::TvCrisp {
            screen::tv_bezel_rect(viewport.0, viewport.1)
        } else {
            (0.0, 0.0, viewport.0, viewport.1)
        };
        let fill = FILL_SCREEN.load(Ordering::Acquire);
        screen.draw_in_rect(bounds, aspect, fill);
        let sp = shared.shader_progress.lock().unwrap().clone();
        if sp.active {
            static ANIM_EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            let elapsed = ANIM_EPOCH.get_or_init(std::time::Instant::now).elapsed().as_secs_f32();
            let phase = (elapsed * 0.85) % 1.0;
            let key_step = if sp.fraction >= 0.0 {
                (sp.fraction.clamp(0.0, 1.0) * 100.0).round() as i32
            } else {
                -((phase * 24.0) as i32) - 1
            };
            let emu_id = EMULATORS
                .get(ACTIVE_EMU_IDX.load(Ordering::Acquire))
                .map(|e| e.id)
                .unwrap_or("nes");
            let bar_aspect = if aspect.is_finite() && aspect > 0.1 { aspect } else { 16.0 / 9.0 };
            screen.draw_shader_bar_cached(
                bounds,
                bar_aspect,
                fill,
                &sp.label,
                key_step,
                card_art::SHADER_BAR_WIDTH,
                card_art::SHADER_BAR_HEIGHT,
                || card_art::render_shader_progress_bar(emu_id, &sp.label, sp.fraction, phase),
            );
        }
    }));
}

/// # Safety
/// Called by VISE with its host table and an info block to fill.
#[no_mangle]
pub unsafe extern "C" fn vise_plugin_init(host: *const HostApi, info: *mut PluginInfo) -> i32 {
    if host.is_null() || info.is_null() {
        return ffi::ERR_INVALID_ARG;
    }
    let h = &*host;
    *info = PluginInfo {
        size: std::mem::size_of::<PluginInfo>() as u32,
        abi_major: ffi::ABI_MAJOR,
        abi_minor: ffi::ABI_MINOR,
        name: StrView::of(NAME),
        version: StrView::of(VERSION),
        author: StrView::of(AUTHOR),
    };
    if !ffi::compatible(h) {
        log(host, ffi::LOG_WARN, "VIbeStation5: this VISE is too old (it needs ABI 1.4). Update VISE.");
        return ffi::ERR_ABI_MISMATCH;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let folders = Folders::new(root());
        let _ = folders.make_all();
        let shared = Arc::new(Shared::default());
        *SHARED.lock().unwrap() = Some(shared.clone());
        let (mut tick, mut sub, mut hud) = (ffi::Handle::default(), ffi::Handle::default(), ffi::Handle::default());
        let s = (h.subscribe_event.unwrap())(h.ctx, StrView::of(EV_CMD), on_cmd, std::ptr::null_mut(), &mut sub);
        let t = (h.register_tick.unwrap())(h.ctx, on_tick, std::ptr::null_mut(), &mut tick);
        let d = (h.register_hud.unwrap())(h.ctx, on_hud, std::ptr::null_mut(), &mut hud);
        let root_shown = folders.root.display().to_string();
        let (console_hooks, hook_note) = console_hook::install(host, &folders.root);
        // Pre-load all 22 tabletop arts and render the TV dashboards on a background
        // thread during the base title startup so opening the console never hitches the game.
        let bg_cards_ready: PrebuiltCards = Arc::new(Mutex::new(None));
        {
            let bg_slot = bg_cards_ready.clone();
            let bg_folders = Folders::new(folders.root.clone());
            let _ = std::thread::Builder::new()
                .name("vibestation5-cards".into())
                .spawn(move || {
                    let scripts_art = bg_folders
                        .root
                        .parent()
                        .map(|p| p.join("scripts").join("vibestation5").join("art"))
                        .unwrap_or_else(|| PathBuf::from("scripts").join("vibestation5").join("art"));
                    let root_art = bg_folders.root.join("art");
                    let bank = card_art::ArtBank::load(&[scripts_art.as_path(), root_art.as_path()]);
                    let mut bufs = Vec::with_capacity(EMULATORS.len());
                    for (i, emu) in EMULATORS.iter().enumerate() {
                        let st = vs5_catalog::status(&bg_folders, emu);
                        bufs.push(card_art::render_emulator_card(i, &st, &bank));
                    }
                    *bg_slot.lock().unwrap() = Some((bank, bufs));
                });
        }
        *PLUGIN.lock().unwrap() = Some(Plugin {
            host: host as usize,
            folders,
            shared,
            session: None,
            pending_stop: None,
            input_poller: None,
            audio: None,
            tv_audio: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            playing: None,
            active_profile: controls::ControlProfile::default_for("nes"),
            controls_editor: None,
            title: String::new(),
            last_status: Status::Idle,
            emu_paused: false,
            menu_combo_was_down: false,
            menu_pads: Default::default(),
            tick,
            sub,
            hud,
            console_hooks,
            game_ui: None,
            art_bank: None,
            bg_cards_ready,
            tv_card_buffers: Vec::new(),
            tv_live_keys: [0; 6],
            tv_cards_loaded: false,
            tv_live_slot: 0,
            display_mode: DisplayMode::Fullscreen,
            fill_screen: false,
            tv_emu_index: None,
            tv_frame_buf: vec![0u8; (card_art::CARD_WIDTH * card_art::CARD_HEIGHT * 4) as usize],
            tv_composite_buf: Vec::new(),
            tv_last_serial: 0,
            tv_shader_anim: 0.0,
            tv_shader_was_active: false,
            tv_shader_cache_key: (String::new(), i32::MIN),
            tv_shader_cache_bar: Vec::new(),
            tv_pause_sel: 0,
            tv_pause_slot: 1,
            tv_pause_status: None,
            tv_pause_dirty: false,
            cached_rom_titles: None,
            game_picture: None,
            pending_tv_show: None,
        });
        (s, t, d, root_shown, hook_note)
    }));
    match result {
        Ok((ffi::OK, ffi::OK, ffi::OK, root, hook_note)) => {
            log(host, ffi::LOG_INFO, &format!("VIbeStation5 {VERSION} ready; its folders are in {root}"));
            log(host, ffi::LOG_INFO, &format!("VIbeStation5: {hook_note}"));
            ffi::OK
        }
        Ok((s, t, d, _, _)) => {
            log(host, ffi::LOG_WARN, &format!("VIbeStation5: could not register (event {s}, tick {t}, hud {d})"));
            vise_plugin_shutdown(host);
            ffi::ERR_INVALID_ARG
        }
        Err(_) => ffi::ERR_INVALID_ARG,
    }
}

/// # Safety
/// Called by VISE with the same host table before the plugin is unloaded.
#[no_mangle]
pub unsafe extern "C" fn vise_plugin_shutdown(host: *const HostApi) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(mut p) = PLUGIN.lock().unwrap().take() else { return };
        if let Some(hooks) = p.console_hooks.take() {
            hooks.uninstall(host);
        }
        if let Some(api) = p.game_ui.take() {
            for key in p.tv_live_keys {
                api.release_picture(key);
            }
        }
        if !host.is_null() {
            let h = &*host;
            if let Some(f) = h.unregister_hud {
                f(h.ctx, p.hud);
            }
            if let Some(f) = h.unregister_tick {
                f(h.ctx, p.tick);
            }
            if let Some(f) = h.unsubscribe_event {
                f(h.ctx, p.sub);
            }
        }
        p.stop();
        if let Some(handle) = p.pending_stop.take() {
            let _ = handle.join();
        }
        *SCREEN.lock().unwrap() = None;
        *SHARED.lock().unwrap() = None;
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_parse() {
        assert!(matches!(serde_json::from_str::<Command>(r#"{"op":"catalog"}"#), Ok(Command::Catalog)));
        assert!(matches!(
            serde_json::from_str::<Command>(r#"{"op":"launch","id":"snes","path":"C:\\x.sfc"}"#),
            Ok(Command::Launch { .. })
        ));
        assert!(serde_json::from_str::<Command>(r#"{"op":"format_c"}"#).is_err());
    }

    #[test]
    fn catalog_lists_every_emulator() {
        let dir = std::env::temp_dir().join(format!("vs5-plugin-{}", std::process::id()));
        let f = Folders::new(&dir);
        f.make_all().unwrap();
        let v = catalog_payload(&f);
        assert_eq!(v["emulators"].as_array().unwrap().len(), EMULATORS.len());
        assert_eq!(v["emulators"][0]["emulator"]["id"], "nes");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
