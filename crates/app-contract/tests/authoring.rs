use gen_app_contract::{AppError, authoring::*};
#[test]
fn edits_retire_every_old_validation_build_and_publication_receipt() {
    let mut workflow = Workflow::default();
    let revision = workflow.revision();
    assert_eq!(
        workflow.built(revision, [1; 32]),
        Err(AppError::StaleInstance)
    );
    workflow.validated(revision).unwrap();
    workflow.built(revision, [1; 32]).unwrap();
    assert_eq!(
        workflow.review(revision, [2; 32]),
        Err(AppError::StaleInstance)
    );
    workflow.review(revision, [1; 32]).unwrap();
    workflow.submitted(revision, [1; 32]).unwrap();
    assert_eq!(workflow.stage(), Stage::Submitted);
    assert_eq!(
        workflow.submitted(revision, [1; 32]),
        Err(AppError::StaleInstance)
    );
    workflow.edited().unwrap();
    assert_eq!(workflow.stage(), Stage::Draft);
    assert_eq!(workflow.artifact(), None);
    assert_eq!(
        workflow.published(revision, [1; 32]),
        Err(AppError::StaleInstance)
    );
    assert_eq!(workflow.validated(revision), Err(AppError::StaleInstance));
}
#[test]
fn publication_is_correlated_to_the_reviewed_revision_and_exact_artifact() {
    let mut workflow = Workflow::default();
    let revision = workflow.revision();
    workflow.validated(revision).unwrap();
    assert_eq!(workflow.built(revision, [0; 32]), Err(AppError::Invalid));
    workflow.built(revision, [4; 32]).unwrap();
    workflow.review(revision, [4; 32]).unwrap();
    workflow.submitted(revision, [4; 32]).unwrap();
    assert_eq!(
        workflow.published(revision, [5; 32]),
        Err(AppError::StaleInstance)
    );
    workflow.published(revision, [4; 32]).unwrap();
    assert_eq!(workflow.stage(), Stage::Published);
    assert!(Action::Publish.confirmation_required());
    for action in [
        Action::Draft,
        Action::Validate,
        Action::Build,
        Action::Review,
        Action::Publish,
    ] {
        assert!(action.key().len() <= 24);
        assert!(
            action
                .key()
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c == b'_')
        );
    }
    assert!(core::mem::size_of::<Workflow>() <= 56);
}

#[test]
fn creator_ports_correlate_project_source_artifact_and_server_review_receipts() {
    use gen_app_contract::authoring::ports::*;
    let project = ProjectRevision {
        project: [1; 32],
        source_digest: [2; 32],
        revision: 1,
    };
    let request = Request {
        project,
        operation: Operation::Reconcile,
        artifact: Some([3; 32]),
    };
    request.validate().unwrap();
    let receipt = PublicationReceipt {
        project,
        artifact: [3; 32],
        family: [4; 32],
        set_digest: [5; 32],
        review_revision: 2,
        state: PublicationState::Pending,
    };
    assert!(receipt.matches(request));
    assert!(!receipt.matches(Request {
        project: ProjectRevision {
            revision: 2,
            ..project
        },
        ..request
    }));
    assert!(!receipt.matches(Request {
        artifact: Some([9; 32]),
        ..request
    }));
    assert!(
        Request {
            operation: Operation::Build(gen_app_contract::ExecutableArchitecture::X86_64),
            ..request
        }
        .validate()
        .is_err()
    );
    assert!(
        PublisherGrantRef {
            grant: [1; 32],
            epoch: 1,
            publisher: [3; 32],
            key_version: 0
        }
        .validate()
        .is_err()
    );
    assert!(core::mem::size_of::<Request>() <= 128);
    assert!(core::mem::size_of::<PublicationReceipt>() <= 192);
}
