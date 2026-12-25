//! Historical signer anchors, sealed by account and profile. These identify
//! admitted ciphertext signatures; they never revive an expired device/session.
use super::*;
impl<D: BlockDevice> Runtime<D> {
    fn cloud_signer_location(
        &mut self,
        public: &[u8],
    ) -> Result<([u8; 32], gen_storage::ObjectId), AppError> {
        self.key()?;
        if public.len() != 1952
            || public.iter().all(|byte| *byte == 0)
            || !matches!(self.session, gen_system::account::Session::Account(_))
            || self.temporary_data()
        {
            return Err(AppError::Invalid);
        }
        let mut owner = [0; 32];
        owner[31] = 246;
        let (scope, _) = self.private_scope(AppId(owner), 8)?;
        let mut id = Vec::from(b"ogen.cloud.admitted-signer.v1".as_slice());
        id.extend_from_slice(&scope);
        id.extend_from_slice(&gen_crypto::digest(public));
        Ok((scope, gen_storage::ObjectId(gen_crypto::digest(&id))))
    }
    /// Called only by the supervisor after validating a paired device proof or
    /// a chain whose parent already matches one of these account-local anchors.
    pub fn retain_cloud_signer(&mut self, public: &[u8]) -> Result<(), AppError> {
        let (scope, id) = self.cloud_signer_location(public)?;
        if let Some(old) = self.cloud_read_at(scope, id)? {
            return if old.as_slice() == public {
                Ok(())
            } else {
                Err(AppError::Authentication)
            };
        }
        self.cloud_write_at(scope, id, public)
    }
    pub fn cloud_signer_known(&mut self, public: &[u8]) -> Result<bool, AppError> {
        if self.cloud_identity()?.public_key == public {
            return Ok(true);
        }
        if self
            .cloud_recovery_status()?
            .is_some_and(|status| status.verified)
        {
            let kit = gen_crypto::RecoveryKit::decode(&self.export_cloud_recovery_kit()?)?;
            if kit.owner == public || kit.authentication_public == public {
                return Ok(true);
            }
        }
        let (scope, id) = self.cloud_signer_location(public)?;
        Ok(self
            .cloud_read_at(scope, id)?
            .is_some_and(|bytes| bytes.as_slice() == public))
    }
}
