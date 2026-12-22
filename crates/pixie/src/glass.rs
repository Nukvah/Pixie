//! "Liquid glass" behind the search bar. The styles other than the thin rim
//! are in `glass/legible.rs`; this file has the thin rim, the screen copy
//! and what they share.
//!
//! The thin rim:
//! When the search bar opens, the part of the screen it will cover is copied
//! once, while the window is still hidden (the window does not move while it
//! is open, so the copy stays lined up). The glass is computed from that copy
//! on the CPU and drawn as the panel's background: a light frost and the
//! theme's tint inside, and near the edge the view is pulled inwards by
//! strength x ratio^8 (ratio is 1 at the edge, 0 in the middle), so the middle
//! stays flat and a thin rim bends hard, with coloured fringes and a bright
//! rim that mirrors what lies just outside.
//!
//! Only the copy is kept while the window is open; every height change draws
//! the glass again from it. Both are dropped when the window hides.

use std::sync::Arc;

use crate::config::GlassStyle;

mod legible;

/// What lies behind the window: a copy of the screen, in physical pixels,
/// as tall as the search bar can grow.
#[derive(Clone)]
pub struct Backdrop {
    pub pixels: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    /// Physical pixels per logical pixel.
    pub scale: f32,
}

impl std::fmt::Debug for Backdrop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Backdrop({}x{} at {})",
            self.width, self.height, self.scale
        )
    }
}

/// The glass for one window height, ready to draw.
pub struct Rendered {
    /// Physical height it was drawn for.
    pub height: u32,
    /// The same in logical pixels, the size it is drawn at.
    pub logical_height: f32,
    pub image: iced::widget::image::Handle,
}

/// Logical height of the screen copy: the tallest the search bar gets
/// (eight rows, footer and a status line), with room to spare.
#[cfg_attr(not(windows), allow(dead_code))]
pub const CAPTURE_HEIGHT: f32 = 640.0;
/// Win11 rounds the window's corners by this much (logical px).
const CORNER: f32 = 8.0;
/// How far the rim pulls the view inwards at the very edge (logical px).
const STRENGTH: f32 = 26.0;
/// Frost: blur radius inside the glass (logical px).
const FROST: f32 = 1.5;
/// Extra bend per colour, for the fringes (red, green, blue).
const DISPERSION: [f32; 3] = [0.90, 1.0, 1.10];

/// The theme's colour mixed into the glass, so text stays readable.
fn tint(light: bool) -> ([f32; 3], f32) {
    if light {
        ([249.0, 249.0, 252.0], 0.62)
    } else {
        ([17.0, 17.0, 23.0], 0.55)
    }
}

/// Draws the glass for a window `height` physical pixels tall from the top
/// of `backdrop`, in the given style. Returns RGBA rows, `backdrop.width`
/// wide.
pub fn render(backdrop: &Backdrop, height: u32, light: bool, style: GlassStyle) -> Vec<u8> {
    let w = backdrop.width;
    let h = height.clamp(1, backdrop.height);
    let src = &backdrop.pixels[..(w * h * 4) as usize];
    let s = backdrop.scale;
    if let Some(design) = legible::design(style) {
        let theme = if light {
            legible::Theme::Light
        } else {
            legible::Theme::Dark
        };
        let mut out = legible::render(design, theme, src, w, h, s);
        let row_bytes = w as usize * 4;
        if height > h {
            let last = out[out.len() - row_bytes..].to_vec();
            for _ in h..height {
                out.extend_from_slice(&last);
            }
        }
        return out;
    }
    let shape = Shape {
        width: w as f32,
        height: h as f32,
        radius: (CORNER * s).min(w.min(h) as f32 / 2.0),
        scale: s,
    };
    let frosted = blur(src, w, h, (FROST * s).round().max(1.0) as usize);
    let bend = bend_lookup(&shape);
    let tint = tint(light);
    let mut out = vec![0u8; src.len()];
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let rows_per = (h as usize).div_ceil(threads).max(1);
    let row_bytes = w as usize * 4;
    std::thread::scope(|scope| {
        for (k, chunk) in out.chunks_mut(rows_per * row_bytes).enumerate() {
            let (frosted, bend, shape) = (&frosted, &bend, &shape);
            scope.spawn(move || {
                rows(
                    shape,
                    src,
                    frosted,
                    bend,
                    tint,
                    chunk,
                    (k * rows_per) as u32,
                    w,
                    h,
                );
            });
        }
    });
    if height > h {
        // Taller than the copy: repeat the last row rather than leave a gap.
        let last = out[out.len() - row_bytes..].to_vec();
        for _ in h..height {
            out.extend_from_slice(&last);
        }
    }
    out
}

/// The panel: a rounded rectangle filling the window, in physical pixels.
struct Shape {
    width: f32,
    height: f32,
    radius: f32,
    scale: f32,
}

/// Distance from the panel's edge (negative inside) and the outward
/// direction there, for a rounded rectangle with corners of `radius`.
fn sdf(shape: &Shape, radius: f32, px: f32, py: f32) -> (f32, f32, f32) {
    let (cx, cy) = (shape.width / 2.0, shape.height / 2.0);
    let (dx, dy) = (px - cx, py - cy);
    let (sx, sy) = (dx.signum(), dy.signum());
    let qx = dx.abs() - cx + radius;
    let qy = dy.abs() - cy + radius;
    if qx > 0.0 && qy > 0.0 {
        let len = (qx * qx + qy * qy).sqrt().max(1e-6);
        (len - radius, sx * qx / len, sy * qy / len)
    } else if qx > qy {
        (qx - radius, sx, 0.0)
    } else {
        (qy - radius, 0.0, sy)
    }
}

/// The direction the view is bent in: the outward direction of a much
/// rounder copy of the panel, so it turns smoothly through the corners
/// instead of folding along their diagonals.
fn bend_direction(shape: &Shape, px: f32, py: f32) -> (f32, f32) {
    let half = (shape.width.min(shape.height) / 2.0).max(1.0);
    let (_, gx, gy) = sdf(shape, half * 0.95, px, py);
    (gx, gy)
}

/// Bend for every whole-pixel distance from the edge: strength x ratio^8,
/// starting at 0 on the outline and full 2 px in.
fn bend_lookup(shape: &Shape) -> Vec<f32> {
    let half = (shape.width.min(shape.height) / 2.0).max(1.0);
    let strength = STRENGTH * shape.scale;
    let fade = 2.0 * shape.scale;
    (0..half.ceil() as usize + 2)
        .map(|d| {
            let d = d as f32;
            let ratio = 1.0 - (d / half).min(1.0);
            strength * ratio.powi(8) * (d / fade).min(1.0)
        })
        .collect()
}

fn sample(img: &[u8], w: u32, h: u32, x: f32, y: f32, channel: usize) -> f32 {
    let x = x.clamp(0.0, w as f32 - 1.001);
    let y = y.clamp(0.0, h as f32 - 1.001);
    let (x0, y0) = (x as usize, y as usize);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let x1 = (x0 + 1).min(w as usize - 1);
    let y1 = (y0 + 1).min(h as usize - 1);
    let at = |xx: usize, yy: usize| img[(yy * w as usize + xx) * 4 + channel] as f32;
    let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
    let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
    top * (1.0 - fy) + bottom * fy
}

#[allow(clippy::too_many_arguments)]
fn rows(
    shape: &Shape,
    backdrop: &[u8],
    frosted: &[u8],
    bend: &[f32],
    (tint, amount): ([f32; 3], f32),
    out: &mut [u8],
    first_row: u32,
    w: u32,
    h: u32,
) {
    // Light comes from the top left; the rim also catches it bottom right.
    let (lx, ly) = (-0.6f32, -0.8f32);
    let rim = 1.5 * shape.scale;
    let reach = 8.0 * shape.scale;
    let bezel = 20.0 * shape.scale;
    for (row, line) in out.chunks_exact_mut(w as usize * 4).enumerate() {
        let py = first_row + row as u32;
        for px in 0..w {
            let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
            let o = px as usize * 4;
            let (d, gx, gy) = sdf(shape, shape.radius, fx, fy);
            let depth = (-d).max(0.0);
            let pull = bend[(depth as usize).min(bend.len() - 1)];
            let (bx, by) = bend_direction(shape, fx, fy);
            let mut glass = [0f32; 3];
            for (c, g) in glass.iter_mut().enumerate() {
                let k = pull * DISPERSION[c];
                *g = sample(frosted, w, h, fx - 0.5 - bx * k, fy - 0.5 - by * k, c);
                *g = *g * (1.0 - amount) + tint[c] * amount;
            }
            let facing = (gx * lx + gy * ly).abs();
            if depth < rim * 2.0 {
                // The rim mirrors what lies just outside it, lifted towards
                // white where it faces the light.
                let (ox, oy) = (fx - 0.5 + gx * (reach - d), fy - 0.5 + gy * (reach - d));
                let edge = (1.0 - depth / (rim * 2.0)).clamp(0.0, 1.0).powi(2);
                let glint = edge * (0.35 + 0.65 * facing.powf(1.5));
                for (c, g) in glass.iter_mut().enumerate() {
                    let near = sample(backdrop, w, h, ox, oy, c);
                    let lit = near * 0.55 + 255.0 * 0.45 * (0.4 + 0.6 * facing);
                    *g += (lit.min(255.0) - *g) * glint;
                }
            }
            let near_edge = 1.0 - (depth / bezel).min(1.0);
            let glow = 0.18 * near_edge * near_edge * facing;
            for (c, g) in glass.iter().enumerate() {
                line[o + c] = (g + (255.0 - g) * glow).round().clamp(0.0, 255.0) as u8;
            }
            line[o + 3] = 255;
        }
    }
}

/// A light box blur (two passes), for the frost inside the glass.
fn blur(src: &[u8], w: u32, h: u32, radius: usize) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut a = src.to_vec();
    let mut b = vec![0u8; src.len()];
    for _ in 0..2 {
        box_pass(&a, &mut b, w, h, radius, true);
        box_pass(&b, &mut a, w, h, radius, false);
    }
    a
}

fn box_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let idx = |line: usize, i: usize| {
        if horizontal {
            (line * w + i) * 4
        } else {
            (i * w + line) * 4
        }
    };
    let n = (2 * r + 1) as u32;
    for line in 0..lines {
        for c in 0..3 {
            let mut sum: u32 = 0;
            for k in 0..=2 * r {
                let i = k.saturating_sub(r).min(len - 1);
                sum += src[idx(line, i) + c] as u32;
            }
            for i in 0..len {
                dst[idx(line, i) + c] = (sum / n) as u8;
                let out = i.saturating_sub(r);
                let inn = (i + r + 1).min(len - 1);
                sum = sum + src[idx(line, inn) + c] as u32 - src[idx(line, out) + c] as u32;
            }
        }
        for i in 0..len {
            dst[idx(line, i) + 3] = 255;
        }
    }
}

/// Places the hidden window on the cursor's monitor, then copies the screen
/// where it will show, as tall as the search bar can grow.
#[cfg(windows)]
pub fn place_and_capture(w: &dyn iced::window::Window) -> Option<Backdrop> {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

    crate::ui::place_on_cursor_monitor(w);
    let Ok(RawWindowHandle::Win32(handle)) = w.window_handle().map(|h| h.as_raw()) else {
        return None;
    };
    let hwnd = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    // SAFETY: plain Win32 calls on our own window with stack-allocated
    // out-parameters.
    let (origin, width) = unsafe {
        let mut client: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut client) == 0 {
            return None;
        }
        let mut origin = POINT { x: 0, y: 0 };
        ClientToScreen(hwnd, &mut origin);
        (origin, (client.right - client.left).max(1) as u32)
    };
    let scale = width as f32 / crate::ui::WIDTH;
    let height = (CAPTURE_HEIGHT * scale).round() as u32;
    let pixels = capture(origin.x, origin.y, width, height)?;
    Some(Backdrop {
        pixels: Arc::new(pixels),
        width,
        height,
        scale,
    })
}

/// Copies a rectangle of the screen as RGBA.
#[cfg(windows)]
fn capture(x: i32, y: i32, width: u32, height: u32) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
    };
    let mut out = vec![0u8; (width * height * 4) as usize];
    // SAFETY: the DIB section is `width` x `height` 32-bit pixels, exactly
    // `out.len()` bytes; every GDI object made here is released below.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        let mut ok = false;
        if !bitmap.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bitmap);
            ok = BitBlt(
                dc,
                0,
                0,
                width as i32,
                height as i32,
                screen,
                x,
                y,
                SRCCOPY | CAPTUREBLT,
            ) != 0;
            if ok {
                let src = std::slice::from_raw_parts(bits as *const u8, out.len());
                for (o, s) in out
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<4>().0)
                {
                    o.copy_from_slice(&[s[2], s[1], s[0], 255]);
                }
            }
            SelectObject(dc, old);
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        ok.then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backdrop(w: u32, h: u32) -> Backdrop {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let line = x % 20 < 2 || y % 20 < 2;
            p.copy_from_slice(&if line {
                [250, 250, 250, 255]
            } else {
                [200, 60, 120, 255]
            });
        }
        Backdrop {
            pixels: Arc::new(pixels),
            width: w,
            height: h,
            scale: 1.0,
        }
    }

    #[test]
    fn draws_the_asked_height() {
        let b = backdrop(120, 90);
        for style in GlassStyle::ALL {
            assert_eq!(render(&b, 56, false, style).len(), 120 * 56 * 4);
            // Taller than the copy: still the full height, no panic.
            assert_eq!(render(&b, 100, true, style).len(), 120 * 100 * 4);
        }
    }

    #[test]
    fn middle_is_tinted_not_bent() {
        // A flat backdrop comes out as the backdrop mixed with the tint in
        // the middle, where the rim does not reach.
        let flat = Backdrop {
            pixels: Arc::new([100u8, 100, 100, 255].repeat(200 * 200)),
            width: 200,
            height: 200,
            scale: 1.0,
        };
        let out = render(&flat, 200, false, GlassStyle::ThinRim);
        let i = (100 * 200 + 100) * 4;
        let ([t, ..], a) = tint(false);
        let want = (100.0 * (1.0 - a) + t * a).round() as u8;
        assert!(
            (out[i] as i32 - want as i32).abs() <= 1,
            "{} vs {want}",
            out[i]
        );
    }

    #[test]
    fn bend_is_strongest_near_the_edge() {
        let shape = Shape {
            width: 400.0,
            height: 200.0,
            radius: 8.0,
            scale: 1.0,
        };
        let bend = bend_lookup(&shape);
        assert_eq!(bend[0], 0.0, "nothing on the outline itself");
        assert!(bend[2] > bend[20] && bend[20] > bend[60]);
        assert!(bend[90] < 0.01);
    }
}
