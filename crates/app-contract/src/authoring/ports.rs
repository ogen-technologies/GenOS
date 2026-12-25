//! Bounded asynchronous boundary for the future creator. Requests reference an
//! owned project, never source code, a compiler path, or a private signing key.
use crate::{AppError, ExecutableArchitecture};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectRevision {
    pub project: [u8; 32],
    pub source_digest: [u8; 32],
    pub revision: u64,
}
impl ProjectRevision {
    pub fn validate(self) -> Result<(), AppError> {
        if self.project == [0; 32] || self.source_digest == [0; 32] || self.revision == 0 {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Validate,
    Build(ExecutableArchitecture),
    Review,
    Submit,
    Reconcile,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub project: ProjectRevision,
    pub operation: Operation,
    pub artifact: Option<[u8; 32]>,
}
impl Request {
    pub fn validate(self) -> Result<(), AppError> {
        self.project.validate()?;
        let needs_artifact = matches!(
            self.operation,
            Operation::Review | Operation::Submit | Operation::Reconcile
        );
        if needs_artifact != self.artifact.is_some() || self.artifact == Some([0; 32]) {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicationState {
    Pending,
    Approved,
    Rejected,
    Withdrawn,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicationReceipt {
    pub project: ProjectRevision,
    pub artifact: [u8; 32],
    pub family: [u8; 32],
    pub set_digest: [u8; 32],
    pub review_revision: u64,
    pub state: PublicationState,
}
impl PublicationReceipt {
    /// Correlation only. Cryptographic validation, active delegation and Store
    /// state are enforced by the trusted adapter before emitting this metadata.
    pub fn matches(self, request: Request) -> bool {
        self.project == request.project
            && request.artifact == Some(self.artifact)
            && self.family != [0; 32]
            && self.set_digest != [0; 32]
            && self.review_revision > 0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResultEvent {
    Validated(ProjectRevision),
    Built {
        project: ProjectRevision,
        architecture: ExecutableArchitecture,
        manifest_digest: [u8; 32],
        artifact: [u8; 32],
    },
    /// A local, exact package review is ready for the user's native install
    /// confirmation. This is neither publisher trust nor Store approval.
    Reviewed {
        project: ProjectRevision,
        artifact: [u8; 32],
    },
    Publication(PublicationReceipt),
    Failed {
        project: ProjectRevision,
        error: AppError,
    },
}
/// One owner, explicit cancellation and generation-stamped completions. An
/// implementation must return immediately and bound its queue; IO, compilation,
/// signing and submission run in the service actor, outside drawing/gestures.
pub trait AuthoringPort {
    fn submit(&mut self, request: Request) -> Result<u64, AppError>;
    fn cancel(&mut self, request: u64) -> Result<(), AppError>;
    fn take_result(&mut self) -> Option<(u64, ResultEvent)>;
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublisherGrantRef {
    pub grant: [u8; 32],
    pub epoch: u64,
    pub publisher: [u8; 32],
    pub key_version: u64,
}
impl PublisherGrantRef {
    /// Opaque reference, not a bearer credential or Admin authority. The owning
    /// Cloud/Store service must resolve audience, subject, expiry and revocation.
    pub fn validate(self) -> Result<(), AppError> {
        if self.grant == [0; 32]
            || self.publisher == [0; 32]
            || self.epoch == 0
            || self.key_version == 0
        {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
}
