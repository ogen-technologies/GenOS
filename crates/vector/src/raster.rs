//! Scanline preparation with eight vertical samples and exact horizontal coverage.
//! Scratch belongs to the caller; rendering neither allocates nor uses floating point.
use crate::{
    animation::{Value, lerp},
    *,
};
use alloc::{boxed::Box, sync::Arc, vec};
use zeroize::Zeroize;
pub const MAX_SIDE: usize = 512;
pub const SCRATCH_LIMIT: usize = 256 * 1024;
#[derive(Clone, Copy, Default)]
struct Hit {
    x: i32,
    winding: i32,
}
#[derive(Clone, Copy, Default)]
struct Prepared {
    start: u16,
    len: u16,
    inverse: Transform,
    paint_inverse: Transform,
    opacity: u8,
    even_odd: bool,
    paint_override: Option<u32>,
    bounds: [i32; 4],
}
struct Key {
    resource: Arc<resource::Resource>,
    width: usize,
    height: usize,
    options: Options,
}
pub struct Scratch {
    edges: Box<[Edge]>,
    hits: Box<[Hit]>,
    coverage: Box<[u16]>,
    rows: [Box<[u32]>; DEPTH_LIMIT + 1],
    prepared: Box<[Prepared]>,
    key: Option<Key>,
}
impl Scratch {
    pub fn clear_pixels(&mut self) {
        self.key = None;
        for row in &mut self.rows {
            row.as_mut().zeroize();
        }
        self.coverage.as_mut().zeroize();
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        self.clear_pixels();
    }
}
impl Default for Scratch {
    fn default() -> Self {
        Self {
            edges: vec![Edge::default(); EDGE_LIMIT].into_boxed_slice(),
            hits: vec![Hit::default(); EDGE_LIMIT].into_boxed_slice(),
            coverage: vec![0; MAX_SIDE].into_boxed_slice(),
            rows: core::array::from_fn(|_| vec![0; MAX_SIDE].into_boxed_slice()),
            prepared: vec![Prepared::default(); PATH_LIMIT * 3].into_boxed_slice(),
            key: None,
        }
    }
}
pub const SCRATCH_BYTES: usize = EDGE_LIMIT
    * (core::mem::size_of::<Edge>() + core::mem::size_of::<Hit>())
    + MAX_SIDE * 2
    + (DEPTH_LIMIT + 1) * MAX_SIDE * 4
    + PATH_LIMIT * 3 * core::mem::size_of::<Prepared>()
    + core::mem::size_of::<Scratch>();
const _: () = assert!(SCRATCH_BYTES <= SCRATCH_LIMIT);
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub edges: u32,
    pub scanlines: u32,
    pub covered_pixels: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Options {
    pub current_color: u32,
    pub time_ms: u64,
    pub reduced_motion: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            current_color: 0x000000ff,
            time_ms: 0,
            reduced_motion: false,
        }
    }
}

/// Writes premultiplied RGBA words (R in the most significant byte).
/// No partial frame is publishable when this returns an error.
pub fn render(
    d: &Document,
    width: usize,
    height: usize,
    out: &mut [u32],
    scratch: &mut Scratch,
    options: Options,
) -> Result<Stats, Error> {
    render_rows(d, width, height, out, scratch, options, 0..height)
}
/// Bounded background preparation. Partial rows belong to staging until every row completes.
pub fn render_rows(
    d: &Document,
    width: usize,
    height: usize,
    out: &mut [u32],
    scratch: &mut Scratch,
    options: Options,
    rows: core::ops::Range<usize>,
) -> Result<Stats, Error> {
    validate_extent(width, height, out, &rows)?;
    // Borrowed documents have no retained identity. Never reuse their scratch
    // after a different public entry point, even at the same memory address.
    scratch.key = None;
    let mut stats = prepare(d, width, height, scratch, options)?;
    paint_rows(d, width, out, scratch, options, rows, &mut stats)?;
    Ok(stats)
}

/// Retain one validated plan across bounded rows. Its Arc pins immutable source
/// identity; dimensions, sampled animation state and appearance complete the key.
/// Public geometry shares its existing memory charge. No allocation on a hit/miss.
pub fn render_resource_rows(
    resource: &Arc<resource::Resource>,
    width: usize,
    height: usize,
    out: &mut [u32],
    scratch: &mut Scratch,
    mut options: Options,
    rows: core::ops::Range<usize>,
) -> Result<Stats, Error> {
    validate_extent(width, height, out, &rows)?;
    let d = resource.document();
    if !d.animated() {
        options.time_ms = 0;
    }
    let hit = scratch.key.as_ref().is_some_and(|k| {
        Arc::ptr_eq(&k.resource, resource)
            && k.width == width
            && k.height == height
            && k.options == options
    });
    let mut stats = if hit {
        Stats::default()
    } else {
        scratch.key = None;
        let stats = prepare(d, width, height, scratch, options)?;
        scratch.key = Some(Key {
            resource: resource.clone(),
            width,
            height,
            options,
        });
        stats
    };
    if let Err(e) = paint_rows(d, width, out, scratch, options, rows, &mut stats) {
        scratch.key = None;
        return Err(e);
    }
    Ok(stats)
}

fn validate_extent(
    width: usize,
    height: usize,
    out: &[u32],
    rows: &core::ops::Range<usize>,
) -> Result<(), Error> {
    if rows.start > rows.end || rows.end > height {
        return Err(Error::Invalid);
    }
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || out.len() != width * height
    {
        return Err(Error::Capacity);
    }
    Ok(())
}

fn prepare(
    d: &Document,
    width: usize,
    height: usize,
    scratch: &mut Scratch,
    options: Options,
) -> Result<Stats, Error> {
    let [vx, vy, vw, vh] = d.view_box;
    let sx = width as i64 * 256 * i64::from(ONE) / i64::from(vw);
    let sy = height as i64 * 256 * i64::from(ONE) / i64::from(vh);
    let (sx, sy) = match d.aspect[0] {
        0 => (sx.min(sy), sx.min(sy)),
        1 => (sx.max(sy), sx.max(sy)),
        _ => (sx, sy),
    };
    let tx = (width as i64 * 256 - i64::from(vw) * sx / i64::from(ONE)) * i64::from(d.aspect[1])
        / 2
        - i64::from(vx) * sx / i64::from(ONE);
    let ty = (height as i64 * 256 - i64::from(vh) * sy / i64::from(ONE)) * i64::from(d.aspect[2])
        / 2
        - i64::from(vy) * sy / i64::from(ONE);
    let root = Transform([
        i32::try_from(sx).map_err(|_| Error::Capacity)?,
        0,
        0,
        i32::try_from(sy).map_err(|_| Error::Capacity)?,
        i32::try_from(tx).map_err(|_| Error::Capacity)?,
        i32::try_from(ty).map_err(|_| Error::Capacity)?,
    ]);
    let mut transforms = [root; DEPTH_LIMIT + 1];
    let mut depth = 0;
    let mut count = 0;
    for (i, command) in d.commands.iter().enumerate() {
        let mut local = Transform::IDENTITY;
        let mut opacity;
        let mut override_color = None;
        match command {
            Command::Push {
                transform,
                opacity: o,
                ..
            } => {
                local = *transform;
                opacity = *o;
            }
            Command::Fill { opacity: o, .. } => opacity = *o,
            Command::Pop => {
                depth -= 1;
                continue;
            }
        }
        for t in d.tracks.iter().filter(|t| usize::from(t.target) == i) {
            if let Some((a, b, f)) = t.interval(options.time_ms, options.reduced_motion) {
                match (a, b) {
                    (Value::Transform(a), Value::Transform(b)) => {
                        for n in 0..6 {
                            local.0[n] = lerp(a.0[n], b.0[n], f);
                        }
                    }
                    (Value::Rotation(a), Value::Rotation(b)) => {
                        local = animation::rotation([
                            lerp(a[0], b[0], f),
                            lerp(a[1], b[1], f),
                            lerp(a[2], b[2], f),
                        ])?
                    }
                    (Value::Scalar(a), Value::Scalar(b)) => opacity = lerp(*a, *b, f) as u8,
                    (Value::Color(a), Value::Color(b)) => {
                        override_color = Some(animation::color(*a, *b, f))
                    }
                    _ => {}
                }
            }
        }
        let path = match command {
            Command::Push { clip, .. } => {
                transforms[depth + 1] = transforms[depth].then(local)?;
                depth += 1;
                *clip
            }
            Command::Fill { path, .. } => Some(*path),
            Command::Pop => None,
        };
        let transform = transforms[depth];
        let mut p = Prepared {
            start: count as u16,
            opacity,
            inverse: transform.inverse().unwrap_or(Transform::IDENTITY),
            paint_override: override_color,
            bounds: [i32::MAX, i32::MAX, i32::MIN, i32::MIN],
            ..Prepared::default()
        };
        if let Command::Fill { paint, .. } = command
            && p.paint_override.is_none()
        {
            match paint {
                Paint::Solid(color) => {
                    p.paint_override = Some(color.resolve(options.current_color))
                }
                Paint::Linear { transform, .. } | Paint::Radial { transform, .. } => {
                    p.paint_inverse = transform.inverse()?
                }
            }
        }
        if let Some(index) = path {
            let path = &d.paths[usize::from(index)];
            p.even_odd = path.even_odd;
            p.len = path.edges.len() as u16;
            if count + path.edges.len() > EDGE_LIMIT {
                return Err(Error::Capacity);
            }
            let morph = d
                .tracks
                .iter()
                .find(|t| usize::from(t.target) == i && t.property == animation::Property::Path)
                .and_then(|t| t.interval(options.time_ms, options.reduced_motion));
            for (n, edge) in path.edges.iter().enumerate() {
                let mut e = *edge;
                if let Some((Value::Path(a), Value::Path(b), f)) = morph {
                    e = Edge {
                        from: Point::new(
                            lerp(a[n].from.x, b[n].from.x, f),
                            lerp(a[n].from.y, b[n].from.y, f),
                        ),
                        to: Point::new(
                            lerp(a[n].to.x, b[n].to.x, f),
                            lerp(a[n].to.y, b[n].to.y, f),
                        ),
                    };
                }
                scratch.edges[count] = Edge {
                    from: transform.apply(e.from)?,
                    to: transform.apply(e.to)?,
                };
                for point in [scratch.edges[count].from, scratch.edges[count].to] {
                    p.bounds[0] = p.bounds[0].min(point.x);
                    p.bounds[1] = p.bounds[1].min(point.y);
                    p.bounds[2] = p.bounds[2].max(point.x);
                    p.bounds[3] = p.bounds[3].max(point.y);
                }
                count += 1;
            }
        }
        scratch.prepared[i] = p;
    }
    Ok(Stats {
        edges: count as u32,
        ..Stats::default()
    })
}

fn paint_rows(
    d: &Document,
    width: usize,
    out: &mut [u32],
    scratch: &mut Scratch,
    options: Options,
    rows: core::ops::Range<usize>,
    stats: &mut Stats,
) -> Result<(), Error> {
    for y in rows {
        scratch.rows[0][..width].fill(0);
        let mut stack = [0usize; DEPTH_LIMIT];
        let mut depth = 0;
        for (i, command) in d.commands.iter().enumerate() {
            let p = scratch.prepared[i];
            match command {
                Command::Push { .. } => {
                    stack[depth] = i;
                    depth += 1;
                    scratch.rows[depth][..width].fill(0);
                }
                Command::Pop => {
                    let begin = stack[depth - 1];
                    let p = scratch.prepared[begin];
                    let clipped = matches!(d.commands[begin], Command::Push { clip: Some(_), .. });
                    if clipped {
                        coverage(scratch, p, y, width);
                        stats.scanlines += 1;
                    }
                    for x in 0..width {
                        let alpha = if clipped {
                            (u32::from(scratch.coverage[x]) * u32::from(p.opacity) / 2048) as u8
                        } else {
                            p.opacity
                        };
                        let src = opacity(scratch.rows[depth][x], alpha);
                        scratch.rows[depth - 1][x] = over(scratch.rows[depth - 1][x], src);
                    }
                    depth -= 1;
                }
                Command::Fill { paint, .. } => {
                    coverage(scratch, p, y, width);
                    stats.scanlines += 1;
                    let first = p.bounds[0].div_euclid(256).clamp(0, width as i32) as usize;
                    let end = ((i64::from(p.bounds[2]) + 255).div_euclid(256))
                        .clamp(0, width as i64) as usize;
                    for x in first..end {
                        let cov = scratch.coverage[x];
                        if cov == 0 {
                            continue;
                        }
                        stats.covered_pixels += 1;
                        let color = if let Some(c) = p.paint_override {
                            c
                        } else {
                            let pos = p
                                .inverse
                                .apply(Point::new(x as i32 * 256 + 128, y as i32 * 256 + 128))?;
                            sample(paint, p.paint_inverse, pos, options.current_color)?
                        };
                        let alpha = (u32::from(cov) * u32::from(p.opacity) / 2048) as u8;
                        let src = opacity(premultiply(color), alpha);
                        scratch.rows[depth][x] = over(scratch.rows[depth][x], src);
                    }
                }
            }
        }
        out[y * width..(y + 1) * width].copy_from_slice(&scratch.rows[0][..width]);
    }
    Ok(())
}
fn coverage(s: &mut Scratch, p: Prepared, y: usize, width: usize) {
    s.coverage[..width].fill(0);
    if p.bounds[3] <= y as i32 * 256 || p.bounds[1] >= (y as i32 + 1) * 256 {
        return;
    }
    for sub in 0..8 {
        let scan = y as i64 * 256 + sub * 32 + 16;
        let mut n = 0;
        for e in &s.edges[usize::from(p.start)..usize::from(p.start) + usize::from(p.len)] {
            let a = e.from;
            let b = e.to;
            if (i64::from(a.y) <= scan && i64::from(b.y) > scan)
                || (i64::from(b.y) <= scan && i64::from(a.y) > scan)
            {
                let x = i128::from(a.x)
                    + (i128::from(scan) - i128::from(a.y)) * (i128::from(b.x) - i128::from(a.x))
                        / (i128::from(b.y) - i128::from(a.y));
                s.hits[n] = Hit {
                    x: x.clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32,
                    winding: if b.y > a.y { 1 } else { -1 },
                };
                n += 1;
            }
        }
        s.hits[..n].sort_unstable_by_key(|h| h.x);
        let mut winding = 0;
        let mut last = 0;
        for h in &s.hits[..n] {
            let filled = if p.even_odd {
                winding & 1 != 0
            } else {
                winding != 0
            };
            if filled {
                let a = last.clamp(0, width as i32 * 256);
                let b = h.x.clamp(a, width as i32 * 256);
                if b > a {
                    let first = a as usize / 256;
                    let end = (b as usize).div_ceil(256);
                    for x in first..end {
                        let left = a.max(x as i32 * 256);
                        let right = b.min(x as i32 * 256 + 256);
                        s.coverage[x] += (right - left) as u16;
                    }
                }
            }
            winding += h.winding;
            last = h.x;
        }
    }
}
pub fn premultiply(c: u32) -> u32 {
    let a = c & 255;
    let mut out = a;
    for shift in [8, 16, 24] {
        out |= ((((c >> shift) & 255) * a + 127) / 255) << shift;
    }
    out
}
pub fn opacity(c: u32, a: u8) -> u32 {
    let mut out = 0;
    for shift in [0, 8, 16, 24] {
        out |= ((((c >> shift) & 255) * u32::from(a) + 127) / 255) << shift;
    }
    out
}
pub fn over(dst: u32, src: u32) -> u32 {
    let inv = 255 - (src & 255);
    let mut out = 0;
    for shift in [0, 8, 16, 24] {
        out |=
            (((src >> shift) & 255) + (((dst >> shift) & 255) * inv + 127) / 255).min(255) << shift;
    }
    out
}
fn sqrt(n: u128) -> u128 {
    if n == 0 {
        return 0;
    }
    let mut x = 1u128 << ((128 - n.leading_zeros()).div_ceil(2));
    loop {
        let y = (x + n / x) / 2;
        if y >= x {
            return x;
        }
        x = y;
    }
}
fn sample(p: &Paint, inverse: Transform, pos: Point, current: u32) -> Result<u32, Error> {
    let (t, stops, spread) = match p {
        Paint::Solid(c) => return Ok(c.resolve(current)),
        Paint::Linear {
            from,
            to,
            stops,
            spread,
            ..
        } => {
            let p = inverse.apply(pos)?;
            let dx = i128::from(to.x) - i128::from(from.x);
            let dy = i128::from(to.y) - i128::from(from.y);
            let den = dx * dx + dy * dy;
            let t = if den == 0 {
                65535
            } else {
                ((i128::from(p.x) - i128::from(from.x)) * dx
                    + (i128::from(p.y) - i128::from(from.y)) * dy)
                    * 65535
                    / den
            };
            (
                t.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
                stops,
                spread,
            )
        }
        Paint::Radial {
            center,
            focus,
            radius,
            stops,
            spread,
            ..
        } => {
            let p = inverse.apply(pos)?;
            let dx = i128::from(p.x) - i128::from(focus.x);
            let dy = i128::from(p.y) - i128::from(focus.y);
            let fx = i128::from(focus.x) - i128::from(center.x);
            let fy = i128::from(focus.y) - i128::from(center.y);
            let a = dx * dx + dy * dy;
            let b = fx * dx + fy * dy;
            let c = fx * fx + fy * fy - i128::from(*radius) * i128::from(*radius);
            let disc = b * b - a * c;
            let denom = if disc > 0 {
                -b + sqrt(disc as u128) as i128
            } else {
                0
            };
            let t = if a == 0 {
                0
            } else if denom <= 0 {
                65535
            } else {
                (a * 65535 / denom).clamp(i64::MIN as i128, i64::MAX as i128) as i64
            };
            (t, stops, spread)
        }
    };
    let t = match spread {
        Spread::Pad => t.clamp(0, 65535),
        Spread::Repeat => t.rem_euclid(65536),
        Spread::Reflect => {
            let r = t.rem_euclid(131070);
            if r > 65535 { 131070 - r } else { r }
        }
    } as u16;
    let end = stops.partition_point(|s| s.offset <= t);
    if end == 0 {
        return Ok(stops[0].color.resolve(current));
    }
    if end == stops.len() {
        return Ok(stops[end - 1].color.resolve(current));
    }
    let a = stops[end - 1];
    let b = stops[end];
    let f = if a.offset == b.offset {
        65535
    } else {
        u32::from(t - a.offset) * 65535 / u32::from(b.offset - a.offset)
    } as u16;
    Ok(animation::color(
        a.color.resolve(current),
        b.color.resolve(current),
        f,
    ))
}
