fn main() {
    let dimension = |name: &str, default: u32| {
        println!("cargo:rerun-if-env-changed={name}");
        std::env::var(name).map_or(default, |v| v.parse::<u32>().expect("GOP dimension"))
    };
    let (width, height) = (
        dimension("GEN_OS_PC_WIDTH", 1280),
        dimension("GEN_OS_PC_HEIGHT", 800),
    );
    let native = (800..=1600).contains(&width)
        && (600..=1000).contains(&height)
        && width >= height
        && width.is_multiple_of(4)
        && height.is_multiple_of(4);
    assert!(
        native || (width, height) == (1920, 1080) || (width, height) == (3440, 1440),
        "admitted PC GOP dimensions"
    );
    println!("cargo:rerun-if-env-changed=GEN_OS_PC_INFERENCE");
    let inference = match std::env::var("GEN_OS_PC_INFERENCE").as_deref() {
        Ok("1") => true,
        Ok("0") | Err(_) => false,
        _ => panic!("explicit inference profile"),
    };
    let constants = format!(
        "const DISPLAY_WIDTH: u32 = {width};\nconst DISPLAY_HEIGHT: u32 = {height};\nconst INFERENCE: bool = {inference};\n"
    );
    std::fs::write(
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("display.rs"),
        constants,
    )
    .unwrap();
    for name in [
        "GEN_OS_KERNEL_ELF",
        "GEN_OS_KERNEL_PUBLIC",
        "GEN_OS_KERNEL_SIGNATURE",
        "GEN_OS_PC_LAYOUT",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
        let p = std::fs::canonicalize(std::env::var_os(name).expect("signed kernel input"))
            .expect("kernel input file");
        println!("cargo:rerun-if-changed={}", p.display());
        println!("cargo:rustc-env={name}={}", p.display());
    }
}
