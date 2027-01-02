//! Encrypted local artifact vault.
//!
//! Artifacts are encrypted in memory with ChaCha20-Poly1305 (RustCrypto) and a
//! key derived from the passphrase with Argon2id. The file format is versioned:
//!
//! ```text
//! "TCVAULT1" (8 bytes) | salt (16) | nonce (12) | ciphertext + Poly1305 tag
//! ```
//!
//! No custom cryptography is used. A wrong passphrase or a modified file fails
//! authentication before any output is written, and no plaintext temporary file
//! is created during encryption.

use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use argon2::Argon2;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

/// File magic and format version.
const MAGIC: &[u8; 8] = b"TCVAULT1";
/// Salt length in bytes.
const SALT_LEN: usize = 16;
/// Nonce length in bytes.
const NONCE_LEN: usize = 12;
/// Poly1305 tag length in bytes.
const TAG_LEN: usize = 16;
/// Minimum passphrase length in characters.
const MIN_PASSPHRASE_CHARS: usize = 8;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Encrypts plaintext bytes with a passphrase.
///
/// The passphrase must have at least 8 characters. A random salt and nonce are
/// generated for every call, so encrypting the same input twice gives different
/// ciphertexts.
pub fn encrypt_bytes(passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>, String> {
    validate_passphrase(passphrase)?;
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut salt).map_err(|err| format!("cannot generate salt: {err}"))?;
    getrandom::getrandom(&mut nonce).map_err(|err| format!("cannot generate nonce: {err}"))?;

    let mut key = derive_key(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let encrypted = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext)
        .map_err(|_| "encryption failed".to_owned());
    key.fill(0);
    let ciphertext = encrypted?;

    let mut output = Vec::with_capacity(MAGIC.len() + SALT_LEN + NONCE_LEN + ciphertext.len());
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&salt);
    output.extend_from_slice(&nonce);
    output.extend_from_slice(&ciphertext);
    Ok(output)
}

/// Decrypts a vault payload. Wrong passphrases and tampered data fail closed.
pub fn decrypt_bytes(passphrase: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    validate_passphrase(passphrase)?;
    let header_len = MAGIC.len() + SALT_LEN + NONCE_LEN;
    if data.len() < header_len + TAG_LEN {
        return Err("vault data is truncated or not a true-code vault file".to_owned());
    }
    if &data[..MAGIC.len()] != MAGIC {
        return Err("unsupported vault format (expected TCVAULT1)".to_owned());
    }
    let salt = &data[MAGIC.len()..MAGIC.len() + SALT_LEN];
    let nonce_start = MAGIC.len() + SALT_LEN;
    let nonce = &data[nonce_start..header_len];
    let ciphertext = &data[header_len..];

    let mut key = derive_key(passphrase, salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let decrypted = cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "vault decryption failed: wrong passphrase or tampered data".to_owned());
    key.fill(0);
    decrypted
}

/// Encrypts one file into another path without creating a plaintext temp file.
pub fn encrypt_file(input: &Path, output: &Path, passphrase: &str) -> Result<(), String> {
    let plaintext =
        std::fs::read(input).map_err(|err| format!("cannot read {}: {err}", input.display()))?;
    let encrypted = encrypt_bytes(passphrase, &plaintext)?;
    write_atomic(output, &encrypted)
}

/// Decrypts a vault file into `output`. Nothing is written on failure.
pub fn decrypt_file(input: &Path, output: &Path, passphrase: &str) -> Result<(), String> {
    let data =
        std::fs::read(input).map_err(|err| format!("cannot read {}: {err}", input.display()))?;
    let decrypted = decrypt_bytes(passphrase, &data)?;
    write_atomic(output, &decrypted)
}

fn validate_passphrase(passphrase: &str) -> Result<(), String> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(format!("passphrase must have at least {MIN_PASSPHRASE_CHARS} characters"));
    }
    Ok(())
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|err| format!("key derivation failed: {err}"))?;
    Ok(key)
}

/// Writes bytes atomically through a uniquely named sibling temp file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("artifact");
    let temp = parent.join(format!(".{name}.tmp-{}-{stamp}-{counter}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::File::create(&temp)
            .map_err(|err| format!("cannot create {}: {err}", temp.display()))?;
        file.write_all(bytes).map_err(|err| format!("cannot write {}: {err}", temp.display()))?;
        file.sync_all().map_err(|err| format!("cannot sync {}: {err}", temp.display()))?;
        drop(file);
        std::fs::rename(&temp, path)
            .map_err(|err| format!("cannot replace {}: {err}", path.display()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_randomized_ciphertext() {
        let first = encrypt_bytes("correct horse", b"secret report\n").expect("encrypt");
        let second = encrypt_bytes("correct horse", b"secret report\n").expect("encrypt");
        assert_ne!(first, second, "fresh salt and nonce per encryption");
        assert_eq!(decrypt_bytes("correct horse", &first).expect("decrypt"), b"secret report\n");
        assert!(first.starts_with(MAGIC));
    }

    #[test]
    fn wrong_passphrase_fails_closed() {
        let encrypted = encrypt_bytes("correct horse", b"payload").expect("encrypt");
        let error = decrypt_bytes("wrong horse", &encrypted).expect_err("must fail");
        assert!(error.contains("wrong passphrase"), "unexpected: {error}");
    }

    #[test]
    fn tampered_ciphertext_is_rejected() {
        let mut encrypted = encrypt_bytes("correct horse", b"payload").expect("encrypt");
        let last = encrypted.len() - 1;
        encrypted[last] ^= 0x01;
        assert!(decrypt_bytes("correct horse", &encrypted).is_err());
    }

    #[test]
    fn short_passphrases_and_bad_headers_are_rejected() {
        assert!(encrypt_bytes("short", b"x").is_err());
        assert!(decrypt_bytes("long enough", b"not a vault").is_err());
    }

    #[test]
    fn file_roundtrip_and_failure_leaves_no_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("report.md");
        let vault = dir.path().join("report.md.vault");
        let output = dir.path().join("out.md");
        std::fs::write(&input, b"# Proof\nsensitive\n").expect("write");

        encrypt_file(&input, &vault, "long enough").expect("encrypt file");
        assert!(!std::fs::read(&vault).expect("vault").windows(9).any(|w| w == b"# Proof\ns"));
        decrypt_file(&vault, &output, "long enough").expect("decrypt file");
        assert_eq!(std::fs::read(&output).expect("output"), b"# Proof\nsensitive\n");

        let failed = dir.path().join("failed.md");
        assert!(decrypt_file(&vault, &failed, "wrong passphrase").is_err());
        assert!(!failed.exists(), "failed decryption must not create output");
    }
}
