//! Eight durable sealed push capsules, independent of the eight SMS slots.
//! The retained receiver is write-authentication only. A normal lock destroys
//! the vault, not this capability; scope changes and faults destroy both.
use super::*;
use crate::{Runtime, storage};
use gen_apps::ApplicationManager;
use gen_hal::services::BlockDevice;
use gen_storage::{ObjectId, WritePlan};

pub const SLOTS: usize = 8;
pub const SLOT_BYTES: usize = 8192;
pub const META_BYTES: usize = 162;
const OWNER: AppId = {
    let mut x = [0; 32];
    x[31] = 250;
    AppId(x)
};
const INDEX_BYTES: usize = 5 + 72 + SLOTS * 73;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Metadata {
    pub delivery: [u8; 32],
    pub sequence: u64,
    pub publisher_sequence: u64,
    pub application: AppId,
    pub channel: u16,
    pub generation: u64,
    pub expires: u64,
    pub key_id: [u8; 32],
    pub digest: [u8; 32],
}
impl Metadata {
    fn encode(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.delivery);
        out.extend_from_slice(&self.sequence.to_le_bytes());
        out.extend_from_slice(&self.publisher_sequence.to_le_bytes());
        out.extend_from_slice(&self.application.0);
        out.extend_from_slice(&self.channel.to_le_bytes());
        out.extend_from_slice(&self.generation.to_le_bytes());
        out.extend_from_slice(&self.expires.to_le_bytes());
        out.extend_from_slice(&self.key_id);
        out.extend_from_slice(&self.digest);
    }
    fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() != META_BYTES {
            return Err(AppError::Invalid);
        }
        let array =
            |range: core::ops::Range<usize>| bytes[range].try_into().map_err(|_| AppError::Invalid);
        let value = Self {
            delivery: array(0..32)?,
            sequence: u64::from_le_bytes(bytes[32..40].try_into().map_err(|_| AppError::Invalid)?),
            publisher_sequence: u64::from_le_bytes(
                bytes[40..48].try_into().map_err(|_| AppError::Invalid)?,
            ),
            application: AppId(array(48..80)?),
            channel: u16::from_le_bytes(bytes[80..82].try_into().map_err(|_| AppError::Invalid)?),
            generation: u64::from_le_bytes(
                bytes[82..90].try_into().map_err(|_| AppError::Invalid)?,
            ),
            expires: u64::from_le_bytes(bytes[90..98].try_into().map_err(|_| AppError::Invalid)?),
            key_id: array(98..130)?,
            digest: array(130..162)?,
        };
        if value.delivery == [0; 32]
            || value.sequence == 0
            || value.publisher_sequence == 0
            || value.application.reserved()
            || value.channel == 0
            || value.generation == 0
            || value.generation > management::MAX_GENERATION
            || value.key_id == [0; 32]
        {
            return Err(AppError::Invalid);
        }
        Ok(value)
    }
    fn receipt(self) -> Receipt {
        Receipt {
            delivery: self.delivery,
            sequence: self.sequence,
            digest: self.digest,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub delivery: [u8; 32],
    pub sequence: u64,
    pub digest: [u8; 32],
}
impl Receipt {
    const EMPTY: Self = Self {
        delivery: [0; 32],
        sequence: 0,
        digest: [0; 32],
    };
    fn encode(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.delivery);
        out.extend_from_slice(&self.sequence.to_le_bytes());
        out.extend_from_slice(&self.digest);
    }
    fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() != 72 {
            return Err(AppError::Invalid);
        }
        Ok(Self {
            delivery: bytes[..32].try_into().map_err(|_| AppError::Invalid)?,
            sequence: u64::from_le_bytes(bytes[32..40].try_into().map_err(|_| AppError::Invalid)?),
            digest: bytes[40..].try_into().map_err(|_| AppError::Invalid)?,
        })
    }
}
#[derive(Clone, Copy)]
struct Index {
    last: Receipt,
    slots: [Option<Receipt>; SLOTS],
}
impl Index {
    const EMPTY: Self = Self {
        last: Receipt::EMPTY,
        slots: [None; SLOTS],
    };
    fn encode(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(INDEX_BYTES);
        out.extend_from_slice(b"OGPX\x01");
        self.last.encode(&mut out);
        for receipt in self.slots {
            out.push(u8::from(receipt.is_some()));
            receipt.unwrap_or(Receipt::EMPTY).encode(&mut out);
        }
        out
    }
    fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() != INDEX_BYTES || &bytes[..5] != b"OGPX\x01" {
            return Err(AppError::Invalid);
        }
        let mut out = Self {
            last: Receipt::decode(&bytes[5..77])?,
            ..Self::EMPTY
        };
        for i in 0..SLOTS {
            let offset = 77 + i * 73;
            let receipt = Receipt::decode(&bytes[offset + 1..offset + 73])?;
            out.slots[i] = match bytes[offset] {
                0 if receipt == Receipt::EMPTY => None,
                1 if receipt.sequence > 0 && receipt.sequence <= out.last.sequence => Some(receipt),
                _ => return Err(AppError::Invalid),
            };
            if out.slots[i].is_some_and(|r| {
                out.slots[..i]
                    .iter()
                    .flatten()
                    .any(|old| old.delivery == r.delivery || old.sequence == r.sequence)
            }) {
                return Err(AppError::Invalid);
            }
        }
        Ok(out)
    }
}
pub(crate) struct Receiver {
    scope: [u8; 32],
    sealed: Vec<u8>,
    key_id: [u8; 32],
    writer: gen_crypto::receiver::ReceiptWriter,
    index_id: ObjectId,
    objects: [ObjectId; SLOTS],
    index: Index,
    visible: u8,
    policy: [Option<(management::ChannelKey, bool)>; management::CHANNELS],
}
/// Public registration material only. No receive bearer or private KEM key.
pub struct Descriptor {
    pub scope: [u8; 32],
    pub key_id: [u8; 32],
    pub public: Vec<u8>,
}
impl<D: BlockDevice> Runtime<D> {
    pub fn prepare_push_reception(&mut self) -> Result<Descriptor, AppError> {
        self.push_receiver = None;
        if self.temporary_data() {
            return Err(AppError::Denied);
        }
        let (scope, key_id) = self.private_scope(OWNER, 0)?;
        let key = match self.store.read(key_id).map_err(storage) {
            Ok(saved) => {
                let n = gen_crypto::receiver::PUBLIC_BYTES;
                if saved.bytes.len() != 5 + n + 112 || &saved.bytes[..5] != b"OGPK\x01" {
                    return Err(AppError::Invalid);
                }
                let public = saved.bytes[5..5 + n].to_vec();
                let sealed = saved.bytes[5 + n..].to_vec();
                if self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .receipt_public_key(&scope, &sealed)?
                    != public
                {
                    return Err(AppError::Authentication);
                }
                gen_crypto::receiver::ReceiverKey { public, sealed }
            }
            Err(AppError::NotFound) => {
                let key = self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .create_receipt_receiver(&scope)?;
                let mut saved = Vec::with_capacity(1301);
                saved.extend_from_slice(b"OGPK\x01");
                saved.extend_from_slice(&key.public);
                saved.extend_from_slice(&key.sealed);
                let mut plan = WritePlan::new();
                plan.reserve(key_id, saved.len()).map_err(storage)?;
                self.checkpoint()?;
                let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
                tx.put(key_id, &saved).map_err(storage)?;
                tx.commit().map_err(storage)?;
                key
            }
            Err(error) => return Err(error),
        };
        let writer = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .receipt_writer(&scope)?;
        let index_id = self.private_scope(OWNER, 1)?.1;
        let index = match self.store.read(index_id).map_err(storage) {
            Ok(saved) => Index::decode(writer.verify(&scope, &index_id.0, &saved.bytes)?)?,
            Err(AppError::NotFound) => Index::EMPTY,
            Err(error) => return Err(error),
        };
        let mut objects = [ObjectId([0; 32]); SLOTS];
        for (i, id) in objects.iter_mut().enumerate() {
            *id = self.private_scope(OWNER, 2 + i as u32)?.1;
        }
        for (i, id) in objects.iter().enumerate() {
            if self.store.contains(*id) != index.slots[i].is_some() {
                return Err(AppError::Storage);
            }
        }
        self.checkpoint()?;
        let key_id = gen_crypto::digest(&key.public);
        let descriptor = Descriptor {
            scope,
            key_id,
            public: key.public,
        };
        self.push_receiver = Some(Receiver {
            scope,
            key_id,
            sealed: key.sealed,
            writer,
            index_id,
            objects,
            index,
            visible: 0,
            policy: [None; management::CHANNELS],
        });
        Ok(descriptor)
    }
    /// Ordinary vault lock retains this receiver; disable, sign-out, link policy
    /// revocation, faults and shutdown call this explicit stronger boundary.
    pub fn revoke_push_reception(&mut self) {
        self.push_receiver = None;
    }
    pub fn push_spool_count(&self) -> usize {
        self.push_receiver
            .as_ref()
            .map_or(0, |r| r.index.slots.iter().flatten().count())
    }
    pub fn push_public_pending_count(&self) -> u8 {
        self.push_receiver.as_ref().map_or(0, |r| r.visible)
    }
    /// Capture only publication keys and the lock-screen policy, never labels
    /// or content. Recompute the aggregate once when this bounded policy changes.
    pub fn configure_push_projection(
        &mut self,
        projection: &management::Projection,
    ) -> Result<(), AppError> {
        let next = core::array::from_fn(|i| {
            projection.channels[i]
                .as_ref()
                .map(|c| (c.key, c.subscribed && c.policy.enabled && c.policy.on_lock))
        });
        let receiver = self.push_receiver.as_mut().ok_or(AppError::Locked)?;
        if receiver.policy == next {
            return Ok(());
        }
        let mut visible = 0;
        for (i, slot) in receiver.index.slots.iter().enumerate() {
            if slot.is_none() {
                continue;
            }
            let saved = self.store.read(receiver.objects[i]).map_err(storage)?;
            let capsule =
                receiver
                    .writer
                    .verify(&receiver.scope, &receiver.objects[i].0, &saved.bytes)?;
            let metadata =
                Metadata::decode(capsule.get(5..5 + META_BYTES).ok_or(AppError::Invalid)?)?;
            if visible_for(&next, metadata) {
                visible += 1;
            }
        }
        receiver.visible = visible;
        receiver.policy = next;
        Ok(())
    }
    pub fn push_cursor(&self) -> Option<Receipt> {
        self.push_receiver.as_ref().map(|r| r.index.last)
    }
    pub fn push_credit(&self) -> bool {
        self.push_receiver
            .as_ref()
            .is_some_and(|r| r.index.slots.iter().any(Option::is_none))
    }
    /// Returns an ACK only after capsule AND cursor/index share one durable
    /// transaction. Duplicate delivery after commit returns the same receipt.
    pub fn save_sealed_push(
        &mut self,
        metadata: Metadata,
        sealed: &[u8],
        utc: u64,
    ) -> Result<Receipt, AppError> {
        self.checkpoint()?;
        let mut check = Vec::with_capacity(META_BYTES);
        metadata.encode(&mut check);
        Metadata::decode(&check)?;
        if metadata.expires <= utc
            || sealed.len() < 1168
            || 5 + META_BYTES + 2 + sealed.len() + 32 > SLOT_BYTES
            || gen_crypto::digest(sealed) != metadata.digest
        {
            return Err(AppError::Invalid);
        }
        let receiver = self.push_receiver.as_ref().ok_or(AppError::Locked)?;
        if metadata.key_id != receiver.key_id {
            return Err(AppError::Authentication);
        }
        if sealed.get(..8) != Some(b"OGSR\x01\0\0\0")
            || sealed.get(8..40) != Some(receiver.scope.as_slice())
            || sealed.get(40..72) != Some(receiver.key_id.as_slice())
        {
            return Err(AppError::Authentication);
        }
        let receipt = metadata.receipt();
        if receipt == receiver.index.last
            || receiver.index.slots.iter().flatten().any(|r| *r == receipt)
        {
            return Ok(receipt);
        }
        if receipt.sequence <= receiver.index.last.sequence
            || receiver
                .index
                .slots
                .iter()
                .flatten()
                .any(|r| r.delivery == receipt.delivery)
        {
            return Err(AppError::StaleInstance);
        }
        let slot = receiver
            .index
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(AppError::Capacity)?;
        let id = receiver.objects[slot];
        let mut capsule = Vec::with_capacity(5 + META_BYTES + 2 + sealed.len());
        capsule.extend_from_slice(b"OGPS\x01");
        metadata.encode(&mut capsule);
        capsule.extend_from_slice(&(sealed.len() as u16).to_le_bytes());
        capsule.extend_from_slice(sealed);
        let capsule = receiver
            .writer
            .authenticate(&receiver.scope, &id.0, &capsule)?;
        let mut index = receiver.index;
        index.last = receipt;
        index.slots[slot] = Some(receipt);
        let index_bytes =
            receiver
                .writer
                .authenticate(&receiver.scope, &receiver.index_id.0, &index.encode())?;
        let index_id = receiver.index_id;
        let mut plan = WritePlan::new();
        plan.reserve(id, capsule.len()).map_err(storage)?;
        plan.reserve(index_id, index_bytes.len()).map_err(storage)?;
        self.checkpoint()?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            tx.put(id, &capsule).map_err(storage)?;
            tx.put(index_id, &index_bytes).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result?;
        let receiver = self.push_receiver.as_mut().ok_or(AppError::Locked)?;
        receiver.index = index;
        if visible_for(&receiver.policy, metadata) {
            receiver.visible = receiver.visible.saturating_add(1).min(SLOTS as u8);
        }
        Ok(receipt)
    }
    /// At most one capsule is decoded per service pass, only with an open
    /// vault and current installation/channel/user-policy authority. A repeated
    /// import after Center commit cannot recreate dismissed content.
    pub fn import_sealed_push(
        &mut self,
        manager: &ApplicationManager,
        center: &mut Center,
        utc: u64,
        now: u64,
    ) -> Result<bool, AppError> {
        self.clock(now)?;
        self.key()?;
        let (scope, _) = self.private_scope(OWNER, 0)?;
        let receiver = self
            .push_receiver
            .as_ref()
            .filter(|r| r.scope == scope)
            .ok_or(AppError::Locked)?;
        let Some((slot, receipt)) = receiver
            .index
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.map(|r| (i, r)))
            .min_by_key(|(_, r)| r.sequence)
        else {
            return Ok(false);
        };
        let id = receiver.objects[slot];
        let saved = self.store.read(id).map_err(storage)?;
        let capsule = receiver.writer.verify(&scope, &id.0, &saved.bytes)?;
        if capsule.len() < 5 + META_BYTES + 2 || &capsule[..5] != b"OGPS\x01" {
            return Err(AppError::Invalid);
        }
        let metadata = Metadata::decode(&capsule[5..5 + META_BYTES])?;
        let n = u16::from_le_bytes(
            capsule[5 + META_BYTES..7 + META_BYTES]
                .try_into()
                .map_err(|_| AppError::Invalid)?,
        ) as usize;
        let sealed = &capsule[7 + META_BYTES..];
        if n != sealed.len()
            || receipt != metadata.receipt()
            || gen_crypto::digest(sealed) != metadata.digest
            || metadata.key_id != receiver.key_id
        {
            return Err(AppError::Authentication);
        }
        let allowed = center.push_enabled()
            && metadata.expires > utc
            && self.notification_application_current(center, metadata.application)
            && center.channel_generation(metadata.application, metadata.channel)
                == metadata.generation
            && center.channels.iter().flatten().any(|c| {
                c.owner == metadata.application
                    && c.id == metadata.channel
                    && c.enabled
                    && c.policy.enabled
            })
            && manager.get(metadata.application).is_some_and(|record| {
                record
                    .manifest
                    .permissions
                    .contains(gen_app_contract::Resource::Notifications)
                    && record.subject.is_some_and(|s| {
                        manager
                            .policy()
                            .blocked_reason(
                                s,
                                gen_app_contract::Resource::Notifications,
                                self.last_time,
                            )
                            .is_none()
                    })
            });
        if !allowed {
            return self.retire_push_capsule(slot, metadata).map(|()| true);
        }
        // Storage-slot MAC authenticates the exact metadata and sealed body.
        // Rebind this verified body to its delivery AAD before the existing
        // guarded vault API opens the public-key envelope.
        let authenticated = receiver
            .writer
            .authenticate(&scope, &metadata.delivery, sealed)?;
        let clear = self.vault.as_mut().ok_or(AppError::Locked)?.open_receipt(
            &scope,
            &metadata.delivery,
            &receiver.sealed,
            &authenticated,
        );
        let command = match clear.and_then(|clear| application::Command::decode(&clear)) {
            Ok(command) if matches!(&command,application::Command::PublishRegistered{channel,generation,sequence,..}if *channel==metadata.channel&&*generation==metadata.generation&&*sequence==metadata.publisher_sequence) => {
                command
            }
            // A MAC-valid persisted capsule can still carry a malformed or
            // unauthentic remote payload. It must not poison the whole inbox.
            _ => return self.retire_push_capsule(slot, metadata).map(|()| true),
        };
        let mut staged = alloc::boxed::Box::new(center.clone());
        let changed = {
            let installation_epoch = self
                .notification_installation_epoch(metadata.application)
                .ok_or(AppError::StaleInstance)?;
            match staged.application_command_installed(
                metadata.application,
                installation_epoch,
                &command,
                utc,
            ) {
                Ok(changed) => changed,
                Err(AppError::Denied | AppError::StaleInstance) => false,
                Err(error) => return Err(error),
            }
        };
        if changed {
            self.save_notifications(&staged)?;
            *center = *staged;
        }
        self.retire_push_capsule(slot, metadata)?;
        Ok(true)
    }
    fn retire_push_capsule(&mut self, slot: usize, metadata: Metadata) -> Result<(), AppError> {
        let receiver = self.push_receiver.as_ref().ok_or(AppError::Locked)?;
        let scope = receiver.scope;
        let id = *receiver.objects.get(slot).ok_or(AppError::Invalid)?;
        let index_id = receiver.index_id;
        let mut index = receiver.index;
        if index.slots[slot] != Some(metadata.receipt()) {
            return Err(AppError::StaleInstance);
        }
        index.slots[slot] = None;
        let index_bytes = receiver
            .writer
            .authenticate(&scope, &index_id.0, &index.encode())?;
        let mut plan = WritePlan::new();
        plan.reserve(index_id, index_bytes.len()).map_err(storage)?;
        self.checkpoint()?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            tx.remove(id);
            tx.put(index_id, &index_bytes).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result?;
        let receiver = self.push_receiver.as_mut().ok_or(AppError::Locked)?;
        receiver.index = index;
        if visible_for(&receiver.policy, metadata) {
            receiver.visible = receiver.visible.saturating_sub(1);
        }
        Ok(())
    }
}
fn visible_for(
    policy: &[Option<(management::ChannelKey, bool)>; management::CHANNELS],
    metadata: Metadata,
) -> bool {
    policy.iter().flatten().any(|(key, visible)| {
        *visible
            && key.application == metadata.application
            && key.channel == metadata.channel
            && key.generation == metadata.generation
    })
}
