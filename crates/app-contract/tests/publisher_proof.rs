use gen_app_contract::{AppError, Text, authoring::publication::*};
fn fields() -> PublisherProofFields {
    PublisherProofFields {
        account: [1; 32],
        device: [2; 32],
        key_id: [3; 32],
        key_version: 1,
        publisher: [4; 32],
        operation: [5; 32],
        challenge: [6; 32],
        nonce: [7; 32],
        audience: Text::literal("https://store.ogen.test"),
        label: Text::literal("Éditeur \"OGEN\" \\ privé"),
        expires: 1120,
    }
}
#[test]
fn publisher_transcript_is_canonical_bounded_and_not_arbitrary_json() {
    let proof = PublisherProof::new(fields()).unwrap();
    let mut bytes = [0; PUBLISHER_PROOF_BYTES];
    let n = proof.encode(&mut bytes, 1000).unwrap();
    let text = core::str::from_utf8(&bytes[..n]).unwrap();
    assert!(text.starts_with("OGEN-STORE-PUBLISHER-1\n{\"account\":"));
    assert!(text.contains("Éditeur \\\"OGEN\\\" \\\\ privé"));
    assert!(text.ends_with("\"schema\":\"ogen.store.publisher-proof.v1\"}"));
    assert_eq!(proof.encode(&mut [0; 16], 1000), Err(AppError::Capacity));
    assert_eq!(proof.encode(&mut bytes, 1120), Err(AppError::StaleInstance));
    assert_eq!(proof.encode(&mut bytes, 999), Err(AppError::StaleInstance));
    let mut f = fields();
    f.label = Text::literal("bad\nlabel");
    assert!(PublisherProof::new(f).is_err());
    let mut f = fields();
    f.audience = Text::literal("https://host/foreign");
    assert!(PublisherProof::new(f).is_err());
    let mut f = fields();
    f.publisher = [0; 32];
    assert!(PublisherProof::new(f).is_err());
}
