//! Disposable-volume qualification using the actual OGEN encrypted object
//! store. No user credential, account, recovery code or app data is involved.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
use alloc::vec::Vec;
use gen_crypto::{LocalVault, VaultHeader, digest};
use gen_hal::services::BlockDevice;
use gen_storage::{ObjectId, ObjectStore};

// Public factory credential, intentionally unsuitable for provisioning users.
const CREDENTIAL: &[u8] = b"OGEN factory volume qualification only";
const PAYLOAD: &[u8] = b"OGEN native encrypted persistence qualification v1:";
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Store,
    Crypto,
    Foreign,
    Contents,
    Authentication,
}
fn header_id() -> ObjectId {
    ObjectId(digest(b"ogen.lab.volume.header.v1"))
}
fn record_id() -> ObjectId {
    ObjectId(digest(b"ogen.lab.volume.record.v1"))
}
fn payload(nonce: &[u8; 16], revision: u8) -> Vec<u8> {
    let mut bytes = PAYLOAD.to_vec();
    bytes.extend_from_slice(nonce);
    bytes.push(revision);
    bytes
}
fn check<D: BlockDevice>(
    s: &mut ObjectStore<D>,
    v: &LocalVault,
    nonce: &[u8; 16],
) -> Result<(), Error> {
    if s.keys().count() != 2 {
        return Err(Error::Contents);
    }
    let o = s.read(record_id()).map_err(|_| Error::Store)?;
    let plain = v
        .decrypt_record(None, &record_id().0, o.revision, &o.bytes)
        .map_err(|_| Error::Crypto)?;
    if *plain != payload(nonce, 2) {
        return Err(Error::Contents);
    }
    // Object identity and committed revision must both authenticate. This
    // check uses real ciphertext; matching bytes alone do not qualify a store.
    if v.decrypt_record(None, &header_id().0, o.revision, &o.bytes)
        .is_ok()
        || v.decrypt_record(None, &record_id().0, o.revision + 1, &o.bytes)
            .is_ok()
    {
        return Err(Error::Authentication);
    }
    Ok(())
}
/// Mount a host-formatted EMPTY disposable volume; never format native media.
/// Two durable generations exercise data-before-directory ordering and remount.
pub fn exercise<D: BlockDevice>(device: D, nonce: &[u8; 16]) -> Result<D, Error> {
    let mut store = ObjectStore::mount(device).map_err(|_| Error::Store)?;
    if store.keys().next().is_some() {
        return Err(Error::Foreign);
    }
    let (vault, header, recovery) =
        LocalVault::create(&mut CREDENTIAL.to_vec()).map_err(|_| Error::Crypto)?;
    drop(recovery);
    for revision in [1, 2] {
        let mut tx = store.begin(4096).map_err(|_| Error::Store)?;
        if revision == 1 {
            tx.put(header_id(), &header.encode())
                .map_err(|_| Error::Store)?;
        }
        let cipher = vault
            .encrypt_record(
                None,
                &record_id().0,
                tx.revision(),
                &payload(nonce, revision),
            )
            .map_err(|_| Error::Crypto)?;
        tx.put(record_id(), &cipher).map_err(|_| Error::Store)?;
        tx.commit().map_err(|_| Error::Store)?;
    }
    let mut store = ObjectStore::mount(store.into_device()).map_err(|_| Error::Store)?;
    check(&mut store, &vault, nonce)?;
    Ok(store.into_device())
}
/// Runs on the host after the physical reset, against downloaded file bytes.
pub fn verify<D: BlockDevice>(device: D, nonce: &[u8; 16]) -> Result<(), Error> {
    let mut store = ObjectStore::mount(device).map_err(|_| Error::Store)?;
    let header = store.read(header_id()).map_err(|_| Error::Store)?;
    let header = VaultHeader::decode(&header.bytes).map_err(|_| Error::Crypto)?;
    let vault = LocalVault::unlock(&header, &mut CREDENTIAL.to_vec()).map_err(|_| Error::Crypto)?;
    check(&mut store, &vault, nonce)
}
