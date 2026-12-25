use gen_ims::{
    Error,
    server::{Action, Cancel, State, Transaction},
    sip::{Message, Method, Transport},
    transaction::Key,
};
fn key(method: Method) -> Key {
    Key::new("z9hG4bK-peer", "call", 42, method).unwrap()
}
fn request(method: &str) -> Vec<u8> {
    format!("{method} sip:alice@host SIP/2.0\r\nVia: SIP/2.0/UDP peer;branch=z9hG4bK-peer\r\nCall-ID: call\r\nCSeq: 42 {method}\r\nContent-Length: 0\r\n\r\n").into_bytes()
}
#[test]
fn duplicate_invite_and_cancel_race_never_repeat_application_action() {
    let mut s =
        Transaction::received(key(Method::Invite), 5, Transport::Datagram, 0, 120_000).unwrap();
    let invite = request("INVITE");
    let invite = Message::datagram(&invite).unwrap();
    assert_eq!(s.duplicate(5, 1, &invite), Ok(Action::None));
    s.sent(5, 2, 180).unwrap();
    assert_eq!(s.duplicate(5, 3, &invite), Ok(Action::Retransmit));
    let cancel = request("CANCEL");
    let cancel = Message::datagram(&cancel).unwrap();
    assert_eq!(s.cancel(5, 4, &cancel), Ok(Cancel::BeforeFinal));
    s.sent(5, 5, 200).unwrap();
    assert_eq!(s.cancel(5, 6, &cancel), Ok(Cancel::AfterFinal));
    assert_eq!(s.state(), State::Accepted);
    assert_eq!(s.poll(5, 505), Ok(Action::Retransmit));
    s.acknowledged_success(5, 600).unwrap();
    assert_eq!(s.poll(5, 20_000), Ok(Action::None));
    assert_eq!(s.poll(5, 32_005), Ok(Action::Terminated));
}
#[test]
fn non_success_ack_retains_branch_and_timer_i_does_not_extend() {
    let mut s =
        Transaction::received(key(Method::Invite), 5, Transport::Datagram, 0, 120_000).unwrap();
    s.sent(5, 1, 487).unwrap();
    assert_eq!(s.poll(5, 501), Ok(Action::Retransmit));
    let ack = request("ACK");
    let ack = Message::datagram(&ack).unwrap();
    s.ack_failure(5, 502, &ack).unwrap();
    assert_eq!(s.state(), State::Confirmed);
    s.ack_failure(5, 4000, &ack).unwrap();
    assert_eq!(s.deadline(), Some(5502));
    assert_eq!(s.poll(5, 5502), Ok(Action::Terminated));
}
#[test]
fn accepted_invite_retransmits_even_on_stream_until_ack_and_times_out() {
    let mut s =
        Transaction::received(key(Method::Invite), 5, Transport::Stream, 0, 120_000).unwrap();
    s.sent(5, 1, 200).unwrap();
    assert_eq!(s.poll(5, 501), Ok(Action::Retransmit));
    assert_eq!(s.poll(5, 32_001), Ok(Action::NoAck));
    assert_eq!(s.poll(5, 32_002), Ok(Action::None));
}
#[test]
fn noninvite_final_and_app_timeout_are_bounded_and_generation_safe() {
    let mut s = Transaction::received(key(Method::Message), 5, Transport::Stream, 0, 1000).unwrap();
    assert_eq!(s.poll(6, 1), Err(Error::Stale));
    s.sent(5, 1, 202).unwrap();
    assert_eq!(s.poll(5, 1), Ok(Action::Terminated));
    let mut s =
        Transaction::received(key(Method::Message), 5, Transport::Datagram, 0, 1000).unwrap();
    assert_eq!(s.poll(5, 1000), Ok(Action::ApplicationTimeout));
    let mut s =
        Transaction::received(key(Method::Message), 5, Transport::Datagram, 3, 1000).unwrap();
    assert_eq!(s.poll(5, 2), Err(Error::ClockRollback));
    assert_eq!(s.poll(5, 4), Err(Error::Stale));
}
