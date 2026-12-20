//! Renders every preset over a test pattern and writes them as one PPM,
//! to look at the effect without Windows.
//! Usage: cargo run --release --example snapshot -- out.ppm [scale]

use liquid_glass::{glass, test_pattern};
use std::io::Write;

fn main() {
    // Every preset over the test grid, one under the other.
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| "glass.ppm".into());
    let scale: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let (w, h) = ((720.0 * scale) as u32, (460.0 * scale) as u32);
    let shape = glass::Shape { width: w, height: h, inset: 40.0 * scale, radius: 30.0 * scale, bezel: 28.0 * scale, scale };
    // An optional P6 PPM of the same size as the window replaces the grid.
    let backdrop = match args.next() {
        Some(file) => read_ppm(&file, w, h),
        None => test_pattern(w, h),
    };
    let mut sheet = Vec::new();
    for look in glass::PRESETS {
        let t = std::time::Instant::now();
        let out = glass::Prepared::new(shape, look).render(&backdrop);
        eprintln!("{}: {:.1} ms", look.name, t.elapsed().as_secs_f64() * 1000.0);
        sheet.extend(out.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    }
    let mut f = std::fs::File::create(path).unwrap();
    writeln!(f, "P6 {} {} 255", w, h * glass::PRESETS.len() as u32).unwrap();
    f.write_all(&sheet).unwrap();
}

fn read_ppm(path: &str, w: u32, h: u32) -> Vec<u8> {
    let data = std::fs::read(path).expect("readable PPM");
    // Header: "P6\n<w> <h>\n255\n", as PIL writes it.
    let mut fields = 0;
    let mut at = 0;
    while fields < 4 {
        while data[at].is_ascii_whitespace() {
            at += 1;
        }
        while !data[at].is_ascii_whitespace() {
            at += 1;
        }
        fields += 1;
    }
    let rgb = &data[at + 1..];
    assert_eq!(rgb.len(), (w * h * 3) as usize, "PPM must be {w}x{h}");
    rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect()
}
