//! Out-of-process isolated libretro host bridge over Win32 shared memory.
//!
//! Heavy cores that install first-chance Vectored Exception Handlers or
//! `VirtualProtect` loops (like Flycast's SH4/VRAM write-watch) can conflict
//! with VIbe's own GPU write-watch VEHs when loaded directly inside `VIbe.exe`.
//! Running those cores inside a dedicated `vs5-host.exe` child process keeps
//! their VEH chain, OpenGL driver state, and address space 100% isolated while
//! streaming frames, audio, inputs, and save-state commands seamlessly back to
//! `vibestation5.asi`.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::{
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        atomic::{AtomicBool, AtomicI16, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use crate::{Paths, Shared, StateOutcome, StateRequest, Status, AUDIO_CAP_SECONDS};

/// Maximum RGBA8 frame size per ping-pong slot: 1920x1080.
pub const MAX_FRAME_BYTES: usize = 1920 * 1080 * 4;
/// Power-of-two stereo i16 sample ring capacity (~0.74s at 44.1 kHz stereo).
pub const AUDIO_RING_LEN: usize = 65536;
const AUDIO_RING_MASK: usize = AUDIO_RING_LEN - 1;

const STATUS_IDLE: u8 = 0;
const STATUS_LOADING: u8 = 1;
const STATUS_RUNNING: u8 = 2;
const STATUS_STOPPED: u8 = 3;
const STATUS_FAILED: u8 = 4;

const SHM_MAGIC: u64 = 0x5653_3548_4F53_5432; // "VS5HOST2"; change it with the layout

#[repr(C)]
pub struct ShmRegion {
    pub magic: AtomicU64,
    // Host -> Child controls
    pub stop: AtomicBool,
    pub paused: AtomicBool,
    pub buttons: [AtomicU32; 2],
    pub sticks: [[AtomicI16; 4]; 2],

    // Host -> Child savestate request
    pub state_req_seq: AtomicU32,
    pub state_req_is_save: AtomicBool,
    pub state_req_slot: AtomicU8,
    pub state_req_path_len: AtomicU16,
    pub state_req_path: [u8; 512],

    // Child -> Host savestate outcome
    pub state_done_seq: AtomicU32,
    pub state_done_ok: AtomicBool,
    pub state_done_is_save: AtomicBool,
    pub state_done_slot: AtomicU8,
    pub state_done_msg_len: AtomicU16,
    pub state_done_msg: [u8; 160],

    // Child -> Host status
    pub status_kind: AtomicU8,
    pub core_name_len: AtomicU16,
    pub core_name: [u8; 64],
    pub error_msg_len: AtomicU16,
    pub error_msg: [u8; 256],
    pub fps_bits: AtomicU64,
    pub sample_rate_bits: AtomicU64,

    // Child -> Host live shader/loading progress bar
    pub shader_active: AtomicBool,
    pub shader_frac_bits: AtomicU32,
    pub shader_label_len: AtomicU16,
    pub shader_label: [u8; 96],

    // Child -> Host double-buffered video frame
    pub frame_seq: AtomicU64,
    pub frame_active_slot: AtomicU8,
    pub frame_w: [AtomicU32; 2],
    pub frame_h: [AtomicU32; 2],
    pub frame_aspect_bits: [AtomicU32; 2],
    pub frame_len: [AtomicU32; 2],
    pub frame_rgba: [[u8; MAX_FRAME_BYTES]; 2],

    // Child -> Host lock-free SPSC stereo i16 audio ring
    pub audio_write: AtomicU32,
    pub audio_read: AtomicU32,
    pub audio_buf: [i16; AUDIO_RING_LEN],
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::{CloseHandle as WinCloseHandle, HANDLE},
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
    };

    pub const PAGE_READWRITE: u32 = 0x04;
    pub const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;
    pub const INVALID_HANDLE_VALUE: *mut c_void = (-1isize) as *mut c_void;
    pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// RAII Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    /// When dropped (or when the host process exits/crashes), Windows immediately
    /// terminates `vs5-host.exe` and any grandchildren (`eden-cli.exe`).
    pub struct ChildJob(HANDLE);
    unsafe impl Send for ChildJob {}

    impl ChildJob {
        pub fn attach(child: &std::process::Child) -> Option<Self> {
            unsafe {
                let job = CreateJobObjectW(None, None).ok()?;
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
                .is_err()
                {
                    let _ = WinCloseHandle(job);
                    return None;
                }
                let proc_handle = HANDLE(child.as_raw_handle() as isize);
                if AssignProcessToJobObject(job, proc_handle).is_err() {
                    let _ = WinCloseHandle(job);
                    return None;
                }
                Some(Self(job))
            }
        }
    }

    impl Drop for ChildJob {
        fn drop(&mut self) {
            unsafe {
                let _ = WinCloseHandle(self.0);
            }
        }
    }

    unsafe extern "system" {
        pub fn CreateFileMappingW(
            hfile: *mut c_void,
            attrs: *mut c_void,
            protect: u32,
            max_high: u32,
            max_low: u32,
            name: *const u16,
        ) -> *mut c_void;
        pub fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        pub fn MapViewOfFile(
            mapping: *mut c_void,
            access: u32,
            off_high: u32,
            off_low: u32,
            bytes: usize,
        ) -> *mut c_void;
        pub fn UnmapViewOfFile(base: *const c_void) -> i32;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
    }

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(windows)]
pub struct ShmMapping {
    handle: *mut c_void,
    ptr: *mut ShmRegion,
}

#[cfg(windows)]
unsafe impl Send for ShmMapping {}

#[cfg(windows)]
impl ShmMapping {
    pub fn create(name: &str) -> Result<Self, String> {
        let size = std::mem::size_of::<ShmRegion>();
        let wname = win::wide(name);
        // SAFETY: creating a pagefile-backed named mapping of exact ShmRegion size.
        let handle = unsafe {
            win::CreateFileMappingW(
                win::INVALID_HANDLE_VALUE,
                std::ptr::null_mut(),
                win::PAGE_READWRITE,
                ((size as u64) >> 32) as u32,
                (size as u64 & 0xFFFF_FFFF) as u32,
                wname.as_ptr(),
            )
        };
        if handle.is_null() {
            return Err("CreateFileMappingW failed".into());
        }
        let view = unsafe { win::MapViewOfFile(handle, win::FILE_MAP_ALL_ACCESS, 0, 0, size) };
        if view.is_null() {
            unsafe { win::CloseHandle(handle) };
            return Err("MapViewOfFile failed".into());
        }
        // SAFETY: pagefile-backed mapping is freshly allocated and writable.
        unsafe { std::ptr::write_bytes(view as *mut u8, 0, size) };
        let ptr = view as *mut ShmRegion;
        unsafe { (*ptr).magic.store(SHM_MAGIC, Ordering::Release) };
        Ok(Self { handle, ptr })
    }

    pub fn open(name: &str) -> Result<Self, String> {
        let size = std::mem::size_of::<ShmRegion>();
        let wname = win::wide(name);
        let handle = unsafe { win::OpenFileMappingW(win::FILE_MAP_ALL_ACCESS, 0, wname.as_ptr()) };
        if handle.is_null() {
            return Err(format!("OpenFileMappingW('{name}') failed"));
        }
        let view = unsafe { win::MapViewOfFile(handle, win::FILE_MAP_ALL_ACCESS, 0, 0, size) };
        if view.is_null() {
            unsafe { win::CloseHandle(handle) };
            return Err("MapViewOfFile (open) failed".into());
        }
        let ptr = view as *mut ShmRegion;
        let magic = unsafe { (*ptr).magic.load(Ordering::Acquire) };
        if magic != SHM_MAGIC {
            unsafe {
                win::UnmapViewOfFile(view);
                win::CloseHandle(handle);
            }
            return Err("SHM magic mismatch".into());
        }
        Ok(Self { handle, ptr })
    }

    #[inline]
    pub fn region(&self) -> &ShmRegion {
        // SAFETY: `ptr` is valid for the lifetime of `ShmMapping`.
        unsafe { &*self.ptr }
    }

    #[inline]
    pub fn region_mut(&mut self) -> &mut ShmRegion {
        // SAFETY: `ptr` is valid for the lifetime of `ShmMapping`.
        unsafe { &mut *self.ptr }
    }
}

#[cfg(windows)]
impl Drop for ShmMapping {
    fn drop(&mut self) {
        unsafe {
            if !self.ptr.is_null() {
                win::UnmapViewOfFile(self.ptr as *const c_void);
            }
            if !self.handle.is_null() {
                win::CloseHandle(self.handle);
            }
        }
    }
}

fn write_bytes_field(dst: &mut [u8], len_atom: &AtomicU16, text: &str) {
    let bytes = text.as_bytes();
    let n = bytes.len().min(dst.len());
    dst[..n].copy_from_slice(&bytes[..n]);
    len_atom.store(n as u16, Ordering::Release);
}

fn read_bytes_field(src: &[u8], len_atom: &AtomicU16) -> String {
    let n = (len_atom.load(Ordering::Acquire) as usize).min(src.len());
    String::from_utf8_lossy(&src[..n]).into_owned()
}

pub fn write_paths_config(paths: &Paths, dest: &Path) -> Result<(), String> {
    let mut out = String::new();
    out.push_str(&format!("CORE={}\n", paths.core.display()));
    out.push_str(&format!("GAME={}\n", paths.game.display()));
    out.push_str(&format!("SYSTEM={}\n", paths.system.display()));
    out.push_str(&format!("SAVES={}\n", paths.saves.display()));
    if let Some(opt) = &paths.options {
        out.push_str(&format!("OPTIONS={}\n", opt.display()));
    }
    if let Some(p0) = paths.port0_device {
        out.push_str(&format!("PORT0={p0}\n"));
    }
    for (k, v) in &paths.default_options {
        out.push_str(&format!("DEF={k}={v}\n"));
    }
    fs::write(dest, out).map_err(|e| format!("could not write host config: {e}"))
}

pub fn read_paths_config(src: &Path) -> Result<Paths, String> {
    let text = fs::read_to_string(src).map_err(|e| format!("could not read host config: {e}"))?;
    let mut core = None;
    let mut game = None;
    let mut system = None;
    let mut saves = None;
    let mut options = None;
    let mut port0_device = None;
    let mut default_options = Vec::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "CORE" => core = Some(PathBuf::from(v)),
            "GAME" => game = Some(PathBuf::from(v)),
            "SYSTEM" => system = Some(PathBuf::from(v)),
            "SAVES" => saves = Some(PathBuf::from(v)),
            "OPTIONS" => options = Some(PathBuf::from(v)),
            "PORT0" => port0_device = v.parse::<u32>().ok(),
            "DEF" => {
                if let Some((ok, ov)) = v.split_once('=') {
                    default_options.push((ok.to_string(), ov.to_string()));
                }
            }
            _ => {}
        }
    }
    Ok(Paths {
        core: core.ok_or("missing CORE in host config")?,
        game: game.ok_or("missing GAME in host config")?,
        system: system.ok_or("missing SYSTEM in host config")?,
        saves: saves.ok_or("missing SAVES in host config")?,
        options,
        default_options,
        port0_device,
    })
}

/// Spawns `host_exe` in an isolated child process and relays frames, audio,
/// inputs, and savestates through `shared`.
#[cfg(windows)]
pub fn start_isolated(paths: Paths, shared: Arc<Shared>, host_exe: &Path) -> Result<crate::Session, String> {
    use std::os::windows::process::CommandExt;

    static SEQ: AtomicU64 = AtomicU64::new(1);
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let shm_name = format!("Local\\VIbeStation5_SHM_{pid}_{id}");
    let cfg_path = std::env::temp_dir().join(format!("vs5-host-{pid}-{id}.cfg"));
    write_paths_config(&paths, &cfg_path)?;

    let mut shm = ShmMapping::create(&shm_name)?;
    shm.region().status_kind.store(STATUS_LOADING, Ordering::Release);
    shm.region().sample_rate_bits.store(48_000.0_f64.to_bits(), Ordering::Release);
    *shared.status.lock().unwrap() = Status::Loading;

    let mut child: Child = Command::new(host_exe)
        .arg("--shm")
        .arg(&shm_name)
        .arg("--config")
        .arg(&cfg_path)
        .creation_flags(win::CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| {
            let _ = fs::remove_file(&cfg_path);
            format!("could not launch {}: {e}", host_exe.display())
        })?;
    let _child_job = win::ChildJob::attach(&child);

    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let shared_relay = shared.clone();

    let thread = std::thread::Builder::new()
        .name("vibestation5-ipc".into())
        .spawn(move || {
            let _job_guard = _child_job;
            let mut last_frame_seq: u64 = 0;
            let mut last_state_done: u32 = 0;
            let mut req_seq: u32 = 0;
            let mut last_status_kind: u8 = STATUS_LOADING;

            while !stop_flag.load(Ordering::Relaxed) {
                // 1. Push inputs & pause state -> SHM
                let reg = shm.region_mut();
                reg.paused.store(shared_relay.paused.load(Ordering::Acquire), Ordering::Release);
                for p in 0..2 {
                    reg.buttons[p].store(shared_relay.buttons[p].load(Ordering::Relaxed), Ordering::Relaxed);
                    for a in 0..4 {
                        reg.sticks[p][a].store(shared_relay.sticks[p][a].load(Ordering::Relaxed), Ordering::Relaxed);
                    }
                }

                // 2. Push savestate request -> SHM
                if let Some(req) = shared_relay.state_req.lock().unwrap().take() {
                    let (is_save, slot, path) = match req {
                        StateRequest::Save { slot, path } => (true, slot, path),
                        StateRequest::Load { slot, path } => (false, slot, path),
                    };
                    reg.state_req_is_save.store(is_save, Ordering::Release);
                    reg.state_req_slot.store(slot, Ordering::Release);
                    let path_str = path.to_string_lossy();
                    write_bytes_field(&mut reg.state_req_path, &reg.state_req_path_len, &path_str);
                    req_seq = req_seq.wrapping_add(1).max(1);
                    reg.state_req_seq.store(req_seq, Ordering::Release);
                }

                // 3. Pull savestate outcome <- SHM
                let done_seq = reg.state_done_seq.load(Ordering::Acquire);
                if done_seq != last_state_done && done_seq != 0 {
                    last_state_done = done_seq;
                    let outcome = StateOutcome {
                        slot: reg.state_done_slot.load(Ordering::Acquire),
                        is_save: reg.state_done_is_save.load(Ordering::Acquire),
                        ok: reg.state_done_ok.load(Ordering::Acquire),
                        message: read_bytes_field(&reg.state_done_msg, &reg.state_done_msg_len),
                    };
                    *shared_relay.state_outcome.lock().unwrap() = Some(outcome);
                }

                // 4. Pull status & sample rate <- SHM
                let sr = f64::from_bits(reg.sample_rate_bits.load(Ordering::Acquire));
                if sr.is_finite() && sr > 0.0 {
                    *shared_relay.sample_rate.lock().unwrap() = sr;
                }
                let kind = reg.status_kind.load(Ordering::Acquire);
                if kind != last_status_kind {
                    last_status_kind = kind;
                    let st = match kind {
                        STATUS_LOADING => Status::Loading,
                        STATUS_RUNNING => {
                            let core = read_bytes_field(&reg.core_name, &reg.core_name_len);
                            let fps = f64::from_bits(reg.fps_bits.load(Ordering::Acquire));
                            Status::Running { core, fps }
                        }
                        STATUS_FAILED => Status::Failed(read_bytes_field(&reg.error_msg, &reg.error_msg_len)),
                        STATUS_STOPPED => Status::Stopped,
                        _ => Status::Idle,
                    };
                    *shared_relay.status.lock().unwrap() = st;
                    if matches!(kind, STATUS_FAILED | STATUS_STOPPED) {
                        break;
                    }
                }

                // 4b. Pull shader/loading progress <- SHM
                {
                    let active = reg.shader_active.load(Ordering::Acquire);
                    let frac = f32::from_bits(reg.shader_frac_bits.load(Ordering::Acquire));
                    let mut sp = shared_relay.shader_progress.lock().unwrap();
                    if active {
                        let lbl = read_bytes_field(&reg.shader_label, &reg.shader_label_len);
                        if !sp.active || (sp.fraction - frac).abs() > 0.001 || sp.label != lbl {
                            sp.active = true;
                            sp.fraction = frac;
                            sp.label = lbl;
                        }
                    } else if sp.active {
                        sp.active = false;
                    }
                }

                // 5. Pull new video frame <- SHM
                let fseq = reg.frame_seq.load(Ordering::Acquire);
                if fseq != last_frame_seq {
                    let slot = (reg.frame_active_slot.load(Ordering::Acquire) as usize) & 1;
                    let w = reg.frame_w[slot].load(Ordering::Acquire);
                    let h = reg.frame_h[slot].load(Ordering::Acquire);
                    let aspect = f32::from_bits(reg.frame_aspect_bits[slot].load(Ordering::Acquire));
                    let len = (reg.frame_len[slot].load(Ordering::Acquire) as usize).min(MAX_FRAME_BYTES);
                    if w > 0 && h > 0 && len == (w as usize) * (h as usize) * 4 {
                        let mut f = shared_relay.frame.lock().unwrap();
                        f.rgba.resize(len, 0);
                        f.rgba.copy_from_slice(&reg.frame_rgba[slot][..len]);
                        f.width = w;
                        f.height = h;
                        f.aspect = aspect;
                        f.seq = fseq;
                    }
                    last_frame_seq = fseq;
                }

                // 6. Drain SPSC audio ring <- SHM
                let wpos = reg.audio_write.load(Ordering::Acquire);
                let mut rpos = reg.audio_read.load(Ordering::Relaxed);
                let avail = wpos.wrapping_sub(rpos) as usize;
                if avail > 0 {
                    let to_read = avail.min(AUDIO_RING_LEN);
                    let mut q = shared_relay.audio.lock().unwrap();
                    let cap = (sr.max(8000.0) * AUDIO_CAP_SECONDS) as usize * 2;
                    for _ in 0..to_read {
                        let idx = (rpos as usize) & AUDIO_RING_MASK;
                        q.push_back(reg.audio_buf[idx]);
                        rpos = rpos.wrapping_add(1);
                    }
                    if q.len() > cap {
                        let excess = q.len() - cap;
                        q.drain(..excess + excess % 2);
                    }
                    reg.audio_read.store(rpos, Ordering::Release);
                }

                // 7. Check if child process exited unexpectedly
                if let Ok(Some(exit)) = child.try_wait() {
                    let cur = shared_relay.status.lock().unwrap().clone();
                    if !matches!(cur, Status::Failed(_) | Status::Stopped) {
                        *shared_relay.status.lock().unwrap() = if exit.success() {
                            Status::Stopped
                        } else {
                            Status::Failed(format!("Isolated core exited unexpectedly ({exit})"))
                        };
                    }
                    break;
                }

                std::thread::sleep(Duration::from_millis(4));
            }

            // Graceful shutdown with 2-second ceiling so the base title can never hang.
            shm.region().stop.store(true, Ordering::Release);
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&cfg_path);
            let mut st = shared_relay.status.lock().unwrap();
            if !matches!(*st, Status::Failed(_)) {
                *st = Status::Stopped;
            }
        })
        .map_err(|e| format!("could not spawn ipc relay thread: {e}"))?;

    Ok(crate::Session { stop, child_pid: 0, thread: Some(thread), shared })
}

/// Spawns `vs5-host.exe` in external-emulator mode (`--external`) so Windows
/// Graphics Capture + D3D11 runs completely outside `VIbe.exe`'s hooked
/// DXGI/RTXMFG environment, streaming frames over shared memory.
#[cfg(windows)]
pub fn start_external_isolated(
    exe: PathBuf,
    game: PathBuf,
    core_name: String,
    shared: Arc<Shared>,
    host_exe: &Path,
) -> Result<crate::Session, String> {
    use std::os::windows::process::CommandExt;

    static EXT_SEQ: AtomicU64 = AtomicU64::new(1);
    let id = EXT_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let shm_name = format!("Local\\VIbeStation5_EXT_{pid}_{id}");
    let host_hwnd = crate::external::foreground_hwnd_raw();

    let mut shm = ShmMapping::create(&shm_name)?;
    shm.region().status_kind.store(STATUS_LOADING, Ordering::Release);
    shm.region().sample_rate_bits.store(48_000.0_f64.to_bits(), Ordering::Release);
    *shared.status.lock().unwrap() = Status::Loading;

    let mut child: Child = Command::new(host_exe)
        .arg("--shm")
        .arg(&shm_name)
        .arg("--external")
        .arg(&exe)
        .arg("--game")
        .arg(&game)
        .arg("--name")
        .arg(&core_name)
        .arg("--host-hwnd")
        .arg(host_hwnd.to_string())
        .creation_flags(win::CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("could not launch {}: {e}", host_exe.display()))?;
    let _child_job = win::ChildJob::attach(&child);

    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let shared_relay = shared.clone();

    let thread = std::thread::Builder::new()
        .name("vibestation5-ext-ipc".into())
        .spawn(move || {
            let _job_guard = _child_job;
            let mut last_frame_seq: u64 = 0;
            let mut last_state_done: u32 = 0;
            let mut req_seq: u32 = 0;
            let mut last_status_kind: u8 = STATUS_LOADING;

            while !stop_flag.load(Ordering::Relaxed) {
                let reg = shm.region_mut();
                reg.paused.store(shared_relay.paused.load(Ordering::Acquire), Ordering::Release);

                if let Some(req) = shared_relay.state_req.lock().unwrap().take() {
                    let (is_save, slot, path) = match req {
                        StateRequest::Save { slot, path } => (true, slot, path),
                        StateRequest::Load { slot, path } => (false, slot, path),
                    };
                    reg.state_req_is_save.store(is_save, Ordering::Release);
                    reg.state_req_slot.store(slot, Ordering::Release);
                    let path_str = path.to_string_lossy();
                    write_bytes_field(&mut reg.state_req_path, &reg.state_req_path_len, &path_str);
                    req_seq = req_seq.wrapping_add(1).max(1);
                    reg.state_req_seq.store(req_seq, Ordering::Release);
                }

                let done_seq = reg.state_done_seq.load(Ordering::Acquire);
                if done_seq != last_state_done && done_seq != 0 {
                    last_state_done = done_seq;
                    let outcome = StateOutcome {
                        slot: reg.state_done_slot.load(Ordering::Acquire),
                        is_save: reg.state_done_is_save.load(Ordering::Acquire),
                        ok: reg.state_done_ok.load(Ordering::Acquire),
                        message: read_bytes_field(&reg.state_done_msg, &reg.state_done_msg_len),
                    };
                    *shared_relay.state_outcome.lock().unwrap() = Some(outcome);
                }

                let kind = reg.status_kind.load(Ordering::Acquire);
                if kind != last_status_kind {
                    last_status_kind = kind;
                    let st = match kind {
                        STATUS_LOADING => Status::Loading,
                        STATUS_RUNNING => {
                            let core = read_bytes_field(&reg.core_name, &reg.core_name_len);
                            let fps = f64::from_bits(reg.fps_bits.load(Ordering::Acquire));
                            Status::Running { core, fps }
                        }
                        STATUS_FAILED => Status::Failed(read_bytes_field(&reg.error_msg, &reg.error_msg_len)),
                        STATUS_STOPPED => Status::Stopped,
                        _ => Status::Idle,
                    };
                    *shared_relay.status.lock().unwrap() = st;
                    if matches!(kind, STATUS_FAILED | STATUS_STOPPED) {
                        break;
                    }
                }

                {
                    let active = reg.shader_active.load(Ordering::Acquire);
                    let frac = f32::from_bits(reg.shader_frac_bits.load(Ordering::Acquire));
                    let mut sp = shared_relay.shader_progress.lock().unwrap();
                    if active {
                        let lbl = read_bytes_field(&reg.shader_label, &reg.shader_label_len);
                        if !sp.active || (sp.fraction - frac).abs() > 0.001 || sp.label != lbl {
                            sp.active = true;
                            sp.fraction = frac;
                            sp.label = lbl;
                        }
                    } else if sp.active {
                        sp.active = false;
                    }
                }

                let fseq = reg.frame_seq.load(Ordering::Acquire);
                if fseq != last_frame_seq {
                    let slot = (reg.frame_active_slot.load(Ordering::Acquire) as usize) & 1;
                    let w = reg.frame_w[slot].load(Ordering::Acquire);
                    let h = reg.frame_h[slot].load(Ordering::Acquire);
                    let aspect = f32::from_bits(reg.frame_aspect_bits[slot].load(Ordering::Acquire));
                    let len = (reg.frame_len[slot].load(Ordering::Acquire) as usize).min(MAX_FRAME_BYTES);
                    if w > 0 && h > 0 && len == (w as usize) * (h as usize) * 4 {
                        let mut f = shared_relay.frame.lock().unwrap();
                        f.rgba.resize(len, 0);
                        f.rgba.copy_from_slice(&reg.frame_rgba[slot][..len]);
                        f.width = w;
                        f.height = h;
                        f.aspect = aspect;
                        f.seq = fseq;
                    }
                    last_frame_seq = fseq;
                }

                if let Ok(Some(exit)) = child.try_wait() {
                    let cur = shared_relay.status.lock().unwrap().clone();
                    if !matches!(cur, Status::Failed(_) | Status::Stopped) {
                        *shared_relay.status.lock().unwrap() = if exit.success() {
                            Status::Stopped
                        } else {
                            Status::Failed(format!("Isolated external host exited ({exit})"))
                        };
                    }
                    break;
                }

                std::thread::sleep(Duration::from_millis(4));
            }

            shm.region().stop.store(true, Ordering::Release);
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            let _ = child.kill();
            let _ = child.wait();
            let mut st = shared_relay.status.lock().unwrap();
            if !matches!(*st, Status::Failed(_)) {
                *st = Status::Stopped;
            }
        })
        .map_err(|e| format!("could not spawn external ipc relay thread: {e}"))?;

    Ok(crate::Session { stop, child_pid: 0, thread: Some(thread), shared })
}

/// Entry point executed inside `vs5-host.exe` for external emulators (Lichii).
#[cfg(windows)]
pub fn run_external_host_process(
    shm_name: &str,
    exe: &Path,
    game: &Path,
    core_name: &str,
    host_hwnd_raw: usize,
) -> Result<(), String> {
    let mut shm = ShmMapping::open(shm_name)?;
    let local_shared = Arc::new(Shared::default());
    let mut session = match crate::external::start_external_with_host(
        exe.to_path_buf(),
        game.to_path_buf(),
        core_name.to_string(),
        local_shared.clone(),
        host_hwnd_raw,
    ) {
        Ok(s) => s,
        Err(e) => {
            let reg = shm.region_mut();
            write_bytes_field(&mut reg.error_msg, &reg.error_msg_len, &e);
            reg.status_kind.store(STATUS_FAILED, Ordering::Release);
            return Err(e);
        }
    };

    let mut last_frame_seq: u64 = 0;
    let mut last_req_seq: u32 = 0;
    let mut done_seq: u32 = 0;
    let mut last_status_kind: u8 = STATUS_IDLE;

    loop {
        let reg = shm.region_mut();
        if reg.stop.load(Ordering::Acquire) {
            break;
        }
        local_shared.paused.store(reg.paused.load(Ordering::Acquire), Ordering::Release);

        let rseq = reg.state_req_seq.load(Ordering::Acquire);
        if rseq != last_req_seq && rseq != 0 {
            last_req_seq = rseq;
            let slot = reg.state_req_slot.load(Ordering::Acquire);
            let is_save = reg.state_req_is_save.load(Ordering::Acquire);
            let path = PathBuf::from(read_bytes_field(&reg.state_req_path, &reg.state_req_path_len));
            let req = if is_save {
                StateRequest::Save { slot, path }
            } else {
                StateRequest::Load { slot, path }
            };
            *local_shared.state_req.lock().unwrap() = Some(req);
        }

        if let Some(outcome) = local_shared.state_outcome.lock().unwrap().take() {
            reg.state_done_ok.store(outcome.ok, Ordering::Release);
            reg.state_done_is_save.store(outcome.is_save, Ordering::Release);
            reg.state_done_slot.store(outcome.slot, Ordering::Release);
            write_bytes_field(&mut reg.state_done_msg, &reg.state_done_msg_len, &outcome.message);
            done_seq = done_seq.wrapping_add(1).max(1);
            reg.state_done_seq.store(done_seq, Ordering::Release);
        }

        let st = local_shared.status.lock().unwrap().clone();
        let kind = match &st {
            Status::Idle => STATUS_IDLE,
            Status::Loading => STATUS_LOADING,
            Status::Running { core, fps } => {
                if last_status_kind != STATUS_RUNNING {
                    write_bytes_field(&mut reg.core_name, &reg.core_name_len, core);
                    reg.fps_bits.store(fps.to_bits(), Ordering::Release);
                }
                STATUS_RUNNING
            }
            Status::Stopped => STATUS_STOPPED,
            Status::Failed(msg) => {
                write_bytes_field(&mut reg.error_msg, &reg.error_msg_len, msg);
                STATUS_FAILED
            }
        };
        if kind != last_status_kind {
            last_status_kind = kind;
            reg.status_kind.store(kind, Ordering::Release);
        }
        if matches!(st, Status::Failed(_) | Status::Stopped) {
            break;
        }

        {
            let sp = local_shared.shader_progress.lock().unwrap();
            if sp.active {
                write_bytes_field(&mut reg.shader_label, &reg.shader_label_len, &sp.label);
                reg.shader_frac_bits.store(sp.fraction.to_bits(), Ordering::Release);
                reg.shader_active.store(true, Ordering::Release);
            } else {
                reg.shader_active.store(false, Ordering::Release);
            }
        }

        {
            let f = local_shared.frame.lock().unwrap();
            if f.seq != last_frame_seq && f.width > 0 && f.height > 0 && f.rgba.len() <= MAX_FRAME_BYTES {
                let next_slot = ((reg.frame_active_slot.load(Ordering::Relaxed) as usize) ^ 1) & 1;
                let len = f.rgba.len();
                reg.frame_rgba[next_slot][..len].copy_from_slice(&f.rgba);
                reg.frame_w[next_slot].store(f.width, Ordering::Release);
                reg.frame_h[next_slot].store(f.height, Ordering::Release);
                reg.frame_aspect_bits[next_slot].store(f.aspect.to_bits(), Ordering::Release);
                reg.frame_len[next_slot].store(len as u32, Ordering::Release);
                reg.frame_active_slot.store(next_slot as u8, Ordering::Release);
                reg.frame_seq.store(f.seq, Ordering::Release);
                last_frame_seq = f.seq;
            }
        }

        std::thread::sleep(Duration::from_millis(4));
    }

    session.stop();
    shm.region().status_kind.store(STATUS_STOPPED, Ordering::Release);
    Ok(())
}

/// Entry point executed inside `vs5-host.exe`.
#[cfg(windows)]
pub fn run_host_process(shm_name: &str, config_path: &Path) -> Result<(), String> {
    let mut shm = ShmMapping::open(shm_name)?;
    let paths = read_paths_config(config_path)?;
    let local_shared = Arc::new(Shared::default());
    let mut session = match crate::Session::start(paths, local_shared.clone()) {
        Ok(s) => s,
        Err(e) => {
            let reg = shm.region_mut();
            write_bytes_field(&mut reg.error_msg, &reg.error_msg_len, &e);
            reg.status_kind.store(STATUS_FAILED, Ordering::Release);
            return Err(e);
        }
    };

    let mut last_frame_seq: u64 = 0;
    let mut last_req_seq: u32 = 0;
    let mut done_seq: u32 = 0;
    let mut last_status_kind: u8 = STATUS_IDLE;

    loop {
        let reg = shm.region_mut();
        if reg.stop.load(Ordering::Acquire) {
            break;
        }

        // 1. Pull inputs & pause <- SHM
        local_shared.paused.store(reg.paused.load(Ordering::Acquire), Ordering::Release);
        for p in 0..2 {
            local_shared.buttons[p].store(reg.buttons[p].load(Ordering::Relaxed), Ordering::Relaxed);
            for a in 0..4 {
                local_shared.sticks[p][a].store(reg.sticks[p][a].load(Ordering::Relaxed), Ordering::Relaxed);
            }
        }

        // 2. Pull savestate request <- SHM
        let rseq = reg.state_req_seq.load(Ordering::Acquire);
        if rseq != last_req_seq && rseq != 0 {
            last_req_seq = rseq;
            let slot = reg.state_req_slot.load(Ordering::Acquire);
            let is_save = reg.state_req_is_save.load(Ordering::Acquire);
            let path = PathBuf::from(read_bytes_field(&reg.state_req_path, &reg.state_req_path_len));
            let req = if is_save {
                StateRequest::Save { slot, path }
            } else {
                StateRequest::Load { slot, path }
            };
            *local_shared.state_req.lock().unwrap() = Some(req);
        }

        // 3. Push savestate outcome -> SHM
        if let Some(outcome) = local_shared.state_outcome.lock().unwrap().take() {
            reg.state_done_ok.store(outcome.ok, Ordering::Release);
            reg.state_done_is_save.store(outcome.is_save, Ordering::Release);
            reg.state_done_slot.store(outcome.slot, Ordering::Release);
            write_bytes_field(&mut reg.state_done_msg, &reg.state_done_msg_len, &outcome.message);
            done_seq = done_seq.wrapping_add(1).max(1);
            reg.state_done_seq.store(done_seq, Ordering::Release);
        }

        // 4. Push status & sample rate -> SHM
        let sr = *local_shared.sample_rate.lock().unwrap();
        reg.sample_rate_bits.store(sr.to_bits(), Ordering::Release);
        let st = local_shared.status.lock().unwrap().clone();
        let kind = match &st {
            Status::Idle => STATUS_IDLE,
            Status::Loading => STATUS_LOADING,
            Status::Running { core, fps } => {
                if last_status_kind != STATUS_RUNNING {
                    write_bytes_field(&mut reg.core_name, &reg.core_name_len, core);
                    reg.fps_bits.store(fps.to_bits(), Ordering::Release);
                }
                STATUS_RUNNING
            }
            Status::Stopped => STATUS_STOPPED,
            Status::Failed(msg) => {
                write_bytes_field(&mut reg.error_msg, &reg.error_msg_len, msg);
                STATUS_FAILED
            }
        };
        if kind != last_status_kind {
            last_status_kind = kind;
            reg.status_kind.store(kind, Ordering::Release);
        }
        if matches!(st, Status::Failed(_) | Status::Stopped) {
            break;
        }

        // 4b. Push shader/loading progress -> SHM
        {
            let sp = local_shared.shader_progress.lock().unwrap();
            if sp.active {
                write_bytes_field(&mut reg.shader_label, &reg.shader_label_len, &sp.label);
                reg.shader_frac_bits.store(sp.fraction.to_bits(), Ordering::Release);
                reg.shader_active.store(true, Ordering::Release);
            } else {
                reg.shader_active.store(false, Ordering::Release);
            }
        }

        // 5. Push new video frame -> SHM (ping-pong slot)
        {
            let f = local_shared.frame.lock().unwrap();
            if f.seq != last_frame_seq && f.width > 0 && f.height > 0 && f.rgba.len() <= MAX_FRAME_BYTES {
                let next_slot = ((reg.frame_active_slot.load(Ordering::Relaxed) as usize) ^ 1) & 1;
                let len = f.rgba.len();
                reg.frame_rgba[next_slot][..len].copy_from_slice(&f.rgba);
                reg.frame_w[next_slot].store(f.width, Ordering::Release);
                reg.frame_h[next_slot].store(f.height, Ordering::Release);
                reg.frame_aspect_bits[next_slot].store(f.aspect.to_bits(), Ordering::Release);
                reg.frame_len[next_slot].store(len as u32, Ordering::Release);
                reg.frame_active_slot.store(next_slot as u8, Ordering::Release);
                reg.frame_seq.store(f.seq, Ordering::Release);
                last_frame_seq = f.seq;
            }
        }

        // 6. Push audio samples -> SPSC ring
        {
            let mut q = local_shared.audio.lock().unwrap();
            if !q.is_empty() {
                let mut wpos = reg.audio_write.load(Ordering::Relaxed);
                let rpos = reg.audio_read.load(Ordering::Acquire);
                let free = AUDIO_RING_LEN.saturating_sub(wpos.wrapping_sub(rpos) as usize);
                let to_write = q.len().min(free);
                // Keep stereo pairs aligned
                let to_write = to_write - (to_write % 2);
                for _ in 0..to_write {
                    if let Some(s) = q.pop_front() {
                        let idx = (wpos as usize) & AUDIO_RING_MASK;
                        reg.audio_buf[idx] = s;
                        wpos = wpos.wrapping_add(1);
                    }
                }
                reg.audio_write.store(wpos, Ordering::Release);
                if q.len() > AUDIO_RING_LEN {
                    let drop_n = q.len() - AUDIO_RING_LEN / 2;
                    q.drain(..drop_n + drop_n % 2);
                }
            }
        }

        std::thread::sleep(Duration::from_millis(4));
    }

    session.stop();
    shm.region().status_kind.store(STATUS_STOPPED, Ordering::Release);
    Ok(())
}
