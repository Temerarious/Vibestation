//! VIbeStation5's libretro frontend: one core at a time, run on a thread of
//! its own, its frames turned to RGBA8, its sound into a ring the audio
//! output reads, and the pad state the plugin writes read back by the core.
//!
//! The libretro API (libretro.h, MIT) has no user pointer in its callbacks,
//! so the running session's state is a static: one session at a time, which
//! is all a console in a living room needs.

pub mod external;
mod ffi;
mod gl;
pub mod ipc;
pub mod pixels;
pub mod variables;

use std::{
    collections::{HashMap, VecDeque},
    ffi::{c_char, c_void, CStr, CString},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicI16, AtomicU32, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use ffi::*;
use pixels::PixelFormat;
use variables::Variables;

/// Request executed on the core thread (even while paused) to save or load a
/// libretro savestate file.
#[derive(Clone, Debug)]
pub enum StateRequest {
    Save { slot: u8, path: PathBuf },
    Load { slot: u8, path: PathBuf },
}

/// Outcome of a [`StateRequest`], polled by the plugin on `on_tick`.
#[derive(Clone, Debug)]
pub struct StateOutcome {
    pub slot: u8,
    pub is_save: bool,
    pub ok: bool,
    pub message: String,
}

/// Live shader-compilation / core-loading progress shown at the bottom of the
/// emulation screen (both in-game TV and Fullscreen views).
#[derive(Default, Clone, Debug, PartialEq)]
pub struct ShaderProgress {
    pub active: bool,
    /// `0.0..=1.0` for determinate progress; `< 0.0` for an animated sweep.
    pub fraction: f32,
    pub label: String,
}

/// What the plugin and the running core share.
#[derive(Default)]
pub struct Shared {
    pub frame: Mutex<Frame>,
    /// Interleaved stereo at [`Shared::sample_rate`].
    pub audio: Mutex<VecDeque<i16>>,
    pub sample_rate: Mutex<f64>,
    /// Pads 0 and 1: libretro joypad bits (`RETRO_DEVICE_ID_JOYPAD_*`).
    pub buttons: [AtomicU32; 2],
    /// Pads 0 and 1: left x, left y, right x, right y.
    pub sticks: [[AtomicI16; 4]; 2],
    /// When true, the core thread halts stepping `retro_run` and silences audio.
    pub paused: AtomicBool,
    /// Pending save/load state request for the core thread.
    pub state_req: Mutex<Option<StateRequest>>,
    /// Completed save/load state outcome for the plugin to report.
    pub state_outcome: Mutex<Option<StateOutcome>>,
    /// Live shader / boot loading indicator for the bottom progress bar.
    pub shader_progress: Mutex<ShaderProgress>,
    pub status: Mutex<Status>,
}

#[derive(Default, Clone)]
pub struct Frame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Width over height to show it at (the core's, not the pixels').
    pub aspect: f32,
    /// Counts frames: the plugin uploads when it changes.
    pub seq: u64,
}

#[derive(Default, Clone, Debug, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Loading,
    Running { core: String, fps: f64 },
    Failed(String),
    Stopped,
}

/// Where a session finds and keeps things.
#[derive(Clone, Debug)]
pub struct Paths {
    pub core: PathBuf,
    pub game: PathBuf,
    /// BIOS and firmware.
    pub system: PathBuf,
    pub saves: PathBuf,
    /// Core option overrides, `key=value` a line (see [`variables`]).
    pub options: Option<PathBuf>,
    /// Built-in default core options applied before `options` file overrides.
    pub default_options: Vec<(String, String)>,
    /// Optional libretro device ID for controller port 0 (defaults to `RETRO_DEVICE_JOYPAD = 1`).
    pub port0_device: Option<u32>,
}

struct HwConfig {
    core_profile: bool,
    version_major: u32,
    version_minor: u32,
    depth: bool,
    stencil: bool,
    bottom_left_origin: bool,
    context_reset: Option<HwContextResetFn>,
    context_destroy: Option<HwContextResetFn>,
}

/// At most a quarter second of sound waits: past that the oldest goes.
const AUDIO_CAP_SECONDS: f64 = 0.40;

struct State {
    shared: Arc<Shared>,
    format: PixelFormat,
    variables: Variables,
    system_dir: CString,
    save_dir: CString,
    aspect: f32,
    fps: f64,
    sample_rate: f64,
    rgba: Vec<u8>,
    seq: u64,
    hw: Option<HwConfig>,
    gl: Option<gl::GlContext>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.lock().ok()?.as_mut().map(f)
}

#[cfg(windows)]
unsafe extern "system" {
    fn SetUnhandledExceptionFilter(filter: *mut c_void) -> *mut c_void;
}

/// Snapshot and restore the process-wide Windows unhandled-exception filter.
/// Heavy libretro cores (Flycast, PCSX2) may overwrite it during init/load,
/// which would otherwise silence VIbe's `crashes.log` reporter and title SEH.
#[cfg(windows)]
fn save_uef() -> *mut c_void {
    unsafe {
        let prev = SetUnhandledExceptionFilter(std::ptr::null_mut());
        if !prev.is_null() {
            SetUnhandledExceptionFilter(prev);
        }
        prev
    }
}

#[cfg(windows)]
fn restore_uef(saved: *mut c_void) {
    if !saved.is_null() {
        unsafe {
            SetUnhandledExceptionFilter(saved);
        }
    }
}

#[cfg(not(windows))]
fn save_uef() -> *mut c_void {
    std::ptr::null_mut()
}

#[cfg(not(windows))]
fn restore_uef(_saved: *mut c_void) {}

/// A running core: dropping it (or [`Session::stop`]) saves and unloads.
pub struct Session {
    stop: Arc<AtomicBool>,
    child_pid: u32,
    thread: Option<JoinHandle<()>>,
    pub shared: Arc<Shared>,
}

impl Session {
    /// Loads the core and the game on a new thread and runs it. Fails at once
    /// only when a session is already running; the rest is in
    /// [`Shared::status`].
    pub fn start(paths: Paths, shared: Arc<Shared>) -> Result<Session, String> {
        {
            let mut s = STATE.lock().map_err(|_| "state poisoned")?;
            if s.is_some() {
                return Err("an emulator is already running".into());
            }
            let cstr = |p: &Path| CString::new(p.to_string_lossy().as_bytes()).unwrap_or_default();
            let variables = Variables::with_defaults_and_file(&paths.default_options, paths.options.as_deref());
            *s = Some(State {
                shared: shared.clone(),
                format: PixelFormat::Rgb1555,
                variables,
                system_dir: cstr(&paths.system),
                save_dir: cstr(&paths.saves),
                aspect: 4.0 / 3.0,
                fps: 60.0,
                sample_rate: 44100.0,
                rgba: Vec::new(),
                seq: 0,
                hw: None,
                gl: None,
            });
        }
        *shared.status.lock().unwrap() = Status::Loading;
        *shared.shader_progress.lock().unwrap() = ShaderProgress {
            active: true,
            fraction: -1.0,
            label: "Loading Core & Shaders...".into(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (stop, shared) = (stop.clone(), shared.clone());
            std::thread::Builder::new()
                .name("vibestation5-core".into())
                .spawn(move || {
                    let result = run(&paths, &stop);
                    *shared.status.lock().unwrap() = match result {
                        Ok(()) => Status::Stopped,
                        Err(e) => Status::Failed(e),
                    };
                    *STATE.lock().unwrap() = None;
                })
                .map_err(|e| {
                    *STATE.lock().unwrap() = None;
                    e.to_string()
                })?
        };
        Ok(Session { stop, child_pid: 0, thread: Some(thread), shared })
    }

    /// Launches the core inside an isolated `vs5-host.exe` child process over
    /// shared memory so cores with aggressive VEH/`VirtualProtect` hooks cannot
    /// collide with the host game's own exception handlers.
    #[cfg(windows)]
    pub fn start_isolated(paths: Paths, shared: Arc<Shared>, host_exe: &Path) -> Result<Session, String> {
        ipc::start_isolated(paths, shared, host_exe)
    }

    /// Launches a standalone external emulator executable (e.g. `eden-cli.exe`)
    /// inside `vs5-host.exe` so WGC/D3D11 runs outside the base title's hooked DXGI.
    #[cfg(windows)]
    pub fn start_external_isolated(
        exe: PathBuf,
        game: PathBuf,
        core_name: String,
        shared: Arc<Shared>,
        host_exe: &Path,
    ) -> Result<Session, String> {
        ipc::start_external_isolated(exe, game, core_name, shared, host_exe)
    }

    /// Launches a standalone external emulator executable (e.g. `eden-cli.exe`)
    /// in a child process and captures its window frames into `shared`.
    #[cfg(windows)]
    pub fn start_external(exe: PathBuf, game: PathBuf, core_name: String, shared: Arc<Shared>) -> Result<Session, String> {
        external::start_external(exe, game, core_name, shared)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        #[cfg(windows)]
        if self.child_pid != 0 {
            external::terminate_child(self.child_pid);
            self.child_pid = 0;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Loaded {
    api: Api,
    /// The game's bytes, kept while the core holds them.
    _data: Vec<u8>,
    _path: CString,
}

/// Keeps loaded core DLLs resident for the lifetime of the process so heavy
/// C++ cores (like `dolphin_libretro.dll`) never deadlock in `DllMain`
/// `DLL_PROCESS_DETACH` during `FreeLibrary` when exiting to the console.
fn load_core_api(path: &Path) -> Result<Api, String> {
    static CORES: OnceLock<Mutex<HashMap<PathBuf, &'static libloading::Library>>> = OnceLock::new();
    let mut map = CORES.get_or_init(|| Mutex::new(HashMap::new())).lock().map_err(|_| "core map poisoned")?;
    if let Some(&lib) = map.get(path) {
        // SAFETY: `lib` is a previously verified libretro core DLL kept leaked for `'static`.
        return unsafe { Api::load(lib) };
    }
    // SAFETY: a libretro core is a plain DLL; loading it runs its DllMain.
    let lib = unsafe { libloading::Library::new(path) }.map_err(|e| format!("could not load {}: {e}", path.display()))?;
    let leaked: &'static libloading::Library = Box::leak(Box::new(lib));
    // SAFETY: the symbols are libretro's, with the signatures of libretro.h.
    let api = unsafe { Api::load(leaked) }?;
    map.insert(path.to_path_buf(), leaked);
    Ok(api)
}

fn run(paths: &Paths, stop: &AtomicBool) -> Result<(), String> {
    let saved_uef = save_uef();
    let api = load_core_api(&paths.core)?;
    let trace = std::env::var_os("VS5_RETRO_TRACE").is_some();
    // SAFETY: libretro's start-up order: environment first, then init.
    unsafe {
        if (api.api_version)() != RETRO_API_VERSION {
            return Err("the core is for another libretro API version".into());
        }
        (api.set_environment)(environment);
        if trace {
            eprintln!("[vs5-retro] calling init...");
        }
        (api.init)();
        if trace {
            eprintln!("[vs5-retro] init returned");
        }
        (api.set_video_refresh)(video_refresh);
        (api.set_audio_sample)(audio_sample);
        (api.set_audio_sample_batch)(audio_sample_batch);
        (api.set_input_poll)(input_poll);
        (api.set_input_state)(input_state);
    }
    restore_uef(saved_uef);
    let mut info = SystemInfo::default();
    // SAFETY: fills the struct with pointers to the core's static strings.
    unsafe { (api.get_system_info)(&mut info) };
    let core_name = unsafe { opt_str(info.library_name) }.unwrap_or("core").to_string();
    if trace {
        eprintln!("[vs5-retro] core={core_name} need_fullpath={}", info.need_fullpath);
    }

    let path = CString::new(paths.game.to_string_lossy().as_bytes()).map_err(|_| "the game's path has a NUL")?;
    let data = if info.need_fullpath { Vec::new() } else { std::fs::read(&paths.game).map_err(|e| format!("could not read the game: {e}"))? };
    let game = GameInfo {
        path: path.as_ptr(),
        data: if data.is_empty() { std::ptr::null() } else { data.as_ptr().cast() },
        size: data.len(),
        meta: std::ptr::null(),
    };
    if trace {
        eprintln!("[vs5-retro] calling load_game (data_len={})...", data.len());
    }
    // SAFETY: game points at `path` and `data`, which live in `Loaded`.
    let loaded_ok = unsafe { (api.load_game)(&game) };
    if trace {
        eprintln!("[vs5-retro] load_game -> {loaded_ok}");
    }
    restore_uef(saved_uef);
    if !loaded_ok {
        unsafe { (api.deinit)() };
        restore_uef(saved_uef);
        return Err(format!("{core_name} could not open this game (a BIOS file may be missing)"));
    }
    let loaded = Loaded { api, _data: data, _path: path };
    let api = &loaded.api;
    let mut av = AvInfo::default();
    // SAFETY: plain fill.
    unsafe { (api.get_system_av_info)(&mut av) };
    apply_av(&av);

    // If the core requested OpenGL HW_RENDER during load_game, spin up our
    // isolated offscreen WGL context + FBO on this core thread and notify it.
    let hw_reset = with_state(|s| {
        s.hw.as_ref().map(|h| (h.core_profile, h.version_major, h.version_minor, h.depth, h.stencil, h.context_reset))
    })
    .flatten();
    if let Some((core_profile, maj, min, depth, stencil, reset_fn)) = hw_reset {
        let mut ctx = gl::GlContext::new(core_profile, maj, min, depth, stencil).map_err(|e| {
            unsafe {
                (api.unload_game)();
                (api.deinit)();
            }
            format!("{core_name} OpenGL init failed: {e}")
        })?;
        let fbo_w = av.geometry.max_width.max(av.geometry.base_width).max(640);
        let fbo_h = av.geometry.max_height.max(av.geometry.base_height).max(480);
        let _ = ctx.ensure_size(fbo_w, fbo_h);
        with_state(|s| s.gl = Some(ctx));
        if let Some(reset) = reset_fn {
            // SAFETY: GL context is current on this thread and STATE lock is NOT held.
            unsafe { reset() };
            restore_uef(saved_uef);
        }
    }

    let port0 = paths.port0_device.unwrap_or(RETRO_DEVICE_JOYPAD);
    // SAFETY: plain calls into the loaded core.
    unsafe {
        (api.set_controller_port_device)(0, port0);
        (api.set_controller_port_device)(1, RETRO_DEVICE_JOYPAD);
    }
    let sram = paths.saves.join(format!("{}.srm", paths.game.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default()));
    load_sram(api, &sram);
    let mut sram_copy = sram_bytes(api);

    let fps = with_state(|s| s.fps).unwrap_or(60.0);
    if let Some(shared) = with_state(|s| s.shared.clone()) {
        *shared.status.lock().unwrap() = Status::Running { core: core_name, fps };
    }

    let mut next = Instant::now();
    let mut last_save = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if let Some(req) = with_state(|s| s.shared.state_req.lock().unwrap().take()).flatten() {
            let outcome = handle_state_request(api, req);
            with_state(|s| {
                *s.shared.state_outcome.lock().unwrap() = Some(outcome);
            });
            next = Instant::now();
        }
        if with_state(|s| s.shared.paused.load(Ordering::Acquire)).unwrap_or(false) {
            with_state(|s| s.shared.audio.lock().unwrap().clear());
            std::thread::sleep(Duration::from_millis(16));
            next = Instant::now();
            continue;
        }
        // SAFETY: one frame of the loaded core, on its thread.
        unsafe { (api.run)() };
        let fps = with_state(|s| s.fps).unwrap_or(60.0);
        let safe_fps = if fps.is_finite() && fps > 0.0 { fps.clamp(1.0, 240.0) } else { 60.0 };
        let period = Duration::from_secs_f64(1.0 / safe_fps);
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else if now - next > period * 4 {
            next = now; // far behind (a load, a stall): do not race to catch up
        }
        if last_save.elapsed() > Duration::from_secs(30) {
            last_save = Instant::now();
            let now_bytes = sram_bytes(api);
            if now_bytes != sram_copy {
                save_sram(&sram, &now_bytes);
                sram_copy = now_bytes;
            }
        }
    }
    let bytes = sram_bytes(api);
    if !bytes.is_empty() {
        save_sram(&sram, &bytes);
    }
    let hw_destroy = with_state(|s| s.hw.as_ref().and_then(|h| h.context_destroy)).flatten();
    let trace = std::env::var_os("VS5_RETRO_TRACE").is_some();
    // SAFETY: tear down the GL-side resources via context_destroy while the game
    // and GL context are still alive, then unload_game and deinit. Calling
    // context_destroy *after* unload_game deadlocks LRPS2/PCSX2's MTGS thread.
    unsafe {
        if trace {
            eprintln!("[vs5-retro] calling hw_destroy={}...", hw_destroy.is_some());
        }
        if let Some(destroy) = hw_destroy {
            destroy();
        }
        if trace {
            eprintln!("[vs5-retro] hw_destroy returned; calling unload_game...");
        }
        (api.unload_game)();
        if trace {
            eprintln!("[vs5-retro] unload_game returned; calling deinit...");
        }
        (api.deinit)();
        if trace {
            eprintln!("[vs5-retro] deinit returned; dropping GL context...");
        }
    }
    with_state(|s| {
        s.gl = None;
        s.hw = None;
    });
    if trace {
        eprintln!("[vs5-retro] GL context dropped.");
    }
    drop(loaded);
    Ok(())
}

fn apply_av(av: &AvInfo) {
    with_state(|s| {
        if av.timing.fps.is_finite() && av.timing.fps > 0.0 {
            s.fps = av.timing.fps;
        }
        if av.timing.sample_rate.is_finite() && av.timing.sample_rate > 0.0 {
            s.sample_rate = av.timing.sample_rate;
            *s.shared.sample_rate.lock().unwrap() = av.timing.sample_rate;
        }
        s.aspect = if av.geometry.aspect_ratio > 0.0 {
            av.geometry.aspect_ratio
        } else if av.geometry.base_height > 0 {
            av.geometry.base_width as f32 / av.geometry.base_height as f32
        } else {
            4.0 / 3.0
        };
    });
}

fn sram_bytes(api: &Api) -> Vec<u8> {
    // SAFETY: the core's own save memory, read while it is loaded.
    unsafe {
        let size = (api.get_memory_size)(RETRO_MEMORY_SAVE_RAM);
        let data = (api.get_memory_data)(RETRO_MEMORY_SAVE_RAM) as *const u8;
        if size == 0 || data.is_null() {
            return Vec::new();
        }
        std::slice::from_raw_parts(data, size).to_vec()
    }
}

fn load_sram(api: &Api, file: &Path) {
    let Ok(bytes) = std::fs::read(file) else { return };
    // SAFETY: as above; written only within the core's own size.
    unsafe {
        let size = (api.get_memory_size)(RETRO_MEMORY_SAVE_RAM);
        let data = (api.get_memory_data)(RETRO_MEMORY_SAVE_RAM) as *mut u8;
        if size > 0 && !data.is_null() {
            let n = size.min(bytes.len());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, n);
        }
    }
}

fn save_sram(file: &Path, bytes: &[u8]) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = file.with_extension("srm.tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, file);
    }
}

unsafe fn opt_str<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        None
    } else {
        CStr::from_ptr(p).to_str().ok()
    }
}

unsafe extern "C" fn environment(cmd: u32, data: *mut c_void) -> bool {
    let r = std::panic::catch_unwind(|| environment_inner(cmd, data));
    r.unwrap_or(false)
}

unsafe fn environment_inner(cmd: u32, data: *mut c_void) -> bool {
    let trace = std::env::var_os("VS5_RETRO_TRACE").is_some();
    let res = match cmd {
        RETRO_ENVIRONMENT_GET_CAN_DUPE => {
            if !data.is_null() {
                *(data as *mut bool) = true;
            }
            true
        }
        RETRO_ENVIRONMENT_SET_PIXEL_FORMAT => {
            let Some(f) = PixelFormat::from_raw(*(data as *const u32)) else { return false };
            with_state(|s| s.format = f).is_some()
        }
        RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY | RETRO_ENVIRONMENT_GET_CORE_ASSETS_DIRECTORY => {
            with_state(|s| *(data as *mut *const c_char) = s.system_dir.as_ptr()).is_some()
        }
        RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY => with_state(|s| *(data as *mut *const c_char) = s.save_dir.as_ptr()).is_some(),
        RETRO_ENVIRONMENT_SET_VARIABLES => {
            let mut p = data as *const Variable;
            let mut list = Vec::new();
            while !p.is_null() && !(*p).key.is_null() {
                if let (Some(k), Some(v)) = (opt_str((*p).key), opt_str((*p).value)) {
                    if trace {
                        eprintln!("[vs5-retro var] {k} = {v}");
                    }
                    list.push((k.to_string(), v.to_string()));
                }
                p = p.add(1);
            }
            with_state(|s| s.variables.declare(&list)).is_some()
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            let v = data as *mut Variable;
            if v.is_null() || (*v).key.is_null() {
                return false;
            }
            let Some(key) = opt_str((*v).key) else { return false };
            with_state(|s| match s.variables.get(key) {
                Some(value) => {
                    (*v).value = value.as_ptr();
                    true
                }
                None => false,
            })
            .unwrap_or(false)
        }
        RETRO_ENVIRONMENT_SET_VARIABLE => {
            let v = data as *const Variable;
            if v.is_null() {
                return true; // asked whether it is supported
            }
            match (opt_str((*v).key), opt_str((*v).value)) {
                (Some(k), Some(val)) => with_state(|s| s.variables.set(k, val)).unwrap_or(false),
                _ => false,
            }
        }
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
            if !data.is_null() {
                *(data as *mut bool) = false;
            }
            true
        }
        RETRO_ENVIRONMENT_SET_GEOMETRY => {
            let g = &*(data as *const Geometry);
            with_state(|s| {
                s.aspect = if g.aspect_ratio > 0.0 { g.aspect_ratio } else if g.base_height > 0 { g.base_width as f32 / g.base_height as f32 } else { s.aspect };
            })
            .is_some()
        }
        RETRO_ENVIRONMENT_SET_SYSTEM_AV_INFO => {
            apply_av(&*(data as *const AvInfo));
            true
        }
        RETRO_ENVIRONMENT_GET_INPUT_BITMASKS => true,
        RETRO_ENVIRONMENT_GET_LANGUAGE => {
            if !data.is_null() {
                *(data as *mut u32) = 0; // English
            }
            true
        }
        RETRO_ENVIRONMENT_GET_AUDIO_VIDEO_ENABLE => {
            if !data.is_null() {
                *(data as *mut i32) = 3; // video and audio
            }
            true
        }
        RETRO_ENVIRONMENT_GET_FASTFORWARDING => {
            if !data.is_null() {
                *(data as *mut bool) = false;
            }
            true
        }
        RETRO_ENVIRONMENT_SET_MESSAGE | RETRO_ENVIRONMENT_SET_SUPPORT_NO_GAME => true,
        // RETRO_ENVIRONMENT_GET_LOG_INTERFACE (27): always provide a valid callback
        // because cores like Flycast invoke it without checking for NULL.
        27 => {
            if !data.is_null() {
                let cb = if trace { trace_log_cb as *const () as usize } else { noop_log_cb as *const () as usize };
                *(data as *mut usize) = cb;
            }
            true
        }
        // RETRO_ENVIRONMENT_SET_HW_SHARED_CONTEXT (44 or 44 | EXPERIMENTAL):
        // Our offscreen WGL context is dedicated to this core and isolated from the base title's DX12.
        44 | 0x1002C => true,
        RETRO_ENVIRONMENT_GET_PREFERRED_HW_RENDER => {
            if !data.is_null() {
                *(data as *mut u32) = RETRO_HW_CONTEXT_OPENGL_CORE;
            }
            true
        }
        RETRO_ENVIRONMENT_SET_HW_RENDER => {
            if data.is_null() {
                return false;
            }
            let cb = &mut *(data as *mut HwRenderCallback);
            if trace {
                eprintln!(
                    "[vs5-retro hw] req type={} ver={}.{} depth={} stencil={} blo={}",
                    cb.context_type, cb.version_major, cb.version_minor, cb.depth, cb.stencil, cb.bottom_left_origin
                );
            }
            if cb.context_type != RETRO_HW_CONTEXT_OPENGL && cb.context_type != RETRO_HW_CONTEXT_OPENGL_CORE {
                return false;
            }
            cb.get_current_framebuffer = Some(hw_get_current_framebuffer);
            cb.get_proc_address = Some(hw_get_proc_address);
            let cfg = HwConfig {
                core_profile: cb.context_type == RETRO_HW_CONTEXT_OPENGL_CORE,
                version_major: cb.version_major,
                version_minor: cb.version_minor,
                depth: cb.depth,
                stencil: cb.stencil,
                bottom_left_origin: cb.bottom_left_origin,
                context_reset: cb.context_reset,
                context_destroy: cb.context_destroy,
            };
            with_state(|s| s.hw = Some(cfg)).is_some()
        }
        // Unsupported: cores fall back to SET_VARIABLES.
        RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION => false,
        _ => false,
    };
    if trace {
        eprintln!("[vs5-retro env] cmd={} ({:#x}) -> {}", cmd & 0xFFFF, cmd, res);
    }
    res
}

unsafe extern "C" fn trace_log_cb(level: u32, fmt: *const c_char, _a1: usize, _a2: usize) {
    if let Some(s) = opt_str(fmt) {
        eprint!("[vs5-retro log {level}] {s}");
    }
}

unsafe extern "C" fn noop_log_cb(_level: u32, _fmt: *const c_char) {}

unsafe extern "C" fn hw_get_current_framebuffer() -> usize {
    with_state(|s| s.gl.as_ref().map(|g| g.fbo_id()).unwrap_or(0)).unwrap_or(0)
}

unsafe extern "C" fn hw_get_proc_address(sym: *const c_char) -> *const c_void {
    let p = with_state(|s| s.gl.as_ref().map(|g| g.proc_address(sym)).unwrap_or(std::ptr::null())).unwrap_or(std::ptr::null());
    if p.is_null() && std::env::var_os("VS5_RETRO_TRACE").is_some() {
        eprintln!("[vs5-retro hw] missing proc {:?}", opt_str(sym));
    }
    p
}

unsafe extern "C" fn video_refresh(data: *const c_void, width: u32, height: u32, pitch: usize) {
    if data.is_null() || width == 0 || height == 0 {
        return; // duplicated frame
    }
    let _ = std::panic::catch_unwind(|| {
        with_state(|s| {
            if data as usize == usize::MAX {
                let bottom_left = s.hw.as_ref().map(|h| h.bottom_left_origin).unwrap_or(true);
                let Some(gl) = s.gl.as_mut() else { return };
                let _ = gl.ensure_size(width, height);
                if !gl.read_rgba(width, height, bottom_left, &mut s.rgba) {
                    return;
                }
            } else {
                let src = std::slice::from_raw_parts(data as *const u8, pitch * (height as usize - 1) + width as usize * s.format.bytes());
                pixels::to_rgba(s.format, src, width, height, pitch, &mut s.rgba);
            }
            s.seq += 1;
            let mut f = s.shared.frame.lock().unwrap();
            std::mem::swap(&mut f.rgba, &mut s.rgba);
            f.width = width;
            f.height = height;
            f.aspect = s.aspect;
            f.seq = s.seq;
            if s.seq == 1 {
                s.shared.shader_progress.lock().unwrap().active = false;
            }
        });
    });
}

fn push_audio(samples: &[i16]) {
    with_state(|s| {
        let cap = (s.sample_rate * AUDIO_CAP_SECONDS) as usize * 2;
        let mut q = s.shared.audio.lock().unwrap();
        q.extend(samples.iter().copied());
        if q.len() > cap {
            let excess = q.len() - cap;
            q.drain(..excess + excess % 2);
        }
    });
}

unsafe extern "C" fn audio_sample(left: i16, right: i16) {
    push_audio(&[left, right]);
}

unsafe extern "C" fn audio_sample_batch(data: *const i16, frames: usize) -> usize {
    if !data.is_null() && frames > 0 {
        push_audio(std::slice::from_raw_parts(data, frames * 2));
    }
    frames
}

unsafe extern "C" fn input_poll() {}

unsafe extern "C" fn input_state(port: u32, device: u32, index: u32, id: u32) -> i16 {
    let port = port as usize;
    if port > 1 {
        return 0;
    }
    with_state(|s| match device & RETRO_DEVICE_MASK {
        RETRO_DEVICE_JOYPAD => {
            let bits = s.shared.buttons[port].load(Ordering::Relaxed);
            if id == RETRO_DEVICE_ID_JOYPAD_MASK {
                (bits & 0xFFFF) as i16
            } else if id < 16 {
                ((bits >> id) & 1) as i16
            } else {
                0
            }
        }
        RETRO_DEVICE_ANALOG if index < 2 && id < 2 => s.shared.sticks[port][(index * 2 + id) as usize].load(Ordering::Relaxed),
        _ => 0,
    })
    .unwrap_or(0)
}

fn handle_state_request(api: &Api, req: StateRequest) -> StateOutcome {
    match req {
        StateRequest::Save { slot, path } => {
            let (Some(size_fn), Some(ser_fn)) = (api.serialize_size, api.serialize) else {
                return StateOutcome {
                    slot,
                    is_save: true,
                    ok: false,
                    message: "This core does not support save states".into(),
                };
            };
            // SAFETY: called on the core thread while the game is loaded.
            let size = unsafe { size_fn() };
            if size == 0 {
                return StateOutcome {
                    slot,
                    is_save: true,
                    ok: false,
                    message: "This core does not support save states".into(),
                };
            }
            let mut buf = vec![0u8; size];
            // SAFETY: `buf` has `size` writable bytes and is valid for the call.
            let ok = unsafe { ser_fn(buf.as_mut_ptr().cast(), size) };
            if !ok {
                return StateOutcome {
                    slot,
                    is_save: true,
                    ok: false,
                    message: format!("Could not save Slot {slot}"),
                };
            }
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let tmp = path.with_extension("state.tmp");
            if let Err(e) = std::fs::write(&tmp, &buf).and_then(|()| std::fs::rename(&tmp, &path)) {
                let _ = std::fs::remove_file(&tmp);
                return StateOutcome {
                    slot,
                    is_save: true,
                    ok: false,
                    message: format!("Save failed: {e}"),
                };
            }
            StateOutcome {
                slot,
                is_save: true,
                ok: true,
                message: format!("Saved Slot {slot}"),
            }
        }
        StateRequest::Load { slot, path } => {
            let Some(unser_fn) = api.unserialize else {
                return StateOutcome {
                    slot,
                    is_save: false,
                    ok: false,
                    message: "This core does not support save states".into(),
                };
            };
            let bytes = match std::fs::read(&path) {
                Ok(b) if !b.is_empty() => b,
                _ => {
                    return StateOutcome {
                        slot,
                        is_save: false,
                        ok: false,
                        message: format!("Slot {slot} is empty"),
                    };
                }
            };
            // SAFETY: called on the core thread while the game is loaded.
            let ok = unsafe { unser_fn(bytes.as_ptr().cast(), bytes.len()) };
            if !ok {
                return StateOutcome {
                    slot,
                    is_save: false,
                    ok: false,
                    message: format!("Could not load Slot {slot}"),
                };
            }
            // Step one silent frame so the framebuffer immediately reflects the
            // loaded state behind the pause menu, then clear any residual audio.
            unsafe { (api.run)() };
            with_state(|s| s.shared.audio.lock().unwrap().clear());
            StateOutcome {
                slot,
                is_save: false,
                ok: true,
                message: format!("Loaded Slot {slot}"),
            }
        }
    }
}

#[cfg(test)]
mod dolphin_diag {
    //! Run by hand, against installed emulators and your own games.
    use super::*;

    /// VS5_ROOT: an installed `VIbeStation5` folder.
    fn vs5_root() -> PathBuf {
        std::env::var_os("VS5_ROOT").expect("set VS5_ROOT to a VIbeStation5 folder").into()
    }

    /// VS5_GAME: the game to run.
    fn probe_game() -> PathBuf {
        std::env::var_os("VS5_GAME").expect("set VS5_GAME to a game file").into()
    }

    fn built_host() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release/vs5-host.exe")
    }

    #[test]
    #[ignore]
    fn probe_dolphin_launch() {
        let core = vs5_root().join(r"cores\dolphin_libretro.dll");
        let roms = vs5_root().join(r"roms\gc");
        let game = std::fs::read_dir(&roms)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.is_file())
            .expect("no gc rom found");
        eprintln!("[probe] launching {}", game.display());
        let shared = Arc::new(Shared::default());
        let paths = Paths {
            core,
            game,
            system: vs5_root().join(r"system"),
            saves: vs5_root().join(r"saves\gc"),
            options: None,
            default_options: vec![
                ("dolphin_renderer".into(), "Hardware".into()),
                ("dolphin_cpu_core".into(), "1".into()),
                ("dolphin_main_cpu_thread".into(), "enabled".into()),
                ("dolphin_fastmem".into(), "enabled".into()),
                ("dolphin_fastmem_arena".into(), "enabled".into()),
                ("dolphin_efb_scale".into(), "1".into()),
                ("dolphin_shader_compilation_mode".into(), "2".into()),
                ("dolphin_fast_disc_speed".into(), "enabled".into()),
                ("dolphin_call_back_audio_method".into(), "1".into()),
                ("dolphin_dsp_hle".into(), "enabled".into()),
                ("dolphin_immediate_xfb".into(), "enabled".into()),
            ],
            port0_device: None,
        };
        let mut session = Session::start(paths, shared.clone()).unwrap();
        for tick in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            let st = shared.status.lock().unwrap().clone();
            let f = shared.frame.lock().unwrap();
            eprintln!("[probe] tick={tick} status={st:?} frame={}x{} seq={}", f.width, f.height, f.seq);
            if matches!(st, Status::Failed(_) | Status::Stopped) || f.seq >= 5 {
                break;
            }
        }
        session.stop();
    }

    #[test]
    #[ignore]
    fn probe_ps2_launch() {
        let core = vs5_root().join(r"cores\pcsx2_libretro.dll");
        let roms = vs5_root().join(r"roms\ps2");
        let game = std::fs::read_dir(&roms)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.is_file() && p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("iso")).unwrap_or(false))
            .expect("no ps2 rom found");
        eprintln!("[ps2-probe] launching {}", game.display());
        let shared = Arc::new(Shared::default());
        let paths = Paths {
            core,
            game,
            system: vs5_root().join(r"system"),
            saves: vs5_root().join(r"saves\ps2"),
            options: None,
            default_options: vec![
                ("pcsx2_renderer".into(), "OpenGL".into()),
                ("pcsx2_upscale_multiplier".into(), "1x (Native)".into()),
                ("pcsx2_fastboot".into(), "enabled".into()),
                ("pcsx2_fastcdvd".into(), "enabled".into()),
                ("pcsx2_fastmem".into(), "enabled".into()),
                ("pcsx2_mtvu".into(), "enabled".into()),
                ("pcsx2_instant_vu1".into(), "enabled".into()),
                ("pcsx2_enable_hw_hacks".into(), "disabled".into()),
                ("pcsx2_deinterlace_mode".into(), "Automatic".into()),
                ("pcsx2_pcrtc_antiblur".into(), "enabled".into()),
                ("pcsx2_blending_accuracy".into(), "Medium".into()),
                ("pcsx2_hw_download_mode".into(), "Accurate".into()),
                ("pcsx2_anisotropic_filtering".into(), "4x".into()),
            ],
            port0_device: None,
        };
        let mut session = Session::start(paths, shared.clone()).unwrap();
        for tick in 0..80 {
            std::thread::sleep(Duration::from_millis(50));
            let st = shared.status.lock().unwrap().clone();
            let f = shared.frame.lock().unwrap();
            eprintln!("[ps2-probe] tick={tick} status={st:?} frame={}x{} seq={}", f.width, f.height, f.seq);
            if matches!(st, Status::Failed(_) | Status::Stopped) || f.seq >= 10 {
                break;
            }
        }
        let t0 = Instant::now();
        eprintln!("[ps2-probe] calling session.stop()...");
        session.stop();
        eprintln!("[ps2-probe] session.stop() returned in {:?}", t0.elapsed());
    }

    #[test]
    #[ignore]
    fn probe_dc_launch() {
        let core = vs5_root().join(r"cores\flycast_libretro.dll");
        let roms = vs5_root().join(r"roms\dc");
        let mut game = None;
        for entry in std::fs::read_dir(&roms).unwrap().flatten() {
            let p = entry.path();
            if p.is_dir() {
                for sub in std::fs::read_dir(&p).unwrap().flatten() {
                    let sp = sub.path();
                    if matches!(sp.extension().and_then(|e| e.to_str()).map(|s| s.to_lowercase()).as_deref(), Some("gdi" | "cue" | "chd" | "cdi")) {
                        game = Some(sp);
                        break;
                    }
                }
            } else if matches!(p.extension().and_then(|e| e.to_str()).map(|s| s.to_lowercase()).as_deref(), Some("gdi" | "cue" | "chd" | "cdi")) {
                game = Some(p);
            }
            if game.is_some() { break; }
        }
        let game = game.expect("no dc rom found");
        eprintln!("[dc-probe] launching {}", game.display());
        let shared = Arc::new(Shared::default());
        let paths = Paths {
            core,
            game,
            system: vs5_root().join(r"system"),
            saves: vs5_root().join(r"saves\dc"),
            options: None,
            default_options: vec![
                ("reicast_internal_resolution".into(), "640x480".into()),
                ("reicast_cable_type".into(), "VGA (RGB)".into()),
                ("reicast_alpha_sorting".into(), "per-triangle (normal)".into()),
                ("reicast_anisotropic_filtering".into(), "4".into()),
                ("reicast_threaded_rendering".into(), "enabled".into()),
                ("reicast_vblank_pacing".into(), "enabled".into()),
                ("reicast_boot_to_bios".into(), "disabled".into()),
                ("reicast_widescreen_hack".into(), "disabled".into()),
            ],
            port0_device: None,
        };
        let mut session = Session::start(paths, shared.clone()).unwrap();
        let mut first_frame_at: Option<(Instant, u64)> = None;
        let mut total_audio_samples: usize = 0;
        for tick in 0..160 {
            std::thread::sleep(Duration::from_millis(50));
            let st = shared.status.lock().unwrap().clone();
            let (w, h, seq) = {
                let f = shared.frame.lock().unwrap();
                (f.width, f.height, f.seq)
            };
            let sr = *shared.sample_rate.lock().unwrap();
            let drained = {
                let mut a = shared.audio.lock().unwrap();
                let n = a.len();
                a.clear();
                n
            };
            if first_frame_at.is_none() && seq >= 1 {
                first_frame_at = Some((Instant::now(), seq));
            } else if let Some((t0, seq0)) = first_frame_at {
                total_audio_samples += drained;
                let dt = t0.elapsed().as_secs_f64();
                if dt >= 3.0 {
                    eprintln!(
                        "[dc-probe] measured over {dt:.2}s: actual_fps={:.1} (seq {} -> {}), sr={sr}, audio_frames_per_sec={:.1}",
                        (seq - seq0) as f64 / dt,
                        seq0,
                        seq,
                        (total_audio_samples as f64 / 2.0) / dt,
                    );
                    break;
                }
            }
            if tick % 40 == 0 {
                eprintln!("[dc-probe] tick={tick} status={st:?} frame={w}x{h} seq={seq} sr={sr}");
            }
            if matches!(st, Status::Failed(_) | Status::Stopped) {
                break;
            }
        }
        let t0 = Instant::now();
        eprintln!("[dc-probe] calling session.stop()...");
        session.stop();
        eprintln!("[dc-probe] session.stop() returned in {:?}", t0.elapsed());
    }

    #[test]
    #[ignore]
    fn probe_dc_isolated() {
        let host_exe = built_host();
        assert!(host_exe.is_file(), "build vs5-host first");
        let core = vs5_root().join(r"cores\flycast_libretro.dll");
        let game = probe_game();
        let shared = Arc::new(Shared::default());
        let paths = Paths {
            core,
            game,
            system: vs5_root().join(r"system"),
            saves: vs5_root().join(r"saves\dc"),
            options: None,
            default_options: vec![
                ("reicast_internal_resolution".into(), "640x480".into()),
                ("reicast_cable_type".into(), "VGA".into()),
                ("reicast_alpha_sorting".into(), "per-triangle (normal)".into()),
                ("reicast_anisotropic_filtering".into(), "4".into()),
                ("reicast_threaded_rendering".into(), "enabled".into()),
                ("reicast_vblank_pacing".into(), "enabled".into()),
                ("reicast_upnp".into(), "disabled".into()),
                ("reicast_dcnet".into(), "disabled".into()),
                ("reicast_boot_to_bios".into(), "disabled".into()),
                ("reicast_widescreen_hack".into(), "disabled".into()),
            ],
            port0_device: None,
        };
        let mut session = Session::start_isolated(paths, shared.clone(), &host_exe).unwrap();
        let mut first_frame_at: Option<(Instant, u64)> = None;
        let mut total_audio: usize = 0;
        for _ in 0..160 {
            std::thread::sleep(Duration::from_millis(50));
            let st = shared.status.lock().unwrap().clone();
            let (w, h, seq) = {
                let f = shared.frame.lock().unwrap();
                (f.width, f.height, f.seq)
            };
            let sr = *shared.sample_rate.lock().unwrap();
            let drained = {
                let mut a = shared.audio.lock().unwrap();
                let n = a.len();
                a.clear();
                n
            };
            if first_frame_at.is_none() && seq >= 1 {
                first_frame_at = Some((Instant::now(), seq));
            } else if let Some((t0, seq0)) = first_frame_at {
                total_audio += drained;
                let dt = t0.elapsed().as_secs_f64();
                if dt >= 3.0 {
                    eprintln!(
                        "[dc-iso] over {dt:.2}s: {w}x{h} fps={:.1} (seq {} -> {}), sr={sr}, audio_fps={:.1}",
                        (seq - seq0) as f64 / dt,
                        seq0,
                        seq,
                        (total_audio as f64 / 2.0) / dt,
                    );
                    assert!(seq > seq0 + 60, "expected live frames over SHM");
                    assert!(total_audio > 100_000, "expected live stereo audio over SHM");
                    break;
                }
            }
            if matches!(st, Status::Failed(_) | Status::Stopped) {
                panic!("isolated host ended early: {st:?}");
            }
        }
        assert!(first_frame_at.is_some(), "never received a frame from vs5-host");
        let t0 = Instant::now();
        session.stop();
        eprintln!("[dc-iso] session.stop() returned in {:?}", t0.elapsed());
    }

    #[test]
    #[ignore]
    fn probe_lichii_external() {
        let exe = vs5_root().join(r"cores\lichii\eden-cli.exe");
        let game = probe_game();
        let shared = Arc::new(Shared::default());
        let mut session = Session::start_external(exe, game, "Lichii (Eden)".into(), shared.clone()).unwrap();
        let mut max_nonblack = 0usize;
        for tick in 0..240 {
            std::thread::sleep(Duration::from_millis(50));
            let st = shared.status.lock().unwrap().clone();
            let (w, h, seq, nonblack) = {
                let f = shared.frame.lock().unwrap();
                let nb = f.rgba.as_chunks::<4>().0.iter().step_by(64).filter(|p| p[0] > 8 || p[1] > 8 || p[2] > 8).count();
                (f.width, f.height, f.seq, nb)
            };
            max_nonblack = max_nonblack.max(nonblack);
            if tick % 20 == 0 || (nonblack > 20 && tick > 20) {
                eprintln!("[lichii-probe] tick={tick} st={st:?} frame={w}x{h} seq={seq} nonblack_samples={nonblack}");
            }
            if nonblack > 50 {
                break;
            }
            if matches!(st, Status::Failed(_) | Status::Stopped) {
                break;
            }
        }
        let t0 = Instant::now();
        session.stop();
        eprintln!("[lichii-probe] max_nonblack={max_nonblack}, session.stop() in {:?}", t0.elapsed());
    }

    #[test]
    #[ignore]
    fn probe_lichii_isolated() {
        let host_exe = built_host();
        assert!(host_exe.is_file(), "build vs5-host first");
        let exe = vs5_root().join(r"cores\lichii\eden-cli.exe");
        let game = probe_game();
        let shared = Arc::new(Shared::default());
        let mut session = Session::start_external_isolated(exe, game, "Lichii (Eden)".into(), shared.clone(), &host_exe).unwrap();
        let mut got_frames = 0u64;
        for tick in 0..500 {
            std::thread::sleep(Duration::from_millis(50));
            let st = shared.status.lock().unwrap().clone();
            let (w, h, seq, nb) = {
                let f = shared.frame.lock().unwrap();
                let nb = f.rgba.as_chunks::<4>().0.iter().step_by(64).filter(|p| p[0] > 10 || p[1] > 10 || p[2] > 10).count();
                (f.width, f.height, f.seq, nb)
            };
            got_frames = seq;
            if tick % 40 == 0 || (seq > 5 && nb > 50) {
                eprintln!("[lichii-iso] tick={tick} st={st:?} frame={w}x{h} seq={seq} nonblack={nb}");
            }
            if seq > 5 && nb > 50 {
                break;
            }
            if matches!(st, Status::Failed(_) | Status::Stopped) {
                panic!("isolated lichii ended early: {st:?}");
            }
        }
        assert!(got_frames >= 2, "expected live WGC frames over SHM from vs5-host");
        let t0 = Instant::now();
        session.stop();
        eprintln!("[lichii-iso] session.stop() returned in {:?}", t0.elapsed());
    }

    #[test]
    #[ignore]
    fn probe_nes_launch() {
        let core = vs5_root().join(r"cores\mesen_libretro.dll");
        let game = probe_game();
        let shared = Arc::new(Shared::default());
        let paths = Paths {
            core,
            game,
            system: vs5_root().join(r"system"),
            saves: vs5_root().join(r"saves\nes"),
            options: None,
            default_options: vec![],
            port0_device: None,
        };
        let mut session = Session::start(paths, shared.clone()).unwrap();
        for tick in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            let st = shared.status.lock().unwrap().clone();
            let f = shared.frame.lock().unwrap();
            eprintln!("[nes-probe] tick={tick} st={st:?} frame={}x{} seq={}", f.width, f.height, f.seq);
            if matches!(st, Status::Failed(_) | Status::Stopped) || f.seq >= 5 {
                break;
            }
        }
        session.stop();
    }

    #[test]
    #[ignore]
    fn probe_xenia_isolated() {
        std::env::set_var("VS5_RETRO_TRACE", "1");
        let host_exe = built_host();
        assert!(host_exe.is_file(), "build vs5-host first");
        let exe = vs5_root().join(r"cores\xenia\xenia_canary.exe");
        let roms = vs5_root().join(r"roms\xbox360");
        let game = std::fs::read_dir(&roms)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.is_file())
            .expect("no xbox360 rom found");
        eprintln!("[xenia-iso] launching {}", game.display());
        let shared = Arc::new(Shared::default());
        let mut session = Session::start_external_isolated(exe, game, "Xenia Canary".into(), shared.clone(), &host_exe)
            .expect("xenia isolated start failed");
        let mut nonblack = 0usize;
        let mut last_seq = 0u64;
        for i in 0..100 {
            std::thread::sleep(Duration::from_millis(50));
            let st = shared.status.lock().unwrap().clone();
            let (w, h, seq, lit) = {
                let f = shared.frame.lock().unwrap();
                let lit = f.rgba.as_chunks::<4>().0.iter().step_by(257).filter(|p| p[0] > 10 || p[1] > 10 || p[2] > 10).count();
                (f.width, f.height, f.seq, lit)
            };
            if seq != last_seq {
                last_seq = seq;
                if lit > 0 {
                    nonblack += 1;
                }
            }
            if i % 20 == 0 || nonblack == 1 || nonblack == 20 {
                eprintln!("[xenia-iso] tick={i} st={st:?} frame={w}x{h} seq={seq} lit={lit} nonblack={nonblack}");
            }
            if matches!(st, Status::Failed(_) | Status::Stopped) || nonblack >= 20 {
                break;
            }
        }
        let t0 = Instant::now();
        session.stop();
        eprintln!("[xenia-iso] stop in {:?}, total_seq={last_seq}, nonblack={nonblack}", t0.elapsed());
        assert!(nonblack >= 3, "expected live non-black Xenia frames, got seq={last_seq} nonblack={nonblack}");
    }
}
