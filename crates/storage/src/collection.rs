//! Versioned, copy-on-write collections. One directory entry owns an entire
//! ordered tree; member IDs are independent of pages and directory positions.
//! Values are opaque (normally scoped XGF3 ciphertext supplied by the owner).
use super::*;
pub const NODE_BYTES: usize = 8192;
pub const FANOUT: usize = 96;
pub const MAX_DEPTH: usize = 4;
pub const MAX_VALUE_BYTES: usize = 32768;
pub(crate) const UPDATE_SECTORS: u64 = (2 * MAX_DEPTH * NODE_BYTES / SECTOR_SIZE) as u64;
const NODE_HEADER: usize = 64;
const ITEM_BYTES: usize = 84;
const NODE_MAGIC: &[u8; 8] = b"OGCT\x01\0\0\0";
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CollectionId(pub ObjectId);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct RecordKey(pub [u8; 16]);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CollectionInfo {
    pub revision: u64,
    pub records: u64,
    pub live_bytes: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cursor {
    collection: CollectionId,
    revision: u64,
    after: RecordKey,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RecordInfo {
    pub key: RecordKey,
    pub revision: u64,
    pub length: u32,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Link {
    pub key: RecordKey,
    pub sector: u64,
    pub length: u32,
    pub revision: u64,
    pub digest: [u8; 32],
    pub live: u64,
    pub records: u64,
}
pub(super) struct Node {
    pub revision: u64,
    pub height: u8,
    pub items: Vec<Link>,
}
impl Node {
    pub(super) fn empty(revision: u64, height: u8) -> Self {
        Self {
            revision,
            height,
            items: Vec::new(),
        }
    }
    pub(super) fn totals(&self) -> Result<(u64, u64), StoreError> {
        self.items
            .iter()
            .try_fold(((NODE_BYTES / SECTOR_SIZE) as u64, 0u64), |(l, r), e| {
                Ok((
                    l.checked_add(e.live).ok_or(StoreError::Corrupt)?,
                    r.checked_add(e.records).ok_or(StoreError::Corrupt)?,
                ))
            })
    }
    pub(super) fn encode(&self) -> Result<Vec<u8>, StoreError> {
        let mut out = vec![0; NODE_BYTES];
        self.encode_into(&mut out)?;
        Ok(out)
    }
    pub(super) fn encode_into(&self, out: &mut [u8]) -> Result<(), StoreError> {
        if out.len() != NODE_BYTES {
            return Err(StoreError::Capacity);
        }
        out.fill(0);
        if self.items.len() > FANOUT || self.height as usize >= MAX_DEPTH || self.revision == 0 {
            return Err(StoreError::Capacity);
        }
        let (live, records) = self.totals()?;
        out[..8].copy_from_slice(NODE_MAGIC);
        out[8..16].copy_from_slice(&self.revision.to_le_bytes());
        out[16] = self.height;
        out[18..20].copy_from_slice(&(self.items.len() as u16).to_le_bytes());
        out[24..32].copy_from_slice(&live.to_le_bytes());
        out[32..40].copy_from_slice(&records.to_le_bytes());
        for (i, e) in self.items.iter().enumerate() {
            let p = NODE_HEADER + i * ITEM_BYTES;
            out[p..p + 16].copy_from_slice(&e.key.0);
            out[p + 16..p + 24].copy_from_slice(&e.sector.to_le_bytes());
            out[p + 24..p + 28].copy_from_slice(&e.length.to_le_bytes());
            out[p + 28..p + 36].copy_from_slice(&e.revision.to_le_bytes());
            out[p + 36..p + 68].copy_from_slice(&e.digest);
            out[p + 68..p + 76].copy_from_slice(&e.live.to_le_bytes());
            out[p + 76..p + 84].copy_from_slice(&e.records.to_le_bytes());
        }
        Ok(())
    }
    pub(super) fn decode(bytes: &[u8], link: Link, bank_start: u64) -> Result<Self, StoreError> {
        let mut node = Self::empty(0, 0);
        node.items
            .try_reserve_exact(FANOUT)
            .map_err(|_| StoreError::Capacity)?;
        node.decode_into(bytes, link, bank_start)?;
        Ok(node)
    }
    pub(super) fn decode_into(
        &mut self,
        bytes: &[u8],
        link: Link,
        bank_start: u64,
    ) -> Result<(), StoreError> {
        if bytes.len() != NODE_BYTES || &bytes[..8] != NODE_MAGIC || digest(bytes) != link.digest {
            return Err(StoreError::Corrupt);
        }
        let revision = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        let height = bytes[16];
        let count = u16::from_le_bytes(bytes[18..20].try_into().unwrap()) as usize;
        if revision == 0
            || revision != link.revision
            || height as usize >= MAX_DEPTH
            || count > FANOUT
            || (height > 0 && count == 0)
        {
            return Err(StoreError::Corrupt);
        }
        if self.items.capacity() < count {
            return Err(StoreError::Capacity);
        }
        self.items.clear();
        self.revision = revision;
        self.height = height;
        let node = self;
        if bytes[17] != 0
            || bytes[20..24]
                .iter()
                .chain(bytes[40..64].iter())
                .chain(bytes[NODE_HEADER + count * ITEM_BYTES..].iter())
                .any(|b| *b != 0)
        {
            return Err(StoreError::Corrupt);
        }
        for i in 0..count {
            let p = NODE_HEADER + i * ITEM_BYTES;
            let e = Link {
                key: RecordKey(bytes[p..p + 16].try_into().unwrap()),
                sector: u64::from_le_bytes(bytes[p + 16..p + 24].try_into().unwrap()),
                length: u32::from_le_bytes(bytes[p + 24..p + 28].try_into().unwrap()),
                revision: u64::from_le_bytes(bytes[p + 28..p + 36].try_into().unwrap()),
                digest: bytes[p + 36..p + 68].try_into().unwrap(),
                live: u64::from_le_bytes(bytes[p + 68..p + 76].try_into().unwrap()),
                records: u64::from_le_bytes(bytes[p + 76..p + 84].try_into().unwrap()),
            };
            if e.revision == 0
                || e.revision > revision
                || e.sector < bank_start
                || e.sector
                    .checked_add(sectors(e.length as usize))
                    .is_none_or(|end| end > link.sector)
                || node.items.last().is_some_and(|old| old.key >= e.key)
            {
                return Err(StoreError::Corrupt);
            }
            if height == 0 {
                if e.length as usize > MAX_VALUE_BYTES
                    || e.live != sectors(e.length as usize)
                    || e.records != 1
                {
                    return Err(StoreError::Corrupt);
                }
            } else if e.length as usize != NODE_BYTES
                || e.live < (NODE_BYTES / SECTOR_SIZE) as u64
                || e.records == 0
            {
                return Err(StoreError::Corrupt);
            }
            node.items.push(e);
        }
        let (live, records) = node.totals()?;
        if live != link.live
            || records != link.records
            || node.items.last().is_some_and(|e| e.key != link.key)
            || u64::from_le_bytes(bytes[24..32].try_into().unwrap()) != live
            || u64::from_le_bytes(bytes[32..40].try_into().unwrap()) != records
        {
            return Err(StoreError::Corrupt);
        }
        Ok(())
    }
}
impl Link {
    pub(super) fn from_entry(e: Entry) -> Self {
        Self {
            key: RecordKey([0xff; 16]),
            sector: e.sector,
            length: e.length,
            revision: e.revision,
            digest: e.digest,
            live: e.live_sectors,
            records: e.records,
        }
    }
}
impl<D: BlockDevice> ObjectStore<D> {
    fn collection_root(&self, id: CollectionId) -> Result<Entry, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        let e = self
            .directory
            .entries
            .iter()
            .flatten()
            .find(|e| e.key == id.0)
            .copied()
            .ok_or(StoreError::NotFound)?;
        if e.kind != EntryKind::Collection {
            return Err(StoreError::Unsupported);
        }
        Ok(e)
    }
    pub fn collection_info(&self, id: CollectionId) -> Result<CollectionInfo, StoreError> {
        let e = self.collection_root(id)?;
        Ok(CollectionInfo {
            revision: e.revision,
            records: e.records,
            live_bytes: e.live_sectors * SECTOR_SIZE as u64,
        })
    }
    pub(super) fn read_node(
        &mut self,
        mut link: Link,
        bank: u8,
        tail: u64,
        root: bool,
    ) -> Result<Node, StoreError> {
        let start = DATA_START + u64::from(bank) * self.bank_sectors;
        if link.length as usize != NODE_BYTES
            || link.sector < start
            || link
                .sector
                .checked_add((NODE_BYTES / SECTOR_SIZE) as u64)
                .is_none_or(|end| end > tail)
        {
            return Err(StoreError::Corrupt);
        }
        let mut bytes = vec![0; NODE_BYTES];
        self.device
            .read_sectors(link.sector, &mut bytes)
            .map_err(|_| StoreError::Io)?;
        if root && bytes.len() == NODE_BYTES {
            let count = u16::from_le_bytes(bytes[18..20].try_into().unwrap()) as usize;
            if count > FANOUT {
                return Err(StoreError::Corrupt);
            }
            if count > 0 {
                let p = NODE_HEADER + (count - 1) * ITEM_BYTES;
                link.key = RecordKey(bytes[p..p + 16].try_into().unwrap());
            }
        }
        Node::decode(&bytes, link, start)
    }
    fn locate_member(&mut self, root: Entry, key: RecordKey) -> Result<Link, StoreError> {
        self.locate_member_at(root, key, self.directory.bank, self.directory.tail)
    }
    fn locate_member_at(
        &mut self,
        root: Entry,
        key: RecordKey,
        bank: u8,
        tail: u64,
    ) -> Result<Link, StoreError> {
        let mut link = Link::from_entry(root);
        let mut expected = None;
        let mut lower = None;
        for level in 0..MAX_DEPTH {
            let node = self.read_node(link, bank, tail, level == 0)?;
            if expected.is_some_and(|h| h != node.height)
                || lower.is_some_and(|lo| node.items.first().is_some_and(|item| item.key <= lo))
            {
                return Err(StoreError::Corrupt);
            }
            if node.height == 0 {
                return node
                    .items
                    .binary_search_by_key(&key, |e| e.key)
                    .ok()
                    .map(|i| node.items[i])
                    .ok_or(StoreError::NotFound);
            }
            expected = Some(node.height - 1);
            let slot = node
                .items
                .iter()
                .position(|e| e.key >= key)
                .ok_or(StoreError::NotFound)?;
            if slot > 0 {
                lower = Some(node.items[slot - 1].key);
            }
            link = node.items[slot];
        }
        Err(StoreError::Corrupt)
    }
    pub fn read_member_into(
        &mut self,
        id: CollectionId,
        key: RecordKey,
        out: &mut [u8],
    ) -> Result<(u64, usize), StoreError> {
        let root = self.collection_root(id)?;
        let entry = self.locate_member(root, key)?;
        let len = entry.length as usize;
        let out = out.get_mut(..len).ok_or(StoreError::Capacity)?;
        if let Err(error) = read_payload(&mut self.device, entry.sector, out) {
            out.fill(0);
            return Err(error);
        }
        if digest(out) != entry.digest {
            out.fill(0);
            return Err(StoreError::Corrupt);
        }
        Ok((entry.revision, len))
    }
    /// A bounded metadata page. Cursor revision pins the complete collection,
    /// so insertion/deletion cannot silently skip or duplicate members.
    pub fn collection_cursor_after(
        &self,
        id: CollectionId,
        after: RecordKey,
    ) -> Result<Cursor, StoreError> {
        let root = self.collection_root(id)?;
        Ok(Cursor {
            collection: id,
            revision: root.revision,
            after,
        })
    }
    pub fn scan_collection(
        &mut self,
        id: CollectionId,
        cursor: Option<Cursor>,
        output: &mut [RecordInfo],
    ) -> Result<(usize, Option<Cursor>), StoreError> {
        if output.is_empty() || output.len() > 64 {
            return Err(StoreError::Capacity);
        }
        let root = self.collection_root(id)?;
        if cursor.is_some_and(|c| c.collection != id || c.revision != root.revision) {
            return Err(StoreError::Busy);
        }
        let after = cursor.map(|c| c.after);
        let mut count = 0;
        self.scan_node(
            Link::from_entry(root),
            true,
            (None, None),
            after,
            output,
            &mut count,
        )?;
        let next = if count == output.len() {
            Some(Cursor {
                collection: id,
                revision: root.revision,
                after: output[count - 1].key,
            })
        } else {
            None
        };
        Ok((count, next))
    }
    pub fn scan_collection_reverse(
        &mut self,
        id: CollectionId,
        before: Option<RecordKey>,
        output: &mut [RecordInfo],
    ) -> Result<usize, StoreError> {
        if output.is_empty() || output.len() > 64 {
            return Err(StoreError::Capacity);
        }
        let root = self.collection_root(id)?;
        let mut used = 0;
        self.scan_node_reverse(
            Link::from_entry(root),
            true,
            (None, None),
            before,
            output,
            &mut used,
        )?;
        Ok(used)
    }
    fn scan_node_reverse(
        &mut self,
        link: Link,
        root: bool,
        bounds: (Option<u8>, Option<RecordKey>),
        before: Option<RecordKey>,
        out: &mut [RecordInfo],
        used: &mut usize,
    ) -> Result<(), StoreError> {
        let node = self.read_node(link, self.directory.bank, self.directory.tail, root)?;
        if bounds.0.is_some_and(|h| h != node.height)
            || bounds
                .1
                .is_some_and(|lo| node.items.first().is_some_and(|item| item.key <= lo))
        {
            return Err(StoreError::Corrupt);
        }
        for (i, child) in node.items.iter().enumerate().rev() {
            if *used == out.len() {
                break;
            }
            if node.height == 0 {
                if before.is_some_and(|b| child.key >= b) {
                    continue;
                }
                out[*used] = RecordInfo {
                    key: child.key,
                    revision: child.revision,
                    length: child.length,
                };
                *used += 1;
            } else {
                if i > 0 && before.is_some_and(|b| node.items[i - 1].key >= b) {
                    continue;
                }
                let lower = if i == 0 {
                    bounds.1
                } else {
                    Some(node.items[i - 1].key)
                };
                self.scan_node_reverse(
                    *child,
                    false,
                    (Some(node.height - 1), lower),
                    before,
                    out,
                    used,
                )?;
            }
        }
        Ok(())
    }
    fn scan_node(
        &mut self,
        link: Link,
        root: bool,
        bounds: (Option<u8>, Option<RecordKey>),
        after: Option<RecordKey>,
        out: &mut [RecordInfo],
        count: &mut usize,
    ) -> Result<(), StoreError> {
        let node = self.read_node(link, self.directory.bank, self.directory.tail, root)?;
        if bounds.0.is_some_and(|h| h != node.height)
            || bounds
                .1
                .is_some_and(|lo| node.items.first().is_some_and(|item| item.key <= lo))
        {
            return Err(StoreError::Corrupt);
        }
        for (i, child) in node.items.iter().enumerate() {
            if *count == out.len() {
                break;
            }
            if after.is_some_and(|a| child.key <= a) {
                continue;
            }
            if node.height == 0 {
                out[*count] = RecordInfo {
                    key: child.key,
                    revision: child.revision,
                    length: child.length,
                };
                *count += 1;
            } else {
                let lower = if i == 0 {
                    bounds.1
                } else {
                    Some(node.items[i - 1].key)
                };
                self.scan_node(
                    *child,
                    false,
                    (Some(node.height - 1), lower),
                    after,
                    out,
                    count,
                )?;
            }
        }
        Ok(())
    }
}
pub(super) fn read_payload(
    device: &mut impl BlockDevice,
    start: u64,
    out: &mut [u8],
) -> Result<(), StoreError> {
    let whole = out.len() / SECTOR_SIZE * SECTOR_SIZE;
    if whole > 0 {
        device
            .read_sectors(start, &mut out[..whole])
            .map_err(|_| StoreError::Io)?;
    }
    if whole < out.len() {
        let mut block = [0; SECTOR_SIZE];
        device
            .read_sector(start + (whole / SECTOR_SIZE) as u64, &mut block)
            .map_err(|_| StoreError::Io)?;
        let remainder = out.len() - whole;
        out[whole..].copy_from_slice(&block[..remainder]);
    }
    Ok(())
}
impl<D: BlockDevice> Transaction<'_, D> {
    /// Verify copied members before publishing a migration's root.
    pub fn read_staged_member_into(
        &mut self,
        id: CollectionId,
        key: RecordKey,
        out: &mut [u8],
    ) -> Result<(u64, usize), StoreError> {
        let root = self
            .next
            .entries
            .iter()
            .flatten()
            .find(|e| e.key == id.0 && e.kind == EntryKind::Collection)
            .copied()
            .ok_or(StoreError::NotFound)?;
        let value = self
            .store
            .locate_member_at(root, key, self.next.bank, self.next.tail)?;
        let length = value.length as usize;
        let out = out.get_mut(..length).ok_or(StoreError::Capacity)?;
        if let Err(e) = read_payload(&mut self.store.device, value.sector, out) {
            out.fill(0);
            return Err(e);
        }
        if digest(out) != value.digest {
            out.fill(0);
            return Err(StoreError::Corrupt);
        }
        Ok((value.revision, length))
    }

    pub fn put_member(
        &mut self,
        id: CollectionId,
        key: RecordKey,
        value: &[u8],
    ) -> Result<(), StoreError> {
        self.change_member(id, key, Some(value), self.next.generation)
    }
    pub fn remove_member(&mut self, id: CollectionId, key: RecordKey) -> Result<(), StoreError> {
        self.change_member(id, key, None, self.next.generation)
    }
    /// Offline privileged import. Preserve a ciphertext's logical AEAD revision
    /// while publishing a new collection root. Not exposed by an application ABI.
    pub fn import_member(
        &mut self,
        id: CollectionId,
        key: RecordKey,
        value: &[u8],
        revision: u64,
    ) -> Result<(), StoreError> {
        if revision == 0 || revision > self.next.generation {
            return Err(StoreError::Corrupt);
        }
        self.change_member(id, key, Some(value), revision)
    }
    fn change_member(
        &mut self,
        id: CollectionId,
        key: RecordKey,
        value: Option<&[u8]>,
        value_revision: u64,
    ) -> Result<(), StoreError> {
        if self.store.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.next.version != Version::V2 {
            return Err(StoreError::Unsupported);
        }
        if value.is_some_and(|v| v.len() > MAX_VALUE_BYTES) {
            return Err(StoreError::Capacity);
        }
        self.plan
            .as_ref()
            .ok_or(StoreError::Unsupported)?
            .check_member(id, key, value.map(<[u8]>::len))?;
        let slot = self
            .next
            .entries
            .iter()
            .position(|e| e.is_some_and(|e| e.key == id.0))
            .or_else(|| self.next.entries.iter().position(Option::is_none))
            .ok_or(StoreError::Capacity)?;
        let old = self.next.entries[slot];
        if old.is_some_and(|e| e.kind != EntryKind::Collection) {
            return Err(StoreError::Unsupported);
        }
        if old.is_none() && value.is_none() {
            return Err(StoreError::NotFound);
        }
        let payload = if let Some(v) = value {
            Some(self.append_payload(key, v, value_revision)?)
        } else {
            None
        };
        let changed = if let Some(e) = old {
            self.change_node(Link::from_entry(e), true, None, key, payload)?
        } else {
            let mut n = Node::empty(self.next.generation, 0);
            n.items.push(payload.ok_or(StoreError::Corrupt)?);
            vec![self.append_node(&n)?]
        };
        let root = if changed.len() == 1 {
            changed[0]
        } else if changed.is_empty() {
            self.append_node(&Node::empty(self.next.generation, 0))?
        } else {
            let child = self
                .store
                .read_node(changed[0], self.next.bank, self.next.tail, false)?;
            let mut parent = Node::empty(self.next.generation, child.height + 1);
            parent.items = changed;
            self.append_node(&parent)?
        };
        let live = self
            .next
            .live_sectors()?
            .checked_sub(old.map_or(0, |e| e.live_sectors))
            .and_then(|n| n.checked_add(root.live))
            .ok_or(StoreError::Capacity)?;
        self.admit_live(live)?;
        self.next.entries[slot] = Some(Entry {
            key: id.0,
            sector: root.sector,
            length: root.length,
            revision: root.revision,
            digest: root.digest,
            kind: EntryKind::Collection,
            live_sectors: root.live,
            records: root.records,
        });
        self.plan
            .as_mut()
            .ok_or(StoreError::Corrupt)?
            .consume_member(id, key);
        Ok(())
    }
    fn change_node(
        &mut self,
        link: Link,
        root: bool,
        height: Option<u8>,
        key: RecordKey,
        value: Option<Link>,
    ) -> Result<Vec<Link>, StoreError> {
        let mut node = self
            .store
            .read_node(link, self.next.bank, self.next.tail, root)?;
        if height.is_some_and(|h| h != node.height) {
            return Err(StoreError::Corrupt);
        }
        node.revision = self.next.generation;
        if node.height == 0 {
            match node.items.binary_search_by_key(&key, |e| e.key) {
                Ok(i) => {
                    if let Some(v) = value {
                        node.items[i] = v
                    } else {
                        node.items.remove(i);
                    }
                }
                Err(i) => {
                    if let Some(v) = value {
                        node.items.insert(i, v)
                    } else {
                        return Err(StoreError::NotFound);
                    }
                }
            }
        } else {
            let i = node
                .items
                .iter()
                .position(|e| e.key >= key)
                .unwrap_or(node.items.len() - 1);
            let replacements =
                self.change_node(node.items[i], false, Some(node.height - 1), key, value)?;
            node.items.splice(i..i + 1, replacements);
        }
        if node.items.is_empty() {
            return Ok(Vec::new());
        }
        if root && node.height > 0 && node.items.len() == 1 {
            let mut child =
                self.store
                    .read_node(node.items[0], self.next.bank, self.next.tail, false)?;
            child.revision = self.next.generation;
            return Ok(vec![self.append_node(&child)?]);
        }
        if node.items.len() <= FANOUT {
            return Ok(vec![self.append_node(&node)?]);
        }
        if root && node.height as usize + 1 >= MAX_DEPTH {
            return Err(StoreError::Capacity);
        }
        let mut right = Node::empty(node.revision, node.height);
        right.items = node.items.split_off(node.items.len() / 2);
        Ok(vec![self.append_node(&node)?, self.append_node(&right)?])
    }
    pub(super) fn append_payload(
        &mut self,
        key: RecordKey,
        bytes: &[u8],
        revision: u64,
    ) -> Result<Link, StoreError> {
        let start = self.next.tail;
        let length = bytes.len();
        let end = DATA_START + (u64::from(self.next.bank) + 1) * self.store.bank_sectors;
        let tail = start
            .checked_add(sectors(length))
            .ok_or(StoreError::Capacity)?;
        if tail > end {
            return Err(StoreError::Capacity);
        }
        let whole = length / SECTOR_SIZE * SECTOR_SIZE;
        let result = (|| {
            if whole > 0 {
                self.store.device.write_sectors(start, &bytes[..whole])?;
            }
            if whole < length || length == 0 {
                let mut block = [0; SECTOR_SIZE];
                block[..length - whole].copy_from_slice(&bytes[whole..]);
                self.store
                    .device
                    .write_sector(start + (whole / SECTOR_SIZE) as u64, &block)?;
            }
            Ok::<_, gen_hal::services::DeviceError>(())
        })();
        if result.is_err() {
            self.store.poisoned = true;
            return Err(StoreError::Io);
        }
        self.next.tail = tail;
        Ok(Link {
            key,
            sector: start,
            length: length as u32,
            revision,
            digest: digest(bytes),
            live: sectors(length),
            records: 1,
        })
    }
    pub(super) fn append_node(&mut self, node: &Node) -> Result<Link, StoreError> {
        let bytes = node.encode()?;
        let mut link = self.append_payload(
            node.items.last().map_or(RecordKey([0; 16]), |e| e.key),
            &bytes,
            node.revision,
        )?;
        (link.live, link.records) = node.totals()?;
        Ok(link)
    }
}
