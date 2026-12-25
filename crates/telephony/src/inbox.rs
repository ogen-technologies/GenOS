//! Private SMS receipts. A token authorizes deleting one stored modem message
//! only after its exact TPDU has been committed to the encrypted journal.
use crate::{
    Error, SubscriptionId,
    sms::{DeliveredSms, MAX_TPDU},
};
use zeroize::Zeroize;
pub const CAPACITY: usize = 4;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReceiptToken {
    pub(crate) subscription: SubscriptionId,
    pub(crate) modem_epoch: u64,
    pub(crate) sequence: u64,
}
impl ReceiptToken {
    /// Trusted backend receipt identity. The backend owns monotone sequences
    /// and must not reuse a token for different content within a modem epoch.
    pub fn new(
        subscription: SubscriptionId,
        modem_epoch: u64,
        sequence: u64,
    ) -> Result<Self, Error> {
        if modem_epoch == 0 || sequence == 0 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            subscription,
            modem_epoch,
            sequence,
        })
    }
    pub fn subscription(self) -> SubscriptionId {
        self.subscription
    }
    pub fn modem_epoch(self) -> u64 {
        self.modem_epoch
    }
    pub fn sequence(self) -> u64 {
        self.sequence
    }
}
pub struct OwnedTpdu {
    bytes: [u8; MAX_TPDU],
    len: usize,
}
impl OwnedTpdu {
    pub fn new(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.is_empty() || bytes.len() > MAX_TPDU {
            return Err(Error::Bounds);
        }
        let mut pdu = Self {
            bytes: [0; MAX_TPDU],
            len: bytes.len(),
        };
        pdu.bytes[..bytes.len()].copy_from_slice(bytes);
        Ok(pdu)
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
impl core::fmt::Debug for OwnedTpdu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OwnedTpdu")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}
impl Drop for OwnedTpdu {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len.zeroize();
    }
}
#[derive(Debug)]
pub struct ReceivedSms {
    pub token: ReceiptToken,
    /// Stable durable deduplication uses stable SIM identity + TPDU digest,
    /// never just the transient token or the modem's reusable storage index.
    pub raw_tpdu: OwnedTpdu,
    pub message: DeliveredSms,
}

/// Private report, committed before acknowledgement just like an incoming SMS.
/// Correlation uses stable SIM identity, destination, MR and SMSC timestamps;
/// modem epochs or an eight-bit MR alone must never select a durable message.
#[derive(Debug)]
pub struct ReceivedReport {
    pub token: ReceiptToken,
    pub raw_tpdu: OwnedTpdu,
    pub report: crate::sms::StatusReport,
}
#[derive(Debug)]
pub struct ReceivedWap {
    pub token: ReceiptToken,
    pub raw_tpdu: OwnedTpdu,
    pub message: crate::sms::binary::DeliveredBinary,
}
