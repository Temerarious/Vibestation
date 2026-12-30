//! 512x288 (exact 16:9, within VISE's 512x512 UIImage override limit)
//! native-style console dashboard renderer for the living-room TV.
//!
//! Renders at 1024x576 internally and 2x2 box-downsamples to 512x288 for
//! crisp anti-aliased typography and smooth gradients. Matches the stock
//! console home screen layout:
//! - Top navigation bar (`Games` active glass tab, `Videos`, `Downloads`,
//!   `Friends`, page indicator, status icons & profile ring)
//! - Hero section: full-bleed photorealistic tabletop console + games art
//!   loaded from `scripts/vibestation5/art/<id>.{png,jpg}`, with a smooth
//!   left-to-right cinema scrim and crisp `Inter.ttf` typography on the left
//!   (platform badge, title, subtitle, description, developer/license/homepage
//!   credits, and ready/install status).
//! - Bottom carousel shelf: fixed 3-per-page horizontal 16:9 boxart tiles
//!   (Pages 1..4 across `vs5_catalog::EMULATORS`), each showing its own
//!   cropped tabletop console + games art, title, and developer credit, with
//!   the active tile highlighted in a bright cyan/white border.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};
use image::imageops::FilterType;
use image::RgbaImage;
use vs5_catalog::{Emulator, Status as CatalogStatus, EMULATORS};

pub const CARD_WIDTH: u32 = 512;
pub const CARD_HEIGHT: u32 = 288;

const RENDER_W: usize = 1024;
const RENDER_H: usize = 576;

static INTER_TTF: &[u8] = include_bytes!("../../scripts/vibestation5/Inter.ttf");

fn font() -> &'static FontRef<'static> {
    static FONT: OnceLock<FontRef<'static>> = OnceLock::new();
    FONT.get_or_init(|| FontRef::try_from_slice(INTER_TTF).expect("embedded Inter.ttf must be valid"))
}

/// Pre-loaded tabletop artwork per emulator ID (`"nes"`, `"n64"`, etc.) so each
/// image is decoded from disk once and reused across both the hero backdrop
/// and the 3-tile bottom shelf.
#[derive(Default)]
pub struct ArtBank {
    /// Full 1024x576 hero backgrounds.
    heroes: HashMap<&'static str, RgbaImage>,
    /// Cropped 304x140 tabletop tile thumbnails focused on the console & games.
    tiles: HashMap<&'static str, RgbaImage>,
}

const TILE_W: u32 = 304;
const TILE_H: u32 = 140;

impl ArtBank {
    /// Loads `<id>.png` or `<id>.jpg` for each emulator from the given search
    /// directories (first match wins). Missing images fall back gracefully to
    /// the procedural gradient background.
    pub fn load(search_dirs: &[&Path]) -> Self {
        let mut bank = Self::default();
        for emu in EMULATORS {
            let Some(img) = load_first_image(search_dirs, emu.id) else {
                continue;
            };
            let hero = image::imageops::resize(&img, RENDER_W as u32, RENDER_H as u32, FilterType::Triangle);

            // Crop the right ~68% of the 16:9 tabletop shot (where the console,
            // controller, and cartridges sit) for the 304x140 boxart tile so
            // the hardware fills the tile instead of dark negative space.
            let (sw, sh) = (img.width(), img.height());
            let crop_x = (sw as f32 * 0.28) as u32;
            let crop_w = sw.saturating_sub(crop_x).max(1);
            let target_aspect = TILE_W as f32 / TILE_H as f32;
            let crop_h = ((crop_w as f32 / target_aspect) as u32).min(sh).max(1);
            let crop_y = ((sh.saturating_sub(crop_h)) as f32 * 0.62) as u32;
            let sub = image::imageops::crop_imm(&img, crop_x, crop_y, crop_w, crop_h).to_image();
            let tile = image::imageops::resize(&sub, TILE_W, TILE_H, FilterType::Triangle);

            bank.heroes.insert(emu.id, hero);
            bank.tiles.insert(emu.id, tile);
        }
        bank
    }

    pub fn loaded_count(&self) -> usize {
        self.heroes.len()
    }
}

fn load_first_image(search_dirs: &[&Path], id: &str) -> Option<RgbaImage> {
    for dir in search_dirs {
        for ext in ["png", "jpg", "jpeg"] {
            let p = dir.join(format!("{id}.{ext}"));
            if p.is_file() {
                if let Ok(dyn_img) = image::open(&p) {
                    return Some(dyn_img.to_rgba8());
                }
            }
        }
    }
    None
}

#[derive(Clone, Copy)]
struct Theme {
    bg_left: [u8; 3],
    bg_right: [u8; 3],
    accent: [u8; 3],
    short_tag: &'static str,
}

fn theme_for(id: &str) -> Theme {
    match id {
        "nes" => Theme {
            bg_left: [14, 16, 22],
            bg_right: [76, 22, 32],
            accent: [236, 68, 76],
            short_tag: "NES",
        },
        "snes" => Theme {
            bg_left: [14, 14, 24],
            bg_right: [62, 38, 102],
            accent: [164, 126, 252],
            short_tag: "SNES",
        },
        "n64" => Theme {
            bg_left: [12, 20, 16],
            bg_right: [28, 72, 54],
            accent: [62, 212, 128],
            short_tag: "N64",
        },
        "gb" => Theme {
            bg_left: [14, 20, 16],
            bg_right: [48, 80, 46],
            accent: [158, 214, 86],
            short_tag: "GB / GBC",
        },
        "gba" => Theme {
            bg_left: [14, 16, 28],
            bg_right: [42, 54, 116],
            accent: [112, 144, 255],
            short_tag: "GBA",
        },
        "sega" => Theme {
            bg_left: [12, 16, 28],
            bg_right: [28, 58, 110],
            accent: [68, 156, 255],
            short_tag: "SEGA",
        },
        "psx" => Theme {
            bg_left: [14, 18, 24],
            bg_right: [30, 74, 88],
            accent: [70, 204, 224],
            short_tag: "PS1",
        },
        "pce" => Theme {
            bg_left: [16, 16, 22],
            bg_right: [84, 48, 26],
            accent: [248, 150, 62],
            short_tag: "PCE / TG16",
        },
        "a2600" => Theme {
            bg_left: [18, 14, 12],
            bg_right: [92, 50, 24],
            accent: [246, 166, 68],
            short_tag: "ATARI 2600",
        },
        "arcade" => Theme {
            bg_left: [16, 12, 24],
            bg_right: [94, 28, 66],
            accent: [250, 86, 156],
            short_tag: "ARCADE",
        },
        "nds" => Theme {
            bg_left: [12, 18, 28],
            bg_right: [30, 72, 108],
            accent: [94, 206, 252],
            short_tag: "NINTENDO DS",
        },
        "saturn" => Theme {
            bg_left: [12, 16, 28],
            bg_right: [24, 52, 108],
            accent: [76, 152, 255],
            short_tag: "SATURN",
        },
        "s32x" => Theme {
            bg_left: [18, 12, 14],
            bg_right: [92, 24, 30],
            accent: [242, 76, 76],
            short_tag: "SEGA 32X",
        },
        "a7800" => Theme {
            bg_left: [16, 16, 20],
            bg_right: [76, 62, 46],
            accent: [224, 186, 112],
            short_tag: "ATARI 7800",
        },
        "lynx" => Theme {
            bg_left: [16, 16, 20],
            bg_right: [88, 48, 24],
            accent: [252, 148, 52],
            short_tag: "ATARI LYNX",
        },
        "jaguar" => Theme {
            bg_left: [18, 12, 16],
            bg_right: [94, 24, 34],
            accent: [238, 62, 76],
            short_tag: "JAGUAR",
        },
        "c64" => Theme {
            bg_left: [18, 16, 14],
            bg_right: [72, 62, 48],
            accent: [216, 174, 106],
            short_tag: "C64",
        },
        "gc" => Theme {
            bg_left: [16, 14, 30],
            bg_right: [56, 42, 118],
            accent: [128, 106, 255],
            short_tag: "GAMECUBE",
        },
        "wii" => Theme {
            bg_left: [12, 20, 28],
            bg_right: [28, 76, 104],
            accent: [92, 224, 255],
            short_tag: "WII",
        },
        "ps2" => Theme {
            bg_left: [10, 14, 28],
            bg_right: [20, 44, 114],
            accent: [56, 134, 255],
            short_tag: "PS2",
        },
        "dc" => Theme {
            bg_left: [20, 16, 16],
            bg_right: [96, 44, 22],
            accent: [242, 108, 44],
            short_tag: "DREAMCAST",
        },
        "switch" => Theme {
            bg_left: [24, 12, 18],
            bg_right: [108, 22, 34],
            accent: [236, 48, 64],
            short_tag: "SWITCH / NX2",
        },
        "wiiu" => Theme {
            bg_left: [10, 18, 28],
            bg_right: [18, 64, 104],
            accent: [0, 178, 240],
            short_tag: "WII U",
        },
        "xbox360" => Theme {
            bg_left: [12, 20, 14],
            bg_right: [28, 76, 36],
            accent: [92, 208, 56],
            short_tag: "XBOX 360",
        },
        "xbox" => Theme {
            bg_left: [10, 18, 12],
            bg_right: [20, 68, 28],
            accent: [64, 224, 68],
            short_tag: "XBOX",
        },
        "pc" => Theme {
            bg_left: [10, 16, 26],
            bg_right: [24, 54, 88],
            accent: [96, 198, 255],
            short_tag: "PC / STEAM",
        },
        _ => Theme {
            bg_left: [14, 18, 26],
            bg_right: [38, 62, 92],
            accent: [88, 178, 250],
            short_tag: "EMULATOR",
        },
    }
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self { w, h, px: vec![0; w * h * 4] }
    }

    #[inline]
    fn blend(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || a == 0 {
            return;
        }
        let i = ((y as usize) * self.w + (x as usize)) * 4;
        if a == 255 {
            self.px[i] = r;
            self.px[i + 1] = g;
            self.px[i + 2] = b;
            self.px[i + 3] = 255;
        } else {
            let alpha = a as u32;
            let inv = 255 - alpha;
            self.px[i] = ((r as u32 * alpha + self.px[i] as u32 * inv + 127) / 255) as u8;
            self.px[i + 1] = ((g as u32 * alpha + self.px[i + 1] as u32 * inv + 127) / 255) as u8;
            self.px[i + 2] = ((b as u32 * alpha + self.px[i + 2] as u32 * inv + 127) / 255) as u8;
            self.px[i + 3] = 255;
        }
    }

    #[inline]
    fn set(&mut self, x: i32, y: i32, c: [u8; 4]) {
        self.blend(x, y, c[0], c[1], c[2], c[3]);
    }

    fn blit_rgba(&mut self, dst_x: i32, dst_y: i32, img: &RgbaImage, dim_pct: u32) {
        let iw = img.width() as i32;
        let ih = img.height() as i32;
        let raw = img.as_raw();
        for yy in 0..ih {
            let py = dst_y + yy;
            if py < 0 || py >= self.h as i32 {
                continue;
            }
            for xx in 0..iw {
                let px = dst_x + xx;
                if px < 0 || px >= self.w as i32 {
                    continue;
                }
                let si = ((yy as usize) * (iw as usize) + (xx as usize)) * 4;
                let r = ((raw[si] as u32 * dim_pct) / 100) as u8;
                let g = ((raw[si + 1] as u32 * dim_pct) / 100) as u8;
                let b = ((raw[si + 2] as u32 * dim_pct) / 100) as u8;
                let a = raw[si + 3];
                self.blend(px, py, r, g, b, a);
            }
        }
    }

    fn fill_fallback_bg(&mut self, left: [u8; 3], right: [u8; 3]) {
        let wmax = (self.w - 1) as u32;
        for y in 0..self.h {
            for x in 0..self.w {
                let tx = x as u32;
                let r = (left[0] as u32 * (wmax - tx) + right[0] as u32 * tx) / wmax;
                let g = (left[1] as u32 * (wmax - tx) + right[1] as u32 * tx) / wmax;
                let b = (left[2] as u32 * (wmax - tx) + right[2] as u32 * tx) / wmax;
                let i = (y * self.w + x) * 4;
                self.px[i] = r as u8;
                self.px[i + 1] = g as u8;
                self.px[i + 2] = b as u8;
                self.px[i + 3] = 255;
            }
        }
    }

    /// Applies the cinematic dark scrim over the hero tabletop image:
    /// - Smooth left-to-right fade so the left typography is crystal clear
    /// - Subtle top vignette for the navigation bar
    /// - Smooth bottom vignette behind the 3-tile shelf
    fn apply_hero_scrim(&mut self) {
        for y in 0..self.h {
            // Top bar vignette (0..78)
            let top_a: f32 = if y < 78 {
                0.62 * (1.0 - (y as f32 / 78.0)).powf(1.4)
            } else {
                0.0
            };
            // Bottom shelf vignette (340..576)
            let bot_a: f32 = if y > 340 {
                let t = ((y - 340) as f32 / (self.h - 340) as f32).clamp(0.0, 1.0);
                0.84 * t.powf(1.35)
            } else {
                0.0
            };

            for x in 0..self.w {
                // Left-side text readability scrim (0..580)
                let left_a: f32 = if x < 580 {
                    let t = 1.0 - (x as f32 / 580.0);
                    0.82 * t.powf(1.55)
                } else {
                    0.0
                };
                // Combine alpha smoothly: 1 - (1-a1)(1-a2)(1-a3)
                let a = 1.0 - (1.0 - top_a) * (1.0 - bot_a) * (1.0 - left_a);
                if a > 0.004 {
                    let alpha = (a * 255.0).round() as u8;
                    self.blend(x as i32, y as i32, 8, 10, 15, alpha);
                }
            }
        }
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 4]) {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.w as i32);
        let y1 = (y + h).min(self.h as i32);
        for yy in y0..y1 {
            for xx in x0..x1 {
                self.set(xx, yy, c);
            }
        }
    }

    fn rounded_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: [u8; 4]) {
        let r = r.min(w / 2).min(h / 2).max(0);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.w as i32);
        let y1 = (y + h).min(self.h as i32);
        let r2 = (r * r) as f32;
        for yy in y0..y1 {
            for xx in x0..x1 {
                let lx = xx - x;
                let ly = yy - y;
                let dx = if lx < r {
                    r - lx
                } else if lx >= w - r {
                    lx - (w - r - 1)
                } else {
                    0
                };
                let dy = if ly < r {
                    r - ly
                } else if ly >= h - r {
                    ly - (h - r - 1)
                } else {
                    0
                };
                if dx == 0 || dy == 0 || ((dx * dx + dy * dy) as f32) <= r2 {
                    self.set(xx, yy, c);
                }
            }
        }
    }

    fn rect_outline(&mut self, x: i32, y: i32, w: i32, h: i32, thick: i32, c: [u8; 4]) {
        self.rect(x, y, w, thick, c);
        self.rect(x, y + h - thick, w, thick, c);
        self.rect(x, y + thick, thick, h - 2 * thick, c);
        self.rect(x + w - thick, y + thick, thick, h - 2 * thick, c);
    }

    fn circle(&mut self, cx: i32, cy: i32, r: i32, c: [u8; 4]) {
        let r2 = r * r;
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r2 {
                    self.set(cx + dx, cy + dy, c);
                }
            }
        }
    }

    fn ring(&mut self, cx: i32, cy: i32, r_out: i32, r_in: i32, c: [u8; 4]) {
        let ro2 = r_out * r_out;
        let ri2 = r_in * r_in;
        for dy in -r_out..=r_out {
            for dx in -r_out..=r_out {
                let d2 = dx * dx + dy * dy;
                if d2 <= ro2 && d2 >= ri2 {
                    self.set(cx + dx, cy + dy, c);
                }
            }
        }
    }

    fn measure_ttf(&self, text: &str, px: f32) -> f32 {
        let f = font();
        let scaled = f.as_scaled(PxScale::from(px));
        let mut width = 0.0f32;
        let mut prev = None;
        for ch in text.chars() {
            let gid = scaled.glyph_id(ch);
            if let Some(p) = prev {
                width += scaled.kern(p, gid);
            }
            width += scaled.h_advance(gid);
            prev = Some(gid);
        }
        width
    }

    fn draw_ttf_pass(&mut self, x: f32, y: f32, text: &str, px: f32, c: [u8; 4]) {
        let f = font();
        let scale = PxScale::from(px);
        let scaled = f.as_scaled(scale);
        let baseline = y + scaled.ascent();
        let mut cursor = x;
        let mut prev = None;
        for ch in text.chars() {
            let gid = scaled.glyph_id(ch);
            if let Some(p) = prev {
                cursor += scaled.kern(p, gid);
            }
            let glyph = gid.with_scale_and_position(scale, point(cursor, baseline));
            if let Some(outlined) = f.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                let ox = bounds.min.x.floor() as i32;
                let oy = bounds.min.y.floor() as i32;
                outlined.draw(|gx, gy, cov| {
                    let cov = cov.clamp(0.0, 1.0);
                    let a = ((cov * c[3] as f32) + 0.5) as u8;
                    if a > 0 {
                        self.blend(ox + gx as i32, oy + gy as i32, c[0], c[1], c[2], a);
                    }
                });
            }
            cursor += scaled.h_advance(gid);
            prev = Some(gid);
        }
    }

    /// Draws anti-aliased `Inter.ttf` text with an optional subtle drop shadow
    /// and optional faux-bold thickening so titles stay razor-sharp after 2x2
    /// downsampling to 512x288.
    #[allow(clippy::too_many_arguments)]
    fn draw_ttf(&mut self, x: f32, y: f32, text: &str, px: f32, c: [u8; 4], bold: bool, shadow: bool) {
        if shadow {
            let sc = [4, 6, 10, (c[3] as u32 * 185 / 255) as u8];
            self.draw_ttf_pass(x + 1.5, y + 2.0, text, px, sc);
            if bold {
                self.draw_ttf_pass(x + 2.4, y + 2.0, text, px, sc);
            }
        }
        self.draw_ttf_pass(x, y, text, px, c);
        if bold {
            self.draw_ttf_pass(x + 0.9, y, text, px, c);
        }
    }

    fn fit_ttf(&self, text: &str, px: f32, max_w: f32) -> String {
        if self.measure_ttf(text, px) <= max_w {
            return text.to_owned();
        }
        let mut s: String = text.to_owned();
        while !s.is_empty() {
            s.pop();
            let cand = format!("{s}...");
            if self.measure_ttf(&cand, px) <= max_w {
                return cand;
            }
        }
        "...".to_owned()
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_ttf_wrapped(
        &mut self,
        x: f32,
        mut y: f32,
        text: &str,
        px: f32,
        max_w: f32,
        max_lines: usize,
        line_h: f32,
        c: [u8; 4],
    ) -> f32 {
        let mut lines = 0usize;
        let mut cur = String::new();
        for word in text.split_whitespace() {
            let cand = if cur.is_empty() {
                word.to_owned()
            } else {
                format!("{cur} {word}")
            };
            if self.measure_ttf(&cand, px) > max_w && !cur.is_empty() {
                self.draw_ttf(x, y, &cur, px, c, false, true);
                y += line_h;
                lines += 1;
                if lines >= max_lines {
                    return y;
                }
                cur = word.to_owned();
            } else {
                cur = cand;
            }
        }
        if !cur.is_empty() && lines < max_lines {
            let line = self.fit_ttf(&cur, px, max_w);
            self.draw_ttf(x, y, &line, px, c, false, true);
            y += line_h;
        }
        y
    }

    /// 2x2 box-filter downsample from 1024x576 -> 512x288 for crisp anti-aliasing.
    fn downsample_2x(&self) -> Vec<u8> {
        let out_w = self.w / 2;
        let out_h = self.h / 2;
        let mut out = vec![0u8; out_w * out_h * 4];
        for y in 0..out_h {
            for x in 0..out_w {
                let p00 = ((y * 2) * self.w + (x * 2)) * 4;
                let p10 = ((y * 2) * self.w + (x * 2 + 1)) * 4;
                let p01 = ((y * 2 + 1) * self.w + (x * 2)) * 4;
                let p11 = ((y * 2 + 1) * self.w + (x * 2 + 1)) * 4;
                let dst = (y * out_w + x) * 4;
                for ch in 0..4 {
                    let sum = self.px[p00 + ch] as u32
                        + self.px[p10 + ch] as u32
                        + self.px[p01 + ch] as u32
                        + self.px[p11 + ch] as u32;
                    out[dst + ch] = ((sum + 2) / 4) as u8;
                }
            }
        }
        out
    }
}

fn draw_top_bar(c: &mut Canvas, page: usize, total_pages: usize) {
    let dim = [178, 188, 204, 235];
    let white = [246, 249, 255, 255];

    // Home icon
    c.rect(40, 27, 16, 12, dim);
    c.rect(44, 21, 8, 6, dim);
    c.rect(46, 32, 4, 7, [14, 18, 26, 255]);

    // Active frosted "Games" tab matching the stock console header
    c.rect(74, 0, 88, 56, [255, 255, 255, 28]);
    c.rect(74, 53, 88, 3, [120, 226, 248, 235]);
    c.draw_ttf(91.0, 20.0, "Games", 18.0, white, true, true);
    c.draw_ttf(180.0, 20.0, "Videos", 18.0, dim, false, true);
    c.draw_ttf(264.0, 20.0, "Downloads", 18.0, dim, false, true);
    c.draw_ttf(382.0, 20.0, "Friends", 18.0, dim, false, true);

    // Subtle page pill + right-side profile ring (matching stock console)
    let page_txt = format!("Emulators  {}/{}", page + 1, total_pages);
    let pw = c.measure_ttf(&page_txt, 15.0);
    let px = 936.0 - pw - 22.0;
    c.rounded_rect(px as i32 - 12, 16, pw as i32 + 24, 26, 12, [255, 255, 255, 22]);
    c.draw_ttf(px, 21.0, &page_txt, 15.0, [218, 228, 242, 245], false, false);

    // Green profile smiley ring on far right (same visual cue as stock console)
    c.ring(972, 29, 16, 13, [76, 218, 178, 245]);
    c.circle(966, 26, 2, [76, 218, 178, 245]);
    c.circle(978, 26, 2, [76, 218, 178, 245]);
    c.rect(967, 34, 10, 2, [76, 218, 178, 245]);
}

fn short_developer(authors: &str) -> String {
    // Keep tile developer credit concise (e.g. "M. Bibaud (Sour)" or "Libretro / Mupen64Plus").
    if authors.len() <= 26 {
        return authors.to_owned();
    }
    if let Some(first) = authors.split(',').next() {
        format!("{}, et al.", first.trim())
    } else {
        authors.to_owned()
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_boxart_tile(
    c: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    emu: Option<&Emulator>,
    selected: bool,
    art: &ArtBank,
) {
    let Some(emu) = emu else {
        // Subtle "Back to Stock Console" slot on Page 4 so the 3-tile grid stays balanced.
        c.rect(x, y, w, h, [14, 18, 26, 200]);
        c.rect_outline(x, y, w, h, 2, [255, 255, 255, 34]);
        c.draw_ttf(x as f32 + 22.0, y as f32 + 46.0, "Stock Console", 20.0, [176, 186, 204, 220], true, false);
        c.draw_ttf(x as f32 + 22.0, y as f32 + 76.0, "Press Next to return to stock titles", 13.5, [128, 138, 158, 210], false, false);
        return;
    };

    let t = theme_for(emu.id);

    // Tile background: cropped tabletop console + games photo, or theme gradient fallback.
    if let Some(tile_img) = art.tiles.get(emu.id) {
        let dim_pct = if selected { 100 } else { 62 };
        c.blit_rgba(x, y, tile_img, dim_pct);
    } else {
        let dim_mult = if selected { 255u32 } else { 150u32 };
        for yy in 0..h {
            let frac = (yy as u32 * 255) / (h.max(1) as u32);
            let r = ((t.bg_right[0] as u32 * (255 - frac) + t.bg_left[0] as u32 * frac) / 255) * dim_mult / 255;
            let g = ((t.bg_right[1] as u32 * (255 - frac) + t.bg_left[1] as u32 * frac) / 255) * dim_mult / 255;
            let b = ((t.bg_right[2] as u32 * (255 - frac) + t.bg_left[2] as u32 * frac) / 255) * dim_mult / 255;
            for xx in 0..w {
                c.set(x + xx, y + yy, [r as u8, g as u8, b as u8, 255]);
            }
        }
    }

    // Bottom-up dark readability scrim across the lower 62% of the tile
    let scrim_start = (h * 38) / 100;
    for yy in scrim_start..h {
        let frac = (yy - scrim_start) as f32 / (h - scrim_start).max(1) as f32;
        let alpha = ((if selected { 215.0 } else { 228.0 }) * frac.powf(1.25)) as u8;
        for xx in 0..w {
            c.blend(x + xx, y + yy, 8, 10, 16, alpha);
        }
    }

    // Top-left crisp system pill badge (e.g. "N64", "SNES", "PS1")
    let tag_w = c.measure_ttf(t.short_tag, 12.5);
    let pill_w = (tag_w as i32) + 18;
    c.rounded_rect(x + 12, y + 12, pill_w, 22, 6, [10, 14, 22, if selected { 205 } else { 165 }]);
    let tag_col = if selected {
        [t.accent[0], t.accent[1], t.accent[2], 255]
    } else {
        [182, 192, 210, 210]
    };
    c.draw_ttf((x + 21) as f32, (y + 15) as f32, t.short_tag, 12.5, tag_col, true, false);

    // Tile title + developer credit at bottom-left
    let title_col = if selected { [252, 254, 255, 255] } else { [204, 212, 226, 230] };
    let dev_col = if selected { [196, 210, 228, 245] } else { [146, 156, 174, 215] };
    let title_txt = c.fit_ttf(emu.title, 22.0, (w - 28) as f32);
    let dev_txt = c.fit_ttf(&short_developer(emu.authors), 13.5, (w - 28) as f32);
    c.draw_ttf((x + 14) as f32, (y + h - 52) as f32, &title_txt, 22.0, title_col, true, true);
    c.draw_ttf((x + 14) as f32, (y + h - 25) as f32, &dev_txt, 13.5, dev_col, false, true);

    // Selection frame matching stock console (bright white/cyan border + bottom glow bar)
    if selected {
        c.rect_outline(x - 1, y - 1, w + 2, h + 2, 1, [120, 232, 255, 135]);
        c.rect_outline(x, y, w, h, 3, [238, 248, 255, 255]);
        c.rect(x + 3, y + h - 6, w - 6, 3, [96, 226, 250, 255]);
    } else {
        c.rect_outline(x, y, w, h, 1, [255, 255, 255, 42]);
    }
}

/// Renders a 512x288 tight RGBA8 native console dashboard screen (2x2 supersampled
/// from 1024x576) for `EMULATORS[emu_index]`, compositing the photorealistic
/// tabletop console art, crisp `Inter.ttf` hero info block, and fixed 3-per-page
/// bottom boxart shelf.
pub fn render_emulator_card(emu_index: usize, status: &CatalogStatus, art: &ArtBank) -> Vec<u8> {
    let n = EMULATORS.len();
    let idx = emu_index % n;
    let emu = &EMULATORS[idx];
    let theme = theme_for(emu.id);
    let mut c = Canvas::new(RENDER_W, RENDER_H);

    // 1. Full-bleed hero tabletop console + games backdrop
    if let Some(hero) = art.heroes.get(emu.id) {
        c.blit_rgba(0, 0, hero, 100);
    } else {
        c.fill_fallback_bg(theme.bg_left, theme.bg_right);
    }
    c.apply_hero_scrim();

    let total_pages = n.div_ceil(3);
    let page = idx / 3;
    draw_top_bar(&mut c, page, total_pages);

    // 2. Hero left info block (aligned to stock console's Street Trash III info layout)
    let lx = 44.0f32;
    let accent = [theme.accent[0], theme.accent[1], theme.accent[2], 255];

    // System tag pill above the title
    let tag_w = c.measure_ttf(theme.short_tag, 14.0);
    c.rounded_rect(lx as i32, 86, tag_w as i32 + 22, 26, 6, [theme.accent[0], theme.accent[1], theme.accent[2], 42]);
    c.rect(lx as i32, 86, 4, 26, accent);
    c.draw_ttf(lx + 12.0, 91.0, theme.short_tag, 14.0, [242, 248, 255, 255], true, false);

    // Big crisp emulator title
    let title_px = if emu.title.len() <= 12 { 56.0 } else { 46.0 };
    let title_txt = c.fit_ttf(emu.title, title_px, 470.0);
    c.draw_ttf(lx, 120.0, &title_txt, title_px, [252, 254, 255, 255], true, true);

    // Platform subtitle
    let plays_txt = c.fit_ttf(emu.plays, 20.0, 460.0);
    c.draw_ttf(lx, 186.0, &plays_txt, 20.0, [224, 232, 244, 245], true, true);

    // Wrapped description (matches stock console's crisp description block)
    let after_desc = c.draw_ttf_wrapped(
        lx,
        220.0,
        emu.description,
        17.5,
        455.0,
        3,
        23.0,
        [200, 210, 224, 240],
    );

    // Developer & License credit
    let dev_line = c.fit_ttf(&format!("Developer: {}  ·  {}", emu.authors, emu.license), 15.0, 465.0);
    c.draw_ttf(lx, after_desc + 6.0, &dev_line, 15.0, [168, 182, 204, 235], false, true);

    // Status row (matches stock console's "Single Player" status row)
    let (status_txt, status_col) = if !status.core_present {
        ("Core Not Installed  ·  Run get-cores.ps1".to_owned(), [248, 196, 86, 255])
    } else if !status.missing_bios.is_empty() {
        (format!("BIOS Needed  ·  {}", status.missing_bios.join(", ")), [248, 196, 86, 255])
    } else if status.games.is_empty() {
        (format!("No ROMs Yet  ·  Add to roms\\{}", emu.id), [138, 214, 250, 255])
    } else {
        let count = status.games.len();
        let word = if count == 1 { "Game" } else { "Games" };
        (format!("{count} {word} Ready  ·  Press Play"), [94, 232, 162, 255])
    };
    let sy = (after_desc + 36.0).min(362.0);
    c.circle(lx as i32 + 6, sy as i32 + 9, 5, status_col);
    let st_fit = c.fit_ttf(&status_txt, 16.5, 445.0);
    c.draw_ttf(lx + 20.0, sy, &st_fit, 16.5, status_col, true, true);

    // 3. Bottom 3-per-page tabletop boxart shelf
    let tile_w = TILE_W as i32;
    let tile_h = TILE_H as i32;
    let gap = 16;
    let x0 = (RENDER_W as i32 - (tile_w * 3 + gap * 2)) / 2;
    let y0 = 408;
    let page_start = page * 3;
    for slot in 0..3 {
        let emu_idx = page_start + slot;
        let emu_opt = EMULATORS.get(emu_idx);
        let selected = emu_idx == idx;
        draw_boxart_tile(&mut c, x0 + (slot as i32) * (tile_w + gap), y0, tile_w, tile_h, emu_opt, selected, art);
    }

    c.downsample_2x()
}

/// Number of visible game rows in the in-TV ROM library list.
pub const TV_ROM_LIST_ROWS: usize = 6;

/// A game's picture is fitted into this much of the TV's list.
const GAME_ART: (u32, u32) = (232, 204);
const MAX_GAME_PICTURE: u64 = 16 << 20;

pub type GamePicture = RgbaImage;

/// The player's picture for a game, made to fit beside the list.
pub fn load_game_picture(path: &Path) -> Option<GamePicture> {
    if std::fs::metadata(path).ok()?.len() > MAX_GAME_PICTURE {
        return None;
    }
    let picture = image::open(path).ok()?;
    Some(picture.resize(GAME_ART.0, GAME_ART.1, image::imageops::FilterType::Triangle).to_rgba8())
}

/// Renders the sleek glassmorphic ROM / game selection list directly inside the
/// 512x288 living-room TV texture (2x2 supersampled from 1024x576), over a
/// dimmed backdrop of the emulator's tabletop console art.
pub fn render_rom_list(
    emu_index: usize,
    titles: &[vs5_catalog::Game],
    selected: usize,
    scroll: usize,
    picture: Option<&GamePicture>,
    art: &ArtBank,
) -> Vec<u8> {
    let n = EMULATORS.len();
    let idx = emu_index % n;
    let emu = &EMULATORS[idx];
    let theme = theme_for(emu.id);
    let acc = [theme.accent[0], theme.accent[1], theme.accent[2], 255];
    let mut c = Canvas::new(RENDER_W, RENDER_H);

    // Dimmed tabletop art backdrop so the TV feels cohesive with the dashboard
    if let Some(hero) = art.heroes.get(emu.id) {
        c.blit_rgba(0, 0, hero, 42);
    } else {
        c.fill_fallback_bg(theme.bg_left, theme.bg_right);
    }
    c.rect(0, 0, RENDER_W as i32, RENDER_H as i32, [6, 8, 14, 150]);

    // Centered glassmorphic library panel inside the TV frame
    let pw = 924;
    let ph = 516;
    let px = (RENDER_W as i32 - pw) / 2;
    let py = (RENDER_H as i32 - ph) / 2;

    c.rounded_rect(px - 1, py - 1, pw + 2, ph + 2, 16, [255, 255, 255, 38]);
    c.rounded_rect(px, py, pw, ph, 15, [15, 19, 30, 244]);
    c.rect(px + 18, py, pw - 36, 4, acc);

    // Header: system badge, emulator title, subtitle/developer, count pill
    let hx = px + 28;
    let hy = py + 22;
    let tag_w = c.measure_ttf(theme.short_tag, 13.5) as i32 + 20;
    c.rounded_rect(hx, hy, tag_w, 24, 6, [theme.accent[0], theme.accent[1], theme.accent[2], 48]);
    c.rect(hx, hy, 4, 24, acc);
    c.draw_ttf((hx + 11) as f32, (hy + 4) as f32, theme.short_tag, 13.5, [246, 250, 255, 255], true, false);

    let title_fit = c.fit_ttf(emu.title, 32.0, (pw - 240) as f32);
    c.draw_ttf(hx as f32, (hy + 28) as f32, &title_fit, 32.0, [250, 252, 255, 255], true, true);
    let sub_line = c.fit_ttf(
        &format!("{}  ·  Developer: {}", emu.plays, short_developer(emu.authors)),
        15.0,
        (pw - 230) as f32,
    );
    c.draw_ttf(hx as f32, (hy + 66) as f32, &sub_line, 15.0, [152, 164, 186, 240], false, false);

    let total = titles.len();
    let sel_clamped = if total == 0 { 0 } else { selected.min(total - 1) };
    let count_txt = if total == 1 { "1 Game".to_owned() } else { format!("{total} Games") };
    let pos_txt = if total == 0 { "0 / 0".to_owned() } else { format!("{} / {}", sel_clamped + 1, total) };
    let pill_w = c.measure_ttf(&count_txt, 15.0).max(c.measure_ttf(&pos_txt, 14.0)) as i32 + 32;
    let pill_x = px + pw - 28 - pill_w;
    c.rounded_rect(pill_x, hy + 14, pill_w, 50, 10, [24, 30, 44, 245]);
    let cw1 = c.measure_ttf(&count_txt, 15.0);
    let cw2 = c.measure_ttf(&pos_txt, 14.0);
    c.draw_ttf(pill_x as f32 + (pill_w as f32 - cw1) * 0.5, (hy + 21) as f32, &count_txt, 15.0, [242, 246, 252, 255], true, false);
    c.draw_ttf(pill_x as f32 + (pill_w as f32 - cw2) * 0.5, (hy + 41) as f32, &pos_txt, 14.0, acc, true, false);

    // Header divider
    let list_top = py + 118;
    c.rect(px + 26, list_top - 10, pw - 52, 1, [255, 255, 255, 26]);

    // Rows
    let row_h = 54;
    let has_scroll = total > TV_ROM_LIST_ROWS;
    // Once the player described a game or gave it a picture, the selected one
    // is shown beside the list.
    let with_about = titles.iter().any(|g| g.picture.is_some() || !g.description.is_empty());
    let about_w = if with_about { GAME_ART.0 as i32 + 24 } else { 0 };
    let row_w = pw - 56 - about_w - if has_scroll { 16 } else { 0 };
    let max_scroll = total.saturating_sub(TV_ROM_LIST_ROWS);
    let scroll = scroll.min(max_scroll);

    if total == 0 {
        let msg = format!("No games found in roms\\{}", emu.id);
        let mw = c.measure_ttf(&msg, 20.0);
        c.draw_ttf(px as f32 + (pw as f32 - mw) * 0.5, (list_top + 120) as f32, &msg, 20.0, [166, 178, 198, 240], false, false);
    } else {
        for slot in 0..TV_ROM_LIST_ROWS {
            let i = scroll + slot;
            if i >= total {
                break;
            }
            let sel = i == sel_clamped;
            let rx = px + 28;
            let ry = list_top + (slot as i32) * row_h;
            let rh = row_h - 6;
            if sel {
                c.rounded_rect(rx - 1, ry - 1, row_w + 2, rh + 2, 10, [theme.accent[0], theme.accent[1], theme.accent[2], 150]);
                c.rounded_rect(rx, ry, row_w, rh, 9, [32, 42, 62, 250]);
                c.rounded_rect(rx, ry + 6, 4, rh - 12, 2, acc);
            } else if i % 2 == 1 {
                c.rounded_rect(rx, ry, row_w, rh, 8, [24, 30, 44, 115]);
            }

            let num = format!("{:02}", i + 1);
            let num_col = if sel { acc } else { [130, 142, 164, 190] };
            c.draw_ttf((rx + 16) as f32, (ry + 15) as f32, &num, 15.0, num_col, true, false);

            let title_max = (row_w - if sel { 140 } else { 72 }) as f32;
            let g_title = c.fit_ttf(&titles[i].title, 20.0, title_max);
            let t_col = if sel { [252, 254, 255, 255] } else { [198, 208, 224, 240] };
            c.draw_ttf((rx + 50) as f32, (ry + 13) as f32, &g_title, 20.0, t_col, sel, sel);

            if sel {
                let bw = 64;
                let bx = rx + row_w - bw - 12;
                c.rounded_rect(bx, ry + 11, bw, 26, 7, acc);
                let pw_t = c.measure_ttf("PLAY", 13.0);
                c.draw_ttf(bx as f32 + (bw as f32 - pw_t) * 0.5, (ry + 17) as f32, "PLAY", 13.0, [10, 12, 18, 255], true, false);
            }
        }
    }

    if let Some(game) = titles.get(sel_clamped).filter(|_| with_about) {
        let ax = px + pw - 28 - GAME_ART.0 as i32;
        let mut ay = list_top;
        if let Some(picture) = picture {
            let left = (GAME_ART.0 as i32 - picture.width() as i32) / 2;
            c.blit_rgba(ax + left, ay, picture, 100);
            ay += picture.height() as i32 + 14;
        }
        let lines = ((list_top + TV_ROM_LIST_ROWS as i32 * row_h - ay) / 21).max(1) as usize;
        c.draw_ttf_wrapped(ax as f32, ay as f32, &game.description, 15.5, GAME_ART.0 as f32, lines, 21.0, [206, 216, 232, 245]);
    }

    // Slim scrollbar
    if has_scroll {
        let tx = px + pw - 22 - about_w;
        let track_h = (TV_ROM_LIST_ROWS as i32) * row_h - 6;
        c.rounded_rect(tx, list_top, 5, track_h, 2, [255, 255, 255, 28]);
        let thumb_h = ((track_h as f32) * (TV_ROM_LIST_ROWS as f32 / total as f32)).max(34.0) as i32;
        let thumb_y = list_top + (((track_h - thumb_h) as f32) * (scroll as f32 / max_scroll.max(1) as f32)) as i32;
        c.rounded_rect(tx, thumb_y, 5, thumb_h, 2, [theme.accent[0], theme.accent[1], theme.accent[2], 220]);
    }

    // Footer control hints
    let fy = py + ph - 52;
    c.rect(px + 26, fy, pw - 52, 1, [255, 255, 255, 26]);
    let mut fx = (px + 28) as f32;
    for (key, desc) in [("Up/Down", "Choose"), ("A/Enter", "Play"), ("Y/Tab", "Controls"), ("B/Esc", "Back")] {
        let kw = c.measure_ttf(key, 13.0) as i32 + 16;
        c.rounded_rect(fx as i32, fy + 13, kw, 24, 6, [34, 43, 62, 240]);
        c.draw_ttf(fx + 8.0, (fy + 18) as f32, key, 13.0, [242, 246, 252, 255], true, false);
        fx += kw as f32 + 8.0;
        c.draw_ttf(fx, (fy + 18) as f32, desc, 13.5, [150, 162, 184, 240], false, false);
        fx += c.measure_ttf(desc, 13.5) + 22.0;
    }

    c.downsample_2x()
}

/// Visible rows in the in-TV Control Settings screen.
pub const TV_CONTROLS_ROWS: usize = 6;

/// Renders the per-emulator Control Settings editor directly inside the
/// `512x288` living-room TV screen (2x2 supersampled from 1024x576), showing
/// console-specific button names alongside Xbox/PlayStation gamepad bindings
/// and PC keyboard/mouse bindings, plus Save & Exit / Reset / Cancel rows.
#[allow(clippy::too_many_arguments)]
pub fn render_controls_menu(
    emu_index: usize,
    profile: &crate::controls::ControlProfile,
    selected: usize,
    scroll: usize,
    listening: bool,
    status: Option<(bool, &str)>,
    art: &ArtBank,
) -> Vec<u8> {
    let n = EMULATORS.len();
    let idx = emu_index % n;
    let emu = &EMULATORS[idx];
    let theme = theme_for(emu.id);
    let acc = [theme.accent[0], theme.accent[1], theme.accent[2], 255];
    let buttons = crate::controls::console_buttons(emu.id);
    let total_rows = 2 + buttons.len() + 3; // 2 settings + N buttons + Save / Reset / Cancel
    let sel = selected.min(total_rows.saturating_sub(1));

    let mut c = Canvas::new(RENDER_W, RENDER_H);
    if let Some(hero) = art.heroes.get(emu.id) {
        c.blit_rgba(0, 0, hero, 38);
    } else {
        c.fill_fallback_bg(theme.bg_left, theme.bg_right);
    }
    c.rect(0, 0, RENDER_W as i32, RENDER_H as i32, [6, 8, 14, 160]);

    let pw = 924;
    let ph = 516;
    let px = (RENDER_W as i32 - pw) / 2;
    let py = (RENDER_H as i32 - ph) / 2;

    c.rounded_rect(px - 1, py - 1, pw + 2, ph + 2, 16, [255, 255, 255, 38]);
    c.rounded_rect(px, py, pw, ph, 15, [15, 19, 30, 246]);
    c.rect(px + 18, py, pw - 36, 4, acc);

    // Header
    let hx = px + 28;
    let hy = py + 20;
    let badge = format!("{}  ·  CONTROLS", theme.short_tag);
    let tag_w = c.measure_ttf(&badge, 13.0) as i32 + 20;
    c.rounded_rect(hx, hy, tag_w, 24, 6, [theme.accent[0], theme.accent[1], theme.accent[2], 48]);
    c.rect(hx, hy, 4, 24, acc);
    c.draw_ttf((hx + 11) as f32, (hy + 5) as f32, &badge, 13.0, [246, 250, 255, 255], true, false);

    let title_fit = c.fit_ttf(&format!("{} Control Profile", emu.title), 30.0, (pw - 280) as f32);
    c.draw_ttf(hx as f32, (hy + 28) as f32, &title_fit, 30.0, [250, 252, 255, 255], true, true);
    c.draw_ttf(
        hx as f32,
        (hy + 64) as f32,
        "Press A / Enter on any button to rebind Gamepad, Keyboard, or Mouse",
        14.5,
        [152, 164, 186, 240],
        false,
        false,
    );

    if let Some((ok, msg)) = status {
        let fg = if ok { [94, 232, 162, 255] } else { [248, 182, 76, 255] };
        let bg = if ok { [22, 62, 44, 245] } else { [66, 46, 20, 245] };
        let m = c.fit_ttf(msg, 13.5, 220.0);
        let sw = c.measure_ttf(&m, 13.5) as i32 + 22;
        c.rounded_rect(px + pw - 28 - sw, hy + 20, sw, 28, 8, bg);
        c.draw_ttf((px + pw - 28 - sw + 11) as f32, (hy + 27) as f32, &m, 13.5, fg, true, false);
    }

    let list_top = py + 116;
    c.rect(px + 26, list_top - 10, pw - 52, 1, [255, 255, 255, 26]);

    // Scrollable rows
    let row_h = 54;
    let has_scroll = total_rows > TV_CONTROLS_ROWS;
    let row_w = pw - 56 - if has_scroll { 16 } else { 0 };
    let max_scroll = total_rows.saturating_sub(TV_CONTROLS_ROWS);
    let scroll = scroll.min(max_scroll);

    let save_row = 2 + buttons.len();
    let reset_row = save_row + 1;
    let cancel_row = save_row + 2;

    for slot in 0..TV_CONTROLS_ROWS {
        let r = scroll + slot;
        if r >= total_rows {
            break;
        }
        let is_sel = r == sel;
        let rx = px + 28;
        let ry = list_top + (slot as i32) * row_h;
        let rh = row_h - 6;

        let is_save = r == save_row;
        let hi_col = if is_save { [62, 212, 128, 255] } else { acc };
        if is_sel {
            c.rounded_rect(rx - 1, ry - 1, row_w + 2, rh + 2, 10, [hi_col[0], hi_col[1], hi_col[2], 165]);
            c.rounded_rect(rx, ry, row_w, rh, 9, [32, 42, 62, 250]);
            c.rounded_rect(rx, ry + 6, 4, rh - 12, 2, hi_col);
        } else if r % 2 == 1 {
            c.rounded_rect(rx, ry, row_w, rh, 8, [24, 30, 44, 115]);
        }

        let fg = if is_sel { [252, 254, 255, 255] } else { [198, 208, 224, 240] };
        if r == 0 {
            c.draw_ttf((rx + 18) as f32, (ry + 13) as f32, "Button Labels", 19.5, fg, is_sel, is_sel);
            let val = format!("< {} >", profile.glyph_style.label());
            let vw = c.measure_ttf(&val, 15.5) as i32 + 24;
            c.rounded_rect(rx + row_w - vw - 12, ry + 10, vw, 28, 7, [theme.accent[0], theme.accent[1], theme.accent[2], if is_sel { 64 } else { 30 }]);
            c.draw_ttf((rx + row_w - vw) as f32, (ry + 16) as f32, &val, 15.5, [246, 250, 255, 255], true, false);
        } else if r == 1 {
            c.draw_ttf((rx + 18) as f32, (ry + 13) as f32, "Left Stick -> D-Pad", 19.5, fg, is_sel, is_sel);
            let val = if profile.mirror_stick_to_dpad { "< On >" } else { "< Off >" };
            let vw = c.measure_ttf(val, 15.5) as i32 + 24;
            c.rounded_rect(rx + row_w - vw - 12, ry + 10, vw, 28, 7, [34, 44, 64, 235]);
            c.draw_ttf((rx + row_w - vw) as f32, (ry + 16) as f32, val, 15.5, fg, true, false);
        } else if r < save_row {
            let b = &buttons[r - 2];
            c.draw_ttf((rx + 18) as f32, (ry + 13) as f32, b.label, 19.5, fg, is_sel, is_sel);

            if is_sel && listening {
                let prompt = "Press Gamepad / Key / Mouse... (Esc cancels)";
                let pw_t = c.measure_ttf(prompt, 14.5) as i32 + 24;
                c.rounded_rect(rx + row_w - pw_t - 12, ry + 10, pw_t, 28, 7, [theme.accent[0], theme.accent[1], theme.accent[2], 235]);
                c.draw_ttf((rx + row_w - pw_t) as f32, (ry + 16) as f32, prompt, 14.5, [10, 12, 18, 255], true, false);
            } else {
                let pad_txt = profile.pad[b.retro_bit]
                    .map(|p| p.label(profile.glyph_style))
                    .unwrap_or("Unbound");
                let key_txt = profile.keys[b.retro_bit]
                    .map(crate::controls::vk_name)
                    .unwrap_or_else(|| "Unbound".into());

                let pc_badge = format!("PC: {key_txt}");
                let pad_prefix = match profile.glyph_style {
                    crate::controls::GlyphStyle::PlayStation => "PS",
                    _ => "Pad",
                };
                let pad_badge = format!("{pad_prefix}: {pad_txt}");

                let w_pc = c.measure_ttf(&pc_badge, 14.0) as i32 + 20;
                let w_pad = c.measure_ttf(&pad_badge, 14.0) as i32 + 20;
                let x_pc = rx + row_w - w_pc - 12;
                let x_pad = x_pc - w_pad - 10;

                c.rounded_rect(x_pad, ry + 10, w_pad, 28, 7, [28, 38, 56, 240]);
                c.draw_ttf((x_pad + 10) as f32, (ry + 16) as f32, &pad_badge, 14.0, [218, 232, 252, 255], is_sel, false);

                c.rounded_rect(x_pc, ry + 10, w_pc, 28, 7, [24, 30, 44, 240]);
                c.draw_ttf((x_pc + 10) as f32, (ry + 16) as f32, &pc_badge, 14.0, [186, 198, 220, 245], false, false);
            }
        } else if r == save_row {
            let save_fg = if is_sel { [96, 236, 162, 255] } else { [82, 206, 142, 235] };
            c.draw_ttf((rx + 18) as f32, (ry + 13) as f32, "Save & Exit", 20.0, save_fg, true, is_sel);
            let hint = "Write profile for this emulator";
            let hw = c.measure_ttf(hint, 13.5) as i32;
            c.draw_ttf((rx + row_w - hw - 16) as f32, (ry + 17) as f32, hint, 13.5, [142, 164, 156, 220], false, false);
        } else if r == reset_row {
            c.draw_ttf((rx + 18) as f32, (ry + 13) as f32, "Reset to Defaults", 19.5, fg, is_sel, is_sel);
        } else if r == cancel_row {
            c.draw_ttf((rx + 18) as f32, (ry + 13) as f32, "Cancel (Discard Changes)", 19.5, [184, 194, 212, 230], is_sel, is_sel);
        }
    }

    if has_scroll {
        let tx = px + pw - 22;
        let track_h = (TV_CONTROLS_ROWS as i32) * row_h - 6;
        c.rounded_rect(tx, list_top, 5, track_h, 2, [255, 255, 255, 28]);
        let thumb_h = ((track_h as f32) * (TV_CONTROLS_ROWS as f32 / total_rows as f32)).max(34.0) as i32;
        let thumb_y = list_top + (((track_h - thumb_h) as f32) * (scroll as f32 / max_scroll.max(1) as f32)) as i32;
        c.rounded_rect(tx, thumb_y, 5, thumb_h, 2, [theme.accent[0], theme.accent[1], theme.accent[2], 220]);
    }

    let fy = py + ph - 52;
    c.rect(px + 26, fy, pw - 52, 1, [255, 255, 255, 26]);
    let mut fx = (px + 28) as f32;
    for (key, desc) in [("Up/Down", "Navigate"), ("Left/Right", "Option"), ("A/Enter", "Rebind / Confirm"), ("B/Esc", "Back")] {
        let kw = c.measure_ttf(key, 13.0) as i32 + 16;
        c.rounded_rect(fx as i32, fy + 13, kw, 24, 6, [34, 43, 62, 240]);
        c.draw_ttf(fx + 8.0, (fy + 18) as f32, key, 13.0, [242, 246, 252, 255], true, false);
        fx += kw as f32 + 8.0;
        c.draw_ttf(fx, (fy + 18) as f32, desc, 13.5, [150, 162, 184, 240], false, false);
        fx += c.measure_ttf(desc, 13.5) + 22.0;
    }

    c.downsample_2x()
}

/// Scales and letterboxes/pillarboxes a libretro core's RGBA8 frame into a
/// `512x288` TV frame buffer with exact aspect-ratio preservation (or full-TV
/// stretch when `fill_screen` is true) using fast fixed-point bilinear filtering.
pub fn blit_emu_frame_to_tv(src_rgba: &[u8], src_w: u32, src_h: u32, aspect: f32, fill_screen: bool, out_rgba: &mut [u8]) {
    let dst_w = CARD_WIDTH as usize;
    let dst_h = CARD_HEIGHT as usize;
    let need = dst_w * dst_h * 4;
    if out_rgba.len() != need {
        return;
    }
    if src_w == 0 || src_h == 0 || src_rgba.len() < (src_w as usize * src_h as usize * 4) {
        if !fill_screen {
            for px in out_rgba.as_chunks_mut::<4>().0 {
                *px = [6, 7, 10, 255];
            }
        }
        return;
    }

    let (draw_w, draw_h) = if fill_screen {
        (dst_w, dst_h)
    } else {
        let eff_aspect = if aspect.is_finite() && aspect > 0.1 {
            aspect
        } else {
            src_w as f32 / src_h as f32
        };
        let tv_aspect = dst_w as f32 / dst_h as f32;
        if eff_aspect >= tv_aspect {
            let dh = ((dst_w as f32 / eff_aspect).round() as usize).clamp(1, dst_h);
            (dst_w, dh)
        } else {
            let dw = ((dst_h as f32 * eff_aspect).round() as usize).clamp(1, dst_w);
            (dw, dst_h)
        }
    };
    let ox = (dst_w - draw_w) / 2;
    let oy = (dst_h - draw_h) / 2;

    // Only fill the letterbox / pillarbox margins (instead of clearing all 589 KB).
    if oy > 0 {
        let top_end = oy * dst_w * 4;
        for px in out_rgba[..top_end].as_chunks_mut::<4>().0 {
            *px = [6, 7, 10, 255];
        }
        let bot_start = (oy + draw_h) * dst_w * 4;
        for px in out_rgba[bot_start..].as_chunks_mut::<4>().0 {
            *px = [6, 7, 10, 255];
        }
    }
    if ox > 0 {
        let right_start = ox + draw_w;
        for y in oy..(oy + draw_h) {
            let row = &mut out_rgba[y * dst_w * 4..(y + 1) * dst_w * 4];
            for px in row[..ox * 4].as_chunks_mut::<4>().0 {
                *px = [6, 7, 10, 255];
            }
            for px in row[right_start * 4..].as_chunks_mut::<4>().0 {
                *px = [6, 7, 10, 255];
            }
        }
    }

    let sw = src_w as usize;
    let sh = src_h as usize;
    let sw_max = sw - 1;
    let sh_max = sh - 1;

    // Precompute X bilinear tap table once per frame (instead of 288x per frame).
    let step_x = if draw_w > 1 { (((sw_max as u64) << 16) / (draw_w - 1) as u64) as u32 } else { 0 };
    let step_y = if draw_h > 1 { (((sh_max as u64) << 16) / (draw_h - 1) as u64) as u32 } else { 0 };
    let mut x_taps = [(0usize, 0usize, 0u32, 256u32); CARD_WIDTH as usize];
    let mut fx = 0u32;
    for tap in &mut x_taps[..draw_w] {
        let sx0 = (fx >> 16) as usize;
        let sx1 = (sx0 + 1).min(sw_max);
        let wx = (fx >> 8) & 0xFF;
        *tap = (sx0 * 4, sx1 * 4, wx, 256 - wx);
        fx = fx.wrapping_add(step_x);
    }

    let mut fy = 0u32;
    for y in 0..draw_h {
        let sy0 = (fy >> 16) as usize;
        let sy1 = (sy0 + 1).min(sh_max);
        let wy = (fy >> 8) & 0xFF;
        let wy_inv = 256 - wy;
        let row0 = &src_rgba[sy0 * sw * 4..(sy0 + 1) * sw * 4];
        let row1 = &src_rgba[sy1 * sw * 4..(sy1 + 1) * sw * 4];
        let dst_off = ((oy + y) * dst_w + ox) * 4;
        let dst_row = &mut out_rgba[dst_off..dst_off + draw_w * 4];

        for (x, &(i0, i1, wx, wx_inv)) in x_taps[..draw_w].iter().enumerate() {
            let w00 = wx_inv * wy_inv;
            let w10 = wx * wy_inv;
            let w01 = wx_inv * wy;
            let w11 = wx * wy;
            let di = x * 4;
            dst_row[di] = ((row0[i0] as u32 * w00 + row0[i1] as u32 * w10 + row1[i0] as u32 * w01 + row1[i1] as u32 * w11 + 32768) >> 16) as u8;
            dst_row[di + 1] = ((row0[i0 + 1] as u32 * w00 + row0[i1 + 1] as u32 * w10 + row1[i0 + 1] as u32 * w01 + row1[i1 + 1] as u32 * w11 + 32768) >> 16) as u8;
            dst_row[di + 2] = ((row0[i0 + 2] as u32 * w00 + row0[i1 + 2] as u32 * w10 + row1[i0 + 2] as u32 * w01 + row1[i1 + 2] as u32 * w11 + 32768) >> 16) as u8;
            dst_row[di + 3] = 255;
        }
        fy = fy.wrapping_add(step_y);
    }
}

/// State rendered inside the in-TV Emulator Pause Menu.
pub struct TvPauseMenu<'a> {
    pub emu_id: &'a str,
    pub game_title: &'a str,
    pub selected_opt: usize,
    pub slot: u8,
    pub slot_has_save: bool,
    pub display_label: &'a str,
    pub fill_screen: bool,
    pub status: Option<(bool, &'a str)>,
}

/// Composites the modern glassmorphic Emulator Pause Menu directly on top of
/// the frozen `512x288` emulator frame inside the TV screen (2x2 supersampled
/// from 1024x576).
pub fn render_tv_pause_menu(frozen_tv_512x288: &[u8], menu: &TvPauseMenu<'_>) -> Vec<u8> {
    let theme = theme_for(menu.emu_id);
    let acc = [theme.accent[0], theme.accent[1], theme.accent[2], 255];
    let mut c = Canvas::new(RENDER_W, RENDER_H);

    // 2x upscale the frozen 512x288 TV game frame as the background
    if frozen_tv_512x288.len() == (CARD_WIDTH * CARD_HEIGHT * 4) as usize {
        for y in 0..CARD_HEIGHT as usize {
            for x in 0..CARD_WIDTH as usize {
                let si = (y * CARD_WIDTH as usize + x) * 4;
                let r = frozen_tv_512x288[si];
                let g = frozen_tv_512x288[si + 1];
                let b = frozen_tv_512x288[si + 2];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let di = ((y * 2 + dy) * RENDER_W + (x * 2 + dx)) * 4;
                        c.px[di] = r;
                        c.px[di + 1] = g;
                        c.px[di + 2] = b;
                        c.px[di + 3] = 255;
                    }
                }
            }
        }
    } else {
        c.fill_fallback_bg(theme.bg_left, theme.bg_right);
    }

    // Smooth dark glass scrim over the frozen game
    c.rect(0, 0, RENDER_W as i32, RENDER_H as i32, [6, 9, 15, 182]);

    // Centered Pause Menu card inside the TV (sized cleanly for 6 options)
    let mw = 608;
    let mh = 492;
    let mx = (RENDER_W as i32 - mw) / 2;
    let my = (RENDER_H as i32 - mh) / 2;

    c.rounded_rect(mx - 2, my - 2, mw + 4, mh + 4, 18, [255, 255, 255, 48]);
    c.rounded_rect(mx, my, mw, mh, 16, [15, 20, 32, 248]);
    c.rect(mx + 22, my, mw - 44, 4, acc);

    // Header
    c.draw_ttf((mx + 30) as f32, (my + 22) as f32, "VIbeStation5", 28.0, [250, 252, 255, 255], true, true);
    let sub = c.fit_ttf(menu.game_title, 16.5, (mw - 210) as f32);
    c.draw_ttf((mx + 30) as f32, (my + 56) as f32, &sub, 16.5, [154, 166, 188, 240], false, false);

    // Optional live status pill on top-right (e.g. "Saved Slot 1" / "Loaded Slot 1")
    if let Some((ok, msg)) = menu.status {
        let pill_col = if ok { [62, 212, 128, 255] } else { [248, 178, 72, 255] };
        let bg_col = if ok { [22, 62, 44, 245] } else { [66, 46, 20, 245] };
        let msg_fit = c.fit_ttf(msg, 13.5, 190.0);
        let pw = c.measure_ttf(&msg_fit, 13.5) as i32 + 22;
        let px = mx + mw - 28 - pw;
        c.rounded_rect(px, my + 26, pw, 28, 8, bg_col);
        c.draw_ttf((px + 11) as f32, (my + 33) as f32, &msg_fit, 13.5, pill_col, true, false);
    }

    c.rect(mx + 28, my + 86, mw - 56, 1, [255, 255, 255, 28]);

    let slot_badge = format!("< Slot {} >", menu.slot);
    let slot_state = if menu.slot_has_save { "Saved" } else { "Empty" };
    let display_badge = menu.display_label;
    let aspect_badge = if menu.fill_screen { "Fill (No Bars)" } else { "Original" };

    // 6 Menu options:
    // Resume -> Save State -> Load State -> Display -> Aspect -> Exit to Console
    let opts = [
        ("Resume Game", None, None),
        ("Save State", Some(slot_badge.as_str()), Some(slot_state)),
        ("Load State", Some(slot_badge.as_str()), Some(slot_state)),
        ("Display", Some(display_badge), None),
        ("Aspect Ratio", Some(aspect_badge), None),
        ("Exit to Console", None, None),
    ];

    for (i, (label, badge, state_tag)) in opts.iter().enumerate() {
        let sel = i == (menu.selected_opt % opts.len());
        let ry = my + 98 + (i as i32) * 56;
        let rw = mw - 56;
        let rh = 48;
        let rx = mx + 28;
        if sel {
            c.rounded_rect(rx - 1, ry - 1, rw + 2, rh + 2, 11, [theme.accent[0], theme.accent[1], theme.accent[2], 175]);
            c.rounded_rect(rx, ry, rw, rh, 10, [32, 42, 62, 252]);
            c.rounded_rect(rx, ry + 8, 5, rh - 16, 2, acc);
        } else {
            c.rounded_rect(rx, ry, rw, rh, 10, [22, 28, 42, 235]);
        }
        let col = if sel { [252, 254, 255, 255] } else { [186, 198, 218, 235] };
        c.draw_ttf((rx + 20) as f32, (ry + 14) as f32, label, 20.5, col, sel, sel);

        // Right-aligned slot / mode badge
        if let Some(btxt) = badge {
            let mut right_edge = rx + rw - 14;
            if let Some(stxt) = state_tag {
                let sw = c.measure_ttf(stxt, 13.0) as i32 + 18;
                right_edge -= sw;
                let (sbg, sfg) = if menu.slot_has_save {
                    ([24, 66, 46, 235], [96, 232, 158, 255])
                } else {
                    ([30, 36, 52, 220], [142, 154, 176, 220])
                };
                c.rounded_rect(right_edge, ry + 13, sw, 26, 7, sbg);
                c.draw_ttf((right_edge + 9) as f32, (ry + 19) as f32, stxt, 13.0, sfg, true, false);
                right_edge -= 10;
            }
            let bw = c.measure_ttf(btxt, 14.5) as i32 + 22;
            right_edge -= bw;
            let bbg = if sel { [theme.accent[0], theme.accent[1], theme.accent[2], 52] } else { [32, 40, 58, 220] };
            let bfg = if sel { [244, 248, 255, 255] } else { [176, 188, 210, 230] };
            c.rounded_rect(right_edge, ry + 12, bw, 28, 7, bbg);
            c.draw_ttf((right_edge + 11) as f32, (ry + 18) as f32, btxt, 14.5, bfg, sel, false);
        }
    }

    // Subtle footer inside card
    c.rect(mx + 28, my + mh - 46, mw - 56, 1, [255, 255, 255, 22]);
    c.draw_ttf(
        (mx + 30) as f32,
        (my + mh - 32) as f32,
        "Up/Down: Select   ·   Left/Right: Slot / Mode   ·   A: Confirm   ·   B: Resume",
        13.0,
        [142, 154, 176, 225],
        false,
        false,
    );

    c.downsample_2x()
}

/// Dimensions of the compact centered bottom shader/loading progress pill
/// (`224x24`, rendered 2x2 supersampled from `448x48` and floated centered
/// near the bottom edge of both the in-game TV and Fullscreen views).
pub const SHADER_BAR_WIDTH: u32 = 224;
pub const SHADER_BAR_HEIGHT: u32 = 24;

/// Renders a sleek, compact centered shader-compiling / loading progress pill
/// (`224x24` RGBA8 with alpha) themed to `emu_id`.
///
/// - `fraction` in `0.0..=1.0` draws a determinate fill bar + percentage.
/// - `fraction < 0.0` draws a smooth animated indeterminate shimmer sweep driven
///   by `anim_phase` (wrapping in `0.0..1.0`).
pub fn render_shader_progress_bar(emu_id: &str, label: &str, fraction: f32, anim_phase: f32) -> Vec<u8> {
    let theme = theme_for(emu_id);
    let acc = [theme.accent[0], theme.accent[1], theme.accent[2], 255];
    let hi_w = (SHADER_BAR_WIDTH * 2) as usize;
    let hi_h = (SHADER_BAR_HEIGHT * 2) as usize;
    let mut c = Canvas::new(hi_w, hi_h);

    // Compact rounded dark glass pill with subtle accent border
    c.rounded_rect(0, 0, hi_w as i32, hi_h as i32, 12, [theme.accent[0], theme.accent[1], theme.accent[2], 140]);
    c.rounded_rect(2, 2, hi_w as i32 - 4, hi_h as i32 - 4, 10, [10, 14, 22, 222]);

    let pad_x = 18;
    let bar_w = hi_w as i32 - pad_x * 2;

    // Left: compact status label
    let shown = c.fit_ttf(label, 15.5, (bar_w - 68) as f32);
    c.draw_ttf(pad_x as f32, 7.0, &shown, 15.5, [242, 247, 255, 255], true, true);

    // Right: percentage or subtle dot indicator
    let right_txt = if fraction >= 0.0 {
        format!("{}%", (fraction.clamp(0.0, 1.0) * 100.0).round() as u32)
    } else {
        "...".to_owned()
    };
    let rw = c.measure_ttf(&right_txt, 14.5);
    c.draw_ttf(
        (hi_w as f32) - (pad_x as f32) - rw,
        8.0,
        &right_txt,
        14.5,
        [theme.accent[0], theme.accent[1], theme.accent[2], 255],
        true,
        false,
    );

    // Thin bottom progress track + glowing fill
    let track_y = 32;
    let track_h = 8;
    c.rounded_rect(pad_x, track_y, bar_w, track_h, 4, [255, 255, 255, 34]);
    if fraction >= 0.0 {
        let fill_w = ((bar_w as f32) * fraction.clamp(0.04, 1.0)).round() as i32;
        c.rounded_rect(pad_x, track_y, fill_w.max(8), track_h, 4, acc);
        c.rounded_rect(pad_x + 2, track_y + 1, (fill_w - 4).max(4), 3, 1, [255, 255, 255, 85]);
    } else {
        let phase = anim_phase.rem_euclid(1.0);
        let seg_w = (bar_w as f32 * 0.30).round() as i32;
        let travel = bar_w + seg_w;
        let seg_x = pad_x - seg_w + ((travel as f32) * phase).round() as i32;
        let x0 = seg_x.max(pad_x);
        let x1 = (seg_x + seg_w).min(pad_x + bar_w);
        if x1 > x0 {
            c.rounded_rect(x0, track_y, x1 - x0, track_h, 4, acc);
            if x1 - x0 > 6 {
                c.rounded_rect(x0 + 2, track_y + 1, x1 - x0 - 4, 3, 1, [255, 255, 255, 85]);
            }
        }
    }

    c.downsample_2x()
}

/// Alpha-blends the compact `224x24` shader progress pill centered near the
/// bottom of a `512x288` TV frame buffer.
pub fn composite_shader_bar_on_tv(tv_512x288: &mut [u8], bar_rgba: &[u8]) {
    let tv_len = (CARD_WIDTH * CARD_HEIGHT * 4) as usize;
    let bar_len = (SHADER_BAR_WIDTH * SHADER_BAR_HEIGHT * 4) as usize;
    if tv_512x288.len() != tv_len || bar_rgba.len() != bar_len {
        return;
    }
    let x_start = ((CARD_WIDTH - SHADER_BAR_WIDTH) / 2) as usize;
    let y_start = (CARD_HEIGHT - SHADER_BAR_HEIGHT - 8) as usize;
    let tv_stride = (CARD_WIDTH * 4) as usize;
    let bar_stride = (SHADER_BAR_WIDTH * 4) as usize;
    for y in 0..SHADER_BAR_HEIGHT as usize {
        let src_row = &bar_rgba[y * bar_stride..(y + 1) * bar_stride];
        let dst_off = (y_start + y) * tv_stride + x_start * 4;
        let dst_row = &mut tv_512x288[dst_off..dst_off + bar_stride];
        for (s, d) in src_row.as_chunks::<4>().0.iter().zip(dst_row.as_chunks_mut::<4>().0.iter_mut()) {
            let a = s[3] as u32;
            if a == 0 {
                continue;
            }
            if a == 255 {
                d[0] = s[0];
                d[1] = s[1];
                d[2] = s[2];
                d[3] = 255;
            } else {
                let inv = 255 - a;
                d[0] = ((s[0] as u32 * a + d[0] as u32 * inv + 127) / 255) as u8;
                d[1] = ((s[1] as u32 * a + d[1] as u32 * inv + 127) / 255) as u8;
                d[2] = ((s[2] as u32 * a + d[2] as u32 * inv + 127) / 255) as u8;
                d[3] = 255;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_exact_512x288_rgba() {
        let st = CatalogStatus {
            id: "nes",
            core_present: true,
            missing_bios: Vec::new(),
            games: Vec::new(),
        };
        let bank = ArtBank::default();
        let buf = render_emulator_card(0, &st, &bank);
        assert_eq!(buf.len(), (CARD_WIDTH * CARD_HEIGHT * 4) as usize);
        assert!(buf.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

        let games = ["A test title", "Another test title"].map(|t| vs5_catalog::Game { title: t.into(), path: t.into(), description: String::new(), picture: None });
        let rom_buf = render_rom_list(2, &games, 0, 0, None, &bank);
        let picture = RgbaImage::from_pixel(120, 160, image::Rgba([250, 10, 10, 255]));
        let mut told = games.clone();
        told[0].description = "What the player wrote about it, in more words than one line has room for.".into();
        let with_about = render_rom_list(2, &told, 0, 0, Some(&picture), &bank);
        let red = |b: &[u8]| b.as_chunks::<4>().0.iter().filter(|p| p[0] > 200 && p[1] < 40).count();
        assert!(with_about.len() == rom_buf.len() && red(&rom_buf) == 0 && red(&with_about) > 3000);
        if let Some(dir) = std::env::var_os("VS5_SHOW") {
            image::save_buffer(Path::new(&dir).join("list.png"), &with_about, CARD_WIDTH, CARD_HEIGHT, image::ColorType::Rgba8).unwrap();
        }
        assert_eq!(rom_buf.len(), (CARD_WIDTH * CARD_HEIGHT * 4) as usize);

        let mut tv_buf = vec![0u8; (CARD_WIDTH * CARD_HEIGHT * 4) as usize];
        let src = vec![0x80u8; 256 * 240 * 4];
        blit_emu_frame_to_tv(&src, 256, 240, 4.0 / 3.0, false, &mut tv_buf);
        assert!(tv_buf.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        blit_emu_frame_to_tv(&src, 256, 240, 4.0 / 3.0, true, &mut tv_buf);
        assert!(tv_buf.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

        let pause_menu = TvPauseMenu {
            emu_id: "n64",
            game_title: "A test title",
            selected_opt: 1,
            slot: 1,
            slot_has_save: true,
            display_label: "TV (Crisp)",
            fill_screen: true,
            status: Some((true, "Saved Slot 1")),
        };
        let pause_buf = render_tv_pause_menu(&tv_buf, &pause_menu);
        assert_eq!(pause_buf.len(), (CARD_WIDTH * CARD_HEIGHT * 4) as usize);

        let bar = render_shader_progress_bar("switch", "Loading Shader Cache...", 0.68, 0.25);
        assert_eq!(bar.len(), (SHADER_BAR_WIDTH * SHADER_BAR_HEIGHT * 4) as usize);
        composite_shader_bar_on_tv(&mut tv_buf, &bar);
        assert!(tv_buf.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

        if let Ok(out_dir) = std::env::var("VS5_PREVIEW_DIR") {
            let art_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/vibestation5/art");
            let real_bank = ArtBank::load(&[art_dir.as_path()]);
            let _ = std::fs::create_dir_all(&out_dir);
            let gc_idx = EMULATORS.iter().position(|e| e.id == "gc").unwrap_or(0);
            let prof = crate::controls::ControlProfile::default_for("gc");
            let ctrl_rgba = render_controls_menu(gc_idx, &prof, 2, 0, false, Some((true, "A (Green) -> B")), &real_bank);
            RgbaImage::from_raw(CARD_WIDTH, CARD_HEIGHT, ctrl_rgba)
                .unwrap()
                .save(Path::new(&out_dir).join("preview_tv_controls.png"))
                .unwrap();
        }
    }
}
