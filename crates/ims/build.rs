fn main() {
    println!("cargo::rustc-check-cfg=cfg(sha2_backend, values(\"soft\"))");
}
