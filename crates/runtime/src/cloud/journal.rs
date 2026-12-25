//! One durable in-flight wallet mutation per account. A response timeout,
//! cancellation, lock or reboot never converts an uncertain write into a new ID.
use super::*;
const BODY_LIMIT: usize = 14336;
pub struct PendingMutation {
    pub operation: [u8; 32],
    pub expected_revision: u64,
    pub body_digest: [u8; 32],
    pub path: alloc::string::String,
    pub body: Zeroizing<Vec<u8>>,
}
impl<D: BlockDevice> Runtime<D> {
    pub fn cloud_pending_mutation(&mut self) -> Result<Option<PendingMutation>, AppError> {
        let Some(bytes) = self.cloud_record(records::JOURNAL_SLOT, true)? else {
            return Ok(None);
        };
        if bytes.as_slice() == [0] {
            return Ok(None);
        }
        if bytes.len() < 80 || &bytes[..4] != b"OGMJ" || bytes[4] != 1 {
            return Err(AppError::Storage);
        }
        let operation = bytes[5..37].try_into().map_err(|_| AppError::Storage)?;
        let expected_revision =
            u64::from_be_bytes(bytes[37..45].try_into().map_err(|_| AppError::Storage)?);
        let body_digest = bytes[45..77].try_into().map_err(|_| AppError::Storage)?;
        let length = usize::from(bytes[77]);
        if length == 0 || length > 64 || bytes.len() < 78 + length {
            return Err(AppError::Storage);
        }
        let path = alloc::string::String::from_utf8(bytes[78..78 + length].to_vec())
            .map_err(|_| AppError::Storage)?;
        let body = Zeroizing::new(bytes[78 + length..].to_vec());
        if operation == [0; 32]
            || body.len() > BODY_LIMIT
            || gen_crypto::digest(&body) != body_digest
            || !matches!(
                path.as_str(),
                "/wallet/keys"
                    | "/wallet/rotate"
                    | "/wallet/revoke"
                    | "/wallet/portable"
                    | "/wallet/rewrap-portable"
                    | "/wallet/portable-envelope"
            )
        {
            return Err(AppError::Storage);
        }
        Ok(Some(PendingMutation {
            operation,
            expected_revision,
            body_digest,
            path,
            body,
        }))
    }
    pub fn prepare_cloud_mutation(
        &mut self,
        operation: [u8; 32],
        expected_revision: u64,
        path: &str,
        body: &[u8],
    ) -> Result<(), AppError> {
        if operation == [0; 32]
            || body.is_empty()
            || body.len() > BODY_LIMIT
            || path.len() > 64
            || !matches!(
                path,
                "/wallet/keys"
                    | "/wallet/rotate"
                    | "/wallet/revoke"
                    | "/wallet/portable"
                    | "/wallet/rewrap-portable"
                    | "/wallet/portable-envelope"
            )
        {
            return Err(AppError::Invalid);
        }
        let body_digest = gen_crypto::digest(body);
        if let Some(previous) = self.cloud_pending_mutation()? {
            return if previous.operation == operation
                && previous.body_digest == body_digest
                && previous.expected_revision == expected_revision
                && previous.path == path
            {
                Ok(())
            } else {
                Err(AppError::Busy)
            };
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(78 + path.len() + body.len()));
        bytes.extend_from_slice(b"OGMJ\x01");
        bytes.extend_from_slice(&operation);
        bytes.extend_from_slice(&expected_revision.to_be_bytes());
        bytes.extend_from_slice(&body_digest);
        bytes.push(path.len() as u8);
        bytes.extend_from_slice(path.as_bytes());
        bytes.extend_from_slice(body);
        self.save_cloud_record(records::JOURNAL_SLOT, true, &bytes)
    }
    /// Only a verified exact receipt followed by its authenticated audit prefix
    /// may retire the intent. Absence of a receipt never proves non-commit.
    pub fn confirm_cloud_mutation(
        &mut self,
        operation: [u8; 32],
        body_digest: [u8; 32],
        committed_revision: u64,
    ) -> Result<(), AppError> {
        let pending = self.cloud_pending_mutation()?.ok_or(AppError::NotFound)?;
        if pending.operation != operation
            || pending.body_digest != body_digest
            || committed_revision <= pending.expected_revision
            || self.cloud_audit_pin()?.revision < committed_revision
        {
            return Err(AppError::StaleInstance);
        }
        self.save_cloud_record(records::JOURNAL_SLOT, true, &[0])
    }
}
