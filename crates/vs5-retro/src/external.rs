//! Out-of-process external emulator bridge (for standalone CLI emulators like
//! Lichii / Eden that do not ship a libretro core).
//!
//! Spawns the emulator executable as a child process, keeps its window behind
//! the base title asynchronously (`SWP_ASYNCWINDOWPOS`), and captures live Vulkan /
//! DX12 / OpenGL frames using **Windows Graphics Capture (WGC)** + a D3D11
//! staging texture (never sends synchronous `WM_PRINT`, never deadlocks, and
//! captures Vulkan swapchains even when occluded behind the base title).

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use crate::{ShaderProgress, Shared, StateOutcome, StateRequest, Status};

#[cfg(windows)]
mod win {
    use std::{collections::VecDeque, ffi::c_void, sync::Arc};
    use windows::{
        core::{factory, Interface},
        Foundation::TypedEventHandler,
        Graphics::{
            Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
            DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
            SizeInt32,
        },
        Win32::{
            Foundation::HWND,
            Graphics::{
                Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0},
                Direct3D11::{
                    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView, ID3D11Texture2D,
                    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_USAGE_DEFAULT,
                    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
                    D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_SDK_VERSION,
                    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
                },
                Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice},
            },
            System::{
                Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, STGM_READ},
                Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
                },
                WinRT::{
                    Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                    Graphics::Capture::IGraphicsCaptureItemInterop,
                    RoInitialize, RO_INIT_MULTITHREADED,
                },
            },
            UI::Shell::{IShellLinkW, ITaskbarList, ShellLink, TaskbarList},
        },
    };

    pub const SWP_NOSIZE: u32 = 0x0001;
    pub const SWP_NOMOVE: u32 = 0x0002;
    pub const SWP_NOACTIVATE: u32 = 0x0010;
    pub const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
    pub const SM_CYFRAME: i32 = 33;
    pub const SM_CYCAPTION: i32 = 4;
    pub const SM_CYMENU: i32 = 15;
    pub const SM_CXPADDEDBORDER: i32 = 92;
    pub const GWL_STYLE: i32 = -16;
    pub const WS_CAPTION: u32 = 0x00C0_0000;
    pub const WM_ACTIVATE: u32 = 0x0006;
    pub const WA_ACTIVE: usize = 1;
    pub const WM_SETFOCUS: u32 = 0x0007;
    pub const WM_KEYDOWN: u32 = 0x0100;
    pub const WM_KEYUP: u32 = 0x0101;
    pub const WM_MOUSEMOVE: u32 = 0x0200;
    pub const WM_LBUTTONDOWN: u32 = 0x0201;
    pub const WM_LBUTTONUP: u32 = 0x0202;
    pub const WM_RBUTTONDOWN: u32 = 0x0204;
    pub const WM_RBUTTONUP: u32 = 0x0205;
    pub const MK_LBUTTON: usize = 0x0001;
    pub const MK_RBUTTON: usize = 0x0002;
    pub const MAPVK_VK_TO_VSC: u32 = 0;
    pub const INPUT_MOUSE: u32 = 0;
    pub const INPUT_KEYBOARD: u32 = 1;
    pub const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
    pub const KEYEVENTF_KEYUP: u32 = 0x0002;
    pub const KEYEVENTF_SCANCODE: u32 = 0x0008;
    pub const MOUSEEVENTF_MOVE: u32 = 0x0001;
    pub const HWND_BOTTOM: *mut c_void = std::ptr::dangling_mut::<c_void>();
    pub const HWND_TOPMOST: *mut c_void = (-1isize) as *mut c_void;
    pub const HWND_NOTOPMOST: *mut c_void = (-2isize) as *mut c_void;
    pub const PROCESS_TERMINATE: u32 = 0x0001;
    pub const PROCESS_SET_INFORMATION: u32 = 0x0200;
    pub const PROCESS_POWER_THROTTLING_INFO_CLASS: u32 = 4;
    pub const PROCESS_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
    pub const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;

    #[repr(C)]
    pub struct ProcessPowerThrottlingState {
        pub version: u32,
        pub control_mask: u32,
        pub state_mask: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct Rect {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct MouseInput {
        pub dx: i32,
        pub dy: i32,
        pub mouse_data: u32,
        pub flags: u32,
        pub time: u32,
        pub extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct KeybdInput {
        pub vk: u16,
        pub scan: u16,
        pub flags: u32,
        pub time: u32,
        pub extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub union InputUnion {
        pub mi: MouseInput,
        pub ki: KeybdInput,
        pub pad: [usize; 4],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Input {
        pub kind: u32,
        pub u: InputUnion,
    }

    unsafe extern "system" {
        pub fn EnumWindows(cb: unsafe extern "system" fn(*mut c_void, isize) -> i32, lparam: isize) -> i32;
        pub fn EnumChildWindows(
            parent: *mut c_void,
            cb: unsafe extern "system" fn(*mut c_void, isize) -> i32,
            lparam: isize,
        ) -> i32;
        pub fn GetClassNameW(hwnd: *mut c_void, buf: *mut u16, max: i32) -> i32;
        pub fn GetWindowTextW(hwnd: *mut c_void, buf: *mut u16, max: i32) -> i32;
        pub fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
        pub fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
        pub fn SendInput(count: u32, inputs: *const Input, cb_size: i32) -> u32;
        pub fn GetCurrentThreadId() -> u32;
        pub fn AttachThreadInput(id_attach: u32, id_attach_to: u32, attach: i32) -> i32;
        pub fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
        pub fn IsWindowVisible(hwnd: *mut c_void) -> i32;
        pub fn IsWindow(hwnd: *mut c_void) -> i32;
        pub fn GetClientRect(hwnd: *mut c_void, rect: *mut Rect) -> i32;
        pub fn GetWindowLongW(hwnd: *mut c_void, index: i32) -> i32;
        pub fn GetMenu(hwnd: *mut c_void) -> *mut c_void;
        pub fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
        pub fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
        pub fn GetForegroundWindow() -> *mut c_void;
        pub fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
        pub fn SetWindowPos(
            hwnd: *mut c_void,
            after: *mut c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        pub fn SetProcessInformation(
            process: *mut c_void,
            info_class: u32,
            info: *const c_void,
            info_size: u32,
        ) -> i32;
        pub fn TerminateProcess(process: *mut c_void, exit_code: u32) -> i32;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
        fn CreateEventW(sec: *mut c_void, manual: i32, initial: i32, name: *const u16) -> *mut c_void;
        fn SetEvent(event: *mut c_void) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
    }

    #[link(name = "winmm")]
    unsafe extern "system" {
        pub fn timeBeginPeriod(period: u32) -> u32;
        pub fn timeEndPeriod(period: u32) -> u32;
    }

    struct FindCtx {
        pids: Vec<u32>,
        hwnd: *mut c_void,
    }

    unsafe extern "system" fn enum_cb(hwnd: *mut c_void, lparam: isize) -> i32 {
        let ctx = &mut *(lparam as *mut FindCtx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if ctx.pids.contains(&pid) && IsWindowVisible(hwnd) != 0 {
            let mut r = Rect::default();
            if GetClientRect(hwnd, &mut r) != 0 && (r.right - r.left) >= 160 && (r.bottom - r.top) >= 120 {
                ctx.hwnd = hwnd;
                return 0;
            }
        }
        1
    }

    /// Collects `root_pid` plus any descendant processes spawned by it (so PC
    /// games with a thin bootstrapper still lock onto WGC cleanly).
    fn process_tree_pids(root_pid: u32) -> Vec<u32> {
        let mut pids = vec![root_pid];
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return pids;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut pairs: Vec<(u32, u32)> = Vec::new();
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            CloseHandle(snap.0 as *mut c_void);
            let mut changed = true;
            while changed {
                changed = false;
                for &(pid, ppid) in &pairs {
                    if pids.contains(&ppid) && !pids.contains(&pid) {
                        pids.push(pid);
                        changed = true;
                    }
                }
            }
        }
        pids
    }

    pub fn find_window(root_pid: u32) -> *mut c_void {
        let mut ctx = FindCtx { pids: process_tree_pids(root_pid), hwnd: std::ptr::null_mut() };
        unsafe {
            EnumWindows(enum_cb, (&mut ctx as *mut FindCtx) as isize);
        }
        ctx.hwnd
    }

    const BM_CLICK: u32 = 0x00F5;

    unsafe extern "system" fn click_accept_child_cb(child: *mut c_void, _lparam: isize) -> i32 {
        let mut cls = [0u16; 64];
        let clen = GetClassNameW(child, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        let cname = String::from_utf16_lossy(&cls[..clen]);
        if !cname.eq_ignore_ascii_case("Button") {
            return 1;
        }
        let mut txt = [0u16; 128];
        let tlen = GetWindowTextW(child, txt.as_mut_ptr(), txt.len() as i32).max(0) as usize;
        let label = String::from_utf16_lossy(&txt[..tlen])
            .replace('&', "")
            .trim()
            .to_ascii_lowercase();
        if matches!(
            label.as_str(),
            "ok" | "yes" | "accept" | "i agree" | "agree" | "continue" | "next" | "finish"
        ) {
            let _ = PostMessageW(child, BM_CLICK, 0, 0);
            return 0;
        }
        1
    }

    unsafe extern "system" fn dismiss_dialog_cb(hwnd: *mut c_void, lparam: isize) -> i32 {
        let pids = &*(lparam as *const Vec<u32>);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if !pids.contains(&pid) || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut cls = [0u16; 64];
        let clen = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        let cname = String::from_utf16_lossy(&cls[..clen]);
        // Standard Win32 MessageBox / first-run EULA / setup dialog class `#32770`
        if cname == "#32770" {
            EnumChildWindows(hwnd, click_accept_child_cb, 0);
        }
        1
    }

    /// Automatically clicks OK / Yes / Accept / I Agree on any first-run Win32
    /// `#32770` terms or setup dialog belonging to the emulator process tree.
    pub fn auto_accept_startup_dialogs(root_pid: u32) {
        let pids = process_tree_pids(root_pid);
        unsafe {
            EnumWindows(dismiss_dialog_cb, (&pids as *const Vec<u32>) as isize);
        }
    }

    /// Removes `hwnd` from the Windows Taskbar via `ITaskbarList::DeleteTab`
    /// without altering Win32 window styles (preserving WGC and Vulkan WSI).
    pub fn hide_from_taskbar(hwnd: *mut c_void) {
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            if let Ok(tb) = CoCreateInstance::<_, ITaskbarList>(&TaskbarList, None, CLSCTX_INPROC_SERVER) {
                if tb.HrInit().is_ok() {
                    let _ = tb.DeleteTab(HWND(hwnd as isize));
                }
            }
        }
    }

    /// Resolves a Windows `.lnk` shortcut to `(target_exe, arguments, working_dir)`.
    pub fn resolve_lnk(lnk_path: &std::path::Path) -> Option<(std::path::PathBuf, String, Option<std::path::PathBuf>)> {
        use windows::core::PCWSTR;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let persist: IPersistFile = link.cast().ok()?;
            let wide: Vec<u16> = lnk_path
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

            let mut target = [0u16; 1024];
            let mut fdata = Default::default();
            link.GetPath(&mut target, &mut fdata, 0).ok()?;
            let target_len = target.iter().position(|&c| c == 0).unwrap_or(0);
            if target_len == 0 {
                return None;
            }
            let target_path = std::path::PathBuf::from(String::from_utf16_lossy(&target[..target_len]));

            let mut args_buf = [0u16; 1024];
            let args = if link.GetArguments(&mut args_buf).is_ok() {
                let n = args_buf.iter().position(|&c| c == 0).unwrap_or(0);
                String::from_utf16_lossy(&args_buf[..n])
            } else {
                String::new()
            };

            let mut dir_buf = [0u16; 1024];
            let work_dir = if link.GetWorkingDirectory(&mut dir_buf).is_ok() {
                let n = dir_buf.iter().position(|&c| c == 0).unwrap_or(0);
                if n > 0 {
                    Some(std::path::PathBuf::from(String::from_utf16_lossy(&dir_buf[..n])))
                } else {
                    None
                }
            } else {
                None
            };

            Some((target_path, args, work_dir))
        }
    }

    /// Asynchronously z-orders the emulator window behind the base title without
    /// modifying its Win32 styles (`WS_EX_LAYERED` breaks NVIDIA Vulkan WSI)
    /// or resizing its swapchain (`VK_ERROR_OUT_OF_DATE_KHR`), and restores
    /// foreground focus to `host_hwnd` (the base title) if the child briefly stole it.
    pub fn cloak_behind_game(hwnd: *mut c_void, host_hwnd: *mut c_void) {
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
            if !host_hwnd.is_null() && GetForegroundWindow() == hwnd {
                SetForegroundWindow(host_hwnd);
            }
        }
    }

    /// Forces foreground focus onto `target` even from an out-of-process helper
    /// by temporarily attaching to the current foreground window's input queue.
    pub fn force_foreground(target: *mut c_void) {
        if target.is_null() {
            return;
        }
        unsafe {
            let fg = GetForegroundWindow();
            if fg == target {
                return;
            }
            let fg_tid = if !fg.is_null() { GetWindowThreadProcessId(fg, std::ptr::null_mut()) } else { 0 };
            let cur_tid = GetCurrentThreadId();
            let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let _ = SetForegroundWindow(target);
            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, 0);
            }
        }
    }

    /// Keeps `host_hwnd` (the base title) visually on top via `HWND_TOPMOST`
    /// while granting true Windows foreground focus to `child_hwnd` (the PC
    /// game). Because `HWND_TOPMOST` always renders above non-topmost windows,
    /// the PC game stays invisible behind the base title while receiving 100%
    /// native keyboard, RawInput, DirectInput, and focus-gated controller input.
    pub fn focus_child_behind_topmost_host(child_hwnd: *mut c_void, host_hwnd: *mut c_void) {
        if host_hwnd.is_null() || child_hwnd.is_null() {
            return;
        }
        unsafe {
            SetWindowPos(
                host_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            SetWindowPos(
                child_hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        force_foreground(child_hwnd);
    }

    /// Removes `HWND_TOPMOST` from `host_hwnd` and restores foreground focus
    /// back to the base title (called whenever VIbeStation5 pauses or exits).
    pub fn restore_host_focus(host_hwnd: *mut c_void) {
        if host_hwnd.is_null() {
            return;
        }
        unsafe {
            SetWindowPos(
                host_hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        force_foreground(host_hwnd);
    }

    pub fn send_key_input(vk: u32, extended: bool, down: bool) {
        unsafe {
            let scan = (MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) & 0xFF) as u16;
            let mut flags = KEYEVENTF_SCANCODE;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            let inp = Input {
                kind: INPUT_KEYBOARD,
                u: InputUnion {
                    ki: KeybdInput {
                        vk: vk as u16,
                        scan,
                        flags,
                        time: 0,
                        extra_info: 0,
                    },
                },
            };
            let _ = SendInput(1, &inp, std::mem::size_of::<Input>() as i32);
        }
    }

    pub fn send_mouse_rel(dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        unsafe {
            let inp = Input {
                kind: INPUT_MOUSE,
                u: InputUnion {
                    mi: MouseInput {
                        dx,
                        dy,
                        mouse_data: 0,
                        flags: MOUSEEVENTF_MOVE,
                        time: 0,
                        extra_info: 0,
                    },
                },
            };
            let _ = SendInput(1, &inp, std::mem::size_of::<Input>() as i32);
        }
    }

    /// The names of the DLLs loaded by the process that owns `hwnd`, lower case.
    pub fn window_modules(hwnd: *mut c_void) -> Vec<String> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
            fn K32EnumProcessModulesEx(process: *mut c_void, modules: *mut *mut c_void, bytes: u32, needed: *mut u32, filter: u32) -> i32;
            fn K32GetModuleBaseNameW(process: *mut c_void, module: *mut c_void, name: *mut u16, len: u32) -> u32;
        }
        const QUERY_AND_READ: u32 = 0x0400 | 0x0010;
        const ALL: u32 = 3; // 32-bit modules too
        let mut names = Vec::new();
        // SAFETY: every buffer is passed with its own size.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let process = OpenProcess(QUERY_AND_READ, 0, pid);
            if process.is_null() {
                return names;
            }
            let mut modules = [std::ptr::null_mut(); 512];
            let mut needed = 0;
            if K32EnumProcessModulesEx(process, modules.as_mut_ptr(), std::mem::size_of_val(&modules) as u32, &mut needed, ALL) != 0 {
                for module in modules.iter().take(needed as usize / std::mem::size_of::<*mut c_void>()) {
                    let mut name = [0u16; 64];
                    let len = K32GetModuleBaseNameW(process, *module, name.as_mut_ptr(), 64) as usize;
                    names.push(String::from_utf16_lossy(&name[..len.min(64)]).to_ascii_lowercase());
                }
            }
            CloseHandle(process);
        }
        names
    }

    /// RAII guard guaranteeing `host_hwnd` is never left `HWND_TOPMOST` if the
    /// monitor thread exits early or panics.
    pub struct HostTopmostGuard {
        host_hwnd: *mut c_void,
        active: bool,
    }

    impl HostTopmostGuard {
        pub fn new(host_hwnd: *mut c_void) -> Self {
            Self { host_hwnd, active: false }
        }

        pub fn engage(&mut self, child_hwnd: *mut c_void) {
            if !self.host_hwnd.is_null() && !child_hwnd.is_null() {
                focus_child_behind_topmost_host(child_hwnd, self.host_hwnd);
                self.active = true;
            }
        }

        pub fn release(&mut self) {
            if self.active {
                restore_host_focus(self.host_hwnd);
                self.active = false;
            }
        }
    }

    impl Drop for HostTopmostGuard {
        fn drop(&mut self) {
            self.release();
        }
    }

    /// Returns physical-pixel `(side_border, top_titlebar_plus_menu, bottom_border)`
    /// for `hwnd`. Returns `(0, 0, 0)` for borderless/fullscreen windows, and
    /// automatically adds `SM_CYMENU` when a windowed app has a Win32 menu bar.
    pub fn chrome_insets(hwnd: *mut c_void) -> (u32, u32, u32) {
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if (style & WS_CAPTION) != WS_CAPTION {
                return (0, 0, 0);
            }
            let dpi = GetDpiForWindow(hwnd).max(96);
            let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi).max(0) as u32;
            let cy_frame = GetSystemMetricsForDpi(SM_CYFRAME, dpi).max(0) as u32 + pad;
            let caption = GetSystemMetricsForDpi(SM_CYCAPTION, dpi).max(0) as u32;
            let menu = if !GetMenu(hwnd).is_null() {
                GetSystemMetricsForDpi(SM_CYMENU, dpi).max(0) as u32
            } else {
                0
            };
            // WGC captures DWM extended frame bounds (including Windows 11's ~6px
            // rounded bottom corners); trim 4px on sides and 8px on bottom so the
            // TV picture has crisp 90-degree corners with zero rounded notches.
            let side = 4;
            let top = caption + cy_frame + menu;
            let bottom = 8;
            (side, top, bottom)
        }
    }

    /// Prevents Windows 11 EcoQoS from throttling the backgrounded emulator's
    /// CPU/GPU scheduling just because the base title holds foreground focus, while
    /// keeping `NORMAL_PRIORITY_CLASS` so the base title's own tick loop is never starved.
    pub fn disable_background_throttling(pid: u32) {
        if pid == 0 {
            return;
        }
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
            if !h.is_null() {
                let state = ProcessPowerThrottlingState {
                    version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                    control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                    state_mask: 0, // explicitly opt OUT of EcoQoS throttling
                };
                let _ = SetProcessInformation(
                    h,
                    PROCESS_POWER_THROTTLING_INFO_CLASS,
                    (&state as *const ProcessPowerThrottlingState).cast(),
                    std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
                );
                CloseHandle(h);
            }
        }
    }

    pub fn terminate_pid(pid: u32) {
        if pid == 0 {
            return;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                let _ = TerminateProcess(h, 0);
                CloseHandle(h);
            }
        }
    }

    /// Non-blocking Windows Graphics Capture session -> double-buffered D3D11
    /// staging textures (`D3D11_MAP_FLAG_DO_NOT_WAIT`) -> RGBA8.
    /// Frames Windows may queue, and readbacks that may be under way at once.
    const POOL_FRAMES: i32 = 3;
    const READS: usize = 3;
    /// The largest picture handed on; anything larger is halved until it fits.
    pub const MAX_W: u32 = 1920;
    pub const MAX_H: u32 = 1080;

    /// An auto-reset Win32 event.
    pub struct Event(*mut c_void);
    // SAFETY: a kernel handle, usable from any thread.
    unsafe impl Send for Event {}
    unsafe impl Sync for Event {}

    impl Event {
        pub fn new() -> Result<Self, String> {
            let h = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) };
            if h.is_null() { Err("CreateEventW failed".into()) } else { Ok(Self(h)) }
        }

        pub fn set(&self) {
            unsafe { SetEvent(self.0) };
        }

        /// Waits until it is set, or for `ms`.
        pub fn wait(&self, ms: u32) {
            unsafe { WaitForSingleObject(self.0, ms) };
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    /// How often to halve `w` x `h` until it fits `MAX_W` x `MAX_H`.
    pub fn halvings(w: u32, h: u32) -> u32 {
        (0..8).find(|l| w >> l <= MAX_W && h >> l <= MAX_H).unwrap_or(8)
    }

    /// Asks for every frame. By default Windows leaves 1/60 s between two,
    /// and rounds that up to whole refreshes of the display: 48 a second at
    /// 144 Hz, so a 60 fps title loses every fifth frame.
    fn every_frame(session: &GraphicsCaptureSession) {
        // IGraphicsCaptureSession5, which this version of `windows` lacks.
        const IID: windows::core::GUID = windows::core::GUID::from_u128(0x67c0ea62_1f85_5061_925a_239be0ac09cb);
        const PUT_MIN_UPDATE_INTERVAL: usize = 7; // after IInspectable's six and the getter
        unsafe {
            let mut raw: *mut c_void = std::ptr::null_mut();
            // Windows before 11 24H2 does not have it, and keeps its default.
            if session.query(&IID, &mut raw).is_err() || raw.is_null() {
                return;
            }
            let vtable = *(raw as *const *const *const c_void);
            let put: unsafe extern "system" fn(*mut c_void, i64) -> i32 = std::mem::transmute(*vtable.add(PUT_MIN_UPDATE_INTERVAL));
            let _ = put(raw, 10_000); // 1 ms, in 100 ns
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtable.add(2));
            release(raw);
        }
    }

    /// The picture without its window frame, with mips to halve it.
    struct Reduce {
        tex: ID3D11Texture2D,
        /// Only when it has to be halved.
        view: Option<ID3D11ShaderResourceView>,
        size: (u32, u32),
        level: u32,
    }

    pub struct WgcCapture {
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
        winrt_device: IDirect3DDevice,
        _item: GraphicsCaptureItem,
        pool: Direct3D11CaptureFramePool,
        _session: GraphicsCaptureSession,
        pool_size: SizeInt32,
        arrived: Arc<Event>,
        reduce: Option<Reduce>,
        reads: [Option<ID3D11Texture2D>; READS],
        next: usize,
        /// Readbacks under way, oldest first.
        pending: VecDeque<usize>,
        cached_chrome_key: (usize, u32, u32),
        cached_chrome: (u32, u32, u32),
    }

    impl WgcCapture {
        pub fn start(hwnd: *mut c_void) -> Result<Self, String> {
            let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };

            let mut device: Option<ID3D11Device> = None;
            let mut ctx: Option<ID3D11DeviceContext> = None;
            let levels = [D3D_FEATURE_LEVEL_11_0];
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )
            }
            .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;
            let device = device.ok_or("no D3D11 device")?;
            let ctx = ctx.ok_or("no D3D11 context")?;

            let dxgi: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice cast: {e}"))?;
            let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
                .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice: {e}"))?;
            let winrt_device: IDirect3DDevice = inspectable.cast().map_err(|e| format!("IDirect3DDevice cast: {e}"))?;

            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|e| format!("IGraphicsCaptureItemInterop: {e}"))?;
            let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(HWND(hwnd as isize)) }
                .map_err(|e| format!("CreateForWindow: {e}"))?;
            let size = item.Size().map_err(|e| format!("item.Size: {e}"))?;
            if size.Width <= 0 || size.Height <= 0 {
                return Err("window has zero capture size".into());
            }

            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                POOL_FRAMES,
                size,
            )
            .map_err(|e| format!("CreateFreeThreaded: {e}"))?;
            let session = pool.CreateCaptureSession(&item).map_err(|e| format!("CreateCaptureSession: {e}"))?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false);
            every_frame(&session);
            // The base title keeps the GPU busy; these small copies go first.
            let _ = unsafe { dxgi.SetGPUThreadPriority(7) };
            let arrived = Arc::new(Event::new()?);
            let signal = arrived.clone();
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                signal.set();
                Ok(())
            }))
            .map_err(|e| format!("FrameArrived: {e}"))?;
            session.StartCapture().map_err(|e| format!("StartCapture: {e}"))?;

            Ok(Self {
                device,
                ctx,
                winrt_device,
                _item: item,
                pool,
                _session: session,
                pool_size: size,
                arrived,
                reduce: None,
                reads: Default::default(),
                next: 0,
                pending: VecDeque::new(),
                cached_chrome_key: (0, 0, 0),
                cached_chrome: (0, 0, 0),
            })
        }

        /// Waits for the next frame, or for `ms`; less while a readback is due.
        pub fn wait(&self, ms: u32) {
            self.arrived.wait(if self.pending.is_empty() { ms } else { 1 });
        }

        fn texture(&self, w: u32, h: u32, mips: u32, read: bool) -> Result<ID3D11Texture2D, String> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: mips,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: if read { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
                BindFlags: if read { 0 } else { (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32 },
                CPUAccessFlags: if read { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
                MiscFlags: if !read && mips > 1 { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
            };
            let mut tex = None;
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex)) }.map_err(|e| format!("CreateTexture2D: {e}"))?;
            tex.ok_or_else(|| "no texture".into())
        }

        fn ensure_textures(&mut self, w: u32, h: u32) -> Result<(), String> {
            if self.reduce.as_ref().is_some_and(|r| r.size == (w, h)) {
                return Ok(());
            }
            let level = halvings(w, h);
            let tex = self.texture(w, h, level + 1, false)?;
            let mut view = None;
            if level > 0 {
                unsafe { self.device.CreateShaderResourceView(&tex, None, Some(&mut view)) }.map_err(|e| format!("view: {e}"))?;
            }
            for i in 0..READS {
                self.reads[i] = Some(self.texture((w >> level).max(1), (h >> level).max(1), 1, true)?);
            }
            self.pending.clear();
            self.next = 0;
            self.reduce = Some(Reduce { tex, view, size: (w, h), level });
            Ok(())
        }

        /// Never blocks: starts reading back the newest frame, if there is one,
        /// and hands over the newest one that has arrived.
        pub fn try_capture_rgba(&mut self, hwnd: *mut c_void, out: &mut Vec<u8>) -> Option<(u32, u32)> {
            // With every readback under way the frame waits in the pool.
            if self.pending.len() < READS {
                let mut latest: Option<windows::Graphics::Capture::Direct3D11CaptureFrame> = None;
                while let Ok(frame) = self.pool.TryGetNextFrame() {
                    if let Some(prev) = latest.replace(frame) {
                        let _ = prev.Close();
                    }
                }
                if let Some(frame) = latest {
                    self.submit_frame(hwnd, &frame);
                    let _ = frame.Close();
                }
            }
            self.read_newest(out)
        }

        fn submit_frame(&mut self, hwnd: *mut c_void, frame: &windows::Graphics::Capture::Direct3D11CaptureFrame) {
            let Ok(content_size) = frame.ContentSize() else { return };
            if content_size.Width <= 0 || content_size.Height <= 0 {
                return;
            }
            if content_size.Width != self.pool_size.Width || content_size.Height != self.pool_size.Height {
                let _ = self.pool.Recreate(
                    &self.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    POOL_FRAMES,
                    content_size,
                );
                self.pool_size = content_size;
            }
            let Ok(surface) = frame.Surface() else { return };
            let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() else { return };
            let Ok(src_tex) = (unsafe { access.GetInterface::<ID3D11Texture2D>() }) else { return };
            let mut src_desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { src_tex.GetDesc(&mut src_desc) };
            let (w, h) = (src_desc.Width, src_desc.Height);
            if w == 0 || h == 0 || w > 8192 || h > 4608 {
                return;
            }
            let chrome_key = (hwnd as usize, w, h);
            if self.cached_chrome_key != chrome_key {
                self.cached_chrome = chrome_insets(hwnd);
                self.cached_chrome_key = chrome_key;
            }
            let (side, top, bottom) = self.cached_chrome;
            let (x, y, cw, ch) = if w > side * 2 + 64 && h > top + bottom + 64 {
                (side, top, w - side * 2, h - top - bottom)
            } else {
                (0, 0, w, h)
            };
            if self.ensure_textures(cw, ch).is_err() {
                return;
            }
            let Some(Reduce { tex: reduce, view, level, .. }) = self.reduce.as_ref() else { return };
            let Some(read) = self.reads[self.next].as_ref() else { return };
            let crop = D3D11_BOX { left: x, top: y, front: 0, right: x + cw, bottom: y + ch, back: 1 };
            unsafe {
                if let Some(view) = view {
                    self.ctx.CopySubresourceRegion(reduce, 0, 0, 0, 0, &src_tex, 0, Some(&crop));
                    self.ctx.GenerateMips(view);
                    self.ctx.CopySubresourceRegion(read, 0, 0, 0, 0, reduce, *level, None);
                } else {
                    self.ctx.CopySubresourceRegion(read, 0, 0, 0, 0, &src_tex, 0, Some(&crop));
                }
                self.ctx.Flush();
            }
            self.pending.push_back(self.next);
            self.next = (self.next + 1) % READS;
        }

        fn read_newest(&mut self, out: &mut Vec<u8>) -> Option<(u32, u32)> {
            let Reduce { size: (w, h), level, .. } = self.reduce.as_ref()?;
            let (w, h) = (((w >> level).max(1)) as usize, ((h >> level).max(1)) as usize);
            let mut got = None;
            while let Some(&slot) = self.pending.front() {
                let tex = self.reads[slot].as_ref()?.clone();
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                let ready = unsafe { self.ctx.Map(&tex, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut mapped)) };
                if ready.is_err() {
                    break;
                }
                self.pending.pop_front();
                if let Some((old, _)) = got.replace((tex, mapped)) {
                    unsafe { self.ctx.Unmap(&old, 0) };
                }
            }
            let (tex, mapped) = got?;
            out.resize(w * h * 4, 0);
            for (y, row) in out.chunks_exact_mut(w * 4).enumerate() {
                // SAFETY: a mapped texture of h rows, RowPitch apart, w pixels each.
                let src = unsafe { std::slice::from_raw_parts((mapped.pData as *const u8).add(y * mapped.RowPitch as usize), w * 4) };
                for (d, s) in row.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                    let bgra = u32::from_le_bytes(*s);
                    let rgba = (bgra & 0x0000_FF00) | ((bgra >> 16) & 0xFF) | ((bgra & 0xFF) << 16) | 0xFF00_0000;
                    *d = rgba.to_le_bytes();
                }
            }
            unsafe { self.ctx.Unmap(&tex, 0) };
            Some((w as u32, h as u32))
        }
    }
    impl Drop for WgcCapture {
        fn drop(&mut self) {
            let _ = self._session.Close();
            let _ = self.pool.Close();
        }
    }
}

/// The mod's libretro buttons and sticks as the XInput pad an external
/// emulator reads. Triggers keep their travel (`lt`, `rt`) when the player
/// bound them to triggers, else they are all or nothing.
pub fn xinput_from_retro(buttons: u32, sticks: [i16; 4], lt: u8, rt: u8) -> vs5_pad::Gamepad {
    // By libretro bit: B, Y, Select, Start, Up, Down, Left, Right, A, X, L, R, L2, R2, L3, R3.
    const TO_XINPUT: [u16; 16] = [
        0x1000, 0x4000, 0x0020, 0x0010, 0x0001, 0x0002, 0x0004, 0x0008, 0x2000, 0x8000, 0x0100, 0x0200, 0, 0, 0x0040, 0x0080,
    ];
    let trigger = |bit: u32, travel: u8| if buttons & (1 << bit) != 0 { if travel == 0 { 255 } else { travel } } else { travel };
    vs5_pad::Gamepad {
        buttons: TO_XINPUT.iter().enumerate().filter(|(i, _)| buttons & (1 << i) != 0).fold(0, |all, (_, b)| all | b),
        lt: trigger(12, lt),
        rt: trigger(13, rt),
        lx: sticks[0],
        // libretro's y is down-positive, XInput's up-positive.
        ly: sticks[1].saturating_neg(),
        rx: sticks[2],
        ry: sticks[3].saturating_neg(),
    }
}

/// Puts VIbeStation5's `xinput1_4.dll` beside an emulator and points it at
/// the mod's pads. Without the DLL the emulator reads the controller itself.
#[cfg(windows)]
fn feed_pads(cmd: &mut Command, emulator_dir: &Path) {
    let Some(shim) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("vs5-xinput.dll"))).filter(|p| p.is_file()) else {
        return;
    };
    let dest = emulator_dir.join("xinput1_4.dll");
    let Ok(ours) = std::fs::read(&shim) else { return };
    if std::fs::read(&dest).ok().as_deref() != Some(&ours) && std::fs::write(&dest, &ours).is_err() {
        return;
    }
    if std::env::var_os(vs5_pad::NAME_VAR).is_none() {
        cmd.env(vs5_pad::NAME_VAR, vs5_pad::SHM_NAME);
    }
    // SDL has five other ways to find the same controller; leave it XInput,
    // or the emulator sees the pad twice and may pick the wrong one.
    for off in ["SDL_JOYSTICK_HIDAPI", "SDL_JOYSTICK_RAWINPUT", "SDL_JOYSTICK_WGI", "SDL_JOYSTICK_GAMEINPUT", "SDL_JOYSTICK_DIRECTINPUT", "SDL_DIRECTINPUT_ENABLED"] {
        cmd.env(off, "0");
    }
    cmd.env("SDL_XINPUT_ENABLED", "1");
}

#[cfg(windows)]
pub fn foreground_hwnd_raw() -> usize {
    unsafe { win::GetForegroundWindow() as usize }
}

#[cfg(windows)]
pub fn terminate_child(pid: u32) {
    win::terminate_pid(pid);
}

/// Launches a standalone emulator executable (such as `eden-cli.exe` / Lichii)
/// with `game` as its argument and streams its DWM-composited frames via
/// Windows Graphics Capture into `shared.frame`.
#[cfg(windows)]
pub fn start_external(exe: PathBuf, game: PathBuf, core_name: String, shared: Arc<Shared>) -> Result<crate::Session, String> {
    let host_hwnd_raw = foreground_hwnd_raw();
    start_external_with_host(exe, game, core_name, shared, host_hwnd_raw)
}

/// Prepares Lichii (`eden-cli.exe`) for smooth, non-blocking TV streaming:
/// 1. Creates `lichii-cache.v2.bin.booting` beside any cached title's shader
///    cache v2 so `eden-cli.exe` skips its 20,000+ pipeline synchronous
///    main-thread boot stall (`SDL_AppInit` -> `LoadPipelinesV2` -> `boot.Wait()`,
///    which takes 85+ seconds alongside the base title and makes Windows flag Lichii as
///    "Not Responding"). Lichii still loads its 2.59 GB shader cache metadata,
///    uses NVIDIA's driver cache, and compiles needed shaders asynchronously.
/// 2. Copies ONLY the `player_0_*` Xbox/SDL gamepad bindings from `qt-config.ini`
///    into `sdl2-config.ini` (never touching resolution/docked settings).
/// 3. Replaces heavy FSR 3 (`scaling_filter=15`) + FXAA (`anti_aliasing=1`) with
///    lightweight Bilinear (`scaling_filter=1`) + AA off (`anti_aliasing=0`),
///    saving significant RTX GPU headroom while keeping the exact same 1x
///    handheld picture on the 512x288 TV screen.
#[cfg(windows)]
fn prepare_lichii_for_tv() {
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let lichii_root = PathBuf::from(appdata).join("lichii");

    // 1. Skip synchronous 20,000-pipeline main-thread boot stall.
    let shader_root = lichii_root.join("cache").join("shader");
    if let Ok(entries) = std::fs::read_dir(&shader_root) {
        for entry in entries.flatten() {
            let cache_v2 = entry.path().join("lichii-cache.v2.bin");
            if cache_v2.is_file() {
                let marker = entry.path().join("lichii-cache.v2.bin.booting");
                if !marker.exists() {
                    let _ = std::fs::write(&marker, []);
                }
            }
        }
    }

    // 2. Sync player_0_* Xbox controls + drop FSR 3 / FXAA overhead in sdl2-config.ini.
    let cfg_dir = lichii_root.join("config");
    let qt_path = cfg_dir.join("qt-config.ini");
    let sdl_path = cfg_dir.join("sdl2-config.ini");
    let Ok(sdl_text) = std::fs::read_to_string(&sdl_path) else {
        return;
    };
    let mut qt_p0: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if let Ok(qt_text) = std::fs::read_to_string(&qt_path) {
        for line in qt_text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let key = k.trim();
            if key.starts_with("player_0_") && (v.contains("engine:sdl") || key.ends_with("\\default")) {
                qt_p0.insert(key.to_string(), line.to_string());
            }
        }
    }
    let has_qt_sdl = qt_p0.values().any(|v| v.contains("engine:sdl"));

    let mut out = String::with_capacity(sdl_text.len() + 256);
    let mut changed = false;
    for line in sdl_text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if has_qt_sdl && key.starts_with("player_0_") && !val.contains("engine:sdl") {
                if let Some(replacement) = qt_p0.get(key) {
                    out.push_str(replacement);
                    out.push('\n');
                    changed = true;
                    continue;
                }
            }
            // Replace heavy FSR 3 (15) with Bilinear (1) so Lichii doesn't burn
            // extra GPU compute passes on frames downscaled onto the in-game TV.
            if key == "scaling_filter" && val == "15" {
                out.push_str("scaling_filter=1\n");
                changed = true;
                continue;
            }
            if key == "anti_aliasing" && val != "0" {
                out.push_str("anti_aliasing=0\n");
                changed = true;
                continue;
            }
            if key == "anti_aliasing\\default" && val == "true" {
                out.push_str("anti_aliasing\\default=false\n");
                changed = true;
                continue;
            }
            // Mailbox VSync (1) avoids 1-2 frames of FIFO swapchain queuing behind the base title.
            if key == "use_vsync" && val == "2" {
                out.push_str("use_vsync=1\n");
                changed = true;
                continue;
            }
            if key == "use_vsync\\default" && val == "true" {
                out.push_str("use_vsync\\default=false\n");
                changed = true;
                continue;
            }
            // Trim high-frequency HW.GPU:Info log spam while keeping Core:Info and
            // Render.Vulkan:Info intact for LichiiLogWatcher's shader progress pill.
            if key == "log_filter" && val == "*:Info" {
                out.push_str("log_filter=*:Warning Core:Info Render.Vulkan:Info\n");
                changed = true;
                continue;
            }
            if key == "log_filter\\default" && val == "true" {
                out.push_str("log_filter\\default=false\n");
                changed = true;
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    if changed {
        let _ = std::fs::write(&sdl_path, out);
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExternalKind {
    Lichii,
    Cemu,
    Xenia,
    Xemu,
    PcGame,
    Generic,
}

#[cfg(windows)]
impl ExternalKind {
    fn from_exe(exe: &Path) -> Self {
        let name = exe
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name == "pc" {
            Self::PcGame
        } else if name.contains("eden") || name.contains("lichii") {
            Self::Lichii
        } else if name.contains("cemu") {
            Self::Cemu
        } else if name.contains("xenia") {
            Self::Xenia
        } else if name.contains("xemu") {
            Self::Xemu
        } else {
            Self::Generic
        }
    }

    fn boot_label(self) -> &'static str {
        match self {
            Self::Lichii => "Starting Lichii...",
            Self::Cemu => "Starting Cemu...",
            Self::Xenia => "Starting Xenia...",
            Self::Xemu => "Starting xemu...",
            Self::PcGame => "Starting PC Game...",
            Self::Generic => "Starting Emulator...",
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct PcGameInputOpts {
    /// `None`: only for a game that does not read controllers itself.
    controller_to_mk: Option<bool>,
    mouse_speed: f32,
}

#[cfg(windows)]
impl Default for PcGameInputOpts {
    fn default() -> Self {
        Self { controller_to_mk: None, mouse_speed: 1.0 }
    }
}

/// Builds a `Command` for a native PC / Steam / DRM-free game entry:
/// - `steam::<appid>::<exe_path>` -> launches `<exe_path>` directly with `SteamAppId`
/// - `*.lnk` -> resolves target executable, args, and working dir via `IShellLinkW`
/// - `*.pc`  -> parses `exe=`, optional `args=`, `dir=`, `appid=`, `input=mk|native`, `mouse_speed=`
/// - `*.exe` / `*.cmd` / `*.bat` -> launches directly
#[cfg(windows)]
fn build_pc_game_command(game: &Path) -> Result<(Command, PcGameInputOpts), String> {
    let mut opts = PcGameInputOpts::default();
    let raw = game.to_string_lossy();
    if let Some(rest) = raw.strip_prefix("steam::") {
        let (appid, exe_str) = rest
            .split_once("::")
            .ok_or_else(|| "invalid Steam game entry".to_string())?;
        let exe_path = PathBuf::from(exe_str);
        if !exe_path.is_file() {
            return Err(format!("PC game executable not found: {}", exe_path.display()));
        }
        let mut cmd = Command::new(&exe_path);
        if let Some(dir) = exe_path.parent() {
            cmd.current_dir(dir);
        }
        cmd.env("SteamAppId", appid);
        cmd.env("SteamGameId", appid);
        cmd.env("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
        return Ok((cmd, opts));
    }

    let ext = game
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "lnk" => {
            let (target, args, work_dir) = win::resolve_lnk(game)
                .ok_or_else(|| format!("could not resolve shortcut: {}", game.display()))?;
            if !target.is_file() {
                return Err(format!("shortcut target not found: {}", target.display()));
            }
            let mut cmd = Command::new(&target);
            if let Some(dir) = work_dir.or_else(|| target.parent().map(Path::to_path_buf)) {
                cmd.current_dir(dir);
            }
            for arg in args.split_whitespace() {
                cmd.arg(arg);
            }
            cmd.env("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
            Ok((cmd, opts))
        }
        "pc" => {
            let text = std::fs::read_to_string(game)
                .map_err(|e| format!("could not read {}: {e}", game.display()))?;
            let mut exe_path: Option<PathBuf> = None;
            let mut work_dir: Option<PathBuf> = None;
            let mut args_str = String::new();
            let mut appid: Option<String> = None;
            for line in text.lines() {
                let Some((k, v)) = line.split_once('=') else { continue };
                match k.trim().to_ascii_lowercase().as_str() {
                    "exe" => exe_path = Some(PathBuf::from(v.trim().trim_matches('"'))),
                    "dir" | "workdir" => work_dir = Some(PathBuf::from(v.trim().trim_matches('"'))),
                    "args" => args_str = v.trim().to_string(),
                    "appid" | "steamappid" => appid = Some(v.trim().to_string()),
                    "input" | "controller_to_mk" => {
                        let low = v.trim().to_ascii_lowercase();
                        if matches!(low.as_str(), "native" | "controller" | "xinput" | "off" | "false" | "0") {
                            opts.controller_to_mk = Some(false);
                        } else if matches!(low.as_str(), "mk" | "keyboard" | "mouse" | "on" | "true" | "1") {
                            opts.controller_to_mk = Some(true);
                        }
                    }
                    "mouse_speed" => {
                        if let Ok(sp) = v.trim().parse::<f32>() {
                            opts.mouse_speed = sp.clamp(0.2, 4.0);
                        }
                    }
                    _ => {}
                }
            }
            let exe_path = exe_path.ok_or_else(|| format!("missing exe= in {}", game.display()))?;
            if !exe_path.is_file() {
                return Err(format!("PC game executable not found: {}", exe_path.display()));
            }
            let mut cmd = Command::new(&exe_path);
            if let Some(dir) = work_dir.or_else(|| exe_path.parent().map(Path::to_path_buf)) {
                cmd.current_dir(dir);
            }
            for arg in args_str.split_whitespace() {
                cmd.arg(arg);
            }
            if let Some(id) = appid {
                cmd.env("SteamAppId", &id);
                cmd.env("SteamGameId", &id);
            }
            cmd.env("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
            Ok((cmd, opts))
        }
        "cmd" | "bat" => {
            let mut cmd = Command::new("cmd.exe");
            if let Some(dir) = game.parent() {
                cmd.current_dir(dir);
            }
            cmd.arg("/C").arg(game);
            cmd.env("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
            Ok((cmd, opts))
        }
        _ => {
            if !game.is_file() {
                return Err(format!("PC game not found: {}", game.display()));
            }
            let mut cmd = Command::new(game);
            if let Some(dir) = game.parent() {
                cmd.current_dir(dir);
            }
            cmd.env("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
            Ok((cmd, opts))
        }
    }
}

/// Whether a DLL is one that a game reads controllers through.
fn reads_pads(module: &str) -> bool {
    ["xinput", "sdl2", "sdl3", "gameinput", "windows.gaming.input"].iter().any(|m| module.starts_with(m))
}

/// Translates pad 0 into background Win32 keyboard & mouse window
/// messages (`PostMessageW`) for Mouse & Keyboard PC games running behind the
/// base title — never steals foreground focus or triggers base-title hotkeys.
#[cfg(windows)]
struct PcInputBridge {
    pads: vs5_pad::PadShare,
    /// `None` until the game shows whether it reads controllers itself.
    to_mk: Option<bool>,
    looked_at: Option<Instant>,
    started: Instant,
    mouse_speed: f32,
    held_keys: u32,
    lmb_down: bool,
    rmb_down: bool,
    cursor_nx: f32,
    cursor_ny: f32,
    last_cursor_activity: Option<Instant>,
    last_tick: Instant,
    focus_nudged_hwnd: *mut c_void,
}

#[cfg(windows)]
impl PcInputBridge {
    /// Table of `(virtual_key, is_extended)` indexed by bit position in `held_keys`.
    const KEY_TABLE: [(u32, bool); 18] = [
        (0x57, false), // 0:  W (Left Stick Up)
        (0x53, false), // 1:  S (Left Stick Down)
        (0x41, false), // 2:  A (Left Stick Left)
        (0x44, false), // 3:  D (Left Stick Right)
        (0x26, true),  // 4:  VK_UP (D-Pad Up)
        (0x28, true),  // 5:  VK_DOWN (D-Pad Down)
        (0x25, true),  // 6:  VK_LEFT (D-Pad Left)
        (0x27, true),  // 7:  VK_RIGHT (D-Pad Right)
        (0x20, false), // 8:  VK_SPACE (A)
        (0x1B, false), // 9:  VK_ESCAPE (B)
        (0x45, false), // 10: E (X)
        (0x52, false), // 11: R (Y)
        (0x51, false), // 12: Q (LB)
        (0x46, false), // 13: F (RB)
        (0xA0, false), // 14: VK_LSHIFT (L3)
        (0xA2, false), // 15: VK_LCONTROL (R3)
        (0x0D, false), // 16: VK_RETURN (Start)
        (0x09, false), // 17: VK_TAB (Back)
    ];

    fn new(opts: PcGameInputOpts) -> Option<Self> {
        if opts.controller_to_mk == Some(false) {
            return None;
        }
        let name = std::env::var(vs5_pad::NAME_VAR).unwrap_or_else(|_| vs5_pad::SHM_NAME.into());
        let pads = vs5_pad::PadShare::open(&name)?;
        Some(Self {
            pads,
            to_mk: opts.controller_to_mk,
            looked_at: None,
            started: Instant::now(),
            mouse_speed: opts.mouse_speed,
            held_keys: 0,
            lmb_down: false,
            rmb_down: false,
            cursor_nx: 0.5,
            cursor_ny: 0.5,
            last_cursor_activity: None,
            last_tick: Instant::now(),
            focus_nudged_hwnd: std::ptr::null_mut(),
        })
    }

    /// Whether to turn the pad into keyboard and mouse. A game that reads
    /// controllers itself would otherwise get every press twice.
    fn translates(&mut self, hwnd: *mut c_void) -> bool {
        if let Some(known) = self.to_mk {
            return known;
        }
        if self.looked_at.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.looked_at = Some(Instant::now());
            if win::window_modules(hwnd).iter().any(|m| reads_pads(m)) {
                self.to_mk = Some(false);
                return false;
            }
            // A game loads its controller support as it starts, if at all.
            if self.started.elapsed() > Duration::from_secs(20) {
                self.to_mk = Some(true);
            }
        }
        true
    }

    fn key_lparam(vk: u32, extended: bool, is_up: bool) -> isize {
        let scan = unsafe { win::MapVirtualKeyW(vk, win::MAPVK_VK_TO_VSC) } & 0xFF;
        let mut lp: u32 = 1 | (scan << 16);
        if extended {
            lp |= 1 << 24;
        }
        if is_up {
            lp |= (1 << 30) | (1 << 31);
        }
        lp as isize
    }

    fn client_cursor_lparam(&self, hwnd: *mut c_void) -> isize {
        let mut r = win::Rect::default();
        unsafe { win::GetClientRect(hwnd, &mut r) };
        let cw = (r.right - r.left).max(1) as f32;
        let ch = (r.bottom - r.top).max(1) as f32;
        let cx = (self.cursor_nx * (cw - 1.0)).round().clamp(0.0, cw - 1.0) as i32;
        let cy = (self.cursor_ny * (ch - 1.0)).round().clamp(0.0, ch - 1.0) as i32;
        (((cy & 0xFFFF) << 16) | (cx & 0xFFFF)) as isize
    }

    fn mk_flags(&self) -> usize {
        let mut f = 0usize;
        if self.lmb_down {
            f |= win::MK_LBUTTON;
        }
        if self.rmb_down {
            f |= win::MK_RBUTTON;
        }
        f
    }

    fn tick(&mut self, hwnd: *mut c_void) {
        if hwnd.is_null() {
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.05);
        self.last_tick = now;

        if !self.translates(hwnd) {
            self.release_all(hwnd);
            return;
        }
        let Some((_, gp)) = self.pads.get(0) else {
            self.release_all(hwnd);
            return;
        };

        let is_fg = unsafe { win::GetForegroundWindow() } == hwnd;

        // Nudge backgrounded Unity/Godot/SDL/Win32 windows into thinking they
        // are active so they process posted WM_KEYDOWN / WM_MOUSEMOVE events
        // even if foreground focus hasn't settled yet.
        if hwnd != self.focus_nudged_hwnd {
            unsafe {
                win::PostMessageW(hwnd, win::WM_ACTIVATE, win::WA_ACTIVE, 0);
                win::PostMessageW(hwnd, win::WM_SETFOCUS, 0, 0);
            }
            self.focus_nudged_hwnd = hwnd;
        }

        let b = gp.buttons;

        let mut desired: u32 = 0;
        if gp.ly > 7200 {
            desired |= 1 << 0; // W
        }
        if gp.ly < -7200 {
            desired |= 1 << 1; // S
        }
        if gp.lx < -7200 {
            desired |= 1 << 2; // A
        }
        if gp.lx > 7200 {
            desired |= 1 << 3; // D
        }
        if b & 0x0001 != 0 {
            desired |= 1 << 4; // Up
        }
        if b & 0x0002 != 0 {
            desired |= 1 << 5; // Down
        }
        if b & 0x0004 != 0 {
            desired |= 1 << 6; // Left
        }
        if b & 0x0008 != 0 {
            desired |= 1 << 7; // Right
        }
        if b & 0x1000 != 0 {
            desired |= 1 << 8; // A -> Space
        }
        if b & 0x2000 != 0 {
            desired |= 1 << 9; // B -> Escape
        }
        if b & 0x4000 != 0 {
            desired |= 1 << 10; // X -> E
        }
        if b & 0x8000 != 0 {
            desired |= 1 << 11; // Y -> R
        }
        if b & 0x0100 != 0 {
            desired |= 1 << 12; // LB -> Q
        }
        if b & 0x0200 != 0 {
            desired |= 1 << 13; // RB -> F
        }
        if b & 0x0040 != 0 {
            desired |= 1 << 14; // L3 -> LShift
        }
        if b & 0x0080 != 0 {
            desired |= 1 << 15; // R3 -> LCtrl
        }
        if b & 0x0010 != 0 {
            desired |= 1 << 16; // Start -> Enter
        }
        if b & 0x0020 != 0 {
            desired |= 1 << 17; // Back -> Tab
        }

        let changed = desired ^ self.held_keys;
        if changed != 0 {
            for (bit, &(vk, ext)) in Self::KEY_TABLE.iter().enumerate() {
                let mask = 1u32 << bit;
                if changed & mask != 0 {
                    let down = desired & mask != 0;
                    if is_fg {
                        win::send_key_input(vk, ext, down);
                    } else {
                        let msg = if down { win::WM_KEYDOWN } else { win::WM_KEYUP };
                        let lp = Self::key_lparam(vk, ext, !down);
                        unsafe {
                            win::PostMessageW(hwnd, msg, vk as usize, lp);
                        }
                    }
                }
            }
            self.held_keys = desired;
        }

        // Right Stick -> virtual mouse cursor inside the PC game's client rect
        // PLUS relative RawInput delta (`SendInput`) when focused for 3D camera look.
        let dz = 4500.0f32;
        let norm_axis = |v: i16| -> f32 {
            let fv = v as f32;
            let mag = fv.abs();
            if mag <= dz {
                0.0
            } else {
                let t = ((mag - dz) / (32767.0 - dz)).clamp(0.0, 1.0);
                // Smooth quadratic response: precise menu aiming + snappy panning.
                (t * t) * fv.signum()
            }
        };
        let dx = norm_axis(gp.rx);
        let dy = -norm_axis(gp.ry); // XInput Y is up-positive; Win32 Y is down-positive.
        if dx != 0.0 || dy != 0.0 {
            let speed = 0.75 * self.mouse_speed;
            self.cursor_nx = (self.cursor_nx + dx * speed * dt).clamp(0.0, 1.0);
            self.cursor_ny = (self.cursor_ny + dy * speed * dt).clamp(0.0, 1.0);
            let lp = self.client_cursor_lparam(hwnd);
            unsafe {
                win::PostMessageW(hwnd, win::WM_MOUSEMOVE, self.mk_flags(), lp);
            }
            if is_fg {
                let rel_scale = 900.0 * self.mouse_speed * dt;
                win::send_mouse_rel((dx * rel_scale).round() as i32, (dy * rel_scale).round() as i32);
            }
            self.last_cursor_activity = Some(now);
        }

        // RT -> Left Mouse Button, LT -> Right Mouse Button.
        let want_lmb = gp.rt > 85;
        if want_lmb != self.lmb_down {
            self.lmb_down = want_lmb;
            let lp = self.client_cursor_lparam(hwnd);
            let msg = if want_lmb { win::WM_LBUTTONDOWN } else { win::WM_LBUTTONUP };
            unsafe {
                win::PostMessageW(hwnd, msg, self.mk_flags(), lp);
            }
            self.last_cursor_activity = Some(now);
        }
        let want_rmb = gp.lt > 85;
        if want_rmb != self.rmb_down {
            self.rmb_down = want_rmb;
            let lp = self.client_cursor_lparam(hwnd);
            let msg = if want_rmb { win::WM_RBUTTONDOWN } else { win::WM_RBUTTONUP };
            unsafe {
                win::PostMessageW(hwnd, msg, self.mk_flags(), lp);
            }
            self.last_cursor_activity = Some(now);
        }
    }

    fn release_all(&mut self, hwnd: *mut c_void) {
        if hwnd.is_null() {
            self.held_keys = 0;
            self.lmb_down = false;
            self.rmb_down = false;
            return;
        }
        if self.held_keys != 0 {
            for (bit, &(vk, ext)) in Self::KEY_TABLE.iter().enumerate() {
                if self.held_keys & (1u32 << bit) != 0 {
                    win::send_key_input(vk, ext, false);
                    let lp = Self::key_lparam(vk, ext, true);
                    unsafe {
                        win::PostMessageW(hwnd, win::WM_KEYUP, vk as usize, lp);
                    }
                }
            }
            self.held_keys = 0;
        }
        if self.lmb_down {
            self.lmb_down = false;
            let lp = self.client_cursor_lparam(hwnd);
            unsafe {
                win::PostMessageW(hwnd, win::WM_LBUTTONUP, self.mk_flags(), lp);
            }
        }
        if self.rmb_down {
            self.rmb_down = false;
            let lp = self.client_cursor_lparam(hwnd);
            unsafe {
                win::PostMessageW(hwnd, win::WM_RBUTTONUP, self.mk_flags(), lp);
            }
        }
    }

    /// Draws a subtle white/black arrow pointer onto the captured RGBA frame
    /// for 3.5 s after Right Stick / mouse-click activity so M&K menus that
    /// rely on the OS cursor remain easy to aim on the in-game TV.
    fn draw_cursor_overlay(&self, rgba: &mut [u8], w: u32, h: u32) {
        const POINTER: [&str; 14] = [
            "B..........",
            "BB.........",
            "BWB........",
            "BWWB.......",
            "BWWWB......",
            "BWWWWB.....",
            "BWWWWWB....",
            "BWWWWWWB...",
            "BWWWWWWWB..",
            "BWWWWBBBBB.",
            "BWWBWB.....",
            "BWB.BWB....",
            "BB...BWB...",
            "B.....BB...",
        ];
        let Some(at) = self.last_cursor_activity else { return };
        if at.elapsed() > Duration::from_millis(3500) || w == 0 || h == 0 {
            return;
        }
        let bx = (self.cursor_nx * (w.saturating_sub(1)) as f32).round() as i32;
        let by = (self.cursor_ny * (h.saturating_sub(1)) as f32).round() as i32;
        for (ry, row) in POINTER.iter().enumerate() {
            let py = by + ry as i32;
            if py < 0 || py >= h as i32 {
                continue;
            }
            for (rx, ch) in row.bytes().enumerate() {
                if ch == b'.' {
                    continue;
                }
                let px = bx + rx as i32;
                if px < 0 || px >= w as i32 {
                    continue;
                }
                let idx = ((py as usize) * (w as usize) + (px as usize)) * 4;
                if idx + 3 < rgba.len() {
                    let c = if ch == b'W' { 255u8 } else { 16u8 };
                    rgba[idx] = c;
                    rgba[idx + 1] = c;
                    rgba[idx + 2] = c;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }
}

/// Lightweight non-blocking log/boot watcher for external emulators (Lichii,
/// Cemu, Xenia, xemu) that drives the compact centered shader/loading pill.
#[cfg(windows)]
struct ExternalLogWatcher {
    kind: ExternalKind,
    log_path: Option<PathBuf>,
    offset: u64,
    last_poll: Instant,
    boot_done: bool,
    stage_frac: f32,
    stage_label: String,
    runtime_until: Option<Instant>,
    runtime_label: String,
}

#[cfg(windows)]
impl ExternalLogWatcher {
    fn new(kind: ExternalKind, work_dir: Option<&Path>) -> Self {
        let log_path = match kind {
            ExternalKind::Lichii => std::env::var_os("APPDATA")
                .map(|a| PathBuf::from(a).join("lichii").join("log").join("eden_log.txt")),
            ExternalKind::Cemu => work_dir
                .map(|d| d.join("log.txt"))
                .filter(|p| p.exists())
                .or_else(|| {
                    std::env::var_os("APPDATA")
                        .map(|a| PathBuf::from(a).join("Cemu").join("log.txt"))
                }),
            ExternalKind::Xenia => work_dir.map(|d| d.join("xenia.log")),
            _ => None,
        };
        let stage_frac = match kind {
            ExternalKind::Lichii | ExternalKind::Cemu => 0.12,
            _ => -1.0,
        };
        Self {
            kind,
            log_path,
            offset: 0,
            last_poll: Instant::now() - Duration::from_secs(1),
            boot_done: false,
            stage_frac,
            stage_label: kind.boot_label().into(),
            runtime_until: None,
            runtime_label: String::new(),
        }
    }

    fn note_frame(&mut self, rgba: &[u8]) {
        if self.boot_done || rgba.len() < 16 {
            return;
        }
        // Sample 32 evenly spaced pixels; once the game actually draws a
        // non-black frame, mark boot complete so the boot bar hides cleanly.
        let px_count = rgba.len() / 4;
        let step = (px_count / 32).max(1);
        let mut lit = 0usize;
        for i in (0..px_count).step_by(step) {
            let p = i * 4;
            if rgba[p] > 10 || rgba[p + 1] > 10 || rgba[p + 2] > 10 {
                lit += 1;
            }
        }
        if lit >= 4 {
            self.boot_done = true;
        }
    }

    fn poll(&mut self, shared: &Shared) {
        if self.last_poll.elapsed() < Duration::from_millis(200) {
            return;
        }
        self.last_poll = Instant::now();

        if let Some(path) = &self.log_path {
            if let Ok(mut f) = std::fs::File::open(path) {
                use std::io::{Read, Seek, SeekFrom};
                if let Ok(len) = f.metadata().map(|m| m.len()) {
                    if len < self.offset {
                        self.offset = 0;
                    }
                    if len > self.offset && f.seek(SeekFrom::Start(self.offset)).is_ok() {
                        let to_read = (len - self.offset).min(64 * 1024) as usize;
                        let mut buf = vec![0u8; to_read];
                        if let Ok(n) = f.read(&mut buf) {
                            self.offset += n as u64;
                            let text = String::from_utf8_lossy(&buf[..n]);
                            for line in text.lines() {
                                match self.kind {
                                    ExternalKind::Lichii => {
                                        if line.contains("Loading ") && line.contains("core\\core.cpp") {
                                            self.stage_frac = self.stage_frac.max(0.28);
                                            self.stage_label = "Loading Title & Patches...".into();
                                        } else if line.contains("Available VRAM:") {
                                            self.stage_frac = self.stage_frac.max(0.48);
                                            self.stage_label = "Initializing Vulkan GPU...".into();
                                        } else if line.contains("LoadDiskResources: Shader cache v2:") {
                                            self.stage_frac = self.stage_frac.max(0.68);
                                            self.stage_label = "Loading Shader Cache...".into();
                                        } else if let Some(pos) = line.find("Total Pipeline Count: ") {
                                            let count: usize = line[pos + 22..]
                                                .split_whitespace()
                                                .next()
                                                .and_then(|s| s.parse().ok())
                                                .unwrap_or(0);
                                            if count > 0 {
                                                self.stage_frac = self.stage_frac.max(0.78);
                                                self.stage_label = format!("Compiling {count} Shaders...");
                                            }
                                        } else if line.contains("Shader cache v2 boot load:") {
                                            self.stage_frac = self.stage_frac.max(0.92);
                                            self.stage_label = "Starting Emulation...".into();
                                        } else if let Some(pos) = line.find("Runtime pipelines in the last 10 s: ") {
                                            let built: usize = line[pos + 36..]
                                                .split_whitespace()
                                                .next()
                                                .and_then(|s| s.parse().ok())
                                                .unwrap_or(0);
                                            if built > 0 {
                                                self.runtime_label = format!("Compiling Shaders (+{built})");
                                                self.runtime_until = Some(Instant::now() + Duration::from_millis(2500));
                                            }
                                        }
                                    }
                                    ExternalKind::Cemu => {
                                        if line.contains("Init Vulkan") || line.contains("Using Vulkan") {
                                            self.stage_frac = self.stage_frac.max(0.35);
                                            self.stage_label = "Initializing Vulkan...".into();
                                        } else if line.contains("ShaderCache") || line.contains("pipeline cache") {
                                            self.stage_frac = self.stage_frac.max(0.72);
                                            self.stage_label = "Loading Shader Cache...".into();
                                        } else if line.contains("Recompiler") || line.contains("Starting") {
                                            self.stage_frac = self.stage_frac.max(0.90);
                                            self.stage_label = "Starting Wii U Title...".into();
                                        }
                                    }
                                    ExternalKind::Xenia
                                        if line.contains("Skipping draw - pipeline not ready") =>
                                    {
                                        self.runtime_label = "Compiling Shaders...".into();
                                        self.runtime_until = Some(Instant::now() + Duration::from_millis(2000));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut sp = shared.shader_progress.lock().unwrap();
        if !self.boot_done {
            sp.active = true;
            sp.fraction = self.stage_frac;
            sp.label.clone_from(&self.stage_label);
        } else if let Some(until) = self.runtime_until {
            if Instant::now() < until {
                sp.active = true;
                sp.fraction = -1.0;
                sp.label.clone_from(&self.runtime_label);
            } else {
                self.runtime_until = None;
                sp.active = false;
            }
        } else if sp.active {
            sp.active = false;
        }
    }
}

/// Pre-configures Xenia Canary so first-run prompts are skipped, VSync +
/// patches are enabled, and any Title Updates placed in
/// `roms\xbox360\updates\<TitleID>\` are synced into Xenia's `content\` tree.
#[cfg(windows)]
fn prepare_xenia_for_tv(work_dir: Option<&Path>, game: &Path) {
    let Some(dir) = work_dir else { return };
    // Portable mode keeps Xenia's config & content self-contained inside cores\xenia\.
    let portable = dir.join("portable.txt");
    if !portable.exists() {
        let _ = std::fs::write(&portable, "");
    }
    let cfg = dir.join("xenia-canary.config.toml");
    if !cfg.exists() {
        let default_cfg = "\
[APU]\napu = \"any\"\n\n\
[Content]\nlicense_mask = 1\n\n\
[Display]\nfullscreen = true\npresent_letterbox = true\n\n\
[GPU]\ngpu = \"d3d12\"\nvsync = true\nmount_cache = true\nasync_shader_compilation = true\nclear_memory_page_state = false\ngpu_allow_invalid_upload_range = true\n\n\
[General]\napply_patches = true\ncheck_for_updates = false\ndiscord = false\n\n\
[UI]\nshow_achievement_notification = false\n";
        let _ = std::fs::write(&cfg, default_cfg);
    }
    // Sync optional Title Updates from `roms\xbox360\updates\<TitleID>\*` -> `cores\xenia\content\<TitleID>\000B0000\`.
    if let Some(roms_dir) = game.parent() {
        let updates_dir = roms_dir.join("updates");
        if let Ok(entries) = std::fs::read_dir(&updates_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    if let Some(title_id) = p.file_name().and_then(|s| s.to_str()) {
                        let dst_tu = dir.join("content").join(title_id).join("000B0000");
                        let _ = std::fs::create_dir_all(&dst_tu);
                        if let Ok(files) = std::fs::read_dir(&p) {
                            for f in files.flatten() {
                                let fp = f.path();
                                if fp.is_file() {
                                    if let Some(fname) = fp.file_name() {
                                        let target = dst_tu.join(fname);
                                        if !target.exists() {
                                            let _ = std::fs::copy(&fp, &target);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Pre-configures Cemu on first run (skips the Getting Started wizard, selects
/// Vulkan, disables update popups, and writes a default XInput GamePad profile
/// if none exists yet).
#[cfg(windows)]
fn prepare_cemu_for_tv(work_dir: Option<&Path>) {
    let Some(dir) = work_dir else { return };
    let settings = dir.join("settings.xml");
    if !settings.exists() {
        let xml = "\
<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<content>\n\
    <check_update>false</check_update>\n\
    <gp_download>false</gp_download>\n\
    <use_discord_presence>false</use_discord_presence>\n\
    <fullscreen>false</fullscreen>\n\
    <Graphic>\n\
        <api>1</api>\n\
        <VSync>1</VSync>\n\
        <GX2DrawdoneSync>true</GX2DrawdoneSync>\n\
        <AsyncCompile>true</AsyncCompile>\n\
    </Graphic>\n\
</content>\n";
        let _ = std::fs::write(&settings, xml);
    }
    let prof_dir = dir.join("controllerProfiles");
    let prof0 = prof_dir.join("controller0.xml");
    if !prof0.exists() {
        let _ = std::fs::create_dir_all(&prof_dir);
        let ctrl_xml = "\
<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<emulated_controller>\n\
    <type>Wii U GamePad</type>\n\
    <controller>\n\
        <api>XInput</api>\n\
        <uuid>0</uuid>\n\
        <display_name>Controller 1</display_name>\n\
        <mappings>\n\
            <entry><mapping>1</mapping><button>12</button></entry>\n\
            <entry><mapping>2</mapping><button>13</button></entry>\n\
            <entry><mapping>3</mapping><button>14</button></entry>\n\
            <entry><mapping>4</mapping><button>15</button></entry>\n\
            <entry><mapping>5</mapping><button>8</button></entry>\n\
            <entry><mapping>6</mapping><button>9</button></entry>\n\
            <entry><mapping>7</mapping><button>42</button></entry>\n\
            <entry><mapping>8</mapping><button>43</button></entry>\n\
            <entry><mapping>9</mapping><button>4</button></entry>\n\
            <entry><mapping>10</mapping><button>5</button></entry>\n\
            <entry><mapping>11</mapping><button>0</button></entry>\n\
            <entry><mapping>12</mapping><button>1</button></entry>\n\
            <entry><mapping>13</mapping><button>2</button></entry>\n\
            <entry><mapping>14</mapping><button>3</button></entry>\n\
            <entry><mapping>15</mapping><button>6</button></entry>\n\
            <entry><mapping>16</mapping><button>7</button></entry>\n\
            <entry><mapping>17</mapping><button>39</button></entry>\n\
            <entry><mapping>18</mapping><button>45</button></entry>\n\
            <entry><mapping>19</mapping><button>44</button></entry>\n\
            <entry><mapping>20</mapping><button>38</button></entry>\n\
            <entry><mapping>21</mapping><button>41</button></entry>\n\
            <entry><mapping>22</mapping><button>47</button></entry>\n\
            <entry><mapping>23</mapping><button>46</button></entry>\n\
            <entry><mapping>24</mapping><button>40</button></entry>\n\
        </mappings>\n\
    </controller>\n\
</emulated_controller>\n";
        let _ = std::fs::write(&prof0, ctrl_xml);
    }
}

/// Pre-configures xemu on first run, auto-wiring any MCPX boot ROM, flash BIOS,
/// and HDD image found inside `VIbeStation5\system\xbox\`.
#[cfg(windows)]
fn prepare_xemu_for_tv(work_dir: Option<&Path>) {
    let Some(dir) = work_dir else { return };
    let cfg = dir.join("xemu.toml");
    if cfg.exists() {
        return;
    }
    let sys_xbox = dir
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("system").join("xbox"));
    let mut bootrom = String::new();
    let mut flashrom = String::new();
    let mut hdd = String::new();
    if let Some(sx) = sys_xbox {
        if let Ok(rd) = std::fs::read_dir(&sx) {
            for entry in rd.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let low = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
                let esc = p.to_string_lossy().replace('\\', "\\\\");
                if low.contains("mcpx") && bootrom.is_empty() {
                    bootrom = esc;
                } else if low.ends_with(".qcow2") && hdd.is_empty() {
                    hdd = esc;
                } else if (low.contains("complex") || low.contains("bios") || low.contains("cromwell") || low.ends_with(".bin"))
                    && !low.contains("mcpx")
                    && flashrom.is_empty()
                {
                    flashrom = esc;
                }
            }
        }
    }
    let toml = format!(
        "[general]\nshow_welcome = false\nskip_boot_anim = false\n\n\
         [general.updates]\ncheck = false\n\n\
         [sys.files]\nbootrom_path = '{bootrom}'\nflashrom_path = '{flashrom}'\nhdd_path = '{hdd}'\n\n\
         [display]\nrenderer = 'VULKAN'\n\n\
         [input]\nauto_bind = true\n"
    );
    let _ = std::fs::write(&cfg, toml);
}

#[cfg(windows)]
pub fn start_external_with_host(
    exe: PathBuf,
    game: PathBuf,
    core_name: String,
    shared: Arc<Shared>,
    host_hwnd_raw: usize,
) -> Result<crate::Session, String> {
    let kind = ExternalKind::from_exe(&exe);
    if kind != ExternalKind::PcGame && !exe.is_file() {
        return Err(format!("external emulator not found: {}", exe.display()));
    }
    let work_dir = exe.parent().map(Path::to_path_buf);
    *shared.status.lock().unwrap() = Status::Loading;

    let (mut cmd, pc_input_opts) = if kind == ExternalKind::PcGame {
        build_pc_game_command(&game)?
    } else {
        match kind {
            ExternalKind::Lichii => prepare_lichii_for_tv(),
            ExternalKind::Xenia => prepare_xenia_for_tv(work_dir.as_deref(), &game),
            ExternalKind::Cemu => prepare_cemu_for_tv(work_dir.as_deref()),
            ExternalKind::Xemu => prepare_xemu_for_tv(work_dir.as_deref()),
            _ => {}
        }
        let mut c = Command::new(&exe);
        if let Some(dir) = &work_dir {
            c.current_dir(dir);
        }
        c.env("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
        if let Some(dir) = &work_dir {
            feed_pads(&mut c, dir);
        }
        match kind {
            ExternalKind::Lichii => {
                // Eliminate 8 ms/frame GPU-thread shader-wait stalls during menu/intro/gameplay
                // while keeping Lichii's safe RT/Z-pass draw heuristic intact.
                c.env("EDEN_NX2_ASYNC_DISCARD", "1");
                c.arg("-g").arg(&game);
            }
            ExternalKind::Cemu => {
                c.arg("-g").arg(&game);
            }
            ExternalKind::Xenia => {
                // Fullscreen hides Xenia's top menu bar; keep async shaders on and allow
                // invalid GPU upload ranges so vertex buffers aren't rejected mid-scene.
                c.arg("--fullscreen=true")
                    .arg("--vsync=true")
                    .arg("--async_shader_compilation=true")
                    .arg("--clear_memory_page_state=false")
                    .arg("--gpu_allow_invalid_upload_range=true")
                    .arg(&game);
            }
            ExternalKind::Xemu => {
                c.arg("-dvd_path").arg(&game);
            }
            ExternalKind::PcGame | ExternalKind::Generic => {
                c.arg(&game);
            }
        }
        (c, PcGameInputOpts { controller_to_mk: Some(false), mouse_speed: 1.0 })
    };
    let mut child: Child = cmd.spawn().map_err(|e| format!("could not launch {}: {e}", exe.display()))?;
    let pid = child.id();
    win::disable_background_throttling(pid);

    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let shared_loop = shared.clone();

    let thread = std::thread::Builder::new()
        .name("vibestation5-ext".into())
        .spawn(move || {
            unsafe { win::timeBeginPeriod(1) };
            let mut hwnd: *mut c_void = std::ptr::null_mut();
            let mut wgc: Option<win::WgcCapture> = None;
            let mut rgba = Vec::new();
            let mut seq: u64 = 0;
            let start_at = Instant::now();
            let mut last_park = Instant::now();
            let mut log_watcher = ExternalLogWatcher::new(kind, work_dir.as_deref());
            let mut pc_input = if kind == ExternalKind::PcGame {
                PcInputBridge::new(pc_input_opts)
            } else {
                None
            };
            let mut host_topmost = win::HostTopmostGuard::new(host_hwnd_raw as *mut c_void);
            let mut was_paused = false;
            let trace = std::env::var_os("VS5_RETRO_TRACE").is_some();

            *shared_loop.shader_progress.lock().unwrap() = ShaderProgress {
                active: true,
                fraction: log_watcher.stage_frac,
                label: kind.boot_label().into(),
            };
            *shared_loop.status.lock().unwrap() = Status::Running { core: core_name, fps: 60.0 };

            while !stop_flag.load(Ordering::Relaxed) {
                if let Some(req) = shared_loop.state_req.lock().unwrap().take() {
                    let (slot, is_save) = match req {
                        StateRequest::Save { slot, .. } => (slot, true),
                        StateRequest::Load { slot, .. } => (slot, false),
                    };
                    *shared_loop.state_outcome.lock().unwrap() = Some(StateOutcome {
                        slot,
                        is_save,
                        ok: false,
                        message: "Save states not supported on external emulator".into(),
                    });
                }

                if shared_loop.paused.load(Ordering::Acquire) {
                    if !was_paused {
                        was_paused = true;
                        if let Some(bridge) = pc_input.as_mut() {
                            bridge.release_all(hwnd);
                        }
                        if kind == ExternalKind::PcGame {
                            host_topmost.release();
                        }
                    }
                    std::thread::sleep(Duration::from_millis(25));
                    continue;
                }
                if was_paused {
                    was_paused = false;
                    if kind == ExternalKind::PcGame && !hwnd.is_null() {
                        host_topmost.engage(hwnd);
                    }
                }

                if let Ok(Some(exit)) = child.try_wait() {
                    if trace {
                        eprintln!("[vs5-ext] child exited: {exit}");
                    }
                    *shared_loop.status.lock().unwrap() = if exit.success() {
                        Status::Stopped
                    } else {
                        Status::Failed(format!("External emulator exited ({exit})"))
                    };
                    break;
                }

                if start_at.elapsed() < Duration::from_secs(15) && last_park.elapsed() > Duration::from_millis(400) {
                    win::auto_accept_startup_dialogs(pid);
                }

                if hwnd.is_null() || unsafe { win::IsWindow(hwnd) } == 0 {
                    wgc = None;
                    hwnd = win::find_window(pid);
                    if !hwnd.is_null() {
                        match win::WgcCapture::start(hwnd) {
                            Ok(cap) => {
                                win::hide_from_taskbar(hwnd);
                                if kind == ExternalKind::PcGame {
                                    host_topmost.engage(hwnd);
                                } else {
                                    win::cloak_behind_game(hwnd, host_hwnd_raw as *mut c_void);
                                }
                                if trace {
                                    let mut cls = [0u16; 64];
                                    let mut ttl = [0u16; 128];
                                    let cl = unsafe { win::GetClassNameW(hwnd, cls.as_mut_ptr(), 64) }.max(0) as usize;
                                    let tl = unsafe { win::GetWindowTextW(hwnd, ttl.as_mut_ptr(), 128) }.max(0) as usize;
                                    let mut rc = win::Rect::default();
                                    unsafe { win::GetClientRect(hwnd, &mut rc) };
                                    eprintln!(
                                        "[vs5-ext] WGC attached to hwnd={hwnd:?} class='{}' title='{}' client={}x{}",
                                        String::from_utf16_lossy(&cls[..cl]),
                                        String::from_utf16_lossy(&ttl[..tl]),
                                        rc.right - rc.left,
                                        rc.bottom - rc.top
                                    );
                                }
                                wgc = Some(cap);
                            }
                            Err(e) => {
                                if trace {
                                    eprintln!("[vs5-ext] WGC start deferred: {e}");
                                }
                                hwnd = std::ptr::null_mut();
                            }
                        }
                    } else if start_at.elapsed() > Duration::from_secs(20) {
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                }

                if let Some(cap) = wgc.as_mut() {
                    if let Some(bridge) = pc_input.as_mut() {
                        bridge.tick(hwnd);
                    }
                    if last_park.elapsed() > Duration::from_millis(500) && !hwnd.is_null() {
                        if kind == ExternalKind::PcGame {
                            // Keep the base title visually on top while ensuring the PC
                            // game keeps foreground focus for native M&K/RawInput/XInput.
                            if unsafe { win::GetForegroundWindow() } != hwnd {
                                host_topmost.engage(hwnd);
                            }
                        } else if unsafe { win::GetForegroundWindow() } == hwnd {
                            // Only re-park if the emulator actually stole foreground focus;
                            // avoid spamming SetWindowPos while Vulkan shaders are loading.
                            win::cloak_behind_game(hwnd, host_hwnd_raw as *mut c_void);
                        }
                        last_park = Instant::now();
                    }
                    if let Some((w, h)) = cap.try_capture_rgba(hwnd, &mut rgba) {
                        if let Some(bridge) = pc_input.as_ref() {
                            bridge.draw_cursor_overlay(&mut rgba, w, h);
                        }
                        log_watcher.note_frame(&rgba);
                        seq += 1;
                        if trace && seq <= 3 {
                            eprintln!("[vs5-ext] WGC frame #{seq} {w}x{h}");
                        }
                        let mut f = shared_loop.frame.lock().unwrap();
                        std::mem::swap(&mut f.rgba, &mut rgba);
                        f.width = w;
                        f.height = h;
                        f.aspect = w as f32 / h as f32;
                        f.seq = seq;
                    }
                }

                log_watcher.poll(&shared_loop);

                // Wakes as soon as Windows has a frame; at least every 4 ms for the pads.
                match &wgc {
                    Some(cap) => cap.wait(4),
                    None => std::thread::sleep(Duration::from_millis(4)),
                }
            }

            if let Some(bridge) = pc_input.as_mut() {
                bridge.release_all(hwnd);
            }
            host_topmost.release();
            drop(wgc);
            unsafe { win::timeEndPeriod(1) };
            win::terminate_pid(pid);
            let _ = child.kill();
            let _ = child.wait();
            let mut st = shared_loop.status.lock().unwrap();
            if !matches!(*st, Status::Failed(_)) {
                *st = Status::Stopped;
            }
        })
        .map_err(|e| format!("could not spawn external emulator monitor: {e}"))?;

    Ok(crate::Session { stop, child_pid: pid, thread: Some(thread), shared })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retro_buttons_become_the_same_place_on_an_xbox_pad() {
        // libretro B is the bottom button: A on an Xbox pad.
        let p = xinput_from_retro(1 << 0 | 1 << 3 | 1 << 12, [100, i16::MIN, 0, 5], 0, 40);
        assert_eq!((p.buttons, p.lt, p.rt), (0x1010, 255, 40));
        assert_eq!([p.lx, p.ly, p.rx, p.ry], [100, i16::MAX, 0, -5]);
        assert_eq!(xinput_from_retro(1 << 12, [0; 4], 120, 0).lt, 120);
    }

    #[cfg(windows)]
    #[test]
    fn large_pictures_are_halved_until_they_fit() {
        assert_eq!([(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160), (7680, 4320)].map(|(w, h)| win::halvings(w, h)), [0, 0, 1, 1, 2]);
        assert!(super::win::MAX_W as usize * super::win::MAX_H as usize * 4 <= crate::ipc::MAX_FRAME_BYTES);
    }
}
