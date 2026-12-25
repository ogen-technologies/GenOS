//! Privileged cryptographic services. No keys or password material implement Debug.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod blob;
mod local;
pub mod receiver;
pub use gen_cypher::{
    FileCipher, FileOptions, SymmetricOptions,
    vault::{Handle, Usage, Vault},
};
pub use local::*;
use sha3::{Digest, Sha3_256};
pub fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha3_256::digest(bytes).into()
}
/// Incremental form of `digest` for bounded copy/verify jobs. The caller feeds
/// opaque stored bytes; this is an integrity checksum, not an authentication key.
#[derive(Default)]
pub struct DigestState(Sha3_256);
impl DigestState {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
    pub fn finish(self) -> [u8; 32] {
        self.0.finalize().into()
    }
}
pub fn random(output: &mut [u8]) -> Result<(), gen_app_contract::AppError> {
    getrandom::fill(output).map_err(|_| gen_app_contract::AppError::Authentication)
}
pub const PACKAGE_SIGNING_CONTEXT: &[u8] = b"ogen.package.v1";
pub const CRYPTO_RELEASE: &str = "7.0.0";
pub const CRYPTO_SUITE: u16 = gen_cypher::SUITE_ID;
const _: () = assert!(CRYPTO_SUITE == 0x0309);
