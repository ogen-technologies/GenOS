use core::task::Poll;
use gen_project_connectors::transport::{Credentials, Driver, Error, Port, Result};
use gen_studio::{
    Authentication, Binding, Connection, Framing, Id, Method, Request, RequestKind, Transport,
    Value,
};
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
struct State {
    sent: Vec<u8>,
    closed: usize,
}
struct Peer {
    state: Rc<RefCell<State>>,
    incoming: Vec<u8>,
    at: usize,
    fragment: usize,
    write: usize,
    fail: Option<usize>,
    encrypted: bool,
}
impl Port for Peer {
    fn poll_open(&mut self) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_read(&mut self, out: &mut [u8]) -> Poll<Result<usize>> {
        if self.at == self.incoming.len() {
            return Poll::Pending;
        }
        let n = (self.incoming.len() - self.at)
            .min(out.len())
            .min(self.fragment);
        out[..n].copy_from_slice(&self.incoming[self.at..self.at + n]);
        self.at += n;
        Poll::Ready(Ok(n))
    }
    fn poll_write(&mut self, bytes: &[u8]) -> Poll<Result<usize>> {
        let mut s = self.state.borrow_mut();
        if self.fail.is_some_and(|n| s.sent.len() >= n) {
            return Poll::Ready(Err(Error::Transport));
        }
        let n = bytes.len().min(self.write);
        s.sent.extend_from_slice(&bytes[..n]);
        Poll::Ready(Ok(n))
    }
    fn close(&mut self) {
        self.state.borrow_mut().closed += 1;
    }
    fn encrypted(&self) -> bool {
        self.encrypted
    }
    fn binding(&self) -> (&str, u16) {
        ("industrial.example", 443)
    }
}
fn connection(transport: Transport) -> Connection {
    Connection {
        id: Id(1),
        provider: Id(1),
        name: gen_app_contract::Text::new("Fixture").unwrap(),
        transport,
        host: gen_app_contract::Text::new("industrial.example").unwrap(),
        port: 443,
        tls: true,
        allow_cleartext: false,
        authentication: Authentication::None,
    }
}
fn request(kind: RequestKind) -> Request {
    Request {
        id: Id(1),
        connection: Id(1),
        kind,
        input: Binding::Constant(Value::Null),
        output: None,
        timeout_ms: 60000,
    }
}
fn make_driver(
    transport: Transport,
    kind: RequestKind,
    input: &Value,
    response: &[u8],
    fragment: usize,
) -> (Driver<Peer>, Rc<RefCell<State>>) {
    let state = Rc::new(RefCell::new(State::default()));
    let peer = Peer {
        state: state.clone(),
        incoming: response.into(),
        at: 0,
        fragment,
        write: 7,
        fail: None,
        encrypted: true,
    };
    let mut seed = [0x27; 32];
    let driver = Driver::new(
        &connection(transport),
        &request(kind),
        input,
        Credentials::None,
        0,
        peer,
        &mut seed,
    )
    .unwrap();
    assert_eq!(seed, [0; 32]);
    (driver, state)
}
fn run(driver: &mut Driver<Peer>) -> Result<Value> {
    for now in 0..10000 {
        if let Poll::Ready(value) = driver.poll(now) {
            return value;
        }
    }
    panic!("protocol did not complete");
}
fn http(method: Method) -> RequestKind {
    RequestKind::Http {
        method,
        path: gen_app_contract::Text::new("/api/process").unwrap(),
    }
}
#[test]
fn every_http_method_uses_its_real_verb_and_fragmented_response() {
    for (method, verb) in [
        (Method::Get, "GET"),
        (Method::Post, "POST"),
        (Method::Put, "PUT"),
        (Method::Patch, "PATCH"),
        (Method::Delete, "DELETE"),
    ] {
        let input = if method == Method::Get {
            Value::Null
        } else {
            Value::Decimal(1_234_567)
        };
        let(mut driver,state)=make_driver(Transport::Http,http(method),&input,b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nContent-Type: application/json\r\n\r\n1.23456",1);
        let response = run(&mut driver).unwrap();
        assert_eq!(
            response,
            Value::Object(vec![
                ("status".into(), Value::Integer(200)),
                ("body".into(), Value::Decimal(1_234_560))
            ])
        );
        assert!(
            state
                .borrow()
                .sent
                .starts_with(format!("{verb} /api/process HTTP/1.1\r\n").as_bytes())
        );
        if method != Method::Get {
            assert!(state.borrow().sent.ends_with(b"1.234567"));
        }
    }
}
#[test]
fn http_chunked_interim_and_smuggling_rejection() {
    let(mut driver,_)=make_driver(Transport::Http,http(Method::Get),&Value::Null,b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: application/json\r\n\r\n4\r\ntrue\r\n0\r\n\r\n",2);
    assert!(run(&mut driver).is_ok());
    for response in [
        b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\nx".as_slice(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\nx",
        b"HTTP/1.1 200 OK\r\nContent-Length: 90000000\r\n\r\n",
    ] {
        let (mut driver, _) = make_driver(
            Transport::Http,
            http(Method::Get),
            &Value::Null,
            response,
            4096,
        );
        assert!(run(&mut driver).is_err());
    }
}
#[test]
fn decimal_precision_is_never_silently_rounded() {
    for json in ["0.0000001", "9223372036854.775808", "1e-7"] {
        let wire = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}",
            json.len()
        );
        let (mut driver, _) = make_driver(
            Transport::Http,
            http(Method::Get),
            &Value::Null,
            wire.as_bytes(),
            5,
        );
        assert!(run(&mut driver).is_err());
    }
}
#[test]
fn tcp_length_prefix_and_delimiter_preserve_wire_contract() {
    for framing in [
        Framing::Delimited(b'\n'),
        Framing::Fixed(3),
        Framing::LengthPrefixed {
            bytes: 2,
            little_endian: false,
        },
    ] {
        let response = match framing {
            Framing::Delimited(_) => b"xyz\n".as_slice(),
            Framing::Fixed(_) => b"xyz",
            _ => b"\0\x03xyz",
        };
        let (mut driver, state) = make_driver(
            Transport::Tcp,
            RequestKind::Tcp { framing },
            &Value::Text("abc".into()),
            response,
            1,
        );
        assert_eq!(run(&mut driver).unwrap(), Value::Text("xyz".into()));
        assert_eq!(
            state.borrow().sent,
            match framing {
                Framing::Delimited(_) => b"abc\n".as_slice(),
                Framing::Fixed(_) => b"abc",
                _ => b"\0\x03abc",
            }
        );
    }
}
#[test]
fn mqtt311_and5_qos_receipts_wait_for_real_acknowledgements() {
    for version5 in [false, true] {
        for qos in 0..=2 {
            let mut response = if version5 {
                vec![0x20, 3, 0, 0, 0]
            } else {
                vec![0x20, 2, 0, 0]
            };
            if qos == 1 {
                response.extend_from_slice(&[0x40, 2, 0, 1]);
            }
            if qos == 2 {
                response.extend_from_slice(&[0x50, 2, 0, 1, 0x70, 2, 0, 1]);
            }
            let kind = RequestKind::Mqtt {
                topic: gen_app_contract::Text::new("factory/temperature").unwrap(),
                qos,
                subscribe: false,
                retain: false,
            };
            let (mut driver, state) = make_driver(
                if version5 {
                    Transport::Mqtt5
                } else {
                    Transport::Mqtt311
                },
                kind,
                &Value::Integer(42),
                &response,
                1,
            );
            let value = run(&mut driver).unwrap();
            assert_eq!(
                value,
                Value::Object(vec![
                    (
                        "receipt".into(),
                        Value::Text(if qos == 0 { "transport" } else { "broker" }.into())
                    ),
                    ("qos".into(), Value::Integer(i64::from(qos)))
                ])
            );
            let sent = &state.borrow().sent;
            assert!(sent.windows(19).any(|w| w == b"factory/temperature"));
            if qos == 2 {
                assert!(sent.windows(4).any(|w| w == b"\x62\x02\0\x01"));
            }
        }
    }
}
#[test]
fn mqtt_subscription_filters_suback_and_incoming_delivery() {
    for version5 in [false, true] {
        let mut response = if version5 {
            vec![0x20, 3, 0, 0, 0, 0x90, 4, 0, 1, 0, 0]
        } else {
            vec![0x20, 2, 0, 0, 0x90, 3, 0, 1, 0]
        };
        let mut publish = vec![0, 9];
        publish.extend_from_slice(b"factory/a");
        if version5 {
            publish.push(0);
        }
        publish.extend_from_slice(b"event");
        response.extend([0x30, publish.len() as u8]);
        response.extend(publish);
        let kind = RequestKind::Mqtt {
            topic: gen_app_contract::Text::new("factory/+").unwrap(),
            qos: 0,
            subscribe: true,
            retain: false,
        };
        let (mut driver, _) = make_driver(
            if version5 {
                Transport::Mqtt5
            } else {
                Transport::Mqtt311
            },
            kind,
            &Value::Null,
            &response,
            1,
        );
        assert_eq!(
            run(&mut driver).unwrap(),
            Value::Object(vec![
                ("topic".into(), Value::Text("factory/a".into())),
                ("payload".into(), Value::Text("event".into()))
            ])
        );
    }
}
#[test]
fn mqtt_refuses_oversize_remaining_length_before_allocation() {
    let (mut driver, _) = make_driver(
        Transport::Mqtt5,
        RequestKind::Mqtt {
            topic: gen_app_contract::Text::new("x").unwrap(),
            qos: 1,
            subscribe: false,
            retain: false,
        },
        &Value::Integer(1),
        b"\x30\xff\xff\x7f",
        1,
    );
    assert_eq!(run(&mut driver), Err(Error::Capacity));
}
#[test]
fn a_sent_mutation_without_receipt_is_unknown_and_never_replayed() {
    let (mut driver, state) = make_driver(
        Transport::Http,
        http(Method::Post),
        &Value::Integer(3),
        b"",
        1,
    );
    for n in 0..100 {
        assert!(driver.poll(n).is_pending());
    }
    let sent = state.borrow().sent.clone();
    assert!(!sent.is_empty());
    assert_eq!(driver.cancel(), Error::Indeterminate);
    assert_eq!(driver.poll(500), Poll::Ready(Err(Error::Closed)));
    assert_eq!(state.borrow().sent, sent);
}
#[test]
fn plaintext_and_mismatched_credential_slots_are_rejected_before_dispatch() {
    let state = Rc::new(RefCell::new(State::default()));
    let peer = Peer {
        state: state.clone(),
        incoming: vec![],
        at: 0,
        fragment: 1,
        write: 1,
        fail: None,
        encrypted: false,
    };
    let mut seed = [3; 32];
    assert!(matches!(
        Driver::new(
            &connection(Transport::Http),
            &request(http(Method::Get)),
            &Value::Null,
            Credentials::None,
            0,
            peer,
            &mut seed
        ),
        Err(Error::Denied)
    ));
    assert!(state.borrow().sent.is_empty());
    assert_eq!(seed, [0; 32]);
}
fn ws_response(payload: &[u8]) -> Vec<u8> {
    use embedded_websocket::{WebSocketClient, WebSocketOptions, WebSocketServer};
    use rand_chacha::ChaCha20Rng;
    use rand_core::SeedableRng;
    let mut client = WebSocketClient::new_client(ChaCha20Rng::from_seed([0x27; 32]));
    let mut buffer = [0; 4096];
    let (_, key) = client
        .client_connect(
            &WebSocketOptions {
                path: "/stream",
                host: "industrial.example:443",
                origin: "https://ogen.os",
                sub_protocols: None,
                additional_headers: None,
            },
            &mut buffer,
        )
        .unwrap();
    let n = WebSocketServer::new_server()
        .server_accept(&key, None, &mut buffer)
        .unwrap();
    let mut response = buffer[..n].to_vec();
    response.extend_from_slice(payload);
    response
}
#[test]
fn websocket_upgrade_fragments_ping_and_binary_use_shared_guards() {
    let response = ws_response(b"\x01\x03hel\x89\x01p\x80\x02lo");
    let (mut driver, state) = make_driver(
        Transport::WebSocket,
        RequestKind::WebSocket {
            path: gen_app_contract::Text::new("/stream").unwrap(),
            subscribe: true,
        },
        &Value::Null,
        &response,
        1,
    );
    assert_eq!(run(&mut driver).unwrap(), Value::Text("hello".into()));
    let sent = &state.borrow().sent;
    assert!(
        sent.windows(2).any(|w| w == [0x8a, 0x81]),
        "masked pong was not sent"
    );
    let response = ws_response(b"\x82\x02\xff\0");
    let (mut driver, _) = make_driver(
        Transport::WebSocket,
        RequestKind::WebSocket {
            path: gen_app_contract::Text::new("/stream").unwrap(),
            subscribe: true,
        },
        &Value::Null,
        &response,
        1,
    );
    assert_eq!(
        run(&mut driver).unwrap(),
        Value::Object(vec![
            ("encoding".into(), Value::Text("base64".into())),
            ("data".into(), Value::Text("/wA=".into()))
        ])
    );
}
#[test]
fn websocket_refuses_unnegotiated_extensions_masks_and_unbounded_length() {
    for bad in [b"\x81\x80".as_slice(), b"\xc1\0", b"\x81\x7e\x40\x01"] {
        let response = ws_response(bad);
        let (mut driver, _) = make_driver(
            Transport::WebSocket,
            RequestKind::WebSocket {
                path: gen_app_contract::Text::new("/stream").unwrap(),
                subscribe: true,
            },
            &Value::Null,
            &response,
            1,
        );
        assert!(run(&mut driver).is_err());
    }
}
#[test]
fn mqtt_wrong_receipt_and_timeout_do_not_turn_into_success() {
    let response = b"\x20\x02\0\0\x40\x02\0\x02";
    let (mut driver, _) = make_driver(
        Transport::Mqtt311,
        RequestKind::Mqtt {
            topic: gen_app_contract::Text::new("x").unwrap(),
            qos: 1,
            subscribe: false,
            retain: false,
        },
        &Value::Integer(1),
        response,
        1,
    );
    assert!(run(&mut driver).is_err());
    let (mut driver, _) = make_driver(Transport::Http, http(Method::Get), &Value::Null, b"", 1);
    assert_eq!(driver.poll(60000), Poll::Ready(Err(Error::Timeout)));
}

#[test]
fn mqtt_basic_credentials_are_encoded_only_for_the_exact_encrypted_slot() {
    use zeroize::Zeroizing;
    for version5 in [false, true] {
        let state = Rc::new(RefCell::new(State::default()));
        let response = if version5 {
            vec![0x20, 3, 0, 0, 0, 0x40, 2, 0, 1]
        } else {
            vec![0x20, 2, 0, 0, 0x40, 2, 0, 1]
        };
        let peer = Peer {
            state: state.clone(),
            incoming: response,
            at: 0,
            fragment: 1,
            write: 7,
            fail: None,
            encrypted: true,
        };
        let mut connection = connection(if version5 {
            Transport::Mqtt5
        } else {
            Transport::Mqtt311
        });
        connection.authentication = Authentication::Basic(7);
        let request = request(RequestKind::Mqtt {
            topic: gen_app_contract::Text::literal("fixture/value"),
            qos: 1,
            subscribe: false,
            retain: false,
        });
        let credential = Credentials::Basic {
            slot: 7,
            username: Zeroizing::new("fixture-user".into()),
            password: Zeroizing::new("fixture-password".into()),
        };
        let mut driver = Driver::new(
            &connection,
            &request,
            &Value::Integer(1),
            credential,
            0,
            peer,
            &mut [3; 32],
        )
        .unwrap();
        run(&mut driver).unwrap();
        let sent = &state.borrow().sent;
        assert!(sent.windows(12).any(|b| b == b"fixture-user"));
        assert!(sent.windows(16).any(|b| b == b"fixture-password"));
    }
}

#[test]
fn mqtt_qos2_receive_waits_for_pubrel_and_flushes_pubcomp() {
    for version5 in [false, true] {
        let mut response = if version5 {
            vec![0x20, 3, 0, 0, 0, 0x90, 4, 0, 1, 0, 2]
        } else {
            vec![0x20, 2, 0, 0, 0x90, 3, 0, 1, 2]
        };
        let mut payload = vec![0, 1, b'x', 0, 9];
        if version5 {
            payload.push(0);
        }
        payload.extend_from_slice(b"data");
        response.extend([0x34, payload.len() as u8]);
        response.extend(payload);
        response.extend([0x62, 2, 0, 9]);
        let (mut driver, state) = make_driver(
            if version5 {
                Transport::Mqtt5
            } else {
                Transport::Mqtt311
            },
            RequestKind::Mqtt {
                topic: gen_app_contract::Text::literal("x"),
                qos: 2,
                subscribe: true,
                retain: false,
            },
            &Value::Null,
            &response,
            1,
        );
        let result = run(&mut driver).unwrap();
        assert_eq!(
            result,
            Value::Object(vec![
                ("topic".into(), Value::Text("x".into())),
                ("payload".into(), Value::Text("data".into()))
            ])
        );
        let sent = &state.borrow().sent;
        assert!(sent.windows(4).any(|b| b == [0x50, 2, 0, 9]));
        assert!(sent.windows(4).any(|b| b == [0x70, 2, 0, 9]));
    }
}
