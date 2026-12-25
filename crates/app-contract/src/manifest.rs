use crate::{AppError, Permissions, Resource, Text};
mod target;
pub use target::*;
pub const FIELD_CAPACITY: usize = 8;
pub const PACKAGE_LIMIT: usize = 2 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ValueKind {
    Text = 0,
    Integer = 1,
    Boolean = 2,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldDeclaration {
    pub key: Text<24>,
    pub label: Text<32>,
    pub kind: ValueKind,
    pub ttl_seconds: u32,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppManifest {
    pub bundle: Text<64>,
    pub name: Text<48>,
    pub description: Text<96>,
    pub version: u64,
    pub abi: u16,
    pub permissions: Permissions,
    pub data_schema: u32,
    pub icon_color: u32,
    pub fields: [Option<FieldDeclaration>; FIELD_CAPACITY],
    /// CBOR/5 signs the ISA, surfaces and viewport. Historical manifests remain
    /// byte-for-byte unchanged and select only the original AArch64 contract.
    pub target: Option<ExecutableTarget>,
    /// Immutable signed extensions, shared by registry snapshots without copying
    /// SVG source or action schemas onto the kernel stack.
    #[cfg(feature = "metadata")]
    pub integration: Option<alloc::sync::Arc<crate::actions::Integration>>,
}
impl AppManifest {
    pub fn validate(&self) -> Result<(), AppError> {
        let id = self.bundle.as_str().as_bytes();
        if id.len() < 3
            || !id.contains(&b'.')
            || id.first() == Some(&b'.')
            || id.last() == Some(&b'.')
            || id.windows(2).any(|w| w == b"..")
            || id.iter().any(|b| {
                !b.is_ascii_lowercase() && !b.is_ascii_digit() && !matches!(b, b'.' | b'-')
            })
            || self.name.is_empty()
            || self.version == 0
            || self.data_schema == 0
        {
            return Err(AppError::Invalid);
        }
        if !crate::supported_abi(self.abi) {
            return Err(AppError::Unsupported);
        }
        if (self.abi >= 5) != self.target.is_some() {
            return Err(AppError::Unsupported);
        }
        if let Some(target) = self.target {
            target.validate()?;
        }
        #[cfg(feature = "metadata")]
        if let Some(integration) = &self.integration {
            integration.validate(self.permissions)?;
            if self.abi < 4 && !integration.vectors.is_empty() {
                return Err(AppError::Unsupported);
            }
            if self.abi < 3 && integration.actions.iter().any(|a| a.result.is_some()) {
                return Err(AppError::Unsupported);
            }
        }
        let mut ended = false;
        for (i, field) in self.fields.iter().enumerate() {
            if let Some(field) = field {
                if ended
                    || !self.permissions.contains(Resource::DataShare)
                    || field.key.is_empty()
                    || field.label.is_empty()
                    || !(1..=86400).contains(&field.ttl_seconds)
                    || field
                        .key
                        .as_str()
                        .bytes()
                        .any(|b| !b.is_ascii_lowercase() && !b.is_ascii_digit() && b != b'_')
                    || self.fields[..i]
                        .iter()
                        .flatten()
                        .any(|prior| prior.key == field.key)
                {
                    return Err(AppError::Invalid);
                }
            } else {
                ended = true;
            }
        }
        Ok(())
    }
    pub fn executable_target(&self) -> ExecutableTarget {
        self.target.unwrap_or(ExecutableTarget::LEGACY)
    }
}
