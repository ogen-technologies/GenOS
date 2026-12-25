//! Privileged encrypted Wi-Fi profiles. Credentials never enter UI projections
//! or the application PRIVATE_READ ABI; the reserved owner is not installable.
use super::*;
use gen_hal::connectivity::{
    Ssid, WifiCredential, WifiSecurity,
    wifi::{Ipv4Config, MAX_PROFILES, ProfileId, SavedProfile},
};

pub const MAX_ENCODED: usize = 8192;
const OWNER: AppId = {
    let mut bytes = [0; 32];
    bytes[31] = 252;
    AppId(bytes)
};
const MAGIC: &[u8; 6] = b"OGWP\x01\0";
const _: () = assert!(MAX_ENCODED < gen_crypto::MAX_RECORD);

/// Erased on destruction. Deliberately no Clone/Debug implementation.
pub enum WifiSecret {
    None,
    Passphrase(Zeroizing<Vec<u8>>),
    Psk(Zeroizing<[u8; 32]>),
    EnterpriseIdentity(u64),
}
impl WifiSecret {
    pub fn credential(&self) -> WifiCredential<'_> {
        match self {
            Self::None => WifiCredential::None,
            Self::Passphrase(bytes) => WifiCredential::Passphrase(bytes),
            Self::Psk(bytes) => WifiCredential::Psk(bytes),
            Self::EnterpriseIdentity(id) => WifiCredential::EnterpriseIdentity(*id),
        }
    }
}
struct Entry {
    profile: SavedProfile,
    secret: WifiSecret,
}
pub struct WifiProfiles {
    entries: [Option<Entry>; MAX_PROFILES],
    next_id: u64,
}
impl Default for WifiProfiles {
    fn default() -> Self {
        Self {
            entries: core::array::from_fn(|_| None),
            next_id: 1,
        }
    }
}
impl WifiProfiles {
    pub fn profiles(&self) -> [Option<SavedProfile>; MAX_PROFILES] {
        core::array::from_fn(|i| self.entries[i].as_ref().map(|entry| entry.profile))
    }
    pub fn next_id(&self) -> Result<ProfileId, AppError> {
        if self.next_id == u64::MAX {
            return Err(AppError::Capacity);
        }
        Ok(ProfileId(self.next_id))
    }
    pub fn profile(&self, id: ProfileId) -> Result<SavedProfile, AppError> {
        self.entries
            .iter()
            .flatten()
            .find(|entry| entry.profile.id == id)
            .map(|entry| entry.profile)
            .ok_or(AppError::NotFound)
    }
    /// Borrow only while synchronously submitting to the trusted adapter.
    /// The adapter must own and wipe any handshake copy it retains.
    pub fn credential(&self, id: ProfileId) -> Result<WifiCredential<'_>, AppError> {
        self.entries
            .iter()
            .flatten()
            .find(|entry| entry.profile.id == id)
            .map(|entry| entry.secret.credential())
            .ok_or(AppError::NotFound)
    }
    pub fn upsert(&mut self, profile: SavedProfile, secret: WifiSecret) -> Result<(), AppError> {
        validate(profile, &secret)?;
        let previous = self.entries.iter().position(|entry| {
            entry
                .as_ref()
                .is_some_and(|entry| entry.profile.id == profile.id)
        });
        let slot = previous
            .or_else(|| self.entries.iter().position(Option::is_none))
            .ok_or(AppError::Capacity)?;
        let next_id = if previous.is_none() {
            if profile.id.0 != self.next_id {
                return Err(AppError::Invalid);
            }
            self.next_id.checked_add(1).ok_or(AppError::Capacity)?
        } else {
            self.next_id
        };
        self.entries[slot] = Some(Entry { profile, secret });
        self.next_id = next_id;
        Ok(())
    }
    pub fn forget(&mut self, id: ProfileId) -> Result<(), AppError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.as_ref().is_some_and(|entry| entry.profile.id == id))
            .ok_or(AppError::NotFound)?;
        *entry = None;
        Ok(())
    }
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_ENCODED));
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&self.next_id.to_le_bytes());
        bytes.push(self.entries.iter().flatten().count() as u8);
        for entry in self.entries.iter().flatten() {
            let profile = entry.profile;
            validate(profile, &entry.secret)?;
            bytes.extend_from_slice(&profile.id.0.to_le_bytes());
            bytes.push(profile.ssid.as_bytes().len() as u8);
            bytes.extend_from_slice(profile.ssid.as_bytes());
            bytes.push(match profile.security {
                WifiSecurity::Open => 0,
                WifiSecurity::Wpa2Personal => 1,
                WifiSecurity::Wpa3Personal => 2,
                WifiSecurity::EnterpriseTls => 3,
            });
            bytes.push(u8::from(profile.hidden) | (u8::from(profile.auto_connect) << 1));
            bytes.push(profile.priority as u8);
            match profile.ipv4 {
                Ipv4Config::Automatic => bytes.push(0),
                Ipv4Config::Static {
                    address,
                    prefix,
                    gateway,
                    dns,
                } => {
                    bytes.push(1);
                    bytes.extend_from_slice(&address);
                    bytes.push(prefix);
                    bytes.push(u8::from(gateway.is_some()));
                    bytes.extend_from_slice(&gateway.unwrap_or([0; 4]));
                    for server in dns {
                        bytes.extend_from_slice(&server);
                    }
                }
            }
            match &entry.secret {
                WifiSecret::None => bytes.push(0),
                WifiSecret::Passphrase(value) => {
                    bytes.push(1);
                    bytes.push(value.len() as u8);
                    bytes.extend_from_slice(value);
                }
                WifiSecret::Psk(value) => {
                    bytes.push(2);
                    bytes.extend_from_slice(value.as_ref());
                }
                WifiSecret::EnterpriseIdentity(id) => {
                    bytes.push(3);
                    bytes.extend_from_slice(&id.to_le_bytes());
                }
            }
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
        let mut reader = Reader(bytes);
        if reader.take(6)? != MAGIC {
            return Err(AppError::Invalid);
        }
        let next_id = reader.u64()?;
        let count = reader.byte()? as usize;
        if next_id == 0 || count > MAX_PROFILES {
            return Err(AppError::Invalid);
        }
        let mut profiles = Self {
            next_id,
            ..Self::default()
        };
        for slot in 0..count {
            let id = ProfileId(reader.u64()?);
            let length = reader.byte()? as usize;
            let ssid = Ssid::new(reader.take(length)?).map_err(|_| AppError::Invalid)?;
            let security = match reader.byte()? {
                0 => WifiSecurity::Open,
                1 => WifiSecurity::Wpa2Personal,
                2 => WifiSecurity::Wpa3Personal,
                3 => WifiSecurity::EnterpriseTls,
                _ => return Err(AppError::Invalid),
            };
            let flags = reader.byte()?;
            if flags > 3 {
                return Err(AppError::Invalid);
            }
            let priority = reader.byte()? as i8;
            let ipv4 = match reader.byte()? {
                0 => Ipv4Config::Automatic,
                1 => {
                    let address = reader.array()?;
                    let prefix = reader.byte()?;
                    let has_gateway = reader.byte()?;
                    let gateway_bytes = reader.array()?;
                    let gateway = match has_gateway {
                        0 if gateway_bytes == [0; 4] => None,
                        1 => Some(gateway_bytes),
                        _ => return Err(AppError::Invalid),
                    };
                    Ipv4Config::Static {
                        address,
                        prefix,
                        gateway,
                        dns: [reader.array()?, reader.array()?],
                    }
                }
                _ => return Err(AppError::Invalid),
            };
            let secret = match reader.byte()? {
                0 => WifiSecret::None,
                1 => {
                    let length = reader.byte()? as usize;
                    if length > 63 {
                        return Err(AppError::Invalid);
                    }
                    WifiSecret::Passphrase(Zeroizing::new(reader.take(length)?.to_vec()))
                }
                2 => WifiSecret::Psk(Zeroizing::new(reader.array()?)),
                3 => WifiSecret::EnterpriseIdentity(reader.u64()?),
                _ => return Err(AppError::Invalid),
            };
            let profile = SavedProfile {
                id,
                ssid,
                security,
                hidden: flags & 1 != 0,
                auto_connect: flags & 2 != 0,
                priority,
                credential_id: (security != WifiSecurity::Open).then_some(id.0),
                ipv4,
            };
            validate(profile, &secret)?;
            if id.0 >= next_id
                || profiles
                    .entries
                    .iter()
                    .flatten()
                    .any(|entry| entry.profile.id == id)
            {
                return Err(AppError::Invalid);
            }
            profiles.entries[slot] = Some(Entry { profile, secret });
        }
        if !reader.0.is_empty() {
            return Err(AppError::Invalid);
        }
        Ok(profiles)
    }
}
fn validate(profile: SavedProfile, secret: &WifiSecret) -> Result<(), AppError> {
    profile.validate().map_err(|_| AppError::Invalid)?;
    if profile.credential_id.is_some_and(|id| id != profile.id.0) {
        return Err(AppError::Invalid);
    }
    secret
        .credential()
        .validate_for(profile.security)
        .map_err(|_| AppError::Invalid)
}
struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take(&mut self, length: usize) -> Result<&[u8], AppError> {
        if length > self.0.len() {
            return Err(AppError::Invalid);
        }
        let (out, rest) = self.0.split_at(length);
        self.0 = rest;
        Ok(out)
    }
    fn byte(&mut self) -> Result<u8, AppError> {
        Ok(self.take(1)?[0])
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], AppError> {
        self.take(N)?.try_into().map_err(|_| AppError::Invalid)
    }
    fn u64(&mut self) -> Result<u64, AppError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
}

impl<D: BlockDevice> Runtime<D> {
    pub fn load_wifi_profiles(&mut self) -> Result<WifiProfiles, AppError> {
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
                Err(error) => Err(error),
            }
        };
        let profiles = match result {
            Ok(bytes) => WifiProfiles::decode(&bytes)?,
            Err(AppError::NotFound) => WifiProfiles::default(),
            Err(error) => return Err(error),
        };
        self.checkpoint()?;
        Ok(profiles)
    }
    pub fn save_wifi_profile(
        &mut self,
        profile: SavedProfile,
        secret: WifiSecret,
    ) -> Result<(), AppError> {
        let mut profiles = self.load_wifi_profiles()?;
        profiles.upsert(profile, secret)?;
        self.persist_wifi_profiles(&profiles)
    }
    pub fn forget_wifi_profile(&mut self, profile: ProfileId) -> Result<(), AppError> {
        let mut profiles = self.load_wifi_profiles()?;
        profiles.forget(profile)?;
        self.persist_wifi_profiles(&profiles)
    }
    /// Changes only metadata. The credential remains within this privileged
    /// transaction and is never copied into a public snapshot or UI effect.
    pub fn set_wifi_auto_connect(&mut self, id: ProfileId, enabled: bool) -> Result<(), AppError> {
        let mut profiles = self.load_wifi_profiles()?;
        let entry = profiles
            .entries
            .iter_mut()
            .flatten()
            .find(|entry| entry.profile.id == id)
            .ok_or(AppError::NotFound)?;
        if entry.profile.auto_connect == enabled {
            return Ok(());
        }
        entry.profile.auto_connect = enabled;
        self.persist_wifi_profiles(&profiles)
    }
    fn persist_wifi_profiles(&mut self, profiles: &WifiProfiles) -> Result<(), AppError> {
        let (scope, id) = self.private_scope(OWNER, 0)?;
        let clear = profiles.encode()?;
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
            self.telephony.clear();
            self.vault = None;
        }
        result
    }
}
