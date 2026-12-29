//! The emulator's picture on the whole screen: a live RGBA8 canvas of VISE's
//! overlay (`vise_core_get_ui_bridge`, VISE's `ViseUiDrawBridge`), updated
//! with each new frame of the core and drawn, letterboxed on black, in the
//! HUD callback. The canvas can be updated from any thread; it is drawn only
//! inside the overlay's frame.

use std::ffi::c_void;

/// `vise::core::ViseUiDrawBridge` through `draw_rect_outline` (VISE v0.5.2).
#[repr(C)]
pub struct UiBridge {
    pub size: u32,
    pub ctx: *mut c_void,
    _window_and_widgets: [usize; 9],
    _style: [usize; 2],
    pub draw_rect: Option<unsafe extern "C" fn(*mut c_void, f32, f32, f32, f32, f32, f32, f32, f32, f32)>,
    _text_line_image_fonts: [usize; 8],
    pub create_canvas: Option<unsafe extern "C" fn(*mut c_void, u32, u32) -> u32>,
    pub update_canvas: Option<unsafe extern "C" fn(*mut c_void, u32, *const u8, usize, u32) -> i32>,
    pub draw_canvas: Option<unsafe extern "C" fn(*mut c_void, u32, f32, f32, f32, f32, f32, f32, f32, f32) -> i32>,
    pub destroy_canvas: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    pub get_viewport_size: Option<unsafe extern "C" fn(*mut c_void, *mut f32, *mut f32)>,
    _clip_and_outline: [usize; 3],
}

// SAFETY: the bridge is a table of functions VISE says are callable from any
// thread (drawing only inside the overlay's frame, which the HUD callback is).
unsafe impl Send for UiBridge {}

impl UiBridge {
    /// VISE's bridge, when `vise_core.dll` is loaded and new enough.
    pub fn get() -> Option<UiBridge> {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
            let module = GetModuleHandleA(c"vise_core.dll".as_ptr().cast());
            if module.is_null() {
                return None;
            }
            let f = GetProcAddress(module, c"vise_core_get_ui_bridge".as_ptr().cast())?;
            let get: unsafe extern "C" fn(*mut c_void, u32) -> i32 = std::mem::transmute(f);
            let mut b: UiBridge = std::mem::zeroed();
            if get((&mut b as *mut UiBridge).cast(), std::mem::size_of::<UiBridge>() as u32) == 0 {
                return None;
            }
            (b.size as usize >= std::mem::size_of::<UiBridge>() && b.create_canvas.is_some() && b.draw_canvas.is_some()).then_some(b)
        }
        #[cfg(not(windows))]
        None
    }
}

/// The canvas and what is on it.
pub struct Screen {
    bridge: UiBridge,
    canvas: u32,
    size: (u32, u32),
    seq: u64,
    bar_canvas: u32,
    bar_size: (u32, u32),
    bar_cache_key: (String, i32),
}

impl Screen {
    pub fn new(bridge: UiBridge) -> Self {
        Self {
            bridge,
            canvas: 0,
            size: (0, 0),
            seq: 0,
            bar_canvas: 0,
            bar_size: (0, 0),
            bar_cache_key: (String::new(), i32::MIN),
        }
    }

    /// Puts the latest frame on the canvas 1:1 at the core's native resolution.
    pub fn upload(&mut self, frame: &vs5_retro::Frame) {
        if frame.seq == self.seq || frame.width == 0 || frame.height == 0 {
            return;
        }
        if frame.width > 1920 || frame.height > 1080 {
            return;
        }
        // SAFETY: the bridge's functions with its own context.
        unsafe {
            if self.size != (frame.width, frame.height) {
                self.release();
                let Some(create) = self.bridge.create_canvas else { return };
                self.canvas = create(self.bridge.ctx, frame.width, frame.height);
                self.size = (frame.width, frame.height);
            }
            if self.canvas == 0 {
                return;
            }
            if let Some(update) = self.bridge.update_canvas {
                update(self.bridge.ctx, self.canvas, frame.rgba.as_ptr(), frame.rgba.len(), frame.width * 4);
            }
        }
        self.seq = frame.seq;
    }

    /// Queries the live DX12 overlay viewport size from `ViseUiDrawBridge`.
    /// Preferring this over `DrawApi::viewport_width/height` ensures `TV (Crisp)`
    /// always matches the swapchain coordinate space immediately after a
    /// resolution or window-size change.
    pub fn viewport_size(&self) -> Option<(f32, f32)> {
        let get = self.bridge.get_viewport_size?;
        let (mut w, mut h) = (0.0f32, 0.0f32);
        // SAFETY: `get_viewport_size` writes two f32s for this bridge's ctx.
        unsafe { get(self.bridge.ctx, &mut w, &mut h) };
        (w.is_finite() && h.is_finite() && w > 1.0 && h > 1.0).then_some((w, h))
    }

    /// Black over `bounds`, with the picture centred at its aspect inside
    /// `bounds` (or stretched edge-to-edge across `bounds` when `fill_screen` is true).
    pub fn draw_in_rect(&self, bounds: (f32, f32, f32, f32), aspect: f32, fill_screen: bool) {
        let (bx, by, bw, bh) = bounds;
        if bw <= 0.0 || bh <= 0.0 {
            return;
        }
        let (rx, ry, rw, rh) = if fill_screen {
            (bx, by, bw, bh)
        } else {
            let (lx, ly, lw, lh) = letterbox(bw, bh, aspect);
            (bx + lx, by + ly, lw, lh)
        };
        // SAFETY: called inside the HUD callback, the overlay's frame.
        unsafe {
            if let Some(rect) = self.bridge.draw_rect {
                rect(self.bridge.ctx, bx, by, bw, bh, 0.0, 0.0, 0.0, 1.0, 0.0);
            }
            if self.canvas != 0 {
                if let Some(draw) = self.bridge.draw_canvas {
                    draw(self.bridge.ctx, self.canvas, rx, ry, rw, rh, 1.0, 1.0, 1.0, 1.0);
                }
            }
        }
    }

    /// Black over the whole viewport, the picture centred at its aspect
    /// (or stretched edge-to-edge when `fill_screen` is enabled for ultrawide / no-bars mode).
    pub fn draw(&self, viewport: (f32, f32), aspect: f32, fill_screen: bool) {
        self.draw_in_rect((0.0, 0.0, viewport.0, viewport.1), aspect, fill_screen);
    }

    /// Draws the scaled compact centered bottom shader/loading progress pill
    /// inside `bounds`, caching the uploaded canvas texture by `(label, step)`
    /// so `on_hud()` does zero TTF rendering or GPU uploads on unchanged frames.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shader_bar_cached<F>(
        &mut self,
        bounds: (f32, f32, f32, f32),
        aspect: f32,
        fill_screen: bool,
        label: &str,
        step: i32,
        bar_w: u32,
        bar_h: u32,
        render: F,
    ) where
        F: FnOnce() -> Vec<u8>,
    {
        let (bx_in, by_in, bw, bh) = bounds;
        if bw <= 0.0 || bh <= 0.0 || bar_w == 0 || bar_h == 0 {
            return;
        }
        unsafe {
            let need_create = self.bar_size != (bar_w, bar_h) || self.bar_canvas == 0;
            if need_create {
                if self.bar_canvas != 0 {
                    if let Some(destroy) = self.bridge.destroy_canvas {
                        destroy(self.bridge.ctx, self.bar_canvas);
                    }
                    self.bar_canvas = 0;
                }
                if let Some(create) = self.bridge.create_canvas {
                    self.bar_canvas = create(self.bridge.ctx, bar_w, bar_h);
                    self.bar_size = (bar_w, bar_h);
                }
            }
            if self.bar_canvas == 0 {
                return;
            }
            if need_create || self.bar_cache_key.0 != label || self.bar_cache_key.1 != step {
                let bar_rgba = render();
                if let Some(update) = self.bridge.update_canvas {
                    update(self.bridge.ctx, self.bar_canvas, bar_rgba.as_ptr(), bar_rgba.len(), bar_w * 4);
                }
                self.bar_cache_key.0.clear();
                self.bar_cache_key.0.push_str(label);
                self.bar_cache_key.1 = step;
            }
            let (x, y, w, h) = if fill_screen {
                (bx_in, by_in, bw, bh)
            } else {
                let (lx, ly, lw, lh) = letterbox(bw, bh, aspect);
                (bx_in + lx, by_in + ly, lw, lh)
            };
            let scaled_w = (w * 0.42).clamp(200.0, 480.0);
            let scaled_h = (scaled_w * (bar_h as f32 / bar_w as f32)).clamp(20.0, (h * 0.09).max(20.0));
            let bx = x + (w - scaled_w) * 0.5;
            let by = y + h - scaled_h - (h * 0.025).clamp(6.0, 28.0);
            if let Some(draw) = self.bridge.draw_canvas {
                draw(self.bridge.ctx, self.bar_canvas, bx, by, scaled_w, scaled_h, 1.0, 1.0, 1.0, 1.0);
            }
        }
    }

    pub fn release(&mut self) {
        if self.canvas != 0 {
            if let Some(destroy) = self.bridge.destroy_canvas {
                // SAFETY: a canvas this screen made.
                unsafe { destroy(self.bridge.ctx, self.canvas) };
            }
        }
        if self.bar_canvas != 0 {
            if let Some(destroy) = self.bridge.destroy_canvas {
                // SAFETY: a canvas this screen made.
                unsafe { destroy(self.bridge.ctx, self.bar_canvas) };
            }
        }
        self.canvas = 0;
        self.size = (0, 0);
        self.seq = 0;
        self.bar_canvas = 0;
        self.bar_size = (0, 0);
        self.bar_cache_key = (String::new(), i32::MIN);
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.release();
    }
}

/// Optional user-overridable normalized TV bezel rect `(x0, y0, x1, y1)` loaded
/// from `VIbeStation5\tv_rect.txt` (four whitespace-separated floats).
static TV_RECT_OVERRIDE: std::sync::Mutex<Option<(f32, f32, f32, f32)>> = std::sync::Mutex::new(None);

/// Loads an optional `x0 y0 x1 y1` normalized bezel calibration from `path`.
pub fn load_tv_rect_override(path: &std::path::Path) {
    let parsed = std::fs::read_to_string(path).ok().and_then(|text| {
        let vals: Vec<f32> = text
            .split_whitespace()
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        if vals.len() >= 4
            && vals[0] >= 0.0
            && vals[1] >= 0.0
            && vals[2] <= 1.0
            && vals[3] <= 1.0
            && vals[2] > vals[0] + 0.1
            && vals[3] > vals[1] + 0.1
        {
            Some((vals[0], vals[1], vals[2], vals[3]))
        } else {
            None
        }
    });
    *TV_RECT_OVERRIDE.lock().unwrap() = parsed;
}

/// Screen-space inner rectangle of the living-room TV bezel.
///
/// The base title uses a Hor+ (fixed vertical FOV) 3D camera, so the in-world
/// 16:9 TV mesh stays at a constant fraction of viewport *height* (`vh`) across
/// every resolution and aspect ratio (16:10, 16:9, 21:9, 32:9, 4:3) while its
/// horizontal span scales with `vh` rather than `vw`.
///
/// Calibrated at 16:10 (`x=[0.1315..0.8675]`, `y=[0.1605..0.8195]`):
/// - `w / vh = (0.8675 - 0.1315) * 1.6 = 1.1776`
/// - `h / vh = 0.8195 - 0.1605 = 0.6590` (`w / h = 1.787 ≈ 16:9`)
/// - `dx / vh = ((0.1315 + 0.8675) * 0.5 - 0.5) * 1.6 = -0.0008`
///
/// If `VIbeStation5\tv_rect.txt` is present, its normalized `(x0, y0, x1, y1)`
/// override is applied directly to the active viewport.
pub fn tv_bezel_rect(vw: f32, vh: f32) -> (f32, f32, f32, f32) {
    if vw <= 0.0 || vh <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    if let Some((x0, y0, x1, y1)) = *TV_RECT_OVERRIDE.lock().unwrap() {
        return (vw * x0, vh * y0, vw * (x1 - x0), vh * (y1 - y0));
    }
    const REF_ASPECT: f32 = 16.0 / 10.0;
    const W_VH: f32 = (0.8675 - 0.1315) * REF_ASPECT; // 1.1776
    const H_VH: f32 = 0.8195 - 0.1605;                // 0.6590
    const Y0_VH: f32 = 0.1605;
    const DX_VH: f32 = ((0.1315 + 0.8675) * 0.5 - 0.5) * REF_ASPECT; // -0.0008

    let mut w = vh * W_VH;
    let mut h = vh * H_VH;
    let cy = vh * (Y0_VH + H_VH * 0.5);
    let cx = vw * 0.5 + vh * DX_VH;

    // On unusually narrow viewports (< 4:3), fit horizontally without overflowing.
    if w > vw * 0.96 {
        let s = (vw * 0.96) / w;
        w *= s;
        h *= s;
    }
    (cx - w * 0.5, cy - h * 0.5, w, h)
}

/// The largest rectangle of `aspect` that fits `vw` by `vh`, centred.
pub fn letterbox(vw: f32, vh: f32, aspect: f32) -> (f32, f32, f32, f32) {
    let aspect = if aspect.is_finite() && aspect > 0.1 { aspect } else { 4.0 / 3.0 };
    let (w, h) = if vw / vh > aspect { (vh * aspect, vh) } else { (vw, vw / aspect) };
    ((vw - w) / 2.0, (vh - h) / 2.0, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn bridge_layout_matches_vise() {
        // size, ctx, then 19 function pointers before create_canvas.
        assert_eq!(offset_of!(UiBridge, draw_rect), 16 + 11 * 8);
        assert_eq!(offset_of!(UiBridge, create_canvas), 16 + 20 * 8);
        assert_eq!(offset_of!(UiBridge, get_viewport_size), 16 + 24 * 8);
        assert_eq!(size_of::<UiBridge>(), 16 + 28 * 8);
    }

    #[test]
    fn letterbox_pillars_and_bars() {
        assert_eq!(letterbox(1920.0, 1080.0, 4.0 / 3.0), (240.0, 0.0, 1440.0, 1080.0));
        assert_eq!(letterbox(1000.0, 1000.0, 2.0), (0.0, 250.0, 1000.0, 500.0));
    }

    #[test]
    fn tv_bezel_preserves_tv_aspect_across_resolutions() {
        let (x10, y10, w10, h10) = tv_bezel_rect(3840.0, 2400.0);
        assert!((x10 / 3840.0 - 0.1315).abs() < 1e-4);
        assert!((y10 / 2400.0 - 0.1605).abs() < 1e-4);
        assert!(((x10 + w10) / 3840.0 - 0.8675).abs() < 1e-4);
        assert!(((y10 + h10) / 2400.0 - 0.8195).abs() < 1e-4);

        let (_, y9, w9, h9) = tv_bezel_rect(1920.0, 1080.0);
        assert!((y9 / 1080.0 - 0.1605).abs() < 1e-4);
        assert!((w9 / h9 - w10 / h10).abs() < 1e-4);

        let (_, y21, w21, h21) = tv_bezel_rect(3440.0, 1440.0);
        assert!((y21 / 1440.0 - 0.1605).abs() < 1e-4);
        assert!((w21 / h21 - w10 / h10).abs() < 1e-4);
    }
}
