//! Trusted system intents. These are not part of the untrusted application ABI.
use crate::AppId;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskIntent {
    Open { app: AppId, request: u64 },
    Close(AppId),
    CloseAll,
}
