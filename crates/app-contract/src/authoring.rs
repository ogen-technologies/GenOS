//! Future application-creation workflow. This is a revision/receipt contract,
//! not a compiler, publisher credential or grant to run code. Trusted service
//! adapters supply validation/build/publication receipts after real checks.
use crate::AppError;
pub mod ports;
pub mod publication;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Action {
    Draft = 1,
    Validate = 2,
    Build = 3,
    Review = 4,
    Publish = 5,
}
impl Action {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Draft => "authoring_draft",
            Self::Validate => "authoring_validate",
            Self::Build => "authoring_build",
            Self::Review => "authoring_review",
            Self::Publish => "authoring_publish",
        }
    }
    pub const fn confirmation_required(self) -> bool {
        matches!(self, Self::Publish)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Draft,
    Validated,
    Built,
    Review,
    Submitted,
    Published,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Workflow {
    revision: u64,
    stage: Stage,
    artifact: Option<[u8; 32]>,
}
impl Default for Workflow {
    fn default() -> Self {
        Self {
            revision: 1,
            stage: Stage::Draft,
            artifact: None,
        }
    }
}
impl Workflow {
    pub const fn revision(&self) -> u64 {
        self.revision
    }
    pub const fn stage(&self) -> Stage {
        self.stage
    }
    pub const fn artifact(&self) -> Option<[u8; 32]> {
        self.artifact
    }
    /// Any edit invalidates previous compile/review receipts. Monotonic
    /// exhaustion refuses the edit instead of recycling an earlier identity.
    pub fn edited(&mut self) -> Result<u64, AppError> {
        let revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        *self = Self {
            revision,
            ..Self::default()
        };
        Ok(revision)
    }
    pub fn validated(&mut self, revision: u64) -> Result<(), AppError> {
        self.require(revision, Stage::Draft)?;
        self.stage = Stage::Validated;
        Ok(())
    }
    pub fn built(&mut self, revision: u64, artifact: [u8; 32]) -> Result<(), AppError> {
        self.require(revision, Stage::Validated)?;
        if artifact == [0; 32] {
            return Err(AppError::Invalid);
        }
        self.artifact = Some(artifact);
        self.stage = Stage::Built;
        Ok(())
    }
    pub fn review(&mut self, revision: u64, artifact: [u8; 32]) -> Result<(), AppError> {
        self.require_artifact(revision, Stage::Built, artifact)?;
        self.stage = Stage::Review;
        Ok(())
    }
    /// The caller must first consume a trusted confirmation for this exact
    /// action/revision/artifact. Text from an assistant is not such a proof.
    pub fn submitted(&mut self, revision: u64, artifact: [u8; 32]) -> Result<(), AppError> {
        self.require_artifact(revision, Stage::Review, artifact)?;
        self.stage = Stage::Submitted;
        Ok(())
    }
    /// A lost HTTP result remains Submitted until an explicit status query
    /// reconciles this artifact. Rebuilding or repeating publication is not a
    /// recovery operation.
    pub fn published(&mut self, revision: u64, artifact: [u8; 32]) -> Result<(), AppError> {
        self.require_artifact(revision, Stage::Submitted, artifact)?;
        self.stage = Stage::Published;
        Ok(())
    }
    fn require(&self, revision: u64, stage: Stage) -> Result<(), AppError> {
        if revision != self.revision || self.stage != stage {
            return Err(AppError::StaleInstance);
        }
        Ok(())
    }
    fn require_artifact(
        &self,
        revision: u64,
        stage: Stage,
        artifact: [u8; 32],
    ) -> Result<(), AppError> {
        self.require(revision, stage)?;
        if self.artifact != Some(artifact) {
            return Err(AppError::StaleInstance);
        }
        Ok(())
    }
}
