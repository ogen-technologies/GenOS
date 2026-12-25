//! Host-only strict SVG importer. Unsupported effects are errors, never silently lost.
mod geometry;
mod motion;
use crate::*;
use alloc::{
    format,
    string::{String, ToString},
    vec,
};
use roxmltree::Node;
use std::{collections::BTreeMap, str::FromStr};
use tiny_skia_path as sk;

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub error: Error,
    pub element: String,
    pub detail: String,
}
impl core::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {} ({:?})", self.element, self.detail, self.error)
    }
}
impl std::error::Error for Diagnostic {}
type Result<T> = core::result::Result<T, Diagnostic>;
fn err(n: Node<'_, '_>, e: Error, message: &str) -> Diagnostic {
    Diagnostic {
        error: e,
        element: format!(
            "{}{}",
            n.tag_name().name(),
            n.attribute("id")
                .map(|id| format!("#{id}"))
                .unwrap_or_default()
        ),
        detail: message.to_string(),
    }
}
fn invalid(n: Node<'_, '_>, message: &str) -> Diagnostic {
    err(n, Error::Invalid, message)
}
fn cap(n: Node<'_, '_>) -> Diagnostic {
    err(n, Error::Capacity, "vector resource budget exceeded")
}
pub fn compile(source: &str) -> Result<Document> {
    if source.len() > SOURCE_LIMIT {
        return Err(Diagnostic {
            error: Error::Capacity,
            element: "svg".into(),
            detail: "source exceeds 128 KiB".into(),
        });
    }
    let xml = roxmltree::Document::parse(source).map_err(|e| Diagnostic {
        error: Error::Invalid,
        element: "xml".into(),
        detail: e.to_string(),
    })?;
    let root = xml.root_element();
    if root.tag_name().name() != "svg" {
        return Err(invalid(root, "expected SVG root"));
    }
    let mut ids = BTreeMap::new();
    let mut nodes = 0;
    for n in root.descendants().filter(Node::is_element) {
        nodes += 1;
        if nodes > 4096 {
            return Err(cap(n));
        }
        validate_node(n)?;
        if let Some(id) = n.attribute("id")
            && (id.is_empty() || ids.insert(id, n).is_some())
        {
            return Err(invalid(n, "duplicate or empty id"));
        }
    }
    let view_box = if let Some(v) = root.attribute("viewBox") {
        let p = numbers(root, v)?;
        if p.len() != 4 || p[2] <= 0. || p[3] <= 0. {
            return Err(invalid(root, "invalid viewBox"));
        }
        [
            q(root, p[0])?,
            q(root, p[1])?,
            q(root, p[2])?,
            q(root, p[3])?,
        ]
    } else {
        [
            0,
            0,
            q(root, number(root, root.attribute("width").unwrap_or("24"))?)?,
            q(
                root,
                number(root, root.attribute("height").unwrap_or("24"))?,
            )?,
        ]
    };
    let aspect = aspect(root)?;
    let mut c = Compiler {
        ids,
        document: Document {
            view_box,
            aspect,
            commands: Vec::new(),
            paths: Vec::new(),
            tracks: Vec::new(),
        },
        references: Vec::new(),
    };
    c.element(root, &Style::default(), 0)?;
    c.document
        .validate()
        .map_err(|e| err(root, e, "invalid compiled resource"))?;
    encode(&c.document).map_err(|e| err(root, e, "compiled resource exceeds budget"))?;
    Ok(c.document)
}
fn aspect(n: Node<'_, '_>) -> Result<[u8; 3]> {
    let value = n
        .attribute("preserveAspectRatio")
        .unwrap_or("xMidYMid meet");
    let mut words = value.split_whitespace();
    let align = words
        .next()
        .ok_or_else(|| invalid(n, "empty aspect ratio"))?;
    let mode = match words.next().unwrap_or("meet") {
        "meet" => 0,
        "slice" => 1,
        _ => return Err(invalid(n, "invalid aspect mode")),
    };
    if words.next().is_some() {
        return Err(invalid(n, "invalid aspect ratio"));
    }
    if align == "none" {
        return Ok([2, 0, 0]);
    }
    let x = match align.get(..4) {
        Some("xMin") => 0,
        Some("xMid") => 1,
        Some("xMax") => 2,
        _ => return Err(invalid(n, "invalid horizontal alignment")),
    };
    let y = match align.get(4..) {
        Some("YMin") => 0,
        Some("YMid") => 1,
        Some("YMax") => 2,
        _ => return Err(invalid(n, "invalid vertical alignment")),
    };
    Ok([mode, x, y])
}
fn validate_node(n: Node<'_, '_>) -> Result<()> {
    let tag = n.tag_name().name();
    if tag == "svg" && n.parent_element().is_some() {
        return Err(err(
            n,
            Error::Unsupported,
            "nested SVG viewports are not supported",
        ));
    }
    if matches!(tag, "animate" | "animateTransform" | "set") {
        let parent = n
            .parent_element()
            .ok_or_else(|| invalid(n, "animation needs an owner"))?;
        if !graphic(parent.tag_name().name())
            || n.attribute("href").is_some()
            || n.attribute(("http://www.w3.org/1999/xlink", "href"))
                .is_some()
            || n.ancestors().any(|a| a.has_tag_name("clipPath"))
        {
            return Err(err(
                n,
                Error::Unsupported,
                "animation must target its graphical parent, outside a clipPath",
            ));
        }
    }
    if graphic(tag) && !matches!(tag, "svg" | "g") {
        for child in n.children().filter(Node::is_element) {
            if !matches!(
                child.tag_name().name(),
                "title" | "desc" | "animate" | "animateTransform" | "set"
            ) {
                return Err(err(
                    child,
                    Error::Unsupported,
                    "graphical children require a group",
                ));
            }
        }
    }
    if (tag == "svg" && (n.attribute("x").is_some() || n.attribute("y").is_some()))
        || (n.ancestors().any(|a| a.has_tag_name("clipPath")) && attr(n, "clip-path").is_some())
    {
        return Err(err(
            n,
            Error::Unsupported,
            "nested viewport or clip effects are not supported",
        ));
    }
    if !matches!(
        n.tag_name().name(),
        "svg"
            | "g"
            | "defs"
            | "title"
            | "desc"
            | "path"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "linearGradient"
            | "radialGradient"
            | "stop"
            | "clipPath"
            | "use"
            | "animate"
            | "animateTransform"
            | "set"
    ) {
        return Err(err(n, Error::Unsupported, "unsupported SVG element"));
    }
    if n.tag_name()
        .namespace()
        .is_some_and(|ns| ns != "http://www.w3.org/2000/svg")
    {
        return Err(err(n, Error::Unsupported, "foreign namespace"));
    }
    for a in n.attributes() {
        if a.namespace()
            .is_some_and(|ns| ns != "http://www.w3.org/1999/xlink" || a.name() != "href")
        {
            return Err(err(n, Error::Unsupported, "foreign attribute namespace"));
        }
        if !matches!(
            a.name(),
            "id" | "version"
                | "viewBox"
                | "width"
                | "height"
                | "preserveAspectRatio"
                | "fill"
                | "fill-rule"
                | "clip-rule"
                | "fill-opacity"
                | "stroke"
                | "stroke-width"
                | "stroke-opacity"
                | "stroke-linecap"
                | "stroke-linejoin"
                | "stroke-miterlimit"
                | "stroke-dasharray"
                | "stroke-dashoffset"
                | "opacity"
                | "color"
                | "transform"
                | "style"
                | "d"
                | "x"
                | "y"
                | "x1"
                | "y1"
                | "x2"
                | "y2"
                | "rx"
                | "ry"
                | "r"
                | "cx"
                | "cy"
                | "fx"
                | "fy"
                | "points"
                | "href"
                | "clip-path"
                | "clipPathUnits"
                | "gradientUnits"
                | "gradientTransform"
                | "spreadMethod"
                | "offset"
                | "stop-color"
                | "stop-opacity"
                | "attributeName"
                | "attributeType"
                | "type"
                | "values"
                | "from"
                | "to"
                | "begin"
                | "dur"
                | "repeatCount"
                | "calcMode"
                | "keyTimes"
                | "keySplines"
                | "additive"
                | "accumulate"
        ) {
            return Err(err(
                n,
                Error::Unsupported,
                &format!("unsupported attribute {}", a.name()),
            ));
        }
        if a.name() == "href" && !a.value().starts_with('#') {
            return Err(err(
                n,
                Error::Reference,
                "external references are forbidden",
            ));
        }
    }
    if let Some(style) = n.attribute("style") {
        for declaration in style.split(';').filter(|d| !d.trim().is_empty()) {
            let Some((key, value)) = declaration.split_once(':') else {
                return Err(invalid(n, "invalid style declaration"));
            };
            if !matches!(
                key.trim(),
                "fill"
                    | "fill-rule"
                    | "clip-rule"
                    | "fill-opacity"
                    | "stroke"
                    | "stroke-width"
                    | "stroke-opacity"
                    | "stroke-linecap"
                    | "stroke-linejoin"
                    | "stroke-miterlimit"
                    | "stroke-dasharray"
                    | "stroke-dashoffset"
                    | "opacity"
                    | "color"
                    | "clip-path"
                    | "stop-color"
                    | "stop-opacity"
            ) || value.contains("!important")
            {
                return Err(err(n, Error::Unsupported, "unsupported local style"));
            }
        }
    }
    Ok(())
}
fn graphic(tag: &str) -> bool {
    matches!(
        tag,
        "svg"
            | "g"
            | "path"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "use"
    )
}
fn attr<'a>(n: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    n.attribute("style")
        .and_then(|s| {
            s.split(';')
                .filter_map(|p| p.split_once(':'))
                .filter(|(k, _)| k.trim() == name)
                .map(|(_, v)| v.trim())
                .next_back()
        })
        .or_else(|| n.attribute(name))
}
fn number(n: Node<'_, '_>, s: &str) -> Result<f32> {
    let v = s
        .trim()
        .strip_suffix("px")
        .unwrap_or(s.trim())
        .parse::<f32>()
        .map_err(|_| invalid(n, "invalid number"))?;
    if !v.is_finite() || v.abs() > 8192. {
        return Err(invalid(n, "number outside supported range"));
    }
    Ok(v)
}
fn numbers(n: Node<'_, '_>, s: &str) -> Result<Vec<f32>> {
    svgtypes::NumberListParser::from(s)
        .map(|v| {
            let v = v.map_err(|_| invalid(n, "invalid number list"))?;
            if !v.is_finite() || v.abs() > 8192. {
                return Err(invalid(n, "number outside supported range"));
            }
            Ok(v as f32)
        })
        .collect()
}
fn q(n: Node<'_, '_>, v: f32) -> Result<i32> {
    if !v.is_finite() || v.abs() > 8192. {
        return Err(invalid(n, "coordinate outside supported range"));
    }
    Ok((v * 256.).round() as i32)
}
fn alpha(n: Node<'_, '_>, s: &str) -> Result<u8> {
    let v = if let Some(s) = s.trim().strip_suffix('%') {
        number(n, s)? / 100.
    } else {
        number(n, s)?
    };
    if !(0.0..=1.0).contains(&v) {
        return Err(invalid(n, "opacity outside 0..1"));
    }
    Ok((v * 255.).round() as u8)
}
fn color(n: Node<'_, '_>, s: &str) -> Result<Color> {
    if s == "currentColor" {
        return Ok(Color::Current);
    }
    let c = svgtypes::Color::from_str(s).map_err(|_| invalid(n, "invalid color"))?;
    Ok(Color::Rgba(u32::from_be_bytes([
        c.red, c.green, c.blue, c.alpha,
    ])))
}
fn transform(n: Node<'_, '_>, value: Option<&str>) -> Result<Transform> {
    let t = svgtypes::Transform::from_str(value.unwrap_or("matrix(1 0 0 1 0 0)"))
        .map_err(|_| invalid(n, "invalid transform"))?;
    let v = [t.a, t.b, t.c, t.d];
    if v.iter().any(|v| !v.is_finite() || v.abs() > 256.) {
        return Err(cap(n));
    }
    Ok(Transform([
        (t.a * 65536.).round() as i32,
        (t.b * 65536.).round() as i32,
        (t.c * 65536.).round() as i32,
        (t.d * 65536.).round() as i32,
        q(n, t.e as f32)?,
        q(n, t.f as f32)?,
    ]))
}

#[derive(Clone)]
struct Style {
    fill: String,
    stroke: String,
    fill_opacity: u8,
    stroke_opacity: u8,
    color: Color,
    rule: bool,
    stroke_style: sk::Stroke,
    dash: Vec<f32>,
    dash_offset: f32,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            fill: "black".into(),
            stroke: "none".into(),
            fill_opacity: 255,
            stroke_opacity: 255,
            color: Color::Current,
            rule: false,
            stroke_style: sk::Stroke::default(),
            dash: Vec::new(),
            dash_offset: 0.,
        }
    }
}
impl Style {
    fn derive(&self, n: Node<'_, '_>) -> Result<Self> {
        let mut s = self.clone();
        for (key, out) in [("fill", &mut s.fill), ("stroke", &mut s.stroke)] {
            if let Some(v) = attr(n, key)
                && v != "inherit"
            {
                *out = v.into();
            }
        }
        if let Some(v) = attr(n, "fill-opacity") {
            s.fill_opacity = alpha(n, v)?;
        }
        if let Some(v) = attr(n, "stroke-opacity") {
            s.stroke_opacity = alpha(n, v)?;
        }
        if let Some(v) = attr(n, "color") {
            s.color = color(n, v)?;
        }
        if let Some(v) = attr(n, "fill-rule").or_else(|| attr(n, "clip-rule")) {
            s.rule = match v {
                "nonzero" => false,
                "evenodd" => true,
                _ => return Err(invalid(n, "invalid fill rule")),
            };
        }
        if let Some(v) = attr(n, "stroke-width") {
            s.stroke_style.width = number(n, v)?;
            if s.stroke_style.width < 0. {
                return Err(invalid(n, "negative stroke width"));
            }
        }
        if let Some(v) = attr(n, "stroke-miterlimit") {
            s.stroke_style.miter_limit = number(n, v)?;
            if s.stroke_style.miter_limit < 1. {
                return Err(invalid(n, "invalid miter limit"));
            }
        }
        if let Some(v) = attr(n, "stroke-linecap") {
            s.stroke_style.line_cap = match v {
                "butt" => sk::LineCap::Butt,
                "round" => sk::LineCap::Round,
                "square" => sk::LineCap::Square,
                _ => return Err(invalid(n, "invalid line cap")),
            };
        }
        if let Some(v) = attr(n, "stroke-linejoin") {
            s.stroke_style.line_join = match v {
                "miter" => sk::LineJoin::Miter,
                "round" => sk::LineJoin::Round,
                "bevel" => sk::LineJoin::Bevel,
                _ => return Err(invalid(n, "invalid line join")),
            };
        }
        if let Some(v) = attr(n, "stroke-dasharray") {
            s.dash = if v == "none" {
                Vec::new()
            } else {
                let mut list = numbers(n, v)?;
                if list.is_empty() || list.len() > 64 || list.iter().any(|v| *v < 0.) {
                    return Err(invalid(n, "invalid dash array"));
                }
                if list.len() % 2 == 1 {
                    list.extend_from_within(..);
                }
                if list.iter().all(|v| *v == 0.) {
                    list.clear();
                }
                list
            };
        }
        if let Some(v) = attr(n, "stroke-dashoffset") {
            s.dash_offset = number(n, v)?;
        }
        s.stroke_style.dash = if s.dash.is_empty() {
            None
        } else {
            Some(
                sk::StrokeDash::new(s.dash.clone(), s.dash_offset)
                    .ok_or_else(|| invalid(n, "invalid dash array"))?,
            )
        };
        Ok(s)
    }
}
struct Compiler<'a> {
    ids: BTreeMap<&'a str, Node<'a, 'a>>,
    document: Document,
    references: Vec<&'a str>,
}
impl<'a> Compiler<'a> {
    fn path(&mut self, n: Node<'_, '_>, path: Path) -> Result<u16> {
        if self.document.paths.len() >= PATH_LIMIT
            || self
                .document
                .paths
                .iter()
                .map(|p| p.edges.len())
                .sum::<usize>()
                + path.edges.len()
                > EDGE_LIMIT
        {
            return Err(cap(n));
        }
        let id = self.document.paths.len() as u16;
        self.document.paths.push(path);
        Ok(id)
    }
    fn resolve(&self, n: Node<'_, '_>, id: &str) -> Result<Node<'a, 'a>> {
        self.ids
            .get(id)
            .copied()
            .ok_or_else(|| err(n, Error::Reference, "missing internal reference"))
    }
    fn element(&mut self, n: Node<'a, 'a>, parent: &Style, depth: usize) -> Result<()> {
        if depth >= DEPTH_LIMIT {
            return Err(cap(n));
        }
        let tag = n.tag_name().name();
        if matches!(
            tag,
            "defs" | "title" | "desc" | "linearGradient" | "radialGradient" | "clipPath"
        ) {
            return Ok(());
        }
        let style = parent.derive(n)?;
        let mut t = transform(n, n.attribute("transform"))?;
        if tag == "use" {
            let x = number(n, n.attribute("x").unwrap_or("0"))?;
            let y = number(n, n.attribute("y").unwrap_or("0"))?;
            t = t
                .then(Transform([ONE, 0, 0, ONE, q(n, x)?, q(n, y)?]))
                .map_err(|e| err(n, e, "use transform"))?;
        }
        let clip = attr(n, "clip-path")
            .filter(|v| *v != "none")
            .map(|value| self.clip(n, value))
            .transpose()?;
        let push = self.document.commands.len() as u16;
        self.document.commands.push(Command::Push {
            transform: t,
            opacity: alpha(n, attr(n, "opacity").unwrap_or("1"))?,
            clip,
        });
        let mut fills = Vec::new();
        if tag == "svg" || tag == "g" {
            for child in n
                .children()
                .filter(Node::is_element)
                .filter(|c| !matches!(c.tag_name().name(), "animate" | "animateTransform" | "set"))
            {
                self.element(child, &style, depth + 1)?;
            }
        } else if tag == "use" {
            let href = n
                .attribute("href")
                .or_else(|| n.attribute(("http://www.w3.org/1999/xlink", "href")))
                .ok_or_else(|| invalid(n, "use requires href"))?;
            let id = href
                .strip_prefix('#')
                .ok_or_else(|| err(n, Error::Reference, "external reference"))?;
            if self.references.contains(&id) {
                return Err(err(n, Error::Reference, "cyclic use"));
            }
            let target = self.resolve(n, id)?;
            if !graphic(target.tag_name().name()) || target.has_tag_name("svg") {
                return Err(err(
                    n,
                    Error::Unsupported,
                    "use must reference a shape or group",
                ));
            }
            self.references.push(id);
            self.element(target, &style, depth + 1)?;
            self.references.pop();
        } else {
            let path = geometry::shape(n)?;
            if let Some(path) = path {
                let bbox = path.bounds();
                if style.fill != "none" {
                    let geometry = geometry::flatten(n, &path, style.rule, false)?;
                    if !geometry.edges.is_empty() {
                        let index = self.path(n, geometry)?;
                        let paint = self.paint(n, &style.fill, bbox, style.color, 0)?;
                        let command = self.document.commands.len() as u16;
                        self.document.commands.push(Command::Fill {
                            path: index,
                            paint,
                            opacity: style.fill_opacity,
                        });
                        fills.push((command, false));
                    }
                }
                if style.stroke != "none" && style.stroke_style.width > 0. {
                    let outline = geometry::stroke(n, &path, &style.stroke_style, &style.dash)?;
                    let geometry = geometry::flatten(n, &outline, false, false)?;
                    let index = self.path(n, geometry)?;
                    let paint = self.paint(n, &style.stroke, bbox, style.color, 0)?;
                    let command = self.document.commands.len() as u16;
                    self.document.commands.push(Command::Fill {
                        path: index,
                        paint,
                        opacity: style.stroke_opacity,
                    });
                    fills.push((command, true));
                }
            }
        }
        for child in n
            .children()
            .filter(Node::is_element)
            .filter(|c| matches!(c.tag_name().name(), "animate" | "animateTransform" | "set"))
        {
            self.animation(n, child, push, &fills, &style)?;
        }
        self.document.commands.push(Command::Pop);
        if self.document.commands.len() > PATH_LIMIT * 3 {
            return Err(cap(n));
        }
        Ok(())
    }
    fn clip(&mut self, n: Node<'a, 'a>, value: &str) -> Result<u16> {
        let id = value
            .strip_prefix("url(#")
            .and_then(|v| v.strip_suffix(')'))
            .ok_or_else(|| err(n, Error::Reference, "clip must be an internal reference"))?;
        let clip = self.resolve(n, id)?;
        if clip.tag_name().name() != "clipPath" {
            return Err(invalid(n, "clip reference type"));
        }
        if clip
            .attribute("clipPathUnits")
            .is_some_and(|v| v != "userSpaceOnUse")
        {
            return Err(err(
                n,
                Error::Unsupported,
                "clipPath requires userSpaceOnUse",
            ));
        }
        if clip.children().filter(Node::is_element).count() != 1 {
            return Err(err(
                clip,
                Error::Unsupported,
                "use one compound path per clipPath; independent clip shapes require a union",
            ));
        }
        let t = transform(clip, clip.attribute("transform"))?;
        let mut edges = Vec::new();
        let mut rule = None;
        for child in clip.children().filter(Node::is_element) {
            let shape = geometry::shape(child)?.ok_or_else(|| invalid(child, "empty clip"))?;
            let child_rule = Style::default().derive(clip)?.derive(child)?.rule;
            if rule.is_some_and(|r| r != child_rule) {
                return Err(err(child, Error::Unsupported, "mixed clip rules"));
            }
            rule = Some(child_rule);
            let p = geometry::flatten(child, &shape, child_rule, false)?;
            let t = t
                .then(transform(child, child.attribute("transform"))?)
                .map_err(|e| err(child, e, "clip transform"))?;
            for e in p.edges {
                edges.push(Edge {
                    from: t.apply(e.from).map_err(|e| err(child, e, "clip bounds"))?,
                    to: t.apply(e.to).map_err(|e| err(child, e, "clip bounds"))?,
                });
            }
        }
        if edges.is_empty() {
            return Err(invalid(clip, "empty clip"));
        }
        self.path(
            clip,
            Path {
                edges,
                even_odd: rule.unwrap_or(false),
            },
        )
    }
    fn paint(
        &self,
        n: Node<'a, 'a>,
        value: &str,
        bbox: sk::Rect,
        current: Color,
        _depth: usize,
    ) -> Result<Paint> {
        match svgtypes::Paint::from_str(value).map_err(|_| invalid(n, "invalid paint"))? {
            svgtypes::Paint::Color(c) => Ok(Paint::Solid(Color::Rgba(u32::from_be_bytes([
                c.red, c.green, c.blue, c.alpha,
            ])))),
            svgtypes::Paint::CurrentColor => Ok(Paint::Solid(current)),
            svgtypes::Paint::FuncIRI(id, None) => self.gradient(n, id, bbox, current),
            _ => Err(err(n, Error::Unsupported, "unsupported paint expression")),
        }
    }
    fn gradient(&self, n: Node<'a, 'a>, id: &str, bbox: sk::Rect, current: Color) -> Result<Paint> {
        let g = self.resolve(n, id)?;
        let tag = g.tag_name().name();
        let mut chain = Vec::new();
        let mut cursor = g;
        loop {
            if !matches!(
                cursor.tag_name().name(),
                "linearGradient" | "radialGradient"
            ) {
                return Err(invalid(cursor, "gradient reference type"));
            }
            if chain.contains(&cursor) || chain.len() == DEPTH_LIMIT {
                return Err(err(cursor, Error::Reference, "gradient cycle/depth"));
            }
            chain.push(cursor);
            if let Some(href) = cursor
                .attribute("href")
                .or_else(|| cursor.attribute(("http://www.w3.org/1999/xlink", "href")))
            {
                cursor = self.resolve(
                    cursor,
                    href.strip_prefix('#')
                        .ok_or_else(|| invalid(cursor, "external gradient"))?,
                )?;
            } else {
                break;
            }
        }
        let attribute = |name| chain.iter().find_map(|g| g.attribute(name));
        let units = attribute("gradientUnits").unwrap_or("objectBoundingBox");
        let base = match units {
            "objectBoundingBox" => Transform([
                (bbox.width() * 65536.).round() as i32,
                0,
                0,
                (bbox.height() * 65536.).round() as i32,
                q(g, bbox.x())?,
                q(g, bbox.y())?,
            ]),
            "userSpaceOnUse" => Transform::IDENTITY,
            _ => return Err(invalid(g, "invalid gradient units")),
        };
        let t = base
            .then(transform(g, attribute("gradientTransform"))?)
            .map_err(|e| err(g, e, "gradient transform"))?;
        let spread = match attribute("spreadMethod").unwrap_or("pad") {
            "pad" => Spread::Pad,
            "repeat" => Spread::Repeat,
            "reflect" => Spread::Reflect,
            _ => return Err(invalid(g, "invalid gradient spread")),
        };
        let source = chain
            .iter()
            .find(|g| {
                g.children()
                    .any(|c| c.is_element() && c.tag_name().name() == "stop")
            })
            .ok_or_else(|| invalid(g, "gradient without stops"))?;
        let gradient_color = attr(*source, "color")
            .map(|v| color(*source, v))
            .transpose()?
            .unwrap_or(current);
        let mut stops = Vec::new();
        for stop in source.children().filter(Node::is_element) {
            if stop.tag_name().name() != "stop" {
                return Err(err(stop, Error::Unsupported, "gradient child"));
            }
            let raw = attr(stop, "offset").unwrap_or("0");
            let offset = if let Some(v) = raw.strip_suffix('%') {
                number(stop, v)? / 100.
            } else {
                number(stop, raw)?
            };
            if !(0.0..=1.0).contains(&offset) {
                return Err(invalid(stop, "invalid stop offset"));
            }
            let mut c = color(stop, attr(stop, "stop-color").unwrap_or("black"))?;
            if c == Color::Current {
                c = attr(stop, "color")
                    .map(|v| color(stop, v))
                    .transpose()?
                    .unwrap_or(gradient_color);
            }
            let a = alpha(stop, attr(stop, "stop-opacity").unwrap_or("1"))?;
            if let Color::Rgba(v) = c {
                c = Color::Rgba((v & !255) | ((v & 255) * u32::from(a) / 255));
            } else if a != 255 {
                return Err(err(
                    stop,
                    Error::Unsupported,
                    "currentColor stop opacity needs an explicit color",
                ));
            }
            let offset = (offset * 65535.).round() as u16;
            let offset = stops.last().map_or(offset, |s: &Stop| offset.max(s.offset));
            stops.push(Stop { offset, color: c });
            if stops.len() > STOP_LIMIT {
                return Err(cap(stop));
            }
        }
        let coord = |name, default, axis: usize| -> Result<i32> {
            let raw = attribute(name).unwrap_or(default);
            let value = if let Some(v) = raw.strip_suffix('%') {
                let ratio = number(g, v)? / 100.;
                if units == "objectBoundingBox" {
                    ratio
                } else {
                    let b = self.document.view_box;
                    b[axis] as f32 / 256. + ratio * b[axis + 2] as f32 / 256.
                }
            } else {
                number(g, raw)?
            };
            q(g, value)
        };
        if tag == "linearGradient" {
            let from = Point::new(coord("x1", "0%", 0)?, coord("y1", "0%", 1)?);
            let to = Point::new(coord("x2", "100%", 0)?, coord("y2", "0%", 1)?);
            if from == to {
                return Ok(Paint::Solid(
                    stops
                        .last()
                        .ok_or_else(|| invalid(g, "empty gradient"))?
                        .color,
                ));
            }
            Ok(Paint::Linear {
                from,
                to,
                transform: t,
                stops,
                spread,
            })
        } else {
            let center = Point::new(coord("cx", "50%", 0)?, coord("cy", "50%", 1)?);
            let mut focus = Point::new(
                if attribute("fx").is_some() {
                    coord("fx", "50%", 0)?
                } else {
                    center.x
                },
                if attribute("fy").is_some() {
                    coord("fy", "50%", 1)?
                } else {
                    center.y
                },
            );
            let raw = attribute("r").unwrap_or("50%");
            let radius = if let Some(v) = raw.strip_suffix('%') {
                let ratio = number(g, v)? / 100.;
                if units == "objectBoundingBox" {
                    ratio
                } else {
                    let b = self.document.view_box;
                    ratio * ((b[2] as f64).powi(2) + (b[3] as f64).powi(2)).sqrt() as f32
                        / (256. * 2f32.sqrt())
                }
            } else {
                number(g, raw)?
            };
            let radius = q(g, radius)?;
            if radius <= 0 {
                return Err(invalid(g, "nonpositive gradient radius"));
            }
            let dx = f64::from(focus.x - center.x);
            let dy = f64::from(focus.y - center.y);
            let length = (dx * dx + dy * dy).sqrt();
            if length >= f64::from(radius) {
                let scale = f64::from(radius.saturating_sub(1)) / length;
                focus = Point::new(
                    center.x + (dx * scale).round() as i32,
                    center.y + (dy * scale).round() as i32,
                );
            }
            Ok(Paint::Radial {
                center,
                focus,
                radius,
                transform: t,
                stops,
                spread,
            })
        }
    }
}
