fn main() {
    let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    println!(
        "cargo:rustc-link-arg=-T{}",
        root.join("linker.ld").display()
    );
    println!("cargo:rustc-link-arg=--build-id=none");
    println!("cargo:rerun-if-changed=linker.ld");
    println!("cargo:rerun-if-changed=entry.S");
}
