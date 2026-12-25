fn main() {
    assert_eq!(
        std::env::var("TARGET").unwrap(),
        "aarch64-unknown-none-softfloat"
    );
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg=-T{root}/linker.ld");
    println!("cargo:rustc-link-arg=--build-id=none");
    println!("cargo:rerun-if-changed=linker.ld");
    println!("cargo:rerun-if-changed=entry.S");
}
