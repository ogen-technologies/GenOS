fn main() {
    let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    println!(
        "cargo:rustc-link-arg=-T{}",
        root.join("../memory-probe/linker.ld").display()
    );
    println!("cargo:rustc-link-arg=--build-id=none");
    for path in [
        "../memory-probe/linker.ld",
        "../memory-probe/src/cpu_irq.rs",
        "../../boot-probe/entry.S",
        "../port/src/interrupts/spi.rs",
        "src/spi.rs",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
}
