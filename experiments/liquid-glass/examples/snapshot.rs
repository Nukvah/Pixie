//! Renders the glass over a test pattern (or an RGBA file) and writes a PPM,
//! to look at the effect without Windows.
//! Usage: cargo run --release --example snapshot -- out.ppm [scale]

use liquid_glass::{glass, test_pattern};
use std::io::Write;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| "glass.ppm".into());
    let scale: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let (w, h) = ((720.0 * scale) as u32, (460.0 * scale) as u32);
    let shape = glass::Shape { width: w, height: h, inset: 40.0 * scale, radius: 30.0 * scale, bezel: 28.0 * scale, scale };
    let backdrop = test_pattern(w, h);
    let t = std::time::Instant::now();
    let edge = if std::env::var("EDGE").as_deref() == Ok("squircle") { glass::Edge::Squircle } else { glass::Edge::Power8 };
    let out = glass::Prepared::new(shape, edge).render(&backdrop);
    eprintln!("{}x{} in {:.1} ms", w, h, t.elapsed().as_secs_f64() * 1000.0);
    let mut f = std::fs::File::create(path).unwrap();
    write!(f, "P6 {} {} 255\n", w, h).unwrap();
    let rgb: Vec<u8> = out.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    f.write_all(&rgb).unwrap();
}
