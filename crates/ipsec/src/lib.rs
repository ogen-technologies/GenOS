//! ESP AES-128-GCM packet transform, RFC 4106/RFC 4303, without ESN.
//!
//! The authenticated key-exchange/policy owner must supply fresh key+salt per
//! directional association and enforce traffic selectors. This transform does
//! not negotiate a key, implement IKE, validate a SIM, or install IP routes.
#![no_std]
#![forbid(unsafe_code)]

use aes_gcm::{Aes128Gcm, KeyInit, Nonce, Tag, aead::AeadInPlace};
use zeroize::{Zeroize, Zeroizing};

pub const HEADER_BYTES: usize = 16; // SPI + sequence + explicit IV
pub const TAG_BYTES: usize = 16;
pub const MAX_PACKET_BYTES: usize = 2048;
pub const REPLAY_WINDOW: u32 = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Configuration,
    Capacity,
    Truncated,
    WrongAssociation,
    Replay,
    Authentication,
    Padding,
    Revoked,
    Expired,
    Exhausted,
    ClockRollback,
}

/// Bounds supplied by the authenticated SA owner. Count and byte exhaustion
/// require rekeying; neither sequence nor nonce may be reset in-place.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Configuration {
    pub spi: u32,
    pub generation: u64,
    pub expires_at_ms: u64,
    pub max_packets: u32,
    pub max_bytes: u64,
}
impl Configuration {
    fn validate(self, now_ms: u64) -> Result<(), Error> {
        if self.spi <= 255
            || self.generation == 0
            || self.expires_at_ms <= now_ms
            || self.max_packets == 0
            || self.max_bytes == 0
        {
            return Err(Error::Configuration);
        }
        Ok(())
    }
}

struct Association {
    config: Configuration,
    cipher: Option<Aes128Gcm>,
    salt: [u8; 4],
    last_now: u64,
    packets: u32,
    bytes: u64,
}
impl Association {
    fn new(
        config: Configuration,
        key: Zeroizing<[u8; 16]>,
        salt: [u8; 4],
        now_ms: u64,
    ) -> Result<Self, Error> {
        config.validate(now_ms)?;
        let cipher = Aes128Gcm::new_from_slice(key.as_ref()).map_err(|_| Error::Configuration)?;
        Ok(Self {
            config,
            cipher: Some(cipher),
            salt,
            last_now: now_ms,
            packets: 0,
            bytes: 0,
        })
    }
    fn check(&mut self, generation: u64, now_ms: u64) -> Result<(), Error> {
        if self.cipher.is_none() {
            return Err(Error::Revoked);
        }
        if generation != self.config.generation {
            return Err(Error::WrongAssociation);
        }
        if now_ms < self.last_now {
            self.revoke();
            return Err(Error::ClockRollback);
        }
        self.last_now = now_ms;
        if now_ms >= self.config.expires_at_ms {
            self.revoke();
            return Err(Error::Expired);
        }
        if self.packets >= self.config.max_packets || self.bytes >= self.config.max_bytes {
            self.revoke();
            return Err(Error::Exhausted);
        }
        Ok(())
    }
    fn admit_bytes(&mut self, bytes: usize) -> Result<(), Error> {
        if self
            .bytes
            .checked_add(bytes as u64)
            .is_none_or(|v| v > self.config.max_bytes)
        {
            self.revoke();
            return Err(Error::Exhausted);
        }
        Ok(())
    }
    fn account(&mut self, length: usize) {
        // Checked by check() before any transform.
        self.packets += 1;
        self.bytes += length as u64;
    }
    fn nonce(&self, iv: &[u8]) -> [u8; 12] {
        let mut nonce = [0; 12];
        nonce[..4].copy_from_slice(&self.salt);
        nonce[4..].copy_from_slice(iv);
        nonce
    }
    fn revoke(&mut self) {
        self.cipher = None;
        self.salt.zeroize();
    }
}
impl Drop for Association {
    fn drop(&mut self) {
        self.revoke();
    }
}

pub struct Outbound {
    association: Association,
    next_sequence: Option<u32>,
}
impl Outbound {
    /// Consumes key bytes so the original owner can explicitly discard its copy.
    /// Only a newly negotiated key/salt may construct a new outbound association.
    pub fn new(
        config: Configuration,
        key: Zeroizing<[u8; 16]>,
        salt: [u8; 4],
        now_ms: u64,
    ) -> Result<Self, Error> {
        Ok(Self {
            association: Association::new(config, key, salt, now_ms)?,
            next_sequence: Some(1),
        })
    }
    pub fn seal(
        &mut self,
        generation: u64,
        now_ms: u64,
        next_header: u8,
        payload: &[u8],
        output: &mut [u8],
    ) -> Result<usize, Error> {
        let plain_len = payload.len().checked_add(2).ok_or(Error::Capacity)?;
        let pad = (4 - plain_len % 4) % 4;
        let ciphertext_len = plain_len.checked_add(pad).ok_or(Error::Capacity)?;
        let total = HEADER_BYTES
            .checked_add(ciphertext_len)
            .and_then(|v| v.checked_add(TAG_BYTES))
            .ok_or(Error::Capacity)?;
        if total > MAX_PACKET_BYTES || total > output.len() {
            return Err(Error::Capacity);
        }
        self.association.check(generation, now_ms)?;
        self.association.admit_bytes(total)?;
        let sequence = self.next_sequence.ok_or(Error::Exhausted)?;
        // Consume the nonce before encryption; an unexpected crypto error may
        // never cause reuse on retry.
        self.next_sequence = sequence.checked_add(1);
        output[..4].copy_from_slice(&self.association.config.spi.to_be_bytes());
        output[4..8].copy_from_slice(&sequence.to_be_bytes());
        output[8..16].copy_from_slice(&u64::from(sequence).to_be_bytes());
        let mut aad = [0; 8];
        aad.copy_from_slice(&output[..8]);
        let nonce = self.association.nonce(&output[8..16]);
        let encrypted_end = total - TAG_BYTES;
        let plaintext = &mut output[HEADER_BYTES..encrypted_end];
        plaintext[..payload.len()].copy_from_slice(payload);
        for (index, byte) in plaintext[payload.len()..payload.len() + pad]
            .iter_mut()
            .enumerate()
        {
            *byte = (index + 1) as u8;
        }
        plaintext[ciphertext_len - 2] = pad as u8;
        plaintext[ciphertext_len - 1] = next_header;
        let result = self
            .association
            .cipher
            .as_ref()
            .ok_or(Error::Revoked)?
            .encrypt_in_place_detached(Nonce::from_slice(&nonce), &aad, plaintext);
        let tag = match result {
            Ok(tag) => tag,
            Err(_) => {
                output[..total].zeroize();
                self.revoke();
                return Err(Error::Authentication);
            }
        };
        output[encrypted_end..total].copy_from_slice(&tag);
        self.association.account(total);
        Ok(total)
    }
    pub fn revoke(&mut self) {
        self.association.revoke();
        self.next_sequence = None;
    }
}

#[derive(Default)]
struct Replay {
    highest: u32,
    bits: u128,
}
impl Replay {
    fn check(&self, sequence: u32) -> Result<(), Error> {
        if sequence == 0 {
            return Err(Error::Replay);
        }
        if sequence > self.highest {
            return Ok(());
        }
        let distance = self.highest - sequence;
        if distance >= REPLAY_WINDOW || self.bits & (1u128 << distance) != 0 {
            return Err(Error::Replay);
        }
        Ok(())
    }
    fn commit(&mut self, sequence: u32) {
        if sequence > self.highest {
            let distance = sequence - self.highest;
            self.bits = if distance >= REPLAY_WINDOW {
                1
            } else {
                (self.bits << distance) | 1
            };
            self.highest = sequence;
        } else {
            self.bits |= 1u128 << (self.highest - sequence);
        }
    }
}

pub struct Inbound {
    association: Association,
    replay: Replay,
}
pub struct Authenticated<'a> {
    pub payload: &'a [u8],
    pub next_header: u8,
    pub sequence: u32,
}
impl Inbound {
    pub fn new(
        config: Configuration,
        key: Zeroizing<[u8; 16]>,
        salt: [u8; 4],
        now_ms: u64,
    ) -> Result<Self, Error> {
        Ok(Self {
            association: Association::new(config, key, salt, now_ms)?,
            replay: Replay::default(),
        })
    }
    /// Only returns an authenticated view. Scratch is erased after a failed
    /// authentication or padding check, and replay state advances on success.
    pub fn open<'a>(
        &mut self,
        generation: u64,
        now_ms: u64,
        packet: &[u8],
        output: &'a mut [u8],
    ) -> Result<Authenticated<'a>, Error> {
        if packet.len() < HEADER_BYTES + 4 + TAG_BYTES {
            return Err(Error::Truncated);
        }
        if packet.len() > MAX_PACKET_BYTES {
            return Err(Error::Capacity);
        }
        let encrypted_end = packet.len() - TAG_BYTES;
        let ciphertext_len = encrypted_end - HEADER_BYTES;
        if !ciphertext_len.is_multiple_of(4) {
            return Err(Error::Padding);
        }
        if output.len() < ciphertext_len {
            return Err(Error::Capacity);
        }
        self.association.check(generation, now_ms)?;
        let spi = u32::from_be_bytes([packet[0], packet[1], packet[2], packet[3]]);
        if spi != self.association.config.spi {
            return Err(Error::WrongAssociation);
        }
        let sequence = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
        self.replay.check(sequence)?;
        let nonce = self.association.nonce(&packet[8..16]);
        let plaintext = &mut output[..ciphertext_len];
        plaintext.copy_from_slice(&packet[HEADER_BYTES..encrypted_end]);
        let result = self
            .association
            .cipher
            .as_ref()
            .ok_or(Error::Revoked)?
            .decrypt_in_place_detached(
                Nonce::from_slice(&nonce),
                &packet[..8],
                plaintext,
                Tag::from_slice(&packet[encrypted_end..]),
            );
        if result.is_err() {
            plaintext.zeroize();
            return Err(Error::Authentication);
        }
        let padding = usize::from(plaintext[ciphertext_len - 2]);
        if padding > ciphertext_len - 2 {
            plaintext.zeroize();
            return Err(Error::Padding);
        }
        let length = ciphertext_len - padding - 2;
        if plaintext[length..length + padding]
            .iter()
            .enumerate()
            .any(|(index, &b)| b != (index + 1) as u8)
        {
            plaintext.zeroize();
            return Err(Error::Padding);
        }
        let next_header = plaintext[ciphertext_len - 1];
        // Unauthenticated wire lengths cannot exhaust or revoke an association.
        if let Err(error) = self.association.admit_bytes(packet.len()) {
            plaintext.zeroize();
            return Err(error);
        }
        plaintext[length..].zeroize();
        self.replay.commit(sequence);
        self.association.account(packet.len());
        Ok(Authenticated {
            payload: &output[..length],
            next_header,
            sequence,
        })
    }
    pub fn revoke(&mut self) {
        self.association.revoke();
        self.replay = Replay::default();
    }
}
