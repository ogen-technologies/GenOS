//! Explicit copy/verify/commit from v1 into a separate blank destination. The
//! source is never modified. Interrupted destinations are not auto-formatted.
use super::*;
use gen_crypto::DigestState;
impl<D: BlockDevice> ObjectStore<D> {
    /// Privileged offline migration. `checkpoint` runs between chunks of at
    /// most 8 KiB and can cancel by returning false. No destination header is
    /// published until every byte has been copied, flushed and read back.
    /// Logical revisions are preserved because scoped AEAD binds to them.
    pub fn copy_v1_to_v2<T: BlockDevice>(
        &mut self,
        mut destination: T,
        mut checkpoint: impl FnMut() -> bool,
    ) -> Result<ObjectStore<T>, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.reclaim.is_some() {
            return Err(StoreError::Busy);
        }
        if self.version() != Version::V1 {
            return Err(StoreError::Unsupported);
        }
        if ObjectStore::<T>::probe(&mut destination)? != VolumeState::Blank {
            return Err(StoreError::Corrupt);
        }
        let bank_sectors = (destination.sector_count() - DATA_START) / 2;
        if self.directory.live_sectors()? > bank_sectors {
            return Err(StoreError::Capacity);
        }
        let mut directory = self.directory.clone();
        directory.version = Version::V2;
        directory.bank = 0;
        directory.tail = DATA_START;
        let mut buffer = [0; SECTOR_SIZE * 16];
        for (source, target) in self
            .directory
            .entries
            .iter()
            .zip(directory.entries.iter_mut())
        {
            let Some(source) = source else { continue };
            let target = target.as_mut().ok_or(StoreError::Corrupt)?;
            target.sector = directory.tail;
            let mut offset = 0;
            let mut hash = DigestState::default();
            let count = sectors(source.length as usize);
            while offset < count {
                if !checkpoint() {
                    return Err(StoreError::Busy);
                }
                let chunk = (count - offset).min(16) as usize;
                let bytes = &mut buffer[..chunk * SECTOR_SIZE];
                self.device
                    .read_sectors(source.sector + offset, bytes)
                    .map_err(|_| StoreError::Io)?;
                let used = (source.length as u64)
                    .saturating_sub(offset * SECTOR_SIZE as u64)
                    .min(bytes.len() as u64) as usize;
                hash.update(&bytes[..used]);
                destination
                    .write_sectors(target.sector + offset, bytes)
                    .map_err(|_| StoreError::Io)?;
                offset += chunk as u64;
            }
            if hash.finish() != source.digest {
                return Err(StoreError::Corrupt);
            }
            directory.tail += count;
        }
        destination.flush().map_err(|_| StoreError::Io)?;
        for entry in directory.entries.iter().flatten() {
            let mut offset = 0;
            let count = sectors(entry.length as usize);
            let mut hash = DigestState::default();
            while offset < count {
                if !checkpoint() {
                    return Err(StoreError::Busy);
                }
                let chunk = (count - offset).min(16) as usize;
                let bytes = &mut buffer[..chunk * SECTOR_SIZE];
                destination
                    .read_sectors(entry.sector + offset, bytes)
                    .map_err(|_| StoreError::Io)?;
                let used = (entry.length as u64)
                    .saturating_sub(offset * SECTOR_SIZE as u64)
                    .min(bytes.len() as u64) as usize;
                hash.update(&bytes[..used]);
                offset += chunk as u64;
            }
            if hash.finish() != entry.digest {
                return Err(StoreError::Corrupt);
            }
        }
        if !checkpoint() {
            return Err(StoreError::Busy);
        }
        let mut target = ObjectStore {
            device: destination,
            directory,
            bank_sectors,
            poisoned: false,
            reclaim: None,
        };
        target.persist_directory(&target.directory.clone())?;
        Ok(target)
    }
}
