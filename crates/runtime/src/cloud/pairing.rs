//! One durable, profile-owned enrollment attempt. The ticket is a possession
//! secret and is never a UI projection, diagnostic field or account identity.
use super::*;
use gen_app_contract::Text;
pub struct PairingAttempt {
    pub operation: [u8; 32],
    pub ticket: Zeroizing<[u8; 32]>,
    pub label: Text<64>,
    pub address: Text<86>,
    pub code: Text<32>,
    pub expires_at: u64,
    pub approved_account: [u8; 32],
    pub approved_by: [u8; 32],
    pub approving_public: Vec<u8>,
}
impl<D: BlockDevice> Runtime<D> {
    pub fn cloud_pairing_attempt(&mut self) -> Result<Option<PairingAttempt>, AppError> {
        let Some(bytes) = self.cloud_record(records::PAIRING_SLOT, false)? else {
            return Ok(None);
        };
        if bytes.as_slice() == [0] {
            return Ok(None);
        }
        if bytes.len() < 144 || &bytes[..4] != b"OGE2" {
            return Err(AppError::Storage);
        }
        let operation = bytes[4..36].try_into().map_err(|_| AppError::Storage)?;
        let ticket = bytes[36..68].try_into().map_err(|_| AppError::Storage)?;
        let expires_at =
            u64::from_be_bytes(bytes[68..76].try_into().map_err(|_| AppError::Storage)?);
        let lengths = [
            usize::from(bytes[76]),
            usize::from(bytes[77]),
            usize::from(bytes[78]),
        ];
        let public_size = if bytes[79] == 1 {
            1952
        } else if bytes[79] == 0 {
            0
        } else {
            return Err(AppError::Storage);
        };
        if lengths[0] > 64
            || lengths[1] > 86
            || lengths[2] > 32
            || bytes.len() != 144 + public_size + lengths.iter().sum::<usize>()
        {
            return Err(AppError::Storage);
        }
        let approved_account = bytes[80..112].try_into().map_err(|_| AppError::Storage)?;
        let approved_by = bytes[112..144].try_into().map_err(|_| AppError::Storage)?;
        if (approved_account == [0; 32]) != (approved_by == [0; 32]) {
            return Err(AppError::Storage);
        }
        let approving_public = bytes[144..144 + public_size].to_vec();
        if approved_by != [0; 32]
            && (public_size != 1952 || gen_crypto::digest(&approving_public) != approved_by)
            || approved_by == [0; 32] && public_size != 0
        {
            return Err(AppError::Storage);
        }
        let mut pos = 144 + public_size;
        let mut field = |n: usize| {
            let slice = &bytes[pos..pos + n];
            pos += n;
            core::str::from_utf8(slice).map_err(|_| AppError::Storage)
        };
        let label = Text::new(field(lengths[0])?)?;
        let address = Text::new(field(lengths[1])?)?;
        let code = Text::new(field(lengths[2])?)?;
        if operation == [0; 32]
            || ticket == [0; 32]
            || label.is_empty()
            || !gen_system::account::valid_address(address.as_str())
            || !code.is_empty()
                && (code.as_str().len() != 32
                    || !code
                        .as_str()
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        {
            return Err(AppError::Storage);
        }
        Ok(Some(PairingAttempt {
            operation,
            ticket: Zeroizing::new(ticket),
            label,
            address,
            code,
            expires_at,
            approved_account,
            approved_by,
            approving_public,
        }))
    }
    pub fn prepare_cloud_pairing(
        &mut self,
        label: &str,
        address: &str,
        now: u64,
    ) -> Result<PairingAttempt, AppError> {
        self.key()?;
        if matches!(self.session, gen_system::account::Session::Account(_)) {
            return Err(AppError::Denied);
        }
        let address = address.to_ascii_lowercase();
        if !gen_system::account::valid_address(&address) || label.is_empty() || now == 0 {
            return Err(AppError::Invalid);
        }
        if let Some(old) = self.cloud_pairing_attempt()?
            && old.expires_at > now
        {
            if old.label.as_str() != label || old.address.as_str() != address {
                return Err(AppError::Busy);
            }
            return Ok(old);
        }
        let mut attempt = PairingAttempt {
            operation: [0; 32],
            ticket: Zeroizing::new([0; 32]),
            label: Text::new(label)?,
            address: Text::new(&address)?,
            code: Text::EMPTY,
            expires_at: now.checked_add(600).ok_or(AppError::Invalid)?,
            approved_account: [0; 32],
            approved_by: [0; 32],
            approving_public: Vec::new(),
        };
        gen_crypto::random(&mut attempt.operation)?;
        gen_crypto::random(attempt.ticket.as_mut())?;
        self.save_cloud_pairing(&attempt)?;
        Ok(attempt)
    }
    pub fn save_cloud_pairing(&mut self, attempt: &PairingAttempt) -> Result<(), AppError> {
        let mut bytes = Zeroizing::new(Vec::from(b"OGE2".as_slice()));
        bytes.extend_from_slice(&attempt.operation);
        bytes.extend_from_slice(attempt.ticket.as_ref());
        bytes.extend_from_slice(&attempt.expires_at.to_be_bytes());
        bytes.extend_from_slice(&[
            attempt.label.as_str().len() as u8,
            attempt.address.as_str().len() as u8,
            attempt.code.as_str().len() as u8,
            u8::from(!attempt.approving_public.is_empty()),
        ]);
        bytes.extend_from_slice(&attempt.approved_account);
        bytes.extend_from_slice(&attempt.approved_by);
        bytes.extend_from_slice(&attempt.approving_public);
        bytes.extend_from_slice(attempt.label.as_str().as_bytes());
        bytes.extend_from_slice(attempt.address.as_str().as_bytes());
        bytes.extend_from_slice(attempt.code.as_str().as_bytes());
        self.save_cloud_record(records::PAIRING_SLOT, false, &bytes)
    }
    pub fn clear_cloud_pairing(&mut self) -> Result<(), AppError> {
        self.save_cloud_record(records::PAIRING_SLOT, false, &[0])
    }
}
