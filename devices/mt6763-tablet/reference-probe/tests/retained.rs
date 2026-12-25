use ogen_t40_reference_probe::retained::Parser;
const NONCE: &[u8] = b"000102030405060708090a0b0c0d0e0f";
const START: &str =
    "OGEN_BOOT_V1 id=00050001 stage=00000001 a=0706050403020100 b=0f0e0d0c0b0a0908\n";
const ERROR: &str =
    "OGEN_BOOT_V1 id=00050001 stage=00000498 a=0000000000000002 b=00000000207c0a40\n";

#[test]
fn selected_numeric_failure_survives_every_split_and_ignores_private_text() {
    let text = format!("unrelated private text\n{START}{ERROR}private secret\n");
    for width in 1..=text.len() {
        let mut parser = Parser::new(NONCE).unwrap();
        for chunk in text.as_bytes().chunks(width) {
            parser.push(chunk);
        }
        let result = parser.finish();
        assert!(result.matched && !result.invalid);
        assert_eq!(result.count, 2);
        assert_eq!(result.get(0x498).a, 2);
        assert_eq!(result.get(0x498).b, 545_000_000);
    }
}
#[test]
fn foreign_nonce_duplicate_and_exhaustion_never_look_like_a_valid_trace() {
    assert!(Parser::new(b"not a nonce").is_none());
    let mut parser = Parser::new(b"11111111111111111111111111111111").unwrap();
    parser.push(START.as_bytes());
    parser.push(ERROR.as_bytes());
    assert!(!parser.finish().matched);
    let mut parser = Parser::new(NONCE).unwrap();
    parser.push(START.as_bytes());
    parser.push(START.as_bytes());
    assert!(parser.finish().invalid);
    let mut parser = Parser::new(NONCE).unwrap();
    parser.push(START.as_bytes());
    for _ in 0..160 {
        parser.push(ERROR.as_bytes());
    }
    assert!(parser.finish().invalid);
}
#[test]
fn first_failure_is_not_replaced_by_the_terminal_return_marker() {
    let mut parser = Parser::new(NONCE).unwrap();
    parser.push(START.as_bytes());
    parser.push(ERROR.as_bytes());
    parser.push(b"OGEN_BOOT_V1 id=00050001 stage=00000498 a=0000000000000007 b=0000000000000000\n");
    let result = parser.finish();
    assert_eq!(result.get(0x498).a, 2);
    assert_eq!(result.last.a, 7);
}
