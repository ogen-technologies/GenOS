//! Vertical document extent. Logical coordinates remain u16 and are never
//! silently wrapped; larger documents require pages or virtualized data widgets.
use super::*;
pub(super) fn required(project: &Project, id: Id, axis: Axis, depth: usize) -> Result<u32> {
    if depth > DEPTH_LIMIT {
        return Err(Error::Cycle(id));
    }
    let node = project
        .nodes
        .iter()
        .find(|n| n.id == id)
        .ok_or(Error::Missing(id))?;
    let Component::Container(layout) = node.component else {
        return Ok(0);
    };
    let mut extent = 0u32;
    let mut count = 0u32;
    for child in project.nodes.iter().filter(|n| n.parent == Some(id)) {
        let child_extent = required(project, child.id, axis, depth + 1)?;
        match (layout, child.placement) {
            (
                Layout::Canvas,
                Placement::Absolute {
                    x,
                    y,
                    width,
                    height,
                    ..
                },
            ) => {
                let (start, size) = if axis == Axis::Row {
                    (x, width)
                } else {
                    (y, height)
                };
                extent = extent.max(
                    u32::from(start)
                        .checked_add(u32::from(size))
                        .ok_or(Error::Capacity)?,
                );
            }
            (Layout::Flow { axis: flow, .. }, Placement::Flow { minimum, .. }) => {
                let minimum =
                    u32::from(minimum[usize::from(axis == Axis::Column)]).max(child_extent);
                extent = if axis == flow {
                    extent.checked_add(minimum).ok_or(Error::Capacity)?
                } else {
                    extent.max(minimum)
                };
            }
            _ => return Err(Error::Invalid),
        }
        count += 1;
    }
    if let Layout::Flow {
        axis: flow,
        gap,
        padding,
    } = layout
    {
        extent = extent
            .checked_add(u32::from(padding) * 2)
            .and_then(|n| {
                n.checked_add(if flow == axis {
                    count.saturating_sub(1) * u32::from(gap)
                } else {
                    0
                })
            })
            .ok_or(Error::Capacity)?;
    }
    Ok(extent)
}
impl Plan {
    pub fn prepare_scroll(
        project: &Project,
        page: Id,
        width: u16,
        viewport_height: u16,
    ) -> Result<Self> {
        let mut plan = Self::prepare(project, page, width, viewport_height)?;
        plan.scroll = true;
        plan.reconfigure_document(project, page, width, viewport_height)?;
        Ok(plan)
    }
    pub fn reconfigure_scroll(
        &mut self,
        source: &impl Source,
        page: Id,
        width: u16,
        viewport_height: u16,
    ) -> Result<()> {
        let project = source.layout_project();
        if self.source != project.id || self.revision != project.revision {
            return Err(Error::Stale);
        }
        self.scroll = true;
        self.reconfigure_document(project, page, width, viewport_height)
    }
    fn reconfigure_document(
        &mut self,
        project: &Project,
        page: Id,
        width: u16,
        viewport_height: u16,
    ) -> Result<()> {
        let root = project
            .pages
            .iter()
            .find(|p| p.id == page)
            .ok_or(Error::Missing(page))?
            .root;
        let index = project
            .nodes
            .iter()
            .position(|n| n.id == root)
            .ok_or(Error::Missing(root))?;
        let document = u16::try_from(
            self.intrinsic.get(index).ok_or(Error::Invalid)?[1].max(u32::from(viewport_height)),
        )
        .map_err(|_| Error::Capacity)?;
        if width == 0 || viewport_height == 0 {
            return Err(Error::Invalid);
        }
        self.nodes.clear();
        self.place(
            project,
            root,
            Rect {
                x: 0,
                y: 0,
                width,
                height: document,
            },
            0,
        )?;
        self.width = width;
        self.height = viewport_height;
        self.page = page;
        Ok(())
    }
    pub fn content_height(&self) -> u16 {
        self.nodes
            .first()
            .map_or(self.height, |node| node.bounds.height)
    }
}
