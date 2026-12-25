//! Read-side reconstruction from individually authenticated durable fragments.
//! No modem ACK depends on this optional derived view; raw records are retained.
use super::*;
use communication_store::{JournalId, Kind};
use gen_telephony::{
    Text as PrivateText,
    sms::{self, MAX_PARTS},
};
pub struct AssembledRecord {
    pub first: JournalId,
    pub latest: JournalId,
    pub text: PrivateText<4096>,
    pub parts: u8,
}
/// One derived private group. Only a matching account scope and journal revision
/// permit reuse. Runtime clears it with other private state.
pub(crate) struct Cache {
    scope: Zeroizing<[u8; 32]>,
    revision: u64,
    members: Zeroizing<[[u8; 40]; MAX_PARTS]>,
    first: Zeroizing<[u8; 40]>,
    latest: Zeroizing<[u8; 40]>,
    text: PrivateText<4096>,
    parts: u8,
}
const _: () = assert!(core::mem::size_of::<Cache>() <= 6 * 1024);
impl Cache {
    fn get(&self, scope: [u8; 32], revision: u64, id: JournalId) -> Option<AssembledRecord> {
        if *self.scope != scope
            || self.revision != revision
            || !self.members.contains(&id.to_bytes())
        {
            return None;
        }
        Some(AssembledRecord {
            first: JournalId::from_bytes(self.first.as_ref()).ok()?,
            latest: JournalId::from_bytes(self.latest.as_ref()).ok()?,
            text: self.text.clone(),
            parts: self.parts,
        })
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        self.revision.zeroize();
        self.parts.zeroize();
    }
}
impl<D: BlockDevice> Runtime<D> {
    /// Return only a complete unambiguous concatenation. Incomplete, malformed,
    /// unsupported or reused-reference groups remain visible as raw fragments.
    /// Timestamps are SMSC calendar timestamps, never host uptime.
    pub fn read_assembled_sms(
        &mut self,
        id: JournalId,
    ) -> Result<Option<AssembledRecord>, AppError> {
        let record = self.read_communication_record(id)?;
        if record.kind != Kind::IncomingSms || record.stable_sim == [0; 32] {
            return Ok(None);
        }
        let Ok(target) = sms::decode_deliver(&record.tpdu) else {
            return Ok(None);
        };
        let Some(concat) = target.concatenation else {
            return Ok(None);
        };
        if concat.total as usize > MAX_PARTS || target.origin.as_str() != record.number.as_str() {
            return Ok(None);
        }
        let manifest = self.communication_scan_manifest()?;
        if let Some(value) = self
            .assembled_sms
            .as_ref()
            .and_then(|cache| cache.get(manifest.scope, manifest.revision, id))
        {
            return Ok(Some(value));
        }
        let target_time = crate::delivery_store::timestamp_utc(target.timestamp);
        let mut raw: [Option<Zeroizing<Vec<u8>>>; MAX_PARTS] = core::array::from_fn(|_| None);
        let mut members = [None; MAX_PARTS];
        let mut min_time = target_time;
        let mut max_time = target_time;
        let mut cursor = None;
        loop {
            let batch = self.scan_communication_pages(&manifest, cursor)?;
            for page in batch.pages.into_iter().flatten() {
                self.checkpoint()?;
                for candidate in self.read_communication_scan_page(&manifest, page)? {
                    if candidate.kind != Kind::IncomingSms
                        || candidate.stable_sim != record.stable_sim
                        || candidate.number != record.number
                    {
                        continue;
                    }
                    let Ok(message) = sms::decode_deliver(&candidate.tpdu) else {
                        continue;
                    };
                    let Some(c) = message.concatenation else {
                        continue;
                    };
                    if c.reference != concat.reference
                        || c.wide != concat.wide
                        || message.origin != target.origin
                    {
                        continue;
                    }
                    let timestamp = crate::delivery_store::timestamp_utc(message.timestamp);
                    if timestamp.abs_diff(target_time) > 300 {
                        continue;
                    }
                    // A reused reference within the grouping window is ambiguous,
                    // even when a differing TPDU happens to contain identical text.
                    if c.total != concat.total
                        || message.alphabet != target.alphabet
                        || message.class != target.class
                    {
                        return Ok(None);
                    }
                    let at = c.part as usize - 1;
                    if at >= MAX_PARTS {
                        return Ok(None);
                    }
                    if let Some(old) = &raw[at] {
                        if old.as_slice() != candidate.tpdu.as_slice() {
                            return Ok(None);
                        }
                        if members[at]
                            .is_none_or(|old: JournalId| candidate.id.value() < old.value())
                        {
                            members[at] = Some(candidate.id);
                        }
                    } else {
                        raw[at] = Some(Zeroizing::new(candidate.tpdu.to_vec()));
                        members[at] = Some(candidate.id);
                    }
                    min_time = min_time.min(timestamp);
                    max_time = max_time.max(timestamp);
                    if max_time - min_time > 300 {
                        return Ok(None);
                    }
                }
            }
            cursor = batch.next;
            if cursor.is_none() {
                break;
            }
        }
        if raw[..concat.total as usize].iter().any(Option::is_none) {
            return Ok(None);
        }
        let mut text = PrivateText::empty();
        for part in raw[..concat.total as usize].iter().flatten() {
            let message = sms::decode_deliver(part).map_err(|_| AppError::Invalid)?;
            for character in message.text.as_str().chars() {
                text.push(character).map_err(|_| AppError::Capacity)?;
            }
        }
        let first = members
            .iter()
            .flatten()
            .min_by_key(|id| id.value())
            .copied()
            .ok_or(AppError::Invalid)?;
        let latest = members
            .iter()
            .flatten()
            .max_by_key(|id| id.value())
            .copied()
            .ok_or(AppError::Invalid)?;
        self.checkpoint()?;
        self.assembled_sms = Some(Box::new(Cache {
            scope: Zeroizing::new(manifest.scope),
            revision: manifest.revision,
            members: Zeroizing::new(members.map(|id| id.map_or([0; 40], |id| id.to_bytes()))),
            first: Zeroizing::new(first.to_bytes()),
            latest: Zeroizing::new(latest.to_bytes()),
            text,
            parts: concat.total,
        }));
        Ok(self
            .assembled_sms
            .as_ref()
            .and_then(|cache| cache.get(manifest.scope, manifest.revision, id)))
    }
}
