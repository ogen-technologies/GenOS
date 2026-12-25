use gen_network::{
    Error,
    http::{Content, Decoder, request},
};
#[test]
fn fragmented_response_and_request_constraints() {
    let bytes=b"HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: 2\r\n\r\n{}";
    let mut decoder = Decoder::new();
    for (i, b) in bytes.iter().enumerate() {
        assert_eq!(decoder.feed(&[*b]).unwrap(), i == bytes.len() - 1);
    }
    let response = decoder.finish().unwrap();
    assert_eq!(response.content, Content::Json);
    assert_eq!(response.body, b"{}");
    assert!(request("store.ogen.test", "/catalog/v1").is_ok());
    assert!(request("store.ogen.test\r\nX: bad", "/").is_err());
    assert!(request("store.ogen.test", "/\r\nX: bad").is_err());
}
#[test]
fn ambiguous_compressed_unbounded_and_truncated_replies_fail() {
    for bytes in [
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{}",
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\n{}",
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nContent-Encoding: gzip\r\n\r\n{}",
        "HTTP/1.1 302 Found\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}",
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 1\r\n\r\n{}",
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2097153\r\n\r\n",
    ] {
        assert!(Decoder::new().feed(bytes.as_bytes()).is_err());
    }
    let mut decoder = Decoder::new();
    assert!(
        !decoder
            .feed(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{"
            )
            .unwrap()
    );
    assert_eq!(decoder.finish().err(), Some(Error::Protocol));
}

#[test]
fn native_store_context_is_explicit_public_bounded_and_cannot_inject_headers() {
    use gen_network::http::{BrowserContext, application_request};
    let context = BrowserContext {
        origin: "https://store.ogen.test",
        application: "ogen-os-store-v1",
    };
    let wire = application_request(
        "store.ogen.test",
        "/catalog/v1?architecture=x86_64",
        context,
    )
    .unwrap();
    assert!(
        wire.contains("\r\nOrigin: https://store.ogen.test\r\nX-App: ogen-os-store-v1\r\n\r\n")
    );
    assert_eq!(wire.matches("\r\n\r\n").count(), 1);
    assert!(!request("store.ogen.test", "/").unwrap().contains("Origin:"));
    for origin in [
        "https://other.test",
        "http://store.ogen.test",
        "https://store.ogen.test/",
        "https://store.ogen.test:0",
        "https://store.ogen.test:443",
        "https://store.ogen.test:65536",
        "https://store.ogen.test\r\nAuthorization: injected",
    ] {
        assert!(
            application_request("store.ogen.test", "/", BrowserContext { origin, ..context })
                .is_err(),
            "{origin}"
        );
    }
    for application in ["", "*", "app\r\nX: injected", "with space"] {
        assert!(
            application_request(
                "store.ogen.test",
                "/",
                BrowserContext {
                    application,
                    ..context
                }
            )
            .is_err()
        );
    }
    assert!(
        application_request(
            "store.ogen.test",
            "/",
            BrowserContext {
                origin: "https://store.ogen.test:8443",
                ..context
            }
        )
        .is_ok()
    );
}
