//! Scope is chosen by the trusted runtime, never by an application's request.
//! The local profile persists without an online account. Explicit temporary
//! records are encrypted in RAM: lock destroys keys but preserves ciphertext;
//! explicit session termination removes the entire ephemeral store.
use super::*;
use gen_storage::ObjectId;
use gen_system::account::{AccountId, DataScope, Feature, ProfileId, Session, VerifiedAccount};
const GUEST_OBJECTS: usize = 128;
struct GuestEntry {
    id: ObjectId,
    revision: u64,
    bytes: Vec<u8>,
}
#[derive(Default)]
pub(super) struct GuestRecords {
    temporary: bool,
    nonce: Option<[u8; 32]>,
    entries: Vec<GuestEntry>,
    revision: u64,
}
impl GuestRecords {
    fn nonce(&mut self) -> Result<[u8; 32], AppError> {
        if self.nonce.is_none() {
            let mut n = [0; 32];
            gen_crypto::random(&mut n)?;
            self.nonce = Some(n);
        }
        self.nonce.ok_or(AppError::Authentication)
    }
    pub fn write(
        &mut self,
        vault: &mut LocalVault,
        scope: [u8; 32],
        id: ObjectId,
        clear: &[u8],
    ) -> Result<(), AppError> {
        let index = self.entries.iter().position(|e| e.id == id);
        if index.is_none() && self.entries.len() >= GUEST_OBJECTS {
            return Err(AppError::Capacity);
        }
        self.revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        let bytes = vault.encrypt_scoped(&scope, &id.0, self.revision, clear)?;
        let entry = GuestEntry {
            id,
            revision: self.revision,
            bytes,
        };
        if let Some(i) = index {
            self.entries[i] = entry;
        } else {
            self.entries.push(entry);
        }
        Ok(())
    }
    pub fn read(
        &self,
        vault: &mut LocalVault,
        scope: [u8; 32],
        id: ObjectId,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or(AppError::NotFound)?;
        vault.decrypt_scoped(&scope, &id.0, entry.revision, &entry.bytes)
    }
    fn clear(&mut self) {
        self.entries.clear();
        self.nonce = None;
        self.revision = 0;
        self.temporary = false;
    }
}
fn binding_id() -> ObjectId {
    ObjectId(gen_crypto::digest(b"ogen.account.binding.v1"))
}
fn accounts_id() -> ObjectId {
    ObjectId(gen_crypto::digest(b"ogen.account.scopes.v1"))
}
fn scope_for(account: bool, identity: [u8; 32], owner: AppId) -> [u8; 32] {
    let mut material = [0; 80];
    material[..14].copy_from_slice(b"ogen.scope.v1\0");
    material[14] = u8::from(account);
    material[15..47].copy_from_slice(&identity);
    material[47..79].copy_from_slice(&owner.0);
    gen_crypto::digest(&material)
}
pub(super) fn scoped_object(scope: [u8; 32], slot: u32) -> ObjectId {
    let mut object = [0; 36];
    object[..32].copy_from_slice(&scope);
    object[32..].copy_from_slice(&slot.to_le_bytes());
    ObjectId(gen_crypto::digest(&object))
}
pub(super) fn local_scope(profile: ProfileId, owner: AppId) -> [u8; 32] {
    // A new domain leaves every historical guest/account derivation intact.
    let mut material = [0; 75];
    material[..27].copy_from_slice(b"ogen.local-data.scope.v2\0\0\0");
    material[27..43].copy_from_slice(&profile.0);
    material[43..].copy_from_slice(&owner.0);
    gen_crypto::digest(&material)
}
impl<D: BlockDevice> Runtime<D> {
    pub fn session(&self) -> Session {
        self.session
    }
    pub fn feature(&self, feature: Feature) -> bool {
        self.setup_complete
            && self.unlocked()
            && self
                .data_scope()
                .is_some_and(|scope| scope.permits(feature, false, false))
    }
    /// An unprovisioned runtime has no data scope. The value is public metadata;
    /// all data access still requires the unlocked vault and current instance.
    pub fn data_scope(&self) -> Option<DataScope> {
        let profile = ProfileId(self.header.as_ref()?.profile);
        Some(match self.session {
            Session::Account(id) => DataScope::Account(id),
            Session::Guest if self.guest.temporary => DataScope::Temporary,
            Session::Guest => DataScope::LocalPersistent(profile),
        })
    }
    pub(super) fn temporary_data(&self) -> bool {
        self.data_scope() == Some(DataScope::Temporary)
    }
    /// Trusted explicit choice. Revoke running instances before changing their
    /// data ownership. This choice is volatile and is not restored at reboot.
    pub fn begin_temporary_session(
        &mut self,
        manager: &mut ApplicationManager,
        now: u64,
    ) -> Result<(), AppError> {
        self.clock(now)?;
        self.key()?;
        manager.close_all(now)?;
        self.set_session(Session::Guest)?;
        self.guest.temporary = true;
        Ok(())
    }
    pub(super) fn private_scope(
        &mut self,
        owner: AppId,
        slot: u32,
    ) -> Result<([u8; 32], ObjectId), AppError> {
        if !self.setup_complete {
            return Err(AppError::Locked);
        }
        self.key()?;
        let scope = match self.data_scope().ok_or(AppError::Locked)? {
            DataScope::Temporary => scope_for(false, self.guest.nonce()?, owner),
            DataScope::Account(id) => scope_for(true, id.0, owner),
            DataScope::LocalPersistent(profile) => local_scope(profile, owner),
        };
        Ok((scope, scoped_object(scope, slot)))
    }
    /// Only a verified gateway response reaches this privileged API. There is
    /// intentionally no syscall or UI boolean which can authenticate an account.
    pub fn bind_account(
        &mut self,
        manager: &mut ApplicationManager,
        account: VerifiedAccount,
        now: u64,
    ) -> Result<(), AppError> {
        self.clock(now)?;
        manager.close_all(now)?;
        self.set_session(Session::Account(account.id))
    }
    pub fn sign_out(&mut self, manager: &mut ApplicationManager, now: u64) -> Result<(), AppError> {
        self.clock(now)?;
        manager.close_all(now)?;
        self.set_session(Session::Guest)
    }
    fn set_session(&mut self, session: Session) -> Result<(), AppError> {
        self.key()?;
        // Every caller has closed the old instances. Rotate even if the new
        // session returns to the same local profile or account identifier.
        self.execution_session = executable::next_session()?;
        self.telephony.clear();
        self.shared_document = None;
        self.notification_requests.clear();
        self.revoke_push_reception();
        self.conversations = None;
        self.assembled_sms = None;
        self.delivery = None;
        let mut clear = [0; 33];
        let mut accounts = self.accounts.clone();
        if let Session::Account(id) = session {
            if !accounts.contains(&id) {
                if accounts.len() == 32 {
                    return Err(AppError::Capacity);
                }
                accounts.push(id);
            }
            clear[0] = 1;
            clear[1..].copy_from_slice(&id.0);
        }
        let id = binding_id();
        let result = (|| {
            let mut tx = self.store.begin(4096).map_err(storage)?;
            let cipher = self
                .vault
                .as_ref()
                .ok_or(AppError::Locked)?
                .encrypt_record(None, &id.0, tx.revision(), &clear)?;
            tx.put(id, &cipher).map_err(storage)?;
            let account_bytes =
                Zeroizing::new(accounts.iter().flat_map(|a| a.0).collect::<Vec<_>>());
            let key = accounts_id();
            let cipher = self
                .vault
                .as_ref()
                .ok_or(AppError::Locked)?
                .encrypt_record(None, &key.0, tx.revision(), &account_bytes)?;
            tx.put(key, &cipher).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        self.guest.clear();
        // A failed durable logout cannot leave the old account active in RAM.
        self.session = if result.is_ok() {
            self.accounts = accounts;
            session
        } else {
            self.vault = None;
            Session::Guest
        };
        result
    }
    pub fn end_guest_session(&mut self) {
        self.telephony.clear();
        self.shared_document = None;
        self.notification_requests.clear();
        self.conversations = None;
        self.assembled_sms = None;
        self.delivery = None;
        self.guest.clear();
        // This API has no ApplicationManager with which to revoke instances.
        // Closing the vault prevents an old temporary instance from reading the
        // persistent local scope before the caller publishes its lock.
        self.vault = None;
    }
    pub(super) fn restore_account(&mut self, vault: &LocalVault) -> Result<(), AppError> {
        self.accounts.clear();
        let catalog = accounts_id();
        if self.store.contains(catalog) != self.store.contains(binding_id()) {
            return Err(AppError::Storage);
        }
        if self.store.contains(catalog) {
            let object = self.store.read(catalog).map_err(storage)?;
            let clear = vault.decrypt_record(None, &catalog.0, object.revision, &object.bytes)?;
            if clear.len() > 32 * 32 || !clear.len().is_multiple_of(32) {
                return Err(AppError::Storage);
            }
            for chunk in clear.chunks_exact(32) {
                let id = AccountId(chunk.try_into().map_err(|_| AppError::Storage)?);
                if self.accounts.contains(&id) {
                    return Err(AppError::Storage);
                }
                self.accounts.push(id);
            }
        }
        let id = binding_id();
        if !self.store.contains(id) {
            self.session = Session::Guest;
            return Ok(());
        }
        let object = self.store.read(id).map_err(storage)?;
        let clear = vault.decrypt_record(None, &id.0, object.revision, &object.bytes)?;
        if clear.len() != 33 || clear[0] > 1 {
            return Err(AppError::Storage);
        }
        self.session = if clear[0] == 0 {
            if clear[1..].iter().any(|b| *b != 0) {
                return Err(AppError::Storage);
            }
            Session::Guest
        } else {
            let account = AccountId(clear[1..].try_into().map_err(|_| AppError::Storage)?);
            if !self.accounts.contains(&account) {
                return Err(AppError::Storage);
            }
            Session::Account(account)
        };
        Ok(())
    }
    pub(super) fn scoped_objects_for(&self, owner: AppId) -> Vec<ObjectId> {
        let mut objects: Vec<ObjectId> = self
            .accounts
            .iter()
            .flat_map(|a| {
                let scope = scope_for(true, a.0, owner);
                (0..PRIVATE_SLOTS).map(move |slot| scoped_object(scope, slot))
            })
            .collect();
        if let Some(header) = &self.header {
            let scope = local_scope(ProfileId(header.profile), owner);
            objects.extend((0..PRIVATE_SLOTS).map(|slot| scoped_object(scope, slot)));
        }
        objects
    }
    pub(super) fn scoped_roots_for(&self, owner: AppId, slot: u32) -> Vec<ObjectId> {
        self.known_private_scopes(owner, slot)
            .into_iter()
            .map(|(_, root)| root)
            .collect()
    }
    pub(super) fn known_private_scopes(
        &self,
        owner: AppId,
        slot: u32,
    ) -> Vec<([u8; 32], ObjectId)> {
        let mut roots: Vec<_> = self
            .accounts
            .iter()
            .map(|a| {
                let scope = scope_for(true, a.0, owner);
                (scope, scoped_object(scope, slot))
            })
            .collect();
        if let Some(header) = &self.header {
            let scope = local_scope(ProfileId(header.profile), owner);
            roots.push((scope, scoped_object(scope, slot)));
        }
        roots
    }
    pub(super) fn purge_guest_app(&mut self, owner: AppId) {
        if let Some(nonce) = self.guest.nonce {
            let scope = scope_for(false, nonce, owner);
            let objects =
                core::array::from_fn::<_, 32, _>(|slot| scoped_object(scope, slot as u32));
            self.guest
                .entries
                .retain(|entry| !objects.contains(&entry.id));
        }
    }
}
