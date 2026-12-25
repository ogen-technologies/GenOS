//! Narrow publisher-key capability. The identity key and application-package
//! signing context are deliberately unavailable through this operation.
use super::*;
use gen_app_contract::key_portfolio::Algorithm;
impl LocalVault {
    fn publisher_handle(
        &mut self,
        account: &[u8; 32],
        id: &[u8; 32],
        version: u16,
        sealed: &[u8],
    ) -> Result<Handle, AppError> {
        if *account == [0; 32]
            || *id == [0; 32]
            || !(1..=256).contains(&version)
            || sealed.len() > MAX_RECORD
        {
            return Err(AppError::Invalid);
        }
        crypto(self.vault.unseal(
            sealed,
            self.wrapping,
            &self.portfolio_aad(account, id, version, Algorithm::MlDsa65),
            Usage::MlDsa65Private,
        ))
    }
    pub fn publisher_public_key(
        &mut self,
        account: &[u8; 32],
        id: &[u8; 32],
        version: u16,
        sealed: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        let key = self.publisher_handle(account, id, version, sealed)?;
        let result = crypto(self.vault.public_key(key, Usage::MlDsa65Private));
        let _ = self.vault.destroy(key);
        result
    }
    /// A fully checked protocol challenge is required by the Runtime owner.
    /// This crypto boundary additionally fixes context, domain and size.
    pub fn sign_publisher_proof(
        &mut self,
        account: &[u8; 32],
        id: &[u8; 32],
        version: u16,
        sealed: &[u8],
        message: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        if message.len() > 4096 || !message.starts_with(b"OGEN-STORE-PUBLISHER-1\n{") {
            return Err(AppError::Invalid);
        }
        let key = self.publisher_handle(account, id, version, sealed)?;
        let result = crypto(
            self.vault
                .sign(key, message, b"ogen.store.publisher.proof.v1"),
        );
        let _ = self.vault.destroy(key);
        result.map(Zeroizing::new)
    }
}
