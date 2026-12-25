//! Durable private blob/checkpoint boundary for MMS and RSP service owners.
//! Implementations belong to Runtime/Gen-Cypher storage, never to codecs/UI.
use crate::Error;

pub const CHUNK_BYTES: usize = 4096;
pub const CHECKPOINT_BYTES: usize = 2048;

/// Opaque, never-reused identity within one encrypted storage scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlobId(pub u64);

/// A sealed immutable blob. Hash covers plaintext in order; storage must also
/// authenticate scope, blob identity, manifest, length and every chunk.
#[derive(Clone, Eq, PartialEq)]
pub struct Blob {
    pub id: BlobId,
    pub length: u32,
    pub sha256: [u8; 32],
}
impl core::fmt::Debug for Blob {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Blob")
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}

/// Every method completes one bounded storage quantum outside the UI cadence.
/// Ok denotes durable completion. Errors must not publish a partial seal or
/// checkpoint; recovery may see either complete checkpoint after uncertain I/O.
/// The implementation owns quota reservation and a unique encrypted scope.
pub trait Store {
    /// Release a terminal slot only after its references have been retired
    /// durably. The operation identity is never reused.
    fn retire_checkpoint(&mut self, _operation: u64) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    /// Reserve globally unique operation identities and their checkpoint slots
    /// atomically in this encrypted scope. N is in 1..=16; no identity reuse.
    fn reserve_operations<const N: usize>(&mut self) -> Result<[u64; N], Error> {
        Err(Error::Unsupported)
    }
    /// Read an authenticated checkpoint without exposing the storage key/scope.
    /// Return its revision and copied length; absent identity is None.
    fn read_checkpoint(
        &mut self,
        _operation: u64,
        _output: &mut [u8],
    ) -> Result<Option<(u64, usize)>, Error> {
        Err(Error::Unsupported)
    }
    fn reserve(&mut self, maximum: u32) -> Result<BlobId, Error>;
    /// Offset must equal durable staged length; an identical replay at the same
    /// offset is idempotent. Conflicting or sparse writes are rejected.
    fn append(&mut self, id: BlobId, offset: u32, data: &[u8]) -> Result<(), Error>;
    /// Atomically publish only a blob whose length and SHA-256 match staging.
    fn seal(&mut self, id: BlobId, length: u32, sha256: [u8; 32]) -> Result<Blob, Error>;
    /// Authenticate each returned range and its manifest before copying bytes.
    /// Output is at most CHUNK_BYTES. Fill the output or the remaining bytes at
    /// EOF; a shorter read is an error. Unsealed IDs cannot be read here.
    fn read(&mut self, blob: &Blob, offset: u32, output: &mut [u8]) -> Result<usize, Error>;
    fn discard(&mut self, id: BlobId) -> Result<(), Error>;
    /// Atomic durable replace, max CHECKPOINT_BYTES, with anti-rollback revision
    /// enforced by the store. Identity and protocol are inside authenticated data.
    fn checkpoint(&mut self, operation: u64, revision: u64, data: &[u8]) -> Result<(), Error>;
}
