//! Local removal keeps encrypted data and its existing application key by
//! default. Reinstallation is an explicit, version-bound registry transaction.
use super::*;
const ROOT_DOMAIN: &[u8] = b"ogen.project.retained.v1";
const INDEX_MAGIC: &[u8; 8] = b"OGRI\0\x01\0\0";
const CAPACITY: usize = 32;
const ENTRY: usize = 230;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedProject {
    pub id: AppId,
    pub publisher: [u8; 32],
    pub artifact: [u8; 32],
    pub version: u64,
    pub schema: u32,
    pub bundle: Text<64>,
    pub name: Text<48>,
}
#[derive(Clone, Copy)]
struct Retained {
    view: RetainedProject,
    key_revision: u64,
}
#[derive(Default)]
pub(crate) struct Reinstallation {
    pub key: Option<Zeroizing<Vec<u8>>>,
    pub index: Option<Zeroizing<Vec<u8>>>,
}
pub(crate) fn index_id() -> ObjectId {
    ObjectId(gen_crypto::digest(ROOT_DOMAIN))
}
fn encode(entries: &[Retained]) -> Zeroizing<Vec<u8>> {
    let mut b = Zeroizing::new(Vec::with_capacity(10 + entries.len() * ENTRY));
    b.extend_from_slice(INDEX_MAGIC);
    b.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for e in entries {
        let v = e.view;
        b.extend_from_slice(&v.id.0);
        b.extend_from_slice(&v.publisher);
        b.extend_from_slice(&v.artifact);
        b.extend_from_slice(&v.version.to_le_bytes());
        b.extend_from_slice(&v.schema.to_le_bytes());
        for (text, max) in [(v.bundle.as_str(), 64), (v.name.as_str(), 48)] {
            b.push(text.len() as u8);
            b.extend_from_slice(text.as_bytes());
            let padded = b.len() + max - text.len();
            b.resize(padded, 0);
        }
        b.extend_from_slice(&e.key_revision.to_le_bytes());
    }
    b
}
fn decode(bytes: &[u8]) -> Result<Vec<Retained>, AppError> {
    if bytes.len() < 10 || !bytes.starts_with(INDEX_MAGIC) {
        return Err(AppError::Authentication);
    }
    let n = usize::from(u16::from_le_bytes(bytes[8..10].try_into().expect("count")));
    if n > CAPACITY || bytes.len() != 10 + n * ENTRY {
        return Err(AppError::Authentication);
    }
    let mut entries = Vec::with_capacity(n);
    for b in bytes[10..].chunks_exact(ENTRY) {
        let bundle_len = usize::from(b[108]);
        let name_len = usize::from(b[173]);
        if bundle_len == 0
            || bundle_len > 64
            || name_len == 0
            || name_len > 48
            || b[109 + bundle_len..173].iter().any(|b| *b != 0)
            || b[174 + name_len..222].iter().any(|b| *b != 0)
        {
            return Err(AppError::Authentication);
        }
        let view = RetainedProject {
            id: AppId(b[..32].try_into().expect("app")),
            publisher: b[32..64].try_into().expect("publisher"),
            artifact: b[64..96].try_into().expect("artifact"),
            version: u64::from_le_bytes(b[96..104].try_into().expect("version")),
            schema: u32::from_le_bytes(b[104..108].try_into().expect("schema")),
            bundle: Text::new(
                core::str::from_utf8(&b[109..109 + bundle_len])
                    .map_err(|_| AppError::Authentication)?,
            )
            .map_err(|_| AppError::Authentication)?,
            name: Text::new(
                core::str::from_utf8(&b[174..174 + name_len])
                    .map_err(|_| AppError::Authentication)?,
            )
            .map_err(|_| AppError::Authentication)?,
        };
        let key_revision = u64::from_le_bytes(b[222..230].try_into().expect("key"));
        if view.version == 0
            || view.schema == 0
            || key_revision == 0
            || gen_package::application_id(view.publisher, view.bundle.as_str()) != view.id
            || entries.iter().any(|e: &Retained| e.view.id == view.id)
        {
            return Err(AppError::Authentication);
        }
        entries.push(Retained { view, key_revision });
    }
    Ok(entries)
}
fn admit(
    old: RetainedProject,
    manifest: &AppManifest,
    publisher: [u8; 32],
    artifact: [u8; 32],
) -> Result<(), AppError> {
    if old.publisher != publisher || old.bundle != manifest.bundle {
        return Err(AppError::Authentication);
    }
    if manifest.abi != PROJECT_ABI_VERSION || old.schema != manifest.data_schema {
        return Err(AppError::Unsupported);
    }
    if manifest.version < old.version || manifest.version == old.version && artifact != old.artifact
    {
        return Err(AppError::Downgrade);
    }
    Ok(())
}
impl<D: BlockDevice> Runtime<D> {
    fn retained_index(&mut self) -> Result<Vec<Retained>, AppError> {
        self.key()?;
        let id = index_id();
        if !self.store.contains(id) {
            return Ok(Vec::new());
        }
        let record = self.store.read(id).map_err(storage)?;
        self.checkpoint()?;
        let clear = self
            .vault
            .as_ref()
            .ok_or(AppError::Locked)?
            .decrypt_record(None, &id.0, record.revision, &record.bytes)?;
        let entries = decode(&clear)?;
        for entry in &entries {
            if self.store.contains(record_id(entry.view.id))
                || self
                    .store
                    .object_revision(key_id(entry.view.id))
                    .map_err(|_| AppError::Authentication)?
                    != entry.key_revision
            {
                return Err(AppError::Authentication);
            }
        }
        Ok(entries)
    }
    pub fn retained_projects(&mut self) -> Result<Vec<RetainedProject>, AppError> {
        let result = self
            .retained_index()
            .map(|v| v.into_iter().map(|e| e.view).collect());
        self.project_data_result(result)
    }
    pub(crate) fn retained_review(
        &mut self,
        id: AppId,
        manifest: &AppManifest,
        publisher: [u8; 32],
        artifact: [u8; 32],
    ) -> Result<Option<u64>, AppError> {
        let result = (|| {
            let index = self.retained_index()?;
            let Some(old) = index.into_iter().find(|e| e.view.id == id) else {
                return Ok(None);
            };
            admit(old.view, manifest, publisher, artifact)?;
            if self.store.object_revision(key_id(id)).map_err(storage)? != old.key_revision {
                return Err(AppError::Authentication);
            }
            Ok(Some(old.view.version))
        })();
        self.project_data_result(result)
    }
    pub(crate) fn prepare_project_reinstallation(
        &mut self,
        review: &InstallReview,
        is_new: bool,
    ) -> Result<Reinstallation, AppError> {
        if !is_new {
            return Ok(Reinstallation::default());
        }
        let result = (|| {
            let mut index = self.retained_index()?;
            let Some(at) = index.iter().position(|e| e.view.id == review.id) else {
                if self.store.contains(key_id(review.id)) {
                    return Err(AppError::Authentication);
                }
                return Ok(Reinstallation::default());
            };
            let old = index[at];
            admit(
                old.view,
                &review.manifest,
                review.publisher,
                review.artifact,
            )?;
            let key = self.store.read(key_id(review.id)).map_err(storage)?;
            if key.revision != old.key_revision {
                return Err(AppError::Authentication);
            }
            self.checkpoint()?;
            self.vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .load_application_key(review.id, &key.bytes)?;
            index.remove(at);
            Ok(Reinstallation {
                key: Some(Zeroizing::new(key.bytes)),
                index: Some(encode(&index)),
            })
        })();
        self.project_data_result(result)
    }
    pub fn uninstall_project(
        &mut self,
        manager: &mut ApplicationManager,
        id: AppId,
        erase_data: bool,
        now: u64,
    ) -> Result<(), AppError> {
        let result = (|| {
            self.clock(now)?;
            self.key()?;
            if self.temporary_data() {
                return Err(AppError::Unsupported);
            }
            let record = manager.get(id).ok_or(AppError::NotFound)?.clone();
            if record.builtin || record.manifest.abi != PROJECT_ABI_VERSION {
                return Err(AppError::Denied);
            }
            let mut staged = Box::new(manager.clone());
            staged.uninstall(id, now)?;
            let mut index = self.retained_index()?;
            if index.iter().any(|e| e.view.id == id) {
                return Err(AppError::Authentication);
            }
            if !erase_data {
                if index.len() == CAPACITY {
                    return Err(AppError::Capacity);
                }
                index.push(Retained {
                    view: RetainedProject {
                        id,
                        publisher: record.publisher,
                        artifact: record.artifact,
                        version: record.manifest.version,
                        schema: record.manifest.data_schema,
                        bundle: record.manifest.bundle,
                        name: record.manifest.name,
                    },
                    key_revision: self.store.object_revision(key_id(id)).map_err(storage)?,
                });
            }
            let remove = if erase_data {
                let mut ids = self.project_data_objects(id);
                ids.extend(self.scoped_objects_for(id));
                for slot in 0..PRIVATE_SLOTS {
                    ids.push(private_id(id, slot));
                }
                ids.push(key_id(id));
                ids
            } else {
                Vec::new()
            };
            let notifications = self.prepare_notification_retirement(id)?;
            let clear = encode(&index);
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
            let mut tx = self.store.begin(64 * 1024).map_err(storage)?;
            tx.remove(package_id(id));
            tx.remove(record_id(id));
            for object in remove {
                tx.remove(object);
            }
            if let Some((object, cipher)) = notifications.as_ref() {
                tx.put(*object, cipher).map_err(storage)?;
            }
            let retained = index_id();
            let encrypted =
                Zeroizing::new(vault.encrypt_record(None, &retained.0, tx.revision(), &clear)?);
            check()?;
            tx.put(retained, &encrypted).map_err(storage)?;
            persist_index(&mut tx, vault, &staged, &self.publishers)?;
            check()?;
            tx.commit().map_err(storage)?;
            self.vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .forget_application(id);
            self.purge_guest_app(id);
            *manager = *staged;
            Ok(())
        })();
        self.project_data_result(result)
    }
    /// Explicit deletion after local removal; never generated by an update or a
    /// failed remount. App data, legacy slots and the retained key retire together.
    pub fn erase_retained_project_data(&mut self, id: AppId) -> Result<(), AppError> {
        let result = (|| {
            self.key()?;
            if self.temporary_data() {
                return Err(AppError::Unsupported);
            }
            let mut index = self.retained_index()?;
            let at = index
                .iter()
                .position(|e| e.view.id == id)
                .ok_or(AppError::NotFound)?;
            index.remove(at);
            let mut remove = self.project_data_objects(id);
            remove.extend(self.scoped_objects_for(id));
            for slot in 0..PRIVATE_SLOTS {
                remove.push(private_id(id, slot));
            }
            remove.push(key_id(id));
            let clear = encode(&index);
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
            let mut tx = self.store.begin(32 * 1024).map_err(storage)?;
            for object in remove {
                tx.remove(object);
            }
            let root = index_id();
            let encrypted =
                Zeroizing::new(vault.encrypt_record(None, &root.0, tx.revision(), &clear)?);
            check()?;
            tx.put(root, &encrypted).map_err(storage)?;
            check()?;
            tx.commit().map_err(storage)?;
            self.vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .forget_application(id);
            Ok(())
        })();
        self.project_data_result(result)
    }
}
