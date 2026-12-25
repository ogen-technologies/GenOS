#![allow(dead_code)]
use gen_ims::{
    auth,
    digest::{Authenticator, Authorization, Request, Ticket},
    sip::Method,
};
use gen_telephony::uicc::{self, AkaResult};
pub const NONCE: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
pub const CNONCE: &str = "0123456789abcdef0123456789abcdef";
pub fn challenge(algorithm: &str, qop: &str) -> String {
    format!("Digest realm=\"ims.example\",nonce=\"{NONCE}\",algorithm={algorithm},qop=\"{qop}\"")
}
pub fn sim_success() -> AkaResult {
    let mut response = vec![0xdb, 8];
    response.extend(0xa0..0xa8);
    response.push(16);
    response.extend(0..16);
    response.push(16);
    response.extend(16..32);
    response.extend([0x90, 0]);
    uicc::decode_aka(&response).unwrap()
}
pub fn request() -> Request<'static> {
    Request {
        username: "alice@ims.example",
        method: Method::Register,
        uri: "sip:ims.example",
        body: b"v=0\r\n",
    }
}
pub fn authorization(algorithm: &str, qop: &str) -> (Authorization, Ticket) {
    let input = challenge(algorithm, qop);
    let challenge = auth::parse(&input).unwrap();
    let mut owner = Authenticator::new(5).unwrap();
    let pending = owner.begin(5, 1, 30_000, &challenge, CNONCE).unwrap();
    let ticket = pending.ticket();
    (
        owner
            .complete(pending, ticket, 5, 2, Ok(sim_success()), request())
            .unwrap(),
        ticket,
    )
}
pub fn info(rspauth: &str, qop: &str) -> String {
    format!("rspauth=\"{rspauth}\",cnonce=\"{CNONCE}\",nc=00000001,qop={qop}")
}
pub fn unhex(value: &str) -> Vec<u8> {
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(core::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
