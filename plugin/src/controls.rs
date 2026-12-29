//! Per-emulator customizable control profiles (Xbox, PlayStation, and PC
//! Keyboard + Mouse bindings), persisted as JSON under
//! `VIbeStation5\options\<emu_id>.controls.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::pad::{bit, xi};

/// Preferred controller glyph style shown in the in-TV Control Settings UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlyphStyle {
    #[default]
    Xbox,
    PlayStation,
    Pc,
}

impl GlyphStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Xbox => "Xbox",
            Self::PlayStation => "PlayStation",
            Self::Pc => "Keyboard / Mouse",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Xbox => Self::PlayStation,
            Self::PlayStation => Self::Pc,
            Self::Pc => Self::Xbox,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Xbox => Self::Pc,
            Self::PlayStation => Self::Xbox,
            Self::Pc => Self::PlayStation,
        }
    }
}

/// Physical gamepad input (XInput button or analog trigger).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadInput {
    South,     // Xbox A / PS Cross
    East,      // Xbox B / PS Circle
    West,      // Xbox X / PS Square
    North,     // Xbox Y / PS Triangle
    L1,        // LB / L1
    R1,        // RB / R1
    L2,        // LT / L2
    R2,        // RT / R2
    L3,        // LS / L3
    R3,        // RS / R3
    Back,      // Back / Share
    Start,     // Start / Options
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
}

impl PadInput {
    pub const ALL: [PadInput; 16] = [
        Self::South,
        Self::East,
        Self::West,
        Self::North,
        Self::L1,
        Self::R1,
        Self::L2,
        Self::R2,
        Self::L3,
        Self::R3,
        Self::Back,
        Self::Start,
        Self::DpadUp,
        Self::DpadDown,
        Self::DpadLeft,
        Self::DpadRight,
    ];

    pub fn label(self, style: GlyphStyle) -> &'static str {
        match (self, style) {
            (Self::South, GlyphStyle::PlayStation) => "Cross",
            (Self::East, GlyphStyle::PlayStation) => "Circle",
            (Self::West, GlyphStyle::PlayStation) => "Square",
            (Self::North, GlyphStyle::PlayStation) => "Triangle",
            (Self::L1, GlyphStyle::PlayStation) => "L1",
            (Self::R1, GlyphStyle::PlayStation) => "R1",
            (Self::L2, GlyphStyle::PlayStation) => "L2",
            (Self::R2, GlyphStyle::PlayStation) => "R2",
            (Self::L3, GlyphStyle::PlayStation) => "L3",
            (Self::R3, GlyphStyle::PlayStation) => "R3",
            (Self::Back, GlyphStyle::PlayStation) => "Share / Select",
            (Self::Start, GlyphStyle::PlayStation) => "Options",

            (Self::South, _) => "A",
            (Self::East, _) => "B",
            (Self::West, _) => "X",
            (Self::North, _) => "Y",
            (Self::L1, _) => "LB",
            (Self::R1, _) => "RB",
            (Self::L2, _) => "LT",
            (Self::R2, _) => "RT",
            (Self::L3, _) => "LS (L3)",
            (Self::R3, _) => "RS (R3)",
            (Self::Back, _) => "Back / View",
            (Self::Start, _) => "Start / Menu",

            (Self::DpadUp, _) => "D-Pad Up",
            (Self::DpadDown, _) => "D-Pad Down",
            (Self::DpadLeft, _) => "D-Pad Left",
            (Self::DpadRight, _) => "D-Pad Right",
        }
    }

    pub fn is_pressed(self, w_buttons: u16, lt: u8, rt: u8) -> bool {
        match self {
            Self::South => w_buttons & xi::A != 0,
            Self::East => w_buttons & xi::B != 0,
            Self::West => w_buttons & xi::X != 0,
            Self::North => w_buttons & xi::Y != 0,
            Self::L1 => w_buttons & xi::LSHOULDER != 0,
            Self::R1 => w_buttons & xi::RSHOULDER != 0,
            Self::L2 => lt > 85,
            Self::R2 => rt > 85,
            Self::L3 => w_buttons & xi::LTHUMB != 0,
            Self::R3 => w_buttons & xi::RTHUMB != 0,
            Self::Back => w_buttons & xi::BACK != 0,
            Self::Start => w_buttons & xi::START != 0,
            Self::DpadUp => w_buttons & xi::UP != 0,
            Self::DpadDown => w_buttons & xi::DOWN != 0,
            Self::DpadLeft => w_buttons & xi::LEFT != 0,
            Self::DpadRight => w_buttons & xi::RIGHT != 0,
        }
    }
}

/// Human-readable name for a Windows Virtual-Key code (keyboard or mouse).
pub fn vk_name(vk: u16) -> String {
    match vk {
        0x01 => "Mouse Left".into(),
        0x02 => "Mouse Right".into(),
        0x04 => "Mouse Middle".into(),
        0x05 => "Mouse 4".into(),
        0x06 => "Mouse 5".into(),
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x10 | 0xA0 => "L-Shift".into(),
        0xA1 => "R-Shift".into(),
        0x11 | 0xA2 => "L-Ctrl".into(),
        0xA3 => "R-Ctrl".into(),
        0x12 | 0xA4 => "L-Alt".into(),
        0xA5 => "R-Alt".into(),
        0x20 => "Space".into(),
        0x25 => "Left Arrow".into(),
        0x26 => "Up Arrow".into(),
        0x27 => "Right Arrow".into(),
        0x28 => "Down Arrow".into(),
        0x30..=0x39 => format!("{}", (vk as u8) as char),
        0x41..=0x5A => format!("{}", (vk as u8) as char),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        other => format!("Key 0x{other:02X}"),
    }
}

/// One console button exposed in the per-emulator Controls menu.
#[derive(Clone, Copy)]
pub struct ConsoleButton {
    pub label: &'static str,
    /// Bit index `0..16` into `RETRO_DEVICE_ID_JOYPAD_*`.
    pub retro_bit: usize,
}

/// Returns the authentic console-specific button list for `emu_id`.
pub fn console_buttons(emu_id: &str) -> &'static [ConsoleButton] {
    const GC: &[ConsoleButton] = &[
        ConsoleButton { label: "A (Green)", retro_bit: 8 },
        ConsoleButton { label: "B (Red)", retro_bit: 0 },
        ConsoleButton { label: "X", retro_bit: 9 },
        ConsoleButton { label: "Y", retro_bit: 1 },
        ConsoleButton { label: "Z Trigger", retro_bit: 11 },
        ConsoleButton { label: "L Trigger", retro_bit: 12 },
        ConsoleButton { label: "R Trigger", retro_bit: 13 },
        ConsoleButton { label: "Start", retro_bit: 3 },
        ConsoleButton { label: "D-Pad Up", retro_bit: 4 },
        ConsoleButton { label: "D-Pad Down", retro_bit: 5 },
        ConsoleButton { label: "D-Pad Left", retro_bit: 6 },
        ConsoleButton { label: "D-Pad Right", retro_bit: 7 },
    ];
    const WII: &[ConsoleButton] = &[
        ConsoleButton { label: "Wiimote A", retro_bit: 0 },
        ConsoleButton { label: "Wiimote B", retro_bit: 8 },
        ConsoleButton { label: "Nunchuk Z", retro_bit: 12 },
        ConsoleButton { label: "Nunchuk C", retro_bit: 10 },
        ConsoleButton { label: "Button 1", retro_bit: 1 },
        ConsoleButton { label: "Button 2", retro_bit: 9 },
        ConsoleButton { label: "Plus (+)", retro_bit: 3 },
        ConsoleButton { label: "Minus (-)", retro_bit: 2 },
        ConsoleButton { label: "Shake / Home", retro_bit: 11 },
        ConsoleButton { label: "D-Pad Up", retro_bit: 4 },
        ConsoleButton { label: "D-Pad Down", retro_bit: 5 },
        ConsoleButton { label: "D-Pad Left", retro_bit: 6 },
        ConsoleButton { label: "D-Pad Right", retro_bit: 7 },
    ];
    const N64: &[ConsoleButton] = &[
        ConsoleButton { label: "A Button", retro_bit: 0 },
        ConsoleButton { label: "B Button", retro_bit: 1 },
        ConsoleButton { label: "Z Trigger", retro_bit: 12 },
        ConsoleButton { label: "L Shoulder", retro_bit: 10 },
        ConsoleButton { label: "R Shoulder", retro_bit: 11 },
        ConsoleButton { label: "Start", retro_bit: 3 },
        ConsoleButton { label: "C-Down / Alt", retro_bit: 8 },
        ConsoleButton { label: "C-Right / Alt", retro_bit: 9 },
        ConsoleButton { label: "D-Pad Up", retro_bit: 4 },
        ConsoleButton { label: "D-Pad Down", retro_bit: 5 },
        ConsoleButton { label: "D-Pad Left", retro_bit: 6 },
        ConsoleButton { label: "D-Pad Right", retro_bit: 7 },
    ];
    const PSX: &[ConsoleButton] = &[
        ConsoleButton { label: "Cross", retro_bit: 0 },
        ConsoleButton { label: "Circle", retro_bit: 8 },
        ConsoleButton { label: "Square", retro_bit: 1 },
        ConsoleButton { label: "Triangle", retro_bit: 9 },
        ConsoleButton { label: "L1", retro_bit: 10 },
        ConsoleButton { label: "R1", retro_bit: 11 },
        ConsoleButton { label: "L2", retro_bit: 12 },
        ConsoleButton { label: "R2", retro_bit: 13 },
        ConsoleButton { label: "L3", retro_bit: 14 },
        ConsoleButton { label: "R3", retro_bit: 15 },
        ConsoleButton { label: "Select", retro_bit: 2 },
        ConsoleButton { label: "Start", retro_bit: 3 },
        ConsoleButton { label: "D-Pad Up", retro_bit: 4 },
        ConsoleButton { label: "D-Pad Down", retro_bit: 5 },
        ConsoleButton { label: "D-Pad Left", retro_bit: 6 },
        ConsoleButton { label: "D-Pad Right", retro_bit: 7 },
    ];
    const RETRO_6: &[ConsoleButton] = &[
        ConsoleButton { label: "B (Bottom)", retro_bit: 0 },
        ConsoleButton { label: "A (Right)", retro_bit: 8 },
        ConsoleButton { label: "Y (Left)", retro_bit: 1 },
        ConsoleButton { label: "X (Top)", retro_bit: 9 },
        ConsoleButton { label: "L Shoulder", retro_bit: 10 },
        ConsoleButton { label: "R Shoulder", retro_bit: 11 },
        ConsoleButton { label: "Select / Mode", retro_bit: 2 },
        ConsoleButton { label: "Start", retro_bit: 3 },
        ConsoleButton { label: "D-Pad Up", retro_bit: 4 },
        ConsoleButton { label: "D-Pad Down", retro_bit: 5 },
        ConsoleButton { label: "D-Pad Left", retro_bit: 6 },
        ConsoleButton { label: "D-Pad Right", retro_bit: 7 },
    ];
    const DC: &[ConsoleButton] = &[
        ConsoleButton { label: "A (Bottom)", retro_bit: 0 },
        ConsoleButton { label: "B (Right)", retro_bit: 8 },
        ConsoleButton { label: "X (Left)", retro_bit: 1 },
        ConsoleButton { label: "Y (Top)", retro_bit: 9 },
        ConsoleButton { label: "L Trigger", retro_bit: 12 },
        ConsoleButton { label: "R Trigger", retro_bit: 13 },
        ConsoleButton { label: "L Bumper (Alt)", retro_bit: 10 },
        ConsoleButton { label: "R Bumper (Alt)", retro_bit: 11 },
        ConsoleButton { label: "Start", retro_bit: 3 },
        ConsoleButton { label: "D-Pad Up", retro_bit: 4 },
        ConsoleButton { label: "D-Pad Down", retro_bit: 5 },
        ConsoleButton { label: "D-Pad Left", retro_bit: 6 },
        ConsoleButton { label: "D-Pad Right", retro_bit: 7 },
    ];
    const XBOX: &[ConsoleButton] = &[
        ConsoleButton { label: "A", retro_bit: 0 },
        ConsoleButton { label: "B", retro_bit: 8 },
        ConsoleButton { label: "X", retro_bit: 1 },
        ConsoleButton { label: "Y", retro_bit: 9 },
        ConsoleButton { label: "LB / White", retro_bit: 10 },
        ConsoleButton { label: "RB / Black", retro_bit: 11 },
        ConsoleButton { label: "Left Trigger", retro_bit: 12 },
        ConsoleButton { label: "Right Trigger", retro_bit: 13 },
        ConsoleButton { label: "Left Stick", retro_bit: 14 },
        ConsoleButton { label: "Right Stick", retro_bit: 15 },
        ConsoleButton { label: "Back", retro_bit: 2 },
        ConsoleButton { label: "Start", retro_bit: 3 },
        ConsoleButton { label: "D-Pad Up", retro_bit: 4 },
        ConsoleButton { label: "D-Pad Down", retro_bit: 5 },
        ConsoleButton { label: "D-Pad Left", retro_bit: 6 },
        ConsoleButton { label: "D-Pad Right", retro_bit: 7 },
    ];
    match emu_id {
        "gc" => GC,
        "xbox" | "xbox360" | "pc" => XBOX,
        "wii" => WII,
        "n64" => N64,
        "psx" | "ps2" => PSX,
        "dc" => DC,
        _ => RETRO_6,
    }
}

/// Customizable per-emulator control profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlProfile {
    pub glyph_style: GlyphStyle,
    pub mirror_stick_to_dpad: bool,
    /// Maps libretro joypad bit index `0..16` -> physical gamepad input.
    pub pad: [Option<PadInput>; 16],
    /// Maps libretro joypad bit index `0..16` -> Windows VK code (keyboard or mouse).
    pub keys: [Option<u16>; 16],
}

impl ControlProfile {
    pub fn default_for(emu_id: &str) -> Self {
        let mut pad = [None; 16];
        pad[0] = Some(PadInput::South);     // retro B
        pad[1] = Some(PadInput::West);      // retro Y
        pad[2] = Some(PadInput::Back);      // retro Select
        pad[3] = Some(PadInput::Start);     // retro Start
        pad[4] = Some(PadInput::DpadUp);    // retro Up
        pad[5] = Some(PadInput::DpadDown);  // retro Down
        pad[6] = Some(PadInput::DpadLeft);  // retro Left
        pad[7] = Some(PadInput::DpadRight); // retro Right
        pad[8] = Some(PadInput::East);      // retro A
        pad[9] = Some(PadInput::North);     // retro X
        pad[10] = Some(PadInput::L1);       // retro L
        pad[11] = Some(PadInput::R1);       // retro R
        pad[12] = Some(PadInput::L2);       // retro L2
        pad[13] = Some(PadInput::R2);       // retro R2
        pad[14] = Some(PadInput::L3);       // retro L3
        pad[15] = Some(PadInput::R3);       // retro R3

        let mut keys = [None; 16];
        keys[0] = Some(0x5A);  // Z -> B
        keys[1] = Some(0x41);  // A -> Y
        keys[2] = Some(0xA1);  // R-Shift -> Select
        keys[3] = Some(0x0D);  // Enter -> Start
        keys[4] = Some(0x26);  // Up
        keys[5] = Some(0x28);  // Down
        keys[6] = Some(0x25);  // Left
        keys[7] = Some(0x27);  // Right
        keys[8] = Some(0x58);  // X -> A
        keys[9] = Some(0x53);  // S -> X
        keys[10] = Some(0x51); // Q -> L
        keys[11] = Some(0x57); // W -> R
        keys[12] = Some(0x31); // 1 -> L2
        keys[13] = Some(0x32); // 2 -> R2

        let mirror_stick_to_dpad = !matches!(emu_id, "n64" | "psx" | "ps2" | "gc" | "wii" | "dc" | "switch" | "wiiu" | "xbox" | "xbox360" | "pc");
        Self {
            glyph_style: GlyphStyle::Xbox,
            mirror_stick_to_dpad,
            pad,
            keys,
        }
    }

    pub fn file_path(vs5_root: &Path, emu_id: &str) -> PathBuf {
        vs5_root.join("options").join(format!("{emu_id}.controls.json"))
    }

    pub fn load(vs5_root: &Path, emu_id: &str) -> Self {
        let path = Self::file_path(vs5_root, emu_id);
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(profile) = serde_json::from_str::<Self>(&text) {
                return profile;
            }
        }
        Self::default_for(emu_id)
    }

    pub fn save(&self, vs5_root: &Path, emu_id: &str) -> Result<(), String> {
        let path = Self::file_path(vs5_root, emu_id);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| e.to_string())
    }

    /// Evaluates XInput state into libretro joypad bits using this profile.
    pub fn eval_xinput(&self, w_buttons: u16, lt: u8, rt: u8, lx: i16, ly: i16) -> u32 {
        let mut out = 0u32;
        for (retro_bit, bind) in self.pad.iter().enumerate() {
            if let Some(input) = bind {
                if input.is_pressed(w_buttons, lt, rt) {
                    out |= 1u32 << retro_bit;
                }
            }
        }
        if self.mirror_stick_to_dpad {
            const HALF: i16 = 16384;
            if lx < -HALF { out |= bit::LEFT; }
            if lx > HALF { out |= bit::RIGHT; }
            if ly > HALF { out |= bit::UP; }
            if ly < -HALF { out |= bit::DOWN; }
        }
        out
    }

    /// How far the trigger bound to libretro's L2 (12) or R2 (13) is pulled;
    /// 0 when a plain button is bound there.
    pub fn trigger_travel(&self, retro_bit: usize, lt: u8, rt: u8) -> u8 {
        match self.pad[retro_bit] {
            Some(PadInput::L2) => lt,
            Some(PadInput::R2) => rt,
            _ => 0,
        }
    }

    /// Evaluates keyboard/mouse virtual-key states into libretro joypad bits.
    pub fn eval_keys(&self, is_down: impl Fn(u16) -> bool) -> u32 {
        let mut out = 0u32;
        for (retro_bit, vk) in self.keys.iter().enumerate() {
            if let Some(code) = vk {
                if is_down(*code) {
                    out |= 1u32 << retro_bit;
                }
            }
        }
        out
    }
}

/// Captures a single newly-pressed gamepad button/trigger OR keyboard/mouse key
/// while in interactive rebind listening mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapturedInput {
    Pad(PadInput),
    Key(u16),
    Cancel,
}

#[cfg(windows)]
pub fn poll_capture_input(prev_pad_mask: &mut u32, prev_keys: &mut [bool; 256]) -> Option<CapturedInput> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};

    unsafe {
        // 1. Check Escape first -> cancel listening
        let esc = (GetAsyncKeyState(0x1B) as u16 & 0x8000) != 0;
        let was_esc = prev_keys[0x1B];
        prev_keys[0x1B] = esc;
        if esc && !was_esc {
            return Some(CapturedInput::Cancel);
        }

        // 2. Check all XInput slots (0..4) so reconnected/Bluetooth controllers work
        let mut cur_mask = 0u32;
        for slot in 0..4u32 {
            let mut st: XINPUT_STATE = std::mem::zeroed();
            if XInputGetState(slot, &mut st) == 0 {
                let g = st.Gamepad;
                for (i, &inp) in PadInput::ALL.iter().enumerate() {
                    if inp.is_pressed(g.wButtons, g.bLeftTrigger, g.bRightTrigger) {
                        cur_mask |= 1u32 << i;
                    }
                }
                break;
            }
        }
        let rising_pad = cur_mask & !*prev_pad_mask;
        *prev_pad_mask = cur_mask;
        if rising_pad != 0 {
            let idx = rising_pad.trailing_zeros() as usize;
            if let Some(&inp) = PadInput::ALL.get(idx) {
                return Some(CapturedInput::Pad(inp));
            }
        }

        // 3. Check PC keyboard + mouse buttons (skip generic Shift/Ctrl/Alt duplicates 0x10..=0x12)
        for vk in 1u16..255u16 {
            if matches!(vk, 0x10 | 0x11 | 0x12 | 0x1B | 0x5B | 0x5C) {
                continue;
            }
            let down = (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0;
            let was = prev_keys[vk as usize];
            prev_keys[vk as usize] = down;
            if down && !was {
                return Some(CapturedInput::Key(vk));
            }
        }
    }
    None
}

#[cfg(not(windows))]
pub fn poll_capture_input(_prev_pad_mask: &mut u32, _prev_keys: &mut [bool; 256]) -> Option<CapturedInput> {
    None
}

/// Snapshot current physical inputs so holding A/Enter to start rebinding
/// doesn't immediately capture that same button press.
#[cfg(windows)]
pub fn snapshot_capture_state(prev_pad_mask: &mut u32, prev_keys: &mut [bool; 256]) {
    let _ = poll_capture_input(prev_pad_mask, prev_keys);
}

#[cfg(not(windows))]
pub fn snapshot_capture_state(_prev_pad_mask: &mut u32, _prev_keys: &mut [bool; 256]) {}
