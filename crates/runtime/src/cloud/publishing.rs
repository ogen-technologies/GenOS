//! Closed-profile publisher proof. No signer, sealed material or Cloud bearer
//! is exposed to application ABI, UI projection or assistant action text.
use super::*;
impl<D: BlockDevice> Runtime<D> {
    pub fn publisher_public_key(
        &mut self,
        id: [u8; 32],
        version: u16,
    ) -> Result<Vec<u8>, AppError> {
        let (account, sealed) = self.stored_portfolio_key(id, version)?;
        let result = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .publisher_public_key(&account, &id, version, &sealed);
        self.checkpoint()?;
        if result == Err(AppError::Authentication) {
            self.invalidate_private_state();
        }
        result
    }
    pub fn sign_publisher_proof(
        &mut self,
        challenge: &gen_app_contract::authoring::publication::PublisherProof,
        now: u64,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let fields = challenge.fields();
        let mut message = [0u8; gen_app_contract::authoring::publication::PUBLISHER_PROOF_BYTES];
        let length = challenge.encode(&mut message, now)?;
        let (account, sealed) = self.stored_portfolio_key(fields.key_id, fields.key_version)?;
        if account != fields.account || self.cloud_identity()?.device != fields.device {
            return Err(AppError::Authentication);
        }
        let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
        let public =
            vault.publisher_public_key(&account, &fields.key_id, fields.key_version, &sealed)?;
        if gen_crypto::digest(&public) != fields.publisher {
            return Err(AppError::Authentication);
        }
        let result = vault.sign_publisher_proof(
            &account,
            &fields.key_id,
            fields.key_version,
            &sealed,
            &message[..length],
        );
        self.checkpoint()?;
        if result == Err(AppError::Authentication) {
            self.invalidate_private_state();
        }
        result
    }
}
