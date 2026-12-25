fn main() {
    let root = std::env::var("CARGO_MANIFEST_DIR").expect("manifest directory");
    println!("cargo:rerun-if-changed=linker.ld");
    println!("cargo:rustc-link-arg=-T{root}/linker.ld");
    println!("cargo:rustc-link-arg=--build-id=none");
    println!("cargo:rustc-link-arg=--no-undefined");
    println!("cargo:rustc-link-arg=-zmax-page-size=4096");
}
