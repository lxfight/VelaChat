use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IdentityError {
    #[error("invalid key encoding: {0}")]
    InvalidKey(String),
    #[error("invalid signature encoding: {0}")]
    InvalidSignature(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalKeypair {
    pub secret_hex: String,
    pub public_hex: String,
}

impl LocalKeypair {
    pub fn generate() -> Self {
        let signing = SigningKey::generate(&mut OsRng);
        let verifying = signing.verifying_key();
        Self {
            secret_hex: hex::encode(signing.to_bytes()),
            public_hex: hex::encode(verifying.to_bytes()),
        }
    }

    pub fn sign(&self, payload: &[u8]) -> Result<String, IdentityError> {
        let bytes = hex::decode(&self.secret_hex)
            .map_err(|e| IdentityError::InvalidKey(e.to_string()))?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| IdentityError::InvalidKey("secret key must be 32 bytes".into()))?;
        let signing = SigningKey::from_bytes(&arr);
        let sig: Signature = signing.sign(payload);
        Ok(hex::encode(sig.to_bytes()))
    }

    pub fn verify(public_hex: &str, payload: &[u8], signature_hex: &str) -> Result<bool, IdentityError> {
        let pub_bytes =
            hex::decode(public_hex).map_err(|e| IdentityError::InvalidKey(e.to_string()))?;
        let pub_arr: [u8; 32] = pub_bytes
            .try_into()
            .map_err(|_| IdentityError::InvalidKey("public key must be 32 bytes".into()))?;
        let verifying = VerifyingKey::from_bytes(&pub_arr)
            .map_err(|e| IdentityError::InvalidKey(e.to_string()))?;

        let sig_bytes = hex::decode(signature_hex)
            .map_err(|e| IdentityError::InvalidSignature(e.to_string()))?;
        let sig_arr: [u8; 64] = sig_bytes
            .try_into()
            .map_err(|_| IdentityError::InvalidSignature("signature must be 64 bytes".into()))?;
        let sig = Signature::from_bytes(&sig_arr);
        Ok(verifying.verify(payload, &sig).is_ok())
    }
}

/// Maps an arbitrary identifier (Ed25519 public key, group UUID, bot ID) to a deterministic
/// positive 9-to-10 digit `i64` compatible with OneBot v11 `user_id` / `group_id`.
pub fn deterministic_numeric_id(namespace: &str, raw_id: &str) -> i64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(namespace.as_bytes());
    hasher.update(b":");
    hasher.update(raw_id.as_bytes());
    let hash = hasher.finalize();
    let bytes = hash.as_bytes();
    let raw = u64::from_be_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]);
    let min: u64 = 100_000_000;
    let span: u64 = 8_900_000_000; // yields 100_000_000 ..= 8_999_999_999
    (min + (raw % span)) as i64
}
