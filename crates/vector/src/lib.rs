//! Bounded, prepared vector resources. XML is a host compiler concern.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
#[cfg(feature = "compiler")]
extern crate std;

pub mod animation;
pub mod atlas;
pub mod cache;
#[cfg(feature = "compiler")]
pub mod compiler;
mod format;
pub mod raster;
pub mod resource;
use alloc::vec::Vec;
pub use format::{decode, encode};

pub const SOURCE_LIMIT: usize = 128 * 1024;
pub const COMPILED_LIMIT: usize = 256 * 1024;
pub const RESOURCE_LIMIT: usize = 1024 * 1024;
pub const PATH_LIMIT: usize = 256;
pub const EDGE_LIMIT: usize = 4096;
pub const TRACK_LIMIT: usize = 16;
pub const KEY_LIMIT: usize = 64;
pub const DEPTH_LIMIT: usize = 8;
pub const STOP_LIMIT: usize = 16;
pub const COORD_LIMIT: i32 = 8192 * 256;
pub const ONE: i32 = 65536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Capacity,
    Unsupported,
    Reference,
    Topology,
}

/// Q8 source coordinates, deliberately separate from screen coordinates.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Edge {
    pub from: Point,
    pub to: Point,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Path {
    pub edges: Vec<Edge>,
    pub even_odd: bool,
}

/// Affine Q16 matrix, with translations expressed in Q8 coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Transform(pub [i32; 6]);
impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}
impl Transform {
    pub const IDENTITY: Self = Self([ONE, 0, 0, ONE, 0, 0]);
    pub fn apply(self, p: Point) -> Result<Point, Error> {
        let [a, b, c, d, e, f] = self.0;
        let x = (i128::from(a) * i128::from(p.x) + i128::from(c) * i128::from(p.y))
            / i128::from(ONE)
            + i128::from(e);
        let y = (i128::from(b) * i128::from(p.x) + i128::from(d) * i128::from(p.y))
            / i128::from(ONE)
            + i128::from(f);
        Ok(Point::new(
            i32::try_from(x).map_err(|_| Error::Capacity)?,
            i32::try_from(y).map_err(|_| Error::Capacity)?,
        ))
    }
    pub fn then(self, child: Self) -> Result<Self, Error> {
        let a = self.0;
        let b = child.0;
        let term = |i, j, k, l| {
            i32::try_from(
                (i128::from(a[i]) * i128::from(b[j]) + i128::from(a[k]) * i128::from(b[l]))
                    / i128::from(ONE),
            )
            .map_err(|_| Error::Capacity)
        };
        let t = self.apply(Point::new(b[4], b[5]))?;
        Ok(Self([
            term(0, 0, 2, 1)?,
            term(1, 0, 3, 1)?,
            term(0, 2, 2, 3)?,
            term(1, 2, 3, 3)?,
            t.x,
            t.y,
        ]))
    }
    pub fn inverse(self) -> Result<Self, Error> {
        let [a, b, c, d, e, f] = self.0;
        let det = i128::from(a) * i128::from(d) - i128::from(b) * i128::from(c);
        if det == 0 {
            return Err(Error::Invalid);
        }
        let v = |n: i32| {
            i32::try_from(i128::from(n) * i128::from(ONE) * i128::from(ONE) / det)
                .map_err(|_| Error::Capacity)
        };
        let mut inv = Self([
            v(d)?,
            v(b.checked_neg().ok_or(Error::Invalid)?)?,
            v(c.checked_neg().ok_or(Error::Invalid)?)?,
            v(a)?,
            0,
            0,
        ]);
        let t = inv.apply(Point::new(
            e.checked_neg().ok_or(Error::Invalid)?,
            f.checked_neg().ok_or(Error::Invalid)?,
        ))?;
        inv.0[4] = t.x;
        inv.0[5] = t.y;
        Ok(inv)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Color {
    Rgba(u32),
    Current,
}
impl Color {
    pub fn resolve(self, current: u32) -> u32 {
        match self {
            Self::Rgba(v) => v,
            Self::Current => current,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stop {
    pub offset: u16,
    pub color: Color,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Spread {
    Pad,
    Repeat,
    Reflect,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Paint {
    Solid(Color),
    Linear {
        from: Point,
        to: Point,
        transform: Transform,
        stops: Vec<Stop>,
        spread: Spread,
    },
    Radial {
        center: Point,
        focus: Point,
        radius: i32,
        transform: Transform,
        stops: Vec<Stop>,
        spread: Spread,
    },
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Push {
        transform: Transform,
        opacity: u8,
        clip: Option<u16>,
    },
    Fill {
        path: u16,
        paint: Paint,
        opacity: u8,
    },
    Pop,
}

/// Construct with `decode` or the host compiler before exposing to rendering.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Document {
    pub(crate) view_box: [i32; 4],
    pub(crate) aspect: [u8; 3],
    pub(crate) commands: Vec<Command>,
    pub(crate) paths: Vec<Path>,
    pub(crate) tracks: Vec<animation::Track>,
}
impl Document {
    pub fn memory_bytes(&self) -> usize {
        use core::mem::size_of;
        size_of::<Self>()
            + self.commands.capacity() * size_of::<Command>()
            + self.paths.capacity() * size_of::<Path>()
            + self.tracks.capacity() * size_of::<animation::Track>()
            + self
                .paths
                .iter()
                .map(|p| p.edges.capacity() * size_of::<Edge>())
                .sum::<usize>()
            + self
                .commands
                .iter()
                .map(|c| match c {
                    Command::Fill {
                        paint: Paint::Linear { stops, .. } | Paint::Radial { stops, .. },
                        ..
                    } => stops.capacity() * size_of::<Stop>(),
                    _ => 0,
                })
                .sum::<usize>()
            + self
                .tracks
                .iter()
                .map(|t| {
                    t.keys.capacity() * size_of::<animation::Key>()
                        + t.keys
                            .iter()
                            .map(|k| match &k.value {
                                animation::Value::Path(p) => p.capacity() * size_of::<Edge>(),
                                _ => 0,
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
    pub fn view_box(&self) -> [i32; 4] {
        self.view_box
    }
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }
    pub fn paths(&self) -> &[Path] {
        &self.paths
    }
    pub fn tracks(&self) -> &[animation::Track] {
        &self.tracks
    }
    pub fn animated(&self) -> bool {
        !self.tracks.is_empty()
    }
    pub fn validate(&self) -> Result<(), Error> {
        let [x, y, w, h] = self.view_box;
        if self.aspect.iter().any(|v| *v > 2) {
            return Err(Error::Invalid);
        }
        if w <= 0
            || h <= 0
            || [x, y, w, h]
                .iter()
                .any(|v| v.unsigned_abs() > COORD_LIMIT as u32)
        {
            return Err(Error::Invalid);
        }
        if self.paths.len() > PATH_LIMIT
            || self.commands.len() > PATH_LIMIT * 3
            || self.tracks.len() > TRACK_LIMIT
        {
            return Err(Error::Capacity);
        }
        let mut edges = 0;
        for path in &self.paths {
            edges += path.edges.len();
            if path.edges.is_empty() || edges > EDGE_LIMIT {
                return Err(Error::Capacity);
            }
            for edge in &path.edges {
                for p in [edge.from, edge.to] {
                    if p.x.unsigned_abs() > COORD_LIMIT as u32
                        || p.y.unsigned_abs() > COORD_LIMIT as u32
                    {
                        return Err(Error::Invalid);
                    }
                }
            }
        }
        let mut depth = 0;
        let mut prepared_edges = 0;
        for command in &self.commands {
            match command {
                Command::Push {
                    transform, clip, ..
                } => {
                    depth += 1;
                    if depth > DEPTH_LIMIT {
                        return Err(Error::Capacity);
                    }
                    validate_transform(*transform)?;
                    if clip.is_some_and(|p| usize::from(p) >= self.paths.len()) {
                        return Err(Error::Reference);
                    }
                    if let Some(p) = clip {
                        prepared_edges += self.paths[usize::from(*p)].edges.len();
                    }
                }
                Command::Pop => {
                    if depth == 0 {
                        return Err(Error::Invalid);
                    }
                    depth -= 1;
                }
                Command::Fill { path, paint, .. } => {
                    if usize::from(*path) >= self.paths.len() {
                        return Err(Error::Reference);
                    }
                    validate_paint(paint)?;
                    prepared_edges += self.paths[usize::from(*path)].edges.len();
                }
            }
            if prepared_edges > EDGE_LIMIT {
                return Err(Error::Capacity);
            }
        }
        if depth != 0 {
            return Err(Error::Invalid);
        }
        for (i, track) in self.tracks.iter().enumerate() {
            track.validate(self)?;
            if self.tracks[..i]
                .iter()
                .any(|t| t.target == track.target && t.property.conflicts(track.property))
            {
                return Err(Error::Invalid);
            }
        }
        Ok(())
    }
}
fn validate_transform(t: Transform) -> Result<(), Error> {
    if t.0[..4]
        .iter()
        .any(|v| v.unsigned_abs() > 8192 * ONE as u32)
        || t.0[4..]
            .iter()
            .any(|v| v.unsigned_abs() > COORD_LIMIT as u32)
    {
        Err(Error::Invalid)
    } else {
        Ok(())
    }
}
fn validate_paint(p: &Paint) -> Result<(), Error> {
    let (stops, t) = match p {
        Paint::Solid(_) => return Ok(()),
        Paint::Linear {
            from,
            to,
            transform,
            stops,
            ..
        } => {
            if from == to {
                return Err(Error::Invalid);
            }
            (stops, transform)
        }
        Paint::Radial {
            radius,
            transform,
            stops,
            ..
        } => {
            if *radius <= 0 || *radius > COORD_LIMIT {
                return Err(Error::Invalid);
            }
            (stops, transform)
        }
    };
    let points = match p {
        Paint::Linear { from, to, .. } => [*from, *to],
        Paint::Radial { center, focus, .. } => [*center, *focus],
        _ => unreachable!(),
    };
    if points
        .iter()
        .any(|p| p.x.unsigned_abs() > COORD_LIMIT as u32 || p.y.unsigned_abs() > COORD_LIMIT as u32)
    {
        return Err(Error::Invalid);
    }
    validate_transform(*t)?;
    t.inverse()?;
    if stops.is_empty()
        || stops.len() > STOP_LIMIT
        || stops.windows(2).any(|s| s[0].offset > s[1].offset)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
