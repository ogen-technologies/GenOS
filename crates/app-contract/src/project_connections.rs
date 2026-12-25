//! Public, verified installed-project connections. Secrets and credential
//! authority belong to the separate protected prompt, never this projection.
use crate::{AppError, AppId, Text, project_credentials::Kind, project_review::Transport};
pub const PAGE: usize = 8;
pub const PAGES: u8 = 4;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    List { page: u8 },
    Configure { connection: u32 },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub id: u64,
    pub epoch: u64,
    pub application: AppId,
    pub artifact: [u8; 32],
    pub command: Command,
}
impl Request {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.id == 0
            || self.application.reserved()
            || self.artifact == [0; 32]
            || self.epoch == 0 && !matches!(self.command, Command::List { page: 0 })
            || matches!(self.command, Command::List {page} if page >= PAGES)
            || matches!(self.command, Command::Configure { connection: 0 })
        {
            Err(AppError::Invalid)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub connection: u32,
    pub name: Text<48>,
    pub host: Text<253>,
    pub port: u16,
    pub transport: Transport,
    pub tls: bool,
    pub requires_credential: bool,
    pub credential: Option<Kind>,
}
impl Entry {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.connection == 0
            || self.name.is_empty()
            || self.host.is_empty()
            || self.port == 0
            || self
                .host
                .as_str()
                .bytes()
                .any(|b| !b.is_ascii_alphanumeric() && !b".:-[]".contains(&b))
            || matches!(self.credential, Some(Kind::Bearer))
                && !matches!(self.transport, Transport::Http | Transport::WebSocket)
            || self.credential.is_some() && !self.tls
            || self.credential.is_some() && !self.requires_credential
            || matches!(self.credential, Some(Kind::Basic))
                && !matches!(
                    self.transport,
                    Transport::Http | Transport::WebSocket | Transport::Mqtt311 | Transport::Mqtt5
                )
        {
            Err(AppError::Invalid)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Projection {
    pub request: Request,
    /// Supplied by the supervisor, separately from UI-local request counters.
    pub service_epoch: u64,
    pub version: u64,
    pub page_count: u8,
    pub items: [Option<Entry>; PAGE],
    pub error: Option<AppError>,
}
impl Projection {
    pub fn failure(request: Request, error: AppError) -> Self {
        Self {
            request,
            service_epoch: 0,
            version: 0,
            page_count: 0,
            items: [None; PAGE],
            error: Some(error),
        }
    }
    pub fn validate(&self) -> Result<(), AppError> {
        self.request.validate()?;
        if self.error.is_some() {
            return if self.items.iter().all(Option::is_none)
                && self.page_count == 0
                && self.version == 0
                && self.service_epoch == 0
            {
                Ok(())
            } else {
                Err(AppError::Invalid)
            };
        }
        let Command::List { page } = self.request.command else {
            return Err(AppError::Invalid);
        };
        if self.service_epoch == 0
            || self.version == 0
            || !(1..=PAGES).contains(&self.page_count)
            || page >= self.page_count
        {
            return Err(AppError::Invalid);
        }
        let mut ended = false;
        for (i, item) in self.items.iter().enumerate() {
            let Some(item) = item else {
                ended = true;
                continue;
            };
            if ended
                || self.items[..i]
                    .iter()
                    .flatten()
                    .any(|old| old.connection == item.connection)
            {
                return Err(AppError::Invalid);
            }
            item.validate()?;
        }
        if page + 1 < self.page_count && self.items.iter().any(Option::is_none) {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
}
