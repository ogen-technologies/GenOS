//! Profile- and workspace-bound local author key. This purpose is distinct from
//! Cloud identity, Store proofs and recovery keys; private bytes stay in Vault.
use super::*;

pub struct LocalAuthor {
    pub public: Vec<u8>,
    pub sealed: Zeroizing<Vec<u8>>,
}
impl LocalVault {
    fn author_aad(&self, scope: &[u8; 32]) -> Vec<u8> {
        let mut value = aad(&self.profile, b"studio-author.v1");
        value.extend_from_slice(scope);
        value
    }
    pub fn create_local_author(&mut self, scope: &[u8; 32]) -> Result<LocalAuthor, AppError> {
        if *scope == [0; 32] {
            return Err(AppError::Invalid);
        }
        let key = crypto(self.vault.generate(Usage::MlDsa65Private))?;
        let result = (|| {
            Ok(LocalAuthor {
                public: crypto(self.vault.public_key(key, Usage::MlDsa65Private))?,
                sealed: Zeroizing::new(crypto(self.vault.seal(
                    key,
                    self.wrapping,
                    &self.author_aad(scope),
                ))?),
            })
        })();
        let _ = self.vault.destroy(key);
        result
    }
    fn local_author_handle(&mut self, scope: &[u8; 32], sealed: &[u8]) -> Result<Handle, AppError> {
        if *scope == [0; 32] || sealed.len() > MAX_RECORD {
            return Err(AppError::Invalid);
        }
        crypto(self.vault.unseal(
            sealed,
            self.wrapping,
            &self.author_aad(scope),
            Usage::MlDsa65Private,
        ))
    }
    pub fn local_author_public(
        &mut self,
        scope: &[u8; 32],
        sealed: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        let key = self.local_author_handle(scope, sealed)?;
        let result = crypto(self.vault.public_key(key, Usage::MlDsa65Private));
        let _ = self.vault.destroy(key);
        result
    }
    /// Only the closed GAPP3 signing transcript, never caller-selected context.
    pub fn sign_local_package(
        &mut self,
        scope: &[u8; 32],
        sealed: &[u8],
        message: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        if message.len() < 24 + 96
            || message.len() > 24 + 4096 + 96
            || !message.starts_with(b"GAPP\0\x03\0\0")
        {
            return Err(AppError::Invalid);
        }
        let length =
            u32::from_le_bytes(message[8..12].try_into().map_err(|_| AppError::Invalid)?) as usize;
        if length == 0 || message.len() != 24 + length + 96 {
            return Err(AppError::Invalid);
        }
        let key = self.local_author_handle(scope, sealed)?;
        let result = crypto(
            self.vault
                .sign(key, message, crate::PACKAGE_SIGNING_CONTEXT),
        );
        let _ = self.vault.destroy(key);
        result
    }
}
