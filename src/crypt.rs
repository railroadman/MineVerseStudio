//! Password protection of catalog files: the whole SQLite image is encrypted with AES-256-GCM,
//! the key is derived from the password with Argon2id.
//! File layout: MAGIC (8) | salt (16) | nonce (12) | ciphertext + tag.

use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, bail, Result};

pub const MAGIC: &[u8; 8] = b"FVCENC1\0";
const SALT: usize = 16;
const NONCE: usize = 12;
const HEADER: usize = MAGIC.len() + SALT + NONCE;

/// Key derived from the catalog password (the password itself is not kept).
#[derive(Clone)]
pub struct Key {
    key: [u8; 32],
    salt: [u8; SALT],
}

impl Key {
    /// New key with a fresh random salt (new catalog / password change).
    pub fn new(password: &str) -> Result<Key> {
        let mut salt = [0u8; SALT];
        OsRng.fill_bytes(&mut salt);
        Key::derive(password, salt)
    }

    fn derive(password: &str, salt: [u8; SALT]) -> Result<Key> {
        let mut key = [0u8; 32];
        argon2::Argon2::default()
            .hash_password_into(password.as_bytes(), &salt, &mut key)
            .map_err(|e| anyhow!("key derivation failed: {e}"))?;
        Ok(Key { key, salt })
    }
}

pub fn is_encrypted(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

pub fn encrypt(key: &Key, plain: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE];
    OsRng.fill_bytes(&mut nonce);
    let cipher = Aes256Gcm::new(aes_gcm::Key::<Aes256Gcm>::from_slice(&key.key));
    let ct = cipher.encrypt(Nonce::from_slice(&nonce), plain).map_err(|_| anyhow!("encryption failed"))?;
    let mut out = Vec::with_capacity(HEADER + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&key.salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Returns the key (reused for saving) and the plain SQLite image.
pub fn decrypt(password: &str, data: &[u8]) -> Result<(Key, Vec<u8>)> {
    if !is_encrypted(data) || data.len() < HEADER {
        bail!("not an encrypted catalog");
    }
    let salt: [u8; SALT] = data[MAGIC.len()..MAGIC.len() + SALT].try_into()?;
    let nonce = &data[MAGIC.len() + SALT..HEADER];
    let key = Key::derive(password, salt)?;
    let cipher = Aes256Gcm::new(aes_gcm::Key::<Aes256Gcm>::from_slice(&key.key));
    let plain = cipher.decrypt(Nonce::from_slice(nonce), &data[HEADER..]).map_err(|_| anyhow!("Wrong password"))?;
    Ok((key, plain))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_wrong_password() {
        let key = Key::new("secret").unwrap();
        let enc = encrypt(&key, b"SQLite format 3\0data").unwrap();
        assert!(is_encrypted(&enc));
        assert!(!enc.windows(6).any(|w| w == b"SQLite"));
        let (_, plain) = decrypt("secret", &enc).unwrap();
        assert_eq!(plain, b"SQLite format 3\0data");
        assert_eq!(decrypt("wrong", &enc).err().unwrap().to_string(), "Wrong password");
    }
}
