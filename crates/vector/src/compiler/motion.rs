use super::*;
use crate::animation::*;
impl<'a> Compiler<'a> {
    pub(super) fn animation(
        &mut self,
        owner: Node<'a, 'a>,
        n: Node<'a, 'a>,
        push: u16,
        fills: &[(u16, bool)],
        style: &Style,
    ) -> Result<()> {
        if n.attribute("additive").is_some_and(|v| v != "replace")
            || n.attribute("accumulate").is_some_and(|v| v != "none")
            || n.attribute("attributeType")
                .is_some_and(|v| !matches!(v, "XML" | "auto"))
        {
            return Err(err(
                n,
                Error::Unsupported,
                "additive/accumulating animation is not in this profile",
            ));
        }
        let name = n
            .attribute("attributeName")
            .ok_or_else(|| invalid(n, "animation requires attributeName"))?;
        let begin_ms = clock(n, n.attribute("begin").unwrap_or("0s"))?;
        let indefinite_set =
            n.tag_name().name() == "set" && n.attribute("dur").is_none_or(|v| v == "indefinite");
        let duration_ms = if indefinite_set {
            86_400_000
        } else {
            clock(n, n.attribute("dur").unwrap_or("0s"))?
        };
        let repeat = match n.attribute("repeatCount").unwrap_or(if indefinite_set {
            "indefinite"
        } else {
            "1"
        }) {
            "indefinite" => 0,
            v => v.parse::<u16>().ok().filter(|v| *v > 0).ok_or_else(|| {
                invalid(n, "repeatCount must be a positive integer or indefinite")
            })?,
        };
        let freeze = match n.attribute("fill").unwrap_or("remove") {
            "freeze" => true,
            "remove" => false,
            _ => return Err(invalid(n, "invalid animation fill")),
        };
        let mode = match n.attribute("calcMode").unwrap_or("linear") {
            "linear" => CalcMode::Linear,
            "discrete" => CalcMode::Discrete,
            "spline" => CalcMode::Spline,
            _ => {
                return Err(err(
                    n,
                    Error::Unsupported,
                    "unsupported animation calculation mode",
                ));
            }
        };
        let values: Vec<&str> = if let Some(values) = n.attribute("values") {
            values.split(';').map(str::trim).collect()
        } else if n.tag_name().name() == "set" {
            vec![
                n.attribute("to")
                    .ok_or_else(|| invalid(n, "set requires to"))?,
            ]
        } else {
            vec![
                n.attribute("from")
                    .ok_or_else(|| invalid(n, "animation requires from or values"))?,
                n.attribute("to")
                    .ok_or_else(|| invalid(n, "animation requires to"))?,
            ]
        };
        if values.is_empty() || values.len() > KEY_LIMIT {
            return Err(cap(n));
        }
        let times = if let Some(times) = n.attribute("keyTimes") {
            times
                .split(';')
                .map(|s| number(n, s))
                .collect::<Result<Vec<_>>>()?
        } else {
            (0..values.len())
                .map(|i| {
                    if values.len() == 1 {
                        0.
                    } else {
                        i as f32 / (values.len() - 1) as f32
                    }
                })
                .collect()
        };
        if times.len() != values.len() || times.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return Err(invalid(n, "invalid keyTimes"));
        }
        let splines = if let Some(s) = n.attribute("keySplines") {
            s.split(';')
                .map(|s| numbers(n, s))
                .collect::<Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        if mode == CalcMode::Spline
            && (splines.len() != values.len() - 1
                || splines
                    .iter()
                    .any(|p| p.len() != 4 || p.iter().any(|v| !(0.0..=1.0).contains(v))))
        {
            return Err(invalid(n, "invalid keySplines"));
        }
        let property = match name {
            "transform"
                if n.tag_name().name() == "animateTransform"
                    && n.attribute("type") == Some("rotate") =>
            {
                Property::Rotation
            }
            "transform" => Property::Transform,
            "opacity" | "fill-opacity" | "stroke-opacity" => Property::Opacity,
            "fill" | "stroke" => Property::Fill,
            "d" | "stroke-width" | "stroke-dashoffset" => Property::Path,
            _ => return Err(err(n, Error::Unsupported, "unsupported animated property")),
        };
        let targets: Vec<(u16, bool)> = if matches!(name, "transform" | "opacity") {
            vec![(push, false)]
        } else {
            fills
                .iter()
                .copied()
                .filter(|(_, stroke)| match name {
                    "fill" | "fill-opacity" => !*stroke,
                    "stroke" | "stroke-opacity" | "stroke-width" | "stroke-dashoffset" => *stroke,
                    _ => true,
                })
                .collect()
        };
        if targets.is_empty() {
            return Err(invalid(n, "animation has no visible target"));
        }
        if name == "d" {
            let signatures = values
                .iter()
                .map(|v| signature(n, v))
                .collect::<Result<Vec<_>>>()?;
            if signatures.windows(2).any(|p| p[0] != p[1]) {
                return Err(err(
                    n,
                    Error::Topology,
                    "morph needs identical path command/subpath topology and arc flags",
                ));
            }
        }
        for (target, stroke) in targets {
            let mut keys = Vec::new();
            for (i, value) in values.iter().enumerate() {
                let value = match property {
                    Property::Rotation => {
                        let v = numbers(n, value)?;
                        if v.len() != 1 && v.len() != 3 {
                            return Err(invalid(n, "rotate needs angle or angle cx cy"));
                        }
                        Value::Rotation([
                            (v[0] * 65536.).round() as i32,
                            if v.len() == 3 { q(n, v[1])? } else { 0 },
                            if v.len() == 3 { q(n, v[2])? } else { 0 },
                        ])
                    }
                    Property::Transform => {
                        let value = if n.tag_name().name() == "animateTransform" {
                            let kind = n
                                .attribute("type")
                                .ok_or_else(|| invalid(n, "animateTransform requires type"))?;
                            if !matches!(kind, "translate" | "scale") {
                                return Err(invalid(n, "invalid transform animation type"));
                            }
                            format!("{kind}({value})")
                        } else {
                            value.to_string()
                        };
                        Value::Transform(transform(n, Some(&value))?)
                    }
                    Property::Opacity => Value::Scalar(i32::from(alpha(n, value)?)),
                    Property::Fill => Value::Color(match super::color(n, value)? {
                        Color::Rgba(v) => v,
                        Color::Current => {
                            return Err(err(
                                n,
                                Error::Unsupported,
                                "animation colors must be explicit",
                            ));
                        }
                    }),
                    Property::Path => {
                        let path = if name == "d" {
                            geometry::path(n, value)?
                        } else {
                            geometry::shape(owner)?
                                .ok_or_else(|| invalid(n, "empty animated shape"))?
                        };
                        let path = if stroke {
                            let mut s = style.stroke_style.clone();
                            if name == "stroke-width" {
                                s.width = number(n, value)?;
                                if s.width <= 0. {
                                    return Err(err(
                                        n,
                                        Error::Topology,
                                        "animated stroke width must remain positive",
                                    ));
                                }
                            }
                            if name == "stroke-dashoffset" {
                                let mut d = style.dash.clone();
                                if d.is_empty() {
                                    return Err(invalid(n, "dash animation needs a dash array"));
                                }
                                if d.len() % 2 == 1 {
                                    d.extend_from_within(..);
                                }
                                s.dash = Some(
                                    sk::StrokeDash::new(d, number(n, value)?)
                                        .ok_or_else(|| invalid(n, "invalid dash animation"))?,
                                );
                            }
                            geometry::stroke(n, &path, &s, &style.dash)?
                        } else {
                            path
                        };
                        Value::Path(geometry::flatten(n, &path, style.rule, true)?.edges)
                    }
                };
                let mut spline = [0, 0, 65535, 65535];
                if let Some(s) = splines.get(i) {
                    for j in 0..4 {
                        spline[j] = (s[j] * 65535.).round() as u16;
                    }
                }
                keys.push(Key {
                    time: (times[i] * 65535.).round() as u16,
                    value,
                    spline,
                });
            }
            if let Some(Value::Path(first)) = keys.first().map(|k| &k.value) {
                if keys
                    .iter()
                    .any(|k| !matches!(&k.value,Value::Path(p) if p.len()==first.len()))
                {
                    return Err(err(
                        n,
                        Error::Topology,
                        "animated outline changes topology; use compatible paths",
                    ));
                }
                let Command::Fill { path, .. } = self.document.commands[usize::from(target)] else {
                    return Err(invalid(n, "invalid morph target"));
                };
                let base =
                    geometry::shape(owner)?.ok_or_else(|| invalid(owner, "missing morph base"))?;
                let base = if stroke {
                    geometry::stroke(owner, &base, &style.stroke_style, &style.dash)?
                } else {
                    base
                };
                let base = geometry::flatten(owner, &base, style.rule, true)?.edges;
                if base.len() != first.len() {
                    return Err(err(
                        n,
                        Error::Topology,
                        "base path and animation need matching topology",
                    ));
                }
                self.document.paths[usize::from(path)].edges = base;
            }
            if self
                .document
                .tracks
                .iter()
                .any(|t| t.target == target && t.property.conflicts(property))
            {
                return Err(err(
                    n,
                    Error::Unsupported,
                    "overlapping tracks for the same property",
                ));
            }
            self.document.tracks.push(Track {
                target,
                property,
                begin_ms,
                duration_ms,
                repeat,
                freeze,
                mode,
                keys,
            });
            if self.document.memory_bytes() > COMPILED_LIMIT * 2 {
                return Err(cap(n));
            }
            if self.document.tracks.len() > TRACK_LIMIT {
                return Err(cap(n));
            }
        }
        Ok(())
    }
}
fn clock(n: Node<'_, '_>, s: &str) -> Result<u32> {
    let (ms, v) = if let Some(v) = s.trim().strip_suffix("ms") {
        (1., v)
    } else if let Some(v) = s.trim().strip_suffix('s') {
        (1000., v)
    } else {
        (1000., s)
    };
    let value = v
        .parse::<f64>()
        .map_err(|_| invalid(n, "event-based timing is forbidden"))?
        * ms;
    if !value.is_finite() || !(0.0..=86_400_000.).contains(&value) {
        return Err(invalid(n, "invalid clock value"));
    }
    Ok(value.round() as u32)
}
fn signature(n: Node<'_, '_>, d: &str) -> Result<Vec<String>> {
    use svgtypes::PathSegment::*;
    svgtypes::PathParser::from(d)
        .map(|p| {
            let p = p.map_err(|_| invalid(n, "invalid morph path"))?;
            Ok(match p {
                MoveTo { abs, .. } => format!("M{abs}"),
                LineTo { abs, .. } => format!("L{abs}"),
                HorizontalLineTo { abs, .. } => format!("H{abs}"),
                VerticalLineTo { abs, .. } => format!("V{abs}"),
                CurveTo { abs, .. } => format!("C{abs}"),
                SmoothCurveTo { abs, .. } => format!("S{abs}"),
                Quadratic { abs, .. } => format!("Q{abs}"),
                SmoothQuadratic { abs, .. } => format!("T{abs}"),
                EllipticalArc { .. } => {
                    return Err(err(
                        n,
                        Error::Unsupported,
                        "convert animated arcs to compatible cubic paths before importing",
                    ));
                }
                ClosePath { abs } => format!("Z{abs}"),
            })
        })
        .collect()
}
