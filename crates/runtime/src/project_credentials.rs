//! Protected local credentials. Only a supervisor can prepare an authorization;
//! applications receive neither this owner nor a secret-bearing return value.
use super::*;
use alloc::string::{String, ToString};
use gen_app_contract::project_credentials::{Kind, Request, SECRET_BYTES, Scope, USERNAME_BYTES};
use gen_storage::{ObjectId, WritePlan};
use gen_studio::{Authentication, Connection, Id, Project, Transport};
use gen_system::account::DataScope;
pub const CAPACITY: usize = 32;
pub const SLOT: u32 = 0x5354_1002;
const INDEX_MAGIC: &[u8; 8] = b"OGCI\0\x01\0\0";
const MAGIC: &[u8; 8] = b"OGCR\0\x01\0\0";
#[derive(Clone, Copy, Eq, PartialEq)]
struct Entry {
    key: [u8; 32],
    project: [u8; 32],
    connection: u32,
    slot: u16,
}
type Index = [Option<Entry>; CAPACITY];
/// Not serializable, cloneable or constructible outside this owner. The public
/// request is a copy of metadata; changing it cannot change this authorization.
pub struct Authorization {
    request: Request,
    data_scope: DataScope,
    policy_revision: u64,
    index_revision: u64,
    position: usize,
    key: [u8; 32],
}
impl Authorization {
    pub fn request(&self) -> &Request {
        &self.request
    }
}
/// Deliberately no Clone/Debug/serialization. It is moved directly into the
/// connector driver and zeroized when the transport is built or discarded.
pub enum Resolved {
    Bearer {
        slot: u16,
        token: Zeroizing<String>,
    },
    Basic {
        slot: u16,
        username: Zeroizing<String>,
        password: Zeroizing<String>,
    },
}
fn transport(value: Transport) -> gen_app_contract::project_review::Transport {
    use gen_app_contract::project_review::Transport as T;
    match value {
        Transport::Http => T::Http,
        Transport::WebSocket => T::WebSocket,
        Transport::Mqtt311 => T::Mqtt311,
        Transport::Mqtt5 => T::Mqtt5,
        Transport::Tcp => T::Tcp,
        Transport::ModbusTcp => T::ModbusTcp,
    }
}
fn kind(connection: &Connection) -> Result<(Kind, u16), AppError> {
    if !connection.tls || connection.port == 0 || connection.id.0 == 0 {
        return Err(AppError::Denied);
    }
    match connection.authentication {
        Authentication::Basic(slot)
            if slot != 0
                && matches!(
                    connection.transport,
                    Transport::Http | Transport::WebSocket | Transport::Mqtt311 | Transport::Mqtt5
                ) =>
        {
            Ok((Kind::Basic, slot))
        }
        Authentication::Bearer(slot)
            if slot != 0
                && matches!(connection.transport, Transport::Http | Transport::WebSocket) =>
        {
            Ok((Kind::Bearer, slot))
        }
        _ => Err(AppError::Unsupported),
    }
}
fn key(scope: Scope) -> [u8; 32] {
    identity_key(scope.project, scope.connection, scope.slot)
}
fn identity_key(project: [u8; 32], connection: u32, slot: u16) -> [u8; 32] {
    let mut bytes = [0; 70];
    bytes[..32].copy_from_slice(b"ogen.project.credentials.key.v1\0");
    bytes[32..64].copy_from_slice(&project);
    bytes[64..68].copy_from_slice(&connection.to_le_bytes());
    bytes[68..70].copy_from_slice(&slot.to_le_bytes());
    gen_crypto::digest(&bytes)
}
fn object(root: ObjectId, index: usize) -> ObjectId {
    let mut bytes = [0; 68];
    bytes[..32].copy_from_slice(b"ogen.project.credentials.obj.v1\0");
    bytes[32..64].copy_from_slice(&root.0);
    bytes[64..].copy_from_slice(&(index as u32).to_le_bytes());
    ObjectId(gen_crypto::digest(&bytes))
}
fn index_encode(index: &Index) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(8 + CAPACITY * 71));
    bytes.extend_from_slice(INDEX_MAGIC);
    for item in index {
        bytes.push(u8::from(item.is_some()));
        if let Some(item) = item {
            bytes.extend_from_slice(&item.key);
            bytes.extend_from_slice(&item.project);
            bytes.extend_from_slice(&item.connection.to_le_bytes());
            bytes.extend_from_slice(&item.slot.to_le_bytes());
        } else {
            bytes.extend_from_slice(&[0; 70]);
        }
    }
    bytes
}
fn index_decode(bytes: &[u8]) -> Result<Index, AppError> {
    if bytes.len() != 8 + CAPACITY * 71 || !bytes.starts_with(INDEX_MAGIC) {
        return Err(AppError::Authentication);
    }
    let mut out = [None; CAPACITY];
    for (i, item) in bytes[8..].chunks_exact(71).enumerate() {
        if item[0] == 0 && item[1..].iter().all(|b| *b == 0) {
            continue;
        }
        let entry = Entry {
            key: item[1..33]
                .try_into()
                .map_err(|_| AppError::Authentication)?,
            project: item[33..65]
                .try_into()
                .map_err(|_| AppError::Authentication)?,
            connection: u32::from_le_bytes(
                item[65..69]
                    .try_into()
                    .map_err(|_| AppError::Authentication)?,
            ),
            slot: u16::from_le_bytes(
                item[69..71]
                    .try_into()
                    .map_err(|_| AppError::Authentication)?,
            ),
        };
        if item[0] != 1
            || entry.key == [0; 32]
            || entry.project == [0; 32]
            || entry.connection == 0
            || entry.slot == 0
            || entry.key != identity_key(entry.project, entry.connection, entry.slot)
            || out[..i]
                .iter()
                .flatten()
                .any(|old: &Entry| old.key == entry.key)
        {
            return Err(AppError::Authentication);
        }
        out[i] = Some(entry);
    }
    Ok(out)
}
fn secret_admits(kind: Kind, username: &[u8], secret: &[u8]) -> Result<(), AppError> {
    gen_app_contract::project_credentials::validate_input(kind, username, secret)
}
fn encode(request: &Request, username: &[u8], secret: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(
        96 + request.host.as_str().len() + username.len() + secret.len(),
    ));
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&key(request.scope));
    bytes.extend_from_slice(&request.scope.revision.to_le_bytes());
    bytes.push(match request.kind {
        Kind::Bearer => 1,
        Kind::Basic => 2,
    });
    bytes.push(match request.transport {
        gen_app_contract::project_review::Transport::Http => 1,
        gen_app_contract::project_review::Transport::WebSocket => 2,
        gen_app_contract::project_review::Transport::Mqtt311 => 3,
        gen_app_contract::project_review::Transport::Mqtt5 => 4,
        _ => 0,
    });
    bytes.extend_from_slice(&request.port.to_le_bytes());
    bytes.extend_from_slice(&(request.host.as_str().len() as u16).to_le_bytes());
    bytes.extend_from_slice(&(username.len() as u16).to_le_bytes());
    bytes.extend_from_slice(&(secret.len() as u16).to_le_bytes());
    bytes.extend_from_slice(request.host.as_str().as_bytes());
    bytes.extend_from_slice(username);
    bytes.extend_from_slice(secret);
    bytes
}
fn decode(request: &Request, bytes: &[u8]) -> Result<Resolved, AppError> {
    if bytes.len() < 58 || !bytes.starts_with(MAGIC) {
        return Err(AppError::Authentication);
    }
    let u16at = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let h = u16at(52);
    let u = u16at(54);
    let s = u16at(56);
    if h > 253 || u > USERNAME_BYTES || s > SECRET_BYTES || bytes.len() != 58 + h + u + s {
        return Err(AppError::Authentication);
    }
    // Metadata equality is checked against the canonical encoder rather than a
    // second ambiguous serializer. Only the two secret slices remain variable.
    let username = &bytes[58 + h..58 + h + u];
    let secret = &bytes[58 + h + u..];
    let created = u64::from_le_bytes(
        bytes[40..48]
            .try_into()
            .map_err(|_| AppError::Authentication)?,
    );
    if created == 0 || created > request.scope.revision {
        return Err(AppError::Denied);
    }
    let mut stored = request.clone();
    stored.scope.revision = created;
    let expected = encode(&stored, username, secret);
    if bytes != expected.as_slice() {
        return Err(AppError::Denied);
    }
    secret_admits(request.kind, username, secret).map_err(|_| AppError::Authentication)?;

    let string = |b: &[u8]| -> Result<Zeroizing<String>, AppError> {
        Ok(Zeroizing::new(
            core::str::from_utf8(b)
                .map_err(|_| AppError::Authentication)?
                .to_string(),
        ))
    };
    Ok(match request.kind {
        Kind::Bearer => Resolved::Bearer {
            slot: request.scope.slot,
            token: string(secret)?,
        },
        Kind::Basic => Resolved::Basic {
            slot: request.scope.slot,
            username: string(username)?,
            password: string(secret)?,
        },
    })
}
impl<D: BlockDevice> Runtime<D> {
    fn credential_result<T>(&mut self, result: Result<T, AppError>) -> Result<T, AppError> {
        if matches!(result, Err(AppError::Storage | AppError::Authentication)) {
            self.invalidate_private_state();
        }
        result
    }
    fn credential_identity(
        &mut self,
        manager: &ApplicationManager,
        scope: Scope,
        current_epoch: u64,
    ) -> Result<(), AppError> {
        scope.validate()?;
        if current_epoch != scope.epoch
            || self.caller(manager, scope.instance)? != scope.application
        {
            return Err(AppError::Denied);
        }
        if self.temporary_data() {
            return Err(AppError::Unsupported);
        }
        self.checkpoint()
    }
    fn credential_index(
        &mut self,
        scope: &[u8; 32],
        root: ObjectId,
    ) -> Result<(Index, u64), AppError> {
        if !self.store.contains(root) {
            return Ok(([None; CAPACITY], 0));
        }
        let data = self.store.read(root).map_err(storage)?;
        self.checkpoint()?;
        let clear = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .decrypt_scoped(scope, &root.0, data.revision, &data.bytes)?;
        Ok((index_decode(&clear)?, data.revision))
    }
    fn credential_request(
        &mut self,
        manager: &ApplicationManager,
        scope: Scope,
        connection: &Connection,
        current_epoch: u64,
        token: u64,
    ) -> Result<Authorization, AppError> {
        self.credential_identity(manager, scope, current_epoch)?;
        let (kind, slot) = kind(connection)?;
        if scope.connection != connection.id.0 || scope.slot != slot {
            return Err(AppError::Denied);
        }
        let (crypto, root) = self.private_scope(scope.application, SLOT)?;
        let (index, index_revision) = self.credential_index(&crypto, root)?;
        let key = key(scope);
        let position = index
            .iter()
            .position(|k| k.is_some_and(|k| k.key == key))
            .or_else(|| index.iter().position(Option::is_none))
            .ok_or(AppError::Capacity)?;
        let record = object(root, position);
        let stored_revision = if index[position].is_some() {
            self.store.object_revision(record).map_err(storage)?
        } else {
            if self.store.contains(record) {
                return Err(AppError::Authentication);
            }
            0
        };
        let request = Request {
            token,
            scope,
            kind,
            host: connection.host,
            port: connection.port,
            transport: transport(connection.transport),
            stored_revision,
        };
        request.validate()?;
        Ok(Authorization {
            request,
            data_scope: self.data_scope().ok_or(AppError::Locked)?,
            policy_revision: manager.policy().privacy_revision(),
            index_revision,
            position,
            key,
        })
    }
    /// The trusted owner supplies a Project loaded from the encrypted authoring
    /// store (Studio) or from a verified installed Program, outside paint.
    pub fn prepare_project_credential(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        project: &Project,
        connection: Id,
        epoch: u64,
        token: u64,
    ) -> Result<Authorization, AppError> {
        let result = (|| {
            gen_studio::validate::project(project).map_err(|_| AppError::Invalid)?;
            let owner = self.caller(manager, instance)?;
            if owner != AppId::Studio {
                let record = manager.get(owner).ok_or(AppError::NotFound)?;
                if record.builtin
                    || record.manifest.abi != PROJECT_ABI_VERSION
                    || record.manifest.bundle != project.bundle
                    || record.manifest.version != project.version
                    || gen_package::application_id(record.publisher, project.bundle.as_str())
                        != owner
                {
                    return Err(AppError::Denied);
                }
            }
            let connection = project
                .connections
                .iter()
                .find(|c| c.id == connection)
                .ok_or(AppError::NotFound)?;
            let (_, slot) = kind(connection)?;
            self.credential_request(
                manager,
                Scope {
                    application: owner,
                    instance,
                    epoch,
                    project: project.id,
                    revision: project.revision,
                    connection: connection.id.0,
                    slot,
                },
                connection,
                epoch,
                token,
            )
        })();
        self.credential_result(result)
    }
    fn credential_current(
        &mut self,
        manager: &ApplicationManager,
        authorization: &Authorization,
        project: &Project,
        current_epoch: u64,
    ) -> Result<([u8; 32], ObjectId, Index), AppError> {
        let request = &authorization.request;
        self.credential_identity(manager, request.scope, current_epoch)?;
        if self.data_scope() != Some(authorization.data_scope)
            || manager.policy().privacy_revision() != authorization.policy_revision
            || project.id != request.scope.project
            || project.revision != request.scope.revision
        {
            return Err(AppError::Denied);
        }
        let connection = project
            .connections
            .iter()
            .find(|c| c.id.0 == request.scope.connection)
            .ok_or(AppError::Denied)?;
        let (kind, slot) = kind(connection)?;
        if kind != request.kind
            || slot != request.scope.slot
            || connection.host != request.host
            || connection.port != request.port
            || transport(connection.transport) != request.transport
        {
            return Err(AppError::Denied);
        }
        let (crypto, root) = self.private_scope(request.scope.application, SLOT)?;
        let (index, revision) = self.credential_index(&crypto, root)?;
        if revision != authorization.index_revision
            || index[authorization.position].is_some_and(|k| k.key != authorization.key)
        {
            return Err(AppError::Busy);
        }
        let object = object(root, authorization.position);
        let revision = if self.store.contains(object) {
            self.store.object_revision(object).map_err(storage)?
        } else {
            0
        };
        if revision != request.stored_revision {
            return Err(AppError::Busy);
        }
        Ok((crypto, root, index))
    }
    pub fn save_project_credential(
        &mut self,
        manager: &ApplicationManager,
        authorization: &Authorization,
        project: &Project,
        current_epoch: u64,
        username: &[u8],
        secret: &[u8],
    ) -> Result<(), AppError> {
        let result = (|| {
            secret_admits(authorization.request.kind, username, secret)?;
            let (scope, root, mut index) =
                self.credential_current(manager, authorization, project, current_epoch)?;
            let object = object(root, authorization.position);
            index[authorization.position] = Some(Entry {
                key: authorization.key,
                project: authorization.request.scope.project,
                connection: authorization.request.scope.connection,
                slot: authorization.request.scope.slot,
            });
            let clear = encode(&authorization.request, username, secret);
            let index = index_encode(&index);
            let maximum = self
                .vault
                .as_ref()
                .ok_or(AppError::Locked)?
                .record_ciphertext_limit()?;
            let mut plan = WritePlan::new();
            plan.reserve(root, maximum).map_err(storage)?;
            plan.reserve(object, maximum).map_err(storage)?;
            let check = self.operation_probe;
            if check.is_some_and(|check| !check()) {
                return Err(AppError::Denied);
            }
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
            let encrypted =
                Zeroizing::new(vault.encrypt_scoped(&scope, &object.0, tx.revision(), &clear)?);
            tx.put(object, &encrypted).map_err(storage)?;
            let encrypted =
                Zeroizing::new(vault.encrypt_scoped(&scope, &root.0, tx.revision(), &index)?);
            tx.put(root, &encrypted).map_err(storage)?;
            if check.is_some_and(|check| !check()) {
                return Err(AppError::Denied);
            }
            tx.commit().map_err(storage)
        })();
        self.credential_result(result)
    }
    pub fn delete_project_credential(
        &mut self,
        manager: &ApplicationManager,
        authorization: &Authorization,
        project: &Project,
        current_epoch: u64,
    ) -> Result<(), AppError> {
        let result = (|| {
            if authorization.request.stored_revision == 0 {
                return Err(AppError::NotFound);
            }
            let (scope, root, mut index) =
                self.credential_current(manager, authorization, project, current_epoch)?;
            let object = object(root, authorization.position);
            index[authorization.position] = None;
            let clear = index_encode(&index);
            let maximum = self
                .vault
                .as_ref()
                .ok_or(AppError::Locked)?
                .record_ciphertext_limit()?;
            let mut plan = WritePlan::new();
            plan.reserve(root, maximum).map_err(storage)?;
            let check = self.operation_probe;
            if check.is_some_and(|check| !check()) {
                return Err(AppError::Denied);
            }
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            let encrypted = Zeroizing::new(
                self.vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .encrypt_scoped(&scope, &root.0, tx.revision(), &clear)?,
            );
            tx.put(root, &encrypted).map_err(storage)?;
            tx.remove(object);
            if check.is_some_and(|check| !check()) {
                return Err(AppError::Denied);
            }
            tx.commit().map_err(storage)
        })();
        self.credential_result(result)
    }
    /// Used only by the scoped background connector owner after its exact
    /// session/project and Internet admission. No application ABI exposes this.
    pub fn resolve_project_credential(
        &mut self,
        manager: &ApplicationManager,
        scope: Scope,
        connection: &Connection,
        current_epoch: u64,
    ) -> Result<Resolved, AppError> {
        let result = (|| {
            let authorization =
                self.credential_request(manager, scope, connection, current_epoch, 1)?;
            if authorization.request.stored_revision == 0 {
                return Err(AppError::NotFound);
            }
            let (crypto, root) = self.private_scope(scope.application, SLOT)?;
            let object = object(root, authorization.position);
            let data = self.store.read(object).map_err(storage)?;
            self.checkpoint()?;
            let clear = self
                .vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .decrypt_scoped(&crypto, &object.0, data.revision, &data.bytes)?;
            let resolved = decode(&authorization.request, &clear)?;
            self.checkpoint()?;
            Ok(resolved)
        })();
        self.credential_result(result)
    }
    pub(crate) fn prepare_credential_prune(
        &mut self,
        owner: AppId,
        project: [u8; 32],
        connections: Option<&[Connection]>,
    ) -> Result<Option<Prune>, AppError> {
        let (scope, root) = self.private_scope(owner, SLOT)?;
        let (mut index, revision) = self.credential_index(&scope, root)?;
        if revision == 0 {
            return Ok(None);
        }
        let mut remove = Vec::new();
        for (position, entry) in index.iter_mut().enumerate() {
            if entry.is_some_and(|entry| {
                entry.project == project
                    && connections.is_none_or(|connections| {
                        !connections.iter().any(|connection| {
                            connection.id.0 == entry.connection
                                && kind(connection).is_ok_and(|(_, slot)| slot == entry.slot)
                        })
                    })
            }) {
                remove.push(object(root, position));
                *entry = None;
            }
        }
        if remove.is_empty() {
            return Ok(None);
        }
        Ok(Some(Prune {
            scope,
            root,
            clear: index_encode(&index),
            remove,
        }))
    }
    /// Registry installation is global to the profile. Remove credentials made
    /// unreachable by the newly verified Program in every known data scope,
    /// atomically with that package update, rather than leaving quota orphans.
    pub(crate) fn prepare_installed_credential_prune(
        &mut self,
        owner: AppId,
        project: Option<&Project>,
    ) -> Result<Vec<Prune>, AppError> {
        let result = (|| {
            self.key()?;
            let mut prunes = Vec::new();
            for (scope, root) in self.known_private_scopes(owner, SLOT) {
                let (mut index, revision) = self.credential_index(&scope, root)?;
                if revision == 0 {
                    continue;
                }
                let mut remove = Vec::new();
                for (position, entry) in index.iter_mut().enumerate() {
                    if entry.is_some_and(|entry| {
                        project.is_none_or(|project| {
                            entry.project != project.id
                                || !project.connections.iter().any(|connection| {
                                    connection.id.0 == entry.connection
                                        && kind(connection)
                                            .is_ok_and(|(_, slot)| slot == entry.slot)
                                })
                        })
                    }) {
                        remove.push(object(root, position));
                        *entry = None;
                    }
                }
                if !remove.is_empty() {
                    prunes.push(Prune {
                        scope,
                        root,
                        clear: index_encode(&index),
                        remove,
                    });
                }
            }
            self.checkpoint()?;
            Ok(prunes)
        })();
        self.credential_result(result)
    }
    pub(super) fn project_credential_objects(&self, owner: AppId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        for root in self.scoped_roots_for(owner, SLOT) {
            if self.store.contains(root) {
                out.push(root);
            }
            for i in 0..CAPACITY {
                let object = object(root, i);
                if self.store.contains(object) {
                    out.push(object);
                }
            }
        }
        out
    }
}

pub(crate) struct Prune {
    pub scope: [u8; 32],
    pub root: ObjectId,
    pub clear: Zeroizing<Vec<u8>>,
    pub remove: Vec<ObjectId>,
}
