//! Project-owned persistent values. A native project is one signed app identity;
//! encrypted snapshots are further separated by profile/account data scope.
use super::*;
mod retained;
use gen_storage::{ObjectId, WritePlan};
use gen_studio::{Id, Project, Value, codec::values};
pub use retained::RetainedProject;
pub(crate) use retained::index_id as retained_index_id;
pub const SLOT: u32 = 0x5354_1001;
pub const MAX_BYTES: usize = gen_studio::DOCUMENT_BYTES;
const CHUNKS: usize = MAX_BYTES.div_ceil(gen_crypto::MAX_RECORD);
const MAGIC: &[u8; 8] = b"OGPM\0\x01\0\0";
fn model_error(error: gen_studio::Error) -> AppError {
    if error == gen_studio::Error::Capacity {
        AppError::Capacity
    } else {
        AppError::Invalid
    }
}
#[derive(Clone, Copy)]
struct Identity {
    publisher: [u8; 32],
    version: u64,
    schema: u32,
}
struct Metadata {
    project: [u8; 32],
    publisher: [u8; 32],
    version: u64,
    schema: u32,
    definition: u64,
    length: usize,
    revision: u64,
    digest: [u8; 32],
}
fn object(root: ObjectId, part: usize) -> ObjectId {
    let mut bytes = [0; 64];
    bytes[..28].copy_from_slice(b"ogen.project.data.chunk.v1\0\0");
    bytes[28..60].copy_from_slice(&root.0);
    bytes[60..].copy_from_slice(&(part as u32).to_le_bytes());
    ObjectId(gen_crypto::digest(&bytes))
}
impl Metadata {
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut b = Zeroizing::new(Vec::with_capacity(136));
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&self.project);
        b.extend_from_slice(&self.publisher);
        b.extend_from_slice(&self.schema.to_le_bytes());
        b.extend_from_slice(&self.version.to_le_bytes());
        b.extend_from_slice(&self.definition.to_le_bytes());
        b.extend_from_slice(&(self.length as u32).to_le_bytes());
        b.extend_from_slice(&self.revision.to_le_bytes());
        b.extend_from_slice(&self.digest);
        b
    }
    fn decode(b: &[u8]) -> Result<Self, AppError> {
        if b.len() != 136 || !b.starts_with(MAGIC) {
            return Err(AppError::Authentication);
        }
        let read =
            |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().expect("validated metadata"));
        let metadata = Self {
            project: b[8..40].try_into().expect("project"),
            publisher: b[40..72].try_into().expect("publisher"),
            schema: u32::from_le_bytes(b[72..76].try_into().expect("schema")),
            version: read(76),
            definition: read(84),
            length: u32::from_le_bytes(b[92..96].try_into().expect("length")) as usize,
            revision: read(96),
            digest: b[104..136].try_into().expect("digest"),
        };
        if metadata.project == [0; 32]
            || metadata.publisher == [0; 32]
            || metadata.schema == 0
            || metadata.version == 0
            || metadata.definition == 0
            || metadata.revision == 0
            || metadata.length == 0
            || metadata.length > MAX_BYTES
        {
            return Err(AppError::Authentication);
        }
        Ok(metadata)
    }
    fn admits(&self, identity: Identity, project: &Project) -> Result<(), AppError> {
        if self.project != project.id || self.publisher != identity.publisher {
            return Err(AppError::Authentication);
        }
        if self.schema != identity.schema {
            return Err(AppError::Unsupported);
        }
        if self.version > identity.version || self.definition > project.revision {
            return Err(AppError::Downgrade);
        }
        Ok(())
    }
}
impl<D: BlockDevice> Runtime<D> {
    fn project_data_result<T>(&mut self, result: Result<T, AppError>) -> Result<T, AppError> {
        if matches!(result, Err(AppError::Storage | AppError::Authentication)) {
            self.invalidate_private_state();
        }
        result
    }
    fn project_identity(
        &mut self,
        manager: &ApplicationManager,
        id: AppId,
        project: &Project,
    ) -> Result<Identity, AppError> {
        self.key()?;
        if manager.policy().locked() {
            return Err(AppError::Locked);
        }
        if self.temporary_data() {
            return Err(AppError::Unsupported);
        }
        let record = manager.get(id).ok_or(AppError::NotFound)?;
        if record.builtin
            || record.manifest.abi != PROJECT_ABI_VERSION
            || !self.publisher_trusted(record.publisher)
        {
            return Err(AppError::Denied);
        }
        if gen_package::application_id(record.publisher, project.bundle.as_str()) != id
            || record.manifest.bundle != project.bundle
            || record.manifest.version != project.version
        {
            return Err(AppError::Authentication);
        }
        gen_studio::validate::project(project).map_err(|_| AppError::Invalid)?;
        Ok(Identity {
            publisher: record.publisher,
            version: record.manifest.version,
            schema: record.manifest.data_schema,
        })
    }
    fn project_metadata(
        &mut self,
        id: AppId,
        root: ObjectId,
    ) -> Result<Option<Metadata>, AppError> {
        if !self.store.contains(root) {
            return Ok(None);
        }
        let data = self.store.read(root).map_err(storage)?;
        self.checkpoint()?;
        let clear = self
            .vault
            .as_ref()
            .ok_or(AppError::Locked)?
            .decrypt_record(Some(id), &root.0, data.revision, &data.bytes)?;
        let metadata = Metadata::decode(&clear)?;
        if metadata.revision != data.revision {
            return Err(AppError::Authentication);
        }
        Ok(Some(metadata))
    }
    /// Trusted caller supplies the immutable Project from the verified installed
    /// Program. Missing newly declared memories retain their initial value.
    pub fn read_project_values(
        &mut self,
        manager: &ApplicationManager,
        id: AppId,
        project: &Project,
    ) -> Result<Vec<(Id, Value)>, AppError> {
        let result = (|| {
            let identity = self.project_identity(manager, id, project)?;
            let (_, root) = self.private_scope(id, SLOT)?;
            let Some(metadata) = self.project_metadata(id, root)? else {
                return Ok(Vec::new());
            };
            metadata.admits(identity, project)?;
            let mut clear = Zeroizing::new(Vec::new());
            clear
                .try_reserve_exact(metadata.length)
                .map_err(|_| AppError::Capacity)?;
            for part in 0..metadata.length.div_ceil(gen_crypto::MAX_RECORD) {
                let object = object(root, part);
                let data = self.store.read(object).map_err(storage)?;
                self.checkpoint()?;
                if data.revision != metadata.revision {
                    return Err(AppError::Authentication);
                }
                let bytes = self
                    .vault
                    .as_ref()
                    .ok_or(AppError::Locked)?
                    .decrypt_record(Some(id), &object.0, data.revision, &data.bytes)?;
                if bytes.len() != (metadata.length - clear.len()).min(gen_crypto::MAX_RECORD) {
                    return Err(AppError::Authentication);
                }
                clear.extend_from_slice(&bytes);
            }
            if gen_crypto::digest(&clear) != metadata.digest {
                return Err(AppError::Authentication);
            }
            let values = values::decode(project, &clear).map_err(model_error)?;
            self.checkpoint()?;
            Ok(values)
        })();
        self.project_data_result(result)
    }
    /// A complete snapshot, atomically replacing all prior persistent memories.
    /// Persistence happens only in Background, never in rendering or a gesture.
    pub fn write_project_values(
        &mut self,
        manager: &ApplicationManager,
        id: AppId,
        project: &Project,
        current: &[(Id, Value)],
    ) -> Result<(), AppError> {
        let result = (|| {
            let identity = self.project_identity(manager, id, project)?;
            let clear = values::encode(project, current).map_err(model_error)?;
            let (_, root) = self.private_scope(id, SLOT)?;
            let previous = self.project_metadata(id, root)?;
            if let Some(previous) = &previous {
                previous.admits(identity, project)?;
            }
            let digest = gen_crypto::digest(&clear);
            if previous.as_ref().is_some_and(|p| {
                p.digest == digest
                    && p.length == clear.len()
                    && p.version == identity.version
                    && p.definition == project.revision
            }) {
                return Ok(());
            }
            let chunks = clear.len().div_ceil(gen_crypto::MAX_RECORD);
            let maximum = self
                .vault
                .as_ref()
                .ok_or(AppError::Locked)?
                .record_ciphertext_limit()?;
            let mut plan = WritePlan::new();
            plan.reserve(root, maximum).map_err(storage)?;
            for part in 0..chunks {
                plan.reserve(object(root, part), maximum).map_err(storage)?;
            }
            self.checkpoint()?;
            let probe = self.operation_probe;
            let check = || {
                if probe.is_some_and(|f| !f()) {
                    Err(AppError::StaleInstance)
                } else {
                    Ok(())
                }
            };
            let vault = self.vault.as_ref().ok_or(AppError::Locked)?;
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            let revision = tx.revision();
            for (part, bytes) in clear.chunks(gen_crypto::MAX_RECORD).enumerate() {
                check()?;
                let object = object(root, part);
                let encrypted =
                    Zeroizing::new(vault.encrypt_record(Some(id), &object.0, revision, bytes)?);
                check()?;
                tx.put(object, &encrypted).map_err(storage)?;
            }
            for part in chunks
                ..previous
                    .as_ref()
                    .map_or(0, |p| p.length.div_ceil(gen_crypto::MAX_RECORD))
            {
                tx.remove(object(root, part));
            }
            let metadata = Metadata {
                project: project.id,
                publisher: identity.publisher,
                version: identity.version,
                schema: identity.schema,
                definition: project.revision,
                length: clear.len(),
                revision,
                digest,
            };
            let encrypted = Zeroizing::new(vault.encrypt_record(
                Some(id),
                &root.0,
                revision,
                &metadata.encode(),
            )?);
            check()?;
            tx.put(root, &encrypted).map_err(storage)?;
            check()?;
            tx.commit().map_err(storage)
        })();
        self.project_data_result(result)
    }
    pub(super) fn project_data_objects(&self, id: AppId) -> Vec<ObjectId> {
        let mut objects = self.project_credential_objects(id);
        for root in self.scoped_roots_for(id, SLOT) {
            if self.store.contains(root) {
                objects.push(root);
            }
            for part in 0..CHUNKS {
                let object = object(root, part);
                if self.store.contains(object) {
                    objects.push(object);
                }
            }
        }
        objects
    }
}
