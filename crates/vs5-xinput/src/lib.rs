//! `xinput1_4.dll` for the emulators VIbeStation5 runs outside the base title.
//!
//! While VIbeStation5 plays, pads come from its shared memory (`vs5-pad`).
//! Otherwise every call goes to Windows' own XInput, so the emulator still
//! works when it is started by itself.
#![cfg(windows)]

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use vs5_pad::{Gamepad, PadShare};

const OK: u32 = 0;
const NOT_CONNECTED: u32 = 1167;
const EMPTY: u32 = 4306;

#[repr(C)]
pub struct State {
    packet: u32,
    pad: Gamepad,
}

#[repr(C)]
pub struct Capabilities {
    kind: u8,
    sub_kind: u8,
    flags: u16,
    pad: Gamepad,
    motors: [u16; 2],
}

#[repr(C)]
pub struct CapabilitiesEx {
    caps: Capabilities,
    vendor: u16,
    product: u16,
    version: u16,
    _unknown: u16,
    _unknown2: u32,
}

#[repr(C)]
pub struct Keystroke {
    vk: u16,
    unicode: u16,
    flags: u16,
    user: u8,
    hid: u8,
}

fn share() -> Option<&'static PadShare> {
    static SHARE: OnceLock<Option<PadShare>> = OnceLock::new();
    SHARE
        .get_or_init(|| {
            let name = std::env::var(vs5_pad::NAME_VAR).ok()?;
            PadShare::open(&name)
        })
        .as_ref()
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

/// Windows' own function, by ordinal.
fn real(ordinal: usize) -> Option<*mut c_void> {
    static MODULE: OnceLock<usize> = OnceLock::new();
    let module = *MODULE.get_or_init(|| {
        let name: Vec<u16> = "xinput1_4.dll\0".encode_utf16().collect();
        // SAFETY: LOAD_LIBRARY_SEARCH_SYSTEM32, so never this DLL.
        unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), 0x800) as usize }
    });
    if module == 0 {
        return None;
    }
    // SAFETY: an ordinal in place of the name, as GetProcAddress takes it.
    let f = unsafe { GetProcAddress(module as *mut c_void, ordinal as *const u8) };
    (!f.is_null()).then_some(f)
}

macro_rules! forward {
    ($ordinal:expr, $or:expr, fn($($ty:ty),*) $(-> $ret:ty)?, $($arg:expr),*) => {
        match real($ordinal) {
            // SAFETY: the documented signature of that ordinal.
            Some(f) => unsafe {
                std::mem::transmute::<*mut c_void, unsafe extern "system" fn($($ty),*) $(-> $ret)?>(f)($($arg),*)
            },
            None => $or,
        }
    };
}

fn read(user: u32, out: *mut State) -> u32 {
    match share().and_then(|s| s.get(user as usize)) {
        Some((packet, pad)) if !out.is_null() => {
            // SAFETY: the caller's XINPUT_STATE.
            unsafe { out.write(State { packet, pad }) };
            OK
        }
        _ => NOT_CONNECTED,
    }
}

/// # Safety
/// XInputGetState.
#[no_mangle]
pub unsafe extern "system" fn vs5x_get_state(user: u32, out: *mut State) -> u32 {
    if share().is_some() {
        return read(user, out);
    }
    forward!(2, NOT_CONNECTED, fn(u32, *mut State) -> u32, user, out)
}

/// # Safety
/// XInputGetStateEx, which adds the guide button.
#[no_mangle]
pub unsafe extern "system" fn vs5x_get_state_ex(user: u32, out: *mut State) -> u32 {
    if share().is_some() {
        return read(user, out);
    }
    forward!(100, NOT_CONNECTED, fn(u32, *mut State) -> u32, user, out)
}

/// # Safety
/// XInputSetState.
#[no_mangle]
pub unsafe extern "system" fn vs5x_set_state(user: u32, motors: *const [u16; 2]) -> u32 {
    if let Some(s) = share() {
        if s.get(user as usize).is_none() || motors.is_null() {
            return NOT_CONNECTED;
        }
        let [left, right] = *motors;
        s.set_rumble(user as usize, left, right);
        return OK;
    }
    forward!(3, NOT_CONNECTED, fn(u32, *const [u16; 2]) -> u32, user, motors)
}

fn capabilities() -> Capabilities {
    let pad = Gamepad { buttons: 0xF3FF, lt: 255, rt: 255, lx: -64, ly: -64, rx: -64, ry: -64 };
    // A gamepad with force feedback.
    Capabilities { kind: 1, sub_kind: 1, flags: 1, pad, motors: [0xFFFF; 2] }
}

/// # Safety
/// XInputGetCapabilities.
#[no_mangle]
pub unsafe extern "system" fn vs5x_get_capabilities(user: u32, flags: u32, out: *mut Capabilities) -> u32 {
    if let Some(s) = share() {
        if s.get(user as usize).is_none() || out.is_null() {
            return NOT_CONNECTED;
        }
        out.write(capabilities());
        return OK;
    }
    forward!(4, NOT_CONNECTED, fn(u32, u32, *mut Capabilities) -> u32, user, flags, out)
}

/// # Safety
/// XInputGetCapabilitiesEx, where SDL learns which controller it is.
#[no_mangle]
pub unsafe extern "system" fn vs5x_get_capabilities_ex(one: u32, user: u32, flags: u32, out: *mut CapabilitiesEx) -> u32 {
    if let Some(s) = share() {
        if s.get(user as usize).is_none() || out.is_null() {
            return NOT_CONNECTED;
        }
        // An Xbox Series X|S controller.
        out.write(CapabilitiesEx {
            caps: capabilities(),
            vendor: 0x045E,
            product: 0x0B13,
            version: 0x0509,
            _unknown: 0,
            _unknown2: 0,
        });
        return OK;
    }
    forward!(108, NOT_CONNECTED, fn(u32, u32, u32, *mut CapabilitiesEx) -> u32, one, user, flags, out)
}

/// # Safety
/// XInputEnable. Emulators call it with FALSE when they lose focus, which
/// they always have here, so it is ignored while VIbeStation5 plays.
#[no_mangle]
pub unsafe extern "system" fn vs5x_enable(on: i32) {
    if share().is_none() {
        forward!(5, (), fn(i32), on);
    }
}

/// # Safety
/// XInputGetBatteryInformation.
#[no_mangle]
pub unsafe extern "system" fn vs5x_get_battery(user: u32, dev: u8, out: *mut [u8; 2]) -> u32 {
    if let Some(s) = share() {
        if s.get(user as usize).is_none() || out.is_null() {
            return NOT_CONNECTED;
        }
        out.write([1, 3]); // wired, full
        return OK;
    }
    forward!(7, NOT_CONNECTED, fn(u32, u8, *mut [u8; 2]) -> u32, user, dev, out)
}

/// The keys of XInputGetKeystroke held in `p`, one bit per entry of [`KEYS`].
fn keys(p: &Gamepad) -> u32 {
    const STICK: i16 = 16384;
    let axis = |x: i16, y: i16| [y > STICK, y < -STICK, x > STICK, x < -STICK];
    let mut held = 0;
    for (i, (_, mask)) in KEYS.iter().enumerate().take(14) {
        held |= ((p.buttons & mask != 0) as u32) << i;
    }
    let rest = [p.lt > 30, p.rt > 30].into_iter().chain(axis(p.lx, p.ly)).chain(axis(p.rx, p.ry));
    for (i, on) in rest.enumerate() {
        held |= (on as u32) << (14 + i);
    }
    held
}

/// VK_PAD_* and the button behind it (the rest are triggers and sticks).
const KEYS: [(u16, u16); 24] = [
    (0x5800, 0x1000), // A
    (0x5801, 0x2000), // B
    (0x5802, 0x4000), // X
    (0x5803, 0x8000), // Y
    (0x5804, 0x0200), // right shoulder
    (0x5805, 0x0100), // left shoulder
    (0x5810, 0x0001), // up
    (0x5811, 0x0002), // down
    (0x5812, 0x0004), // left
    (0x5813, 0x0008), // right
    (0x5814, 0x0010), // Start
    (0x5815, 0x0020), // Back
    (0x5816, 0x0040), // left stick press
    (0x5817, 0x0080), // right stick press
    (0x5806, 0),      // left trigger
    (0x5807, 0),      // right trigger
    (0x5820, 0),      // left stick up, down, right, left
    (0x5821, 0),
    (0x5822, 0),
    (0x5823, 0),
    (0x5830, 0), // right stick up, down, right, left
    (0x5831, 0),
    (0x5832, 0),
    (0x5833, 0),
];

/// The next change between what was told and what is held, as (key, down).
fn next_key(told: &mut u32, held: u32) -> Option<(usize, bool)> {
    let changed = *told ^ held;
    if changed == 0 {
        return None;
    }
    let i = changed.trailing_zeros() as usize;
    *told ^= 1 << i;
    Some((i, held & 1 << i != 0))
}

/// # Safety
/// XInputGetKeystroke.
#[no_mangle]
pub unsafe extern "system" fn vs5x_get_keystroke(user: u32, reserved: u32, out: *mut Keystroke) -> u32 {
    let Some(s) = share() else {
        return forward!(8, NOT_CONNECTED, fn(u32, u32, *mut Keystroke) -> u32, user, reserved, out);
    };
    static TOLD: Mutex<[u32; vs5_pad::PADS]> = Mutex::new([0; vs5_pad::PADS]);
    let users = if user == 0xFF { 0..vs5_pad::PADS } else { user as usize..user as usize + 1 };
    let mut any = false;
    for i in users {
        let Some((_, pad)) = s.get(i) else { continue };
        any = true;
        let hit = next_key(&mut TOLD.lock().unwrap()[i], keys(&pad));
        if let (Some((key, down)), false) = (hit, out.is_null()) {
            out.write(Keystroke { vk: KEYS[key].0, unicode: 0, flags: if down { 1 } else { 2 }, user: i as u8, hid: 0 });
            return OK;
        }
    }
    if any { EMPTY } else { NOT_CONNECTED }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_xinput() {
        assert_eq!(std::mem::size_of::<State>(), 16);
        assert_eq!(std::mem::size_of::<Capabilities>(), 20);
        assert_eq!(std::mem::size_of::<CapabilitiesEx>(), 32);
        assert_eq!(std::mem::size_of::<Keystroke>(), 8);
    }

    #[test]
    fn keystrokes_come_once_per_change() {
        let mut told = 0;
        let held = keys(&Gamepad { buttons: 0x1010, ly: -30000, ..Default::default() });
        let mut seen = Vec::new();
        while let Some((i, down)) = next_key(&mut told, held) {
            assert!(down);
            seen.push(KEYS[i].0);
        }
        assert_eq!(seen, [0x5800, 0x5814, 0x5821]);
        assert_eq!(next_key(&mut told, 0), Some((0, false)));
    }
}
