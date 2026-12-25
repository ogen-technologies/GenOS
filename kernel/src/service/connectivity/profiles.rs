//! Runtime persistence adapter; generic coordination has no Runtime dependency.
use super::{Runtime, storage_failure};
use gen_connectivity::coordination::{Catalog, ProfileStore};
use gen_hal::connectivity::{
    Failure, WifiCredential,
    wifi::{MAX_PROFILES, ProfileId, SavedProfile},
};
use gen_runtime::connectivity_profiles::{WifiProfiles, WifiSecret};
use zeroize::Zeroizing;
pub struct Profiles(pub WifiProfiles);
impl Catalog for Profiles {
    fn profiles(&self) -> [Option<SavedProfile>; MAX_PROFILES] {
        self.0.profiles()
    }
    fn next_id(&self) -> Result<ProfileId, Failure> {
        self.0.next_id().map_err(storage_failure)
    }
    fn profile(&self, id: ProfileId) -> Result<SavedProfile, Failure> {
        self.0.profile(id).map_err(storage_failure)
    }
    fn credential(&self, id: ProfileId) -> Result<WifiCredential<'_>, Failure> {
        self.0.credential(id).map_err(storage_failure)
    }
}
pub struct Store<'a>(pub Option<&'a mut Runtime>);
impl ProfileStore for Store<'_> {
    type Catalog = Profiles;
    fn load_bonds(
        &mut self,
    ) -> Result<[Option<gen_hal::connectivity::BluetoothBond>; 16], Failure> {
        Ok(self
            .0
            .as_deref_mut()
            .ok_or(Failure::Unavailable)?
            .load_radio_preferences()
            .map_err(storage_failure)?
            .take_bonds())
    }
    fn save_bond(&mut self, bond: gen_hal::connectivity::BluetoothBond) -> Result<(), Failure> {
        self.0
            .as_deref_mut()
            .ok_or(Failure::Unavailable)?
            .save_bluetooth_bond(bond)
            .map_err(storage_failure)
    }
    fn forget_bond(&mut self, identity: &[u8; 32]) -> Result<(), Failure> {
        self.0
            .as_deref_mut()
            .ok_or(Failure::Unavailable)?
            .forget_bluetooth_bond(identity)
            .map_err(storage_failure)
    }
    fn load(&mut self) -> Result<Profiles, Failure> {
        self.0
            .as_deref_mut()
            .ok_or(Failure::Unavailable)?
            .load_wifi_profiles()
            .map(Profiles)
            .map_err(storage_failure)
    }
    fn save(
        &mut self,
        profile: SavedProfile,
        credential: WifiCredential<'_>,
    ) -> Result<(), Failure> {
        let secret = match credential {
            WifiCredential::None => WifiSecret::None,
            WifiCredential::Passphrase(bytes) => {
                WifiSecret::Passphrase(Zeroizing::new(bytes.to_vec()))
            }
            WifiCredential::Psk(bytes) => WifiSecret::Psk(Zeroizing::new(*bytes)),
            WifiCredential::EnterpriseIdentity(id) => WifiSecret::EnterpriseIdentity(id),
        };
        self.0
            .as_deref_mut()
            .ok_or(Failure::Unavailable)?
            .save_wifi_profile(profile, secret)
            .map_err(storage_failure)
    }
    fn forget(&mut self, id: ProfileId) -> Result<(), Failure> {
        self.0
            .as_deref_mut()
            .ok_or(Failure::Unavailable)?
            .forget_wifi_profile(id)
            .map_err(storage_failure)
    }
    fn auto_connect(&mut self, id: ProfileId, value: bool) -> Result<(), Failure> {
        self.0
            .as_deref_mut()
            .ok_or(Failure::Unavailable)?
            .set_wifi_auto_connect(id, value)
            .map_err(storage_failure)
    }
}
