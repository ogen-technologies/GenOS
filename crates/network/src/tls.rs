//! TLS certificate validation delegates path, CA constraints, server EKU, names
//! and validity to WebPKI. This adapter supports the configured ECDSA P-256 CA.
use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use digest::Digest;
use embedded_tls::{
    Aes128GcmSha256, CertificateEntryRef, CertificateRef, CertificateVerifyRef, CryptoProvider,
    SignatureScheme, TlsCipherSuite, TlsError, TlsVerifier,
};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use rand_core::SeedableRng;
use rustls_pki_types::{
    AlgorithmIdentifier, CertificateDer, InvalidSignature, ServerName,
    SignatureVerificationAlgorithm, UnixTime, alg_id,
};
use zeroize::Zeroize;

#[derive(Debug)]
struct P256;
impl SignatureVerificationAlgorithm for P256 {
    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        alg_id::ECDSA_P256
    }
    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        alg_id::ECDSA_SHA256
    }
    fn verify_signature(
        &self,
        key: &[u8],
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), InvalidSignature> {
        let key = VerifyingKey::from_sec1_bytes(key).map_err(|_| InvalidSignature)?;
        let signature = Signature::from_der(signature).map_err(|_| InvalidSignature)?;
        key.verify(message, &signature)
            .map_err(|_| InvalidSignature)
    }
}
pub struct Provider<'a> {
    rng: rand_chacha::ChaCha20Rng,
    verifier: Certificates<'a>,
}
impl<'a> Provider<'a> {
    pub fn new(root: &'a [u8], epoch: u64, seed: &mut [u8; 32]) -> Result<Self, crate::Error> {
        if root.is_empty() || root.len() > 8192 || epoch < 1_700_000_000 {
            seed.zeroize();
            return Err(crate::Error::Configuration);
        }
        let rng = rand_chacha::ChaCha20Rng::from_seed(*seed);
        seed.zeroize();
        Ok(Self {
            rng,
            verifier: Certificates {
                root,
                epoch,
                hostname: String::new(),
                leaf: Vec::new(),
                transcript: None,
            },
        })
    }
}
impl CryptoProvider for Provider<'_> {
    type CipherSuite = Aes128GcmSha256;
    type Signature = Vec<u8>;
    fn rng(&mut self) -> impl rand_core::CryptoRngCore {
        &mut self.rng
    }
    fn verifier(&mut self) -> Result<&mut impl TlsVerifier<Self::CipherSuite>, TlsError> {
        Ok(&mut self.verifier)
    }
}
struct Certificates<'a> {
    root: &'a [u8],
    epoch: u64,
    hostname: String,
    leaf: Vec<u8>,
    transcript: Option<<Aes128GcmSha256 as TlsCipherSuite>::Hash>,
}
impl TlsVerifier<Aes128GcmSha256> for Certificates<'_> {
    fn set_hostname_verification(&mut self, hostname: &str) -> Result<(), TlsError> {
        if hostname.len() > 253 || ServerName::try_from(hostname).is_err() {
            return Err(TlsError::InvalidCertificate);
        }
        self.hostname = hostname.to_string();
        Ok(())
    }
    fn verify_certificate(
        &mut self,
        transcript: &<Aes128GcmSha256 as TlsCipherSuite>::Hash,
        chain: CertificateRef<'_>,
    ) -> Result<(), TlsError> {
        self.leaf.clear();
        self.transcript = None;
        if chain.entries.is_empty() || chain.entries.len() > 8 || self.hostname.is_empty() {
            return Err(TlsError::InvalidCertificate);
        }
        let mut certificates = Vec::new();
        for entry in &chain.entries {
            let CertificateEntryRef::X509(bytes) = entry else {
                return Err(TlsError::InvalidCertificate);
            };
            if bytes.len() > 8192 {
                return Err(TlsError::InvalidCertificate);
            }
            certificates.push(CertificateDer::from(*bytes));
        }
        let root = CertificateDer::from(self.root);
        let anchors = [
            webpki::anchor_from_trusted_cert(&root).map_err(|_| TlsError::InvalidCertificate)?
        ];
        let leaf = webpki::EndEntityCert::try_from(&certificates[0])
            .map_err(|_| TlsError::InvalidCertificate)?;
        leaf.verify_for_usage(
            &[&P256],
            &anchors,
            &certificates[1..],
            UnixTime::since_unix_epoch(core::time::Duration::from_secs(self.epoch)),
            webpki::KeyUsage::server_auth(),
            None,
            None,
        )
        .map_err(|_| TlsError::InvalidCertificate)?;
        leaf.verify_is_valid_for_subject_name(
            &ServerName::try_from(self.hostname.as_str())
                .map_err(|_| TlsError::InvalidCertificate)?,
        )
        .map_err(|_| TlsError::InvalidCertificate)?;
        self.leaf.extend_from_slice(certificates[0].as_ref());
        self.transcript = Some(transcript.clone());
        Ok(())
    }
    fn verify_signature(&mut self, signature: CertificateVerifyRef<'_>) -> Result<(), TlsError> {
        if signature.signature_scheme != SignatureScheme::EcdsaSecp256r1Sha256 {
            return Err(TlsError::InvalidSignatureScheme);
        }
        let transcript = self.transcript.take().ok_or(TlsError::InvalidCertificate)?;
        let mut message = alloc::vec![0x20;64];
        message.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
        message.extend_from_slice(&transcript.finalize());
        let cert = CertificateDer::from(self.leaf.as_slice());
        let leaf =
            webpki::EndEntityCert::try_from(&cert).map_err(|_| TlsError::InvalidCertificate)?;
        leaf.verify_signature(&P256, &message, signature.signature)
            .map_err(|_| TlsError::InvalidSignature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROOT: &[u8] = include_bytes!("../tests/fixtures/ca.der");
    const LEAF: &[u8] = include_bytes!("../tests/fixtures/server.der");
    const CHILD: &[u8] = include_bytes!("../tests/fixtures/child.der");
    fn verify(host: &str, time: u64, entries: &[&[u8]]) -> Result<(), TlsError> {
        let mut verifier = Certificates {
            root: ROOT,
            epoch: time,
            hostname: String::new(),
            leaf: Vec::new(),
            transcript: None,
        };
        verifier.set_hostname_verification(host)?;
        let mut chain = CertificateRef::with_context(&[]);
        for bytes in entries {
            chain.add(CertificateEntryRef::X509(bytes))?;
        }
        verifier.verify_certificate(&Default::default(), chain)
    }
    #[test]
    fn name_time_ca_constraints_and_signature_fail_closed() {
        assert!(verify("store.ogen.test", 1_800_000_000, &[LEAF]).is_ok());
        assert!(verify("other.ogen.test", 1_800_000_000, &[LEAF]).is_err());
        assert!(verify("store.ogen.test", 0, &[LEAF]).is_err());
        assert!(verify("store.ogen.test", 2_300_000_000, &[LEAF]).is_err());
        assert!(verify("store.ogen.test", 1_800_000_000, &[CHILD, LEAF]).is_err());
        assert!(verify("store.ogen.test", 1_800_000_000, &[]).is_err());
        let mut altered = LEAF.to_vec();
        let n = altered.len();
        altered[n - 1] ^= 1;
        assert!(verify("store.ogen.test", 1_800_000_000, &[&altered]).is_err());
    }
}
