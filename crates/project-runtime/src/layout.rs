//! Retained public geometry, shared by the editor preview and installed app.
use alloc::vec::Vec;
use gen_studio::*;
mod scroll;
mod sealed {
    pub trait Source {}
    impl Source for gen_studio::Workspace {}
    impl Source for gen_studio::Program {}
}
/// These owners validate every structural revision and expose only immutable
/// projects. Resize never repeats the allocating document validator.
pub trait Source: sealed::Source {
    fn layout_project(&self) -> &Project;
}
impl Source for Workspace {
    fn layout_project(&self) -> &Project {
        self.project()
    }
}
impl Source for Program {
    fn layout_project(&self) -> &Project {
        self.project()
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placed {
    pub id: Id,
    pub bounds: Rect,
}
pub struct Plan {
    nodes: Vec<Placed>,
    width: u16,
    height: u16,
    page: Id,
    source: [u8; 32],
    revision: u64,
    intrinsic: Vec<[u32; 2]>,
    scroll: bool,
}
impl Plan {
    pub fn prepare(project: &Project, page: Id, width: u16, height: u16) -> Result<Self> {
        validate::project(project)?;
        if width == 0 || height == 0 {
            return Err(Error::Invalid);
        }
        let root = project
            .pages
            .iter()
            .find(|p| p.id == page)
            .ok_or(Error::Missing(page))?
            .root;
        let mut plan = Self {
            nodes: Vec::new(),
            width,
            height,
            page,
            source: project.id,
            revision: project.revision,
            intrinsic: Vec::new(),
            scroll: false,
        };
        plan.intrinsic
            .try_reserve_exact(project.nodes.len())
            .map_err(|_| Error::Capacity)?;
        for node in &project.nodes {
            plan.intrinsic.push([
                scroll::required(project, node.id, Axis::Row, 0)?,
                scroll::required(project, node.id, Axis::Column, 0)?,
            ]);
        }
        plan.nodes
            .try_reserve_exact(project.nodes.len())
            .map_err(|_| Error::Capacity)?;
        plan.place(
            project,
            root,
            Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            0,
        )?;
        Ok(plan)
    }
    /// Reflow a validated, unchanged source into its retained node allocation.
    pub fn reconfigure(
        &mut self,
        source: &impl Source,
        page: Id,
        width: u16,
        height: u16,
    ) -> Result<()> {
        let project = source.layout_project();
        if self.source != project.id || self.revision != project.revision {
            return Err(Error::Stale);
        }
        if width == 0 || height == 0 {
            return Err(Error::Invalid);
        }
        if project.nodes.len() > self.nodes.capacity() {
            return Err(Error::Capacity);
        }
        let root = project
            .pages
            .iter()
            .find(|p| p.id == page)
            .ok_or(Error::Missing(page))?
            .root;
        self.nodes.clear();
        self.place(
            project,
            root,
            Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            0,
        )?;
        self.width = width;
        self.height = height;
        self.page = page;
        Ok(())
    }
    fn minimum(&self, p: &Project, node: &Node, axis: Axis, minimum: u16) -> Result<u32> {
        if !self.scroll {
            return Ok(u32::from(minimum));
        }
        let index = p
            .nodes
            .iter()
            .position(|n| n.id == node.id)
            .ok_or(Error::Missing(node.id))?;
        Ok(u32::from(minimum).max(
            self.intrinsic.get(index).ok_or(Error::Invalid)?[usize::from(axis == Axis::Column)],
        ))
    }
    pub fn nodes(&self) -> &[Placed] {
        &self.nodes
    }
    pub fn viewport(&self) -> (u16, u16) {
        (self.width, self.height)
    }
    pub fn page(&self) -> Id {
        self.page
    }
    pub fn hit(&self, x: u16, y: u16) -> Option<Id> {
        self.nodes
            .iter()
            .rev()
            .find(|p| {
                x >= p.bounds.x
                    && y >= p.bounds.y
                    && u32::from(x) < u32::from(p.bounds.x) + u32::from(p.bounds.width)
                    && u32::from(y) < u32::from(p.bounds.y) + u32::from(p.bounds.height)
            })
            .map(|p| p.id)
    }
    fn place(&mut self, p: &Project, id: Id, bounds: Rect, depth: usize) -> Result<()> {
        if depth > DEPTH_LIMIT || self.nodes.len() == NODE_LIMIT {
            return Err(Error::Capacity);
        }
        self.nodes.push(Placed { id, bounds });
        let node = p
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or(Error::Missing(id))?;
        let Component::Container(layout) = node.component else {
            return Ok(());
        };
        match layout {
            Layout::Canvas => {
                for child in p.nodes.iter().filter(|n| n.parent == Some(id)) {
                    let Placement::Absolute {
                        x,
                        y,
                        width,
                        height,
                        ..
                    } = child.placement
                    else {
                        return Err(Error::Invalid);
                    };
                    if x < bounds.width && y < bounds.height {
                        self.place(
                            p,
                            child.id,
                            Rect {
                                x: bounds.x.checked_add(x).ok_or(Error::Capacity)?,
                                y: bounds.y.checked_add(y).ok_or(Error::Capacity)?,
                                width: width.min(bounds.width - x),
                                height: height.min(bounds.height - y),
                            },
                            depth + 1,
                        )?;
                    }
                }
            }
            Layout::Flow { axis, gap, padding } => {
                let count = p.nodes.iter().filter(|n| n.parent == Some(id)).count();
                if count == 0 {
                    return Ok(());
                }
                let axis_index = usize::from(axis == Axis::Column);
                let size = [bounds.width, bounds.height];
                let inset = padding.saturating_mul(2);
                let available = u32::from(size[axis_index].saturating_sub(inset));
                let gaps = u32::from(gap) * (count as u32 - 1);
                let mut minimum = 0u32;
                let mut weight = 0u32;
                for child in p.nodes.iter().filter(|n| n.parent == Some(id)) {
                    if let Placement::Flow {
                        weight: w,
                        minimum: m,
                    } = child.placement
                    {
                        minimum = minimum
                            .checked_add(self.minimum(p, child, axis, m[axis_index])?)
                            .ok_or(Error::Capacity)?;
                        weight += u32::from(w);
                    } else {
                        return Err(Error::Invalid);
                    }
                }
                let extra = available.saturating_sub(gaps.saturating_add(minimum));
                let mut at = u32::from(padding);
                let mut distributed = 0u32;
                let mut cumulative = 0u32;
                for child in p.nodes.iter().filter(|n| n.parent == Some(id)) {
                    let Placement::Flow {
                        weight: w,
                        minimum: m,
                    } = child.placement
                    else {
                        return Err(Error::Invalid);
                    };
                    cumulative += u32::from(w);
                    let share = if weight == 0 {
                        0
                    } else {
                        (u64::from(extra) * u64::from(cumulative) / u64::from(weight)) as u32
                    };
                    let length = self.minimum(p, child, axis, m[axis_index])? + share - distributed;
                    distributed = share;
                    let extent = u32::from(size[axis_index].saturating_sub(padding));
                    if at < extent && length != 0 {
                        let cross = size[1 - axis_index].saturating_sub(inset);
                        let start = u16::try_from(at).map_err(|_| Error::Capacity)?;
                        let length =
                            u16::try_from(length.min(extent - at)).map_err(|_| Error::Capacity)?;
                        let rect = if axis == Axis::Column {
                            Rect {
                                x: bounds.x.checked_add(padding).ok_or(Error::Capacity)?,
                                y: bounds.y.checked_add(start).ok_or(Error::Capacity)?,
                                width: cross,
                                height: length,
                            }
                        } else {
                            Rect {
                                x: bounds.x.checked_add(start).ok_or(Error::Capacity)?,
                                y: bounds.y.checked_add(padding).ok_or(Error::Capacity)?,
                                width: length,
                                height: cross,
                            }
                        };
                        if cross != 0 {
                            self.place(p, child.id, rect, depth + 1)?;
                        }
                    }
                    at = at
                        .checked_add(length)
                        .and_then(|v| v.checked_add(u32::from(gap)))
                        .ok_or(Error::Capacity)?;
                }
            }
        }
        Ok(())
    }
}
