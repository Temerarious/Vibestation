//! Minimal FFI binding to `vise_core.dll`'s `vise_core_get_gameui_api`
//! (`vise_gameui_api_v1` in VISE 0.6.2) for inserting custom emulator artwork
//! directly into the game's `TxdStore` (`picture_load` and `picture_rgba`).

use std::ffi::{c_char, c_void, CString};

use crate::ffi;

type PictureLoadFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *mut u64) -> i32;
type PictureReleaseFn = unsafe extern "C" fn(*mut c_void, u64) -> i32;
type PictureRgbaFn = unsafe extern "C" fn(*mut c_void, *const c_char, u32, u32, *const u8, usize, *mut u64) -> i32;

/// Exact layout of `vise_gameui_api_v1` (VISE 0.6.2, 616 bytes on x64).
#[repr(C)]
pub struct GameUiApi {
    pub size: u32,
    pub version: u32,
    pub available: u32,
    pub reserved: u32,
    pub ctx: *mut c_void,
    _slots_0_to_32: [usize; 33],
    pub picture_load: Option<PictureLoadFn>,
    pub picture_release: Option<PictureReleaseFn>,
    _slots_35_to_70: [usize; 36],
    pub picture_rgba: Option<PictureRgbaFn>,
    _slots_72_to_73: [usize; 2],
}

// SAFETY: only called from the game's script thread (`on_tick`).
unsafe impl Send for GameUiApi {}

impl GameUiApi {
    /// Fetches `vise_gameui_api_v1` from `vise_core.dll` if loaded and ready.
    pub fn get() -> Option<Self> {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
            let module = GetModuleHandleA(c"vise_core.dll".as_ptr().cast());
            if module.is_null() {
                return None;
            }
            let f = GetProcAddress(module, c"vise_core_get_gameui_api".as_ptr().cast())?;
            let get: unsafe extern "C" fn(*mut c_void, u32) -> i32 = std::mem::transmute(f);
            let mut api: Self = std::mem::zeroed();
            if get((&mut api as *mut Self).cast(), std::mem::size_of::<Self>() as u32) == 0 {
                return None;
            }
            if api.available == 0 || api.ctx.is_null() {
                return None;
            }
            let min_rgba = std::mem::offset_of!(Self, picture_rgba) + std::mem::size_of::<Option<PictureRgbaFn>>();
            ((api.size as usize) >= min_rgba && api.picture_rgba.is_some()).then_some(api)
        }
        #[cfg(not(windows))]
        None
    }

    /// Loads an image file relative to VISE's `scripts/` folder into `TxdStore`
    /// and returns its 64-bit engine texture key.
    #[allow(dead_code)]
    pub fn load_picture(&self, rel_path: &str, name: &str) -> Result<u64, i32> {
        let Some(f) = self.picture_load else { return Err(ffi::ERR_ABI_MISMATCH) };
        let c_path = CString::new(rel_path).map_err(|_| ffi::ERR_INVALID_ARG)?;
        let c_name = CString::new(name).map_err(|_| ffi::ERR_INVALID_ARG)?;
        let mut key: u64 = 0;
        // SAFETY: `self.ctx` and `f` came from `vise_core_get_gameui_api`.
        let st = unsafe { f(self.ctx, c_path.as_ptr(), c_name.as_ptr(), &mut key) };
        if st == ffi::OK && key != 0 {
            Ok(key)
        } else {
            Err(st)
        }
    }

    /// Uploads a tight RGBA8 image into `TxdStore` (must be called on the game
    /// script thread) and returns its 64-bit engine texture key.
    pub fn upload_rgba(&self, name: &str, width: u32, height: u32, pixels: &[u8]) -> Result<u64, i32> {
        let Some(f) = self.picture_rgba else { return Err(ffi::ERR_ABI_MISMATCH) };
        let c_name = CString::new(name).map_err(|_| ffi::ERR_INVALID_ARG)?;
        let mut key: u64 = 0;
        // SAFETY: `pixels` is valid for `pixels.len()` bytes during the call.
        let st = unsafe { f(self.ctx, c_name.as_ptr(), width, height, pixels.as_ptr(), pixels.len(), &mut key) };
        if st == ffi::OK && key != 0 {
            Ok(key)
        } else {
            Err(st)
        }
    }

    /// Releases a picture previously inserted by this plugin.
    pub fn release_picture(&self, key: u64) {
        if key == 0 {
            return;
        }
        if let Some(f) = self.picture_release {
            // SAFETY: `self.ctx` and `f` came from `vise_core_get_gameui_api`.
            let _ = unsafe { f(self.ctx, key) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layout_matches_vise_gameui_api_v1() {
        assert_eq!(size_of::<GameUiApi>(), 0x268);
        assert_eq!(offset_of!(GameUiApi, ctx), 0x010);
        assert_eq!(offset_of!(GameUiApi, picture_load), 0x120);
        assert_eq!(offset_of!(GameUiApi, picture_release), 0x128);
        assert_eq!(offset_of!(GameUiApi, picture_rgba), 0x250);
    }
}
