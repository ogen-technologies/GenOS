use core::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};
use embedded_io_async::{ErrorType, Read, Write};
use gen_network::{
    Error,
    http_stream::{self, Head, Method, Request, Scratch, Sink},
};

fn ready<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture unexpectedly pending"),
    }
}
struct Peer {
    response: Vec<u8>,
    at: usize,
    fragment: usize,
    sent: Vec<u8>,
    pending: bool,
}
impl ErrorType for Peer {
    type Error = Error;
}
impl Read for Peer {
    async fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        if self.pending {
            core::future::pending::<()>().await;
        }
        let n = (self.response.len() - self.at)
            .min(out.len())
            .min(self.fragment);
        out[..n].copy_from_slice(&self.response[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}
impl Write for Peer {
    async fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let n = bytes.len().min(17);
        self.sent.extend_from_slice(&bytes[..n]);
        Ok(n)
    }
    async fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
struct Body {
    remaining: usize,
}
impl ErrorType for Body {
    type Error = Error;
}
impl Read for Body {
    async fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        let n = out.len().min(self.remaining).min(2701);
        out[..n].fill(0x67);
        self.remaining -= n;
        Ok(n)
    }
}
#[derive(Default)]
struct Staging {
    head: Option<Head>,
    bytes: Vec<u8>,
}
impl Sink for Staging {
    async fn begin(&mut self, head: &Head) -> Result<(), Error> {
        self.head = Some(*head);
        Ok(())
    }
    async fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}
fn request(bytes: u64) -> Request<'static> {
    Request {
        port: None,
        admin_protocol: None,
        bearer: None,
        method: Method::Post,
        host: "mmsc.example",
        path: "/mm1",
        content_type: "application/vnd.wap.mms-message",
        body_bytes: bytes,
        max_response_bytes: 400 * 1024,
    }
}
fn peer(response: &[u8], fragment: usize) -> Peer {
    Peer {
        response: response.to_vec(),
        at: 0,
        fragment,
        sent: Vec::new(),
        pending: false,
    }
}
#[test]
fn streaming_upload_and_download_keep_300kib_bodies_out_of_transport_buffers() {
    let mut response=b"HTTP/1.1 200 OK\r\nContent-Length: 307200\r\nContent-Type: application/vnd.wap.mms-message\r\n\r\n".to_vec();
    response.extend_from_slice(&vec![0x37; 300 * 1024]);
    let mut stream = peer(&response, 1303);
    let mut body = Body {
        remaining: 300 * 1024,
    };
    let mut sink = Staging::default();
    let mut scratch = Scratch::new();
    let head = ready(http_stream::exchange(
        &mut stream,
        request(300 * 1024),
        &mut body,
        &mut sink,
        &mut scratch,
    ))
    .unwrap();
    assert_eq!(head.status, 200);
    assert_eq!(head.content_type(), "application/vnd.wap.mms-message");
    assert_eq!(sink.bytes, vec![0x37; 300 * 1024]);
    let split = stream
        .sent
        .windows(4)
        .position(|v| v == b"\r\n\r\n")
        .unwrap()
        + 4;
    assert_eq!(&stream.sent[split..], vec![0x67; 300 * 1024]);
    assert!(core::mem::size_of::<Scratch>() < 14 * 1024);
}

#[test]
fn application_context_preserves_streaming_body_and_exact_authority() {
    let mut request = request(3);
    request.host = "cloud.example";
    request.port = Some(9443);
    request.bearer = Some("explicit-token");
    let context = gen_network::http::BrowserContext {
        origin: "https://cloud.example:9443",
        application: "ogen-os-cloud-v1",
    };
    let mut stream = peer(
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Type: application/json\r\n\r\n{}",
        3,
    );
    let mut body = Body { remaining: 3 };
    let mut sink = Staging::default();
    ready(http_stream::exchange_application(
        &mut stream,
        request,
        context,
        &mut body,
        &mut sink,
        &mut Scratch::new(),
    ))
    .unwrap();
    let sent = String::from_utf8(stream.sent).unwrap();
    assert!(sent.contains("\r\nHost: cloud.example:9443\r\n"));
    assert!(sent.contains("\r\nAuthorization: Bearer explicit-token\r\n"));
    assert!(
        sent.contains(
            "\r\nOrigin: https://cloud.example:9443\r\nX-App: ogen-os-cloud-v1\r\n\r\nggg"
        )
    );
    assert_eq!(sink.bytes, b"{}");
}

#[test]
fn application_context_rejects_injection_foreign_hosts_and_ports_before_io() {
    for (origin, application) in [
        ("https://other.example", "ogen-os-cloud-v1"),
        ("https://mmsc.example:9443", "ogen-os-cloud-v1"),
        ("http://mmsc.example", "ogen-os-cloud-v1"),
        ("https://mmsc.example:443", "ogen-os-cloud-v1"),
        ("https://mmsc.example/", "ogen-os-cloud-v1"),
        ("https://mmsc.example\r\nX-Bad: yes", "ogen-os-cloud-v1"),
        ("https://mmsc.example", "ogen\r\nX-Bad: yes"),
        ("https://mmsc.example", ""),
    ] {
        let mut stream = peer(b"", 1);
        let result = ready(http_stream::exchange_application(
            &mut stream,
            request(0),
            gen_network::http::BrowserContext {
                origin,
                application,
            },
            &mut Body { remaining: 0 },
            &mut Staging::default(),
            &mut Scratch::new(),
        ));
        assert_eq!(
            result,
            Err(Error::Configuration),
            "{origin:?} {application:?}"
        );
        assert!(stream.sent.is_empty());
    }
}

#[test]
fn application_headers_share_the_existing_header_capacity() {
    let mut output = [0; 64];
    let context = gen_network::http::BrowserContext {
        origin: "https://mmsc.example",
        application: "ogen-os-cloud-v1",
    };
    assert_eq!(
        http_stream::encode_application_request(&request(0), context, &mut output),
        Err(Error::Capacity)
    );
    let mut output = [0; 1024];
    let n = http_stream::encode_application_request(&request(0), context, &mut output).unwrap();
    assert!(output[..n].ends_with(b"\r\n\r\n"));
    assert_eq!(
        output[..n].windows(4).filter(|x| *x == b"\r\n\r\n").count(),
        1
    );
}
#[test]
fn split_headers_partial_writes_and_redirect_are_not_retried() {
    let response =
        b"HTTP/1.1 302 Found\r\nLocation: https://evil.example/\r\nContent-Length: 0\r\n\r\n";
    let mut stream = peer(response, 1);
    let mut body = Body { remaining: 3 };
    let mut sink = Staging::default();
    let mut scratch = Scratch::new();
    let head = ready(http_stream::exchange(
        &mut stream,
        request(3),
        &mut body,
        &mut sink,
        &mut scratch,
    ))
    .unwrap();
    assert_eq!(head.status, 302);
    assert_eq!(stream.sent.windows(5).filter(|b| *b == b"POST ").count(), 1);
    assert!(!String::from_utf8_lossy(&stream.sent).contains("evil.example"));
}
#[test]
fn truncation_and_ambiguous_framing_cannot_complete_a_receipt() {
    for response in [
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\nxx",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\nxx",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nx",
        "HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nxx",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Encoding: gzip\r\n\r\nxx",
        "HTTP/1.1 200 OK\r\nContent-Length: 10000000\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n injected: bad\r\n\r\n",
    ] {
        let mut stream = peer(response.as_bytes(), 4096);
        let mut body = Body { remaining: 0 };
        let mut sink = Staging::default();
        let mut scratch = Scratch::new();
        assert!(
            ready(http_stream::exchange(
                &mut stream,
                request(0),
                &mut body,
                &mut sink,
                &mut scratch
            ))
            .is_err()
        );
    }
}
#[test]
fn cancellation_can_reuse_scratch_without_replaying_a_post() {
    let mut stream = peer(b"", 1);
    stream.pending = true;
    let mut body = Body { remaining: 20 };
    let mut sink = Staging::default();
    let mut scratch = Scratch::new();
    {
        let future =
            http_stream::exchange(&mut stream, request(20), &mut body, &mut sink, &mut scratch);
        let mut future = pin!(future);
        assert!(
            future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    }
    let sent = stream.sent.clone();
    let mut second = peer(b"HTTP/1.1 204 No Content\r\n\r\n", 17);
    let mut empty = Body { remaining: 0 };
    assert_eq!(
        ready(http_stream::exchange(
            &mut second,
            request(0),
            &mut empty,
            &mut sink,
            &mut scratch
        ))
        .unwrap()
        .body_bytes,
        0
    );
    assert_eq!(sent, stream.sent);
}
#[test]
fn injected_request_fields_are_rejected_before_any_bytes_are_sent() {
    let mut r = request(0);
    r.path = "/mm1\r\nX: bad";
    let mut stream = peer(b"", 1);
    let mut body = Body { remaining: 0 };
    let mut sink = Staging::default();
    let mut scratch = Scratch::new();
    assert_eq!(
        ready(http_stream::exchange(
            &mut stream,
            r,
            &mut body,
            &mut sink,
            &mut scratch
        )),
        Err(Error::Configuration)
    );
    assert!(stream.sent.is_empty());
}

#[test]
fn explicit_http_port_changes_authority_without_changing_host_identity() {
    let mut stream = peer(b"HTTP/1.1 204 No Content\r\n\r\n", 5);
    let mut body = Body { remaining: 0 };
    let mut sink = Staging::default();
    let mut scratch = Scratch::new();
    let mut r = request(0);
    r.port = Some(8080);
    r.admin_protocol = Some(http_stream::AdminProtocol::GsmaRspV2_2_2);
    ready(http_stream::exchange(
        &mut stream,
        r,
        &mut body,
        &mut sink,
        &mut scratch,
    ))
    .unwrap();
    let sent = String::from_utf8(stream.sent).unwrap();
    assert!(sent.contains("Host: mmsc.example:8080\r\n"));
    assert!(sent.contains("X-Admin-Protocol: gsma/rsp/v2.2.2\r\n"));
}

#[test]
fn explicit_bearer_is_bounded_and_cannot_inject_headers() {
    let mut output = [0; 1024];
    let mut r = request(0);
    r.bearer = Some("abcd.ef01_23-45");
    let length = http_stream::encode_request(&r, &mut output).unwrap();
    assert!(
        core::str::from_utf8(&output[..length])
            .unwrap()
            .contains("Authorization: Bearer abcd.ef01_23-45\r\n")
    );
    for token in ["", "secret\r\nInjected: 1", "token secret", "é"] {
        r.bearer = Some(token);
        assert_eq!(
            http_stream::encode_request(&r, &mut output),
            Err(Error::Configuration)
        );
    }
    let oversized = "a".repeat(129);
    r.bearer = Some(&oversized);
    assert_eq!(
        http_stream::encode_request(&r, &mut output),
        Err(Error::Configuration)
    );
}
