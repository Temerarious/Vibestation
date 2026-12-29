//! The pads VIbeStation5 feeds to external emulators, in named shared memory.
//!
//! The plugin writes them; the `xinput1_4.dll` placed beside each emulator
//! (`vs5-xinput`) reads them. An emulator then needs neither focus nor the
//! right controller slot, and gets the player's own bindings.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const PADS: usize = 2;
pub const SHM_NAME: &str = "Local\\VIbeStation5_PAD_V1";
/// Set to `SHM_NAME` for a child to use another mapping (tests).
pub const NAME_VAR: &str = "VIBESTATION5_PAD";
const MAGIC: u32 = 0x5653_3550;

/// `XINPUT_GAMEPAD`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gamepad {
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

impl Gamepad {
    fn pack(self) -> (u64, u32) {
        let hi = |v: i16| v as u16 as u64;
        (
            self.buttons as u64 | (self.lt as u64) << 16 | (self.rt as u64) << 24 | hi(self.lx) << 32 | hi(self.ly) << 48,
            self.rx as u16 as u32 | (self.ry as u16 as u32) << 16,
        )
    }

    fn unpack(a: u64, b: u32) -> Self {
        Self {
            buttons: a as u16,
            lt: (a >> 16) as u8,
            rt: (a >> 24) as u8,
            lx: (a >> 32) as i16,
            ly: (a >> 48) as i16,
            rx: b as i16,
            ry: (b >> 16) as i16,
        }
    }
}

#[repr(C)]
struct Slot {
    connected: AtomicU32,
    packet: AtomicU32,
    main: AtomicU64,
    right: AtomicU32,
    /// Low half the left motor, high half the right one.
    rumble: AtomicU32,
}

#[repr(C)]
struct Region {
    magic: AtomicU32,
    _pad: u32,
    slots: [Slot; PADS],
}

mod sys {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateFileMappingW(file: *mut c_void, sec: *mut c_void, protect: u32, hi: u32, lo: u32, name: *const u16) -> *mut c_void;
        pub fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        pub fn MapViewOfFile(map: *mut c_void, access: u32, hi: u32, lo: u32, bytes: usize) -> *mut c_void;
        pub fn UnmapViewOfFile(base: *const c_void) -> i32;
        pub fn CloseHandle(h: *mut c_void) -> i32;
    }
}

/// The mapping, made by the plugin or opened by an emulator.
pub struct PadShare {
    handle: *mut std::ffi::c_void,
    region: *const Region,
}

// SAFETY: the region is only atomics, and the handle is only closed on drop.
unsafe impl Send for PadShare {}
unsafe impl Sync for PadShare {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

impl PadShare {
    const ACCESS: u32 = 0x0006; // FILE_MAP_READ | FILE_MAP_WRITE

    pub fn create(name: &str) -> Option<Self> {
        let size = std::mem::size_of::<Region>();
        // SAFETY: a pagefile-backed mapping of the region's size.
        let share = unsafe {
            let handle = sys::CreateFileMappingW(-1isize as *mut _, std::ptr::null_mut(), 0x04, 0, size as u32, wide(name).as_ptr());
            Self::map(handle)?
        };
        for pad in 0..PADS {
            share.set(pad, None);
            share.region().slots[pad].rumble.store(0, Ordering::Relaxed);
        }
        share.region().magic.store(MAGIC, Ordering::Release);
        Some(share)
    }

    pub fn open(name: &str) -> Option<Self> {
        // SAFETY: only maps an existing mapping; `map` checks the result.
        let share = unsafe { Self::map(sys::OpenFileMappingW(Self::ACCESS, 0, wide(name).as_ptr()))? };
        (share.region().magic.load(Ordering::Acquire) == MAGIC).then_some(share)
    }

    unsafe fn map(handle: *mut std::ffi::c_void) -> Option<Self> {
        if handle.is_null() {
            return None;
        }
        let view = sys::MapViewOfFile(handle, Self::ACCESS, 0, 0, std::mem::size_of::<Region>());
        if view.is_null() {
            sys::CloseHandle(handle);
            return None;
        }
        Some(Self { handle, region: view.cast() })
    }

    fn region(&self) -> &Region {
        // SAFETY: mapped until drop.
        unsafe { &*self.region }
    }

    /// Puts one pad's state; `None` unplugs it.
    pub fn set(&self, pad: usize, state: Option<Gamepad>) {
        let s = &self.region().slots[pad];
        let (main, right) = state.unwrap_or_default().pack();
        let a = s.main.swap(main, Ordering::Relaxed);
        let b = s.right.swap(right, Ordering::Relaxed);
        let c = s.connected.swap(state.is_some() as u32, Ordering::Relaxed);
        if (a, b, c) != (main, right, state.is_some() as u32) {
            s.packet.fetch_add(1, Ordering::Release);
        }
    }

    /// A pad's packet number and state, if it is plugged in.
    pub fn get(&self, pad: usize) -> Option<(u32, Gamepad)> {
        let s = self.region().slots.get(pad)?;
        let packet = s.packet.load(Ordering::Acquire);
        (s.connected.load(Ordering::Relaxed) != 0)
            .then(|| (packet, Gamepad::unpack(s.main.load(Ordering::Relaxed), s.right.load(Ordering::Relaxed))))
    }

    pub fn set_rumble(&self, pad: usize, left: u16, right: u16) {
        if let Some(s) = self.region().slots.get(pad) {
            s.rumble.store(left as u32 | (right as u32) << 16, Ordering::Relaxed);
        }
    }

    pub fn rumble(&self, pad: usize) -> (u16, u16) {
        let v = self.region().slots[pad].rumble.load(Ordering::Relaxed);
        (v as u16, (v >> 16) as u16)
    }
}

impl Drop for PadShare {
    fn drop(&mut self) {
        // SAFETY: both were made by `map`.
        unsafe {
            sys::UnmapViewOfFile(self.region.cast());
            sys::CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_sees_the_writers_pad() {
        let name = format!("Local\\VIbeStation5_PAD_TEST_{}", std::process::id());
        assert!(PadShare::open(&name).is_none());
        let w = PadShare::create(&name).unwrap();
        let r = PadShare::open(&name).unwrap();
        assert!(r.get(0).is_none());
        let pad = Gamepad { buttons: 0x9030, lt: 7, rt: 255, lx: i16::MIN, ly: -1, rx: 1, ry: i16::MAX };
        w.set(0, Some(pad));
        let (packet, got) = r.get(0).unwrap();
        assert_eq!(got, pad);
        w.set(0, Some(pad));
        assert_eq!(r.get(0).unwrap().0, packet, "an unchanged pad keeps its packet number");
        assert!(r.get(1).is_none() && r.get(PADS).is_none());
        r.set_rumble(0, 65535, 3);
        assert_eq!(w.rumble(0), (65535, 3));
        w.set(0, None);
        assert!(r.get(0).is_none());
    }
}
