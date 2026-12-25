//! Four private, durable WDP fragment groups in the existing checkpoint owner.
//! At most eight raw TPDUs/group. Fragments are never projected as text SMS.
use super::*;
use blob_store::{CheckpointSummary, PageCursor};
use communication_store::{JournalId, OutgoingContext};
use gen_telephony::{
    mms,
    private_io::{Blob, BlobId, Store},
    sms::{
        self,
        binary::{self, DeliveredBinary},
    },
};
use sha2::{Digest, Sha256};
pub const GROUPS: usize = 4;
const PARTS: usize = 8;
const WIRE_MAX: usize = 1600;
const DATA_MAX: usize = PARTS * 140;
const _: () = assert!(4 + 4 * 8 + 2 * 32 + 1 + PARTS * (1 + sms::MAX_TPDU) + 1 + 44 <= WIRE_MAX);
struct Group {
    operation: u64,
    revision: u64,
    context: OutgoingContext,
    ambiguous: bool,
    fragments: [Option<Zeroizing<Vec<u8>>>; PARTS],
    notification: Option<Blob>,
}
impl Group {
    fn first(&self) -> Result<DeliveredBinary, AppError> {
        binary::decode_wap_deliver(
            self.fragments
                .iter()
                .flatten()
                .next()
                .ok_or(AppError::Invalid)?,
        )
        .map_err(error)
    }
    fn complete(&self) -> Result<bool, AppError> {
        let first = self.first()?;
        let count = first.concatenation.map_or(1, |c| c.total) as usize;
        Ok(!self.ambiguous && self.fragments[..count].iter().all(Option::is_some))
    }
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(WIRE_MAX));
        out.extend_from_slice(b"WPF1");
        for n in [
            self.operation,
            self.revision,
            self.context.subscription,
            self.context.at,
        ] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        out.extend_from_slice(&self.context.stable_sim);
        out.extend_from_slice(&self.context.modem_identity);
        out.push(u8::from(self.ambiguous));
        for f in &self.fragments {
            let b = f.as_deref().map_or(&[][..], |v| v.as_slice());
            out.push(b.len() as u8);
            out.extend_from_slice(b);
        }
        out.push(u8::from(self.notification.is_some()));
        if let Some(blob) = &self.notification {
            out.extend_from_slice(&blob.id.0.to_le_bytes());
            out.extend_from_slice(&blob.length.to_le_bytes());
            out.extend_from_slice(&blob.sha256);
        }
        out
    }
    fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() > WIRE_MAX || bytes.get(..4) != Some(b"WPF1") {
            return Err(AppError::Invalid);
        }
        let mut r = Reader(&bytes[4..]);
        let operation = r.u64()?;
        let revision = r.u64()?;
        let subscription = r.u64()?;
        let at = r.u64()?;
        let stable_sim = r.array()?;
        let modem_identity = r.array()?;
        let ambiguous = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(AppError::Invalid),
        };
        let mut fragments = core::array::from_fn(|_| None);
        for (slot, f) in fragments.iter_mut().enumerate() {
            let n = r.u8()? as usize;
            if n > sms::MAX_TPDU {
                return Err(AppError::Invalid);
            }
            if n != 0 {
                let bytes = r.take(n)?;
                let parsed = binary::decode_wap_deliver(bytes).map_err(error)?;
                if parsed.concatenation.map_or(0, |c| c.part - 1) as usize != slot {
                    return Err(AppError::Invalid);
                }
                *f = Some(Zeroizing::new(bytes.to_vec()));
            }
        }
        let notification = match r.u8()? {
            0 => None,
            1 => Some(Blob {
                id: BlobId(r.u64()?),
                length: u32::from_le_bytes(r.array()?),
                sha256: r.array()?,
            }),
            _ => return Err(AppError::Invalid),
        };
        if !r.0.is_empty()
            || operation == 0
            || revision == 0
            || subscription == 0
            || stable_sim == [0; 32]
            || modem_identity == [0; 32]
            || notification.as_ref().is_some_and(|b| {
                b.id.0 == 0 || b.length == 0 || b.length as usize > DATA_MAX || b.sha256 == [0; 32]
            })
        {
            return Err(AppError::Invalid);
        }
        let group = Self {
            operation,
            revision,
            context: OutgoingContext {
                subscription,
                stable_sim,
                modem_identity,
                at,
            },
            ambiguous,
            fragments,
            notification,
        };
        let first = group.first()?;
        for f in group.fragments.iter().flatten() {
            let parsed = binary::decode_wap_deliver(f).map_err(error)?;
            if !same_group(&first, &parsed)
                || first.concatenation.map(|c| c.total) != parsed.concatenation.map(|c| c.total)
            {
                return Err(AppError::Invalid);
            }
        }
        Ok(group)
    }
}
impl Drop for Group {
    fn drop(&mut self) {
        self.context.stable_sim.zeroize();
        self.context.modem_identity.zeroize();
    }
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], AppError> {
        let value = self.0.get(..n).ok_or(AppError::Invalid)?;
        self.0 = &self.0[n..];
        Ok(value)
    }
    fn u8(&mut self) -> Result<u8, AppError> {
        Ok(self.take(1)?[0])
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], AppError> {
        self.take(N)?.try_into().map_err(|_| AppError::Invalid)
    }
    fn u64(&mut self) -> Result<u64, AppError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
}
fn error(value: gen_telephony::Error) -> AppError {
    use gen_telephony::Error as E;
    match value {
        E::Locked => AppError::Locked,
        E::Forbidden => AppError::Denied,
        E::Busy => AppError::Busy,
        E::Stale => AppError::StaleInstance,
        E::Exhausted | E::Bounds => AppError::Capacity,
        E::Unsupported => AppError::Unsupported,
        E::Unavailable => AppError::Storage,
        _ => AppError::Invalid,
    }
}
fn same_group(a: &DeliveredBinary, b: &DeliveredBinary) -> bool {
    if a.origin != b.origin
        || a.source_port != b.source_port
        || a.destination_port != b.destination_port
    {
        return false;
    }
    match (a.concatenation, b.concatenation) {
        (None, None) => a.timestamp == b.timestamp && a.data() == b.data(),
        (Some(a_c), Some(b_c)) => {
            a_c.reference == b_c.reference
                && a_c.wide == b_c.wide
                && crate::delivery_store::timestamp_utc(a.timestamp)
                    .abs_diff(crate::delivery_store::timestamp_utc(b.timestamp))
                    <= 300
        }
        _ => false,
    }
}
fn fingerprint(sim: &[u8; 32], raw: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(sim);
    h.update(raw);
    h.finalize().into()
}
#[derive(Default)]
pub struct WapScan {
    cursor: Option<PageCursor>,
    scope: Option<gen_system::account::DataScope>,
    key: [u8; 32],
    found: Option<(u64, u64)>,
    count: usize,
    done: bool,
}
impl Drop for WapScan {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}
#[derive(Clone, Copy)]
pub struct WapCommit {
    pub operation: u64,
    pub complete: bool,
}
#[derive(Clone, Copy)]
pub struct WapGroup {
    pub operation: u64,
    pub complete: bool,
}
/// GC understands WPF1 as retaining a possible sealed notification blob.
pub fn reference(bytes: &[u8]) -> Result<Option<BlobId>, AppError> {
    Ok(Group::decode(bytes)?.notification.as_ref().map(|b| b.id))
}

impl<D: BlockDevice> Runtime<D> {
    fn load_wap_group(&mut self, op: u64) -> Result<Group, AppError> {
        let (revision, bytes) = self
            .private_blob_store()
            .checkpoint_record(op)
            .map_err(error)?;
        let group = Group::decode(&bytes)?;
        if group.operation != op || group.revision != revision {
            return Err(AppError::StaleInstance);
        }
        Ok(group)
    }
    /// One page of at most eight checkpoint records; caller retains the cursor
    /// and invokes again outside rendering. Unknown protocols are not WAP data.
    pub fn wap_groups_page(
        &mut self,
        cursor: Option<PageCursor>,
    ) -> Result<([Option<WapGroup>; 8], Option<PageCursor>), AppError> {
        self.key()?;
        self.checkpoint()?;
        let mut rows: [Option<CheckpointSummary>; 8] = [None; 8];
        let (n, next) = self
            .private_blob_store()
            .checkpoint_page(cursor, &mut rows)
            .map_err(error)?;
        let mut out = [None; 8];
        for (slot, row) in rows[..n].iter().flatten().enumerate() {
            if row.revision == 0 {
                continue;
            }
            let (revision, bytes) = self
                .private_blob_store()
                .checkpoint_record(row.operation)
                .map_err(error)?;
            if !bytes.starts_with(b"WPF") {
                continue;
            }
            let group = Group::decode(&bytes)?;
            if group.revision != revision || group.operation != row.operation {
                return Err(AppError::StaleInstance);
            }
            out[slot] = Some(WapGroup {
                operation: row.operation,
                complete: group.complete()?,
            });
        }
        Ok((out, next))
    }
    pub fn scan_wap_fragment(
        &mut self,
        scan: &mut WapScan,
        context: &OutgoingContext,
        raw: &[u8],
    ) -> Result<bool, AppError> {
        self.key()?;
        self.checkpoint()?;
        let parsed = binary::decode_wap_deliver(raw).map_err(error)?;
        if context.stable_sim == [0; 32]
            || context.modem_identity == [0; 32]
            || context.subscription == 0
        {
            return Err(AppError::Invalid);
        }
        let key = fingerprint(&context.stable_sim, raw);
        if scan.scope.is_none() {
            scan.scope = self.data_scope();
            scan.key = key;
        }
        if scan.scope != self.data_scope() || scan.key != key {
            return Err(AppError::StaleInstance);
        }
        if scan.done {
            return Ok(true);
        }
        let (groups, next) = self.wap_groups_page(scan.cursor)?;
        for group in groups.into_iter().flatten() {
            scan.count += 1;
            if scan.count > GROUPS {
                return Err(AppError::Capacity);
            }
            let group = self.load_wap_group(group.operation)?;
            if group.context.stable_sim == context.stable_sim
                && same_group(&group.first()?, &parsed)
            {
                if scan.found.is_some() {
                    return Err(AppError::Invalid);
                }
                scan.found = Some((group.operation, group.revision));
            }
        }
        scan.cursor = next;
        scan.done = next.is_none();
        Ok(scan.done)
    }
    pub fn commit_wap_fragment(
        &mut self,
        scan: WapScan,
        context: OutgoingContext,
        raw: &[u8],
    ) -> Result<WapCommit, AppError> {
        self.key()?;
        self.checkpoint()?;
        if !scan.done
            || scan.scope != self.data_scope()
            || scan.key != fingerprint(&context.stable_sim, raw)
        {
            return Err(AppError::StaleInstance);
        }
        let parsed = binary::decode_wap_deliver(raw).map_err(error)?;
        let slot = parsed.concatenation.map_or(0, |c| c.part - 1) as usize;
        let mut group = if let Some((op, rev)) = scan.found {
            let group = self.load_wap_group(op)?;
            if group.revision != rev {
                return Err(AppError::StaleInstance);
            }
            group
        } else {
            if scan.count >= GROUPS {
                return Err(AppError::Capacity);
            }
            let op = self
                .private_blob_store()
                .reserve_operations::<1>()
                .map_err(error)?[0];
            Group {
                operation: op,
                revision: 0,
                context,
                ambiguous: false,
                fragments: core::array::from_fn(|_| None),
                notification: None,
            }
        };
        if group.ambiguous {
            return Err(AppError::Invalid);
        }
        if group.fragments.iter().any(Option::is_some)
            && group.first()?.concatenation.map(|c| c.total)
                != parsed.concatenation.map(|c| c.total)
        {
            group.ambiguous = true;
            group.revision = group.revision.checked_add(1).ok_or(AppError::Capacity)?;
            self.private_blob_store()
                .checkpoint(group.operation, group.revision, &group.encode())
                .map_err(error)?;
            return Err(AppError::Invalid);
        }
        if let Some(existing) = &group.fragments[slot] {
            if existing.as_slice() != raw {
                group.ambiguous = true;
                group.revision = group.revision.checked_add(1).ok_or(AppError::Capacity)?;
                self.private_blob_store()
                    .checkpoint(group.operation, group.revision, &group.encode())
                    .map_err(error)?;
                return Err(AppError::Invalid);
            }
        } else {
            group.fragments[slot] = Some(Zeroizing::new(raw.to_vec()));
            // Pairwise timestamps avoid a chained set spanning >300 seconds.
            let mut min = u64::MAX;
            let mut max = 0;
            for f in group.fragments.iter().flatten() {
                let t = crate::delivery_store::timestamp_utc(
                    binary::decode_wap_deliver(f).map_err(error)?.timestamp,
                );
                min = min.min(t);
                max = max.max(t);
            }
            group.ambiguous = max - min > 300;
            group.revision = group.revision.checked_add(1).ok_or(AppError::Capacity)?;
            self.private_blob_store()
                .checkpoint(group.operation, group.revision, &group.encode())
                .map_err(error)?;
        }
        if group.ambiguous {
            return Err(AppError::Invalid);
        }
        Ok(WapCommit {
            operation: group.operation,
            complete: group.complete()?,
        })
    }
    /// Strict WSP/MM1 promotion, still without any route or external effect.
    /// The last fragment must not be ACKed until this returns a JournalId.
    pub fn promote_wap_group(&mut self, operation: u64) -> Result<JournalId, AppError> {
        let mut group = self.load_wap_group(operation)?;
        if !group.complete()? {
            return Err(AppError::Busy);
        }
        let mut data = Zeroizing::new([0; DATA_MAX]);
        let mut len = 0;
        for f in group.fragments.iter().flatten() {
            let decoded = binary::decode_wap_deliver(f).map_err(error)?;
            let end = len + decoded.data().len();
            data[len..end].copy_from_slice(decoded.data());
            len = end;
        }
        let notification = mms::push_payload(&data[..len]).map_err(error)?;
        if let Some(id) = self.find_mms_notification(&group.context.stable_sim, notification)? {
            return Ok(id);
        }
        if group.notification.is_none() {
            let mut store = self.private_blob_store();
            let blob_id = store.reserve(notification.len() as u32).map_err(error)?;
            store.append(blob_id, 0, notification).map_err(error)?;
            let blob = store
                .seal(
                    blob_id,
                    notification.len() as u32,
                    Sha256::digest(notification).into(),
                )
                .map_err(error)?;
            group.notification = Some(blob);
            group.revision = group.revision.checked_add(1).ok_or(AppError::Capacity)?;
            store
                .checkpoint(operation, group.revision, &group.encode())
                .map_err(error)?;
        }
        let context = OutgoingContext {
            subscription: group.context.subscription,
            stable_sim: group.context.stable_sim,
            modem_identity: group.context.modem_identity,
            at: group.context.at,
        };
        self.save_unrouted_mms_blob(
            context,
            group.notification.as_ref().ok_or(AppError::Invalid)?,
        )
    }
    /// Only after journal promotion/ACK. The notification blob remains owned
    /// by its journal row; checkpoint retirement never discards that blob.
    pub fn retire_wap_group(&mut self, operation: u64, id: JournalId) -> Result<(), AppError> {
        let group = self.load_wap_group(operation)?;
        let journal = self.read_communication_record(id)?;
        if journal.kind != communication_store::Kind::IncomingMms
            || journal.stable_sim != group.context.stable_sim
            || !group.complete()?
        {
            return Err(AppError::Invalid);
        }
        // Recompute the exact journal association, not just a same-SIM guess.
        if self.promote_wap_group(operation)? != id {
            return Err(AppError::StaleInstance);
        }
        self.private_blob_store()
            .retire_checkpoint(operation)
            .map_err(error)
    }
}
