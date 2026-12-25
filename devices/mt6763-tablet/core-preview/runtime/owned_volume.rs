//! Exclusive userdata handoff for this board only. The standalone image cannot
//! provision; it requires the exact anchor minted by the enrollment image.
use super::storage_survey::Registers;
use core::sync::atomic::{AtomicBool, Ordering};
use gen_hal::services::{BlockDevice, DeviceError};
use ogen_device_volume::{ANCHOR_SECTORS, Descriptor, Partition};
use ogen_t40_port::msdc::pio;

#[used]
static DESCRIPTOR: &[u8] = include_bytes!(env!("GEN_OS_VOLUME_DESCRIPTOR"));
#[cfg(feature = "device-enrollment")]
#[used]
static PREFIX: &[u8] = include_bytes!(env!("GEN_OS_ENROLLMENT_PREFIX"));
#[cfg(feature = "device-enrollment")]
#[used]
static LEGACY_DIGEST: &[u8; 32] = include_bytes!(env!("GEN_OS_LEGACY_HEAD_DIGEST"));
#[used]
static MODE: &[u8] = if cfg!(feature = "device-enrollment") {
    b"OGEN_NATIVE_PREFIX_ENROLLMENT_V1"
} else {
    b"OGEN_NATIVE_OWNED_VOLUME_V1"
};
static CLAIMED: AtomicBool = AtomicBool::new(false);
pub struct Counter;
impl pio::Counter for Counter {
    fn now(&mut self) -> u64 {
        super::super::ticks()
    }
}
pub type Device = pio::Block<Registers, Counter>;
fn read(
    reader: &mut pio::Reader,
    r: &mut Registers,
    lba: u64,
    out: &mut [u8; 512],
) -> Result<(), DeviceError> {
    super::feed();
    reader
        .read_sector(r, &mut Counter, super::super::HZ, lba, out)
        .map_err(|_| DeviceError::Failed)
}
fn number(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}
#[cfg(feature = "device-enrollment")]
fn enroll(reader: &mut pio::Reader, r: &mut Registers, p: &Descriptor) -> Result<(), DeviceError> {
    if PREFIX.len() != pio::PROVISION_SECTORS as usize * 512 || PREFIX[..128] != *DESCRIPTOR {
        return Err(DeviceError::Failed);
    }
    // Distinct installer lease: no runtime data or neighboring partition can
    // be reached. Only the first 264 sectors, exactly once, anchor committed last.
    let mut scope = pio::ProvisioningScope::new(p.partition().first, p.capacity() as u32, 1)
        .map_err(|_| DeviceError::Failed)?;
    r.allow_enrollment(p).map_err(|_| DeviceError::Failed)?;
    let start = super::super::ticks();
    while let Some(index) = scope.next_sector() {
        if super::super::ticks().wrapping_sub(start) > super::super::HZ * 8 {
            return Err(DeviceError::Timeout);
        }
        super::feed();
        let at = index as usize * 512;
        reader
            .provision_sector(
                r,
                &mut Counter,
                super::super::HZ,
                &mut scope,
                index,
                PREFIX[at..at + 512].try_into().unwrap(),
            )
            .map_err(|_| DeviceError::Failed)?;
    }
    r.close_fixture();
    let mut bytes = [0; 512];
    for index in 0..u64::from(pio::PROVISION_SECTORS) {
        read(reader, r, p.partition().first + index, &mut bytes)?;
        let at = index as usize * 512;
        if bytes != PREFIX[at..at + 512] {
            return Err(DeviceError::Failed);
        }
    }
    super::trace::record(0x1a2, u64::from(pio::PROVISION_SECTORS), 0);
    Ok(())
}
fn initialize() -> Result<Device, DeviceError> {
    let p = Descriptor::parse(DESCRIPTOR).map_err(|_| DeviceError::Failed)?;
    let mut reader = pio::Reader::default();
    let mut r = Registers::default();
    let info = reader
        .read_info(&mut r, &mut Counter, super::super::HZ)
        .map_err(|_| DeviceError::Failed)?;
    if u64::from(info.sectors) != p.capacity() {
        return Err(DeviceError::Failed);
    }
    r.allow_user_reads(&info).map_err(|_| DeviceError::Failed)?;
    let header = super::storage_layout::run(&mut reader, &mut r, &mut Counter, info.sectors)
        .ok_or(DeviceError::Failed)?;
    let partition = p.partition();
    if header.entry_size() != 128 || partition.index > header.entry_count() {
        return Err(DeviceError::Failed);
    }
    let mut bytes = [0; 512];
    read(
        &mut reader,
        &mut r,
        header.entry_lba() + u64::from((partition.index - 1) / 4),
        &mut bytes,
    )?;
    let at = ((partition.index - 1) % 4) as usize * 128;
    let entry = &bytes[at..at + 128];
    let actual = Partition {
        index: partition.index,
        first: number(entry, 32),
        sectors: number(entry, 40)
            .checked_sub(number(entry, 32))
            .and_then(|v| v.checked_add(1))
            .ok_or(DeviceError::Bounds)?,
        guid: entry[16..32].try_into().unwrap(),
    };
    if entry[..16].iter().all(|b| *b == 0)
        || &entry[56..72] != b"u\0s\0e\0r\0d\0a\0t\0a\0"
        || entry[72..128].iter().any(|b| *b != 0)
    {
        return Err(DeviceError::Failed);
    }
    let data = p
        .bind(u64::from(info.sectors), actual)
        .map_err(|_| DeviceError::Failed)?;
    read(&mut reader, &mut r, partition.first, &mut bytes)?;
    if p.verify_anchor_sector(0, &bytes).is_err() {
        // An OGEN anchor, including a damaged or foreign one, is never erased
        // automatically. Legacy data conversion is available only in enrollment.
        if bytes[..8] == *b"OGENVOL1" {
            return Err(DeviceError::Failed);
        }
        #[cfg(not(feature = "device-enrollment"))]
        return Err(DeviceError::Failed);
        #[cfg(feature = "device-enrollment")]
        {
            if gen_crypto::digest(&bytes) != *LEGACY_DIGEST {
                return Err(DeviceError::Failed);
            }
            enroll(&mut reader, &mut r, &p)?;
        }
    }
    for index in 0..ANCHOR_SECTORS {
        read(&mut reader, &mut r, partition.first + index, &mut bytes)?;
        p.verify_anchor_sector(index, &bytes)
            .map_err(|_| DeviceError::Failed)?;
    }
    // An owned store is preformatted. Never fall back to a full-volume blank
    // scan or formatting if both controls are zeroed/damaged.
    let mut control_present = false;
    for index in [0, 128] {
        read(&mut reader, &mut r, data.first + index, &mut bytes)?;
        control_present |= bytes.iter().any(|b| *b != 0);
    }
    if !control_present {
        return Err(DeviceError::Failed);
    }
    r.allow_owned(&p).map_err(|_| DeviceError::Failed)?;
    let lease = pio::VolumeLease::new(data.first, data.sectors, info.sectors, 1, u32::MAX)
        .map_err(|_| DeviceError::Failed)?;
    let mut device = pio::Block::new(reader, r, Counter, super::super::HZ, lease)
        .map_err(|_| DeviceError::Failed)?;
    // The shared store validates its own control banks before the application
    // runtime gets any block capability. Corruption stays an error.
    if gen_storage::ObjectStore::probe(&mut device).map_err(|_| DeviceError::Failed)?
        != gen_storage::VolumeState::Installed
    {
        return Err(DeviceError::Failed);
    }
    device.flush()?;
    super::trace::record(0x1a1, data.first, data.sectors);
    Ok(device)
}
pub fn open() -> Result<Device, DeviceError> {
    core::hint::black_box(MODE);
    if CLAIMED.swap(true, Ordering::AcqRel) {
        return Err(DeviceError::Failed);
    }
    let result = initialize();
    super::trace::record(0x1a0, u64::from(result.is_ok()), u64::from(result.is_err()));
    result
}
