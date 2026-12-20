//! Password protection with Electron's scheme (`site.ts`, read by `bootstrap.tsx`): a key from
//! PBKDF2-HMAC-SHA-256 over the password, and AES-256-GCM with the tag after the ciphertext.
//! The primitives come from the RustCrypto crates; salts and nonces from the system.

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::Sha256;

use super::options::length;

pub const ITERATIONS: u32 = 600_000;
const SALT: usize = 16;
const NONCE: usize = 12;

/// The record a protected page holds: `{encrypted, salt, iv, iterations, ciphertext}`.
pub fn encrypt(plaintext: &str, password: &str) -> Result<Value, String> {
    if !(8..=1024).contains(&length(password)) {
        return Err("Use a password between 8 and 1,024 characters.".into());
    }
    let mut salt = [0; SALT];
    let mut nonce = [0; NONCE];
    for bytes in [&mut salt[..], &mut nonce[..]] {
        getrandom::fill(bytes).map_err(|err| format!("Couldn’t encrypt the export. {err}"))?;
    }
    let key = pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(password.as_bytes(), &salt, ITERATIONS);
    let ciphertext = Aes256Gcm::new(&key.into())
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_bytes())
        .map_err(|_| "Couldn’t encrypt the export.".to_owned())?;
    Ok(json!({
        "encrypted": true,
        "salt": STANDARD.encode(salt),
        "iv": STANDARD.encode(nonce),
        "iterations": ITERATIONS,
        "ciphertext": STANDARD.encode(ciphertext),
    }))
}

#[cfg(test)]
pub fn decrypt(record: &Value, password: &str) -> Option<String> {
    let bytes = |key: &str| STANDARD.decode(record[key].as_str()?).ok();
    let key = pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(
        password.as_bytes(),
        &bytes("salt")?,
        u32::try_from(record["iterations"].as_u64()?).ok()?,
    );
    let plain = Aes256Gcm::new(&key.into())
        .decrypt(
            Nonce::from_slice(&bytes("iv")?),
            bytes("ciphertext")?.as_slice(),
        )
        .ok()?;
    String::from_utf8(plain).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_export_has_its_own_salt_and_nonce_and_only_the_password_opens_it() {
        let first = encrypt("A secret garden", "correct horse").unwrap();
        let second = encrypt("A secret garden", "correct horse").unwrap();
        assert_ne!(first["salt"], second["salt"]);
        assert_ne!(first["iv"], second["iv"]);
        assert_ne!(first["ciphertext"], second["ciphertext"]);
        assert_eq!(first["iterations"], 600_000);
        assert_eq!(first["encrypted"], true);
        let size = |key: &str| STANDARD.decode(first[key].as_str().unwrap()).unwrap().len();
        assert_eq!((size("salt"), size("iv")), (16, 12));
        // The tag is the last 16 bytes, as Web Crypto expects.
        assert_eq!(size("ciphertext"), "A secret garden".len() + 16);
        assert_eq!(
            decrypt(&first, "correct horse").as_deref(),
            Some("A secret garden")
        );
        assert_eq!(decrypt(&first, "correct horsf"), None);
        assert!(!first.to_string().contains("secret garden"));
    }

    #[test]
    fn short_and_endless_passwords_are_refused() {
        assert!(encrypt("x", "1234567").is_err());
        assert!(encrypt("x", &"a".repeat(1025)).is_err());
    }
}
