//! Destination-scoped secrets. Scratch and tests never touch the OS vault.
use h_call::store::{Error, Result};
use std::collections::HashMap;
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;
pub struct Keys {
    profile: Option<String>,
    session: HashMap<String, Secret>,
}
pub const ELEVEN: &str = "ElevenLabs/v1/https://api.elevenlabs.io";

impl Keys {
    pub fn new(profile: Option<String>) -> Self {
        Self {
            profile,
            session: Default::default(),
        }
    }
    pub fn validated(input: &Secret) -> Result<&str> {
        let key = input.trim();
        if key.is_empty() || key.len() > 2048 || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::Invalid("Invalid key"));
        }
        Ok(key)
    }
    pub fn set(&mut self, scope: &str, input: Secret) -> Result<()> {
        let key = Self::validated(&input)?;
        if let Some(profile) = &self.profile {
            os::store(&target(profile, scope)?, key)?;
        } else {
            self.session
                .insert(scope.to_owned(), Secret::new(key.into()));
        }
        Ok(())
    }
    pub fn remove(&mut self, scope: &str) -> Result<()> {
        if let Some(profile) = &self.profile {
            os::delete(&target(profile, scope)?)?;
        }
        self.session.remove(scope);
        Ok(())
    }
    pub fn get(&self, scope: &str) -> Result<Option<Secret>> {
        if let Some(profile) = &self.profile {
            os::read(&target(profile, scope)?)
        } else {
            Ok(self.session.get(scope).cloned())
        }
    }
}
// Credential Manager is case-insensitive. Preserve case-sensitive URL paths.
fn target(profile: &str, scope: &str) -> Result<Vec<u16>> {
    use std::fmt::Write;
    if profile.is_empty()
        || scope.is_empty()
        || profile.len() + scope.len() > 1200
        || profile.contains('\0')
    {
        return Err(Error::Invalid("Invalid credential destination"));
    }
    let mut name = String::from("H-next/");
    for byte in profile.bytes().chain([0]).chain(scope.bytes()) {
        write!(name, "{byte:02x}").unwrap()
    }
    Ok(name.encode_utf16().chain([0]).collect())
}

#[cfg(windows)]
mod os {
    use super::*;
    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::*;
    fn check(success: i32) -> Result<bool> {
        if success != 0 {
            return Ok(true);
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            return Ok(false);
        }
        Err(Error::Invalid("Windows Credential Manager is unavailable"))
    }
    pub(super) fn store(name: &[u16], data: &str) -> Result<()> {
        // WinCred copies these inputs during the call. Generic credentials
        // can store UTF-8 bytes and need no terminating NUL in the blob.
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            CredentialBlobSize: data.len() as u32,
            CredentialBlob: data.as_ptr().cast_mut(),
            ..Default::default()
        };
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err(Error::Invalid("Could not save credential"));
        }
        Ok(())
    }
    pub(super) fn delete(name: &[u16]) -> Result<()> {
        check(unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) })?;
        Ok(())
    }
    pub(super) fn read(name: &[u16]) -> Result<Option<Secret>> {
        let mut ptr = std::ptr::null_mut();
        if !check(unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) })? {
            return Ok(None);
        }
        // A successful CredReadW owns one contiguous allocation including
        // its blob. Copy before CredFree on both validation paths.
        let value = unsafe {
            let c = &*ptr;
            let decoded = if c.CredentialBlob.is_null()
                || c.CredentialBlobSize > CRED_MAX_CREDENTIAL_BLOB_SIZE
            {
                None
            } else {
                std::str::from_utf8(std::slice::from_raw_parts(
                    c.CredentialBlob,
                    c.CredentialBlobSize as usize,
                ))
                .ok()
                .filter(|s| !s.is_empty())
                .map(|s| Secret::new(s.into()))
            };
            CredFree(ptr.cast());
            decoded
        };
        value
            .map(Some)
            .ok_or(Error::Invalid("Invalid saved credential"))
    }
}
#[cfg(not(windows))]
mod os {
    use super::*;
    pub(super) fn store(_: &[u16], _: &str) -> Result<()> {
        Err(Error::Invalid("OS key storage unavailable"))
    }
    pub(super) fn delete(_: &[u16]) -> Result<()> {
        Err(Error::Invalid("OS key storage unavailable"))
    }
    pub(super) fn read(_: &[u16]) -> Result<Option<Secret>> {
        Ok(None)
    }
}

#[cfg(test)]
#[test]
fn destination_and_case_are_exact() {
    let mut keys = Keys::new(None);
    keys.set(ELEVEN, Secret::new("test-value".into())).unwrap();
    assert!(keys.get("changed").unwrap().is_none());
    assert_ne!(
        target("dev", "host/A").unwrap(),
        target("dev", "host/a").unwrap()
    );
    assert_ne!(
        target("dev", "host").unwrap(),
        target("personal", "host").unwrap()
    );
    keys.remove(ELEVEN).unwrap();
    assert!(keys.get(ELEVEN).unwrap().is_none());
}
