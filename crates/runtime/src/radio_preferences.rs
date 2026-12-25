//! Account-scoped radio preferences. Stable SIM identities, never current modem
//! slots or epochs, select defaults. Bond keys share the encrypted vault scope.
use super::*;
use gen_app_contract::connectivity::DefaultService;
use gen_hal::connectivity::BluetoothBond;

pub const MAX_BONDS: usize = 16;
pub const MAX_ENCODED: usize = 4096;
const OWNER: AppId = {
    let mut id = [0; 32];
    id[31] = 250;
    AppId(id)
};
const MAGIC: &[u8; 6] = b"OGRP\x01\0";

pub struct RadioPreferences {
    defaults: [[u8; 32]; 3],
    bonds: [Option<BluetoothBond>; MAX_BONDS],
}
impl Default for RadioPreferences {
    fn default() -> Self {
        Self {
            defaults: [[0; 32]; 3],
            bonds: core::array::from_fn(|_| None),
        }
    }
}
impl Drop for RadioPreferences {
    fn drop(&mut self) {
        self.defaults.zeroize();
    }
}
fn index(kind: DefaultService) -> usize {
    match kind {
        DefaultService::Voice => 0,
        DefaultService::Sms => 1,
        DefaultService::Data => 2,
    }
}
impl RadioPreferences {
    pub fn default_sim(&self, kind: DefaultService) -> Option<&[u8; 32]> {
        let id = &self.defaults[index(kind)];
        (id != &[0; 32]).then_some(id)
    }
    pub fn set_default(
        &mut self,
        kind: DefaultService,
        identity: Option<[u8; 32]>,
    ) -> Result<(), AppError> {
        if identity == Some([0; 32]) {
            return Err(AppError::Invalid);
        }
        self.defaults[index(kind)] = identity.unwrap_or([0; 32]);
        Ok(())
    }
    pub fn bonds(&self) -> impl Iterator<Item = &BluetoothBond> {
        self.bonds.iter().flatten()
    }
    pub fn take_bonds(&mut self) -> [Option<BluetoothBond>; MAX_BONDS] {
        core::mem::replace(&mut self.bonds, core::array::from_fn(|_| None))
    }
    pub fn save_bond(&mut self, bond: BluetoothBond) -> Result<(), AppError> {
        let slot = self
            .bonds
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.identity() == bond.identity()))
            .or_else(|| self.bonds.iter().position(Option::is_none))
            .ok_or(AppError::Capacity)?;
        self.bonds[slot] = Some(bond);
        Ok(())
    }
    pub fn forget_bond(&mut self, identity: &[u8; 32]) -> Result<(), AppError> {
        let slot = self
            .bonds
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.identity() == identity))
            .ok_or(AppError::NotFound)?;
        self.bonds[slot] = None;
        Ok(())
    }
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_ENCODED));
        bytes.extend_from_slice(MAGIC);
        for id in self.defaults {
            bytes.extend_from_slice(&id);
        }
        bytes.push(self.bonds().count() as u8);
        for bond in self.bonds() {
            bytes.extend_from_slice(bond.identity());
            bytes.push(bond.name().len() as u8);
            bytes.extend_from_slice(bond.name().as_bytes());
            bytes.push(bond.material().len() as u8);
            bytes.extend_from_slice(bond.material());
        }
        if bytes.len() > MAX_ENCODED {
            return Err(AppError::Capacity);
        }
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() > MAX_ENCODED {
            return Err(AppError::Capacity);
        }
        let mut r = Reader(bytes);
        if r.take(6)? != MAGIC {
            return Err(AppError::Invalid);
        }
        let mut prefs = Self::default();
        for id in &mut prefs.defaults {
            *id = r.take(32)?.try_into().map_err(|_| AppError::Invalid)?;
        }
        let count = usize::from(r.byte()?);
        if count > MAX_BONDS {
            return Err(AppError::Capacity);
        }
        for slot in 0..count {
            let id = r.take(32)?.try_into().map_err(|_| AppError::Invalid)?;
            if prefs.bonds().any(|b| b.identity() == &id) {
                return Err(AppError::Invalid);
            }
            let len = usize::from(r.byte()?);
            let name = core::str::from_utf8(r.take(len)?).map_err(|_| AppError::Invalid)?;
            let len = usize::from(r.byte()?);
            let material = r.take(len)?;
            prefs.bonds[slot] =
                Some(BluetoothBond::new(id, name, material).map_err(|_| AppError::Invalid)?);
        }
        if !r.0.is_empty() {
            return Err(AppError::Invalid);
        }
        Ok(prefs)
    }
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], AppError> {
        if n > self.0.len() {
            return Err(AppError::Invalid);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn byte(&mut self) -> Result<u8, AppError> {
        Ok(self.take(1)?[0])
    }
}
impl<D: BlockDevice> Runtime<D> {
    pub fn load_radio_preferences(&mut self) -> Result<RadioPreferences, AppError> {
        self.checkpoint()?;
        let (scope, id) = self.private_scope(OWNER, 0)?;
        let result = if self.temporary_data() {
            self.guest
                .read(self.vault.as_mut().ok_or(AppError::Locked)?, scope, id)
        } else {
            match self.store.read(id).map_err(storage) {
                Ok(record) => self.vault.as_mut().ok_or(AppError::Locked)?.decrypt_scoped(
                    &scope,
                    &id.0,
                    record.revision,
                    &record.bytes,
                ),
                Err(e) => Err(e),
            }
        };
        let prefs = match result {
            Ok(bytes) => RadioPreferences::decode(&bytes)?,
            Err(AppError::NotFound) => RadioPreferences::default(),
            Err(e) => return Err(e),
        };
        self.checkpoint()?;
        Ok(prefs)
    }
    pub fn save_radio_default(
        &mut self,
        kind: DefaultService,
        identity: Option<[u8; 32]>,
    ) -> Result<(), AppError> {
        let mut prefs = self.load_radio_preferences()?;
        prefs.set_default(kind, identity)?;
        self.persist_radio_preferences(&prefs)
    }
    pub fn save_bluetooth_bond(&mut self, bond: BluetoothBond) -> Result<(), AppError> {
        let mut prefs = self.load_radio_preferences()?;
        prefs.save_bond(bond)?;
        self.persist_radio_preferences(&prefs)
    }
    pub fn forget_bluetooth_bond(&mut self, identity: &[u8; 32]) -> Result<(), AppError> {
        let mut prefs = self.load_radio_preferences()?;
        prefs.forget_bond(identity)?;
        self.persist_radio_preferences(&prefs)
    }
    fn persist_radio_preferences(&mut self, prefs: &RadioPreferences) -> Result<(), AppError> {
        let (scope, id) = self.private_scope(OWNER, 0)?;
        let clear = prefs.encode()?;
        if self.temporary_data() {
            return self.guest.write(
                self.vault.as_mut().ok_or(AppError::Locked)?,
                scope,
                id,
                &clear,
            );
        }
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &id.0, revision, &clear)?;
        self.checkpoint()?;
        let mut plan = gen_storage::WritePlan::new();
        plan.reserve(id, cipher.len()).map_err(storage)?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            tx.put(id, &cipher).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result
    }
}
