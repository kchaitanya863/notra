use age::secrecy::SecretString;
use std::io::{Read, Write};

const AGE_HEADER: &[u8] = b"age-encryption.org/v1\n";
const SQLITE_HEADER: &[u8] = b"SQLite format 3\0";
pub const MAX_BACKUP_SIZE: usize = 512 * 1024 * 1024;
const MAX_ENCRYPTED_SIZE: u64 = MAX_BACKUP_SIZE as u64 + 1024 * 1024;
const SCRYPT_WORK_FACTOR: u8 = 18;

pub fn is_encrypted(bytes: &[u8]) -> Result<bool, String> {
    if bytes.starts_with(AGE_HEADER) {
        Ok(true)
    } else if bytes.starts_with(SQLITE_HEADER) {
        Ok(false)
    } else {
        Err("This is not a supported Notra backup".into())
    }
}

pub fn encrypt(bytes: &[u8], password: String) -> Result<Vec<u8>, String> {
    validate_password(&password)?;
    if bytes.len() > MAX_BACKUP_SIZE {
        return Err("This backup exceeds the current 512 MiB desktop limit".into());
    }
    let mut recipient = age::scrypt::Recipient::new(SecretString::from(password));
    recipient.set_work_factor(SCRYPT_WORK_FACTOR);
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .map_err(|e| format!("Cannot encrypt backup: {e}"))?;
    let mut output = Vec::new();
    let mut writer = encryptor
        .wrap_output(&mut output)
        .map_err(|e| e.to_string())?;
    writer.write_all(bytes).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(output)
}

pub fn decrypt(bytes: &[u8], password: String) -> Result<Vec<u8>, String> {
    validate_password(&password)?;
    if bytes.len() as u64 > MAX_ENCRYPTED_SIZE {
        return Err("This encrypted backup exceeds the current 512 MiB desktop limit".into());
    }
    let decryptor =
        age::Decryptor::new(bytes).map_err(|e| format!("Cannot read encrypted backup: {e}"))?;
    if !decryptor.is_scrypt() {
        return Err("This backup is not protected with a passphrase".into());
    }
    let mut identity = age::scrypt::Identity::new(SecretString::from(password));
    identity.set_max_work_factor(SCRYPT_WORK_FACTOR);
    let mut reader = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|e| format!("Cannot unlock backup. Check the passphrase and file: {e}"))?
        .take(MAX_BACKUP_SIZE as u64 + 1);
    let mut plaintext = Vec::new();
    reader
        .read_to_end(&mut plaintext)
        .map_err(|_| "Cannot unlock backup. The file may be damaged.".to_string())?;
    if plaintext.len() > MAX_BACKUP_SIZE {
        return Err("This backup exceeds the current 512 MiB desktop limit".into());
    }
    Ok(plaintext)
}

fn validate_password(password: &str) -> Result<(), String> {
    if password.is_empty() {
        return Err("Enter a backup passphrase".into());
    }
    if password.len() > 1024 {
        return Err("Backup passphrase is too long".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_backup_round_trip_rejects_wrong_key_and_corruption() {
        let input = b"SQLite format 3\0private note";
        let encrypted = encrypt(input, "correct horse battery".into()).unwrap();
        assert!(is_encrypted(&encrypted).unwrap());
        assert!(!encrypted.windows(input.len()).any(|part| part == input));
        assert_eq!(
            decrypt(&encrypted, "correct horse battery".into()).unwrap(),
            input
        );
        assert!(decrypt(&encrypted, "wrong passphrase".into()).is_err());
        let mut damaged = encrypted;
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        assert!(decrypt(&damaged, "correct horse battery".into()).is_err());
        assert!(!is_encrypted(input).unwrap());
        assert!(is_encrypted(b"not a backup").is_err());
        assert!(encrypt(input, String::new()).is_err());
    }
}
