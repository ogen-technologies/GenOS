//! Trusted local authoring service. Source documents are private, chunked and
//! atomically replaced on the existing v1/v2 object store. No format migration
//! or plaintext export is needed to create an application.
use super::*;
use gen_storage::{ObjectId, WritePlan};
use gen_studio::{Program, Project, codec};

pub const PROJECTS: usize = 32;
const SLOT: u32 = 0x5354_0001;
const INDEX_MAGIC: &[u8; 8] = b"OGSI\0\x01\0\0";
const ENTRY_BYTES: usize = 32 + 8 + 8 + 1 + 48 + 32 + 4 + 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectSummary {
    pub id: [u8; 32],
    pub revision: u64,
    pub version: u64,
    pub name: Text<48>,
    pub digest: [u8; 32],
    pub bytes: u32,
}
#[derive(Clone, Copy)]
struct Entry {
    summary: ProjectSummary,
    storage_revision: u64,
}
fn object(root: ObjectId, project: &[u8; 32], part: u32) -> ObjectId {
    let mut input = [0; 68];
    input[..32].copy_from_slice(&root.0);
    input[32..64].copy_from_slice(project);
    input[64..].copy_from_slice(&part.to_le_bytes());
    ObjectId(gen_crypto::digest(&input))
}
fn encode(entries: &[Entry]) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(10 + entries.len() * ENTRY_BYTES));
    bytes.extend_from_slice(INDEX_MAGIC);
    bytes.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for entry in entries {
        let s = entry.summary;
        bytes.extend_from_slice(&s.id);
        bytes.extend_from_slice(&s.revision.to_le_bytes());
        bytes.extend_from_slice(&s.version.to_le_bytes());
        let text = s.name.as_str().as_bytes();
        bytes.push(text.len() as u8);
        bytes.extend_from_slice(text);
        let padded = bytes.len() + 48 - text.len();
        bytes.resize(padded, 0);
        bytes.extend_from_slice(&s.digest);
        bytes.extend_from_slice(&s.bytes.to_le_bytes());
        bytes.extend_from_slice(&entry.storage_revision.to_le_bytes());
    }
    bytes
}
fn decode(bytes: &[u8]) -> Result<Vec<Entry>, AppError> {
    if bytes.len() < 10 || &bytes[..8] != INDEX_MAGIC {
        return Err(AppError::Authentication);
    }
    let count = u16::from_le_bytes(
        bytes[8..10]
            .try_into()
            .map_err(|_| AppError::Authentication)?,
    ) as usize;
    if count > PROJECTS || bytes.len() != 10 + count * ENTRY_BYTES {
        return Err(AppError::Authentication);
    }
    let mut entries = Vec::with_capacity(count);
    for record in bytes[10..].chunks_exact(ENTRY_BYTES) {
        let id = record[..32]
            .try_into()
            .map_err(|_| AppError::Authentication)?;
        let revision = u64::from_le_bytes(
            record[32..40]
                .try_into()
                .map_err(|_| AppError::Authentication)?,
        );
        let version = u64::from_le_bytes(
            record[40..48]
                .try_into()
                .map_err(|_| AppError::Authentication)?,
        );
        let n = usize::from(record[48]);
        if n > 48 || record[49 + n..97].iter().any(|b| *b != 0) {
            return Err(AppError::Authentication);
        }
        let name = Text::new(
            core::str::from_utf8(&record[49..49 + n]).map_err(|_| AppError::Authentication)?,
        )
        .map_err(|_| AppError::Authentication)?;
        let digest = record[97..129]
            .try_into()
            .map_err(|_| AppError::Authentication)?;
        let length = u32::from_le_bytes(
            record[129..133]
                .try_into()
                .map_err(|_| AppError::Authentication)?,
        );
        let storage_revision = u64::from_le_bytes(
            record[133..141]
                .try_into()
                .map_err(|_| AppError::Authentication)?,
        );
        if id == [0; 32]
            || revision == 0
            || version == 0
            || name.is_empty()
            || length == 0
            || length as usize > gen_studio::DOCUMENT_BYTES
            || storage_revision == 0
            || entries.iter().any(|e: &Entry| e.summary.id == id)
        {
            return Err(AppError::Authentication);
        }
        entries.push(Entry {
            summary: ProjectSummary {
                id,
                revision,
                version,
                name,
                digest,
                bytes: length,
            },
            storage_revision,
        });
    }
    Ok(entries)
}
impl<D: BlockDevice> Runtime<D> {
    pub(crate) fn authoring_scope(&mut self) -> Result<([u8; 32], ObjectId), AppError> {
        self.key()?;
        if self.temporary_data() {
            return Err(AppError::Unsupported);
        }
        self.private_scope(AppId::Studio, SLOT)
    }
    fn authoring_result<T>(&mut self, result: Result<T, AppError>) -> Result<T, AppError> {
        if matches!(result, Err(AppError::Storage | AppError::Authentication)) {
            self.invalidate_private_state();
        }
        result
    }
    fn authoring_index(
        &mut self,
        scope: &[u8; 32],
        root: ObjectId,
    ) -> Result<Vec<Entry>, AppError> {
        if !self.store.contains(root) {
            return Ok(Vec::new());
        }
        let data = self.store.read(root).map_err(storage)?;
        self.checkpoint()?;
        let clear = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .decrypt_scoped(scope, &root.0, data.revision, &data.bytes)?;
        decode(&clear)
    }
    pub fn projects(&mut self) -> Result<Vec<ProjectSummary>, AppError> {
        let result = (|| {
            let (scope, root) = self.authoring_scope()?;
            Ok(self
                .authoring_index(&scope, root)?
                .into_iter()
                .map(|e| e.summary)
                .collect())
        })();
        self.authoring_result(result)
    }
    /// `expected` is the last persisted revision, not the working revision.
    /// A stale editor never replaces another session's committed document.
    pub fn save_project(
        &mut self,
        project: &Project,
        expected: Option<u64>,
    ) -> Result<ProjectSummary, AppError> {
        let result = (|| {
            let clear = Zeroizing::new(codec::encode(project).map_err(|_| AppError::Invalid)?);
            let (scope, root) = self.authoring_scope()?;
            let mut entries = self.authoring_index(&scope, root)?;
            let at = entries.iter().position(|e| e.summary.id == project.id);
            if at.map(|i| entries[i].summary.revision) != expected {
                return Err(AppError::StaleInstance);
            }
            let summary = ProjectSummary {
                id: project.id,
                revision: project.revision,
                version: project.version,
                name: project.name,
                digest: gen_crypto::digest(&clear),
                bytes: clear.len() as u32,
            };
            if let Some(i) = at {
                if entries[i].summary == summary {
                    return Ok(summary);
                }
                if summary.revision <= entries[i].summary.revision {
                    return Err(AppError::StaleInstance);
                }
            } else if entries.len() == PROJECTS {
                return Err(AppError::Capacity);
            }
            let old_chunks = at.map_or(0, |i| {
                (entries[i].summary.bytes as usize).div_ceil(gen_crypto::MAX_RECORD)
            });
            let chunks = clear.len().div_ceil(gen_crypto::MAX_RECORD);
            let maximum = self
                .vault
                .as_ref()
                .ok_or(AppError::Locked)?
                .record_ciphertext_limit()?;
            let credentials = self.prepare_credential_prune(
                AppId::Studio,
                project.id,
                Some(&project.connections),
            )?;
            let mut plan = WritePlan::new();
            if let Some(prune) = &credentials {
                plan.reserve(prune.root, maximum).map_err(storage)?;
            }

            plan.reserve(root, maximum).map_err(storage)?;
            for part in 0..chunks {
                plan.reserve(object(root, &project.id, part as u32), maximum)
                    .map_err(storage)?;
            }
            let probe = self.operation_probe;
            let check = || {
                if probe.is_some_and(|f| !f()) {
                    Err(AppError::StaleInstance)
                } else {
                    Ok(())
                }
            };
            check()?;
            let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            let revision = tx.revision();
            let entry = Entry {
                summary,
                storage_revision: revision,
            };
            if let Some(i) = at {
                entries[i] = entry;
            } else {
                entries.push(entry);
            }
            for (part, bytes) in clear.chunks(gen_crypto::MAX_RECORD).enumerate() {
                check()?;
                let id = object(root, &project.id, part as u32);
                let encrypted =
                    Zeroizing::new(vault.encrypt_scoped(&scope, &id.0, revision, bytes)?);
                check()?;
                tx.put(id, &encrypted).map_err(storage)?;
            }
            for part in chunks..old_chunks {
                tx.remove(object(root, &project.id, part as u32));
            }
            let index = encode(&entries);
            let encrypted =
                Zeroizing::new(vault.encrypt_scoped(&scope, &root.0, revision, &index)?);
            check()?;
            tx.put(root, &encrypted).map_err(storage)?;
            if let Some(prune) = &credentials {
                let encrypted = Zeroizing::new(vault.encrypt_scoped(
                    &prune.scope,
                    &prune.root.0,
                    revision,
                    &prune.clear,
                )?);
                tx.put(prune.root, &encrypted).map_err(storage)?;
                for object in &prune.remove {
                    tx.remove(*object);
                }
            }
            check()?;
            tx.commit().map_err(storage)?;
            Ok(summary)
        })();
        self.authoring_result(result)
    }
    pub fn load_project(&mut self, id: [u8; 32]) -> Result<Project, AppError> {
        let result = (|| {
            let (scope, root) = self.authoring_scope()?;
            let entry = self
                .authoring_index(&scope, root)?
                .into_iter()
                .find(|e| e.summary.id == id)
                .ok_or(AppError::NotFound)?;
            let mut source = Zeroizing::new(Vec::new());
            source
                .try_reserve_exact(entry.summary.bytes as usize)
                .map_err(|_| AppError::Capacity)?;
            for part in 0..(entry.summary.bytes as usize).div_ceil(gen_crypto::MAX_RECORD) {
                let object = object(root, &id, part as u32);
                let data = self.store.read(object).map_err(storage)?;
                self.checkpoint()?;
                if data.revision != entry.storage_revision {
                    return Err(AppError::Authentication);
                }
                let clear = self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .decrypt_scoped(&scope, &object.0, data.revision, &data.bytes)?;
                let remaining = entry.summary.bytes as usize - source.len();
                if clear.len() != remaining.min(gen_crypto::MAX_RECORD) {
                    return Err(AppError::Authentication);
                }
                source.extend_from_slice(&clear);
            }
            if gen_crypto::digest(&source) != entry.summary.digest {
                return Err(AppError::Authentication);
            }
            let project = codec::decode(&source).map_err(|_| AppError::Authentication)?;
            if project.id != id
                || project.revision != entry.summary.revision
                || project.version != entry.summary.version
                || project.name != entry.summary.name
            {
                return Err(AppError::Authentication);
            }
            self.checkpoint()?;
            Ok(project)
        })();
        self.authoring_result(result)
    }
    pub fn delete_project(&mut self, id: [u8; 32], expected: u64) -> Result<(), AppError> {
        let result = (|| {
            let (scope, root) = self.authoring_scope()?;
            let mut entries = self.authoring_index(&scope, root)?;
            let at = entries
                .iter()
                .position(|e| e.summary.id == id)
                .ok_or(AppError::NotFound)?;
            let old = entries[at];
            if old.summary.revision != expected {
                return Err(AppError::StaleInstance);
            }
            entries.remove(at);
            let maximum = self
                .vault
                .as_ref()
                .ok_or(AppError::Locked)?
                .record_ciphertext_limit()?;
            let credentials = self.prepare_credential_prune(AppId::Studio, id, None)?;
            let mut plan = WritePlan::new();
            if let Some(prune) = &credentials {
                plan.reserve(prune.root, maximum).map_err(storage)?;
            }

            plan.reserve(root, maximum).map_err(storage)?;
            self.checkpoint()?;
            let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            let encrypted = Zeroizing::new(vault.encrypt_scoped(
                &scope,
                &root.0,
                tx.revision(),
                &encode(&entries),
            )?);
            tx.put(root, &encrypted).map_err(storage)?;
            for part in 0..(old.summary.bytes as usize).div_ceil(gen_crypto::MAX_RECORD) {
                tx.remove(object(root, &id, part as u32));
            }
            if let Some(prune) = &credentials {
                let encrypted = Zeroizing::new(vault.encrypt_scoped(
                    &prune.scope,
                    &prune.root.0,
                    tx.revision(),
                    &prune.clear,
                )?);
                tx.put(prune.root, &encrypted).map_err(storage)?;
                for object in &prune.remove {
                    tx.remove(*object);
                }
            }
            tx.commit().map_err(storage)
        })();
        self.authoring_result(result)
    }
    fn authoring_key(
        &mut self,
        scope: &[u8; 32],
        root: ObjectId,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let id = object(root, &[0; 32], u32::MAX);
        if self.store.contains(id) {
            let data = self.store.read(id).map_err(storage)?;
            return self.vault.as_mut().ok_or(AppError::Locked)?.decrypt_scoped(
                scope,
                &id.0,
                data.revision,
                &data.bytes,
            );
        }
        self.checkpoint()?;
        let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
        let author = vault.create_local_author(scope)?;
        let maximum = vault.record_ciphertext_limit()?;
        let mut plan = WritePlan::new();
        plan.reserve(id, maximum).map_err(storage)?;
        let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
        let encrypted =
            Zeroizing::new(vault.encrypt_scoped(scope, &id.0, tx.revision(), &author.sealed)?);
        tx.put(id, &encrypted).map_err(storage)?;
        tx.commit().map_err(storage)?;
        Ok(author.sealed)
    }
    /// Builds only a saved revision. Signing establishes identity; the regular
    /// publisher review and installation transaction still govern deployment.
    pub fn build_project(
        &mut self,
        id: [u8; 32],
        revision: u64,
        runner: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        let result = (|| {
            let project = self.load_project(id)?;
            if project.revision != revision {
                return Err(AppError::StaleInstance);
            }
            let manifest = AppManifest {
                bundle: project.bundle,
                name: project.name,
                description: Text::literal("Application créée avec OGEN Studio"),
                version: project.version,
                abi: PROJECT_ABI_VERSION,
                permissions: project.permissions(),
                data_schema: 1,
                icon_color: 0xa9caff,
                fields: [None; FIELD_CAPACITY],
                integration: None,
                target: Some(ExecutableTarget {
                    architecture: self.execution_target.architecture,
                    surfaces: SURFACE_COMPACT | SURFACE_WINDOWED,
                    viewport: ViewportConstraints {
                        min_width: 320,
                        min_height: 160,
                        max_width: 1600,
                        max_height: 1200,
                    },
                    required_inputs: 0,
                }),
            };
            let program = Zeroizing::new(
                Program::compile(project)
                    .map_err(|_| AppError::Invalid)?
                    .encode()
                    .map_err(|_| AppError::Invalid)?,
            );
            let (scope, root) = self.authoring_scope()?;
            let sealed = self.authoring_key(&scope, root)?;
            self.checkpoint()?;
            struct Signer<'a> {
                vault: &'a mut LocalVault,
                scope: [u8; 32],
                sealed: &'a [u8],
            }
            impl gen_package::PackageSigner for Signer<'_> {
                fn public_key(&mut self) -> Result<Vec<u8>, AppError> {
                    self.vault.local_author_public(&self.scope, self.sealed)
                }
                fn sign_package_transcript(
                    &mut self,
                    transcript: &[u8],
                ) -> Result<Vec<u8>, AppError> {
                    self.vault
                        .sign_local_package(&self.scope, self.sealed, transcript)
                }
            }
            let mut signer = Signer {
                vault: self.vault.as_mut().ok_or(AppError::Locked)?,
                scope,
                sealed: &sealed,
            };
            let bytes = gen_package::sign_with_program_using_signer(
                &manifest,
                runner,
                &program,
                &mut signer,
            )?;
            self.checkpoint()?;
            Ok(bytes)
        })();
        self.authoring_result(result)
    }
    /// Returns an authenticated project program for a live registered artifact.
    pub fn load_project_program(
        &mut self,
        manager: &ApplicationManager,
        id: AppId,
    ) -> Result<Program, AppError> {
        self.load_project_image(manager, id)
            .map(|(program, _)| program)
    }
    pub fn load_project_image(
        &mut self,
        manager: &ApplicationManager,
        id: AppId,
    ) -> Result<(Program, gen_app_contract::vector::Assets), AppError> {
        self.key()?;
        let record = manager.get(id).ok_or(AppError::NotFound)?;
        if record.manifest.abi != PROJECT_ABI_VERSION || !self.publisher_trusted(record.publisher) {
            return Err(AppError::Denied);
        }
        let object = self.store.read(package_id(id)).map_err(storage)?;
        let package = VerifiedPackage::verify(&object.bytes)?;
        if package.id() != id
            || package.artifact() != record.artifact
            || package.publisher() != record.publisher
            || *package.manifest() != record.manifest
            || !self.execution_target.accepts(package.manifest())
        {
            return Err(AppError::Authentication);
        }
        let program = Program::decode(package.program().ok_or(AppError::Invalid)?)
            .map_err(|_| AppError::Invalid)?;
        let assets = package.resources().load()?;
        self.checkpoint()?;
        Ok((program, assets))
    }
}
