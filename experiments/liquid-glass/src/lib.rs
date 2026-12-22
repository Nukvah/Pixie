//! The glass itself: plain CPU code on RGBA buffers, no GPU.
//!
//! The panel is a rounded rectangle described by a signed distance function
//! (negative inside). Near its edge the glass curves down like a lens; how far
//! a pixel's view is bent depends only on how far it is from the edge, so the
//! bend is worked out once into a small table and each pixel does a lookup
//! plus three samples of the backdrop (one per colour, which gives the fringes).

pub mod legible;

pub mod glass {
    /// Where the panel sits in the window, in physical pixels.
    #[derive(Debug, Clone, Copy)]
    pub struct Shape {
        pub width: u32,
        pub height: u32,
        /// Gap between the window edge and the panel (room for the shadow).
        pub inset: f32,
        pub radius: f32,
        /// Width of the curved band along the edge.
        pub bezel: f32,
        pub scale: f32,
    }

    /// Steps in the bend table.
    const STEPS: usize = 128;
    /// Refractive index of the glass.
    const IOR: f32 = 1.5;
    /// Extra bend per colour, for the fringes (red, green, blue).
    const DISPERSION: [f32; 3] = [0.90, 1.0, 1.10];

    /// Distance from the rounded rectangle (negative inside) and the
    /// outward direction at that point.
    fn sdf(shape: &Shape, px: f32, py: f32) -> (f32, f32, f32) {
        sdf_with_radius(shape, shape.radius, px, py)
    }

    /// The direction the view is bent in: the outward direction of a much
    /// rounder copy of the panel, so it turns smoothly through the corners
    /// instead of folding along their diagonals.
    fn bend_direction(shape: &Shape, px: f32, py: f32) -> (f32, f32) {
        let half = (shape.width.min(shape.height) as f32 / 2.0 - shape.inset).max(1.0);
        let (_, gx, gy) = sdf_with_radius(shape, half * 0.95, px, py);
        (gx, gy)
    }

    fn sdf_with_radius(shape: &Shape, radius: f32, px: f32, py: f32) -> (f32, f32, f32) {
        let cx = shape.width as f32 / 2.0;
        let cy = shape.height as f32 / 2.0;
        let bx = cx - shape.inset;
        let by = cy - shape.inset;
        let (dx, dy) = (px - cx, py - cy);
        let (sx, sy) = (dx.signum(), dy.signum());
        let qx = dx.abs() - bx + radius;
        let qy = dy.abs() - by + radius;
        if qx > 0.0 && qy > 0.0 {
            let len = (qx * qx + qy * qy).sqrt().max(1e-6);
            (len - radius, sx * qx / len, sy * qy / len)
        } else if qx > qy {
            (qx - radius, sx, 0.0)
        } else {
            (qy - radius, 0.0, sy)
        }
    }

    /// How far (in pixels) the view is pulled inwards at each step across
    /// the bezel, from the outer edge (0) to where the glass turns flat.
    fn bend_table(bezel: f32) -> [f32; STEPS] {
        let mut table = [0.0; STEPS];
        let thickness = bezel; // as tall as the bezel is wide: a round edge
        for (i, slot) in table.iter_mut().enumerate() {
            let x = ((i as f32 + 0.5) / STEPS as f32).clamp(1e-3, 1.0);
            // Squircle edge profile: steep at the rim, flat inside.
            let h = (1.0 - (1.0 - x).powi(4)).powf(0.25);
            let dh = (1.0 - x).powi(3) * (1.0 - (1.0 - x).powi(4)).powf(-0.75);
            let tilt = (dh * thickness / bezel).atan();
            let inside = (tilt.sin() / IOR).asin();
            let height = h * thickness + 0.25 * thickness;
            *slot = height * (tilt - inside).tan();
        }
        table
    }

    /// The kit's `createRefractionMap`, per pixel: toward the centre, by
    /// strength x ratio^8 x a share of the panel's own width and height,
    /// faded only across the outline.
    fn kit_offset(shape: &Shape, strength: f32, fx: f32, fy: f32, d: f32) -> (f32, f32) {
        /// The kit's strength, as a share of the panel's size.
        const SHARE: f32 = 0.05;
        let pw = shape.width as f32 - 2.0 * shape.inset;
        let ph = shape.height as f32 - 2.0 * shape.inset;
        let (px, py) = (fx - shape.width as f32 / 2.0, fy - shape.height as f32 / 2.0);
        let ratio = (1.0 - d.abs() / (pw.min(ph) / 2.0)).clamp(0.0, 1.0);
        let fade = {
            let s = shape.scale;
            let t = ((d - 1.5 * s) / (-0.5 * s - 1.5 * s)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let len = (px * px + py * py).sqrt().max(1e-4);
        let k = SHARE * strength * ratio.powi(8) * fade;
        (-px / len * k * pw, -py / len * k * ph)
    }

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
        let idx = |line: usize, i: usize| if horizontal { (line * w + i) * 4 } else { (i * w + line) * 4 };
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

    /// How the edge bends the view.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Edge {
        /// Light through a rounded (squircle) bezel, by Snell's law.
        Squircle,
        /// strength x ratio^8 over the whole panel, pulled in square to the
        /// nearest edge: the middle stays flat and a thin rim bends hard.
        Power8,
        /// The MIT React kit's map exactly: ratio^8, pulled toward the
        /// panel's centre, strength a share of the panel's width and height,
        /// full bend right up to the edge.
        Kit,
        /// No bend at all.
        Flat,
    }

    /// One way the glass can look.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Look {
        pub name: &'static str,
        pub edge: Edge,
        /// Multiplies the edge's bend.
        pub strength: f32,
        /// Frost: blur radius in logical pixels (0 = clear).
        pub blur: f32,
        /// Milky tint, 0..1.
        pub tint: f32,
    }

    /// The looks keys 1-6 switch between.
    pub const PRESETS: [Look; 6] = [
        Look { name: "Snell bezel", edge: Edge::Squircle, strength: 1.0, blur: 1.5, tint: 0.10 },
        Look { name: "Thin rim (ratio^8)", edge: Edge::Power8, strength: 1.0, blur: 1.5, tint: 0.10 },
        Look { name: "Kit's exact map", edge: Edge::Kit, strength: 1.0, blur: 1.5, tint: 0.10 },
        Look { name: "Subtle", edge: Edge::Power8, strength: 0.4, blur: 4.0, tint: 0.14 },
        Look { name: "Frosted", edge: Edge::Flat, strength: 0.0, blur: 12.0, tint: 0.18 },
        Look { name: "Clear rim only", edge: Edge::Flat, strength: 0.0, blur: 0.0, tint: 0.06 },
    ];

    /// Bend for every distance from the edge, one entry per pixel.
    fn bend_lookup(shape: &Shape, edge: Edge, strength: f32) -> Vec<f32> {
        let half = (shape.width.min(shape.height) as f32 / 2.0 - shape.inset).max(1.0);
        let len = half.ceil() as usize + 2;
        match edge {
            Edge::Squircle => {
                let table = bend_table(shape.bezel);
                (0..len)
                    .map(|d| {
                        let across = d as f32 / shape.bezel;
                        if across < 1.0 {
                            strength * table[((across * STEPS as f32) as usize).min(STEPS - 1)]
                        } else {
                            0.0
                        }
                    })
                    .collect()
            }
            // Bent per pixel in `rows`; nothing to look up.
            Edge::Kit | Edge::Flat => vec![0.0; len],
            Edge::Power8 => {
                let strength = strength * 26.0 * shape.scale;
                let fade = 2.0 * shape.scale;
                (0..len)
                    .map(|d| {
                        let d = d as f32;
                        let ratio = 1.0 - (d / half).min(1.0);
                        strength * ratio.powi(8) * (d / fade).min(1.0)
                    })
                    .collect()
            }
        }
    }

    /// Everything that depends only on the shape, worked out once.
    pub struct Prepared {
        shape: Shape,
        look: Look,
        bend: Vec<f32>,
    }

    impl Prepared {
        pub fn new(shape: Shape, look: Look) -> Self {
            Self { bend: bend_lookup(&shape, look.edge, look.strength), shape, look }
        }

        pub fn look(&self) -> &Look {
            &self.look
        }

        pub fn shape(&self) -> &Shape {
            &self.shape
        }

        /// The glass over `backdrop` (RGBA, same size as the window), using
        /// every core.
        pub fn render(&self, backdrop: &[u8]) -> Vec<u8> {
            let shape = &self.shape;
            let (w, h) = (shape.width, shape.height);
            let radius = (self.look.blur * shape.scale).round() as usize;
            let frosted = if radius == 0 { backdrop.to_vec() } else { blur(backdrop, w, h, radius) };
            let mut out = vec![0u8; backdrop.len()];
            let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
            let rows_per = (h as usize).div_ceil(threads);
            let row_bytes = w as usize * 4;
            std::thread::scope(|scope| {
                for (k, chunk) in out.chunks_mut(rows_per * row_bytes).enumerate() {
                    let frosted = &frosted;
                    scope.spawn(move || {
                        self.rows(backdrop, frosted, chunk, (k * rows_per) as u32);
                    });
                }
            });
            out
        }

        fn rows(&self, backdrop: &[u8], frosted: &[u8], out: &mut [u8], first_row: u32) {
            let shape = &self.shape;
            let (w, h) = (shape.width, shape.height);
            // Light comes from the top left; the rim also catches it bottom right.
            let (lx, ly) = (-0.6f32, -0.8f32);
            let shadow_sigma = 12.0 * shape.scale;
            let shadow_drop = 6.0 * shape.scale;
            let rim = 1.5 * shape.scale;
            let reach = 8.0 * shape.scale;

            for (row, line) in out.chunks_exact_mut(w as usize * 4).enumerate() {
                let py = first_row + row as u32;
                for px in 0..w {
                    let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
                    let o = px as usize * 4;
                    let i = ((py * w + px) * 4) as usize;
                    let (d, gx, gy) = sdf(shape, fx, fy);

                    // Outside: the backdrop as it is, darkened by a soft shadow.
                    let (sd, _, _) = sdf(shape, fx, fy - shadow_drop);
                    let shade = 1.0
                        - 0.28 * (-(sd.max(0.0).powi(2)) / (2.0 * shadow_sigma * shadow_sigma)).exp();
                    let outside = [0, 1, 2].map(|c| backdrop[i + c] as f32 * shade);

                    let cover = (0.5 - d).clamp(0.0, 1.0);
                    let mut glass = [0f32; 3];
                    if cover > 0.0 {
                        let depth = (-d).max(0.0);
                        // How far the view moves, in x and y.
                        let (mx, my) = match self.look.edge {
                            Edge::Kit => kit_offset(shape, self.look.strength, fx, fy, d),
                            _ => {
                                let bend = self.bend[(depth as usize).min(self.bend.len() - 1)];
                                let (bx, by) = bend_direction(shape, fx, fy);
                                (-bx * bend, -by * bend)
                            }
                        };
                        for c in 0..3 {
                            let k = DISPERSION[c];
                            glass[c] = sample(frosted, w, h, fx - 0.5 + mx * k, fy - 0.5 + my * k, c);
                        }
                        let tint = self.look.tint;
                        for g in glass.iter_mut() {
                            *g = *g * (1.0 - tint) + 255.0 * tint;
                        }
                        let facing = (gx * lx + gy * ly).abs();
                        if depth < rim * 2.0 {
                            // The rim mirrors what lies just outside it, lifted
                            // towards white where it faces the light.
                            let (ox, oy) = (fx - 0.5 + gx * (reach - d), fy - 0.5 + gy * (reach - d));
                            let edge = (1.0 - depth / (rim * 2.0)).clamp(0.0, 1.0).powi(2);
                            let glint = edge * (0.35 + 0.65 * facing.powf(1.5));
                            for (c, g) in glass.iter_mut().enumerate() {
                                let near = sample(backdrop, w, h, ox, oy, c);
                                let tint = near * 0.55 + 255.0 * 0.45 * (0.4 + 0.6 * facing);
                                *g += (tint.min(255.0) - *g) * glint;
                            }
                        }
                        let near_edge = 1.0 - (depth / shape.bezel).min(1.0);
                        let glow = 0.18 * near_edge * near_edge * facing;
                        for g in glass.iter_mut() {
                            *g += (255.0 - *g) * glow;
                        }
                    }

                    for c in 0..3 {
                        let v = glass[c] * cover + outside[c] * (1.0 - cover);
                        line[o + c] = v.round().clamp(0.0, 255.0) as u8;
                    }
                    line[o + 3] = 255;
                }
            }
        }
    }

    /// The same window with a flat grey panel and no screen copy.
    pub fn plain(shape: &Shape) -> Vec<u8> {
        let (w, h) = (shape.width, shape.height);
        let mut out = vec![0u8; (w * h * 4) as usize];
        for py in 0..h {
            for px in 0..w {
                let (d, _, _) = sdf(shape, px as f32 + 0.5, py as f32 + 0.5);
                let cover = (0.5 - d).clamp(0.0, 1.0);
                let v = (60.0 * cover + 25.0 * (1.0 - cover)) as u8;
                let i = ((py * w + px) * 4) as usize;
                out[i..i + 4].copy_from_slice(&[v, v, v + 6, 255]);
            }
        }
        out
    }
}

/// A grid of thin lines over a gradient, to see the bending without a real
/// screen.
pub fn test_pattern(width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let line = x % 40 < 3 || y % 40 < 3;
            let r = (x * 255 / width) as u8;
            let b = (y * 255 / height) as u8;
            let px = if line { [250, 250, 250, 255] } else { [r, 90, b, 255] };
            out[i..i + 4].copy_from_slice(&px);
        }
    }
    out
}
