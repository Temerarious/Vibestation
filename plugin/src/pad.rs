//! The player's controller and keyboard as libretro joypads, read straight
//! from XInput and the keyboard every tick (the game is kept from them by
//! the script while an emulator runs). Face buttons go by position, as
//! RetroArch maps them: the bottom button is the libretro B.

/// libretro joypad bits (`RETRO_DEVICE_ID_JOYPAD_*`).
pub mod bit {
    pub const B: u32 = 1 << 0;
    pub const Y: u32 = 1 << 1;
    pub const SELECT: u32 = 1 << 2;
    pub const START: u32 = 1 << 3;
    pub const UP: u32 = 1 << 4;
    pub const DOWN: u32 = 1 << 5;
    pub const LEFT: u32 = 1 << 6;
    pub const RIGHT: u32 = 1 << 7;
    pub const A: u32 = 1 << 8;
    pub const X: u32 = 1 << 9;
    pub const L: u32 = 1 << 10;
    pub const R: u32 = 1 << 11;
    pub const L2: u32 = 1 << 12;
    pub const R2: u32 = 1 << 13;
    pub const L3: u32 = 1 << 14;
    pub const R3: u32 = 1 << 15;
}

/// One pad's state this tick.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Pad {
    pub buttons: u32,
    /// Left x, left y, right x, right y; libretro's sign (y down is positive).
    pub sticks: [i16; 4],
}

/// XInput's `wButtons` bits.
pub mod xi {
    pub const UP: u16 = 0x0001;
    pub const DOWN: u16 = 0x0002;
    pub const LEFT: u16 = 0x0004;
    pub const RIGHT: u16 = 0x0008;
    pub const START: u16 = 0x0010;
    pub const BACK: u16 = 0x0020;
    pub const LTHUMB: u16 = 0x0040;
    pub const RTHUMB: u16 = 0x0080;
    pub const LSHOULDER: u16 = 0x0100;
    pub const RSHOULDER: u16 = 0x0200;
    pub const A: u16 = 0x1000;
    pub const B: u16 = 0x2000;
    pub const X: u16 = 0x4000;
    pub const Y: u16 = 0x8000;
}

/// An XInput pad as libretro's: buttons by position, triggers past a third as
/// L2/R2. When `mirror_stick_to_dpad` is true (for D-Pad-only consoles), the
/// left stick past half way also asserts the D-Pad; analog consoles disable
/// mirroring so the stick and D-Pad never fight each other.
#[allow(clippy::too_many_arguments)]
pub fn from_xinput(
    buttons: u16,
    lt: u8,
    rt: u8,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
    mirror_stick_to_dpad: bool,
) -> Pad {
    let map = [
        (xi::UP, bit::UP),
        (xi::DOWN, bit::DOWN),
        (xi::LEFT, bit::LEFT),
        (xi::RIGHT, bit::RIGHT),
        (xi::START, bit::START),
        (xi::BACK, bit::SELECT),
        (xi::LTHUMB, bit::L3),
        (xi::RTHUMB, bit::R3),
        (xi::LSHOULDER, bit::L),
        (xi::RSHOULDER, bit::R),
        (xi::A, bit::B),
        (xi::B, bit::A),
        (xi::X, bit::Y),
        (xi::Y, bit::X),
    ];
    let mut out = 0;
    for (from, to) in map {
        if buttons & from != 0 {
            out |= to;
        }
    }
    if lt > 85 {
        out |= bit::L2;
    }
    if rt > 85 {
        out |= bit::R2;
    }
    if mirror_stick_to_dpad {
        const HALF: i16 = 16384;
        if lx < -HALF {
            out |= bit::LEFT;
        }
        if lx > HALF {
            out |= bit::RIGHT;
        }
        if ly > HALF {
            out |= bit::UP;
        }
        if ly < -HALF {
            out |= bit::DOWN;
        }
    }
    // Apply a tight deadzone (~9.7%) to prevent stick drift while keeping camera/movement snappy.
    let deadzone = |v: i16| if v.saturating_abs() < 3200 { 0 } else { v };
    // XInput's y is up-positive; libretro's is down-positive.
    let flip = |v: i16| deadzone(v).saturating_neg();
    Pad { buttons: out, sticks: [deadzone(lx), flip(ly), deadzone(rx), flip(ry)] }
}

/// The keyboard as pad 0: arrows, Z/X/A/S the face buttons (B, A, Y, X),
/// Q/W the shoulders, Enter Start, right Shift Select.
pub fn keyboard_map() -> [(u16, u32); 10] {
    [
        (0x26, bit::UP),     // VK_UP
        (0x28, bit::DOWN),   // VK_DOWN
        (0x25, bit::LEFT),   // VK_LEFT
        (0x27, bit::RIGHT),  // VK_RIGHT
        (0x5A, bit::B),      // Z
        (0x58, bit::A),      // X
        (0x41, bit::Y),      // A
        (0x53, bit::X),      // S
        (0x0D, bit::START),  // VK_RETURN
        (0xA1, bit::SELECT), // VK_RSHIFT
    ]
}

pub fn keyboard_shoulders() -> [(u16, u32); 2] {
    [(0x51, bit::L), (0x57, bit::R)] // Q, W
}

/// One controller as Windows reports it, before the player's own bindings.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Raw {
    pub slot: u32,
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

/// The first two controllers plugged in. Asking Windows about an empty slot is
/// slow, so those are only looked at once a second.
#[derive(Default)]
pub struct Pads {
    empty_until: [Option<std::time::Instant>; 4],
}

impl Pads {
    pub fn read(&mut self) -> [Option<Raw>; 2] {
        let mut out = [None; 2];
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
            let now = std::time::Instant::now();
            let mut found = 0;
            for slot in 0..4u32 {
                let empty = &mut self.empty_until[slot as usize];
                if empty.is_some_and(|t| now < t) {
                    continue;
                }
                // SAFETY: XInput fills the state it is given.
                let mut st: XINPUT_STATE = unsafe { std::mem::zeroed() };
                if unsafe { XInputGetState(slot, &mut st) } != 0 {
                    *empty = Some(now + std::time::Duration::from_secs(1));
                    continue;
                }
                *empty = None;
                let g = st.Gamepad;
                out[found] = Some(Raw {
                    slot,
                    buttons: g.wButtons,
                    lt: g.bLeftTrigger,
                    rt: g.bRightTrigger,
                    lx: g.sThumbLX,
                    ly: g.sThumbLY,
                    rx: g.sThumbRX,
                    ry: g.sThumbRY,
                });
                found += 1;
                if found == out.len() {
                    break;
                }
            }
        }
        out
    }
}

/// Whether a key is down now, whichever window has the keyboard.
pub fn key_down(vk: u16) -> bool {
    #[cfg(windows)]
    {
        // SAFETY: takes any virtual key code.
        unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
    }
    #[cfg(not(windows))]
    {
        let _ = vk;
        false
    }
}

/// Whether the player asks for the emulator menu: both sticks pressed in, or
/// Escape, which a PC game keeps for itself. Start+Select and F10 are the
/// layer's own menu and must do nothing here.
pub fn menu_combo(buttons: u16, escape: bool, pc_game: bool) -> bool {
    const STICKS: u16 = xi::LTHUMB | xi::RTHUMB;
    buttons & STICKS == STICKS || (escape && !pc_game)
}

/// Keeps menu chords out of the emulated game: once both buttons of one are
/// down, neither gets through until both are up again.
#[derive(Default)]
pub struct ChordFilter {
    held: u16,
}

impl ChordFilter {
    pub fn apply(&mut self, buttons: u16) -> u16 {
        for chord in [xi::BACK | xi::START, xi::LTHUMB | xi::RTHUMB] {
            if buttons & chord == chord {
                self.held |= chord;
            } else if buttons & chord == 0 {
                self.held &= !chord;
            }
        }
        buttons & !self.held
    }
}

/// A controller through the player's [`ControlProfile`](crate::controls::ControlProfile).
pub fn map_pad(raw: &Raw, profile: &crate::controls::ControlProfile) -> Pad {
    // Enough to stop drift while keeping camera and movement quick (~9.7%).
    let deadzone = |v: i16| if v.saturating_abs() < 3200 { 0 } else { v };
    // XInput's y is up-positive; libretro's is down-positive.
    let flip = |v: i16| deadzone(v).saturating_neg();
    Pad {
        buttons: profile.eval_xinput(raw.buttons, raw.lt, raw.rt, raw.lx, raw.ly),
        sticks: [deadzone(raw.lx), flip(raw.ly), deadzone(raw.rx), flip(raw.ry)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_triggers_and_stick() {
        let p = from_xinput(xi::A | xi::Y | xi::BACK, 200, 10, -30000, 30000, 0, 1000, true);
        assert_eq!(p.buttons, bit::B | bit::X | bit::SELECT | bit::L2 | bit::LEFT | bit::UP);
        assert_eq!(p.sticks, [-30000, -30000, 0, 0]);
        // Analog consoles keep stick & D-Pad independent so they don't fight in menus.
        let p_analog = from_xinput(0, 0, 0, -30000, 30000, 0, 0, false);
        assert_eq!(p_analog.buttons, 0);
        assert_eq!(p_analog.sticks, [-30000, -30000, 0, 0]);
        let p = from_xinput(xi::BACK | xi::START, 0, 0, 0, 0, 0, i16::MIN, false);
        assert_eq!(p.sticks[3], i16::MAX);
    }

    #[test]
    fn start_and_select_never_open_the_emulator_menu() {
        let layer = xi::BACK | xi::START;
        assert!(!menu_combo(layer, false, false) && !menu_combo(layer, false, true));
        let sticks = xi::LTHUMB | xi::RTHUMB;
        assert!(menu_combo(sticks, false, false) && menu_combo(sticks, false, true));
        assert!(!menu_combo(xi::LTHUMB, false, false));
        assert!(menu_combo(0, true, false));
        assert!(!menu_combo(0, true, true), "a PC game keeps Escape");
    }

    #[test]
    fn a_menu_chord_stays_out_of_the_game_until_released() {
        let mut f = ChordFilter::default();
        assert_eq!(f.apply(xi::START), xi::START);
        assert_eq!(f.apply(xi::START | xi::BACK | xi::A), xi::A);
        assert_eq!(f.apply(xi::START), 0, "the last button of the chord");
        assert_eq!(f.apply(0), 0);
        assert_eq!(f.apply(xi::START), xi::START);
        assert_eq!(f.apply(xi::LTHUMB | xi::RTHUMB), 0);
    }
}
