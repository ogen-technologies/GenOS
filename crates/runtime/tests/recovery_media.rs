use gen_app_contract::AppError;
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{Runtime, cloud::media};
use gen_system::account::{AccountId, VerifiedAccount};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
static LIVE: AtomicBool = AtomicBool::new(true);
fn live() -> bool {
    LIVE.load(Ordering::Acquire)
}

struct Disk {
    sectors: Vec<[u8; SECTOR_SIZE]>,
    writes: usize,
    flushes: usize,
    fail_write: Option<usize>,
    fail_flush: Option<usize>,
    revoke_write: Option<usize>,
    observed_writes: Option<Arc<AtomicUsize>>,
}
impl Disk {
    fn new(sectors: u64) -> Self {
        Self {
            sectors: vec![[0; SECTOR_SIZE]; sectors as usize],
            writes: 0,
            flushes: 0,
            fail_write: None,
            fail_flush: None,
            revoke_write: None,
            observed_writes: None,
        }
    }
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.sectors.len() as u64
    }
    fn read_sector(&mut self, sector: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self
            .sectors
            .get(sector as usize)
            .ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, sector: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if self.fail_write == Some(self.writes) {
            return Err(DeviceError::Failed);
        }
        *self
            .sectors
            .get_mut(sector as usize)
            .ok_or(DeviceError::Bounds)? = *bytes;
        if self.revoke_write == Some(self.writes) {
            LIVE.store(false, Ordering::Release);
        }
        self.writes += 1;
        if let Some(writes) = &self.observed_writes {
            writes.store(self.writes, Ordering::Release);
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.fail_flush == Some(self.flushes) {
            return Err(DeviceError::Failed);
        }
        self.flushes += 1;
        Ok(())
    }
}
#[test]
fn revocation_stops_media_before_commit_and_is_carried_through_the_independent_runtime() {
    let mut runtime = profile();
    let secret = runtime
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    let mut disk = Disk::new(media::SECTORS);
    media::prepare(&mut disk, [1; 16]).unwrap();
    let initial = disk.writes;
    disk.revoke_write = Some(initial);
    runtime.set_operation_probe(live);
    assert_eq!(
        runtime.export_cloud_recovery_media(&mut disk, [1; 16]),
        Err(AppError::StaleInstance)
    );
    assert_eq!(
        disk.writes,
        initial + 1,
        "no further sector or commit after cancellation"
    );
    assert!(media::read(&mut disk, [1; 16]).is_err());
    LIVE.store(true, Ordering::Release);
    let bytes = runtime.export_cloud_recovery_kit().unwrap();
    let writes = Arc::new(AtomicUsize::new(0));
    let mut target = Disk::new(8192);
    target.revoke_write = Some(0);
    target.observed_writes = Some(writes.clone());
    assert_eq!(
        runtime.verify_cloud_recovery_import(&bytes, &secret, target),
        Err(AppError::StaleInstance)
    );
    assert_eq!(writes.load(Ordering::Acquire), 1);
    LIVE.store(true, Ordering::Release);
    assert!(!runtime.cloud_recovery_status().unwrap().unwrap().verified);
}
#[test]
fn wrong_secret_or_revoked_kit_never_writes_the_verification_volume() {
    let mut runtime = profile();
    let secret = runtime
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    let bytes = runtime.export_cloud_recovery_kit().unwrap();
    let mut other = profile();
    let wrong = other
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    let writes = Arc::new(AtomicUsize::new(0));
    let mut target = Disk::new(8192);
    target.observed_writes = Some(writes.clone());
    assert!(
        runtime
            .verify_cloud_recovery_import(&bytes, &wrong, target)
            .is_err()
    );
    assert_eq!(writes.load(Ordering::Acquire), 0);
    let digest = runtime.cloud_recovery_status().unwrap().unwrap().kit_digest;
    runtime.mark_cloud_recovery_revoked(digest).unwrap();
    let mut target = Disk::new(8192);
    target.observed_writes = Some(writes.clone());
    assert_eq!(
        runtime.verify_cloud_recovery_import(&bytes, &secret, target),
        Err(AppError::Denied)
    );
    assert_eq!(writes.load(Ordering::Acquire), 0);
}
fn profile() -> Runtime<Disk> {
    let mut apps = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk::new(8192)).unwrap();
    runtime
        .provision(
            &mut apps,
            &mut b"recovery media fixture password".to_vec(),
            0,
        )
        .unwrap();
    runtime.cloud_identity().unwrap();
    runtime
        .bind_account(
            &mut apps,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    runtime
}
#[test]
fn recovery_exchange_never_formats_a_foreign_or_partial_medium() {
    for sectors in [0, 1, media::SECTORS - 1, media::SECTORS + 1] {
        let mut disk = Disk::new(sectors);
        assert_eq!(media::prepare(&mut disk, [1; 16]), Err(AppError::Invalid));
        assert_eq!(disk.writes, 0);
    }
    let mut disk = Disk::new(media::SECTORS);
    assert_eq!(media::prepare(&mut disk, [0; 16]), Err(AppError::Invalid));
    disk.sectors.last_mut().unwrap()[511] = 9;
    assert_eq!(media::prepare(&mut disk, [1; 16]), Err(AppError::Denied));
    assert_eq!(disk.writes, 0);
    disk.sectors.last_mut().unwrap()[511] = 0;
    media::prepare(&mut disk, [1; 16]).unwrap();
    let before = disk.writes;
    assert_eq!(media::prepare(&mut disk, [1; 16]), Err(AppError::Denied));
    assert!(media::read(&mut disk, [2; 16]).is_err());
    assert_eq!(disk.writes, before);
}
#[test]
fn export_requires_durable_readback_and_import_proof_requires_an_independent_remount() {
    let mut runtime = profile();
    let secret = runtime
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    let mut disk = Disk::new(media::SECTORS);
    media::prepare(&mut disk, [1; 16]).unwrap();
    let receipt = runtime
        .export_cloud_recovery_media(&mut disk, [1; 16])
        .unwrap();
    assert_eq!(
        receipt.kit_digest,
        runtime.cloud_recovery_status().unwrap().unwrap().kit_digest
    );
    assert!(!runtime.cloud_recovery_status().unwrap().unwrap().verified);
    let writes = disk.writes;
    let flushes = disk.flushes;
    assert_eq!(
        runtime
            .export_cloud_recovery_media(&mut disk, [1; 16])
            .unwrap(),
        receipt
    );
    assert_eq!(disk.writes, writes, "retry must not rewrite the capsule");
    assert!(
        disk.flushes > flushes,
        "retry must establish commit durability again"
    );
    let bytes = media::read(&mut disk, [1; 16]).unwrap();
    assert_eq!(bytes.len(), receipt.bytes as usize);
    disk.sectors[1][0] ^= 1;
    assert!(matches!(
        media::read(&mut disk, [1; 16]),
        Err(AppError::Authentication)
    ));
    disk.sectors[1][0] ^= 1;
    let expected = runtime
        .verify_cloud_recovery_media(&mut disk, [1; 16], &secret, Disk::new(8192))
        .unwrap();
    assert_ne!(expected, [0; 32]);
    assert!(runtime.cloud_recovery_status().unwrap().unwrap().verified);
}
#[test]
fn each_export_write_and_flush_failure_refuses_success_without_verifying_recovery() {
    let mut runtime = profile();
    let _secret = runtime
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    for failing_write in 0..media::SECTORS as usize {
        let mut disk = Disk::new(media::SECTORS);
        media::prepare(&mut disk, [1; 16]).unwrap();
        disk.fail_write = Some(disk.writes + failing_write);
        assert!(
            runtime
                .export_cloud_recovery_media(&mut disk, [1; 16])
                .is_err()
        );
        assert!(!runtime.cloud_recovery_status().unwrap().unwrap().verified);
    }
    for failing_flush in [1, 2] {
        let mut disk = Disk::new(media::SECTORS);
        media::prepare(&mut disk, [1; 16]).unwrap();
        disk.fail_flush = Some(failing_flush);
        assert!(
            runtime
                .export_cloud_recovery_media(&mut disk, [1; 16])
                .is_err()
        );
        assert!(!runtime.cloud_recovery_status().unwrap().unwrap().verified);
        if failing_flush == 2 {
            let writes = disk.writes;
            disk.fail_flush = None;
            runtime
                .export_cloud_recovery_media(&mut disk, [1; 16])
                .unwrap();
            assert_eq!(disk.writes, writes);
        }
    }
}
