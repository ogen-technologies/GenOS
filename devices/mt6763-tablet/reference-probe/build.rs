fn main() {
    if std::env::var_os("CARGO_FEATURE_NATIVE").is_some() {
        assert_eq!(
            std::env::var("TARGET").unwrap(),
            "aarch64-unknown-none-softfloat"
        );
        let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bin=ogen-reference-probe=-T{root}/linker.ld");
        println!("cargo:rustc-link-arg-bin=ogen-reference-probe=--build-id=none");
        println!("cargo:rustc-link-arg-bin=ogen-reference-probe=-zmax-page-size=4096");
        println!("cargo:rerun-if-changed=linker.ld");
    }
}
