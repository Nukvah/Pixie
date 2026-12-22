//! Glass styles designed around readable text, in the search bar's own shape (the
//! glass fills the window; Windows rounds its corners).
//!
//! What makes text hard to read on glass is fine detail and bright spots in
//! the backdrop right under the letters. So the glass is split in two:
//!
//! - The rim, a band a dozen or so pixels wide along the edge, holds all the
//!   "glass": a sharp view of the backdrop bent like a lens, coloured
//!   fringes, a light catch and the colours just outside mirrored in.
//! - The core, where the text sits, is calm: a wider frost washes out fine
//!   detail, colours are lifted (so it still reads as tinted glass and not
//!   grey acrylic), and the tint is adaptive. Where the backdrop is dark
//!   already, little tint is added and the glass stays see-through; where it
//!   is bright, the tint deepens until the theme's text keeps a set contrast
//!   ratio against it.
//!
//! A soft shade along the bottom edge and a thin highlight along the top give
//! the slab some depth. Everything is CPU work on RGBA buffers.

use crate::config::GlassStyle;

/// Light or dark: the colours text and tint are measured against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

impl Theme {
    /// The tint mixed in (sRGB).
    fn tint(self) -> [f32; 3] {
        match self {
            Theme::Dark => [17.0, 17.0, 23.0],
            Theme::Light => [249.0, 249.0, 252.0],
        }
    }

    /// The faintest text's relative luminance (Pixie's dim colour, used for
    /// paths and key hints): if that stays readable, all text does.
    fn text_luminance(self) -> f32 {
        match self {
            Theme::Dark => luminance([154.0, 154.0, 171.0]),
            Theme::Light => luminance([93.0, 93.0, 110.0]),
        }
    }
}

/// One design, all lengths in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Design {
    /// How far in from the edge the bend reaches. `None`: half the bar's
    /// short side (today's Pixie glass).
    pub rim: Option<f32>,
    /// The bend at the very edge.
    pub bend: f32,
    /// How fast the bend falls off inwards (ratio^curve).
    pub curve: i32,
    /// Frost in the rim and in the core.
    pub rim_frost: f32,
    pub core_frost: f32,
    /// Colour lift: 1 keeps the backdrop's colours, more makes them richer.
    pub saturation: f32,
    /// Tint always mixed in, 0..1.
    pub tint: f32,
    /// Contrast ratio the faintest text keeps at least, by deepening the
    /// tint where needed (0 = no adaptive tint). 4.5 is WCAG AA.
    pub contrast: f32,
    /// Fringes: how much more blue bends than red (0.1 = 10 %).
    pub fringe: f32,
    /// Strength of the top highlight and of the bottom shade, 0..1.
    pub highlight: f32,
    pub shade: f32,
}

/// The designs, one per glass style other than the thin rim.
const DESIGNS: [Design; 4] = [
    Design {
        rim: Some(16.0),
        bend: 14.0,
        curve: 3,
        rim_frost: 0.5,
        core_frost: 14.0,
        saturation: 1.5,
        tint: 0.30,
        contrast: 4.5,
        fringe: 0.18,
        highlight: 0.5,
        shade: 0.35,
    },
    Design {
        rim: Some(14.0),
        bend: 12.0,
        curve: 3,
        rim_frost: 0.5,
        core_frost: 5.0,
        saturation: 1.3,
        tint: 0.20,
        contrast: 4.5,
        fringe: 0.15,
        highlight: 0.45,
        shade: 0.3,
    },
    Design {
        rim: Some(20.0),
        bend: 18.0,
        curve: 2,
        rim_frost: 1.0,
        core_frost: 24.0,
        saturation: 1.8,
        tint: 0.25,
        contrast: 4.5,
        fringe: 0.22,
        highlight: 0.6,
        shade: 0.4,
    },
    Design {
        rim: Some(10.0),
        bend: 6.0,
        curve: 2,
        rim_frost: 6.0,
        core_frost: 18.0,
        saturation: 1.3,
        tint: 0.35,
        contrast: 4.5,
        fringe: 0.08,
        highlight: 0.4,
        shade: 0.25,
    },
];

/// The design for a style; `None` for the thin rim, which glass.rs draws.
pub fn design(style: GlassStyle) -> Option<&'static Design> {
    match style {
        GlassStyle::ThinRim => None,
        GlassStyle::Lens => Some(&DESIGNS[0]),
        GlassStyle::Clear => Some(&DESIGNS[1]),
        GlassStyle::DeepFrost => Some(&DESIGNS[2]),
        GlassStyle::Quiet => Some(&DESIGNS[3]),
    }
}

/// Windows 11 rounds the window's corners by this much (logical px).
const CORNER: f32 = 8.0;

fn to_linear(c: f32) -> f32 {
    let c = c / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(l: f32) -> f32 {
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).clamp(0.0, 255.0)
}

/// WCAG relative luminance of an sRGB colour.
fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * to_linear(c[0]) + 0.7152 * to_linear(c[1]) + 0.0722 * to_linear(c[2])
}

/// Distance from the window's rounded outline (negative inside) and the
/// outward direction there.
fn sdf(w: f32, h: f32, radius: f32, px: f32, py: f32) -> (f32, f32, f32) {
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

fn sample(img: &[u8], w: u32, h: u32, x: f32, y: f32) -> [f32; 3] {
    let x = x.clamp(0.0, w as f32 - 1.001);
    let y = y.clamp(0.0, h as f32 - 1.001);
    let (x0, y0) = (x as usize, y as usize);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let x1 = (x0 + 1).min(w as usize - 1);
    let y1 = (y0 + 1).min(h as usize - 1);
    let w = w as usize;
    let mut out = [0f32; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let at = |xx: usize, yy: usize| img[(yy * w + xx) * 4 + c] as f32;
        let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
        let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
        *o = top * (1.0 - fy) + bottom * fy;
    }
    out
}

/// Box blur, three passes each way (close to a Gaussian). Radius 0 copies.
fn blur(src: &[u8], w: u32, h: u32, radius: usize) -> Vec<u8> {
    if radius == 0 {
        return src.to_vec();
    }
    let (w, h) = (w as usize, h as usize);
    let mut a = src.to_vec();
    let mut b = vec![0u8; src.len()];
    for _ in 0..3 {
        pass(&a, &mut b, w, h, radius, true);
        pass(&b, &mut a, w, h, radius, false);
    }
    a
}

fn pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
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

/// Lifts or lowers colourfulness around the pixel's own grey.
fn saturate(c: [f32; 3], amount: f32) -> [f32; 3] {
    let grey = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    c.map(|v| (grey + (v - grey) * amount).clamp(0.0, 255.0))
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// How the colour `under` must change so the faintest text keeps `ratio`
/// against it. Dark theme: a factor for its linear light, so it gets darker
/// but keeps its hue (a blue sky stays blue, only deeper). Light theme: how
/// much of the light tint to mix in. `None` when it is fine as it is.
fn needed(under: [f32; 3], theme: Theme, ratio: f32) -> Option<f32> {
    if ratio <= 0.0 {
        return None;
    }
    let lt = theme.text_luminance();
    let lb = luminance(under);
    match theme {
        Theme::Dark => {
            let most = ((lt + 0.05) / ratio - 0.05).max(0.002);
            (lb > most).then(|| most / lb)
        }
        Theme::Light => {
            let least = (lt + 0.05) * ratio - 0.05;
            let tint = luminance(theme.tint());
            (lb < least).then(|| ((least - lb) / (tint - lb).max(1e-4)).clamp(0.0, 1.0))
        }
    }
}

/// Mixes in linear light, so the luminance lands where `needed_tint` aimed.
fn mix_linear(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| to_srgb(to_linear(a[i]) + (to_linear(b[i]) - to_linear(a[i])) * t))
}

/// The glass for a bar `w` × `h` physical pixels, drawn over `backdrop`
/// (RGBA, same size). Returns RGBA.
pub fn render(
    design: &Design,
    theme: Theme,
    backdrop: &[u8],
    w: u32,
    h: u32,
    scale: f32,
) -> Vec<u8> {
    let px = |l: f32| (l * scale).round() as usize;
    let rim_img = blur(backdrop, w, h, px(design.rim_frost));
    let core_img = blur(backdrop, w, h, px(design.core_frost));
    // The tint is set from a much wider blur, so it changes smoothly.
    let wide = blur(backdrop, w, h, px(24.0).max(1));
    let mut out = vec![0u8; backdrop.len()];
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let rows_per = (h as usize).div_ceil(threads).max(1);
    let row_bytes = w as usize * 4;
    let job = Job {
        d: design,
        theme,
        backdrop,
        rim_img: &rim_img,
        core_img: &core_img,
        wide: &wide,
        w,
        h,
        s: scale,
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
    d: &'a Design,
    theme: Theme,
    backdrop: &'a [u8],
    rim_img: &'a [u8],
    core_img: &'a [u8],
    wide: &'a [u8],
    w: u32,
    h: u32,
    s: f32,
}

impl Job<'_> {
    /// The core's colour before the adaptive tint: frosted, lifted, tinted.
    fn base(&self, c: [f32; 3]) -> [f32; 3] {
        mix(
            saturate(c, self.d.saturation),
            self.theme.tint(),
            self.d.tint,
        )
    }

    fn rows(&self, out: &mut [u8], first_row: u32) {
        let d = self.d;
        let (w, h, s) = (self.w as f32, self.h as f32, self.s);
        let radius = (CORNER * s).min(w.min(h) / 2.0);
        let half = w.min(h) / 2.0;
        let reach = d.rim.map_or(half, |r| (r * s).min(half)).max(1.0);
        let round = half * 0.95;
        let bend = d.bend * s;
        let fade = 2.0 * s;
        let (lx, ly) = (-0.6f32, -0.8f32);
        let tint = self.theme.tint();
        let dispersion = [1.0 - d.fringe, 1.0, 1.0 + d.fringe];
        let light = self.theme == Theme::Light;

        for (row, line) in out.chunks_exact_mut(self.w as usize * 4).enumerate() {
            let fy = (first_row + row as u32) as f32 + 0.5;
            for x in 0..self.w {
                let fx = x as f32 + 0.5;
                let (dist, gx, gy) = sdf(w, h, radius, fx, fy);
                let depth = (-dist).max(0.0);
                let across = (depth / reach).min(1.0);
                let ratio = 1.0 - across;
                let pull = bend * ratio.powi(d.curve) * (depth / fade).min(1.0);
                let (_, bx, by) = sdf(w, h, round, fx, fy);
                // 0 in the rim, 1 in the core, eased.
                let core = across * across * (3.0 - 2.0 * across);

                let mut c = [0f32; 3];
                for (i, k) in dispersion.iter().enumerate() {
                    let (sx, sy) = (fx - 0.5 - bx * pull * k, fy - 0.5 - by * pull * k);
                    let rim = sample(self.rim_img, self.w, self.h, sx, sy)[i];
                    let inner = sample(self.core_img, self.w, self.h, sx, sy)[i];
                    c[i] = rim + (inner - rim) * core;
                }
                c = self.base(c);

                // The adaptive tint: enough for the wide blur around this spot,
                // and for this pixel itself, so bright details are held down
                // too. Full in the core where the text is; the rim keeps more
                // of its light, so the edge still reads as glass.
                let wide = self.base(sample(self.wide, self.w, self.h, fx - 0.5, fy - 0.5));
                let weight = 0.35 + 0.65 * core;
                match self.theme {
                    Theme::Dark => {
                        let f = needed(wide, self.theme, d.contrast)
                            .unwrap_or(1.0)
                            .min(needed(c, self.theme, d.contrast).unwrap_or(1.0));
                        let f = 1.0 - (1.0 - f) * weight;
                        c = c.map(|v| to_srgb(to_linear(v) * f));
                    }
                    Theme::Light => {
                        let more = needed(wide, self.theme, d.contrast)
                            .unwrap_or(0.0)
                            .max(needed(c, self.theme, d.contrast).unwrap_or(0.0));
                        c = mix_linear(c, tint, more * weight);
                    }
                }

                // Depth: a shade along the bottom edge, a highlight along the top.
                if d.shade > 0.0 && gy > 0.0 {
                    let k = d.shade * gy * (-depth / (6.0 * s)).exp();
                    c = mix(
                        c,
                        if light {
                            [180.0, 180.0, 190.0]
                        } else {
                            [0.0; 3]
                        },
                        k,
                    );
                }
                let facing = (gx * lx + gy * ly).abs();
                if d.highlight > 0.0 && gy < 0.0 {
                    let line = (-((depth - 1.5 * s) / (0.8 * s)).powi(2)).exp();
                    let k = d.highlight * line * (-gy) * (0.5 + 0.5 * facing);
                    c = mix(c, [255.0; 3], k * 0.6);
                }
                // The rim catches the light and the colours just outside.
                let edge = 1.5 * s;
                if depth < edge * 2.0 {
                    let mirror = 8.0 * s;
                    let near = sample(
                        self.backdrop,
                        self.w,
                        self.h,
                        fx - 0.5 + gx * (mirror - dist),
                        fy - 0.5 + gy * (mirror - dist),
                    );
                    let e = (1.0 - depth / (edge * 2.0)).clamp(0.0, 1.0).powi(2);
                    let glint = e * (0.35 + 0.65 * facing.powf(1.5));
                    let lit =
                        near.map(|n| (n * 0.55 + 255.0 * 0.45 * (0.4 + 0.6 * facing)).min(255.0));
                    c = mix(c, lit, glint);
                }

                let o = x as usize * 4;
                for i in 0..3 {
                    line[o + i] = c[i].round().clamp(0.0, 255.0) as u8;
                }
                line[o + 3] = 255;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The faintest text's contrast against the glass in the middle of a
    /// 300 x 200 bar over a flat backdrop of `grey`.
    fn middle_contrast(style: GlassStyle, theme: Theme, grey: u8) -> f32 {
        let (w, h) = (300, 200);
        let backdrop = [grey, grey, grey, 255].repeat((w * h) as usize);
        let out = render(design(style).unwrap(), theme, &backdrop, w, h, 1.0);
        let i = ((h / 2 * w + w / 2) * 4) as usize;
        let lb = luminance([out[i] as f32, out[i + 1] as f32, out[i + 2] as f32]);
        let lt = theme.text_luminance();
        (lb.max(lt) + 0.05) / (lb.min(lt) + 0.05)
    }

    #[test]
    fn text_keeps_its_contrast_over_any_backdrop() {
        for style in [
            GlassStyle::Lens,
            GlassStyle::Clear,
            GlassStyle::DeepFrost,
            GlassStyle::Quiet,
        ] {
            for grey in [0, 128, 255] {
                for theme in [Theme::Dark, Theme::Light] {
                    let c = middle_contrast(style, theme, grey);
                    assert!(c >= 4.4, "{style:?} {theme:?} over {grey}: {c:.2}");
                }
            }
        }
    }

    #[test]
    fn a_dark_backdrop_keeps_its_colour_under_dark_glass() {
        // Deep blue needs no extra tint for light text: it stays blue.
        let (w, h) = (300, 200);
        let backdrop = [20, 40, 120, 255].repeat((w * h) as usize);
        let out = render(
            design(GlassStyle::Clear).unwrap(),
            Theme::Dark,
            &backdrop,
            w,
            h,
            1.0,
        );
        let i = ((h / 2 * w + w / 2) * 4) as usize;
        assert!(out[i + 2] > out[i] + 40, "{:?}", &out[i..i + 3]);
    }
}
