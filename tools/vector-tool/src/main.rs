use gen_vector::{
    compiler, decode, encode,
    raster::{self, Options, Scratch},
};
use std::{env, fs, io::Read, path::Path};
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
fn read_bounded(path: &str, limit: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err("input exceeds the vector resource budget".into());
    }
    Ok(bytes)
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("compile") if args.len() == 3 => {
            let source = read_bounded(&args[1], gen_vector::SOURCE_LIMIT)?;
            let document = compiler::compile(std::str::from_utf8(&source)?)?;
            let bytes = encode(&document).map_err(|e| format!("encode: {e:?}"))?;
            fs::write(&args[2], bytes)?;
        }
        Some("check") if args.len() == 2 => {
            let bytes = read_bounded(&args[1], gen_vector::COMPILED_LIMIT)?;
            let document = decode(&bytes).map_err(|e| format!("decode: {e:?}"))?;
            println!("ogen-svg-2: {} paths, {} tracks", document.paths().len(), document.tracks().len());
        }
        Some("render" | "alpha") if (5..=6).contains(&args.len()) => {
            let source = Path::new(&args[1]).extension().is_some_and(|e| e == "svg");
            let bytes = read_bounded(&args[1], if source { gen_vector::SOURCE_LIMIT } else { gen_vector::COMPILED_LIMIT })?;
            let document = if source {
                compiler::compile(std::str::from_utf8(&bytes)?)?
            } else {
                decode(&bytes).map_err(|e| format!("decode: {e:?}"))?
            };
            let width: usize = args[3].parse()?;
            let height: usize = args[4].parse()?;
            if width == 0 || height == 0 || width > raster::MAX_SIDE || height > raster::MAX_SIDE {
                return Err("preview dimensions must be in 1..=512".into());
            }
            let mut pixels = vec![0; width * height];
            let mut scratch = Box::new(Scratch::default());
            let options = Options {
                current_color: 0xffffffff,
                time_ms: args.get(5).map(|s| s.parse()).transpose()?.unwrap_or(0),
                ..Options::default()
            };
            let stats = raster::render(&document, width, height, &mut pixels, &mut scratch, options)
                .map_err(|e| format!("render: {e:?}"))?;
            if args[0] == "alpha" {
                let alpha: Vec<_> = pixels.iter().map(|p| (*p & 255) as u8).collect();
                fs::write(&args[2], alpha)?;
            } else {
                write_png(Path::new(&args[2]), width, height, &pixels)?;
            }
            println!("{} edges; {} covered pixels", stats.edges, stats.covered_pixels);
        }
        _ => return Err("usage: gen-vector-tool compile INPUT.svg OUTPUT.ogv | check INPUT.ogv | render|alpha INPUT OUTPUT WIDTH HEIGHT [TIME_MS]".into()),
    }
    Ok(())
}
// Small dependency-free PNG writer for review artifacts only (stored DEFLATE).
fn write_png(path: &Path, w: usize, h: usize, pixels: &[u32]) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity(h * (w * 4 + 1));
    for row in pixels.chunks(w) {
        raw.push(0);
        for p in row {
            let a = p & 255;
            for shift in [24, 16, 8] {
                raw.push(if a == 0 {
                    0
                } else {
                    (((p >> shift) & 255) * 255 / a).min(255) as u8
                });
            }
            raw.push(a as u8);
        }
    }
    let mut z = vec![0x78, 0x01];
    let n = raw.len().div_ceil(65535);
    for (i, chunk) in raw.chunks(65535).enumerate() {
        z.push(u8::from(i + 1 == n));
        let len = chunk.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&(w as u32).to_be_bytes());
    header.extend_from_slice(&(h as u32).to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    fs::write(path, png)
}
fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = !0u32;
    for b in kind.iter().chain(data) {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320u32.wrapping_mul(crc & 1));
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}
