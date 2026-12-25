//! BSP-owned recoverable system storage. No generic implementation may write a
//! boot partition or assume slots exist from a manifest's declaration.
use crate::services::DeviceError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    A,
    B,
}
impl Slot {
    pub const fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recovery {
    Unavailable,
    IndependentAb,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Trial {
    pub slot: Slot,
    pub bytes: u64,
    pub sha256: [u8; 32],
    pub sequence: u64,
}
/// The implementation must preserve the confirmed slot and provisioning. All
/// methods run in a service worker, never in the UI or an interrupt handler.
pub trait UpdateStorage {
    fn recovery(&self) -> Recovery;
    fn confirmed_slot(&self) -> Slot;
    fn capacity(&self, slot: Slot) -> u64;
    fn write_inactive(&mut self, slot: Slot, offset: u64, bytes: &[u8]) -> Result<(), DeviceError>;
    fn read(&mut self, slot: Slot, offset: u64, bytes: &mut [u8]) -> Result<(), DeviceError>;
    fn flush(&mut self) -> Result<(), DeviceError>;
    /// Atomic durable replacement, preserving the previous valid record on a
    /// torn write. Repeating an identical intent must be idempotent.
    fn save_journal(&mut self, bytes: &[u8]) -> Result<(), DeviceError>;
    /// Must flush all staged bytes and persist a one-shot trial before returning.
    fn arm_trial(&mut self, trial: Trial) -> Result<(), DeviceError>;
    /// Called by a trusted health owner after boot; stale candidates cannot ack.
    fn confirm_trial(&mut self, trial: Trial) -> Result<(), DeviceError>;
}
