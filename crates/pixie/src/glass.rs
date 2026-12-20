//! "Liquid glass" behind the search bar, drawn in software.
//!
//! Just before the search bar shows, the part of the screen it will cover is
//! copied once (it is hidden then, so it isn't in the copy). The bar never
//! moves while open, so the copy stays lined up with what is behind it. The
//! glass is drawn from the copy on the CPU and shown as the bar's background:
//! a thin rim bends the view hard (strength × ratio⁸, so the middle stays
//! flat), each colour bends a little differently (the fringes), a light frost
//! and the theme's tint keep the text readable, and the rim catches the light
//! and the colours just outside it. It is drawn again when the bar changes
//! height, and everything is let go when it hides.

use iced::widget::image;

/// How far the rim bends the view at most, in logical pixels.
const STRENGTH: f32 = 26.0;
/// How far in from the edge the bend reaches, in logical pixels.
const REACH: f32 = 190.0;
/// Frost: blur radius in logical pixels.
const FROST: f32 = 2.0;
/// Extra bend per colour, for the fringes (red, green, blue).
const DISPERSION: [f32; 3] = [0.90, 1.0, 1.10];

/// A tint: red, green, blue, alpha.
type Tint = (u8, u8, u8, u8);

/// The copy of the screen under the search bar, and the glass drawn from it.
pub struct Glass {
    /// RGBA, `width` × `height` physical pixels, from the bar's top-left.
    backdrop: Vec<u8>,
    width: u32,
    height: u32,
    scale: f32,
    /// The last glass drawn: its height in physical pixels and its tint.
    drawn: Option<(u32, Tint, image::Handle)>,
}

impl Glass {
    /// Copies the screen where the search bar is about to show, as tall as
    /// it can get. `None` where that isn't possible.
    pub fn capture(width: f32, max_height: f32) -> Option<Glass> {
        let spot = screen::launcher_spot(width)?;
        let w = (width * spot.scale).round() as u32;
        let h = (max_height * spot.scale).round() as u32;
        let backdrop = screen::copy(spot.x, spot.y, w, h)?;
        Some(Glass {
            backdrop,
            width: w,
            height: h,
            scale: spot.scale,
            drawn: None,
        })
    }

    /// The glass for a bar `height` logical pixels tall, in the tint
    /// (red, green, blue, alpha) given; drawn again only when either changed.
    pub fn image(&mut self, height: f32, tint: Tint) -> image::Handle {
        let h = ((height * self.scale).round() as u32).max(1);
        if let Some((dh, dt, handle)) = &self.drawn {
            if *dh == h && *dt == tint {
                return handle.clone();
            }
        }
        let pixels = render(&self.backdrop, self.width, self.height, h, self.scale, tint);
        let handle = image::Handle::from_rgba(self.width, h, pixels);
        self.drawn = Some((h, tint, handle.clone()));
        handle
    }
}

/// Distance from a rounded rectangle centred in `w` × `h` (negative inside)
/// and the outward direction there.
fn rounded_box(w: f32, h: f32, radius: f32, px: f32, py: f32) -> (f32, f32, f32) {
    let (dx, dy) = (px - w / 2.0, py - h / 2.0);
    let (sx, sy) = (dx.signum(), dy.signum());
    let qx = dx.abs() - w / 2.0 + radius;
    let qy = dy.abs() - h / 2.0 + radius;
    if qx > 0.0 && qy > 0.0 {
        let len = (qx * qx + qy * qy).sqrt().max(1e-6);
        (len - radius, sx * qx / len, sy * qy / len)
    } else if qx > qy {
        (qx - radius, sx, 0.0)
    } else {
        (qy - radius, 0.0, sy)
    }
}

/// Bilinear sample of one colour channel; outside the copy, its edge.
fn sample(img: &[u8], w: u32, h: u32, x: f32, y: f32, channel: usize) -> f32 {
    let x = x.clamp(0.0, w as f32 - 1.001);
    let y = y.clamp(0.0, h as f32 - 1.001);
    let (x0, y0) = (x as usize, y as usize);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |xx: usize, yy: usize| img[(yy * w as usize + xx) * 4 + channel] as f32;
    let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
    let bottom = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// A light box blur (two passes each way).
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

/// The glass for the top `bar_h` rows of the copy, on every core.
fn render(
    backdrop: &[u8],
    w: u32,
    copy_h: u32,
    bar_h: u32,
    scale: f32,
    tint: Tint,
) -> Vec<u8> {
    let frost = (FROST * scale).round().max(1.0) as usize;
    let frosted = blur(backdrop, w, copy_h, frost);
    let mut out = vec![0u8; (w * bar_h * 4) as usize];
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let rows_per = (bar_h as usize).div_ceil(threads).max(1);
    let row_bytes = w as usize * 4;
    let job = Job {
        backdrop,
        frosted: &frosted,
        w,
        copy_h,
        bar_h,
        scale,
        tint,
    };
    std::thread::scope(|scope| {
        for (k, chunk) in out.chunks_mut(rows_per * row_bytes).enumerate() {
            let job = &job;
            scope.spawn(move || job.rows(chunk, (k * rows_per) as u32));
        }
    });
    out
}

struct Job<'a> {
    backdrop: &'a [u8],
    frosted: &'a [u8],
    w: u32,
    copy_h: u32,
    bar_h: u32,
    scale: f32,
    tint: Tint,
}

impl Job<'_> {
    fn rows(&self, out: &mut [u8], first_row: u32) {
        let (w, h) = (self.w as f32, self.bar_h as f32);
        let s = self.scale;
        // Windows rounds the bar's corners by about 8 px.
        let radius = 8.0 * s;
        // The bend's reach, never past the middle of the bar.
        let reach = (REACH * s).min(w.min(h) / 2.0).max(1.0);
        // The direction of the bend: outward from a much rounder copy of the
        // bar, so it turns smoothly through the corners.
        let round = (w.min(h) / 2.0) * 0.95;
        let strength = STRENGTH * s;
        let fade = 2.0 * s;
        let rim = 1.5 * s;
        let mirror = 8.0 * s;
        let (lx, ly) = (-0.6f32, -0.8f32);
        let (tr, tg, tb, ta) = self.tint;
        let tint = [tr as f32, tg as f32, tb as f32];
        let ta = ta as f32 / 255.0;

        for (row, line) in out.chunks_exact_mut(self.w as usize * 4).enumerate() {
            let fy = (first_row + row as u32) as f32 + 0.5;
            for px in 0..self.w {
                let fx = px as f32 + 0.5;
                let o = px as usize * 4;
                let (d, gx, gy) = rounded_box(w, h, radius, fx, fy);
                let depth = (-d).max(0.0);
                let ratio = 1.0 - (depth / reach).min(1.0);
                let bend = strength * ratio.powi(8) * (depth / fade).min(1.0);
                let (_, bx, by) = rounded_box(w, h, round, fx, fy);

                let mut glass = [0f32; 3];
                for (c, g) in glass.iter_mut().enumerate() {
                    let pull = bend * DISPERSION[c];
                    *g = sample(
                        self.frosted,
                        self.w,
                        self.copy_h,
                        fx - 0.5 - bx * pull,
                        fy - 0.5 - by * pull,
                        c,
                    );
                }
                for (g, t) in glass.iter_mut().zip(tint) {
                    *g = *g * (1.0 - ta) + t * ta;
                }
                let facing = (gx * lx + gy * ly).abs();
                if depth < rim * 2.0 {
                    // The rim mirrors what lies just outside it, lifted
                    // towards white where it faces the light.
                    let (ox, oy) = (fx - 0.5 + gx * (mirror - d), fy - 0.5 + gy * (mirror - d));
                    let edge = (1.0 - depth / (rim * 2.0)).clamp(0.0, 1.0).powi(2);
                    let glint = edge * (0.35 + 0.65 * facing.powf(1.5));
                    for (c, g) in glass.iter_mut().enumerate() {
                        let near = sample(self.backdrop, self.w, self.copy_h, ox, oy, c);
                        let lit = near * 0.55 + 255.0 * 0.45 * (0.4 + 0.6 * facing);
                        *g += (lit.min(255.0) - *g) * glint;
                    }
                }
                let near_edge = 1.0 - (depth / (28.0 * s)).min(1.0);
                let glow = 0.12 * near_edge * near_edge * facing;
                for g in glass.iter_mut() {
                    *g += (255.0 - *g) * glow;
                }
                for c in 0..3 {
                    line[o + c] = glass[c].round().clamp(0.0, 255.0) as u8;
                }
                line[o + 3] = 255;
            }
        }
    }
}

/// Where the search bar shows, and copying that part of the screen.
#[cfg(windows)]
pub mod screen {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
        GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, SRCCOPY,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    /// The bar's top-left corner in physical pixels, and the scale of the
    /// monitor it shows on.
    pub struct Spot {
        pub x: i32,
        pub y: i32,
        pub scale: f32,
    }

    /// Centred horizontally, a quarter of the way down, on the monitor with
    /// the mouse pointer: where `ui::place_on_cursor_monitor` puts the bar.
    pub fn launcher_spot(width: f32) -> Option<Spot> {
        // SAFETY: plain Win32 calls with stack-allocated out-parameters.
        unsafe {
            let mut cursor = POINT { x: 0, y: 0 };
            GetCursorPos(&mut cursor);
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return None;
            }
            let (mut dx, mut dy) = (96u32, 96u32);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 {
                return None;
            }
            let scale = dx as f32 / 96.0;
            let m = info.rcMonitor;
            let w = (width * scale).round() as i32;
            Some(Spot {
                x: m.left + (m.right - m.left - w) / 2,
                y: m.top + (m.bottom - m.top) / 4 - (24.0 * scale) as i32,
                scale,
            })
        }
    }

    /// Copies a rectangle of the screen as RGBA.
    pub fn copy(x: i32, y: i32, width: u32, height: u32) -> Option<Vec<u8>> {
        let mut out = vec![0u8; (width * height * 4) as usize];
        // SAFETY: a memory DC and a DIB section we create, fill with BitBlt,
        // read within its size and release.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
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
                    for (o, s) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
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
}

/// Elsewhere there is no screen copy; the bar keeps its plain panel.
#[cfg(not(windows))]
pub mod screen {
    pub struct Spot {
        pub x: i32,
        pub y: i32,
        pub scale: f32,
    }

    pub fn launcher_spot(_width: f32) -> Option<Spot> {
        None
    }

    pub fn copy(_x: i32, _y: i32, _width: u32, _height: u32) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backdrop(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let line = x % 20 < 2 || y % 20 < 2;
                if line {
                    [250, 250, 250, 255]
                } else {
                    [(x * 255 / w) as u8, 90, (y * 255 / h) as u8, 255]
                }
            })
            .collect()
    }

    #[test]
    fn the_middle_is_flat_and_the_rim_bends() {
        let (w, h) = (200, 120);
        let copy = backdrop(w, h);
        // No tint, so the glass shows the frosted copy itself.
        let out = render(&copy, w, h, h, 1.0, (0, 0, 0, 0));
        let frosted = blur(&copy, w, h, 2);
        let at = |img: &[u8], x: u32, y: u32| img[((y * w + x) * 4) as usize];
        // In the middle the glass is the frosted copy, unmoved.
        assert_eq!(at(&out, 100, 60), at(&frosted, 100, 60));
        // Near the left edge it shows something else (bent in from further right).
        let moved = (20..100)
            .filter(|&y| at(&out, 4, y) != at(&frosted, 4, y))
            .count();
        assert!(moved > 40, "only {moved} rows bent at the rim");
    }

    #[test]
    fn a_shorter_bar_uses_the_top_of_the_copy() {
        let (w, h) = (120, 200);
        let copy = backdrop(w, h);
        let out = render(&copy, w, h, 60, 1.0, (20, 20, 20, 128));
        assert_eq!(out.len(), (w * 60 * 4) as usize);
        assert!(out.chunks_exact(4).all(|p| p[3] == 255));
    }
}
