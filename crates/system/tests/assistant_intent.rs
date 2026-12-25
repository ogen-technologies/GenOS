use gen_system::{Error, assistant::intent::*};
#[test]
fn private_input_and_progress_are_bounded_and_retracted() {
    let request = Request {
        generation: 1,
        epoch: 0,
        command: Command::Refresh,
    };
    request.validate().unwrap();
    let mut projection = Projection::unavailable(request);
    projection.answer = Text::new("private answer").unwrap();
    projection.review = Some(Review {
        run: 1,
        step: 2,
        tool: Tool::StudioPatch,
        label: Text::new("private selection").unwrap(),
        complete: true,
    });
    projection.clear();
    assert_eq!(projection.phase, Phase::Closed);
    assert!(projection.answer.is_empty());
    assert!(projection.review.is_none());
    assert!(!projection.available);
    assert!(core::mem::size_of::<Projection>() <= 2048);
    assert!(Input::new(&"x".repeat(INPUT_BYTES + 1)).is_err());
    let mut input = Input::new("user selection").unwrap();
    assert!(!format!("{input:?}").contains("user selection"));
    input.clear();
    assert!(input.is_empty());
    assert!(Input::new("hidden\u{202e}text").is_err());
}
#[test]
fn sources_and_review_metadata_never_validate_empty_or_reused_identifiers() {
    assert_eq!(
        Source::Studio {
            project: [0; 32],
            revision: 1
        }
        .validate(),
        Err(Error::Invalid)
    );
    assert_eq!(
        SourceContextScoped {
            source: Source::Home,
            epoch: 1,
            session: 0,
            context_revision: 1
        }
        .validate(),
        Err(Error::Invalid)
    );
    assert_eq!(
        Request {
            generation: 0,
            epoch: 0,
            command: Command::Submit
        }
        .validate(),
        Err(Error::Invalid)
    );
    assert_eq!(
        Request {
            generation: 1,
            epoch: 0,
            command: Command::Confirm {
                run: 1,
                step: 0,
                approved: true
            }
        }
        .validate(),
        Err(Error::Invalid)
    );
}
