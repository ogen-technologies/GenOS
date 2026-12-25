//! Supervisor-owned personal documents. The index and affected document are
//! committed together. App IDs, package filenames and disk offsets never
//! select this namespace. V1 and V2 use the same authenticated object API.
use super::*;
use alloc::string::String;
use core::fmt::Write;
use gen_storage::{ObjectId, WritePlan};
use gen_system::{
    account::ProfileId,
    terminal::{FileOp as Op, PATH},
};
type Data = Zeroizing<String>;
type Result<T> = core::result::Result<T, AppError>;
const OWNER: AppId = {
    let mut b = [0; 32];
    b[31] = 245;
    AppId(b)
};
const FILES: usize = 64;
const DIRECTORY: u8 = 255;
const MAGIC: &[u8; 5] = b"OGFS\x01";
const _: () = assert!(FILES * (PATH + 4) + 5 <= gen_crypto::MAX_RECORD);
fn data(s: &str) -> Data {
    Zeroizing::new(String::from(s))
}
fn valid(p: &str, root: &str) -> bool {
    p == root
        || p.len() <= PATH
            && gen_system::terminal::visible_literal(p)
            && child(p, root).is_some_and(|path| {
                path.split('/').all(|component| {
                    !matches!(component, "" | "." | "..")
                        && component.trim() == component
                        && component.len() <= 64
                })
            })
}
#[derive(Clone)]
struct Entry {
    path: Data,
    id: u8,
    size: usize,
}
#[derive(Clone)]
struct Index {
    root: &'static str,
    items: Vec<Entry>,
}
enum Change {
    None,
    Index,
    Put(u8, Data),
    Remove(u8),
}
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |x| x.0)
}
fn child<'a>(p: &'a str, root: &str) -> Option<&'a str> {
    p.strip_prefix(root)?.strip_prefix('/')
}
impl Index {
    fn new(root: &'static str) -> Self {
        let mut i = Self {
            root,
            items: Vec::new(),
        };
        if root == "/home" {
            for p in [
                "/home/Documents",
                "/home/Downloads",
                "/home/Pictures",
                "/home/Projects",
                "/home/Scripts",
            ] {
                i.items.push(Entry {
                    path: data(p),
                    id: DIRECTORY,
                    size: 0,
                });
            }
        }
        i
    }
    fn at(&self, p: &str) -> Result<usize> {
        self.items
            .iter()
            .position(|e| e.path.as_str() == p)
            .ok_or(AppError::NotFound)
    }
    fn dir(&self, p: &str) -> bool {
        p == self.root || self.at(p).is_ok_and(|i| self.items[i].id == DIRECTORY)
    }
    fn validate(&self) -> Result<()> {
        for (i, e) in self.items.iter().enumerate() {
            if !valid(&e.path, self.root)
                || !self.dir(parent(&e.path))
                || (e.id != DIRECTORY && e.id as usize >= FILES)
                || e.size > gen_crypto::MAX_RECORD
                || (e.id == DIRECTORY && e.size != 0)
                || self.items[..i]
                    .iter()
                    .any(|o| o.path == e.path || o.id != DIRECTORY && o.id == e.id)
            {
                return Err(AppError::Invalid);
            }
        }
        Ok(())
    }
    fn decode(bytes: &[u8]) -> Result<Self> {
        let mut rest = bytes.strip_prefix(MAGIC).ok_or(AppError::Storage)?;
        let mut index = Self {
            root: "/home",
            items: Vec::new(),
        };
        while !rest.is_empty() {
            if rest.len() < 4 || index.items.len() == FILES {
                return Err(AppError::Storage);
            }
            let n = rest[0] as usize;
            let name = core::str::from_utf8(rest.get(4..4 + n).ok_or(AppError::Storage)?)
                .map_err(|_| AppError::Storage)?;
            index.items.push(Entry {
                path: data(name),
                id: rest[1],
                size: u16::from_le_bytes([rest[2], rest[3]]) as usize,
            });
            rest = &rest[4 + n..];
        }
        index.validate().map_err(|_| AppError::Storage)?;
        Ok(index)
    }
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(
            MAGIC.len() + self.items.len() * (PATH + 4),
        ));
        out.extend_from_slice(MAGIC);
        for e in &self.items {
            out.extend_from_slice(&[e.path.len() as u8, e.id]);
            out.extend_from_slice(&(e.size as u16).to_le_bytes());
            out.extend_from_slice(e.path.as_bytes());
        }
        out
    }
    fn insert(&mut self, p: &str, dir: bool) -> Result<usize> {
        if self.items.len() >= FILES {
            return Err(AppError::Capacity);
        }
        if self.at(p).is_ok() || !self.dir(parent(p)) {
            return Err(AppError::Invalid);
        }
        let id = if dir {
            DIRECTORY
        } else {
            (0..FILES as u8)
                .find(|n| !self.items.iter().any(|e| e.id == *n))
                .ok_or(AppError::Capacity)?
        };
        self.items.push(Entry {
            path: data(p),
            id,
            size: 0,
        });
        Ok(self.items.len() - 1)
    }
    fn apply(
        &mut self,
        op: Op<'_>,
        mut load: impl FnMut(u8) -> Result<Data>,
    ) -> Result<(Data, Change)> {
        let mut out = data("");
        let (p, b) = match op {
            Op::List(p)
            | Op::Tree(p)
            | Op::Directory(p)
            | Op::Touch(p)
            | Op::Write(p, ..)
            | Op::Stat(p)
            | Op::Read(p)
            | Op::Remove(p)
            | Op::Mkdir(p) => (p, None),
            Op::Copy(a, b) | Op::Move(a, b) => (a, Some(b)),
        };
        if !valid(p, self.root) || b.is_some_and(|b| !valid(b, self.root)) {
            return Err(AppError::Denied);
        }
        let read = |e: &Entry, load: &mut dyn FnMut(u8) -> Result<Data>| {
            if e.id == DIRECTORY {
                return Err(AppError::Invalid);
            }
            // The path already resolved in the authenticated index. A missing
            // object here is inconsistent storage, not a miss in the namespace.
            let d = load(e.id).map_err(|error| match error {
                AppError::NotFound => AppError::Storage,
                other => other,
            })?;
            if d.len() != e.size {
                return Err(AppError::Storage);
            }
            Ok(d)
        };
        let change = match op {
            Op::Stat(_) => {
                if self.dir(p) {
                    out.push_str("dossier\n")
                } else {
                    writeln!(out, "fichier · {} octets", self.items[self.at(p)?].size).unwrap()
                }
                Change::None
            }
            Op::List(_) | Op::Tree(_) | Op::Directory(_) => {
                if !self.dir(p) {
                    return Err(AppError::NotFound);
                }
                if !matches!(op, Op::Directory(_)) {
                    self.items.sort_unstable_by(|a, b| a.path.cmp(&b.path));
                    for e in &self.items {
                        if let Some(name) = child(&e.path, p)
                            && (matches!(op, Op::Tree(_)) || !name.contains('/'))
                        {
                            out.push_str(name);
                            if e.id == DIRECTORY {
                                out.push('/')
                            }
                            out.push('\n')
                        }
                    }
                }
                Change::None
            }
            Op::Read(_) => {
                out = read(&self.items[self.at(p)?], &mut load)?;
                Change::None
            }
            Op::Mkdir(_) => {
                self.insert(p, true)?;
                Change::Index
            }
            Op::Remove(_) => {
                let i = self.at(p)?;
                if self.items.iter().any(|e| child(&e.path, p).is_some()) {
                    return Err(AppError::Denied);
                }
                match self.items.remove(i).id {
                    DIRECTORY => Change::Index,
                    id => Change::Remove(id),
                }
            }
            Op::Move(_, b) => {
                let i = self.at(p)?;
                if self.at(b).is_ok() || !self.dir(parent(b)) || child(b, p).is_some() {
                    return Err(AppError::Invalid);
                }
                self.items[i].path = data(b);
                for e in &mut self.items {
                    if let Some(sub) = child(&e.path, p) {
                        let mut path = data(b);
                        path.push('/');
                        path.push_str(sub);
                        e.path = path;
                    }
                }
                self.validate()?;
                Change::Index
            }
            Op::Copy(_, b) => {
                let d = read(&self.items[self.at(p)?], &mut load)?;
                let k = self.insert(b, false)?;
                self.items[k].size = d.len();
                Change::Put(self.items[k].id, d)
            }
            Op::Touch(_) | Op::Write(..) => {
                if self.dir(p) {
                    return Err(AppError::Invalid);
                }
                let existing = self.at(p).ok();
                if existing.is_some() && matches!(op, Op::Touch(_)) {
                    return Ok((out, Change::None));
                }
                let i = if let Some(i) = existing {
                    i
                } else {
                    self.insert(p, false)?
                };
                let entry = &mut self.items[i];
                let mut d = if existing.is_some() && matches!(op, Op::Write(_, _, true)) {
                    read(entry, &mut load)?
                } else {
                    data("")
                };
                if let Op::Write(_, s, _) = op {
                    if d.len().saturating_add(s.len()) > gen_crypto::MAX_RECORD {
                        return Err(AppError::Capacity);
                    }
                    d.push_str(s)
                }
                entry.size = d.len();
                Change::Put(entry.id, d)
            }
        };
        Ok((out, change))
    }
}
/// Per-login scratch volume. It cannot accidentally fall back to the disk.
pub struct Volatile {
    index: Index,
    contents: Vec<(u8, Data)>,
}
impl Volatile {
    pub fn new(guest_home: bool) -> Self {
        Self {
            index: Index::new(if guest_home { "/home" } else { "/tmp" }),
            contents: Vec::new(),
        }
    }
    pub fn apply(&mut self, op: Op<'_>) -> Result<Data> {
        let mut next = self.index.clone();
        let (out, change) = next.apply(op, |id| {
            self.contents
                .iter()
                .find(|f| f.0 == id)
                .map(|p| p.1.clone())
                .ok_or(AppError::Storage)
        })?;
        match change {
            Change::Put(id, d) => {
                self.contents.retain(|p| p.0 != id);
                self.contents.push((id, d))
            }
            Change::Remove(id) => self.contents.retain(|p| p.0 != id),
            Change::Index => {}
            Change::None => return Ok(out),
        }
        self.index = next;
        Ok(out)
    }
}
impl<D: BlockDevice> Runtime<D> {
    /// Only the trusted supervisor may select a document. No generic path syscall.
    pub fn home(&mut self, op: Op<'_>) -> Result<Data> {
        let result = self.home_inner(op);
        if matches!(result, Err(AppError::Authentication | AppError::Storage)) {
            self.invalidate_private_state()
        }
        result
    }
    fn home_inner(&mut self, op: Op<'_>) -> Result<Data> {
        self.key()?;
        if !self.setup_complete() || self.temporary_data() {
            return Err(AppError::Denied);
        }
        let profile = ProfileId(self.header.as_ref().ok_or(AppError::Locked)?.profile);
        let scope = session::local_scope(profile, OWNER);
        let root = session::scoped_object(scope, 0);
        let key = |id: u8| session::scoped_object(scope, u32::from(id) + 1);
        let load = |this: &mut Self, id: ObjectId| -> Result<Zeroizing<Vec<u8>>> {
            this.checkpoint()?;
            let value = this.store.read(id).map_err(storage)?;
            this.checkpoint()?;
            this.vault.as_mut().ok_or(AppError::Locked)?.decrypt_scoped(
                &scope,
                &id.0,
                value.revision,
                &value.bytes,
            )
        };
        let mut index = if self.store.contains(root) {
            Index::decode(&load(self, root)?)?
        } else {
            Index::new("/home")
        };
        let (out, change) = index.apply(op, |id| {
            let v = load(self, key(id))?;
            Ok(data(
                core::str::from_utf8(&v).map_err(|_| AppError::Storage)?,
            ))
        })?;
        if matches!(change, Change::None) {
            return Ok(out);
        }
        let mut plan = WritePlan::new();
        let limit = self.key()?.record_ciphertext_limit()?;
        plan.reserve(root, limit).map_err(storage)?;
        if let Change::Put(id, _) = &change {
            plan.reserve(key(*id), limit).map_err(storage)?
        }
        self.checkpoint()?;
        let probe = self.operation_probe;
        let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
        let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
        let rev = tx.revision();
        let mut put = |id: ObjectId, bytes: &[u8]| -> Result<()> {
            let ciphertext = Zeroizing::new(vault.encrypt_scoped(&scope, &id.0, rev, bytes)?);
            if probe.is_some_and(|f| !f()) {
                return Err(AppError::StaleInstance);
            }
            tx.put(id, &ciphertext).map_err(storage)
        };
        put(root, &index.encode())?;
        match change {
            Change::Put(id, s) => put(key(id), s.as_bytes())?,
            Change::Remove(id) => tx.remove(key(id)),
            _ => {}
        }
        if probe.is_some_and(|f| !f()) {
            return Err(AppError::StaleInstance);
        }
        tx.commit().map_err(storage)?;
        Ok(out)
    }
}

/// A volatile snapshot, never a path capability or a reference to a mutable file.
pub(super) struct Document {
    recipient: AppInstanceId,
    login: u64,
    privacy: u64,
    deadline: u64,
    content: Zeroizing<Vec<u8>>,
}
impl Document {
    // The recipient is typically in the background while the sender is in
    // Terminal. Only that specific restriction may wait until delivery.
    fn can_wait(manager: &ApplicationManager, recipient: AppInstanceId, now: u64) -> bool {
        matches!(
            manager
                .policy()
                .blocked_reason(recipient.subject, Resource::FilesRead, now),
            None | Some(gen_policy::Reason::Background)
        )
    }
}
impl<D: BlockDevice> Runtime<D> {
    /// Called only by trusted file pickers or an explicit, direct shell command.
    pub fn share_document(
        &mut self,
        manager: &ApplicationManager,
        target: AppId,
        path: &str,
        now: u64,
    ) -> Result<()> {
        self.clock(now)?;
        let record = manager.get(target).ok_or(AppError::NotFound)?;
        let recipient = AppInstanceId {
            subject: record.subject.ok_or(AppError::Denied)?,
            generation: record.instance_generation,
        };
        self.caller(manager, recipient)?;
        let policy = manager.policy();
        let rule = policy.rule(recipient.subject, Resource::FilesRead);
        if !record.manifest.permissions.contains(Resource::FilesRead)
            || !Document::can_wait(manager, recipient, now)
        {
            return Err(AppError::Denied);
        }
        let deadline = now
            .saturating_add(60)
            .min(rule.expires_at.unwrap_or(u64::MAX));
        if deadline <= now {
            return Err(AppError::Denied);
        }
        let bytes = self.home(Op::Read(path))?;
        if bytes.len() > PRIVATE_BYTES {
            return Err(AppError::Capacity);
        }
        self.shared_document = Some(Document {
            recipient,
            login: self.execution_session,
            privacy: policy.privacy_revision(),
            deadline,
            content: Zeroizing::new(bytes.as_bytes().to_vec()),
        });
        Ok(())
    }
    pub fn expire_document(&mut self, manager: &ApplicationManager, now: u64) -> Option<u64> {
        let doc = self.shared_document.as_ref()?;
        if now < self.last_time
            || now >= doc.deadline
            || !Document::can_wait(manager, doc.recipient, now)
            || doc.login != self.execution_session
            || doc.privacy != manager.policy().privacy_revision()
            || self.caller(manager, doc.recipient).is_err()
        {
            self.shared_document = None;
            return None;
        }
        Some(doc.deadline)
    }
    pub fn read_shared_document(
        &mut self,
        manager: &mut ApplicationManager,
        instance: AppInstanceId,
        capacity: usize,
        now: u64,
    ) -> Result<Zeroizing<Vec<u8>>> {
        self.clock(now)?;
        self.caller(manager, instance)?;
        self.expire_document(manager, now);
        let doc = self.shared_document.as_ref().ok_or(AppError::NotFound)?;
        if instance != doc.recipient || manager.policy().foreground() != Some(instance.subject) {
            return Err(AppError::Denied);
        }
        if capacity < doc.content.len() {
            return Err(AppError::Capacity);
        }
        let policy = manager.trusted_policy_mut();
        let lease = policy
            .open(instance.subject, Resource::FilesRead, now)
            .map_err(|_| AppError::Denied)?;
        policy
            .authorize(instance.subject, &lease, now)
            .map_err(|_| AppError::Denied)?;
        self.shared_document
            .take()
            .map(|d| d.content)
            .ok_or(AppError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_path_and_missing_backing_object_are_distinct() {
        let mut index = Index::new("/home");
        let read = Op::Read("/home/a");
        assert!(matches!(
            index.apply(read, |_| panic!()),
            Err(AppError::NotFound)
        ));
        index.insert("/home/a", false).unwrap();
        assert!(matches!(
            index.apply(read, |_| Err(AppError::NotFound)),
            Err(AppError::Storage)
        ));
        assert!(matches!(
            index.apply(read, |_| Ok(data("unexpected"))),
            Err(AppError::Storage)
        ));
    }

    #[test]
    fn reject_index_aliases_and_orphaned_or_truncated_paths() {
        assert!(OWNER.reserved());
        let mut index = Index::new("/home");
        let a = index.insert("/home/a", false).unwrap();
        let b = index.insert("/home/b", false).unwrap();
        let bytes = index.encode();
        assert!(Index::decode(&bytes).is_ok());
        assert!(matches!(
            Index::decode(&bytes[..bytes.len() - 1]),
            Err(AppError::Storage)
        ));
        let old_id = index.items[b].id;
        index.items[b].id = index.items[a].id;
        assert!(matches!(
            Index::decode(&index.encode()),
            Err(AppError::Storage)
        ));
        index.items[b].id = old_id;
        for path in [
            "/home/a",
            "/home/lost/child",
            "/home/a/child",
            "/tmp/file",
            "/home/../file",
        ] {
            index.items[b].path = data(path);
            assert!(
                matches!(Index::decode(&index.encode()), Err(AppError::Storage)),
                "{path}"
            );
        }
    }

    #[test]
    fn rejected_move_is_atomic_in_volatile_storage() {
        let mut tmp = Volatile::new(false);
        tmp.apply(Op::Mkdir("/tmp/d")).unwrap();
        tmp.apply(Op::Write("/tmp/d/a", "valeur", false)).unwrap();
        tmp.apply(Op::Mkdir("/tmp/d/sub")).unwrap();
        for dest in ["/tmp/d/sub/moved", "/home/a", "/tmp/d/a"] {
            assert!(tmp.apply(Op::Move("/tmp/d", dest)).is_err());
            assert_eq!(tmp.apply(Op::Read("/tmp/d/a")).unwrap().as_str(), "valeur");
        }
    }
}
