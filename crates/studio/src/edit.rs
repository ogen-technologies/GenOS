//! Atomic, revision-checked commands; AI and manual editing use this same API.
use crate::*;
use alloc::vec::Vec;
use gen_app_contract::Text;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Rename(Text<48>),
    SetVersion(u64),
    Insert(Node),
    Remove(Id),
    Move {
        node: Id,
        parent: Id,
        placement: Placement,
        before: Option<Id>,
    },
    SetProperty {
        node: Id,
        property: Property,
        value: Binding,
    },
    SetLabel {
        node: Id,
        label: Text<96>,
    },
    SetAction {
        node: Id,
        action: Option<Id>,
    },
    AddPage {
        page: Page,
        root: Node,
    },
    RemovePage(Id),
    AddProvider(Provider),
    SetProvider(Provider),
    SetConnection(Connection),
    SetRequest(Request),
    SetMemory(Memory),
    SetController(Controller),
}
impl Drop for Command {
    fn drop(&mut self) {
        match self {
            Self::Rename(text) => text.clear(),
            Self::SetLabel { label, .. } => label.clear(),
            Self::AddPage { page, .. } => page.title.clear(),
            Self::AddProvider(provider) | Self::SetProvider(provider) => provider.name.clear(),
            Self::SetConnection(connection) => {
                connection.name.clear();
                connection.host.clear();
            }
            Self::SetRequest(request) => match &mut request.kind {
                RequestKind::Http { path, .. } | RequestKind::WebSocket { path, .. } => {
                    path.clear()
                }
                RequestKind::Mqtt { topic, .. } => topic.clear(),
                _ => {}
            },
            Self::SetMemory(memory) => memory.name.clear(),
            Self::SetController(controller) => controller.name.clear(),
            _ => {}
        }
    }
}
struct Past {
    project: Project,
    bytes: usize,
}
pub struct Workspace {
    project: Project,
    undo: Vec<Past>,
    redo: Vec<Past>,
    history_bytes: usize,
}
impl Workspace {
    pub fn new(project: Project) -> Result<Self> {
        validate::project(&project)?;
        if codec::owned_bytes(&project) > 4 * DOCUMENT_BYTES {
            return Err(Error::Capacity);
        }
        Ok(Self {
            project,
            undo: Vec::new(),
            redo: Vec::new(),
            history_bytes: 0,
        })
    }
    pub fn project(&self) -> &Project {
        &self.project
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn history_bytes(&self) -> usize {
        self.history_bytes
    }
    pub fn apply(&mut self, revision: u64, commands: &[Command]) -> Result<u64> {
        self.current(revision)?;
        if commands.is_empty() || commands.len() > PATCH_LIMIT {
            return Err(Error::Capacity);
        }
        let next = revision.checked_add(1).ok_or(Error::Capacity)?;
        let mut candidate = self.project.clone();
        for command in commands {
            apply(&mut candidate, command)?;
        }
        candidate.revision = next;
        validate::project(&candidate)?;
        if codec::owned_bytes(&candidate) > 4 * DOCUMENT_BYTES {
            return Err(Error::Capacity);
        }
        // Encoding also proves the portable byte bound before commit.
        let _ = codec::encode(&candidate)?;
        for v in self.redo.drain(..) {
            self.history_bytes -= v.bytes;
        }
        let old = core::mem::replace(&mut self.project, candidate);
        let bytes = codec::owned_bytes(&old);
        self.undo.push(Past {
            project: old,
            bytes,
        });
        self.history_bytes += bytes;
        self.trim();
        Ok(next)
    }
    pub fn undo(&mut self, revision: u64) -> Result<u64> {
        self.restore(revision, true)
    }
    pub fn redo(&mut self, revision: u64) -> Result<u64> {
        self.restore(revision, false)
    }
    fn restore(&mut self, revision: u64, undo: bool) -> Result<u64> {
        self.current(revision)?;
        let next = revision.checked_add(1).ok_or(Error::Capacity)?;
        let saved = if undo {
            self.undo.pop()
        } else {
            self.redo.pop()
        }
        .ok_or(Error::Missing(Id(0)))?;
        self.history_bytes -= saved.bytes;
        let mut candidate = saved.project;
        candidate.revision = next;
        candidate.serial = candidate.serial.max(self.project.serial);
        let old = core::mem::replace(&mut self.project, candidate);
        let bytes = codec::owned_bytes(&old);
        let past = Past {
            project: old,
            bytes,
        };
        if undo {
            self.redo.push(past);
        } else {
            self.undo.push(past);
        }
        self.history_bytes += bytes;
        self.trim();
        Ok(next)
    }
    fn current(&self, revision: u64) -> Result<()> {
        if revision != self.project.revision {
            Err(Error::Stale)
        } else {
            Ok(())
        }
    }
    fn trim(&mut self) {
        while self.history_bytes > HISTORY_BYTES
            || self.undo.len() + self.redo.len() > HISTORY_ENTRIES
        {
            let old = if !self.undo.is_empty() {
                self.undo.remove(0)
            } else {
                self.redo.remove(0)
            };
            self.history_bytes -= old.bytes;
        }
    }
}
fn fresh(p: &mut Project, id: Id) -> Result<()> {
    if id.0 <= p.serial {
        return Err(Error::Duplicate(id));
    }
    p.serial = id.0;
    Ok(())
}
fn apply(p: &mut Project, command: &Command) -> Result<()> {
    match command {
        Command::Rename(name) => p.name = *name,
        Command::SetVersion(version) => {
            if *version <= p.version {
                return Err(Error::Stale);
            }
            p.version = *version;
        }
        Command::Insert(node) => {
            fresh(p, node.id)?;
            p.nodes.push(node.clone());
        }
        Command::Remove(id) => {
            if p.pages.iter().any(|page| page.root == *id) {
                return Err(Error::Denied);
            }
            if !p.nodes.iter().any(|n| n.id == *id) {
                return Err(Error::Missing(*id));
            }
            let mut removed = alloc::vec![*id];
            for _ in 0..DEPTH_LIMIT {
                let old = removed.len();
                for n in &p.nodes {
                    if n.parent.is_some_and(|parent| removed.contains(&parent))
                        && !removed.contains(&n.id)
                    {
                        removed.push(n.id);
                    }
                }
                if old == removed.len() {
                    break;
                }
            }
            p.nodes.retain(|n| !removed.contains(&n.id));
        }
        Command::Move {
            node,
            parent,
            placement,
            before,
        } => {
            if p.pages.iter().any(|page| page.root == *node) {
                return Err(Error::Denied);
            }
            if let Some(id) = before
                && (id == node
                    || !p
                        .nodes
                        .iter()
                        .any(|n| n.id == *id && n.parent == Some(*parent)))
            {
                return Err(Error::Invalid);
            }
            let i = p
                .nodes
                .iter()
                .position(|n| n.id == *node)
                .ok_or(Error::Missing(*node))?;
            let mut n = p.nodes.remove(i);
            n.parent = Some(*parent);
            n.placement = *placement;
            let at = before
                .and_then(|id| p.nodes.iter().position(|n| n.id == id))
                .unwrap_or(p.nodes.len());
            p.nodes.insert(at, n);
        }
        Command::SetProperty {
            node,
            property,
            value,
        } => {
            let n = p
                .nodes
                .iter_mut()
                .find(|n| n.id == *node)
                .ok_or(Error::Missing(*node))?;
            if let Some((_, binding)) = n.properties.iter_mut().find(|(k, _)| k == property) {
                *binding = value.clone();
            } else {
                n.properties.push((*property, value.clone()));
            }
        }
        Command::SetLabel { node, label } => {
            p.nodes
                .iter_mut()
                .find(|n| n.id == *node)
                .ok_or(Error::Missing(*node))?
                .label = *label
        }
        Command::SetAction { node, action } => {
            p.nodes
                .iter_mut()
                .find(|n| n.id == *node)
                .ok_or(Error::Missing(*node))?
                .action = *action
        }
        Command::AddPage { page, root } => {
            fresh(p, page.id)?;
            fresh(p, root.id)?;
            p.pages.push(page.clone());
            p.nodes.push(root.clone());
        }
        Command::RemovePage(id) => {
            if p.pages.len() <= 1 || p.entry == *id {
                return Err(Error::Denied);
            }
            let root = p
                .pages
                .iter()
                .find(|v| v.id == *id)
                .ok_or(Error::Missing(*id))?
                .root;
            p.pages.retain(|v| v.id != *id);
            let mut remove = alloc::vec![root];
            for _ in 0..DEPTH_LIMIT {
                for n in &p.nodes {
                    if n.parent.is_some_and(|parent| remove.contains(&parent))
                        && !remove.contains(&n.id)
                    {
                        remove.push(n.id);
                    }
                }
            }
            p.nodes.retain(|n| !remove.contains(&n.id));
        }
        Command::AddProvider(v) => {
            fresh(p, v.id)?;
            p.providers.push(v.clone());
        }
        Command::SetProvider(v) => {
            if let Some(old) = p.providers.iter_mut().find(|old| old.id == v.id) {
                *old = v.clone();
            } else {
                fresh(p, v.id)?;
                p.providers.push(v.clone());
            }
        }
        Command::SetConnection(v) => {
            if let Some(old) = p.connections.iter_mut().find(|old| old.id == v.id) {
                *old = v.clone();
            } else {
                fresh(p, v.id)?;
                p.connections.push(v.clone());
            }
        }
        Command::SetRequest(v) => {
            if let Some(old) = p.requests.iter_mut().find(|old| old.id == v.id) {
                *old = v.clone();
            } else {
                fresh(p, v.id)?;
                p.requests.push(v.clone());
            }
        }
        Command::SetMemory(v) => {
            if let Some(old) = p.memories.iter_mut().find(|old| old.id == v.id) {
                *old = v.clone();
            } else {
                fresh(p, v.id)?;
                p.memories.push(v.clone());
            }
        }
        Command::SetController(v) => {
            if let Some(old) = p.controllers.iter_mut().find(|old| old.id == v.id) {
                *old = v.clone();
            } else {
                fresh(p, v.id)?;
                p.controllers.push(v.clone());
            }
        }
    }
    Ok(())
}
