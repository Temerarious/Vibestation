//! VISE's plugin ABI (sdk/include/vise.h, ABI 1.4 and later), only as far as
//! this plugin uses it. VISE is MIT-licensed; see NOTICE.md. `VISE_CALL` is
//! `__cdecl`, which on x64 Windows is the one C calling convention.

use std::ffi::c_void;

pub const ABI_MAJOR: u16 = 1;
/// The HUD draw callback is ABI 1.4.
pub const ABI_MINOR: u16 = 4;

pub const OK: i32 = 0;
pub const ERR_INVALID_ARG: i32 = 1;
pub const ERR_ABI_MISMATCH: i32 = 2;

pub const LOG_INFO: i32 = 2;
pub const LOG_WARN: i32 = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StrView {
    pub data: *const u8,
    pub len: usize,
}

impl StrView {
    pub fn of(s: &str) -> Self {
        Self { data: s.as_ptr(), len: s.len() }
    }

    /// # Safety
    /// `data` must point at `len` readable bytes for the call.
    pub unsafe fn as_str<'a>(self) -> Option<&'a str> {
        if self.len == 0 {
            return Some("");
        }
        if self.data.is_null() {
            return None;
        }
        std::str::from_utf8(std::slice::from_raw_parts(self.data, self.len)).ok()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Handle {
    pub id: u32,
    pub generation: u32,
}

pub type TickFn = unsafe extern "C" fn(user: *mut c_void, dt_seconds: f64);
pub type UiFn = unsafe extern "C" fn(user: *mut c_void);
pub type EventFn = unsafe extern "C" fn(user: *mut c_void, name: StrView, payload_json: StrView);
pub type ScriptFn = unsafe extern "C" fn(user: *mut c_void);
pub type HudFn = unsafe extern "C" fn(user: *mut c_void, draw: *const DrawApi);

/// `vise_draw_api_v1`: what a HUD callback is lent for its call.
#[repr(C)]
pub struct DrawApi {
    pub size: u32,
    pub ctx: *mut c_void,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub draw_rect: Option<unsafe extern "C" fn(*mut c_void, f32, f32, f32, f32, f32, f32, f32, f32, f32)>,
}

/// `vise_host_api_v1` through `unregister_hud` (ABI 1.4). Later entries exist
/// in newer hosts; they are not read.
#[repr(C)]
pub struct HostApi {
    pub size: u32,
    pub abi_major: u16,
    pub abi_minor: u16,
    pub ctx: *mut c_void,
    pub log: Option<unsafe extern "C" fn(*mut c_void, i32, StrView)>,
    pub register_tick: Option<unsafe extern "C" fn(*mut c_void, TickFn, *mut c_void, *mut Handle) -> i32>,
    pub unregister_tick: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
    pub query_capability: Option<unsafe extern "C" fn(*mut c_void, StrView, *mut i32) -> i32>,
    pub register_ui: Option<unsafe extern "C" fn(*mut c_void, StrView, UiFn, *mut c_void, *mut Handle) -> i32>,
    pub unregister_ui: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
    pub invoke_native: Option<unsafe extern "C" fn(*mut c_void, u64, *mut c_void) -> i32>,
    pub invoke_interface: Option<unsafe extern "C" fn(*mut c_void, u32, u32, *mut c_void) -> i32>,
    pub resolve_native_name: Option<unsafe extern "C" fn(*mut c_void, StrView, *mut u64) -> i32>,
    pub is_menu_open: Option<unsafe extern "C" fn(*mut c_void, *mut i32) -> i32>,
    pub target_image: Option<unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32>,
    pub subscribe_event: Option<unsafe extern "C" fn(*mut c_void, StrView, EventFn, *mut c_void, *mut Handle) -> i32>,
    pub unsubscribe_event: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
    pub emit_event: Option<unsafe extern "C" fn(*mut c_void, StrView, StrView, u32) -> i32>,
    pub register_script: Option<unsafe extern "C" fn(*mut c_void, ScriptFn, *mut c_void, *mut Handle) -> i32>,
    pub unregister_script: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
    pub script_wait: Option<unsafe extern "C" fn(*mut c_void, f64) -> i32>,
    pub register_hud: Option<unsafe extern "C" fn(*mut c_void, HudFn, *mut c_void, *mut Handle) -> i32>,
    pub unregister_hud: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
}

#[repr(C)]
pub struct PluginInfo {
    pub size: u32,
    pub abi_major: u16,
    pub abi_minor: u16,
    pub name: StrView,
    pub version: StrView,
    pub author: StrView,
}

/// `vise_hook_desc_v1` (ABI 1.6).
#[repr(C)]
pub struct HookDesc {
    pub size: u32,
    pub flags: u32,
    pub target_rva: u64,
    pub detour: *mut c_void,
    pub original: *mut *mut c_void,
    pub expected: *const u8,
    pub expected_len: u32,
    pub reserved: u32,
}

/// `vise_target_image_info_v1` (ABI 1.2).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TargetImageInfo {
    pub size: u32,
    pub coff_timestamp: u32,
    pub base_address: u64,
    pub image_size: u64,
    pub build: StrView,
}

/// `vise_host_api_v1` through `unregister_hook` (ABI 1.6). Only dereference
/// when `abi_major == 1 && abi_minor >= 6 && size >= size_of::<HostApi16>()`.
#[repr(C)]
pub struct HostApi16 {
    pub v14: HostApi,
    pub register_key: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut Handle) -> i32>,
    pub unregister_key: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
    pub register_pause_entry: Option<unsafe extern "C" fn(*mut c_void, *const c_void, *mut Handle) -> i32>,
    pub unregister_pause_entry: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
    pub set_pause_page_active: Option<unsafe extern "C" fn(*mut c_void, Handle, i32) -> i32>,
    pub return_to_pause_entry: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
    pub register_hook: Option<unsafe extern "C" fn(*mut c_void, *const HookDesc, *mut Handle) -> i32>,
    pub unregister_hook: Option<unsafe extern "C" fn(*mut c_void, Handle) -> i32>,
}

/// Casts `host` to ABI 1.6 when the running VISE core supports `register_hook`.
///
/// # Safety
/// `host` must be a valid `vise_host_api_v1` table from VISE.
pub unsafe fn as_v16<'a>(host: *const HostApi) -> Option<&'a HostApi16> {
    let h = host.as_ref()?;
    if h.abi_major == ABI_MAJOR && h.abi_minor >= 6 && h.size as usize >= std::mem::size_of::<HostApi16>() {
        Some(&*host.cast::<HostApi16>())
    } else {
        None
    }
}

/// The host is usable: major matches, minor and size cover the entries read.
pub fn compatible(host: &HostApi) -> bool {
    host.size as usize >= std::mem::size_of::<HostApi>()
        && host.abi_major == ABI_MAJOR
        && host.abi_minor >= ABI_MINOR
        && host.register_tick.is_some()
        && host.subscribe_event.is_some()
        && host.emit_event.is_some()
        && host.register_hud.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layout_matches_vise_h_on_64_bit() {
        assert_eq!(size_of::<StrView>(), 16);
        assert_eq!(size_of::<Handle>(), 8);
        assert_eq!(offset_of!(HostApi, ctx), 8);
        assert_eq!(offset_of!(HostApi, log), 16);
        // 19 function pointers after ctx: log .. unregister_hud, as in vise.h.
        assert_eq!(offset_of!(HostApi, emit_event), 16 + 13 * 8);
        assert_eq!(offset_of!(HostApi, register_hud), 16 + 17 * 8);
        assert_eq!(size_of::<HostApi>(), 16 + 19 * 8);
        assert_eq!(offset_of!(DrawApi, draw_rect), 24);
        assert_eq!(size_of::<PluginInfo>(), 8 + 3 * 16);
        assert_eq!(size_of::<HookDesc>(), 48);
        assert_eq!(offset_of!(HookDesc, target_rva), 8);
        assert_eq!(offset_of!(HookDesc, original), 24);
        assert_eq!(offset_of!(HookDesc, expected_len), 40);
        assert_eq!(size_of::<TargetImageInfo>(), 40);
        assert_eq!(offset_of!(HostApi16, register_hook), 16 + 25 * 8);
        assert_eq!(offset_of!(HostApi16, unregister_hook), 16 + 26 * 8);
        assert_eq!(size_of::<HostApi16>(), 16 + 27 * 8);
    }
}
