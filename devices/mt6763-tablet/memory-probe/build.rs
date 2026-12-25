fn main() {
    let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    println!(
        "cargo:rustc-link-arg=-T{}",
        root.join("linker.ld").display()
    );
    println!("cargo:rustc-link-arg=--build-id=none");
    println!("cargo:rerun-if-changed=linker.ld");
    println!("cargo:rerun-if-changed=../../boot-probe/entry.S");
    println!("cargo:rerun-if-env-changed=OGEN_PROBE_SESSION");
    println!("cargo:rerun-if-env-changed=OGEN_SURVEY_SECONDS");
    let survey_seconds = if std::env::var_os("CARGO_FEATURE_HARDWARE_SURVEY").is_some() {
        let value = std::env::var("OGEN_SURVEY_SECONDS")
            .expect("Bounded survey duration")
            .parse::<u64>()
            .expect("Integer survey duration");
        assert!((15..=60).contains(&value));
        value
    } else {
        0
    };
    let session = std::env::var("OGEN_PROBE_SESSION")
        .expect("Prepare a unique diagnostic session on the host");
    assert!(session.len() == 32 && session.bytes().all(|b| b.is_ascii_hexdigit()));
    let mut descriptor = b"OGEN_PROBE_CTX_1".to_vec();
    for pair in session.as_bytes().chunks_exact(2) {
        descriptor.push(u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap());
    }
    assert!(descriptor[16..].iter().any(|&byte| byte != 0));
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("session.rs");
    std::fs::write(
        output,
        format!("static SESSION: [u8; 32] = {descriptor:?};\n#[allow(dead_code)]\nconst SURVEY_SECONDS: u64 = {survey_seconds};\n"),
    )
    .unwrap();
}
