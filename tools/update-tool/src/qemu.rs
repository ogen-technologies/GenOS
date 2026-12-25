//! Explicit regular-file QEMU reference adapter. Never opens block devices.
use crate::{error, read, write};
use gen_hal::{
    services::{BlockDevice, DeviceError, SECTOR_SIZE},
    update::{Slot, Trial, UpdateStorage},
};
use ogen_qemu_update::{DISK_BYTES, SLOT_BYTES, Store};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::OpenOptionsExt,
};
pub struct Disk(File);
impl Disk {
    fn open(path: &str) -> Result<Self, String> {
        if !std::fs::symlink_metadata(path).map_err(error)?.is_file() {
            return Err("regular reference disk required".into());
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(error)?;
        file.try_lock().map_err(error)?;
        let metadata = file.metadata().map_err(error)?;
        if !metadata.is_file() || metadata.len() != DISK_BYTES {
            return Err("reference disk size".into());
        }
        Ok(Self(file))
    }
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        DISK_BYTES / SECTOR_SIZE as u64
    }
    fn read_sector(&mut self, sector: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if sector >= self.sector_count() {
            return Err(DeviceError::Bounds);
        }
        self.0
            .seek(SeekFrom::Start(sector * SECTOR_SIZE as u64))
            .and_then(|_| self.0.read_exact(out))
            .map_err(|_| DeviceError::Failed)
    }
    fn write_sector(&mut self, sector: u64, input: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if sector >= self.sector_count() {
            return Err(DeviceError::Bounds);
        }
        self.0
            .seek(SeekFrom::Start(sector * SECTOR_SIZE as u64))
            .and_then(|_| self.0.write_all(input))
            .map_err(|_| DeviceError::Failed)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.0.sync_all().map_err(|_| DeviceError::Failed)
    }
}
pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("qemu-init") if args.len() == 3 => {
            let image = read(&args[2], SLOT_BYTES as usize)?;
            if image.is_empty() {
                return Err("empty image".into());
            }
            let mut disk = OpenOptions::new()
                .write(true)
                .read(true)
                .create_new(true)
                .mode(0o600)
                .open(&args[1])
                .map_err(error)?;
            disk.set_len(DISK_BYTES).map_err(error)?;
            disk.seek(SeekFrom::Start(Store::<Disk>::slot_offset(Slot::A)))
                .map_err(error)?;
            disk.write_all(&image).map_err(error)?;
            disk.sync_all().map_err(error)?;
            Store::initialize(
                Disk(disk),
                Trial {
                    slot: Slot::A,
                    bytes: image.len() as u64,
                    sha256: gen_update::sha256(&image),
                    sequence: 1,
                },
            )
            .map_err(error)?;
        }
        Some("qemu-select") if args.len() == 3 => {
            let mut store = Store::open(Disk::open(&args[1])?).map_err(error)?;
            let trial = store.select_boot().map_err(error)?;
            let mut image = Vec::with_capacity(trial.bytes as usize);
            let mut cursor = 0;
            let mut scratch = [0; 65536];
            let mut hash = Sha256::new();
            while cursor < trial.bytes {
                let count = (trial.bytes - cursor).min(scratch.len() as u64) as usize;
                store
                    .read(trial.slot, cursor, &mut scratch[..count])
                    .map_err(error)?;
                hash.update(&scratch[..count]);
                image.extend_from_slice(&scratch[..count]);
                cursor += count as u64;
            }
            let digest: [u8; 32] = hash.finalize().into();
            if digest != trial.sha256 {
                return Err(
                    "boot image digest mismatch; trial consumed, restart selects confirmed slot"
                        .into(),
                );
            }
            write(&args[2], &image)?;
            println!(
                "{}",
                serde_json::json!({"slot":if trial.slot==Slot::A {"a"}else{"b"},"sequence":trial.sequence,"sha256":gen_update::hex(&trial.sha256)})
            );
        }
        Some("qemu-status") if args.len() == 2 => {
            let store = Store::open(Disk::open(&args[1])?).map_err(error)?;
            println!(
                "{}",
                serde_json::json!({"confirmed":store.confirmed().sequence,"pending":store.pending().map(|p|p.sequence),"journal":String::from_utf8_lossy(store.journal())})
            );
        }
        _ => {
            return Err("qemu-init DISK IMAGE | qemu-select DISK OUTPUT | qemu-status DISK".into());
        }
    }
    Ok(())
}
