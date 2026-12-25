//! Public static role schema used by the native upstream grammar converter.
use gen_assistant::{Domain, Role, schema};
fn main() {
    let role = match std::env::args().nth(1).as_deref() {
        Some("studio") => Role::Studio,
        Some("os") => Role::Os,
        Some("reviewer") => Role::Reviewer,
        _ => Role::Router,
    };
    let domain = if role == Role::Os {
        Domain::Os
    } else {
        Domain::Studio
    };
    let mut bytes = vec![0; schema::SCHEMA_BYTES];
    let n = schema::encode_phase(role, domain, false, &mut bytes).expect("bounded public schema");
    print!("{}", std::str::from_utf8(&bytes[..n]).unwrap());
}
