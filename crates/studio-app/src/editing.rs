//! Only completed editor intents create a revision/history transaction.
use super::*;
pub(super) fn outline(project: &Project, page: Id) -> Result<Vec<Entry>> {
    fn visit(project: &Project, id: Id, depth: u8, out: &mut Vec<Entry>) -> Result<()> {
        if usize::from(depth) > DEPTH_LIMIT || out.len() >= NODE_LIMIT {
            return Err(Error::Capacity);
        }
        let index = project
            .nodes
            .iter()
            .position(|node| node.id == id)
            .ok_or(Error::Missing(id))?;
        out.push(Entry {
            id,
            index: index as u16,
            depth,
        });
        for node in project.nodes.iter().filter(|node| node.parent == Some(id)) {
            visit(project, node.id, depth + 1, out)?;
        }
        Ok(())
    }
    let mut entries = Vec::new();
    entries
        .try_reserve_exact(project.nodes.len())
        .map_err(|_| Error::Capacity)?;
    let root = project
        .pages
        .iter()
        .find(|p| p.id == page)
        .ok_or(Error::Missing(page))?
        .root;
    visit(project, root, 0, &mut entries)?;
    Ok(entries)
}
impl Editor {
    pub(super) fn edit(&mut self, intent: Intent) -> Result<Vec<Effect>> {
        if self.mode != Mode::Edit {
            return Err(Error::Denied);
        }
        let revision = self.workspace.project().revision;
        match intent {
            Intent::NextVersion => {
                let version = self
                    .workspace
                    .project()
                    .version
                    .checked_add(1)
                    .ok_or(Error::Capacity)?;
                self.workspace
                    .apply(revision, &[Command::SetVersion(version)])?;
            }
            Intent::Undo => {
                self.workspace.undo(revision)?;
                self.selected = None;
            }
            Intent::Redo => {
                self.workspace.redo(revision)?;
                self.selected = None;
            }
            Intent::Add(component) => {
                if !matches!(
                    component,
                    Component::Text
                        | Component::Button
                        | Component::Input
                        | Component::Toggle
                        | Component::Container(_)
                ) {
                    return Err(Error::Unsupported);
                }
                let p = self.workspace.project();
                let root = p
                    .pages
                    .iter()
                    .find(|page| page.id == self.page)
                    .ok_or(Error::Invalid)?
                    .root;
                let parent = self
                    .selected
                    .and_then(|id| p.nodes.iter().find(|n| n.id == id))
                    .map_or(root, |node| {
                        if matches!(node.component, Component::Container(_)) {
                            node.id
                        } else {
                            node.parent.unwrap_or(root)
                        }
                    });
                let parent_node = p
                    .nodes
                    .iter()
                    .find(|n| n.id == parent)
                    .ok_or(Error::Invalid)?;
                let placement = match parent_node.component {
                    Component::Container(Layout::Flow { .. }) => {
                        gen_studio::factory::default_flow(&component)
                    }
                    Component::Container(Layout::Canvas) => {
                        let b = self
                            .plan
                            .nodes()
                            .iter()
                            .find(|n| n.id == parent)
                            .ok_or(Error::Invalid)?
                            .bounds;
                        Placement::Absolute {
                            x: 0,
                            y: 0,
                            width: b.width.clamp(1, 200),
                            height: b.height.clamp(1, 64),
                            layer: 0,
                        }
                    }
                    _ => return Err(Error::Invalid),
                };
                let id = p.next_id()?;
                let name = component_name(component);
                let commands = gen_studio::factory::insert(
                    p,
                    parent,
                    component,
                    placement,
                    Text::new(name).map_err(|_| Error::Invalid)?,
                )?;
                self.workspace.apply(revision, &commands)?;
                self.selected = Some(id);
                self.label = Text::new(name).map_err(|_| Error::Invalid)?;
                self.content = self.label;
            }
            Intent::Delete => {
                let id = self.selected.ok_or(Error::Invalid)?;
                self.workspace.apply(revision, &[Command::Remove(id)])?;
                self.selected = None;
            }
            Intent::Duplicate => return self.duplicate(),
            Intent::MoveBefore { node, before } => {
                let n = self
                    .workspace
                    .project()
                    .nodes
                    .iter()
                    .find(|n| n.id == node)
                    .ok_or(Error::Missing(node))?;
                self.workspace.apply(
                    revision,
                    &[Command::Move {
                        node,
                        parent: n.parent.ok_or(Error::Denied)?,
                        placement: n.placement,
                        before,
                    }],
                )?;
            }
            Intent::ApplyProperties => {
                if !self.field_dirty {
                    return Ok(Vec::new());
                }
                let node = self.selected.ok_or(Error::Invalid)?;
                let command = match self.field {
                    Field::Label => Command::SetLabel {
                        node,
                        label: self.label,
                    },
                    Field::Content => Command::SetProperty {
                        node,
                        property: Property::Content,
                        value: Binding::Constant(Value::Text(self.content.as_str().into())),
                    },
                };
                self.workspace.apply(revision, &[command])?;
                self.field_dirty = false;
            }
            _ => return Err(Error::Invalid),
        }
        self.edited()
    }
    fn duplicate(&mut self) -> Result<Vec<Effect>> {
        let id = self.selected.ok_or(Error::Invalid)?;
        let p = self.workspace.project();
        let original = p
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or(Error::Missing(id))?;
        if original.parent.is_none() {
            return Err(Error::Denied);
        }
        let mut ids = vec![id];
        for _ in 0..DEPTH_LIMIT {
            let before = ids.len();
            for node in &p.nodes {
                if node.parent.is_some_and(|parent| ids.contains(&parent))
                    && !ids.contains(&node.id)
                {
                    ids.push(node.id);
                    if ids.len() > PATCH_LIMIT {
                        return Err(Error::Capacity);
                    }
                }
            }
            if ids.len() == before {
                break;
            }
        }
        let mut commands = Vec::new();
        commands
            .try_reserve_exact(ids.len())
            .map_err(|_| Error::Capacity)?;
        let mut mapping = Vec::new();
        for (index, old) in ids.iter().enumerate() {
            mapping.push((
                *old,
                Id(p.serial
                    .checked_add(index as u32 + 1)
                    .ok_or(Error::Capacity)?),
            ));
        }
        for (old, new) in &mapping {
            let mut node = p
                .nodes
                .iter()
                .find(|n| n.id == *old)
                .ok_or(Error::Invalid)?
                .clone();
            node.id = *new;
            node.parent = node.parent.map(|parent| {
                mapping
                    .iter()
                    .find(|(old, _)| *old == parent)
                    .map_or(parent, |(_, new)| *new)
            });
            commands.push(Command::Insert(node));
        }
        self.workspace.apply(p.revision, &commands)?;
        self.selected = Some(mapping[0].1);
        self.edited()
    }
    pub fn apply_commands(&mut self, revision: u64, commands: &[Command]) -> Result<Vec<Effect>> {
        if !self.active || self.mode != Mode::Edit {
            return Err(Error::Denied);
        }
        self.workspace.apply(revision, commands)?;
        self.selected = self.selected.filter(|id| {
            self.workspace
                .project()
                .nodes
                .iter()
                .any(|node| node.id == *id)
        });
        self.edited()
    }
    pub(super) fn edited(&mut self) -> Result<Vec<Effect>> {
        let mut effects = Vec::new();
        if let Some(ticket) = self.pending.take() {
            effects.push(Effect::Cancel(ticket));
        }
        self.artifact = None;
        if let Some(review) = self.review.take() {
            effects.push(Effect::CancelReview(review));
        }
        self.clear_review_info();
        self.reviewing = false;
        if self.preview_access != PreviewAccess::Offline {
            effects.push(Effect::PreviewOnline(false));
        }
        self.preview_access = PreviewAccess::Offline;
        self.status = Status::Modified;
        self.capture = None;
        self.menu.close();
        self.field_dirty = false;
        self.prepare()?;
        if let Some(id) = self.selected {
            let _ = self.intent(Intent::Select(id))?;
        }
        self.changed()?;
        effects.push(Effect::Changed {
            project: self.workspace.project().id,
            revision: self.workspace.project().revision,
        });
        Ok(effects)
    }
    pub(super) fn finish_drag(&mut self, capture: Capture) -> Result<Vec<Effect>> {
        let [dx, dy] = [
            capture.current[0] - capture.start[0],
            capture.current[1] - capture.start[1],
        ];
        let (placement, before) = match capture.placement {
            Placement::Absolute {
                width,
                height,
                layer,
                ..
            } => {
                let x = (i32::from(capture.bounds.x) - i32::from(capture.parent_bounds.x) + dx)
                    .clamp(0, i32::from(capture.parent_bounds.w.saturating_sub(width)));
                let y = (i32::from(capture.bounds.y) - i32::from(capture.parent_bounds.y) + dy)
                    .clamp(0, i32::from(capture.parent_bounds.h.saturating_sub(height)));
                (
                    Placement::Absolute {
                        x: x as u16,
                        y: y as u16,
                        width,
                        height,
                        layer,
                    },
                    None,
                )
            }
            Placement::Flow { .. } => {
                let parent = self
                    .workspace
                    .project()
                    .nodes
                    .iter()
                    .find(|n| n.id == capture.parent)
                    .ok_or(Error::Invalid)?;
                let axis = match parent.component {
                    Component::Container(Layout::Flow { axis, .. }) => axis,
                    _ => return Err(Error::Invalid),
                };
                let point = if axis == Axis::Column {
                    capture.current[1] - i32::from(self.layout.canvas.y)
                } else {
                    capture.current[0] - i32::from(self.layout.canvas.x)
                };
                let before = self
                    .plan
                    .nodes()
                    .iter()
                    .filter(|n| n.id != capture.node)
                    .find(|placed| {
                        self.workspace
                            .project()
                            .nodes
                            .iter()
                            .find(|n| n.id == placed.id)
                            .is_some_and(|n| n.parent == Some(capture.parent))
                            && point
                                < if axis == Axis::Column {
                                    i32::from(placed.bounds.y) + i32::from(placed.bounds.height) / 2
                                } else {
                                    i32::from(placed.bounds.x) + i32::from(placed.bounds.width) / 2
                                }
                    })
                    .map(|n| n.id);
                (capture.placement, before)
            }
            Placement::Root => return Err(Error::Denied),
        };
        self.workspace.apply(
            capture.revision,
            &[Command::Move {
                node: capture.node,
                parent: capture.parent,
                placement,
                before,
            }],
        )?;
        self.edited()
    }
}
pub(crate) fn component_name(component: Component) -> &'static str {
    match component {
        Component::Container(Layout::Canvas) => "Canevas",
        Component::Container(_) => "Conteneur",
        Component::Text => "Texte",
        Component::Button => "Bouton",
        Component::Input => "Saisie",
        Component::Toggle => "Interrupteur",
        Component::Slider => "Curseur",
        Component::Image => "Image",
        Component::Gauge => "Jauge",
        Component::Chart => "Graphique",
        Component::List => "Liste",
        Component::Table => "Tableau",
    }
}
