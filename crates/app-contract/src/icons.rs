//! Small, inert SVG profile compiled once on import. Rendering sees bounded
//! line segments only: no XML, URLs, CSS, scripts, fonts, filters or allocation.
use crate::AppError;
use alloc::{string::String, vec::Vec};
pub const SOURCE_BYTES: usize = 1536;
pub const SEGMENTS: usize = 96;
pub const CURRENT_COLOR: u32 = u32::MAX;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Segment {
    pub from: (i32, i32),
    pub to: (i32, i32),
    pub width: u16,
    pub color: u32,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SvgIcon {
    source: String,
    segments: Vec<Segment>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IconVariants {
    pub dark: SvgIcon,
    pub light: SvgIcon,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColorScheme {
    #[default]
    Dark,
    Light,
}
impl IconVariants {
    pub fn for_scheme(&self, scheme: ColorScheme) -> &SvgIcon {
        self.for_dark(scheme == ColorScheme::Dark)
    }
    pub fn for_dark(&self, dark: bool) -> &SvgIcon {
        if dark { &self.dark } else { &self.light }
    }
}
fn invalid<T>() -> Result<T, AppError> {
    Err(AppError::Invalid)
}
fn attrs(mut input: &str) -> Result<Vec<(&str, &str)>, AppError> {
    let mut out = Vec::new();
    loop {
        input = input.trim();
        if input.is_empty() {
            return Ok(out);
        }
        if out.len() >= 10 {
            return invalid();
        }
        let end = input.find('=').ok_or(AppError::Invalid)?;
        let key = input[..end].trim();
        input = input[end + 1..].trim_start();
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
            || out.iter().any(|(k, _)| *k == key)
        {
            return invalid();
        }
        let quote = *input.as_bytes().first().ok_or(AppError::Invalid)?;
        if !matches!(quote, b'\'' | b'"') {
            return invalid();
        }
        input = &input[1..];
        let end = input.find(quote as char).ok_or(AppError::Invalid)?;
        out.push((key, &input[..end]));
        input = &input[end + 1..];
    }
}
fn number(token: &str) -> Result<i32, AppError> {
    let (whole, fraction) = token.split_once('.').unwrap_or((token, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > 3
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return invalid();
    }
    let whole = whole.parse::<i32>().map_err(|_| AppError::Invalid)?;
    if whole > 24 {
        return invalid();
    }
    let part = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<i32>().map_err(|_| AppError::Invalid)? * 256
            / 10i32.pow(fraction.len() as u32)
    };
    let value = whole * 256 + part;
    if value > 24 * 256 {
        return invalid();
    }
    Ok(value)
}
fn style(
    attributes: &[(&str, &str)],
    mut color: u32,
    mut width: u16,
) -> Result<(u32, u16), AppError> {
    for &(key, value) in attributes {
        match key {
            "stroke" => {
                color = if value == "currentColor" {
                    CURRENT_COLOR
                } else {
                    if value.len() != 7 || !value.starts_with('#') {
                        return invalid();
                    }
                    u32::from_str_radix(&value[1..], 16).map_err(|_| AppError::Invalid)?
                };
            }
            "stroke-width" => {
                let v = number(value)?;
                if !(128..=1024).contains(&v) {
                    return invalid();
                }
                width = v as u16;
            }
            "fill" if value == "none" => {}
            "stroke-linecap" | "stroke-linejoin" if value == "round" => {}
            "d" | "viewBox" | "xmlns" => {}
            _ => return invalid(),
        }
    }
    Ok((color, width))
}
struct Path<'a> {
    rest: &'a str,
}
impl Path<'_> {
    fn trim(&mut self) {
        self.rest = self
            .rest
            .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    }
    fn value(&mut self) -> Result<i32, AppError> {
        self.trim();
        let n = self
            .rest
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        if n == 0 {
            return invalid();
        }
        let v = number(&self.rest[..n])?;
        self.rest = &self.rest[n..];
        Ok(v)
    }
    fn point(&mut self) -> Result<(i32, i32), AppError> {
        Ok((self.value()?, self.value()?))
    }
}
impl SvgIcon {
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }
    pub fn parse(input: &str) -> Result<Self, AppError> {
        if input.len() > SOURCE_BYTES
            || !input.is_ascii()
            || input
                .bytes()
                .any(|b| b == b'&' || b == 0 || (b.is_ascii_control() && !b.is_ascii_whitespace()))
        {
            return invalid();
        }
        let body = input
            .trim()
            .strip_prefix("<svg ")
            .ok_or(AppError::Invalid)?;
        let end = body.find('>').ok_or(AppError::Invalid)?;
        let root = attrs(&body[..end])?;
        if !root.contains(&("viewBox", "0 0 24 24"))
            || root
                .iter()
                .any(|(k, v)| *k == "d" || (*k == "xmlns" && *v != "http://www.w3.org/2000/svg"))
        {
            return invalid();
        }
        let (root_color, root_width) = style(&root, CURRENT_COLOR, 384)?;
        let mut body = body[end + 1..]
            .trim()
            .strip_suffix("</svg>")
            .ok_or(AppError::Invalid)?
            .trim();
        let mut result = Self {
            source: String::from(input),
            segments: Vec::new(),
        };
        while !body.is_empty() {
            body = body.strip_prefix("<path ").ok_or(AppError::Invalid)?;
            let end = body.find("/>").ok_or(AppError::Invalid)?;
            let attributes = attrs(&body[..end])?;
            if attributes
                .iter()
                .any(|(k, _)| matches!(*k, "viewBox" | "xmlns"))
            {
                return invalid();
            }
            let (color, width) = style(&attributes, root_color, root_width)?;
            let data = attributes
                .iter()
                .find(|(k, _)| *k == "d")
                .ok_or(AppError::Invalid)?
                .1;
            result.path(data, color, width)?;
            body = body[end + 2..].trim();
        }
        if result.segments.is_empty() {
            return invalid();
        }
        Ok(result)
    }
    fn segment(
        &mut self,
        from: (i32, i32),
        to: (i32, i32),
        width: u16,
        color: u32,
    ) -> Result<(), AppError> {
        if self.segments.len() == SEGMENTS {
            return Err(AppError::Capacity);
        }
        if self.segments.len() == self.segments.capacity() {
            let extra = self
                .segments
                .len()
                .max(4)
                .min(SEGMENTS - self.segments.len());
            self.segments.reserve_exact(extra);
        }
        self.segments.push(Segment {
            from,
            to,
            width,
            color,
        });
        Ok(())
    }
    fn path(&mut self, data: &str, color: u32, width: u16) -> Result<(), AppError> {
        let mut p = Path { rest: data };
        let mut current = None;
        let mut start = (0, 0);
        let mut command = b' ';
        loop {
            p.trim();
            if p.rest.is_empty() {
                break;
            }
            if p.rest.as_bytes()[0].is_ascii_alphabetic() {
                command = p.rest.as_bytes()[0];
                p.rest = &p.rest[1..];
            }
            if command == b'M' {
                let point = p.point()?;
                current = Some(point);
                start = point;
                command = b'L';
                continue;
            }
            let from = current.ok_or(AppError::Invalid)?;
            let to = match command {
                b'L' => p.point()?,
                b'H' => (p.value()?, from.1),
                b'V' => (from.0, p.value()?),
                b'Z' => {
                    command = b' ';
                    start
                }
                b'C' | b'Q' => {
                    let a = p.point()?;
                    let b = p.point()?;
                    let end = if command == b'C' { p.point()? } else { b };
                    let mut last = from;
                    for t in 1..=8 {
                        let u = 8 - t;
                        let axis = |f: i32, a: i32, b: i32, e: i32| {
                            if command == b'C' {
                                (f * u * u * u
                                    + 3 * a * u * u * t
                                    + 3 * b * u * t * t
                                    + e * t * t * t)
                                    / 512
                            } else {
                                (f * u * u + 2 * a * u * t + e * t * t) / 64
                            }
                        };
                        let next = (axis(from.0, a.0, b.0, end.0), axis(from.1, a.1, b.1, end.1));
                        self.segment(last, next, width, color)?;
                        last = next;
                    }
                    current = Some(end);
                    continue;
                }
                _ => return invalid(),
            };
            self.segment(from, to, width, color)?;
            current = Some(to);
        }
        Ok(())
    }
}
