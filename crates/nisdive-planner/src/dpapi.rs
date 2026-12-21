use std::path::{Path, PathBuf};

use crate::keys::{name_ok, KeyError, SecretStore};

/// Windows DPAPI wrapper. The software store in `keys.rs` is what tests use.
pub struct DpapiStore {
    path: PathBuf,
}

impl DpapiStore {
    pub fn open(directory: &Path) -> Result<Self, KeyError> {
        std::fs::create_dir_all(directory).map_err(|_| KeyError::Io)?;
        Ok(Self {
            path: directory.join("keys.dpapi"),
        })
    }
}

impl SecretStore for DpapiStore {
    fn store(&mut self, name: &str, secret: &str) -> Result<(), KeyError> {
        if !name_ok(name) || secret.is_empty() || secret.len() > 512 {
            return Err(KeyError::Format);
        }
        let mut map = self.read()?.unwrap_or_default();
        map.insert(name.to_string(), secret.to_string());
        let plain = serde_json::to_vec(&map).map_err(|_| KeyError::Format)?;
        let sealed = protect(&plain)?;
        crate::keys::write_private_bytes(&self.path, &sealed)
    }

    fn load(&mut self, name: &str) -> Result<Option<String>, KeyError> {
        let Some(map) = self.read()? else {
            return Ok(None);
        };
        Ok(map.get(name).cloned())
    }

    fn names(&mut self) -> Result<Vec<String>, KeyError> {
        Ok(self.read()?.unwrap_or_default().into_keys().collect())
    }
}

impl DpapiStore {
    fn read(&self) -> Result<Option<std::collections::BTreeMap<String, String>>, KeyError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let bytes = std::fs::read(&self.path).map_err(|_| KeyError::Io)?;
        let plain = unprotect(&bytes)?;
        serde_json::from_slice(&plain).map(Some).map_err(|_| KeyError::Format)
    }
}

fn protect(plain: &[u8]) -> Result<Vec<u8>, KeyError> {
    use std::ffi::c_void;
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: plain.len() as u32,
            pbData: plain.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(
            &input,
            windows::core::PCWSTR::null(),
            None,
            None,
            None,
            0,
            &mut output,
        )
        .map_err(|_| KeyError::Auth)?;
        let sealed = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
            output.pbData as *mut c_void,
        ));
        Ok(sealed)
    }
}

fn unprotect(bytes: &[u8]) -> Result<Vec<u8>, KeyError> {
    use std::ffi::c_void;
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            0,
            &mut output,
        )
        .map_err(|_| KeyError::Auth)?;
        let plain = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
            output.pbData as *mut c_void,
        ));
        Ok(plain)
    }
}
