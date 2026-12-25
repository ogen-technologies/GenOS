use super::*;
pub(super) fn stroke(
    n: Node<'_, '_>,
    path: &sk::Path,
    style: &sk::Stroke,
    dash: &[f32],
) -> Result<sk::Path> {
    // tiny-skia-path's stroker does not apply Stroke::dash. Dashing is a
    // separate geometry operation and must precede cap/join expansion.
    let dashed;
    let path = if let Some(pattern) = &style.dash {
        let mut length = 0f64;
        let mut contours = 0;
        let mut cursor = sk::Point::from_xy(0., 0.);
        let mut start = cursor;
        let distance = |a: sk::Point, b: sk::Point| {
            f64::from((a.x - b.x).abs()) + f64::from((a.y - b.y).abs())
        };
        for segment in path.segments() {
            match segment {
                sk::PathSegment::MoveTo(p) => {
                    contours += 1;
                    start = p;
                    cursor = p;
                }
                sk::PathSegment::LineTo(p) => {
                    length += distance(cursor, p);
                    cursor = p;
                }
                sk::PathSegment::QuadTo(a, p) => {
                    length += distance(cursor, a) + distance(a, p);
                    cursor = p;
                }
                sk::PathSegment::CubicTo(a, b, p) => {
                    length += distance(cursor, a) + distance(a, b) + distance(b, p);
                    cursor = p;
                }
                sk::PathSegment::Close => {
                    length += distance(cursor, start);
                    cursor = start;
                }
            }
        }
        // Control-polygon Manhattan length upper-bounds curve length. Bound
        // expansion before calling a dependency whose own cap is one million.
        let cycle: f64 = dash.iter().map(|v| f64::from(*v)).sum();
        if cycle <= 0.
            || !length.is_finite()
            || (length / cycle + f64::from(contours)) * dash.len() as f64 > EDGE_LIMIT as f64
        {
            return Err(cap(n));
        }
        dashed = path
            .dash(pattern, 4.)
            .ok_or_else(|| invalid(n, "cannot prepare dash geometry"))?;
        &dashed
    } else {
        path
    };
    path.stroke(style, 4.)
        .ok_or_else(|| invalid(n, "cannot prepare stroke geometry"))
}

pub(super) fn path(n: Node<'_, '_>, d: &str) -> Result<sk::Path> {
    let mut b = sk::PathBuilder::new();
    let mut count = 0;
    for p in svgtypes::SimplifyingPathParser::from(d) {
        count += 1;
        if count > EDGE_LIMIT {
            return Err(cap(n));
        }
        use svgtypes::SimplePathSegment::*;
        match p.map_err(|_| invalid(n, "invalid path data"))? {
            MoveTo { x, y } => b.move_to(x as f32, y as f32),
            LineTo { x, y } => b.line_to(x as f32, y as f32),
            CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => b.cubic_to(
                x1 as f32, y1 as f32, x2 as f32, y2 as f32, x as f32, y as f32,
            ),
            Quadratic { x1, y1, x, y } => b.quad_to(x1 as f32, y1 as f32, x as f32, y as f32),
            ClosePath => b.close(),
        }
    }
    b.finish()
        .ok_or_else(|| invalid(n, "empty or non-finite path"))
}
pub(super) fn shape(n: Node<'_, '_>) -> Result<Option<sk::Path>> {
    let v = |key, default| number(n, n.attribute(key).unwrap_or(default));
    let mut b = sk::PathBuilder::new();
    match n.tag_name().name() {
        "path" => {
            let d = n.attribute("d").unwrap_or("");
            return if d.trim().is_empty() {
                Ok(None)
            } else {
                path(n, d).map(Some)
            };
        }
        "rect" => {
            let (x, y, w, h) = (
                v("x", "0")?,
                v("y", "0")?,
                v("width", "0")?,
                v("height", "0")?,
            );
            if w < 0. || h < 0. {
                return Err(invalid(n, "negative rectangle size"));
            }
            if w == 0. || h == 0. {
                return Ok(None);
            }
            let rx = n
                .attribute("rx")
                .or_else(|| n.attribute("ry"))
                .map(|s| number(n, s))
                .transpose()?
                .unwrap_or(0.);
            let ry = n
                .attribute("ry")
                .or_else(|| n.attribute("rx"))
                .map(|s| number(n, s))
                .transpose()?
                .unwrap_or(0.);
            if rx < 0. || ry < 0. {
                return Err(invalid(n, "negative corner radius"));
            }
            let (rx, ry) = (rx.min(w / 2.), ry.min(h / 2.));
            let k = 0.552_284_8;
            b.move_to(x + rx, y);
            b.line_to(x + w - rx, y);
            b.cubic_to(
                x + w - rx + k * rx,
                y,
                x + w,
                y + ry - k * ry,
                x + w,
                y + ry,
            );
            b.line_to(x + w, y + h - ry);
            b.cubic_to(
                x + w,
                y + h - ry + k * ry,
                x + w - rx + k * rx,
                y + h,
                x + w - rx,
                y + h,
            );
            b.line_to(x + rx, y + h);
            b.cubic_to(
                x + rx - k * rx,
                y + h,
                x,
                y + h - ry + k * ry,
                x,
                y + h - ry,
            );
            b.line_to(x, y + ry);
            b.cubic_to(x, y + ry - k * ry, x + rx - k * rx, y, x + rx, y);
            b.close();
        }
        "circle" | "ellipse" => {
            let (cx, cy) = (v("cx", "0")?, v("cy", "0")?);
            let (rx, ry) = if n.tag_name().name() == "circle" {
                let r = v("r", "0")?;
                (r, r)
            } else {
                (v("rx", "0")?, v("ry", "0")?)
            };
            if rx < 0. || ry < 0. {
                return Err(invalid(n, "negative radius"));
            }
            if rx == 0. || ry == 0. {
                return Ok(None);
            }
            b.push_oval(
                sk::Rect::from_xywh(cx - rx, cy - ry, 2. * rx, 2. * ry)
                    .ok_or_else(|| invalid(n, "invalid ellipse"))?,
            );
        }
        "line" => {
            b.move_to(v("x1", "0")?, v("y1", "0")?);
            b.line_to(v("x2", "0")?, v("y2", "0")?);
        }
        "polyline" | "polygon" => {
            let mut first = true;
            let points = numbers(n, n.attribute("points").unwrap_or(""))?;
            if points.len() % 2 != 0 {
                return Err(invalid(n, "odd coordinate count"));
            }
            for p in points.chunks_exact(2) {
                let pair = (p[0], p[1]);
                if first {
                    b.move_to(pair.0, pair.1);
                    first = false;
                } else {
                    b.line_to(pair.0, pair.1);
                }
            }
            if n.tag_name().name() == "polygon" {
                b.close();
            }
        }
        _ => return Err(err(n, Error::Unsupported, "expected path or basic shape")),
    }
    Ok(b.finish())
}
pub(super) fn flatten(
    n: Node<'_, '_>,
    path: &sk::Path,
    even_odd: bool,
    morph: bool,
) -> Result<Path> {
    let mut edges = Vec::new();
    let mut current = sk::Point::from_xy(0., 0.);
    let mut start = current;
    let mut active = false;
    let tolerance = (path.bounds().width().max(path.bounds().height()) / 8192.).max(1. / 1024.);
    for part in path.segments() {
        use sk::PathSegment::*;
        match part {
            MoveTo(p) => {
                if active {
                    edge(n, &mut edges, current, start)?;
                }
                start = p;
                current = p;
                active = true;
            }
            LineTo(p) => {
                edge(n, &mut edges, current, p)?;
                current = p;
            }
            QuadTo(a, b) => {
                let c1 = sk::Point::from_xy(
                    current.x + (a.x - current.x) * 2. / 3.,
                    current.y + (a.y - current.y) * 2. / 3.,
                );
                let c2 =
                    sk::Point::from_xy(b.x + (a.x - b.x) * 2. / 3., b.y + (a.y - b.y) * 2. / 3.);
                cubic(n, &mut edges, [current, c1, c2, b], tolerance, 0, morph)?;
                current = b;
            }
            CubicTo(a, b, c) => {
                cubic(n, &mut edges, [current, a, b, c], tolerance, 0, morph)?;
                current = c;
            }
            Close => {
                edge(n, &mut edges, current, start)?;
                current = start;
                active = false;
            }
        }
    }
    if active {
        edge(n, &mut edges, current, start)?;
    }
    Ok(Path { edges, even_odd })
}
fn edge(n: Node<'_, '_>, edges: &mut Vec<Edge>, a: sk::Point, b: sk::Point) -> Result<()> {
    if edges.len() >= EDGE_LIMIT {
        return Err(cap(n));
    }
    let a = Point::new(q(n, a.x)?, q(n, a.y)?);
    let b = Point::new(q(n, b.x)?, q(n, b.y)?);
    edges.push(Edge { from: a, to: b });
    Ok(())
}
fn cubic(
    n: Node<'_, '_>,
    edges: &mut Vec<Edge>,
    p: [sk::Point; 4],
    tolerance: f32,
    depth: u8,
    morph: bool,
) -> Result<()> {
    let dx = p[3].x - p[0].x;
    let dy = p[3].y - p[0].y;
    let d1 = ((p[1].x - p[3].x) * dy - (p[1].y - p[3].y) * dx).abs();
    let d2 = ((p[2].x - p[3].x) * dy - (p[2].y - p[3].y) * dx).abs();
    let flat = if dx * dx + dy * dy < 1e-10 {
        p.iter()
            .all(|v| (v.x - p[0].x).abs() + (v.y - p[0].y).abs() < tolerance)
    } else {
        (d1 + d2).powi(2) <= tolerance * tolerance * (dx * dx + dy * dy)
    };
    if (morph && depth >= 6) || (!morph && flat) || depth >= 12 {
        return edge(n, edges, p[0], p[3]);
    }
    let mid = |a: sk::Point, b: sk::Point| sk::Point::from_xy((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    let a = mid(p[0], p[1]);
    let b = mid(p[1], p[2]);
    let c = mid(p[2], p[3]);
    let d = mid(a, b);
    let e = mid(b, c);
    let f = mid(d, e);
    cubic(n, edges, [p[0], a, d, f], tolerance, depth + 1, morph)?;
    cubic(n, edges, [f, e, c, p[3]], tolerance, depth + 1, morph)
}
