use crate::{AppId, AppManifest, Text};
pub const PAGE_CAPACITY: usize = 24;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Listing {
    pub id: AppId,
    pub artifact: [u8; 32],
    pub publisher: [u8; 32],
    pub name: Text<48>,
    pub description: Text<96>,
    pub version: u64,
    pub bytes: u32,
}
/// Local registry projection. Catalogue metadata never grants install authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Installable,
    Installed { version: u64 },
    UpdateAvailable { version: u64 },
    Conflict { version: u64 },
}
impl Listing {
    pub fn availability(&self, installed: Option<(u64, [u8; 32])>) -> Availability {
        match installed {
            None => Availability::Installable,
            Some((version, _)) if self.version > version => {
                Availability::UpdateAvailable { version }
            }
            Some((version, artifact)) if self.version == version && self.artifact != artifact => {
                Availability::Conflict { version }
            }
            Some((version, _)) => Availability::Installed { version },
        }
    }
}
#[derive(Clone, Copy)]
pub struct Catalogue {
    pub items: [Option<Listing>; PAGE_CAPACITY],
    pub next: Option<AppId>,
}
impl Default for Catalogue {
    fn default() -> Self {
        Self {
            items: [None; PAGE_CAPACITY],
            next: None,
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackageReview {
    pub manifest: AppManifest,
    pub publisher: [u8; 32],
    pub trusted: bool,
    pub update: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Intent {
    Refresh,
    Next,
    Select(usize),
    Download(usize),
    ApprovePublisher,
    Install,
}
