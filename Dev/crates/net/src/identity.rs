//! This device's key and self-signed certificate, made once and kept for life.

use crate::{NetError, Result};
use rustls::{
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    sign::CertifiedKey,
};
use selfecho_model::id::DeviceId;
use std::fmt;

#[derive(Clone)]
pub struct Identity {
    id: DeviceId,
    certificate: Vec<u8>,
    key: Vec<u8>,
}

impl Identity {
    pub fn generate() -> Result<Self> {
        let failed =
            |e: rcgen::Error| NetError::Identity(format!("a new key could not be made: {e}"));
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(failed)?;
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).map_err(failed)?;
        params.distinguished_name = rcgen::DistinguishedName::new();
        params.distinguished_name.push(rcgen::DnType::CommonName, "selfEcho device");
        // The certificate is the device's identity for life; no verifier looks at its dates.
        params.not_before = rcgen::date_time_ymd(2025, 1, 1);
        params.not_after = rcgen::date_time_ymd(4096, 1, 1);
        let certificate = params.self_signed(&key).map_err(failed)?;
        Self::from_der(certificate.der().to_vec(), key.serialize_der())
    }

    /// From the DER bytes `certificate()` and `key()` returned before.
    pub fn from_der(certificate: Vec<u8>, key: Vec<u8>) -> Result<Self> {
        let certified = CertifiedKey::from_der(
            vec![CertificateDer::from(certificate.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.clone())),
            &crate::tls::provider(),
        )
        .map_err(|e| {
            NetError::Identity(format!("the stored key or certificate is damaged: {e}"))
        })?;
        // `from_der` lets a key whose public half it cannot see pass as "unknown"; this does not.
        certified.keys_match().map_err(|e| {
            NetError::Identity(format!("the stored key does not belong to the certificate: {e}"))
        })?;
        Ok(Self { id: DeviceId(*blake3::hash(&certificate).as_bytes()), certificate, key })
    }

    pub fn id(&self) -> DeviceId {
        self.id
    }

    pub fn certificate(&self) -> &[u8] {
        &self.certificate
    }

    /// PKCS#8 DER. Must never be logged or sent.
    pub fn key(&self) -> &[u8] {
        &self.key
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity").field("id", &self.id).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identity_survives_storage_and_a_mismatched_or_broken_one_is_refused() {
        let a = Identity::generate().unwrap();
        let b = Identity::generate().unwrap();
        let back = Identity::from_der(a.certificate().to_vec(), a.key().to_vec()).unwrap();
        assert_eq!(back.id(), a.id());
        assert_ne!(a.id(), b.id());
        for (label, certificate, key) in [
            ("another device's key", a.certificate().to_vec(), b.key().to_vec()),
            ("a broken key", a.certificate().to_vec(), vec![0x30, 0x03, 0x02, 0x01, 0x00]),
            ("a broken certificate", vec![0x30, 0x00], a.key().to_vec()),
        ] {
            let refused =
                matches!(Identity::from_der(certificate, key), Err(NetError::Identity(_)));
            assert!(refused, "{label}");
        }
        assert_eq!(format!("{a:?}"), format!("Identity {{ id: {:?}, .. }}", a.id()));
    }
}
