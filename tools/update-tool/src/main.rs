//! Host companion using exactly the native signature/compatibility contract.
use gen_crypto::{Usage, Vault};
use gen_update::{
    Release, SIGNING_CONTEXT, hex,
    metadata::{self, Checkpoint, TrustedRoot},
    sha256, unhex,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
use zeroize::{Zeroize, Zeroizing};
const KEY_DOMAIN: &[u8] = b"ogen.system-update.offline-key.v1";
mod qemu;
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn read(path: &str, limit: usize) -> Result<Vec<u8>, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(error)?;
    let metadata = file.metadata().map_err(error)?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err("invalid local input".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > limit {
        return Err("input limit".into());
    }
    Ok(bytes)
}
fn write(path: &str, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(error)?;
    file.write_all(bytes).map_err(error)?;
    file.sync_all().map_err(error)?;
    fs::File::open(Path::new(path).parent().unwrap_or(Path::new(".")))
        .map_err(error)?
        .sync_all()
        .map_err(error)
}
fn stdin(limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > limit {
        return Err("input limit".into());
    }
    Ok(bytes)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    timestamp: Value,
    snapshot: Value,
    targets: Value,
    target: String,
    checkpoint: Checkpoint,
}
fn main() {
    if let Err(error) = run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        eprintln!("update: {error}");
        std::process::exit(2);
    }
}
fn run(args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|s| s.starts_with("qemu-")) {
        return qemu::run(args);
    }
    match args.first().map(String::as_str){
        Some("contract-version") if args.len()==1=>println!("ogen-update:1"),
        Some("validate-release") if args.len()==1=>{
            let value:Release=serde_json::from_slice(&stdin(8192)?).map_err(error)?;value.validate().map_err(error)?;
            println!("{}",serde_json::to_string(&value).map_err(error)?);
        },
        Some("verify-bundle") if args.len()==3=>{
            let root=read(&args[1],metadata::METADATA_LIMIT)?;
            let trust=TrustedRoot::bootstrap(&root,unhex::<32>(&args[2]).map_err(error)?).map_err(error)?;
            let input:Bundle=serde_json::from_slice(&stdin(4*metadata::METADATA_LIMIT)?).map_err(error)?;
            let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(error)?.as_secs();
            let (target,checkpoint)=metadata::verify(&trust,&metadata::canonical(&input.timestamp).map_err(error)?,
                &metadata::canonical(&input.snapshot).map_err(error)?,&metadata::canonical(&input.targets).map_err(error)?,
                &input.checkpoint,now,&input.target).map_err(error)?;
            println!("{}",json!({"schema":1,"release":target.release(),"sha256":hex(&target.hash()),
                "bytes":target.length(),"target":target.path(),"checkpoint":checkpoint}));
        },
        Some("keygen") if args.len()==4=>{
            let mut vault=Vault::default();let signing=vault.generate(Usage::MlDsa65Private).map_err(error)?;
            let mut recovery=Zeroizing::new([0;32]);gen_crypto::random(recovery.as_mut()).map_err(error)?;
            let wrapping=vault.import_recovery_key(recovery.as_ref()).map_err(error)?;
            let sealed=vault.seal(signing,wrapping,KEY_DOMAIN).map_err(error)?;
            let public=vault.public_key(signing,Usage::MlDsa65Private).map_err(error)?;
            let key=json!({"keytype":"ml-dsa-65","scheme":"ogen-gen-cypher-7-ml-dsa-65","keyval":{"public":hex(&public)}});
            write(&args[2],recovery.as_ref())?;write(&args[1],&sealed)?;write(&args[3],&metadata::canonical(&key).map_err(error)?)?;
            println!("{}",hex(&sha256(&metadata::canonical(&key).map_err(error)?)));
        },
        Some("sign") if args.len()==5=>{
            use std::os::unix::fs::PermissionsExt;
            if fs::symlink_metadata(&args[3]).map_err(error)?.permissions().mode()&0o077!=0{return Err("wrapping key requires private permissions".into());}
            let mut recovery=Zeroizing::new(read(&args[3],32)?);
            let mut vault=Vault::default();let wrapping=vault.import_recovery_key(&recovery).map_err(error)?;recovery.zeroize();
            let signing=vault.unseal(&read(&args[2],16384)?,wrapping,KEY_DOMAIN,Usage::MlDsa65Private).map_err(error)?;
            let mut envelope:Value=serde_json::from_slice(&read(&args[1],metadata::METADATA_LIMIT)?).map_err(error)?;
            let payload=metadata::canonical(&envelope["signed"]).map_err(error)?;
            let public=vault.public_key(signing,Usage::MlDsa65Private).map_err(error)?;
            let key=json!({"keytype":"ml-dsa-65","scheme":"ogen-gen-cypher-7-ml-dsa-65","keyval":{"public":hex(&public)}});
            let keyid=hex(&sha256(&metadata::canonical(&key).map_err(error)?));
            let signatures=envelope["signatures"].as_array_mut().ok_or("signature array required")?;
            if signatures.len()>=8 || signatures.iter().any(|s|s["keyid"]==keyid){return Err("duplicate/excess signature".into());}
            signatures.push(json!({"keyid":keyid,"sig":hex(&vault.sign(signing,&payload,SIGNING_CONTEXT).map_err(error)?)}));
            write(&args[4],&metadata::canonical(&envelope).map_err(error)?)?;
        },
        _=>return Err("expected contract-version | validate-release | verify-bundle ROOT PIN | keygen SEALED WRAPPING PUBLIC | sign ENVELOPE SEALED WRAPPING OUTPUT".into()),
    }
    Ok(())
}
