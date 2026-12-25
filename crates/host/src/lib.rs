//! Host adapters for tooling and the simulator. No host API enters the OS contracts.
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
pub struct FileDisk {
    file: File,
    sectors: u64,
}
/// Linux OFD locks conflict with QEMU's byte-range locks and remain owned by
/// this open description. POSIX process locks or flock alone do not suffice.
#[cfg(target_os = "linux")]
fn lock_image(file: &File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    let mut lock = libc::flock {
        l_type: libc::F_WRLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: 0,
        l_len: 0,
        l_pid: 0,
    };
    // SAFETY: fd belongs to the live File; flock is fully initialized, writable
    // and alive for this synchronous syscall. No pointer escapes the call.
    let result = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &mut lock) };
    if result < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn lock_image(_: &File) -> std::io::Result<()> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}
impl FileDisk {
    pub fn create(path: impl AsRef<Path>, bytes: u64) -> std::io::Result<Self> {
        if !bytes.is_multiple_of(SECTOR_SIZE as u64) {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(path)?;
        lock_image(&file)?;
        file.set_len(bytes)?;
        file.sync_all()?;
        Ok(Self {
            file,
            sectors: bytes / SECTOR_SIZE as u64,
        })
    }
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(path)?;
        lock_image(&file)?;
        let size = file.metadata()?.len();
        if !size.is_multiple_of(SECTOR_SIZE as u64) {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
        }
        Ok(Self {
            file,
            sectors: size / SECTOR_SIZE as u64,
        })
    }
    fn seek(&mut self, index: u64) -> Result<(), DeviceError> {
        if index >= self.sectors {
            return Err(DeviceError::Bounds);
        }
        self.file
            .seek(SeekFrom::Start(index * SECTOR_SIZE as u64))
            .map(|_| ())
            .map_err(|_| DeviceError::Failed)
    }
}
impl BlockDevice for FileDisk {
    fn sector_count(&self) -> u64 {
        self.sectors
    }
    fn read_sector(
        &mut self,
        index: u64,
        bytes: &mut [u8; SECTOR_SIZE],
    ) -> Result<(), DeviceError> {
        self.seek(index)?;
        self.file.read_exact(bytes).map_err(|_| DeviceError::Failed)
    }
    fn write_sector(&mut self, index: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.seek(index)?;
        self.file.write_all(bytes).map_err(|_| DeviceError::Failed)
    }
    fn read_sectors(&mut self, index: u64, bytes: &mut [u8]) -> Result<(), DeviceError> {
        gen_hal::services::validate_block_range(index, bytes.len(), self.sectors)?;
        if bytes.is_empty() {
            return Ok(());
        }
        self.seek(index)?;
        self.file.read_exact(bytes).map_err(|_| DeviceError::Failed)
    }
    fn write_sectors(&mut self, index: u64, bytes: &[u8]) -> Result<(), DeviceError> {
        gen_hal::services::validate_block_range(index, bytes.len(), self.sectors)?;
        if bytes.is_empty() {
            return Ok(());
        }
        self.seek(index)?;
        self.file.write_all(bytes).map_err(|_| DeviceError::Failed)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.file.sync_all().map_err(|_| DeviceError::Failed)
    }
}
