//! Disposable-fixture signer only. No production signing key is generated or
//! persisted, and these artifacts cannot grant physical installation rights.
use gen_crypto::{Usage, Vault};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
fn write(path: &Path, bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
fn read(path: &Path, maximum: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let before = f.metadata()?;
    if !before.is_file() || before.len() == 0 || before.len() > maximum as u64 {
        return Err("bounded regular input required".into());
    }
    let mut bytes = Vec::with_capacity(before.len() as usize);
    (&mut f).take(maximum as u64 + 1).read_to_end(&mut bytes)?;
    let after = f.metadata()?;
    let identity = |m: &fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        )
    };
    if bytes.len() as u64 != before.len() || identity(&before) != identity(&after) {
        return Err("input changed during read".into());
    }
    Ok(bytes)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() == 4 && a[1] == "--boot-payload" {
        let original = read(Path::new(&a[2]), gen_pc_image::ORIGINAL_LIMIT)?;
        let payload = gen_pc_image::boot_payload(&original)?;
        let contract = gen_pc_image::contract_bytes(&original, &payload)?;
        let directory = Path::new(&a[3]);
        fs::create_dir(directory)?;
        write(&directory.join("kernel.boot.elf"), &payload)?;
        write(&directory.join("kernel-payload.json"), &contract)?;
        return Ok(());
    }
    if a.len() == 5 && a[1] == "--verify-payload" {
        let original = read(Path::new(&a[2]), gen_pc_image::ORIGINAL_LIMIT)?;
        let payload = read(Path::new(&a[3]), gen_pc_image::PAYLOAD_LIMIT)?;
        let supplied = read(Path::new(&a[4]), 16384)?;
        gen_pc_image::verify_contract(&original, &payload, &supplied)?;
        return Ok(());
    }
    if a.len() != 4 || a[1] != "--disposable-fixture" {
        return Err(
            "Usage: gen-pc-image --disposable-fixture|--boot-payload ELF NEW_DIRECTORY; --verify-payload ORIGINAL PAYLOAD CONTRACT".into(),
        );
    }
    let input = read(Path::new(&a[2]), gen_pc_image::ORIGINAL_LIMIT)?;
    gen_pc_image::layout(&input)?;
    let directory = Path::new(&a[3]);
    fs::create_dir(directory)?;
    let mut vault = Vault::default();
    let signer = vault
        .generate(Usage::MlDsa65Private)
        .map_err(|_| "key generation failed")?;
    let transcript = gen_boot::uefi::transcript(input.len() as u64, gen_crypto::digest(&input));
    let public = vault
        .public_key(signer, Usage::MlDsa65Private)
        .map_err(|_| "public key")?;
    let signature = vault
        .sign(signer, &transcript, gen_boot::uefi::SIGNING_CONTEXT)
        .map_err(|_| "signature")?;
    write(&directory.join("kernel.pub"), &public)?;
    write(&directory.join("kernel.sig"), &signature)?;
    write(
        &directory.join("scope.txt"),
        b"disposable-qemu-fixture; no firmware signature or physical installation admission\n",
    )?;
    Ok(())
}
