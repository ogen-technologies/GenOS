#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
mod manifest;
pub mod resources;
use alloc::vec::Vec;
use gen_app_contract::{AppError, AppId, AppManifest, PACKAGE_LIMIT};
use gen_crypto::{Handle, PACKAGE_SIGNING_CONTEXT, Usage, Vault, digest};
pub use manifest::{decode_manifest, encode_manifest};

pub const MAGIC_V2: &[u8; 8] = b"GAPP\0\x02\0\0";
pub const HEADER_V2_BYTES: usize = 20;
pub const MAGIC_V3: &[u8; 8] = b"GAPP\0\x03\0\0";
pub const HEADER_V3_BYTES: usize = 24;
pub const MAGIC: &[u8; 8] = b"GAPP\0\x01\0\0";
pub const PUBLIC_KEY_BYTES: usize = 1952;
pub const SIGNATURE_BYTES: usize = 3309;
pub const HEADER_BYTES: usize = 16;
pub const MANIFEST_LIMIT: usize = 4096;
pub const PROGRAM_LIMIT: usize = gen_studio::DOCUMENT_BYTES;

/// Structural validation shared by the Store, package verifier and offline tools.
/// This is not a signature or publisher-trust proof.
pub struct PackageParts<'a> {
    pub manifest: AppManifest,
    pub encoded: &'a [u8],
    pub public: &'a [u8],
    pub signature: &'a [u8],
    pub elf: &'a [u8],
    pub resources: resources::Resources<'a>,
    /// Structurally validated typed program; publisher trust still requires
    /// VerifiedPackage. This field is absent from the original GAPP1/GAPP2.
    pub program: Option<&'a [u8]>,
    header: &'a [u8],
    resource_bytes: &'a [u8],
}
impl<'a> PackageParts<'a> {
    pub fn parse(input: &'a [u8]) -> Result<Self, AppError> {
        if input.len() > PACKAGE_LIMIT || input.len() < HEADER_BYTES {
            return Err(AppError::Invalid);
        }
        let format = if &input[..8] == MAGIC_V3 {
            3
        } else if &input[..8] == MAGIC_V2 {
            2
        } else if &input[..8] == MAGIC {
            1
        } else {
            return Err(AppError::Invalid);
        };
        let header_len = match format {
            3 => HEADER_V3_BYTES,
            2 => HEADER_V2_BYTES,
            _ => HEADER_BYTES,
        };
        let header = input.get(..header_len).ok_or(AppError::Invalid)?;
        let length = |at| -> Result<usize, AppError> {
            Ok(u32::from_le_bytes(
                header
                    .get(at..at + 4)
                    .ok_or(AppError::Invalid)?
                    .try_into()
                    .map_err(|_| AppError::Invalid)?,
            ) as usize)
        };
        let manifest_len = length(8)?;
        let elf_len = length(12)?;
        let resource_len = if format >= 2 { length(16)? } else { 0 };
        let program_len = if format == 3 { length(20)? } else { 0 };
        if manifest_len == 0
            || manifest_len > MANIFEST_LIMIT
            || elf_len == 0
            || resource_len > resources::LIMIT
            || program_len > PROGRAM_LIMIT
            || (format == 3 && program_len == 0)
        {
            return Err(AppError::Capacity);
        }
        let key = header_len + manifest_len;
        let signature = key + PUBLIC_KEY_BYTES;
        let elf_at = signature + SIGNATURE_BYTES;
        let resource_at = elf_at.checked_add(elf_len).ok_or(AppError::Invalid)?;
        let program_at = resource_at
            .checked_add(resource_len)
            .ok_or(AppError::Invalid)?;
        if program_at.checked_add(program_len) != Some(input.len()) {
            return Err(AppError::Invalid);
        }
        let encoded = input.get(header_len..key).ok_or(AppError::Invalid)?;
        let manifest = decode_manifest(encoded)?;
        if !matches!((format, manifest.abi), (1, 2 | 3) | (2, 4 | 5) | (3, 6)) {
            return Err(AppError::Unsupported);
        }
        let resource_bytes = &input[resource_at..program_at];
        let resources = resources::Resources::validate(resource_bytes, &manifest)?;
        let elf = &input[elf_at..resource_at];
        validate_image(elf, &manifest)?;
        let program = if format == 3 {
            let bytes = &input[program_at..];
            validate_program(&manifest, bytes)?;
            Some(bytes)
        } else {
            None
        };
        Ok(Self {
            manifest,
            encoded,
            public: &input[key..signature],
            signature: &input[signature..elf_at],
            elf,
            resources,
            program,
            header,
            resource_bytes,
        })
    }
}
fn validate_image(elf: &[u8], manifest: &AppManifest) -> Result<(), AppError> {
    let architecture = match manifest.executable_target().architecture {
        gen_app_contract::ExecutableArchitecture::Aarch64 => gen_abi::Architecture::Aarch64,
        gen_app_contract::ExecutableArchitecture::X86_64 => gen_abi::Architecture::X86_64,
    };
    gen_abi::Image::parse_for(elf, architecture).map_err(|_| AppError::Invalid)?;
    Ok(())
}
fn validate_program(manifest: &AppManifest, bytes: &[u8]) -> Result<(), AppError> {
    if manifest.abi != gen_app_contract::PROJECT_ABI_VERSION {
        return Err(AppError::Unsupported);
    }
    if bytes.is_empty() || bytes.len() > PROGRAM_LIMIT {
        return Err(AppError::Capacity);
    }
    let program = gen_studio::compile::Program::decode(bytes).map_err(|error| match error {
        gen_studio::Error::Capacity => AppError::Capacity,
        _ => AppError::Invalid,
    })?;
    let project = program.project();
    if manifest.bundle.as_str().starts_with("os.")
        || project.bundle != manifest.bundle
        || project.name != manifest.name
        || project.version != manifest.version
        || project.permissions() != manifest.permissions
    {
        return Err(AppError::Invalid);
    }
    Ok(())
}
fn signed_transcript(
    header: &[u8],
    manifest: &[u8],
    elf: &[u8],
    resources: &[u8],
    program: Option<&[u8]>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(header.len() + manifest.len() + 96);
    out.extend_from_slice(header);
    out.extend_from_slice(manifest);
    out.extend_from_slice(&digest(elf));
    if header.len() >= HEADER_V2_BYTES {
        out.extend_from_slice(&digest(resources));
    }
    if let Some(program) = program {
        out.extend_from_slice(&digest(program));
    }
    out
}

/// Construction is private: this value proves structural and cryptographic checks.
/// Publisher trust and permission consent are separate supervisor decisions.
pub struct VerifiedPackage<'a> {
    id: AppId,
    publisher: [u8; 32],
    artifact: [u8; 32],
    manifest: AppManifest,
    elf: &'a [u8],
    resources: resources::Resources<'a>,
    program: Option<&'a [u8]>,
}
impl<'a> VerifiedPackage<'a> {
    pub const fn id(&self) -> AppId {
        self.id
    }
    pub const fn publisher(&self) -> [u8; 32] {
        self.publisher
    }
    pub const fn artifact(&self) -> [u8; 32] {
        self.artifact
    }
    pub const fn manifest(&self) -> &AppManifest {
        &self.manifest
    }
    /// The BSP/supervisor supplies actual admitted capabilities. Catalogue
    /// metadata never supplies this authority. Legacy scenes use the retained
    /// native 480×640 adapter; their physical viewport is not a responsive claim.
    pub fn compatible_with(
        &self,
        architecture: gen_app_contract::ExecutableArchitecture,
        surface: u8,
        width: u16,
        height: u16,
        inputs: u8,
    ) -> bool {
        let target = self.manifest.executable_target();
        target.architecture == architecture
            && surface != 0
            && surface & !3 == 0
            && target.surfaces & surface != 0
            && target.required_inputs & !inputs == 0
            && self
                .manifest
                .target
                .is_none_or(|target| target.viewport.contains(width, height))
    }
    pub const fn elf(&self) -> &'a [u8] {
        self.elf
    }
    pub fn resources(&self) -> resources::Resources<'a> {
        self.resources
    }
    pub const fn program(&self) -> Option<&'a [u8]> {
        self.program
    }
    pub fn verify(input: &'a [u8]) -> Result<Self, AppError> {
        let parts = PackageParts::parse(input)?;
        let manifest = parts.manifest;
        let public = parts.public;
        let elf = parts.elf;
        let resources = parts.resources;
        let message = signed_transcript(
            parts.header,
            parts.encoded,
            elf,
            parts.resource_bytes,
            parts.program,
        );
        if !Vault::verify(public, &message, PACKAGE_SIGNING_CONTEXT, parts.signature)
            .map_err(|_| AppError::InvalidSignature)?
        {
            return Err(AppError::InvalidSignature);
        }
        validate_image(elf, &manifest)?;
        let publisher = digest(public);
        let id = application_id(publisher, manifest.bundle.as_str());
        if id.reserved() {
            return Err(AppError::Invalid);
        }
        Ok(Self {
            id,
            publisher,
            artifact: digest(input),
            manifest,
            elf,
            resources,
            program: parts.program,
        })
    }
}
pub fn application_id(publisher: [u8; 32], bundle: &str) -> AppId {
    let mut bytes = Vec::with_capacity(80 + bundle.len());
    bytes.extend_from_slice(b"ogen.application.v1\0");
    bytes.extend_from_slice(&publisher);
    bytes.extend_from_slice(&(bundle.len() as u64).to_le_bytes());
    bytes.extend_from_slice(bundle.as_bytes());
    AppId(digest(&bytes))
}
fn transcript(manifest: &[u8], elf: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut message = Vec::new();
    message
        .try_reserve(HEADER_BYTES + manifest.len() + 32)
        .map_err(|_| AppError::Capacity)?;
    message.extend_from_slice(MAGIC);
    message.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    message.extend_from_slice(&(elf.len() as u32).to_le_bytes());
    message.extend_from_slice(manifest);
    message.extend_from_slice(&digest(elf));
    Ok(message)
}
pub fn sign(
    manifest: &AppManifest,
    elf: &[u8],
    vault: &Vault,
    signer: Handle,
) -> Result<Vec<u8>, AppError> {
    if manifest.abi >= 4 {
        return sign_with_resources(manifest, elf, &[], vault, signer);
    }
    manifest.validate()?;
    validate_image(elf, manifest)?;
    let encoded = encode_manifest(manifest)?;
    let len = HEADER_BYTES + encoded.len() + PUBLIC_KEY_BYTES + SIGNATURE_BYTES + elf.len();
    if len > PACKAGE_LIMIT {
        return Err(AppError::Capacity);
    }
    let public = vault
        .public_key(signer, Usage::MlDsa65Private)
        .map_err(|_| AppError::Authentication)?;
    let message = transcript(&encoded, elf)?;
    let signature = vault
        .sign(signer, &message, PACKAGE_SIGNING_CONTEXT)
        .map_err(|_| AppError::Authentication)?;
    if public.len() != PUBLIC_KEY_BYTES || signature.len() != SIGNATURE_BYTES {
        return Err(AppError::Unsupported);
    }
    let mut package = Vec::new();
    package.try_reserve(len).map_err(|_| AppError::Capacity)?;
    package.extend_from_slice(&message[..HEADER_BYTES]);
    package.extend_from_slice(&encoded);
    package.extend_from_slice(&public);
    package.extend_from_slice(&signature);
    package.extend_from_slice(elf);
    Ok(package)
}

pub fn sign_with_resources(
    manifest: &AppManifest,
    elf: &[u8],
    resources: &[resources::Resource<'_>],
    vault: &Vault,
    signer: Handle,
) -> Result<Vec<u8>, AppError> {
    manifest.validate()?;
    if !(4..=5).contains(&manifest.abi) {
        return Err(AppError::Unsupported);
    }
    validate_image(elf, manifest)?;
    let encoded = encode_manifest(manifest)?;
    let declarations = manifest
        .integration
        .as_ref()
        .map_or(&[][..], |i| i.vectors.as_slice());
    let resources = resources::encode(resources, declarations)?;
    let len = HEADER_V2_BYTES
        + encoded.len()
        + PUBLIC_KEY_BYTES
        + SIGNATURE_BYTES
        + elf.len()
        + resources.len();
    if len > PACKAGE_LIMIT {
        return Err(AppError::Capacity);
    }
    let mut header = Vec::with_capacity(HEADER_V2_BYTES);
    header.extend_from_slice(MAGIC_V2);
    header.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    header.extend_from_slice(&(elf.len() as u32).to_le_bytes());
    header.extend_from_slice(&(resources.len() as u32).to_le_bytes());
    let message = signed_transcript(&header, &encoded, elf, &resources, None);
    let public = vault
        .public_key(signer, Usage::MlDsa65Private)
        .map_err(|_| AppError::Authentication)?;
    let signature = vault
        .sign(signer, &message, PACKAGE_SIGNING_CONTEXT)
        .map_err(|_| AppError::Authentication)?;
    if public.len() != PUBLIC_KEY_BYTES || signature.len() != SIGNATURE_BYTES {
        return Err(AppError::Unsupported);
    }
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(&header);
    out.extend_from_slice(&encoded);
    out.extend_from_slice(&public);
    out.extend_from_slice(&signature);
    out.extend_from_slice(elf);
    out.extend_from_slice(&resources);
    Ok(out)
}

/// Sign a typed Studio project and its precompiled runner without adding vector
/// resources. Native ABI2..5 continue using the original signing functions.
pub fn sign_with_program(
    manifest: &AppManifest,
    elf: &[u8],
    program: &[u8],
    vault: &Vault,
    signer: Handle,
) -> Result<Vec<u8>, AppError> {
    sign_with_program_and_resources(manifest, elf, &[], program, vault, signer)
}

/// GAPP3 signs every payload independently. Program validation never grants
/// publisher trust, OS identity or permissions beyond the signed manifest.
pub fn sign_with_program_and_resources(
    manifest: &AppManifest,
    elf: &[u8],
    resources: &[resources::Resource<'_>],
    program: &[u8],
    vault: &Vault,
    signer: Handle,
) -> Result<Vec<u8>, AppError> {
    let mut signer = VaultPackageSigner { vault, signer };
    sign_with_program_and_resources_using_signer(manifest, elf, resources, program, &mut signer)
}

/// A supervisor-owned signing port. Its implementation retains all key handles
/// and authorization; callers receive only a public key and a package signature.
/// The package builder validates the content and constructs the transcript before
/// invoking the port. Implementations use PACKAGE_SIGNING_CONTEXT, never a caller
/// supplied context or a generic UI/assistant signing capability.
pub trait PackageSigner {
    fn public_key(&mut self) -> Result<Vec<u8>, AppError>;
    fn sign_package_transcript(&mut self, transcript: &[u8]) -> Result<Vec<u8>, AppError>;
}

struct VaultPackageSigner<'a> {
    vault: &'a Vault,
    signer: Handle,
}
impl PackageSigner for VaultPackageSigner<'_> {
    fn public_key(&mut self) -> Result<Vec<u8>, AppError> {
        self.vault
            .public_key(self.signer, Usage::MlDsa65Private)
            .map_err(|_| AppError::Authentication)
    }
    fn sign_package_transcript(&mut self, transcript: &[u8]) -> Result<Vec<u8>, AppError> {
        self.vault
            .sign(self.signer, transcript, PACKAGE_SIGNING_CONTEXT)
            .map_err(|_| AppError::Authentication)
    }
}

pub fn sign_with_program_using_signer(
    manifest: &AppManifest,
    elf: &[u8],
    program: &[u8],
    signer: &mut dyn PackageSigner,
) -> Result<Vec<u8>, AppError> {
    sign_with_program_and_resources_using_signer(manifest, elf, &[], program, signer)
}

pub fn sign_with_program_and_resources_using_signer(
    manifest: &AppManifest,
    elf: &[u8],
    resources: &[resources::Resource<'_>],
    program: &[u8],
    signer: &mut dyn PackageSigner,
) -> Result<Vec<u8>, AppError> {
    manifest.validate()?;
    validate_program(manifest, program)?;
    validate_image(elf, manifest)?;
    let encoded = encode_manifest(manifest)?;
    let declarations = manifest
        .integration
        .as_ref()
        .map_or(&[][..], |i| i.vectors.as_slice());
    let resources = resources::encode(resources, declarations)?;
    let len = HEADER_V3_BYTES
        .checked_add(encoded.len())
        .and_then(|n| n.checked_add(PUBLIC_KEY_BYTES + SIGNATURE_BYTES))
        .and_then(|n| n.checked_add(elf.len()))
        .and_then(|n| n.checked_add(resources.len()))
        .and_then(|n| n.checked_add(program.len()))
        .filter(|n| *n <= PACKAGE_LIMIT)
        .ok_or(AppError::Capacity)?;
    let mut header = [0; HEADER_V3_BYTES];
    header[..8].copy_from_slice(MAGIC_V3);
    header[8..12].copy_from_slice(&(encoded.len() as u32).to_le_bytes());
    header[12..16].copy_from_slice(&(elf.len() as u32).to_le_bytes());
    header[16..20].copy_from_slice(&(resources.len() as u32).to_le_bytes());
    header[20..24].copy_from_slice(&(program.len() as u32).to_le_bytes());
    let message = signed_transcript(&header, &encoded, elf, &resources, Some(program));
    let public = signer.public_key()?;
    if public.len() != PUBLIC_KEY_BYTES {
        return Err(AppError::Unsupported);
    }
    let signature = signer.sign_package_transcript(&message)?;
    if signature.len() != SIGNATURE_BYTES {
        return Err(AppError::Unsupported);
    }
    if !Vault::verify(&public, &message, PACKAGE_SIGNING_CONTEXT, &signature)
        .map_err(|_| AppError::InvalidSignature)?
    {
        return Err(AppError::InvalidSignature);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| AppError::Capacity)?;
    out.extend_from_slice(&header);
    out.extend_from_slice(&encoded);
    out.extend_from_slice(&public);
    out.extend_from_slice(&signature);
    out.extend_from_slice(elf);
    out.extend_from_slice(&resources);
    out.extend_from_slice(program);
    Ok(out)
}
