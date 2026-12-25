//! Durable capacity claims shared by every writer in the same ObjectStore.
use super::*;
impl Directory {
    pub(super) fn live_sectors(&self) -> Result<u64, StoreError> {
        self.entries.iter().flatten().try_fold(0u64, |n, e| {
            n.checked_add(e.live_sectors).ok_or(StoreError::Capacity)
        })
    }
    pub(super) fn reserved_sectors(&self) -> Result<u64, StoreError> {
        self.reservations.iter().flatten().try_fold(0u64, |n, r| {
            n.checked_add(r.remaining).ok_or(StoreError::Capacity)
        })
    }
}
impl<D: BlockDevice> ObjectStore<D> {
    /// Reserve live storage capacity durably before an external effect. Physical
    /// append space may require cooperative GC, but unrelated writers cannot
    /// consume this claim. The claim and its later consumption survive crashes.
    pub fn reserve_quota(&mut self, id: ReservationId, bytes: u64) -> Result<(), StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.directory.version != Version::V2 {
            return Err(StoreError::Unsupported);
        }
        if self.reclaim.is_some() {
            return Err(StoreError::Busy);
        }
        if id.operation == 0 || bytes == 0 {
            return Err(StoreError::Capacity);
        }
        let amount = bytes.div_ceil(SECTOR_SIZE as u64);
        if let Some(existing) = self
            .directory
            .reservations
            .iter()
            .flatten()
            .find(|r| r.id == id)
        {
            return if existing.initial == amount {
                Ok(())
            } else {
                Err(StoreError::Busy)
            };
        }
        let slot = self
            .directory
            .reservations
            .iter()
            .position(Option::is_none)
            .ok_or(StoreError::Capacity)?;
        let total = self
            .directory
            .live_sectors()?
            .checked_add(self.directory.reserved_sectors()?)
            .and_then(|n| n.checked_add(amount))
            .ok_or(StoreError::Capacity)?;
        if total > self.bank_sectors {
            return Err(StoreError::Capacity);
        }
        let mut next = self.directory.clone();
        next.generation = next.generation.checked_add(1).ok_or(StoreError::Capacity)?;
        next.reservations[slot] = Some(Reservation {
            id,
            remaining: amount,
            initial: amount,
        });
        self.persist_directory(&next)?;
        self.directory = next;
        Ok(())
    }
    pub fn quota_remaining(&self, id: ReservationId) -> Result<Option<u64>, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        Ok(self
            .directory
            .reservations
            .iter()
            .flatten()
            .find(|r| r.id == id)
            .map(|r| r.remaining * SECTOR_SIZE as u64))
    }
    pub fn release_quota(&mut self, id: ReservationId) -> Result<(), StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.reclaim.is_some() {
            return Err(StoreError::Busy);
        }
        let Some(slot) = self
            .directory
            .reservations
            .iter()
            .position(|r| r.is_some_and(|r| r.id == id))
        else {
            return Ok(());
        };
        let mut next = self.directory.clone();
        next.generation = next.generation.checked_add(1).ok_or(StoreError::Capacity)?;
        next.reservations[slot] = None;
        self.persist_directory(&next)?;
        self.directory = next;
        Ok(())
    }
    pub(super) fn admit_plan(
        &self,
        plan: &WritePlan,
        reservation: Option<ReservationId>,
    ) -> Result<(), StoreError> {
        let live = self.directory.live_sectors()?;
        let replaced = plan.object_keys().try_fold(0u64, |n, key| {
            n.checked_add(
                self.directory
                    .entries
                    .iter()
                    .flatten()
                    .find(|e| e.key == key)
                    .map_or(0, |e| e.live_sectors),
            )
            .ok_or(StoreError::Capacity)
        })?;
        let upper = live
            .checked_sub(replaced)
            .and_then(|n| n.checked_add(plan.object_sectors()))
            .ok_or(StoreError::Capacity)?;
        let growth = upper.saturating_sub(live);
        let reserved = self.directory.reserved_sectors()?;
        let allowance = if let Some(id) = reservation {
            let r = self
                .directory
                .reservations
                .iter()
                .flatten()
                .find(|r| r.id == id)
                .ok_or(StoreError::NotFound)?;
            if growth > r.remaining {
                return Err(StoreError::Capacity);
            }
            growth
        } else {
            0
        };
        if upper
            .checked_add(reserved - allowance)
            .is_none_or(|n| n > self.bank_sectors)
        {
            return Err(StoreError::Capacity);
        }
        Ok(())
    }
}
impl<D: BlockDevice> Transaction<'_, D> {
    /// Atomic durable claim publication with the owner's manifest. This claims
    /// live capacity, not physical append sectors (which may require GC).
    pub fn reserve_quota(&mut self, id: ReservationId, bytes: u64) -> Result<(), StoreError> {
        if self.next.version != Version::V2 {
            return Err(StoreError::Unsupported);
        }
        if id.operation == 0 || bytes == 0 {
            return Err(StoreError::Capacity);
        }
        let amount = bytes.div_ceil(SECTOR_SIZE as u64);
        if let Some(r) = self.next.reservations.iter().flatten().find(|r| r.id == id) {
            return if r.initial == amount {
                Ok(())
            } else {
                Err(StoreError::Busy)
            };
        }
        let slot = self
            .next
            .reservations
            .iter()
            .position(Option::is_none)
            .ok_or(StoreError::Capacity)?;
        if self
            .next
            .live_sectors()?
            .checked_add(self.next.reserved_sectors()?)
            .and_then(|n| n.checked_add(amount))
            .is_none_or(|n| n > self.store.bank_sectors)
        {
            return Err(StoreError::Capacity);
        }
        self.next.reservations[slot] = Some(Reservation {
            id,
            remaining: amount,
            initial: amount,
        });
        Ok(())
    }
    pub fn release_quota(&mut self, id: ReservationId) {
        for claim in &mut self.next.reservations {
            if claim.is_some_and(|r| r.id == id) {
                *claim = None
            }
        }
    }

    pub(super) fn admit_live(&self, live: u64) -> Result<(), StoreError> {
        let old = self.store.directory.live_sectors()?;
        let growth = live.saturating_sub(old);
        let reserved = self.next.reserved_sectors()?;
        let allowance = if let Some(id) = self.reservation {
            let r = self
                .next
                .reservations
                .iter()
                .flatten()
                .find(|r| r.id == id)
                .ok_or(StoreError::NotFound)?;
            if growth > r.remaining {
                return Err(StoreError::Capacity);
            }
            growth
        } else {
            0
        };
        if live
            .checked_add(reserved - allowance)
            .is_none_or(|n| n > self.store.bank_sectors)
        {
            return Err(StoreError::Capacity);
        }
        Ok(())
    }
    pub(super) fn consume_reservation(&mut self) -> Result<(), StoreError> {
        let live = self.next.live_sectors()?;
        self.admit_live(live)?;
        if let Some(id) = self.reservation {
            let growth = live.saturating_sub(self.store.directory.live_sectors()?);
            let claim = self
                .next
                .reservations
                .iter_mut()
                .flatten()
                .find(|r| r.id == id)
                .ok_or(StoreError::NotFound)?;
            claim.remaining = claim
                .remaining
                .checked_sub(growth)
                .ok_or(StoreError::Capacity)?;
        }
        Ok(())
    }
}
