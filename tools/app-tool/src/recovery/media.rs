//! Concrete file-backed adapter for the portable admitted-media contract.
//! Files remain exclusive, private and separate from the recovery secret.
use super::*;
use gen_runtime::cloud::media as exchange;

pub(super) fn handles(args: &[String]) -> bool {
    args.first().is_some_and(|value| {
        matches!(
            value.as_str(),
            "recovery-media-create" | "recovery-media-export" | "recovery-media-verify"
        )
    })
}
fn identity(value: &str) -> Result<[u8; 16], String> {
    if value.len() != 32
        || !value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err("recovery_media_identity_invalid".into());
    }
    let mut id = [0; 16];
    for (i, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16)
            .map_err(|_| "recovery_media_identity_invalid")?;
    }
    if id == [0; 16] {
        return Err("recovery_media_identity_invalid".into());
    }
    Ok(id)
}
pub(super) fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("recovery-media-create") if args.len() == 2 => {
            let mut id = [0; 16];
            gen_crypto::random(&mut id).map_err(err)?;
            let mut medium = FileDisk::create(&args[1], exchange::SECTORS * 512).map_err(err)?;
            exchange::prepare(&mut medium, id).map_err(err)?;
            drop(medium);
            let parent = Path::new(&args[1])
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            fs::File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(err)?;
            println!(
                "{}",
                serde_json::json!({"medium":crate::hex(&id),"bytes":exchange::SECTORS*512,"contains_recovery_secret":false})
            );
            Ok(())
        }
        Some("recovery-media-export") if args.len() == 4 => {
            let id = identity(&args[3])?;
            let mut password = crate::password()?;
            let mut runtime = unlock(&args[1], &mut password)?;
            let mut medium = FileDisk::open(&args[2]).map_err(err)?;
            let receipt = runtime
                .export_cloud_recovery_media(&mut medium, id)
                .map_err(err)?;
            println!(
                "{}",
                serde_json::json!({"exported":true,"medium":crate::hex(&receipt.medium),"kit_digest":crate::hex(&receipt.kit_digest),"bytes":receipt.bytes,"verified":false})
            );
            Ok(())
        }
        Some("recovery-media-verify") if args.len() == 5 => {
            let id = identity(&args[3])?;
            let mut password = crate::password()?;
            let mut runtime = unlock(&args[1], &mut password)?;
            let mut medium = FileDisk::open(&args[2]).map_err(err)?;
            let mut encoded = read(&args[4], 72, true)?;
            let secret = RecoverySecret::parse(&mut encoded).map_err(err)?;
            let mut nonce = [0; 16];
            gen_crypto::random(&mut nonce).map_err(err)?;
            let temporary = Temporary(std::env::temp_dir().join(format!(
                "ogen-recovery-media-check-{}-{}",
                std::process::id(),
                crate::hex(&nonce)
            )));
            let target = FileDisk::create(&temporary.0, 8 * 1024 * 1024).map_err(err)?;
            runtime
                .verify_cloud_recovery_media(&mut medium, id, &secret, target)
                .map_err(err)?;
            println!(
                "{}",
                serde_json::json!({"verified":true,"independent_profile_remounted":true,"medium":crate::hex(&id)})
            );
            Ok(())
        }
        _ => Err("recovery_media_arguments_invalid".into()),
    }
}
