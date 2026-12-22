//! Renders every legible-glass design over the given backdrops (P6 PPMs of
//! the bar's size) in both themes, one PPM each, for the comparison sheet.
//! Usage: cargo run --release --example legible -- OUT_DIR WIDTH HEIGHT a.ppm b.ppm ...

use liquid_glass::legible::{render, Theme, DESIGNS};
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, w, h) = (&args[0], args[1].parse::<u32>().unwrap(), args[2].parse::<u32>().unwrap());
    for path in &args[3..] {
        let backdrop = read_ppm(path, w, h);
        let stem = std::path::Path::new(path).file_stem().unwrap().to_string_lossy().to_string();
        for (n, design) in DESIGNS.iter().enumerate() {
            for (theme, tag) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
                let t = std::time::Instant::now();
                let out = render(design, theme, &backdrop, w, h, 1.0);
                eprintln!("{stem} {n} {tag}: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
                let mut f = std::fs::File::create(format!("{dir}/{stem}-{n}-{tag}.ppm")).unwrap();
                writeln!(f, "P6 {w} {h} 255").unwrap();
                let rgb: Vec<u8> = out.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
                f.write_all(&rgb).unwrap();
            }
        }
    }
}

fn read_ppm(path: &str, w: u32, h: u32) -> Vec<u8> {
    let data = std::fs::read(path).expect("readable PPM");
    let (mut fields, mut at) = (0, 0);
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
    rgb.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect()
}
