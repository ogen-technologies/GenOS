//! Supervisor-owned credential prompt metadata. Secret bytes have no wire form
//! and never belong to an application scene, a project or an assistant context.
use crate::{AppError, AppId, AppInstanceId, Text, project_review::Transport};
pub const USERNAME_BYTES: usize = 253;
pub const SECRET_BYTES: usize = 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Bearer,
    Basic,
}
/// One input policy shared by the protected editor and its storage owner. This
/// pure validation returns no copy and has no serialization or application I/O.
pub fn validate_input(kind: Kind, username: &[u8], secret: &[u8]) -> Result<(), AppError> {
    if secret.len() > SECRET_BYTES || username.len() > USERNAME_BYTES {
        return Err(AppError::Capacity);
    }
    if core::str::from_utf8(secret).is_err()
        || core::str::from_utf8(username).is_err()
        || username.iter().chain(secret).any(|b| *b < 32 || *b == 127)
    {
        return Err(AppError::Invalid);
    }
    match kind {
        Kind::Bearer
            if username.is_empty()
                && !secret.is_empty()
                && secret.iter().all(|b| (33..=126).contains(b)) =>
        {
            Ok(())
        }
        Kind::Basic if !username.is_empty() && !username.contains(&b':') => Ok(()),
        _ => Err(AppError::Invalid),
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub application: AppId,
    pub instance: AppInstanceId,
    pub epoch: u64,
    pub project: [u8; 32],
    pub revision: u64,
    pub connection: u32,
    pub slot: u16,
}
impl Scope {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.application.0 == [0; 32]
            || self.instance.generation == 0
            || self.epoch == 0
            || self.project == [0; 32]
            || self.revision == 0
            || self.connection == 0
            || self.slot == 0
        {
            Err(AppError::Invalid)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub token: u64,
    pub scope: Scope,
    pub kind: Kind,
    pub host: Text<253>,
    pub port: u16,
    pub transport: Transport,
    /// Zero means absent. A nonzero revision requires explicit replacement or
    /// deletion consent and optimistic concurrency at the storage owner.
    pub stored_revision: u64,
}
impl Request {
    pub fn validate(&self) -> Result<(), AppError> {
        self.scope.validate()?;
        if self.token == 0
            || self.port == 0
            || self.host.is_empty()
            || self
                .host
                .as_str()
                .bytes()
                .any(|b| !b.is_ascii_alphanumeric() && !b".:-[]".contains(&b))
            || !matches!(
                (self.kind, self.transport),
                (
                    Kind::Basic,
                    Transport::Http | Transport::WebSocket | Transport::Mqtt311 | Transport::Mqtt5
                ) | (Kind::Bearer, Transport::Http | Transport::WebSocket)
            )
        {
            Err(AppError::Invalid)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Save,
    Delete,
    Cancel,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Command {
    pub token: u64,
    pub epoch: u64,
    pub decision: Decision,
}
