//! Prepare semantic nodes outside drawing; preview and installed apps copy the
//! same retained projection. No binding evaluation or allocation during paint.
use super::*;
use alloc::borrow::Cow;
use core::fmt::{self, Write};
use gen_app_contract::{
    Text,
    scene::{AppEvent, AppScene, Node as SceneNode, NodeKind, ViewportMetrics},
};
use gen_uix::TextStyle;
const CAPACITY: usize = gen_app_contract::scene::segmented::NODE_CAPACITY;
const GENERATED: u16 = 2048;
const PER_WIDGET: u16 = 48;
fn borrowed_binding<'a>(
    program: &'a Program,
    values: &'a [ObservedValue],
    binding: &'a Binding,
) -> Result<Cow<'a, Value>> {
    Ok(match binding {
        Binding::Constant(value) => Cow::Borrowed(value),
        Binding::Source { memory, path } => {
            let mut value = &values
                .iter()
                .find(|value| value.id == *memory)
                .ok_or(Error::Missing(*memory))?
                .value;
            for key in path {
                value = match value {
                    Value::Object(values) => {
                        &values
                            .iter()
                            .find(|(name, _)| name == key)
                            .ok_or(Error::Missing(*memory))?
                            .1
                    }
                    Value::Array(values) => values
                        .get(key.parse::<usize>().map_err(|_| Error::Type)?)
                        .ok_or(Error::Missing(*memory))?,
                    _ => return Err(Error::Type),
                };
            }
            Cow::Borrowed(value)
        }
        Binding::Formula(source) => program
            .expression(source)
            .ok_or(Error::Invalid)?
            .evaluate_borrowed(|id| {
                values
                    .iter()
                    .find(|value| value.id == id)
                    .map(|value| &value.value)
                    .ok_or(Error::Missing(id))
            })?,
    })
}
pub(super) struct Window {
    node: Id,
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
    total_rows: usize,
    total_columns: usize,
}
struct Label {
    bytes: [u8; 96],
    len: usize,
}
impl Label {
    fn new() -> Self {
        Self {
            bytes: [0; 96],
            len: 0,
        }
    }
    fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}
impl Write for Label {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut n = text.len().min(96 - self.len);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        self.bytes[self.len..self.len + n].copy_from_slice(&text.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}
fn describe(value: &Value, out: &mut Label) {
    match value {
        Value::Null => {
            let _ = out.write_str("Absent");
        }
        Value::Boolean(v) => {
            let _ = out.write_str(if *v { "Activé" } else { "Désactivé" });
        }
        Value::Integer(v) => {
            let _ = write!(out, "{v}");
        }
        Value::Decimal(v) => {
            let n = v.unsigned_abs();
            let _ = write!(
                out,
                "{}{}.{:06}",
                if *v < 0 { "-" } else { "" },
                n / 1_000_000,
                n % 1_000_000
            );
        }
        Value::Text(v) => {
            let _ = out.write_str(v);
        }
        Value::Array(v) => {
            let _ = write!(out, "{} éléments", v.len());
        }
        Value::Object(v) => {
            for (index, (key, value)) in v.iter().enumerate() {
                if out.len >= 80 {
                    break;
                }
                if index != 0 {
                    let _ = out.write_str(" · ");
                }
                let _ = write!(out, "{key}: ");
                if matches!(value, Value::Object(_)) {
                    let _ = out.write_str("Objet");
                } else {
                    describe(value, out);
                }
            }
        }
    }
}
fn node(id: u16, kind: NodeKind, r: layout::Rect, label: &str, value: u16) -> Result<SceneNode> {
    let (kind, value) = if kind == NodeKind::Button {
        (NodeKind::Command, 0)
    } else {
        (kind, value)
    };
    Ok(SceneNode {
        id,
        kind,
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
        text: Text::new(label).map_err(|_| Error::Invalid)?,
        value,
    })
}
fn push(out: &mut Vec<SceneNode>, n: SceneNode) -> Result<()> {
    if out.len() == CAPACITY {
        return Err(Error::Capacity);
    }
    out.push(n);
    Ok(())
}
fn number(value: &Value) -> Result<i128> {
    match value {
        Value::Integer(n) => Ok(i128::from(*n) * 1_000_000),
        Value::Decimal(n) => Ok(i128::from(*n)),
        _ => Err(Error::Type),
    }
}
fn progress(value: &Value, minimum: &Value, maximum: &Value) -> Result<u16> {
    let value = number(value)?;
    let min = number(minimum)?;
    let max = number(maximum)?;
    if max <= min {
        return Err(Error::Invalid);
    }
    Ok(((value.clamp(min, max) - min) * 1000 / (max - min)) as u16)
}

impl Session {
    /// An invisible/disabled container covers its entire subtree. Events cannot
    /// reach a node on another page or revive it through a stale queued ID.
    fn node_allowed(&self, node: &Node, enabled: bool) -> Result<bool> {
        let mut current = node;
        for _ in 0..=DEPTH_LIMIT {
            if !self.enabled_property(current, Property::Visible)?
                || (enabled && !self.enabled_property(current, Property::Enabled)?)
            {
                return Ok(false);
            }
            if let Some(parent) = current.parent {
                current = self
                    .program
                    .project()
                    .nodes
                    .iter()
                    .find(|n| n.id == parent)
                    .ok_or(Error::Missing(parent))?;
            } else {
                return Ok(self
                    .program
                    .project()
                    .pages
                    .iter()
                    .any(|p| p.id == self.page && p.root == current.id));
            }
        }
        Err(Error::Cycle(node.id))
    }
    fn enabled_property(&self, n: &Node, p: Property) -> Result<bool> {
        match n.properties.iter().find(|(key, _)| *key == p) {
            Some((_, b)) => match borrowed_binding(&self.program, &self.values, b)?.as_ref() {
                Value::Boolean(v) => Ok(*v),
                _ => Err(Error::Type),
            },
            None => Ok(true),
        }
    }
    fn property_value(&self, n: &Node, p: Property) -> Result<Value> {
        n.properties
            .iter()
            .find(|(key, _)| *key == p)
            .map_or(Ok(Value::Null), |(_, b)| {
                borrowed_binding(&self.program, &self.values, b).map(Cow::into_owned)
            })
    }
    fn event_memory(&self, n: &Node) -> Result<Id> {
        n.properties
            .iter()
            .find_map(|(p, b)| match (p, b) {
                (Property::Value, Binding::Source { memory, path }) if path.is_empty() => {
                    Some(*memory)
                }
                _ => None,
            })
            .ok_or(Error::Denied)
    }
    pub fn on_event(&mut self, event: AppEvent, now: u64, host: &mut impl Host) -> Result<()> {
        match event {
            AppEvent::Stop | AppEvent::Suspend => {
                self.suspend(host);
                return Ok(());
            }
            AppEvent::Resume => self.resume(self.epoch)?,
            AppEvent::ScrollWindow(offset) => {
                if !self.active {
                    return Err(Error::Denied);
                }
                self.projection_scroll_offset = offset;
                self.projection_dirty = true;
            }
            AppEvent::Activate(id) if id >= GENERATED => {
                if !self.active {
                    return Err(Error::Denied);
                }
                let index = usize::from((id - GENERATED) / PER_WIDGET);
                let action = (id - GENERATED) % PER_WIDGET;
                if !(44..48).contains(&action) {
                    return Ok(());
                }
                let Some(n) = self.program.project().nodes.get(index) else {
                    return Ok(());
                };
                if !self.node_allowed(n, true)? {
                    return Ok(());
                }
                let Some(window) = self.projection_windows.iter_mut().find(|w| w.node == n.id)
                else {
                    return Ok(());
                };
                match action {
                    44 => window.row = window.row.saturating_sub(window.rows),
                    45 => {
                        window.row = (window.row + window.rows)
                            .min(window.total_rows.saturating_sub(1) / window.rows * window.rows)
                    }
                    46 => window.column = window.column.saturating_sub(window.columns),
                    47 => {
                        window.column = (window.column + window.columns).min(
                            window.total_columns.saturating_sub(1) / window.columns
                                * window.columns,
                        )
                    }
                    _ => {}
                }
                self.projection_dirty = true;
            }
            AppEvent::Activate(id) | AppEvent::TextChanged(id, _) => {
                if !self.active {
                    return Err(Error::Denied);
                }
                let Some(index) = usize::from(id).checked_sub(1) else {
                    return Ok(());
                };
                let Some(n) = self.program.project().nodes.get(index) else {
                    return Ok(());
                };
                if !self.node_allowed(n, true)? {
                    return Ok(());
                }
                let action = n.action;
                if let AppEvent::TextChanged(_, text) = event {
                    if !matches!(n.component, Component::Input | Component::Slider) {
                        return Ok(());
                    }
                    let memory = self.event_memory(n)?;
                    let kind = self
                        .program
                        .project()
                        .memories
                        .iter()
                        .find(|m| m.id == memory)
                        .ok_or(Error::Missing(memory))?
                        .kind;
                    let value = match kind {
                        ValueType::Integer => {
                            Value::Integer(text.as_str().parse().map_err(|_| Error::Type)?)
                        }
                        ValueType::Text | ValueType::Any if n.component == Component::Input => {
                            Value::Text(text.as_str().into())
                        }
                        _ => return Err(Error::Unsupported),
                    };
                    if n.component == Component::Slider {
                        let mut min = self.property_value(n, Property::Minimum)?;
                        let mut max = self.property_value(n, Property::Maximum)?;
                        if min == Value::Null {
                            min = Value::Integer(0);
                        }
                        if max == Value::Null {
                            max = Value::Integer(100);
                        }
                        let numeric = number(&value)?;
                        if numeric < number(&min)? || numeric > number(&max)? {
                            return Err(Error::Invalid);
                        }
                    }
                    self.set(memory, value, now)?;
                } else if n.component == Component::Toggle {
                    let memory = self.event_memory(n)?;
                    let Value::Boolean(value) = self.value(memory)?.value else {
                        return Err(Error::Type);
                    };
                    self.set(memory, Value::Boolean(!value), now)?;
                } else if n.component != Component::Button {
                    return Ok(());
                }
                if let Some(action) = action {
                    self.start(action, now)?;
                }
            }
            _ => {}
        }
        self.poll(now, self.epoch, host)?;
        Ok(())
    }
    pub fn prepare_projection(&mut self, viewport: ViewportMetrics) -> Result<()> {
        viewport.validate().map_err(|_| Error::Invalid)?;
        if !self.active {
            return Err(Error::Denied);
        }
        if !self.projection_dirty && self.projection_viewport == Some(viewport) {
            return Ok(());
        }
        if self.plan.as_ref().is_none_or(|p| {
            p.page() != self.page || p.viewport() != (viewport.width, viewport.height)
        }) {
            if let Some(plan) = &mut self.plan {
                plan.reconfigure_scroll(&self.program, self.page, viewport.width, viewport.height)?;
            } else {
                self.plan = Some(layout::Plan::prepare_scroll(
                    self.program.project(),
                    self.page,
                    viewport.width,
                    viewport.height,
                )?);
            }
        }
        let content = u32::from(self.plan.as_ref().ok_or(Error::Invalid)?.content_height());
        self.projection_scroll_offset = self
            .projection_scroll_offset
            .min(content.saturating_sub(u32::from(viewport.height)));
        self.projection_scroll = (content > u32::from(viewport.height)).then_some(
            gen_app_contract::scene::ScrollWindow {
                offset: self.projection_scroll_offset,
                content_height: content,
                window_start: 0,
            },
        );
        let mut nodes = core::mem::take(&mut self.projection);
        for n in &mut nodes {
            n.text.clear();
            n.value = 0;
        }
        nodes.clear();
        let result = self.prepare_nodes(&mut nodes, viewport);
        match result {
            Ok(()) => {
                self.projection = nodes;
                self.projection_viewport = Some(viewport);
                self.projection_dirty = false;
                Ok(())
            }
            Err(error) => {
                for n in &mut nodes {
                    n.text.clear();
                    n.value = 0;
                }
                nodes.clear();
                self.projection = nodes;
                self.clear_projection();
                Err(error)
            }
        }
    }
    fn prepare_nodes(
        &mut self,
        output: &mut Vec<SceneNode>,
        viewport: ViewportMetrics,
    ) -> Result<()> {
        if output.capacity() < CAPACITY {
            output
                .try_reserve_exact(CAPACITY)
                .map_err(|_| Error::Capacity)?;
        }
        if self.projection_windows.capacity() < self.program.project().nodes.len() {
            self.projection_windows
                .try_reserve_exact(
                    self.program.project().nodes.len() - self.projection_windows.len(),
                )
                .map_err(|_| Error::Capacity)?;
        }
        let plan = self.plan.as_ref().ok_or(Error::Invalid)?;
        for placed in plan.nodes() {
            let (index, n) = self
                .program
                .project()
                .nodes
                .iter()
                .enumerate()
                .find(|(_, n)| n.id == placed.id)
                .ok_or(Error::Invalid)?;
            if matches!(n.component, Component::Container(_)) || !self.node_allowed(n, false)? {
                continue;
            }
            let id = u16::try_from(index + 1).map_err(|_| Error::Capacity)?;
            let enabled = self.node_allowed(n, true)?;
            let base = GENERATED + index as u16 * PER_WIDGET;
            let r = placed.bounds;
            if u32::from(r.y) + u32::from(r.height) <= self.projection_scroll_offset
                || u32::from(r.y) >= self.projection_scroll_offset + u32::from(viewport.height)
            {
                continue;
            }
            let value = n
                .properties
                .iter()
                .find(|(p, _)| matches!(p, Property::Content | Property::Value))
                .map(|(_, b)| borrowed_binding(&self.program, &self.values, b))
                .transpose()?;
            if matches!(
                n.component,
                Component::List | Component::Table | Component::Chart
            ) {
                let rows = match value.as_deref() {
                    Some(Value::Array(rows)) => rows.as_slice(),
                    None | Some(Value::Null) => &[],
                    _ => return Err(Error::Type),
                };
                let title = if n.label.is_empty() {
                    "Données"
                } else {
                    n.label.as_str()
                };
                if r.height < 112 || r.width < 176 {
                    return Err(Error::Unsupported);
                }
                let cols = if n.component == Component::Table {
                    rows.iter()
                        .map(|row| match row {
                            Value::Object(v) => v.len(),
                            Value::Array(v) => v.len(),
                            _ => 1,
                        })
                        .max()
                        .unwrap_or(1)
                        .max(1)
                } else {
                    1
                };
                let visible = ((usize::from(r.height) - 68) / 44).clamp(1, 8);
                let columns = cols.min(4).min(usize::from(r.width / 72)).max(1);
                let position = self.projection_windows.iter().position(|w| w.node == n.id);
                let window = if let Some(at) = position {
                    &mut self.projection_windows[at]
                } else {
                    self.projection_windows.push(Window {
                        node: n.id,
                        row: 0,
                        column: 0,
                        rows: visible,
                        columns,
                        total_rows: rows.len(),
                        total_columns: cols,
                    });
                    self.projection_windows.last_mut().ok_or(Error::Invalid)?
                };
                window.rows = visible;
                window.columns = columns;
                window.total_rows = rows.len();
                window.total_columns = cols;
                window.row = window
                    .row
                    .min(rows.len().saturating_sub(1) / visible * visible);
                window.column = window
                    .column
                    .min(cols.saturating_sub(1) / columns * columns);
                let first = window.row;
                let first_col = window.column;
                push(
                    output,
                    node(
                        base,
                        NodeKind::Text,
                        layout::Rect { height: 24, ..r },
                        title,
                        TextStyle::Section as u16,
                    )?,
                )?;
                let mut chart_minimum = Value::Integer(0);
                let mut chart_maximum = Value::Integer(1);
                if n.component == Component::Chart {
                    let mut low = 0;
                    let mut high = number(&chart_maximum)?;
                    for value in rows {
                        let numeric = number(value)?;
                        if numeric < low {
                            low = numeric;
                            chart_minimum = value.clone();
                        }
                        if numeric > high {
                            high = numeric;
                            chart_maximum = value.clone();
                        }
                    }
                }
                for (at, row) in rows.iter().skip(first).take(visible).enumerate() {
                    let line = layout::Rect {
                        x: r.x,
                        y: r.y + 24 + at as u16 * 44,
                        width: r.width,
                        height: 40,
                    };
                    if n.component == Component::Chart {
                        let mut label = Label::new();
                        describe(row, &mut label);
                        push(
                            output,
                            node(
                                base + 1 + at as u16 * 2,
                                NodeKind::Text,
                                layout::Rect { width: 72, ..line },
                                label.text(),
                                TextStyle::Body as u16,
                            )?,
                        )?;
                        push(
                            output,
                            node(
                                base + 2 + at as u16 * 2,
                                NodeKind::Progress,
                                layout::Rect {
                                    x: line.x + 80,
                                    width: line.width - 80,
                                    ..line
                                },
                                "",
                                progress(row, &chart_minimum, &chart_maximum)?,
                            )?,
                        )?;
                    } else if n.component == Component::Table {
                        for column in 0..columns {
                            let mut label = Label::new();
                            let c = first_col + column;
                            match row {
                                Value::Object(values) => {
                                    if let Some((name, value)) = values.get(c) {
                                        let _ = write!(label, "{name}: ");
                                        describe(value, &mut label);
                                    }
                                }
                                Value::Array(values) => {
                                    if let Some(value) = values.get(c) {
                                        describe(value, &mut label);
                                    }
                                }
                                _ => describe(row, &mut label),
                            };
                            push(
                                output,
                                node(
                                    base + 1 + (at * columns + column) as u16,
                                    NodeKind::Text,
                                    layout::Rect {
                                        x: line.x + column as u16 * (line.width / columns as u16),
                                        width: line.width / columns as u16,
                                        ..line
                                    },
                                    label.text(),
                                    TextStyle::Body as u16,
                                )?,
                            )?;
                        }
                    } else {
                        let mut label = Label::new();
                        describe(row, &mut label);
                        push(
                            output,
                            node(
                                base + 1 + at as u16,
                                NodeKind::Text,
                                line,
                                label.text(),
                                TextStyle::Body as u16,
                            )?,
                        )?;
                    }
                }
                if rows.is_empty() {
                    push(
                        output,
                        node(
                            base + 1,
                            NodeKind::Text,
                            layout::Rect {
                                y: r.y + 24,
                                height: 44,
                                ..r
                            },
                            "Aucune donnée",
                            TextStyle::Muted as u16,
                        )?,
                    )?;
                }
                for (slot, show, label) in [
                    (44, first > 0, "Précédents"),
                    (45, first + visible < rows.len(), "Suivants"),
                    (46, first_col > 0, "Colonnes avant"),
                    (47, first_col + columns < cols, "Colonnes après"),
                ] {
                    if show && enabled {
                        let x = r.x + (slot - 44) * r.width / 4;
                        push(
                            output,
                            node(
                                base + slot,
                                NodeKind::Button,
                                layout::Rect {
                                    x,
                                    y: r.y + r.height - 44,
                                    width: r.width / 4,
                                    height: 44,
                                },
                                label,
                                0,
                            )?,
                        )?;
                    }
                }
                continue;
            }
            let mut label = Label::new();
            if let Some(value) = value.as_deref() {
                describe(value, &mut label);
            } else {
                let _ = label.write_str(n.label.as_str());
            }
            let main = match n.component {
                Component::Text => {
                    node(id, NodeKind::Text, r, label.text(), TextStyle::Body as u16)?
                }
                Component::Button => node(id, NodeKind::Button, r, label.text(), 0)?,
                Component::Toggle => {
                    let Value::Boolean(on) = self.property_value(n, Property::Value)? else {
                        return Err(Error::Type);
                    };
                    node(
                        id,
                        NodeKind::Button,
                        r,
                        if on { "Activé" } else { "Désactivé" },
                        0,
                    )?
                }
                Component::Input => node(id, NodeKind::Field, r, label.text(), 0)?,
                Component::Slider | Component::Gauge => {
                    let v = self.property_value(n, Property::Value)?;
                    let mut min = self.property_value(n, Property::Minimum)?;
                    let mut max = self.property_value(n, Property::Maximum)?;
                    if min == Value::Null {
                        min = Value::Integer(0);
                    }
                    if max == Value::Null {
                        max = Value::Integer(100);
                    }
                    let percent = progress(&v, &min, &max)?;
                    if n.component == Component::Slider {
                        if r.width < 88 || r.height < 44 {
                            return Err(Error::Unsupported);
                        }
                        let mut text = Label::new();
                        describe(&v, &mut text);
                        push(
                            output,
                            node(
                                id,
                                if enabled {
                                    NodeKind::Field
                                } else {
                                    NodeKind::Text
                                },
                                layout::Rect {
                                    width: r.width / 2,
                                    ..r
                                },
                                text.text(),
                                if enabled { 0 } else { TextStyle::Muted as u16 },
                            )?,
                        )?;
                        node(
                            base,
                            NodeKind::Progress,
                            layout::Rect {
                                x: r.x + r.width / 2,
                                width: r.width - r.width / 2,
                                ..r
                            },
                            "",
                            percent,
                        )?
                    } else {
                        node(id, NodeKind::Progress, r, "", percent)?
                    }
                }
                Component::Image => {
                    let Some(Value::Integer(asset)) = value.as_deref() else {
                        return Err(Error::Unsupported);
                    };
                    let asset = gen_app_contract::vector::AssetId::new(
                        u16::try_from(*asset).map_err(|_| Error::Invalid)?,
                    )
                    .map_err(|_| Error::Invalid)?;
                    if r.width > 256 || r.height > 128 {
                        return Err(Error::Unsupported);
                    }
                    node(id, NodeKind::Vector, r, n.label.as_str(), asset.get())?
                }
                _ => return Err(Error::Unsupported),
            };
            let main = if !enabled
                && matches!(
                    n.component,
                    Component::Button | Component::Toggle | Component::Input
                ) {
                SceneNode {
                    kind: NodeKind::Text,
                    value: TextStyle::Muted as u16,
                    ..main
                }
            } else {
                main
            };
            push(output, main)?;
        }
        Ok(())
    }
    pub fn compose_scene(&mut self, scene: &mut AppScene, viewport: ViewportMetrics) -> Result<()> {
        self.prepare_projection(viewport)?;
        if self.projection_segments()? > 1 {
            scene.clear();
            return Err(Error::Capacity);
        }
        self.compose_segment(scene, viewport, 0)
    }
    pub fn projection_segments(&self) -> Result<usize> {
        if self.projection_dirty || self.projection_viewport.is_none() {
            return Err(Error::Stale);
        }
        Ok(self.projection.len().div_ceil(32).max(1))
    }
    pub fn compose_segment(
        &self,
        scene: &mut AppScene,
        viewport: ViewportMetrics,
        segment: usize,
    ) -> Result<()> {
        scene.clear();
        if !self.active {
            return Err(Error::Denied);
        }
        if self.projection_dirty || self.projection_viewport != Some(viewport) {
            return Err(Error::Stale);
        }
        if segment >= self.projection_segments()? {
            return Err(Error::Invalid);
        }
        scene.title = self.program.project().name;
        scene.viewport = Some(viewport);
        scene.scroll = self.projection_scroll;
        for (at, node) in self
            .projection
            .iter()
            .skip(segment * 32)
            .take(32)
            .enumerate()
        {
            scene.nodes[at] = Some(*node);
        }
        scene.validate().map_err(|_| {
            scene.clear();
            Error::Invalid
        })
    }
    pub(super) fn clear_projection(&mut self) {
        for n in &mut self.projection {
            n.text.clear();
            n.value = 0;
        }
        self.projection.clear();
        self.projection_viewport = None;
        self.projection_scroll = None;
        self.projection_dirty = true;
    }
}
