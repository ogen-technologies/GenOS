use gen_desktop::{
    search::{Mode, Response, SearchContext, Session, Status},
    text::TextBuffer,
};

#[test]
fn provider_responses_are_bound_to_submission_mode_and_private_session() {
    let mut session = Session::new();
    assert!(session.begin().is_none());
    session.edit(|query| {
        query.push('é');
    });
    let simple = session.begin().unwrap();
    session.edit(|query| query.move_cursor(-1));
    assert_eq!(
        session.status(),
        Status::Pending,
        "caret movement preserves the query"
    );
    session.set_mode(Mode::Assistant);
    assert!(!session.complete(simple, Ok(Response::Answer(TextBuffer::new()))));
    let assistant = session.begin().unwrap();
    let request = session.request(assistant).unwrap();
    assert_eq!(request.mode, Mode::Assistant);
    assert_eq!(request.query().as_str(), "é");
    session.clear();
    assert!(session.query().as_str().is_empty());
    assert!(!session.complete(assistant, Ok(Response::Answer(TextBuffer::new()))));
    session.edit(|query| {
        query.push('a');
    });
    assert_ne!(
        session.begin(),
        Some(assistant),
        "lock/clear cannot reuse an old request ID"
    );
}

#[test]
fn contexts_bind_the_current_folder_and_invalidate_query_mode_and_return_identity() {
    let mut session = Session::new();
    session.set_context(SearchContext::Applications(Some(
        gen_desktop::orbit::FolderId(7),
    )));
    session.edit(|query| {
        query.push('é');
    });
    session.set_mode(Mode::Assistant);
    let token = session.token();
    let pending = session.begin().unwrap();
    session.edit(|query| query.move_cursor(-1));
    assert_eq!(
        session.token(),
        token,
        "caret movement keeps the same query identity"
    );
    session.set_context(SearchContext::Applications(Some(
        gen_desktop::orbit::FolderId(8),
    )));
    assert_ne!(session.token(), token);
    assert!(session.query().as_str().is_empty());
    assert_eq!(session.mode(), Mode::Simple);
    assert!(!session.complete(pending, Ok(Response::Answer(TextBuffer::new()))));
    let folder_token = session.token();
    session.set_context(SearchContext::Applications(None));
    assert_ne!(session.token(), folder_token);
    session.edit(|query| {
        query.push('a');
    });
    let first_query = session.token();
    session.edit(|query| {
        query.push('b');
    });
    assert_ne!(
        session.token(),
        first_query,
        "an older destination cannot borrow a replacement query"
    );
}
