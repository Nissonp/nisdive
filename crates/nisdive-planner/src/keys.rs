use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    Io,
    Auth,
    Format,
}

pub trait SecretStore {
    fn store(&mut self, name: &str, secret: &str) -> Result<(), KeyError>;
    fn load(&mut self, name: &str) -> Result<Option<String>, KeyError>;
    fn names(&mut self) -> Result<Vec<String>, KeyError>;
}

pub struct AuthenticatedFileStore {
    path: PathBuf,
    key: [u8; 32],
}

impl AuthenticatedFileStore {
    pub fn create(directory: &Path) -> Result<Self, KeyError> {
        fs::create_dir_all(directory).map_err(|_| KeyError::Io)?;
        let key_path = directory.join("keystore.key");
        let key = if key_path.exists() {
            let bytes = fs::read(&key_path).map_err(|_| KeyError::Io)?;
            if bytes.len() != 32 {
                return Err(KeyError::Format);
            }
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            key
        } else {
            let mut key = [0u8; 32];
            getrandom::getrandom(&mut key).map_err(|_| KeyError::Io)?;
            write_private(&key_path, &key)?;
            key
        };
        Ok(Self {
            path: directory.join("keys.bin"),
            key,
        })
    }

    pub fn with_key(path: PathBuf, key: [u8; 32]) -> Self {
        Self { path, key }
    }
}

impl SecretStore for AuthenticatedFileStore {
    fn store(&mut self, name: &str, secret: &str) -> Result<(), KeyError> {
        if !name_ok(name) || secret.is_empty() || secret.len() > 512 {
            return Err(KeyError::Format);
        }
        let mut map = self.read_map()?.unwrap_or_default();
        map.insert(name.to_string(), Value::String(secret.to_string()));
        self.write_map(&map)
    }

    fn load(&mut self, name: &str) -> Result<Option<String>, KeyError> {
        let Some(map) = self.read_map()? else {
            return Ok(None);
        };
        match map.get(name) {
            Some(Value::String(secret)) => Ok(Some(secret.clone())),
            Some(_) => Err(KeyError::Format),
            None => Ok(None),
        }
    }

    fn names(&mut self) -> Result<Vec<String>, KeyError> {
        Ok(self
            .read_map()?
            .unwrap_or_default()
            .keys()
            .cloned()
            .collect())
    }
}

impl AuthenticatedFileStore {
    fn read_map(&self) -> Result<Option<Map<String, Value>>, KeyError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&self.path).map_err(|_| KeyError::Io)?;
        let plain = unseal(&self.key, &bytes)?;
        let value: Value = serde_json::from_slice(&plain).map_err(|_| KeyError::Format)?;
        match value {
            Value::Object(map) => Ok(Some(map)),
            _ => Err(KeyError::Format),
        }
    }

    fn write_map(&self, map: &Map<String, Value>) -> Result<(), KeyError> {
        let plain = serde_json::to_vec(&Value::Object(map.clone())).map_err(|_| KeyError::Format)?;
        let sealed = seal(&self.key, &plain)?;
        write_private(&self.path, &sealed)
    }
}

pub fn open_home_store(directory: &Path) -> Result<Box<dyn SecretStore>, KeyError> {
    #[cfg(windows)]
    {
        Ok(Box::new(crate::dpapi::DpapiStore::open(directory)?))
    }
    #[cfg(not(windows))]
    {
        Ok(Box::new(AuthenticatedFileStore::create(directory)?))
    }
}

pub(crate) fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_')
}

#[allow(dead_code)]
pub(crate) fn write_private_bytes(path: &Path, bytes: &[u8]) -> Result<(), KeyError> {
    write_private(path, bytes)
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), KeyError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| KeyError::Io)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|_| KeyError::Io)?;
    file.write_all(bytes).map_err(|_| KeyError::Io)?;
    file.sync_all().map_err(|_| KeyError::Io)?;
    Ok(())
}

fn seal(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, KeyError> {
    let mut nonce = [0u8; 16];
    getrandom::getrandom(&mut nonce).map_err(|_| KeyError::Io)?;
    let mut body = Vec::with_capacity(8 + 16 + 4 + plain.len());
    body.extend_from_slice(b"NISDIVE1");
    body.extend_from_slice(&nonce);
    body.extend_from_slice(&(plain.len() as u32).to_le_bytes());
    for (index, byte) in plain.iter().enumerate() {
        body.push(byte ^ keystream(key, &nonce, index));
    }
    let tag = hmac(key, &body);
    body.extend_from_slice(&tag);
    Ok(body)
}

fn unseal(key: &[u8; 32], bytes: &[u8]) -> Result<Vec<u8>, KeyError> {
    if bytes.len() < 8 + 16 + 4 + 32 || &bytes[..8] != b"NISDIVE1" {
        return Err(KeyError::Format);
    }
    let (body, tag) = bytes.split_at(bytes.len() - 32);
    if !constant_eq(&hmac(key, body), tag) {
        return Err(KeyError::Auth);
    }
    let nonce: [u8; 16] = body[8..24].try_into().map_err(|_| KeyError::Format)?;
    let len = u32::from_le_bytes(body[24..28].try_into().map_err(|_| KeyError::Format)?) as usize;
    let cipher = &body[28..];
    if cipher.len() != len {
        return Err(KeyError::Format);
    }
    let mut plain = Vec::with_capacity(len);
    for (index, byte) in cipher.iter().enumerate() {
        plain.push(byte ^ keystream(key, &nonce, index));
    }
    Ok(plain)
}

fn keystream(key: &[u8; 32], nonce: &[u8; 16], index: usize) -> u8 {
    let block = (index / 32) as u64;
    let mut hasher = Sha256::new();
    hasher.update(key);
    hasher.update(nonce);
    hasher.update(block.to_le_bytes());
    hasher.update(b"nisdive-keystream-v1");
    hasher.finalize()[index % 32]
}

fn hmac(key: &[u8; 32], message: &[u8]) -> [u8; 32] {
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for (index, byte) in key.iter().enumerate() {
        ipad[index] ^= byte;
        opad[index] ^= byte;
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner);
    let digest = outer.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn constant_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::{AuthenticatedFileStore, KeyError, SecretStore};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn round_trip_and_tamper_fail() {
        let dir = std::env::temp_dir().join(format!(
            "nisdive-keys-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut store = AuthenticatedFileStore::create(&dir).unwrap();
        store.store("openai", "sk-test-value").unwrap();
        assert_eq!(store.load("openai").unwrap().as_deref(), Some("sk-test-value"));
        assert_eq!(store.names().unwrap(), vec!["openai".to_string()]);
        let path = dir.join("keys.bin");
        let mut bytes = fs::read(&path).unwrap();
        let flip = bytes.len() - 40;
        bytes[flip] ^= 0x5a;
        fs::write(&path, &bytes).unwrap();
        let err = store.load("openai").unwrap_err();
        assert_eq!(err, KeyError::Auth);
        let text = fs::read(&path).unwrap();
        assert!(!text.windows(12).any(|window| window == b"sk-test-value"));
        let _ = fs::remove_dir_all(dir);
    }
}
