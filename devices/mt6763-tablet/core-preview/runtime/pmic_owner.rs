//! One WACS2 channel: deferred GPU retirement retains its lease across polls.
//! Other samplers defer without clearing or consuming the pending response.
use core::sync::atomic::{AtomicBool, Ordering};
static OWNED: AtomicBool = AtomicBool::new(false);
pub(super) struct Lease;
pub(super) fn take() -> Option<Lease> {
    OWNED
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .ok()
        .map(|_| Lease)
}
impl Drop for Lease {
    fn drop(&mut self) {
        OWNED.store(false, Ordering::Release);
    }
}
