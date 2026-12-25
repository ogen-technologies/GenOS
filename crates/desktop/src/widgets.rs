//! GWP/3: bounded four-column board, stable identities, stacks and local tags.
//! Geometry and bindings only; no widget pixels or service work are retained here.
use crate::data::{Field, Kind};
pub mod tags;
pub use tags::Tags;
pub const CAPACITY: usize = 12;
pub const COLUMNS: usize = 4;
pub const CELLS: usize = CAPACITY * COLUMNS * 2;
pub const VERSION: u16 = 3;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presentation {
    Metric,
    Text,
    Gauge,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Accent {
    Mint,
    Lavender,
    Amber,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Widget {
    pub field: Field,
    pub presentation: Presentation,
    pub accent: Accent,
    pub cell: u8,
    pub span: u8,
    pub height: u8,
    /// Zero is independent; otherwise the lowest member slot plus one.
    pub stack: u8,
    pub tags: Tags,
}
impl Widget {
    pub const fn new(field: Field, cell: u8) -> Self {
        Self {
            field,
            cell,
            span: 1,
            height: 1,
            stack: 0,
            tags: Tags::EMPTY,
            presentation: if matches!(field.kind(), Kind::Text) {
                Presentation::Text
            } else {
                Presentation::Metric
            },
            accent: Accent::Mint,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlanError {
    Version,
    Geometry,
    Overlap,
    Binding,
    Full,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    pub version: u16,
    pub items: [Option<Widget>; CAPACITY],
}
impl Plan {
    pub fn leader(&self, slot: usize) -> Option<usize> {
        let w = self.items.get(slot).copied().flatten()?;
        Some(if w.stack == 0 {
            slot
        } else {
            usize::from(w.stack - 1)
        })
    }
    pub fn members(&self, slot: usize) -> impl Iterator<Item = usize> + '_ {
        let leader = self.leader(slot);
        (0..CAPACITY).filter(move |i| leader.is_some() && self.leader(*i) == leader)
    }
    /// OGDP <= 7 had two columns and fixed-height cards. Validate before migration.
    pub fn migrate_v1(mut self) -> Result<Self, PlanError> {
        let mut used = [false; CAPACITY];
        for w in self.items.iter_mut().flatten() {
            let cell = usize::from(w.cell);
            let span = usize::from(w.span);
            if cell >= CAPACITY
                || !(1..=2).contains(&span)
                || cell % 2 + span > 2
                || cell + span > CAPACITY
            {
                return Err(PlanError::Geometry);
            }
            for flag in &mut used[cell..cell + span] {
                if *flag {
                    return Err(PlanError::Overlap);
                }
                *flag = true;
            }
            w.cell = ((cell / 2) * 8 + (cell % 2) * 2) as u8;
            w.span *= 2;
            w.height = 2;
            w.stack = 0;
        }
        self.version = VERSION;
        Ok(self)
    }
}
pub struct Board {
    plan: Plan,
}
impl Default for Board {
    fn default() -> Self {
        Self::new()
    }
}
impl Board {
    pub const fn new() -> Self {
        let mut items = [None; CAPACITY];
        items[0] = Some(Widget {
            span: 2,
            height: 2,
            ..Widget::new(Field::Uptime, 0)
        });
        items[1] = Some(Widget {
            span: 2,
            height: 2,
            ..Widget::new(Field::Accesses, 2)
        });
        items[2] = Some(Widget {
            span: 2,
            height: 2,
            ..Widget::new(Field::Decisions, 8)
        });
        Self {
            plan: Plan {
                version: VERSION,
                items,
            },
        }
    }
    pub fn items(&self) -> &[Option<Widget>; CAPACITY] {
        &self.plan.items
    }
    pub fn plan(&self) -> Plan {
        self.plan
    }
    fn order(plan: &Plan) -> [usize; CAPACITY] {
        let mut order = [CAPACITY; CAPACITY];
        let mut n = 0;
        for cell in 0..CELLS {
            for (slot, w) in plan.items.iter().enumerate() {
                if w.is_some_and(|w| usize::from(w.cell) == cell) && plan.leader(slot) == Some(slot)
                {
                    order[n] = slot;
                    n += 1;
                }
            }
        }
        order
    }
    fn geometry(w: Widget) -> bool {
        matches!(w.span, 1 | 2 | 4)
            && (1..=2).contains(&w.height)
            && usize::from(w.cell) % COLUMNS + usize::from(w.span) <= COLUMNS
            && usize::from(w.cell) + (usize::from(w.height) - 1) * COLUMNS + usize::from(w.span)
                <= CELLS
    }
    fn footprint(w: Widget) -> impl Iterator<Item = usize> {
        (0..usize::from(w.height)).flat_map(move |row| {
            (0..usize::from(w.span)).map(move |col| usize::from(w.cell) + row * COLUMNS + col)
        })
    }
    fn pack(mut plan: Plan, order: [usize; CAPACITY]) -> Result<Plan, PlanError> {
        let mut used = [false; CELLS];
        for slot in order.into_iter().filter(|s| *s < CAPACITY) {
            let mut w = plan.items[slot].ok_or(PlanError::Geometry)?;
            let cell = (0..CELLS)
                .find(|cell| {
                    w.cell = *cell as u8;
                    Self::geometry(w) && Self::footprint(w).all(|at| !used[at])
                })
                .ok_or(PlanError::Full)?;
            w.cell = cell as u8;
            for at in Self::footprint(w) {
                used[at] = true;
            }
            for i in 0..CAPACITY {
                if plan.leader(i) == Some(slot) {
                    let member = plan.items[i].as_mut().ok_or(PlanError::Geometry)?;
                    member.cell = w.cell;
                    member.span = w.span;
                    member.height = w.height;
                }
            }
        }
        let mut check = Self::new();
        check.apply(plan)?;
        Ok(plan)
    }
    pub fn placement(&self, slot: usize, target_cell: u8) -> Result<Plan, PlanError> {
        let w = self
            .plan
            .items
            .get(slot)
            .copied()
            .flatten()
            .ok_or(PlanError::Geometry)?;
        self.arrangement(slot, target_cell, w.span, w.height)
    }
    /// Pin the edited footprint first, then push collisions in stable order.
    /// Occupied destinations never reject a valid move/size. A dense board
    /// falls back to two-row packing bands, not an unbounded search/backtrack.
    pub fn arrangement(
        &self,
        slot: usize,
        target_cell: u8,
        span: u8,
        height: u8,
    ) -> Result<Plan, PlanError> {
        let slot = self.plan.leader(slot).ok_or(PlanError::Geometry)?;
        let source = self.plan.items[slot].ok_or(PlanError::Geometry)?;
        if usize::from(target_cell) >= CELLS
            || !Self::geometry(Widget {
                cell: 0,
                span,
                height,
                ..source
            })
        {
            return Err(PlanError::Geometry);
        }
        let column = (usize::from(target_cell) % COLUMNS).min(COLUMNS - usize::from(span));
        let row = (usize::from(target_cell) / COLUMNS).min(CELLS / COLUMNS - usize::from(height));
        for compact in [false, true] {
            let row = if compact && height == 2 {
                row / 2 * 2
            } else {
                row
            };
            let mut plan = self.plan;
            let mut used = [false; CELLS];
            let anchor = Widget {
                cell: (row * COLUMNS + column) as u8,
                span,
                height,
                ..source
            };
            for at in Self::footprint(anchor) {
                used[at] = true;
            }
            Self::place_members(&mut plan, slot, anchor);
            let mut order = Self::order(&self.plan);
            if compact {
                // Large aligned rectangles first; every remaining identity can
                // occupy one of the twelve 4×2 bands in the worst case.
                order.sort_unstable_by_key(|i| {
                    self.plan
                        .items
                        .get(*i)
                        .copied()
                        .flatten()
                        .map_or((u8::MAX, u8::MAX, *i), |w| {
                            (8 - w.span * w.height, 2 - w.height, *i)
                        })
                });
            }
            let mut fits = true;
            for other in order.into_iter().filter(|i| *i < CAPACITY && *i != slot) {
                let mut w = plan.items[other].ok_or(PlanError::Geometry)?;
                let start = if compact { 0 } else { usize::from(w.cell) };
                let cell = (start..CELLS).chain(0..start).find(|cell| {
                    w.cell = *cell as u8;
                    Self::geometry(w)
                        && (!compact
                            || (w.height == 1 || (cell / COLUMNS).is_multiple_of(2))
                                && (cell % COLUMNS).is_multiple_of(usize::from(w.span)))
                        && Self::footprint(w).all(|at| !used[at])
                });
                if let Some(cell) = cell {
                    w.cell = cell as u8;
                    for at in Self::footprint(w) {
                        used[at] = true;
                    }
                    Self::place_members(&mut plan, other, w);
                } else {
                    fits = false;
                    break;
                }
            }
            if fits {
                let mut checked = Self::new();
                checked.apply(plan)?;
                return Ok(plan);
            }
        }
        Err(PlanError::Full)
    }
    fn place_members(plan: &mut Plan, leader: usize, geometry: Widget) {
        for i in 0..CAPACITY {
            if plan.leader(i) == Some(leader) {
                let w = plan.items[i].as_mut().expect("validated widget member");
                w.cell = geometry.cell;
                w.span = geometry.span;
                w.height = geometry.height;
            }
        }
    }
    pub fn apply(&mut self, plan: Plan) -> Result<(), PlanError> {
        let plan = match plan.version {
            1 if plan.items.iter().flatten().all(|w| w.tags.is_empty()) => plan.migrate_v1()?,
            2 if plan.items.iter().flatten().all(|w| w.tags.is_empty()) => Plan {
                version: VERSION,
                ..plan
            },
            VERSION => plan,
            _ => return Err(PlanError::Version),
        };
        let mut cells = [None; CELLS];
        for (slot, w) in plan
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, w)| w.map(|w| (i, w)))
        {
            if !Self::geometry(w) {
                return Err(PlanError::Geometry);
            }
            if matches!(w.field.kind(), Kind::Text) != (w.presentation == Presentation::Text) {
                return Err(PlanError::Binding);
            }
            let leader = plan.leader(slot).ok_or(PlanError::Geometry)?;
            if w.stack != 0 {
                let first = plan
                    .items
                    .get(leader)
                    .copied()
                    .flatten()
                    .ok_or(PlanError::Geometry)?;
                if leader > slot
                    || first.stack != w.stack
                    || plan.members(slot).count() < 2
                    || (first.cell, first.span, first.height) != (w.cell, w.span, w.height)
                {
                    return Err(PlanError::Geometry);
                }
            }
            for at in Self::footprint(w) {
                if cells[at].is_some_and(|owner| owner != leader) {
                    return Err(PlanError::Overlap);
                }
                cells[at] = Some(leader);
            }
        }
        self.plan = plan;
        Ok(())
    }
    pub fn add(&mut self, field: Field) -> Result<usize, PlanError> {
        let slot = self
            .plan
            .items
            .iter()
            .position(Option::is_none)
            .ok_or(PlanError::Full)?;
        let mut plan = self.plan;
        plan.items[slot] = Some(Widget::new(field, (CELLS - 8) as u8));
        self.apply(Self::pack(plan, Self::order(&plan))?)?;
        Ok(slot)
    }
    pub fn update(&mut self, index: usize, widget: Option<Widget>) -> Result<(), PlanError> {
        if index >= CAPACITY {
            return Err(PlanError::Geometry);
        }
        let mut plan = self.plan;
        let old = plan.items[index];
        plan.items[index] = widget;
        if let Some(w) = widget {
            if !Self::geometry(Widget { cell: 0, ..w }) {
                return Err(PlanError::Geometry);
            }
            if w.stack != 0 {
                for member in plan
                    .items
                    .iter_mut()
                    .flatten()
                    .filter(|m| m.stack == w.stack)
                {
                    member.span = w.span;
                    member.height = w.height;
                }
            }
        } else if let Some(w) = old.filter(|w| w.stack != 0) {
            Self::normalize_stack(&mut plan, w.stack);
        }
        if let Some(w) = widget {
            let changed_geometry = old
                .is_none_or(|old| (old.cell, old.span, old.height) != (w.cell, w.span, w.height));
            if changed_geometry {
                let candidate = Self { plan }.arrangement(index, w.cell, w.span, w.height)?;
                self.apply(candidate)
            } else {
                self.apply(plan)
            }
        } else {
            self.apply(Self::pack(plan, Self::order(&plan))?)
        }
    }
    fn normalize_stack(plan: &mut Plan, stack: u8) {
        let first = plan
            .items
            .iter()
            .position(|w| w.is_some_and(|w| w.stack == stack));
        let count = plan
            .items
            .iter()
            .flatten()
            .filter(|w| w.stack == stack)
            .count();
        for w in plan.items.iter_mut().flatten().filter(|w| w.stack == stack) {
            w.stack = if count < 2 {
                0
            } else {
                first.unwrap_or(0) as u8 + 1
            };
        }
    }
    /// Merge two whole stacks, using the target's size and location.
    pub fn grouped(&self, source: usize, target: usize) -> Result<Plan, PlanError> {
        let a = self.plan.leader(source).ok_or(PlanError::Geometry)?;
        let b = self.plan.leader(target).ok_or(PlanError::Geometry)?;
        if a == b {
            return Err(PlanError::Geometry);
        }
        let target = self.plan.items[b].ok_or(PlanError::Geometry)?;
        let mut plan = self.plan;
        for i in 0..CAPACITY {
            if matches!(self.plan.leader(i), Some(l) if l == a || l == b) {
                let w = plan.items[i].as_mut().ok_or(PlanError::Geometry)?;
                w.stack = a.min(b) as u8 + 1;
                w.cell = target.cell;
                w.span = target.span;
                w.height = target.height;
            }
        }
        Self::pack(plan, Self::order(&plan))
    }
    pub fn unstack(&mut self, slot: usize) -> Result<(), PlanError> {
        let mut plan = self.plan;
        let w = plan
            .items
            .get_mut(slot)
            .and_then(Option::as_mut)
            .ok_or(PlanError::Geometry)?;
        let stack = w.stack;
        w.stack = 0;
        if stack != 0 {
            Self::normalize_stack(&mut plan, stack);
        }
        self.apply(Self::pack(plan, Self::order(&plan))?)
    }
    pub fn move_to(&mut self, index: usize, cell: u8) -> Result<(), PlanError> {
        self.apply(self.placement(index, cell)?)
    }
}
