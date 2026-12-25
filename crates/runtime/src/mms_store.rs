//! Private MMS journal association. No network I/O or implicit retrieval lives
//! here. Protocol checkpoints and sealed blobs are authenticated by BlobStore;
//! the communication journal atomically owns their user-visible association.
use super::*;
use communication_store::{JournalId, Kind, MmsJournal, OutgoingContext, State};
use gen_telephony::{
    mms::{
        self,
        stream::{Record, State as StreamState, Summary},
    },
    private_io::{Blob, BlobId, CHUNK_BYTES, Store},
};

const ENVELOPE_BYTES: usize = 143;
struct Envelope {
    operation: u64,
    revision: u64,
    initial_digest: [u8; 32],
    content: Option<Blob>,
    notification: Option<Blob>,
}
impl Envelope {
    fn encode(&self) -> Zeroizing<[u8; ENVELOPE_BYTES]> {
        let mut out = Zeroizing::new([0; ENVELOPE_BYTES]);
        out[..5].copy_from_slice(b"OGMM2");
        out[5..13].copy_from_slice(&self.operation.to_le_bytes());
        out[13..21].copy_from_slice(&self.revision.to_le_bytes());
        out[21..53].copy_from_slice(&self.initial_digest);
        if let Some(blob) = &self.content {
            out[53] = 1;
            out[54..62].copy_from_slice(&blob.id.0.to_le_bytes());
            out[62..66].copy_from_slice(&blob.length.to_le_bytes());
            out[66..98].copy_from_slice(&blob.sha256);
        }
        if let Some(blob) = &self.notification {
            out[98] = 1;
            out[99..107].copy_from_slice(&blob.id.0.to_le_bytes());
            out[107..111].copy_from_slice(&blob.length.to_le_bytes());
            out[111..143].copy_from_slice(&blob.sha256);
        }
        out
    }
    fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        let legacy = bytes.len() == 98 && &bytes[..5] == b"OGMM1";
        if !legacy && (bytes.len() != ENVELOPE_BYTES || &bytes[..5] != b"OGMM2") {
            return Err(AppError::Invalid);
        }
        let n = |range: core::ops::Range<usize>| -> Result<u64, AppError> {
            Ok(u64::from_le_bytes(
                bytes[range].try_into().map_err(|_| AppError::Invalid)?,
            ))
        };
        let content = match bytes[53] {
            0 if bytes[54..98].iter().all(|b| *b == 0) => None,
            1 => Some(Blob {
                id: BlobId(n(54..62)?),
                length: u32::from_le_bytes(
                    bytes[62..66].try_into().map_err(|_| AppError::Invalid)?,
                ),
                sha256: bytes[66..98].try_into().map_err(|_| AppError::Invalid)?,
            }),
            _ => return Err(AppError::Invalid),
        };
        let notification = if legacy {
            None
        } else {
            match bytes[98] {
                0 if bytes[99..].iter().all(|b| *b == 0) => None,
                1 => Some(Blob {
                    id: BlobId(n(99..107)?),
                    length: u32::from_le_bytes(
                        bytes[107..111].try_into().map_err(|_| AppError::Invalid)?,
                    ),
                    sha256: bytes[111..143].try_into().map_err(|_| AppError::Invalid)?,
                }),
                _ => return Err(AppError::Invalid),
            }
        };
        let out = Self {
            operation: n(5..13)?,
            revision: n(13..21)?,
            initial_digest: bytes[21..53].try_into().map_err(|_| AppError::Invalid)?,
            content,
            notification,
        };
        if (out.operation == 0 && (out.notification.is_none() || out.content.is_some()))
            || out.revision == 0
            || out.initial_digest == [0; 32]
            || out.content.as_ref().is_some_and(|b| {
                b.id.0 == 0
                    || b.length == 0
                    || b.length as usize > mms::MAX_PDU
                    || b.sha256 == [0; 32]
            })
            || out.notification.as_ref().is_some_and(|b| {
                b.id.0 == 0
                    || b.length == 0
                    || b.length as usize > mms::MAX_HEADERS
                    || b.sha256 == [0; 32]
            })
        {
            return Err(AppError::Invalid);
        }
        Ok(out)
    }
}
impl Drop for Envelope {
    fn drop(&mut self) {
        self.initial_digest.zeroize();
        if let Some(blob) = &mut self.content {
            blob.sha256.zeroize();
        }
        if let Some(blob) = &mut self.notification {
            blob.sha256.zeroize();
        }
    }
}
/// Trusted GC reference, decoded only from an already authenticated journal
/// record. Unknown versions must stop GC, not be treated as an unreferenced blob.
#[derive(Debug, Eq, PartialEq)]
pub struct MmsReferences {
    pub operation: Option<u64>,
    pub content: Option<BlobId>,
    pub notification: Option<BlobId>,
}
pub fn references(bytes: &[u8]) -> Result<MmsReferences, AppError> {
    let envelope = Envelope::decode(bytes)?;
    Ok(MmsReferences {
        operation: (envelope.operation != 0).then_some(envelope.operation),
        content: envelope.content.as_ref().map(|b| b.id),
        notification: envelope.notification.as_ref().map(|b| b.id),
    })
}
/// Private, bounded detail; names and media types do not authorize a decoder,
/// executable content, external URL, or filesystem path.
pub struct MmsDetail {
    pub id: JournalId,
    pub revision: u64,
    pub state: State,
    pub subject: gen_telephony::Text<256>,
    pub content: Option<Summary>,
}
fn error(e: gen_telephony::Error) -> AppError {
    use gen_telephony::Error as E;
    match e {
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
fn notification_key(sim: &[u8; 32], bytes: &[u8]) -> [u8; 32] {
    let mut key = Zeroizing::new([0; 80]);
    key[..16].copy_from_slice(b"ogen.mms.recv.v1");
    key[16..48].copy_from_slice(sim);
    key[48..].copy_from_slice(&gen_crypto::digest(bytes));
    gen_crypto::digest(key.as_slice())
}
impl<D: BlockDevice> Runtime<D> {
    pub(super) fn find_mms_notification(
        &mut self,
        sim: &[u8; 32],
        bytes: &[u8],
    ) -> Result<Option<JournalId>, AppError> {
        self.find_mms_journal(notification_key(sim, bytes))
    }
    /// Called by the durable WAP owner only after the notification blob is
    /// sealed. No operator profile is needed to retain a notification safely.
    pub(super) fn save_unrouted_mms_blob(
        &mut self,
        context: OutgoingContext,
        blob: &Blob,
    ) -> Result<JournalId, AppError> {
        self.key()?;
        self.checkpoint()?;
        if blob.length as usize > mms::MAX_HEADERS {
            return Err(AppError::Invalid);
        }
        let mut bytes = Zeroizing::new([0; mms::MAX_HEADERS]);
        let n = self
            .private_blob_store()
            .read(blob, 0, bytes.as_mut_slice())
            .map_err(error)?;
        if n != blob.length as usize {
            return Err(AppError::Invalid);
        }
        let message = mms::decode(&bytes[..n]).map_err(error)?;
        if message.kind != mms::Kind::Notification {
            return Err(AppError::Invalid);
        }
        let envelope = Envelope {
            operation: 0,
            revision: 1,
            initial_digest: gen_crypto::digest(&bytes[..n]),
            content: None,
            notification: Some(blob.clone()),
        };
        let dedup = notification_key(&context.stable_sim, &bytes[..n]);
        self.insert_mms_journal(MmsJournal {
            context,
            outgoing: false,
            peer: message.from.unwrap_or(""),
            subject: message.subject.unwrap_or(""),
            envelope: envelope.encode().as_slice(),
            dedup,
        })
    }
    /// Trusted service access for an explicitly requested retrieval. An opaque
    /// URL stays inside the protocol owner and is admitted against its profile.
    pub fn load_mms_notification(
        &mut self,
        manager: &ApplicationManager,
        id: JournalId,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        self.mms_authorize(manager, false)?;
        let journal = self.read_communication_record(id)?;
        if journal.kind != Kind::IncomingMms {
            return Err(AppError::Invalid);
        }
        let envelope = Envelope::decode(&journal.tpdu)?;
        let blob = envelope.notification.as_ref().ok_or(AppError::NotFound)?;
        let mut bytes = Zeroizing::new(alloc::vec![0;blob.length as usize]);
        let n = self
            .private_blob_store()
            .read(blob, 0, &mut bytes)
            .map_err(error)?;
        if n != blob.length as usize
            || mms::decode(&bytes).map_err(error)?.kind != mms::Kind::Notification
        {
            return Err(AppError::Invalid);
        }
        self.mms_authorize(manager, false)?;
        Ok(bytes)
    }
    pub fn bind_mms_operation(
        &mut self,
        manager: &ApplicationManager,
        id: JournalId,
        operation: u64,
    ) -> Result<(), AppError> {
        self.mms_authorize(manager, false)?;
        let journal = self.read_communication_record(id)?;
        if journal.kind != Kind::IncomingMms || journal.state != State::PendingDownload {
            return Err(AppError::Invalid);
        }
        let mut envelope = Envelope::decode(&journal.tpdu)?;
        if envelope.operation != 0 {
            return if envelope.operation == operation {
                Ok(())
            } else {
                Err(AppError::Busy)
            };
        }
        let raw = self.load_mms_notification(manager, id)?;
        let notification = mms::decode(&raw).map_err(error)?;
        let record = self.mms_checkpoint(operation)?;
        if record.outgoing()
            || record.state() != StreamState::Prepared
            || record.stable_sim() != &journal.stable_sim
            || record.modem_identity() != &journal.modem_identity
            || notification.transaction_id != Some(record.transaction())
            || notification.content_location != Some(record.url().as_str())
        {
            return Err(AppError::StaleInstance);
        }
        envelope.operation = operation;
        envelope.revision = record.revision();
        self.commit_mms_journal(
            id,
            &journal.tpdu,
            envelope.encode().as_slice(),
            State::PendingDownload,
        )
    }
    fn mms_authorize(&mut self, manager: &ApplicationManager, send: bool) -> Result<(), AppError> {
        self.key()?;
        self.checkpoint()?;
        if manager.policy().locked() {
            return Err(AppError::Locked);
        }
        if manager.policy().killed(if send {
            Resource::MessagesSend
        } else {
            Resource::MessagesRead
        }) {
            return Err(AppError::Denied);
        }
        Ok(())
    }
    fn mms_checkpoint(&mut self, operation: u64) -> Result<Record, AppError> {
        let (revision, bytes) = self
            .private_blob_store()
            .checkpoint_record(operation)
            .map_err(error)?;
        let record = Record::restore(&bytes).map_err(error)?;
        if record.operation() != operation || record.revision() != revision {
            return Err(AppError::StaleInstance);
        }
        Ok(record)
    }
    /// A valid notification becomes visible only after the protocol checkpoint
    /// and this journal entry are durable. This method never starts retrieval.
    pub fn save_mms_notification(
        &mut self,
        manager: &ApplicationManager,
        operation: u64,
        context: OutgoingContext,
        notification: &[u8],
    ) -> Result<JournalId, AppError> {
        self.mms_authorize(manager, false)?;
        if manager.policy().killed(Resource::Cellular) {
            return Err(AppError::Denied);
        }
        let message = mms::decode(notification).map_err(error)?;
        let record = self.mms_checkpoint(operation)?;
        if record.outgoing()
            || record.state() != StreamState::Prepared
            || message.kind != mms::Kind::Notification
            || message.transaction_id != Some(record.transaction())
            || message.content_location != Some(record.url().as_str())
            || record.stable_sim() != &context.stable_sim
            || record.modem_identity() != &context.modem_identity
        {
            return Err(AppError::StaleInstance);
        }
        let initial_digest = gen_crypto::digest(notification);
        let envelope = Envelope {
            notification: None,
            operation,
            revision: record.revision(),
            initial_digest,
            content: None,
        };
        let mut key = Zeroizing::new([0; 80]);
        key[..16].copy_from_slice(b"ogen.mms.recv.v1");
        key[16..48].copy_from_slice(&context.stable_sim);
        key[48..80].copy_from_slice(&initial_digest);
        self.insert_mms_journal(MmsJournal {
            context,
            outgoing: false,
            peer: message.from.unwrap_or(""),
            subject: message.subject.unwrap_or(""),
            envelope: envelope.encode().as_slice(),
            dedup: gen_crypto::digest(key.as_slice()),
        })
    }
    /// Associate the exact sealed SendRequest before the transport's begin().
    /// No caller-controlled AppId is accepted or invented for this system hub.
    pub fn save_mms_outgoing(
        &mut self,
        manager: &ApplicationManager,
        operation: u64,
        context: OutgoingContext,
    ) -> Result<JournalId, AppError> {
        self.mms_authorize(manager, true)?;
        if manager.policy().killed(Resource::Cellular) {
            return Err(AppError::Denied);
        }
        let record = self.mms_checkpoint(operation)?;
        if !record.outgoing()
            || record.state() != StreamState::Prepared
            || record.stable_sim() != &context.stable_sim
            || record.modem_identity() != &context.modem_identity
        {
            return Err(AppError::StaleInstance);
        }
        let blob = record.blob().ok_or(AppError::Invalid)?.clone();
        let summary =
            mms::stream::validate_blob(&mut self.private_blob_store(), &blob).map_err(error)?;
        if summary.kind != mms::Kind::SendRequest
            || summary.transaction.as_str() != record.transaction()
        {
            return Err(AppError::Invalid);
        }
        let mut key = Zeroizing::new([0; 56]);
        key[..16].copy_from_slice(b"ogen.mms.send.v1");
        key[16..48].copy_from_slice(&context.stable_sim);
        key[48..56].copy_from_slice(&operation.to_le_bytes());
        let envelope = Envelope {
            notification: None,
            operation,
            revision: record.revision(),
            initial_digest: blob.sha256,
            content: Some(blob),
        };
        self.insert_mms_journal(MmsJournal {
            context,
            outgoing: true,
            peer: summary
                .to
                .iter()
                .flatten()
                .next()
                .map_or("", |v| v.as_str()),
            subject: summary.subject.as_str(),
            envelope: envelope.encode().as_slice(),
            dedup: gen_crypto::digest(key.as_slice()),
        })
    }
    /// Reconcile facts from storage, including after a crash. This never polls
    /// a transport, resumes a GET, or retries a submitted/uncertain upload.
    pub fn synchronize_mms(
        &mut self,
        manager: &ApplicationManager,
        id: JournalId,
    ) -> Result<State, AppError> {
        self.mms_authorize(manager, false)?;
        let journal = self.read_communication_record(id)?;
        if !matches!(journal.kind, Kind::IncomingMms | Kind::OutgoingMms) {
            return Err(AppError::Invalid);
        }
        let mut envelope = Envelope::decode(&journal.tpdu)?;
        if envelope.operation == 0 {
            return Ok(journal.state);
        }
        let record = self.mms_checkpoint(envelope.operation)?;
        if record.revision() < envelope.revision
            || record.stable_sim() != &journal.stable_sim
            || record.modem_identity() != &journal.modem_identity
            || record.outgoing() != (journal.kind == Kind::OutgoingMms)
        {
            return Err(AppError::StaleInstance);
        }
        let state = if record.outgoing() {
            if matches!(
                record.state(),
                StreamState::Submitted | StreamState::Rejected
            ) {
                let response = record.blob().ok_or(AppError::Invalid)?;
                let summary = mms::stream::validate_blob(&mut self.private_blob_store(), response)
                    .map_err(error)?;
                if summary.kind != mms::Kind::SendConfirmation
                    || summary.transaction.as_str() != record.transaction()
                    || (summary.status == Some(0x80)) != (record.state() == StreamState::Submitted)
                {
                    return Err(AppError::Invalid);
                }
            }
            match record.state() {
                StreamState::Prepared => State::Intent,
                StreamState::Armed => State::InFlight,
                StreamState::Submitted => State::Submitted,
                StreamState::Rejected => State::Failed,
                _ => State::Unknown,
            }
        } else {
            match record.state() {
                StreamState::Prepared => State::PendingDownload,
                StreamState::Armed => State::InFlight,
                StreamState::Rejected => State::Failed,
                StreamState::Received
                | StreamState::Acknowledging
                | StreamState::Complete
                | StreamState::Unknown
                    if record.blob().is_some() =>
                {
                    let blob = record.blob().ok_or(AppError::Invalid)?;
                    let summary = mms::stream::validate_blob(&mut self.private_blob_store(), blob)
                        .map_err(error)?;
                    if summary.kind != mms::Kind::RetrieveConfirmation
                        || summary.status.unwrap_or(0x80) != 0x80
                    {
                        return Err(AppError::Invalid);
                    }
                    if envelope.content.as_ref().is_some_and(|old| old != blob) {
                        return Err(AppError::StaleInstance);
                    }
                    envelope.content = Some(blob.clone());
                    State::Received
                }
                _ => State::Unknown,
            }
        };
        envelope.revision = record.revision();
        self.commit_mms_journal(id, &journal.tpdu, envelope.encode().as_slice(), state)?;
        Ok(state)
    }
    /// Supervisor recovery only: authenticates the journal association and its
    /// checkpoint. Merely loading this record never resumes network traffic.
    pub fn load_mms_record(
        &mut self,
        manager: &ApplicationManager,
        id: JournalId,
    ) -> Result<Record, AppError> {
        self.mms_authorize(manager, false)?;
        let journal = self.read_communication_record(id)?;
        if !matches!(journal.kind, Kind::IncomingMms | Kind::OutgoingMms) {
            return Err(AppError::Invalid);
        }
        let envelope = Envelope::decode(&journal.tpdu)?;
        if envelope.operation == 0 {
            return Err(AppError::NotFound);
        }
        let record = self.mms_checkpoint(envelope.operation)?;
        if record.revision() < envelope.revision
            || record.stable_sim() != &journal.stable_sim
            || record.modem_identity() != &journal.modem_identity
            || record.outgoing() != (journal.kind == Kind::OutgoingMms)
        {
            return Err(AppError::StaleInstance);
        }
        Ok(record)
    }
    pub fn read_mms_detail(
        &mut self,
        manager: &ApplicationManager,
        id: JournalId,
    ) -> Result<MmsDetail, AppError> {
        self.mms_authorize(manager, false)?;
        let record = self.read_communication_record(id)?;
        if !matches!(record.kind, Kind::IncomingMms | Kind::OutgoingMms) {
            return Err(AppError::Invalid);
        }
        let envelope = Envelope::decode(&record.tpdu)?;
        let content = if let Some(blob) = &envelope.content {
            Some(mms::stream::validate_blob(&mut self.private_blob_store(), blob).map_err(error)?)
        } else {
            None
        };
        self.mms_authorize(manager, false)?;
        Ok(MmsDetail {
            id,
            revision: envelope.revision,
            state: record.state,
            subject: gen_telephony::Text::new(record.text.as_str()).map_err(error)?,
            content,
        })
    }
    /// Output is scrubbed before admission and on every error. The caller owns
    /// the copied private bytes and must scrub them on view/scope revocation.
    pub fn read_mms_part(
        &mut self,
        manager: &ApplicationManager,
        id: JournalId,
        revision: u64,
        part: u8,
        offset: u32,
        output: &mut [u8],
    ) -> Result<usize, AppError> {
        output.zeroize();
        let result = (|| {
            self.mms_authorize(manager, false)?;
            if output.is_empty() || output.len() > CHUNK_BYTES {
                return Err(AppError::Invalid);
            }
            let record = self.read_communication_record(id)?;
            if !matches!(record.kind, Kind::IncomingMms | Kind::OutgoingMms) {
                return Err(AppError::Invalid);
            }
            let envelope = Envelope::decode(&record.tpdu)?;
            if revision != envelope.revision {
                return Err(AppError::StaleInstance);
            }
            let blob = envelope.content.as_ref().ok_or(AppError::NotFound)?;
            let summary =
                mms::stream::validate_blob(&mut self.private_blob_store(), blob).map_err(error)?;
            let part = summary
                .parts
                .get(part as usize)
                .and_then(Option::as_ref)
                .ok_or(AppError::Invalid)?;
            let remaining = part.length.checked_sub(offset).ok_or(AppError::Invalid)? as usize;
            let count = remaining.min(output.len());
            if count == 0 {
                return Ok(0);
            }
            let absolute = part.offset.checked_add(offset).ok_or(AppError::Invalid)?;
            let n = self
                .private_blob_store()
                .read(blob, absolute, &mut output[..count])
                .map_err(error)?;
            if n != count {
                return Err(AppError::Invalid);
            }
            self.mms_authorize(manager, false)?;
            Ok(n)
        })();
        if result.is_err() {
            output.zeroize();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn envelope_rejects_truncation_noncanonical_flags_and_unbounded_ranges() {
        let envelope = Envelope {
            notification: None,
            operation: 1,
            revision: 1,
            initial_digest: [3; 32],
            content: Some(Blob {
                id: BlobId(2),
                length: 20,
                sha256: [4; 32],
            }),
        };
        let wire = envelope.encode();
        assert_eq!(
            references(&wire[..]).unwrap(),
            MmsReferences {
                operation: Some(1),
                content: Some(BlobId(2)),
                notification: None
            }
        );
        for n in 0..wire.len() {
            assert!(Envelope::decode(&wire[..n]).is_err());
        }
        for index in [5, 13, 21] {
            let mut invalid = *wire;
            invalid[index..index + if index == 21 { 32 } else { 8 }].fill(0);
            assert!(Envelope::decode(&invalid).is_err());
        }
        let mut invalid = *wire;
        invalid[53] = 0;
        assert!(Envelope::decode(&invalid).is_err());
        invalid = *wire;
        invalid[62..66].copy_from_slice(&((mms::MAX_PDU + 1) as u32).to_le_bytes());
        assert!(Envelope::decode(&invalid).is_err());
        let empty = Envelope {
            notification: None,
            operation: 2,
            revision: 1,
            initial_digest: [3; 32],
            content: None,
        }
        .encode();
        assert_eq!(
            references(&empty[..]).unwrap(),
            MmsReferences {
                operation: Some(2),
                content: None,
                notification: None
            }
        );
    }
}
