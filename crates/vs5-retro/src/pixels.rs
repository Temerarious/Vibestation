//! The core's pixels as RGBA8 (opaque), for the overlay's canvas.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// `RETRO_PIXEL_FORMAT_0RGB1555`: libretro's default.
    Rgb1555,
    /// `RETRO_PIXEL_FORMAT_XRGB8888`: 0xXXRRGGBB in native (little) order.
    Xrgb8888,
    /// `RETRO_PIXEL_FORMAT_RGB565`.
    Rgb565,
}

impl PixelFormat {
    pub fn from_raw(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Rgb1555),
            1 => Some(Self::Xrgb8888),
            2 => Some(Self::Rgb565),
            _ => None,
        }
    }

    pub fn bytes(self) -> usize {
        match self {
            Self::Xrgb8888 => 4,
            _ => 2,
        }
    }
}

/// 5- and 6-bit channels widened to 8 bits with their top bits repeated, so
/// full white stays 255.
fn widen5(v: u16) -> u8 {
    let v = (v & 0x1F) as u8;
    (v << 3) | (v >> 2)
}

fn widen6(v: u16) -> u8 {
    let v = (v & 0x3F) as u8;
    (v << 2) | (v >> 4)
}

/// `src` holds `height` rows `pitch` bytes apart; `out` becomes
/// `width * height * 4` bytes.
pub fn to_rgba(format: PixelFormat, src: &[u8], width: u32, height: u32, pitch: usize, out: &mut Vec<u8>) {
    let (w, h) = (width as usize, height as usize);
    out.resize(w * h * 4, 0);
    for y in 0..h {
        let row = &src[y * pitch..];
        let dst = &mut out[y * w * 4..(y + 1) * w * 4];
        match format {
            PixelFormat::Xrgb8888 => {
                for x in 0..w {
                    let p = &row[x * 4..x * 4 + 4];
                    dst[x * 4..x * 4 + 4].copy_from_slice(&[p[2], p[1], p[0], 255]);
                }
            }
            PixelFormat::Rgb565 => {
                for x in 0..w {
                    let v = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]);
                    dst[x * 4..x * 4 + 4].copy_from_slice(&[widen5(v >> 11), widen6(v >> 5), widen5(v), 255]);
                }
            }
            PixelFormat::Rgb1555 => {
                for x in 0..w {
                    let v = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]);
                    dst[x * 4..x * 4 + 4].copy_from_slice(&[widen5(v >> 10), widen5(v >> 5), widen5(v), 255]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_format_and_the_pitch() {
        let mut out = Vec::new();
        // 2x2 XRGB8888 with 4 bytes of padding a row.
        let src = [0x30, 0x20, 0x10, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 9, 9, 9, 9, 0x00, 0x00, 0xFF, 0x00, 0, 0, 0, 0, 9, 9, 9, 9];
        to_rgba(PixelFormat::Xrgb8888, &src, 2, 2, 12, &mut out);
        assert_eq!(out, [0x10, 0x20, 0x30, 255, 255, 255, 255, 255, 255, 0, 0, 255, 0, 0, 0, 255]);
        // RGB565: pure red, white.
        let src = [0x00, 0xF8, 0xFF, 0xFF];
        to_rgba(PixelFormat::Rgb565, &src, 2, 1, 4, &mut out);
        assert_eq!(out, [255, 0, 0, 255, 255, 255, 255, 255]);
        // 0RGB1555: pure green, black.
        let src = [0xE0, 0x03, 0x00, 0x00];
        to_rgba(PixelFormat::Rgb1555, &src, 2, 1, 4, &mut out);
        assert_eq!(out, [0, 255, 0, 255, 0, 0, 0, 255]);
    }
}
