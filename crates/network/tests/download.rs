use gen_network::download::{Decoder, Range, request_range};
#[test]
fn each_connection_is_a_bounded_window_of_the_signed_total() {
    let range = Range {
        offset: 3,
        total: 12 * 1024 * 1024,
    };
    assert_eq!(range.end(), 3 + gen_network::download::WINDOW_BYTES);
    assert!(
        request_range("os.example.test", "/image", range)
            .unwrap()
            .contains("bytes=3-4194306")
    );
    let mut decoder = Decoder::new(range).unwrap();
    let header = "HTTP/1.1 206 Partial Content\r\nContent-Type: application/vnd.ogen.system-image\r\nContent-Length: 4194304\r\nContent-Range: bytes 3-4194306/12582912\r\n\r\n";
    decoder.feed(header.as_bytes()).unwrap();
    for _ in 0..1024 {
        assert_eq!(decoder.feed(&[1; 4096]).unwrap().len(), 4096);
    }
    assert!(decoder.complete());
    assert!(decoder.feed(b"x").is_err());
    assert!(
        Range {
            offset: gen_network::download::LIMIT,
            total: gen_network::download::LIMIT
        }
        .validate()
        .is_err()
    );
}
#[test]
fn fragmented_range_streams_without_full_image_allocation() {
    let mut d = Decoder::new(Range {
        offset: 3,
        total: 8,
    })
    .unwrap();
    let header=b"HTTP/1.1 206 Partial Content\r\nContent-Type: application/vnd.ogen.system-image\r\nContent-Length: 5\r\nContent-Range: bytes 3-7/8\r\n\r\n";
    for b in header {
        assert!(d.feed(&[*b]).unwrap().is_empty());
    }
    assert_eq!(d.feed(b"123").unwrap(), b"123");
    assert!(!d.complete());
    assert_eq!(d.feed(b"45").unwrap(), b"45");
    assert!(d.complete());
    assert!(d.feed(b"x").is_err());
    assert!(
        request_range(
            "os.example.test",
            "/system/artifact",
            Range {
                offset: 3,
                total: 8
            }
        )
        .unwrap()
        .contains("bytes=3-7")
    );
}
#[test]
fn rejects_range_confusion_compression_and_duplicate_framing() {
    let base = "HTTP/1.1 206 Partial Content\r\nContent-Type: application/vnd.ogen.system-image\r\nContent-Length: 5\r\nContent-Range: bytes 3-7/8\r\n";
    for input in [
        format!("{}\r\n", base.replace("3-7/8", "0-4/8")),
        format!("{}\r\n", base.replace("206 Partial Content", "200 OK")),
        format!("{base}Content-Length: 5\r\n\r\n"),
        format!("{base}Content-Encoding: gzip\r\n\r\n"),
        format!("{base}Transfer-Encoding: chunked\r\n\r\n"),
    ] {
        assert!(
            Decoder::new(Range {
                offset: 3,
                total: 8
            })
            .unwrap()
            .feed(input.as_bytes())
            .is_err()
        );
    }
    assert!(
        Decoder::new(Range {
            offset: 8,
            total: 8
        })
        .is_err()
    );
}
