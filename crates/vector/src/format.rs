//! Canonical little-endian OGV2. Lengths are checked before any allocation.
use crate::{animation::*, *};
const MAGIC: &[u8; 8] = b"OGV2\0\0\0\0";
struct Writer(Vec<u8>);
impl Writer {
    fn byte(&mut self, n: u8) {
        self.0.push(n);
    }
    fn word(&mut self, n: u16) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn int(&mut self, n: i32) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn point(&mut self, p: Point) {
        self.int(p.x);
        self.int(p.y);
    }
    fn transform(&mut self, t: Transform) {
        for n in t.0 {
            self.int(n);
        }
    }
    fn color(&mut self, c: Color) {
        match c {
            Color::Current => {
                self.byte(1);
                self.int(0);
            }
            Color::Rgba(v) => {
                self.byte(0);
                self.int(v as i32);
            }
        }
    }
    fn edges(&mut self, edges: &[Edge]) {
        self.word(edges.len() as u16);
        for e in edges {
            self.point(e.from);
            self.point(e.to);
        }
    }
    fn paint(&mut self, p: &Paint) {
        let (t, stops, spread) = match p {
            Paint::Solid(c) => {
                self.byte(0);
                self.color(*c);
                return;
            }
            Paint::Linear {
                from,
                to,
                transform,
                stops,
                spread,
            } => {
                self.byte(1);
                self.point(*from);
                self.point(*to);
                (transform, stops, spread)
            }
            Paint::Radial {
                center,
                focus,
                radius,
                transform,
                stops,
                spread,
            } => {
                self.byte(2);
                self.point(*center);
                self.point(*focus);
                self.int(*radius);
                (transform, stops, spread)
            }
        };
        self.transform(*t);
        self.byte(match spread {
            Spread::Pad => 0,
            Spread::Repeat => 1,
            Spread::Reflect => 2,
        });
        self.byte(stops.len() as u8);
        for s in stops {
            self.word(s.offset);
            self.color(s.color);
        }
    }
}
pub fn encode(d: &Document) -> Result<Vec<u8>, Error> {
    d.validate()?;
    let mut w = Writer(Vec::new());
    w.0.extend_from_slice(MAGIC);
    for n in d.view_box {
        w.int(n);
    }
    for n in d.aspect {
        w.byte(n);
    }
    w.word(d.paths.len() as u16);
    w.word(d.commands.len() as u16);
    w.word(d.tracks.len() as u16);
    for p in &d.paths {
        w.byte(u8::from(p.even_odd));
        w.edges(&p.edges);
    }
    for c in &d.commands {
        match c {
            Command::Pop => w.byte(0),
            Command::Push {
                transform,
                opacity,
                clip,
            } => {
                w.byte(1);
                w.transform(*transform);
                w.byte(*opacity);
                w.word(clip.unwrap_or(u16::MAX));
            }
            Command::Fill {
                path,
                paint,
                opacity,
            } => {
                w.byte(2);
                w.word(*path);
                w.byte(*opacity);
                w.paint(paint);
            }
        }
    }
    for t in &d.tracks {
        w.word(t.target);
        w.byte(t.property as u8);
        w.int(t.begin_ms as i32);
        w.int(t.duration_ms as i32);
        w.word(t.repeat);
        w.byte(u8::from(t.freeze));
        w.byte(t.mode as u8);
        w.byte(t.keys.len() as u8);
        for k in &t.keys {
            w.word(k.time);
            for n in k.spline {
                w.word(n);
            }
            match &k.value {
                Value::Transform(v) => w.transform(*v),
                Value::Scalar(v) => w.int(*v),
                Value::Color(v) => w.int(*v as i32),
                Value::Path(v) => w.edges(v),
                Value::Rotation(v) => {
                    for n in v {
                        w.int(*n)
                    }
                }
            }
        }
    }
    if w.0.len() > COMPILED_LIMIT {
        return Err(Error::Capacity);
    }
    Ok(w.0)
}
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(n).ok_or(Error::Invalid)?;
        let s = self.bytes.get(self.at..end).ok_or(Error::Invalid)?;
        self.at = end;
        Ok(s)
    }
    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn word(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().map_err(|_| Error::Invalid)?,
        ))
    }
    fn int(&mut self) -> Result<i32, Error> {
        Ok(i32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| Error::Invalid)?,
        ))
    }
    fn point(&mut self) -> Result<Point, Error> {
        Ok(Point::new(self.int()?, self.int()?))
    }
    fn transform(&mut self) -> Result<Transform, Error> {
        let mut t = [0; 6];
        for n in &mut t {
            *n = self.int()?;
        }
        Ok(Transform(t))
    }
    fn boolean(&mut self) -> Result<bool, Error> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Invalid),
        }
    }
    fn count(&mut self, limit: usize, min: usize) -> Result<usize, Error> {
        let n = usize::from(self.word()?);
        if n > limit
            || n.checked_mul(min)
                .is_none_or(|n| n > self.bytes.len() - self.at)
        {
            return Err(Error::Capacity);
        }
        Ok(n)
    }
    fn color(&mut self) -> Result<Color, Error> {
        let flag = self.boolean()?;
        let v = self.int()? as u32;
        if flag && v != 0 {
            return Err(Error::Invalid);
        }
        Ok(if flag { Color::Current } else { Color::Rgba(v) })
    }
    fn edges(&mut self) -> Result<Vec<Edge>, Error> {
        let n = self.count(EDGE_LIMIT, 16)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(Edge {
                from: self.point()?,
                to: self.point()?,
            });
        }
        Ok(out)
    }
    fn paint(&mut self) -> Result<Paint, Error> {
        let tag = self.byte()?;
        if tag == 0 {
            return Ok(Paint::Solid(self.color()?));
        }
        if tag > 2 {
            return Err(Error::Invalid);
        }
        let a = self.point()?;
        let b = self.point()?;
        let r = if tag == 2 { self.int()? } else { 0 };
        let transform = self.transform()?;
        let spread = match self.byte()? {
            0 => Spread::Pad,
            1 => Spread::Repeat,
            2 => Spread::Reflect,
            _ => return Err(Error::Invalid),
        };
        let n = usize::from(self.byte()?);
        if n == 0 || n > STOP_LIMIT {
            return Err(Error::Capacity);
        }
        let mut stops = Vec::with_capacity(n);
        for _ in 0..n {
            stops.push(Stop {
                offset: self.word()?,
                color: self.color()?,
            });
        }
        Ok(if tag == 1 {
            Paint::Linear {
                from: a,
                to: b,
                transform,
                stops,
                spread,
            }
        } else {
            Paint::Radial {
                center: a,
                focus: b,
                radius: r,
                transform,
                stops,
                spread,
            }
        })
    }
}
pub fn decode(bytes: &[u8]) -> Result<Document, Error> {
    if bytes.len() > COMPILED_LIMIT {
        return Err(Error::Capacity);
    }
    let mut r = Reader { bytes, at: 0 };
    if r.take(8)? != MAGIC {
        return Err(Error::Invalid);
    }
    let view_box = [r.int()?, r.int()?, r.int()?, r.int()?];
    let aspect = [r.byte()?, r.byte()?, r.byte()?];
    let paths = r.count(PATH_LIMIT, 3)?;
    let commands = r.count(PATH_LIMIT * 3, 1)?;
    let tracks = r.count(TRACK_LIMIT, 16)?;
    let mut d = Document {
        view_box,
        aspect,
        paths: Vec::with_capacity(paths),
        commands: Vec::with_capacity(commands),
        tracks: Vec::with_capacity(tracks),
    };
    let mut total = 0;
    for _ in 0..paths {
        let even_odd = r.boolean()?;
        let edges = r.edges()?;
        total += edges.len();
        if total > EDGE_LIMIT {
            return Err(Error::Capacity);
        }
        d.paths.push(Path { edges, even_odd });
    }
    for _ in 0..commands {
        d.commands.push(match r.byte()? {
            0 => Command::Pop,
            1 => {
                let transform = r.transform()?;
                let opacity = r.byte()?;
                let clip = r.word()?;
                Command::Push {
                    transform,
                    opacity,
                    clip: if clip == u16::MAX { None } else { Some(clip) },
                }
            }
            2 => {
                let path = r.word()?;
                let opacity = r.byte()?;
                Command::Fill {
                    path,
                    paint: r.paint()?,
                    opacity,
                }
            }
            _ => return Err(Error::Invalid),
        });
    }
    for _ in 0..tracks {
        let target = r.word()?;
        let property = match r.byte()? {
            0 => Property::Transform,
            1 => Property::Opacity,
            2 => Property::Fill,
            3 => Property::Path,
            4 => Property::Rotation,
            _ => return Err(Error::Invalid),
        };
        let begin_ms = r.int()? as u32;
        let duration_ms = r.int()? as u32;
        let repeat = r.word()?;
        let freeze = r.boolean()?;
        let mode = match r.byte()? {
            0 => CalcMode::Linear,
            1 => CalcMode::Discrete,
            2 => CalcMode::Spline,
            _ => return Err(Error::Invalid),
        };
        let n = usize::from(r.byte()?);
        if n == 0 || n > KEY_LIMIT {
            return Err(Error::Capacity);
        }
        let mut keys = Vec::with_capacity(n);
        for _ in 0..n {
            let time = r.word()?;
            let spline = [r.word()?, r.word()?, r.word()?, r.word()?];
            let value = match property {
                Property::Transform => Value::Transform(r.transform()?),
                Property::Opacity => Value::Scalar(r.int()?),
                Property::Fill => Value::Color(r.int()? as u32),
                Property::Path => Value::Path(r.edges()?),
                Property::Rotation => Value::Rotation([r.int()?, r.int()?, r.int()?]),
            };
            keys.push(Key {
                time,
                spline,
                value,
            });
        }
        d.tracks.push(Track {
            target,
            property,
            begin_ms,
            duration_ms,
            repeat,
            freeze,
            mode,
            keys,
        });
    }
    if r.at != bytes.len() {
        return Err(Error::Invalid);
    }
    d.validate()?;
    Ok(d)
}
