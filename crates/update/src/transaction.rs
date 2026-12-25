//! Bounded resumable staging. Activation is a separate, explicit user effect.
use crate::{CHUNK_BYTES, Error, Release, hex, metadata::Target};
use alloc::string::String;
use gen_hal::update::{Recovery, Slot, Trial, UpdateStorage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    Downloading,
    Downloaded,
    ActivationIntent,
    TrialArmed,
    Confirmed,
}
#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub schema: u32,
    pub artifact_sha256: String,
    pub length: u64,
    pub offset: u64,
    pub sequence: u64,
    pub slot: u8,
    pub phase: Phase,
}
impl Journal {
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > 1024 {
            return Err(Error::Capacity);
        }
        let value: Self = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
        if value.schema != 1
            || value.slot > 1
            || value.offset > value.length
            || value.length > crate::IMAGE_LIMIT
            || value.length == 0
            || value.sequence == 0
        {
            return Err(Error::Invalid);
        }
        crate::unhex::<32>(&value.artifact_sha256)?;
        if value.phase != Phase::Downloading && value.offset != value.length {
            return Err(Error::Invalid);
        }
        Ok(value)
    }
}
/// A supervisor creates this only from its typed, explicit installation action.
/// Download completion by itself never constructs or consumes consent.
pub struct InstallConsent {
    hash: [u8; 32],
}
impl InstallConsent {
    pub const fn confirmed_by_user(hash: [u8; 32]) -> Self {
        Self { hash }
    }
}
pub struct Update {
    target: Target,
    journal: Journal,
}
/// Service-owned bounded staging. A transport packet is not a commit boundary.
/// At most 64 KiB is volatile; the durable cursor advances only after flush and
/// journal publication. Drop/cancel replays that bounded tail on the next fetch.
pub struct Staging<S: UpdateStorage> {
    pub store: S,
    pub update: Update,
    buffer: alloc::vec::Vec<u8>,
}
impl<S: UpdateStorage> Staging<S> {
    pub fn new(store: S, update: Update) -> Self {
        Self {
            store,
            update,
            buffer: alloc::vec::Vec::with_capacity(CHUNK_BYTES),
        }
    }
    pub fn append(&mut self, mut bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > CHUNK_BYTES
            || bytes.len() as u64 + self.buffer.len() as u64
                > self.update.journal.length - self.update.journal.offset
        {
            return Err(Error::Capacity);
        }
        while !bytes.is_empty() {
            let n = core::cmp::min(bytes.len(), CHUNK_BYTES - self.buffer.len());
            self.buffer.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
            if self.buffer.len() == CHUNK_BYTES {
                self.flush_pending()?;
            }
        }
        Ok(())
    }
    pub fn flush_pending(&mut self) -> Result<(), Error> {
        if !self.buffer.is_empty() {
            self.update.append(&mut self.store, &self.buffer)?;
            self.buffer.clear();
        }
        Ok(())
    }
}
impl Update {
    pub fn begin<S: UpdateStorage>(
        target: Target,
        installed: &Release,
        firmware: &str,
        store: &mut S,
    ) -> Result<Self, Error> {
        target.release().compatible(installed, firmware)?;
        if store.recovery() != Recovery::IndependentAb {
            return Err(Error::Compatibility);
        }
        let slot = store.confirmed_slot().other();
        if target.length() > store.capacity(slot) {
            return Err(Error::Capacity);
        }
        let journal = Journal {
            schema: 1,
            artifact_sha256: hex(&target.hash()),
            length: target.length(),
            offset: 0,
            sequence: target.release().sequence,
            slot: if slot == Slot::A { 0 } else { 1 },
            phase: Phase::Downloading,
        };
        let update = Self { target, journal };
        update.persist(store)?;
        Ok(update)
    }
    pub fn resume<S: UpdateStorage>(
        target: Target,
        installed: &Release,
        firmware: &str,
        journal: Journal,
        store: &S,
    ) -> Result<Self, Error> {
        target.release().compatible(installed, firmware)?;
        let checked = Journal::decode(&serde_json::to_vec(&journal).map_err(|_| Error::Invalid)?)?;
        if store.recovery() != Recovery::IndependentAb
            || checked.artifact_sha256 != hex(&target.hash())
            || checked.length != target.length()
            || checked.sequence != target.release().sequence
            || checked.phase == Phase::Confirmed
        {
            return Err(Error::State);
        }
        let update = Self {
            target,
            journal: checked,
        };
        update.inactive(store)?;
        Ok(update)
    }
    pub fn journal(&self) -> &Journal {
        &self.journal
    }
    fn slot(&self) -> Slot {
        if self.journal.slot == 0 {
            Slot::A
        } else {
            Slot::B
        }
    }
    fn inactive<S: UpdateStorage>(&self, store: &S) -> Result<(), Error> {
        if self.slot() == store.confirmed_slot()
            || store.capacity(self.slot()) < self.target.length()
        {
            Err(Error::State)
        } else {
            Ok(())
        }
    }
    fn persist<S: UpdateStorage>(&self, store: &mut S) -> Result<(), Error> {
        let bytes = serde_json::to_vec(&self.journal).map_err(|_| Error::Invalid)?;
        store.save_journal(&bytes).map_err(|_| Error::Storage)
    }
    pub fn append<S: UpdateStorage>(&mut self, store: &mut S, bytes: &[u8]) -> Result<(), Error> {
        self.inactive(store)?;
        if self.journal.phase != Phase::Downloading
            || bytes.is_empty()
            || bytes.len() > CHUNK_BYTES
            || bytes.len() as u64 > self.journal.length - self.journal.offset
        {
            return Err(Error::State);
        }
        store
            .write_inactive(self.slot(), self.journal.offset, bytes)
            .map_err(|_| Error::Storage)?;
        store.flush().map_err(|_| Error::Storage)?;
        let old = self.journal.offset;
        self.journal.offset += bytes.len() as u64;
        if let Err(error) = self.persist(store) {
            self.journal.offset = old;
            return Err(error);
        }
        Ok(())
    }
    fn readback<S: UpdateStorage>(&self, store: &mut S, scratch: &mut [u8]) -> Result<(), Error> {
        self.inactive(store)?;
        if scratch.is_empty() || scratch.len() > CHUNK_BYTES {
            return Err(Error::Capacity);
        }
        let mut hasher = Sha256::new();
        let mut offset = 0;
        while offset < self.journal.length {
            let count = core::cmp::min(scratch.len() as u64, self.journal.length - offset) as usize;
            store
                .read(self.slot(), offset, &mut scratch[..count])
                .map_err(|_| Error::Storage)?;
            hasher.update(&scratch[..count]);
            offset += count as u64;
        }
        let hash: [u8; 32] = hasher.finalize().into();
        if hash != self.target.hash() {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    pub fn finish<S: UpdateStorage>(
        &mut self,
        store: &mut S,
        scratch: &mut [u8],
    ) -> Result<(), Error> {
        if self.journal.phase != Phase::Downloading || self.journal.offset != self.journal.length {
            return Err(Error::State);
        }
        self.readback(store, scratch)?;
        self.journal.phase = Phase::Downloaded;
        if let Err(error) = self.persist(store) {
            self.journal.phase = Phase::Downloading;
            return Err(error);
        }
        Ok(())
    }
    pub fn activate<S: UpdateStorage>(
        &mut self,
        store: &mut S,
        consent: InstallConsent,
        scratch: &mut [u8],
    ) -> Result<Trial, Error> {
        if consent.hash != self.target.hash() {
            return Err(Error::Consent);
        }
        if !matches!(
            self.journal.phase,
            Phase::Downloaded | Phase::ActivationIntent | Phase::TrialArmed
        ) {
            return Err(Error::State);
        }
        self.readback(store, scratch)?;
        self.journal.phase = Phase::ActivationIntent;
        self.persist(store)?;
        let trial = Trial {
            slot: self.slot(),
            bytes: self.target.length(),
            sha256: self.target.hash(),
            sequence: self.target.release().sequence,
        };
        store.arm_trial(trial).map_err(|_| Error::Storage)?;
        self.journal.phase = Phase::TrialArmed;
        self.persist(store)?;
        Ok(trial)
    }
}
