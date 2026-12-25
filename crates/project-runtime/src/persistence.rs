//! Memory snapshots and retained-owner accounting. Storage remains a supervisor
//! effect; these methods neither open a vault nor perform I/O.
use super::*;
use core::mem::size_of;
pub const SESSION_BYTES: usize = 4 * gen_studio::DOCUMENT_BYTES;
fn value_heap(v: &Value) -> usize {
    v.bytes() - size_of::<Value>()
}
fn binding_heap(binding: &Binding) -> usize {
    match binding {
        Binding::Constant(v) => value_heap(v),
        Binding::Formula(s) => s.capacity(),
        Binding::Source { path, .. } => {
            path.capacity() * size_of::<alloc::string::String>()
                + path.iter().map(|s| s.capacity()).sum::<usize>()
        }
    }
}
fn op_heap(op: &Op) -> usize {
    match op {
        Op::Set(_, b) | Op::Branch(b, _) | Op::Notify(_, b) => binding_heap(b),
        Op::Parallel(ops) => {
            ops.capacity() * size_of::<Op>() + ops.iter().map(op_heap).sum::<usize>()
        }
        _ => 0,
    }
}
fn reserved_public_and_jobs(project: &Project) -> usize {
    gen_app_contract::scene::segmented::NODE_CAPACITY * size_of::<gen_app_contract::scene::Node>()
        + project.nodes.len()
            * (size_of::<presentation::Window>()
                + size_of::<layout::Placed>()
                + size_of::<[u32; 2]>())
        + JOBS
            * (size_of::<Job>() + DEPTH_LIMIT * size_of::<Frame>() + EFFECTS * size_of::<Waiting>())
        + EVENTS * size_of::<Event>()
}
#[derive(Clone, Copy, Default)]
pub(super) struct Accounting {
    fixed: usize,
    heap: usize,
    persistent: usize,
}
impl Accounting {
    pub(super) fn cleared_values(&mut self, count: usize) {
        self.heap = 0;
        self.persistent = 42 + count * 5;
    }
    pub(super) fn prepare(session: &Session) -> Result<Self> {
        let fixed = size_of::<Session>() + session.program.owned_bytes() - size_of::<Program>()
            + session.procedures.capacity() * size_of::<Procedure>()
            + session
                .procedures
                .iter()
                .map(|p| {
                    p.code.capacity() * size_of::<Op>() + p.code.iter().map(op_heap).sum::<usize>()
                })
                .sum::<usize>()
            + session.values.capacity() * size_of::<ObservedValue>()
            + reserved_public_and_jobs(session.program.project());
        let heap = session
            .values
            .iter()
            .map(|v| value_heap(&v.value))
            .sum::<usize>();
        let mut persistent = 42usize;
        for memory in session
            .program
            .project()
            .memories
            .iter()
            .filter(|m| m.persistent)
        {
            persistent = persistent
                .checked_add(
                    4 + gen_studio::codec::values::value_encoded_bytes(
                        &session.value(memory.id)?.value,
                    )?,
                )
                .ok_or(Error::Capacity)?;
        }
        let accounting = Self {
            fixed,
            heap,
            persistent,
        };
        accounting.validate()?;
        Ok(accounting)
    }
    fn validate(self) -> Result<()> {
        if self
            .fixed
            .checked_add(self.heap)
            .is_none_or(|n| n > SESSION_BYTES)
            || self.persistent > gen_studio::DOCUMENT_BYTES
        {
            Err(Error::Capacity)
        } else {
            Ok(())
        }
    }
    pub(super) fn replacing(self, session: &Session, id: Id, value: &Value) -> Result<Self> {
        let old = session.value(id)?;
        let mut result = Self {
            heap: self
                .heap
                .checked_sub(value_heap(&old.value))
                .and_then(|n| n.checked_add(value_heap(value)))
                .ok_or(Error::Capacity)?,
            ..self
        };
        if session
            .program
            .project()
            .memories
            .iter()
            .any(|m| m.id == id && m.persistent)
        {
            result.persistent = self
                .persistent
                .checked_sub(gen_studio::codec::values::value_encoded_bytes(&old.value)?)
                .and_then(|n| {
                    n.checked_add(gen_studio::codec::values::value_encoded_bytes(value).ok()?)
                })
                .ok_or(Error::Capacity)?;
        }
        result.validate()?;
        Ok(result)
    }
}
impl Session {
    /// Includes full future plan/projection/job bounds. Immutable programme costs
    /// are computed once; each value change only adjusts its owned contribution.
    pub fn retained_bytes(&self) -> usize {
        self.accounting.fixed + self.accounting.heap
    }
    pub fn persistent_bytes(&self) -> usize {
        self.accounting.persistent
    }
    pub fn persist_values(&self) -> Result<Vec<(Id, Value)>> {
        if !self.active {
            return Err(Error::Denied);
        }
        let mut values = Vec::new();
        values
            .try_reserve_exact(
                self.program
                    .project()
                    .memories
                    .iter()
                    .filter(|m| m.persistent)
                    .count(),
            )
            .map_err(|_| Error::Capacity)?;
        for memory in self
            .program
            .project()
            .memories
            .iter()
            .filter(|m| m.persistent)
        {
            values.push((memory.id, self.value(memory.id)?.value.clone()));
        }
        Ok(values)
    }
    /// Startup-only restoration. Validate the whole set and accounting before
    /// replacing anything. Newly declared memories keep their defaults.
    pub fn restore(&mut self, values: &[(Id, Value)], now: u64) -> Result<()> {
        if !self.active
            || !self.jobs.is_empty()
            || self.operation != 0
            || self.values.iter().any(|v| v.quality != Quality::Initial)
        {
            return Err(Error::Denied);
        }
        if now < self.now {
            return Err(Error::Stale);
        }
        if values.len() > MEMORY_LIMIT {
            return Err(Error::Capacity);
        }
        let mut accounting = self.accounting;
        for (i, (id, value)) in values.iter().enumerate() {
            let memory = self
                .program
                .project()
                .memories
                .iter()
                .find(|m| m.id == *id && m.persistent)
                .ok_or(Error::Missing(*id))?;
            if values[..i].iter().any(|(previous, _)| previous == id) {
                return Err(Error::Duplicate(*id));
            }
            value.validate()?;
            if !memory.kind.accepts(value) {
                return Err(Error::Type);
            }
            self.value(*id)?
                .revision
                .checked_add(1)
                .ok_or(Error::Capacity)?;
            accounting = accounting.replacing(self, *id, value)?;
        }
        for (id, value) in values {
            let current = self
                .values
                .iter_mut()
                .find(|v| v.id == *id)
                .ok_or(Error::Missing(*id))?;
            current.value.erase();
            current.value = value.clone();
            current.revision += 1;
            current.observed_ms = now;
            current.quality = Quality::Good;
        }
        self.accounting = accounting;
        self.now = now;
        self.projection_dirty = true;
        Ok(())
    }
}
