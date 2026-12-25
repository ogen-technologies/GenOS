//! Existing-package adapter, executed by the owner outside rendering. It never
//! compiles source code, acquires publisher authority or bypasses confirmation.
use alloc::{string::String, vec::Vec};
use gen_app_contract::{
    AppError, AppId, AppManifest, ExecutableArchitecture, authoring::ports::ProjectRevision,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Artifact {
    pub project: ProjectRevision,
    pub application: AppId,
    pub artifact: [u8; 32],
    pub publisher: [u8; 32],
    pub manifest_digest: [u8; 32],
    pub architecture: ExecutableArchitecture,
    pub version: u64,
    pub bytes: u32,
}
/// Construction requires a real verified GAPP. These facts remain metadata;
/// the Store independently re-verifies the uploaded bytes and active grant.
pub struct ValidatedArtifact {
    facts: Artifact,
    manifest: AppManifest,
}
impl ValidatedArtifact {
    pub fn inspect(project: ProjectRevision, bytes: &[u8]) -> Result<Self, AppError> {
        project.validate()?;
        let package = gen_package::VerifiedPackage::verify(bytes)?;
        if package.manifest().bundle.as_str().starts_with("os.") {
            return Err(AppError::Denied);
        }
        if let Some(bytes) = package.program() {
            let program =
                gen_studio::compile::Program::decode(bytes).map_err(|_| AppError::Invalid)?;
            let document = program.project();
            let canonical = gen_studio::codec::encode(document).map_err(|_| AppError::Invalid)?;
            if project.project != document.id
                || project.revision != document.revision
                || project.source_digest != gen_crypto::digest(&canonical)
            {
                return Err(AppError::Invalid);
            }
        }
        let parts = gen_package::PackageParts::parse(bytes)?;
        Ok(Self {
            facts: Artifact {
                project,
                application: package.id(),
                artifact: package.artifact(),
                publisher: package.publisher(),
                manifest_digest: gen_crypto::digest(parts.encoded),
                architecture: package.manifest().executable_target().architecture,
                version: package.manifest().version,
                bytes: u32::try_from(bytes.len()).map_err(|_| AppError::Capacity)?,
            },
            manifest: package.manifest().clone(),
        })
    }
    pub const fn facts(&self) -> Artifact {
        self.facts
    }
    pub fn manifest(&self) -> &AppManifest {
        &self.manifest
    }
    pub fn checks_bytes(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.facts.bytes as usize && gen_crypto::digest(bytes) == self.facts.artifact
    }
}
pub struct Publication {
    items: [Option<ValidatedArtifact>; 2],
    set_digest: [u8; 32],
}
impl Publication {
    pub fn new(
        first: ValidatedArtifact,
        second: Option<ValidatedArtifact>,
    ) -> Result<Self, AppError> {
        if let Some(other) = &second {
            let a = first.facts;
            let b = other.facts;
            let mut left = first.manifest.clone();
            let mut right = other.manifest.clone();
            left.target = None;
            right.target = None;
            if a.project != b.project
                || a.application != b.application
                || a.publisher != b.publisher
                || a.version != b.version
                || a.architecture == b.architecture
                || left != right
            {
                return Err(AppError::Invalid);
            }
        }
        let mut items = [Some(first), second];
        if items[1].as_ref().is_some_and(|b| {
            b.facts.artifact < items[0].as_ref().expect("first artifact").facts.artifact
        }) {
            items.swap(0, 1);
        }
        let names: Vec<String> = items
            .iter()
            .flatten()
            .map(|i| crate::hex(&i.facts.artifact))
            .collect();
        let encoded = serde_json::to_vec(&names).map_err(|_| AppError::Invalid)?;
        Ok(Self {
            items,
            set_digest: gen_crypto::digest(&encoded),
        })
    }
    pub const fn set_digest(&self) -> [u8; 32] {
        self.set_digest
    }
    pub fn first(&self) -> Artifact {
        self.items[0].as_ref().expect("first artifact").facts
    }
    pub fn artifacts(&self) -> impl Iterator<Item = Artifact> + '_ {
        self.items.iter().flatten().map(ValidatedArtifact::facts)
    }
    /// A trusted caller presents this exact digest and consumes its own Broker
    /// confirmation before any network mutation. Merely preparing is inert.
    pub fn confirmed(&self, digest: [u8; 32]) -> Result<(), AppError> {
        if digest != self.set_digest {
            return Err(AppError::Denied);
        }
        Ok(())
    }
    pub fn build(&self) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
}
