use gen_app_contract::*;
use gen_crypto::{Usage, Vault};
use std::{
    fs,
    io::{IsTerminal, Read, Write},
    path::Path,
};
use zeroize::{Zeroize, Zeroizing};
const SIGNER_AAD: &[u8] = b"ogen.publisher.offline.v1";
fn error<T: std::fmt::Debug>(e: T) -> String {
    format!("{e:?}")
}
fn write_new(path: &str, bytes: &[u8]) -> Result<(), String> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut file = o.open(path).map_err(error)?;
    file.write_all(bytes).map_err(error)?;
    file.sync_all().map_err(error)
}
fn secret_file(path: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    let meta = fs::symlink_metadata(path).map_err(error)?;
    if !meta.is_file() || meta.len() > 4096 {
        return Err("invalid secret file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("secret file must have mode 0600".into());
        }
    }
    Ok(Zeroizing::new(fs::read(path).map_err(error)?))
}
fn password() -> Result<Zeroizing<Vec<u8>>, String> {
    if std::io::stdin().is_terminal() {
        return Err("Use scripts/provision.py for hidden password input.".into());
    }
    let mut input = Zeroizing::new(Vec::new());
    std::io::stdin()
        .take(129)
        .read_to_end(&mut input)
        .map_err(error)?;
    if !(12..=128).contains(&input.len()) {
        return Err("password must contain 12 to 128 bytes".into());
    }
    Ok(input)
}
mod integration;
mod recovery;
mod target;
mod vectors;
fn manifest(path: &str) -> Result<AppManifest, String> {
    let mut input = Vec::new();
    fs::File::open(path)
        .map_err(error)?
        .take(8193)
        .read_to_end(&mut input)
        .map_err(error)?;
    if input.len() > 8192 {
        return Err("manifest too large".into());
    }
    let v: serde_json::Value = serde_json::from_slice(&input).map_err(error)?;
    let text = |key: &str| v[key].as_str().ok_or_else(|| format!("missing {key}"));
    let number = |key: &str| v[key].as_u64().ok_or_else(|| format!("invalid {key}"));
    let mut permissions = Permissions::NONE;
    for r in v["permissions"]
        .as_array()
        .ok_or("permissions must be an array")?
    {
        permissions = permissions.with(
            Resource::parse(r.as_str().ok_or("invalid permission")?).ok_or("unknown permission")?,
        );
    }
    let mut fields = [None; FIELD_CAPACITY];
    let list = v["fields"].as_array().ok_or("fields must be an array")?;
    if list.len() > fields.len() {
        return Err("too many fields".into());
    }
    for (i, f) in list.iter().enumerate() {
        fields[i] = Some(FieldDeclaration {
            key: Text::new(f["key"].as_str().ok_or("field key")?).map_err(error)?,
            label: Text::new(f["label"].as_str().ok_or("field label")?).map_err(error)?,
            kind: match f["kind"].as_str() {
                Some("text") => ValueKind::Text,
                Some("integer") => ValueKind::Integer,
                Some("boolean") => ValueKind::Boolean,
                _ => return Err("unknown field kind".into()),
            },
            ttl_seconds: u32::try_from(f["ttlSeconds"].as_u64().ok_or("invalid ttl")?)
                .map_err(error)?,
        });
    }
    let manifest = AppManifest {
        bundle: Text::new(text("bundle")?).map_err(error)?,
        name: Text::new(text("name")?).map_err(error)?,
        description: Text::new(text("description")?).map_err(error)?,
        version: number("version")?,
        abi: u16::try_from(number("abi")?).map_err(error)?,
        permissions,
        data_schema: u32::try_from(number("dataSchema")?).map_err(error)?,
        icon_color: u32::try_from(number("iconColor")?).map_err(error)?,
        fields,
        integration: integration::parse(&v, std::path::Path::new(path))?,
        target: target::parse(&v)?,
    };
    manifest.validate().map_err(error)?;
    Ok(manifest)
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
/// Bounded stdin contract shared by the server and the native package reader.
fn validate_manifest() -> Result<(), String> {
    let mut input = Vec::new();
    std::io::stdin()
        .take((gen_package::MANIFEST_LIMIT + 1) as u64)
        .read_to_end(&mut input)
        .map_err(error)?;
    let manifest = gen_package::decode_manifest(&input).map_err(error)?;
    if manifest.bundle.as_str().starts_with("os.") {
        return Err("reserved namespace".into());
    }
    println!("ogen-manifest-valid:6");
    Ok(())
}
/// Offline administration requires the vault secret, like install/recover.
fn permission(disk: &str, bundle: &str, resource: &str, mode: &str) -> Result<(), String> {
    let resource = Resource::parse(resource).ok_or("resource")?;
    let mode = match mode {
        "deny" => Mode::Deny,
        "once" => Mode::Once,
        "foreground" => Mode::Foreground,
        "always" => Mode::Always,
        _ => return Err("mode".into()),
    };
    let mut password = password()?;
    let disk = gen_host::FileDisk::open(disk).map_err(error)?;
    let mut runtime = gen_runtime::Runtime::mount(disk).map_err(error)?;
    let mut manager = gen_apps::ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut password, 0)
        .map_err(error)?;
    let id = manager
        .records()
        .find(|r| r.manifest.bundle.as_str() == bundle)
        .ok_or("application missing")?
        .id;
    runtime
        .set_permission(&mut manager, id, resource, Rule::new(mode, None), 0)
        .map_err(error)
}
fn run(args: &[String]) -> Result<(), String> {
    if recovery::handles(args) {
        return recovery::run(args);
    }
    match args.first().map(String::as_str){
        Some("contract-version") if args.len()==1=>{println!("ogen-contract:6");Ok(())}
        Some("validate-manifest") if args.len()==1=>validate_manifest(),
        Some("validate-package") if args.len()==1=>{
            let mut input=Vec::new();std::io::stdin().take((gen_app_contract::PACKAGE_LIMIT+1) as u64).read_to_end(&mut input).map_err(error)?;
            let parts=gen_package::PackageParts::parse(&input).map_err(error)?;
            if parts.manifest.bundle.as_str().starts_with("os."){return Err("reserved namespace".into());}
            let metadata=match parts.program {
                Some(bytes)=>{
                    let program=gen_studio::Program::decode(bytes).map_err(error)?;
                    let project=program.project();
                    let source=Zeroizing::new(gen_studio::codec::encode(project).map_err(error)?);
                    serde_json::json!({"schema":"ogen-project-metadata:1","project":hex(&project.id),"revision":project.revision.to_string(),"sourceDigest":hex(&gen_crypto::digest(&source)),"programDigest":hex(&gen_crypto::digest(bytes))})
                },
                None=>serde_json::Value::Null,
            };
            println!("ogen-package-valid:6\n{metadata}");Ok(())
        },
        Some("keygen") if args.len()==3=>{
            let mut vault=Vault::default();let signing=vault.generate(Usage::MlDsa65Private).map_err(error)?;
            let mut recovery=Zeroizing::new([0;32]);gen_crypto::random(recovery.as_mut()).map_err(error)?;
            let key=vault.import_recovery_key(recovery.as_ref()).map_err(error)?;
            let sealed=vault.seal(signing,key,SIGNER_AAD).map_err(error)?;
            write_new(&args[2],recovery.as_ref())?;write_new(&args[1],&sealed)?;
            println!("publisher {}",hex(&gen_crypto::digest(&vault.public_key(signing,Usage::MlDsa65Private).map_err(error)?)));Ok(())
        }
        Some("pack") if args.len()==6=>{
            let manifest=manifest(&args[1])?;let elf=fs::read(&args[2]).map_err(error)?;
            let mut recovery=secret_file(&args[4])?;let sealed=fs::read(&args[3]).map_err(error)?;
            let mut vault=Vault::default();let key=vault.import_recovery_key(&recovery).map_err(error)?;recovery.zeroize();
            let signing=vault.unseal(&sealed,key,SIGNER_AAD,Usage::MlDsa65Private).map_err(error)?;
            let assets=vectors::package_resources(&args[1])?;
            let resources:Vec<_>=assets.iter().map(|(d,b)|gen_package::resources::Resource{id:d.id,bytes:b}).collect();
            let package=if manifest.abi>=4{gen_package::sign_with_resources(&manifest,&elf,&resources,&vault,signing)}else{gen_package::sign(&manifest,&elf,&vault,signing)}.map_err(error)?;write_new(&args[5],&package)?;Ok(())
        }
        Some("inspect") if args.len()==2=>{
            let bytes=fs::read(&args[1]).map_err(error)?;let package=gen_package::VerifiedPackage::verify(&bytes).map_err(error)?;
            println!("{}",serde_json::json!({"id":hex(&package.id().0),"publisher":hex(&package.publisher()),"artifact":hex(&package.artifact()),"bundle":package.manifest().bundle.as_str(),"name":package.manifest().name.as_str(),"version":package.manifest().version,"permissions":package.manifest().permissions.bits(),"abi":package.manifest().abi,"integration":integration::inspect(package.manifest())}));Ok(())
        }
        Some("provision") if args.len()==3=>{
            if Path::new(&args[1]).exists() || Path::new(&args[2]).exists(){return Err("output already exists".into());}
            let mut password=password()?;let disk=gen_host::FileDisk::create(&args[1],64*1024*1024).map_err(error)?;
            let mut runtime=gen_runtime::Runtime::format(disk).map_err(error)?;let mut manager=gen_apps::ApplicationManager::new();
            let recovery=runtime.provision(&mut manager,&mut password,0).map_err(error)?;
            write_new(&args[2],recovery.display_code().as_ref())?;Ok(())
        }
        Some("install") if args.len()==4=>{
            let mut password=password()?;let disk=gen_host::FileDisk::open(&args[1]).map_err(error)?;
            let mut runtime=gen_runtime::Runtime::mount(disk).map_err(error)?;let mut manager=gen_apps::ApplicationManager::new();runtime.unlock(&mut manager,&mut password,0).map_err(error)?;
            let bytes=fs::read(&args[2]).map_err(error)?;let review=runtime.review(&manager,&bytes).map_err(error)?;
            if hex(&review.publisher)!=args[3]{return Err("publisher approval must match the inspected fingerprint".into());}
            runtime.approve_publisher(&manager,gen_runtime::Publisher{fingerprint:review.publisher,label:Text::new(review.manifest.bundle.as_str()).map_err(error)?}).map_err(error)?;
            let reviewed=runtime.review(&manager,&bytes).map_err(error)?;let id=runtime.install(&mut manager,&bytes,&reviewed,0).map_err(error)?;
            println!("installed {}",hex(&id.0));Ok(())
        }
        Some("permission") if args.len()==5=>permission(&args[1],&args[2],&args[3],&args[4]),
        Some("recover") if args.len()==3=>{
            let mut password=password()?;let mut recovery=secret_file(&args[2])?;
            let disk=gen_host::FileDisk::open(&args[1]).map_err(error)?;let mut runtime=gen_runtime::Runtime::mount(disk).map_err(error)?;
            runtime.recover(&mut gen_apps::ApplicationManager::new(),&mut recovery,&mut password,0).map_err(error)?;
            println!("Local recovery complete.");Ok(())
        }
        _=>Err("Usage: contract-version | validate-manifest (CBOR stdin) | permission <disk> <bundle> <resource> <deny|once|foreground|always> (password stdin) | keygen <sealed-key> <offline-recovery> | pack <manifest> <elf> <sealed-key> <offline-recovery> <output.ogenapp> | inspect <package> | provision <new-disk> <offline-recovery> | recover <disk> <offline-recovery> | install <disk> <package> <approved-publisher-fingerprint> (password on stdin)".into())
    }
}
fn main() {
    if let Err(error) = run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
