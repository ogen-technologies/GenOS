//! Profile-bound signing identity. Only wrapped key material leaves LocalVault.
use super::*;
pub const CLOUD_AUTH_CONTEXT: &[u8] = b"ogen.cloud.authentication.v1";
pub const CLOUD_DEVICE_CONTEXT: &[u8] = b"ogen.cloud.device.approval.v2";
use gen_app_contract::key_portfolio::Algorithm;
pub struct PortfolioKey {
    pub fingerprint: [u8; 32],
    pub sealed: Zeroizing<Vec<u8>>,
}
fn portfolio_usage(algorithm: Algorithm) -> Usage {
    match algorithm {
        Algorithm::MlKem768 => Usage::MlKem768Private,
        Algorithm::MlDsa65 => Usage::MlDsa65Private,
        Algorithm::XgenK512 => Usage::XgenK512,
    }
}
impl LocalVault {
    pub(super) fn portfolio_aad(
        &self,
        account: &[u8; 32],
        id: &[u8; 32],
        version: u16,
        algorithm: Algorithm,
    ) -> Vec<u8> {
        let mut value = aad(&self.profile, b"cloud.portfolio.v1");
        value.extend_from_slice(account);
        value.extend_from_slice(id);
        value.extend_from_slice(&version.to_le_bytes());
        value.push(match algorithm {
            Algorithm::MlKem768 => 1,
            Algorithm::MlDsa65 => 2,
            Algorithm::XgenK512 => 3,
        });
        value
    }
    pub(super) fn portfolio_fingerprint(
        &self,
        key: Handle,
        algorithm: Algorithm,
    ) -> Result<[u8; 32], AppError> {
        if algorithm == Algorithm::XgenK512 {
            // The established vault primitive releases only a domain-separated
            // public fingerprint, never the symmetric key bytes.
            crypto(self.vault.quiet_fingerprint(key))?
                .try_into()
                .map_err(|_| AppError::Authentication)
        } else {
            Ok(digest(&crypto(
                self.vault.public_key(key, portfolio_usage(algorithm)),
            )?))
        }
    }
    pub fn create_portfolio_key(
        &mut self,
        account: &[u8; 32],
        id: &[u8; 32],
        version: u16,
        algorithm: Algorithm,
    ) -> Result<PortfolioKey, AppError> {
        if *account == [0; 32] || *id == [0; 32] || !(1..=256).contains(&version) {
            return Err(AppError::Invalid);
        }
        let key = crypto(self.vault.generate(portfolio_usage(algorithm)))?;
        let result = (|| {
            let fingerprint = self.portfolio_fingerprint(key, algorithm)?;
            let sealed = Zeroizing::new(crypto(self.vault.seal(
                key,
                self.wrapping,
                &self.portfolio_aad(account, id, version, algorithm),
            ))?);
            Ok(PortfolioKey {
                fingerprint,
                sealed,
            })
        })();
        let _ = self.vault.destroy(key);
        result
    }
    pub fn inspect_portfolio_key(
        &mut self,
        account: &[u8; 32],
        id: &[u8; 32],
        version: u16,
        algorithm: Algorithm,
        sealed: Zeroizing<Vec<u8>>,
    ) -> Result<PortfolioKey, AppError> {
        let key = crypto(self.vault.unseal(
            &sealed,
            self.wrapping,
            &self.portfolio_aad(account, id, version, algorithm),
            portfolio_usage(algorithm),
        ))?;
        let result = self.portfolio_fingerprint(key, algorithm);
        let _ = self.vault.destroy(key);
        result.map(|fingerprint| PortfolioKey {
            fingerprint,
            sealed,
        })
    }
    pub fn create_cloud_signing_key(&mut self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let key = crypto(self.vault.generate(Usage::MlDsa65Private))?;
        let result = crypto(self.vault.seal(
            key,
            self.wrapping,
            &aad(&self.profile, b"cloud.identity.v1"),
        ));
        let _ = self.vault.destroy(key);
        result.map(Zeroizing::new)
    }
    pub fn cloud_signing_public(&mut self, sealed: &[u8]) -> Result<Vec<u8>, AppError> {
        let key = crypto(self.vault.unseal(
            sealed,
            self.wrapping,
            &aad(&self.profile, b"cloud.identity.v1"),
            Usage::MlDsa65Private,
        ))?;
        let result = crypto(self.vault.public_key(key, Usage::MlDsa65Private));
        let _ = self.vault.destroy(key);
        result
    }
    /// Called only after validating the full domain-bound challenge through the
    /// cloud protocol. Context is fixed so this cannot sign application packages.
    pub fn sign_cloud_authentication(
        &mut self,
        sealed: &[u8],
        message: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        if message.len() > 2048 || !message.starts_with(b"OGEN-CLOUD-AUTH-1\nhttps://") {
            return Err(AppError::Invalid);
        }
        let key = crypto(self.vault.unseal(
            sealed,
            self.wrapping,
            &aad(&self.profile, b"cloud.identity.v1"),
            Usage::MlDsa65Private,
        ))?;
        let result = crypto(self.vault.sign(key, message, CLOUD_AUTH_CONTEXT));
        let _ = self.vault.destroy(key);
        result.map(Zeroizing::new)
    }
    pub fn sign_cloud_device_approval(
        &mut self,
        sealed: &[u8],
        message: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        if message.len() > 2048
            || !(message.starts_with(b"OGEN-CLOUD-DEVICE-2\n{")
                || message.starts_with(b"OGEN-CLOUD-PAIRING-1\n{")
                || message.starts_with(b"OGEN-CLOUD-RECEIVER-1\n{")
                || message.starts_with(b"OGEN-CLOUD-RECOVERY-2\nhttps://"))
        {
            return Err(AppError::Invalid);
        }
        let key = self.signing_handle(sealed)?;
        let result = crypto(self.vault.sign(key, message, CLOUD_DEVICE_CONTEXT));
        let _ = self.vault.destroy(key);
        result.map(Zeroizing::new)
    }
}
