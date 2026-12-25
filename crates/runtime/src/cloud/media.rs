//! Explicitly owned recovery exchange media. This marker is a format contract,
//! never an authority to select, erase or install onto a physical device.
//! Callers supply an admitted, exclusive BlockDevice outside UI/IRQ work.
use crate::Runtime;
use alloc::vec::Vec;
use gen_app_contract::AppError;
use gen_crypto::{RECOVERY_KIT_LIMIT, RecoveryAccess, RecoveryKit, RecoverySecret};
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use zeroize::Zeroizing;

pub const SECTORS: u64 = 1 + RECOVERY_KIT_LIMIT.div_ceil(SECTOR_SIZE) as u64;
const MAGIC: &[u8; 8] = b"OGRM\x01\0\0\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub medium: [u8; 16],
    pub kit_digest: [u8; 32],
    pub bytes: u32,
}
fn header(id: [u8; 16], length: usize, digest: [u8; 32]) -> [u8; SECTOR_SIZE] {
    let mut bytes = [0; SECTOR_SIZE];
    bytes[..8].copy_from_slice(MAGIC);
    bytes[8..24].copy_from_slice(&id);
    bytes[24..32].copy_from_slice(&SECTORS.to_le_bytes());
    bytes[32..36].copy_from_slice(&(length as u32).to_le_bytes());
    bytes[36..68].copy_from_slice(&digest);
    bytes
}
fn check_device(device: &impl BlockDevice, id: [u8; 16]) -> Result<(), AppError> {
    if id == [0; 16] || device.sector_count() != SECTORS {
        return Err(AppError::Invalid);
    }
    Ok(())
}
fn read_header(device: &mut impl BlockDevice, id: [u8; 16]) -> Result<[u8; 512], AppError> {
    check_device(device, id)?;
    let mut bytes = [0; SECTOR_SIZE];
    device
        .read_sector(0, &mut bytes)
        .map_err(|_| AppError::Storage)?;
    if bytes[..8] != *MAGIC
        || bytes[8..24] != id
        || bytes[24..32] != SECTORS.to_le_bytes()
        || bytes[68..].iter().any(|b| *b != 0)
    {
        return Err(AppError::Denied);
    }
    Ok(bytes)
}
/// Initialize only a new, completely blank, exact-sized owned exchange. No
/// existing file, partition or partial export is reformatted by this function.
pub fn prepare(device: &mut impl BlockDevice, id: [u8; 16]) -> Result<(), AppError> {
    check_device(device, id)?;
    let mut scratch = Zeroizing::new([0; SECTOR_SIZE]);
    for sector in 0..SECTORS {
        device
            .read_sector(sector, &mut scratch)
            .map_err(|_| AppError::Storage)?;
        if scratch.iter().any(|b| *b != 0) {
            return Err(AppError::Denied);
        }
    }
    let expected = header(id, 0, [0; 32]);
    device
        .write_sector(0, &expected)
        .map_err(|_| AppError::Storage)?;
    device.flush().map_err(|_| AppError::Storage)?;
    if read_header(device, id)? != expected {
        return Err(AppError::Storage);
    }
    Ok(())
}
/// Read a committed capsule with exact length, zero padding and content hash.
/// The returned kit still requires an independently trusted owner anchor.
pub fn read(device: &mut impl BlockDevice, id: [u8; 16]) -> Result<Zeroizing<Vec<u8>>, AppError> {
    let h = read_header(device, id)?;
    let length = u32::from_le_bytes(h[32..36].try_into().map_err(|_| AppError::Invalid)?) as usize;
    if length == 0 || length > RECOVERY_KIT_LIMIT {
        return Err(AppError::Invalid);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(RECOVERY_KIT_LIMIT));
    let mut scratch = Zeroizing::new([0; SECTOR_SIZE]);
    for sector in 1..SECTORS {
        device
            .read_sector(sector, &mut scratch)
            .map_err(|_| AppError::Storage)?;
        let start = (sector as usize - 1) * SECTOR_SIZE;
        let count = length.saturating_sub(start).min(SECTOR_SIZE);
        bytes.extend_from_slice(&scratch[..count]);
        if scratch[count..].iter().any(|b| *b != 0) {
            return Err(AppError::Invalid);
        }
    }
    if gen_crypto::digest(&bytes) != h[36..68] {
        return Err(AppError::Authentication);
    }
    Ok(bytes)
}
struct Borrowed<'a, D>(&'a mut D);
impl<D: BlockDevice> BlockDevice for Borrowed<'_, D> {
    fn sector_count(&self) -> u64 {
        self.0.sector_count()
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.0.read_sector(n, out)
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.0.write_sector(n, bytes)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.0.flush()
    }
}
/// Carries the supervisor's existing epoch/deadline probe through every media
/// operation, including ObjectStore::format before the canary Runtime exists.
struct Checked<D> {
    device: D,
    probe: Option<fn() -> bool>,
}
impl<D> Checked<D> {
    fn check(&self) -> Result<(), DeviceError> {
        if self.probe.is_some_and(|probe| !probe()) {
            Err(DeviceError::Unavailable)
        } else {
            Ok(())
        }
    }
}
impl<D: BlockDevice> BlockDevice for Checked<D> {
    fn sector_count(&self) -> u64 {
        self.device.sector_count()
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.check()?;
        let result = self.device.read_sector(n, out);
        if self.check().is_err() {
            out.fill(0);
            return Err(DeviceError::Unavailable);
        }
        result
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.check()?;
        let result = self.device.write_sector(n, bytes);
        self.check()?;
        result
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.check()?;
        let result = self.device.flush();
        self.check()?;
        result
    }
}
impl<D: BlockDevice> Runtime<D> {
    /// Durable export alone does not change the locally verified recovery state.
    /// Retrying an identical committed export never rewrites its capsule; a partial write is
    /// refused and requires a separately selected new exchange medium.
    pub fn export_cloud_recovery_media(
        &mut self,
        device: &mut impl BlockDevice,
        id: [u8; 16],
    ) -> Result<Receipt, AppError> {
        let kit = Zeroizing::new(self.export_cloud_recovery_kit()?);
        self.checkpoint()?;
        let mut scoped = Checked {
            device: Borrowed(device),
            probe: self.operation_probe,
        };
        let device = &mut scoped;
        let result = (|| {
            if kit.is_empty() || kit.len() > RECOVERY_KIT_LIMIT {
                return Err(AppError::Capacity);
            }
            let digest = gen_crypto::digest(&kit);
            let expected = header(id, kit.len(), digest);
            let previous = read_header(device, id)?;
            if previous == expected {
                // A preceding response/flush may have failed after the header write.
                // Re-establish durability even when the visible bytes already match.
                device.flush().map_err(|_| AppError::Storage)?;
                if read(device, id)?.as_slice() != kit.as_slice() {
                    return Err(AppError::Authentication);
                }
            } else {
                if previous != header(id, 0, [0; 32]) {
                    return Err(AppError::Denied);
                }
                let mut scratch = Zeroizing::new([0; SECTOR_SIZE]);
                for sector in 1..SECTORS {
                    device
                        .read_sector(sector, &mut scratch)
                        .map_err(|_| AppError::Storage)?;
                    if scratch.iter().any(|b| *b != 0) {
                        return Err(AppError::Denied);
                    }
                }
                for sector in 1..SECTORS {
                    scratch.fill(0);
                    let start = (sector as usize - 1) * SECTOR_SIZE;
                    if start < kit.len() {
                        let count = (kit.len() - start).min(SECTOR_SIZE);
                        scratch[..count].copy_from_slice(&kit[start..start + count]);
                    }
                    device
                        .write_sector(sector, &scratch)
                        .map_err(|_| AppError::Storage)?;
                }
                device.flush().map_err(|_| AppError::Storage)?;
                // Header is the only commit marker and is written last. A failed
                // flush/re-read never produces a receipt or a verified recovery.
                device
                    .write_sector(0, &expected)
                    .map_err(|_| AppError::Storage)?;
                device.flush().map_err(|_| AppError::Storage)?;
                if read(device, id)?.as_slice() != kit.as_slice() {
                    return Err(AppError::Authentication);
                }
            }
            Ok(Receipt {
                medium: id,
                kit_digest: digest,
                bytes: kit.len() as u32,
            })
        })();
        self.checkpoint()?;
        result
    }
    /// Actual independent import and remount on a second new owned device. The
    /// source profile cannot provide its key to the verification profile. Only
    /// the recovery secret can open the exported kit and sign the final proof.
    pub fn verify_cloud_recovery_import<C: BlockDevice>(
        &mut self,
        bytes: &[u8],
        secret: &RecoverySecret,
        target: C,
    ) -> Result<[u8; 32], AppError> {
        let status = self.cloud_recovery_status()?.ok_or(AppError::NotFound)?;
        if status.server_disabled {
            return Err(AppError::Denied);
        }
        let kit = RecoveryKit::decode(bytes)?;
        kit.verify(status.owner_anchor, &kit.origin)?;
        if kit.digest()? != status.kit_digest {
            return Err(AppError::Authentication);
        }
        let access = RecoveryAccess::open(&kit, secret, status.owner_anchor, &kit.origin)?;
        self.checkpoint()?;
        let result = (|| {
            let mut random = Zeroizing::new([0; 32]);
            gen_crypto::random(random.as_mut())?;
            let digits = b"0123456789abcdef";
            let mut password = Zeroizing::new(Vec::with_capacity(64));
            for b in random.iter() {
                password.push(digits[usize::from(b >> 4)]);
                password.push(digits[usize::from(b & 15)]);
            }
            let mut independent = Runtime::format(Checked {
                device: target,
                probe: self.operation_probe,
            })?;
            if let Some(probe) = self.operation_probe {
                independent.set_operation_probe(probe);
            }
            let mut provision = Zeroizing::new(password.to_vec());
            independent.provision(&mut gen_apps::ApplicationManager::new(), &mut provision, 0)?;
            let expected = independent.import_recovery_canary(
                bytes,
                secret,
                status.owner_anchor,
                &kit.origin,
            )?;
            let mut reopened = Runtime::mount(independent.into_device())?;
            if let Some(probe) = self.operation_probe {
                reopened.set_operation_probe(probe);
            }
            reopened.unlock(&mut gen_apps::ApplicationManager::new(), &mut password, 0)?;
            if reopened.verify_imported_recovery_canary()? != expected {
                return Err(AppError::Authentication);
            }
            drop(reopened.into_device());
            let proof = access.sign_challenge(&self.recovery_verification_challenge()?)?;
            self.confirm_recovery_verification(status.kit_digest, &proof)?;
            Ok(expected)
        })();
        self.checkpoint()?;
        result
    }
    pub fn verify_cloud_recovery_media<C: BlockDevice>(
        &mut self,
        medium: &mut impl BlockDevice,
        id: [u8; 16],
        secret: &RecoverySecret,
        target: C,
    ) -> Result<[u8; 32], AppError> {
        self.checkpoint()?;
        let result = read(
            &mut Checked {
                device: Borrowed(medium),
                probe: self.operation_probe,
            },
            id,
        );
        self.checkpoint()?;
        let bytes = result?;
        self.verify_cloud_recovery_import(&bytes, secret, target)
    }
}
