//! Offline regular-file tool. No USB, device node or partition path is accepted.
use gen_host::FileDisk;
use gen_storage::ObjectStore;
use std::{env, fs, io::Write, path::Path};
fn nonce(value: &str) -> Result<[u8; 16], String> {
    if value.len() != 32
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("128-bit lowercase nonce required".into());
    }
    let mut out = [0; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| "invalid nonce")?;
    }
    Ok(out)
}
fn regular(path: &Path) -> Result<(), String> {
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_file() || m.len() != 1024 * 1024 {
        return Err("An owned 1 MiB regular image is required".into());
    }
    Ok(())
}
fn run() -> Result<(), String> {
    let args: Vec<_> = env::args().collect();
    if args.len() < 3 {
        return Err("format <new-image> | exercise/verify <image> <nonce>".into());
    }
    let path = Path::new(&args[2]);
    match args[1].as_str() {
        "verify-owned-prefix" if args.len() == 3 => {
            let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
            if !metadata.is_file()
                || metadata.len() != ogen_device_volume::factory::PREFIX_BYTES as u64
            {
                return Err("Exact regular ownership prefix required".into());
            }
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            ogen_device_volume::factory::verify_prefix(&bytes)
                .map_err(|e| format!("Prefix: {e:?}"))?;
            println!("{{\"owned_volume_prefix_verified\":true,\"physical_device_written\":false}}");
        }
        "owned-prefix" if args.len() == 9 => {
            let number = |index: usize| {
                args[index]
                    .parse::<u64>()
                    .map_err(|_| "Invalid sector geometry".to_owned())
            };
            let partition = ogen_device_volume::Partition {
                first: number(4)?,
                sectors: number(5)?,
                index: u32::try_from(number(6)?).map_err(|_| "Partition index overflow")?,
                guid: nonce(&args[7])?,
            };
            let descriptor =
                ogen_device_volume::Descriptor::new(number(3)?, partition, nonce(&args[8])?)
                    .map_err(|e| format!("Descriptor: {e:?}"))?;
            let bytes = ogen_device_volume::factory::prefix(&descriptor)
                .map_err(|e| format!("Prefix: {e:?}"))?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path).map_err(|e| e.to_string())?;
            file.write_all(&bytes).map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            println!(
                "{{\"owned_volume_prefix_created\":true,\"prefix_bytes\":{},\"data_sectors\":{},\"physical_device_written\":false}}",
                bytes.len(),
                descriptor.data().sectors
            );
        }
        "format" if args.len() == 3 => {
            let disk = FileDisk::create(path, 1024 * 1024).map_err(|e| e.to_string())?;
            ObjectStore::format(disk).map_err(|e| format!("Format: {e:?}"))?;
            println!("{{\"empty_store_formatted\":true,\"bytes\":1048576}}");
        }
        action @ ("exercise" | "verify") if args.len() == 4 => {
            regular(path)?;
            let nonce = nonce(&args[3])?;
            let disk = FileDisk::open(path).map_err(|e| e.to_string())?;
            if action == "exercise" {
                ogen_lab_volume::exercise(disk, &nonce).map_err(|e| format!("Exercise: {e:?}"))?;
            } else {
                ogen_lab_volume::verify(disk, &nonce).map_err(|e| format!("Verify: {e:?}"))?;
            }
            println!(
                "{{\"encrypted_store_verified\":true,\"crypto_release\":\"{}\",\"crypto_suite\":{},\"aad_binding_verified\":true}}",
                gen_crypto::CRYPTO_RELEASE,
                gen_crypto::CRYPTO_SUITE
            );
        }
        _ => return Err("Unsupported volume operation".into()),
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(2);
    }
}
