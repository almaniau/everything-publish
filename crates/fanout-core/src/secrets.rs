//! Secret storage. Tokens and client secrets live only in the OS keychain
//! (macOS Keychain, Windows Credential Manager, Secret Service on Linux).
//! There is deliberately no plaintext or file-based fallback: if the keychain
//! is unavailable, the store fails closed.

use std::fmt;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Keychain service name shared by every entry this app writes.
pub const SERVICE: &str = "app.fanout.desktop";

/// Largest secret accepted. Windows Credential Manager caps a credential blob
/// at 2,560 bytes; enforcing it everywhere keeps behavior identical across OSes.
pub const MAX_SECRET_BYTES: usize = 2560;

/// A secret value. Never printed by `Debug`/`Display`; zeroed on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// Access the raw value. Call sites should be few and obvious.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

/// Every kind of secret the app stores, addressed by the owning row's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKey {
    ClientSecret(Uuid),
    AccessToken(Uuid),
    RefreshToken(Uuid),
    DpopKey(Uuid),
    AppPassword(Uuid),
    /// Used only by the keychain health check.
    HealthProbe,
}

impl SecretKey {
    /// The keychain "account"/"username" string for this key.
    pub fn entry_name(&self) -> String {
        match self {
            SecretKey::ClientSecret(id) => format!("cred:{id}:client_secret"),
            SecretKey::AccessToken(id) => format!("acct:{id}:access"),
            SecretKey::RefreshToken(id) => format!("acct:{id}:refresh"),
            SecretKey::DpopKey(id) => format!("acct:{id}:dpop_key"),
            SecretKey::AppPassword(id) => format!("acct:{id}:app_password"),
            SecretKey::HealthProbe => "health:probe".to_owned(),
        }
    }

    /// All token-bearing keys for a connected account, for disconnect.
    pub fn all_for_account(account_id: Uuid) -> [SecretKey; 4] {
        [
            SecretKey::AccessToken(account_id),
            SecretKey::RefreshToken(account_id),
            SecretKey::DpopKey(account_id),
            SecretKey::AppPassword(account_id),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    #[error("the OS keychain is unavailable: {0}")]
    Unavailable(String),
    #[error("secret is {len} bytes; the maximum is {max}")]
    TooLarge { len: usize, max: usize },
    #[error("secret is empty")]
    Empty,
    #[error("keychain operation failed: {0}")]
    Backend(String),
}

/// Storage for secrets. Implementations must be safe to share across threads.
pub trait SecretStore: Send + Sync {
    fn set(&self, key: &SecretKey, value: &SecretString) -> Result<(), SecretError>;
    fn get(&self, key: &SecretKey) -> Result<Option<SecretString>, SecretError>;
    /// Remove a secret. Deleting a missing secret succeeds.
    fn delete(&self, key: &SecretKey) -> Result<(), SecretError>;
}

/// Shared validation applied by every store before writing.
pub fn validate_secret(value: &SecretString) -> Result<(), SecretError> {
    let len = value.expose().len();
    if len == 0 {
        return Err(SecretError::Empty);
    }
    if len > MAX_SECRET_BYTES {
        return Err(SecretError::TooLarge {
            len,
            max: MAX_SECRET_BYTES,
        });
    }
    Ok(())
}

fn backend_error(e: keyring::Error) -> SecretError {
    match e {
        keyring::Error::NoDefaultStore | keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => {
            SecretError::Unavailable(e.to_string())
        }
        other => SecretError::Backend(other.to_string()),
    }
}

/// The real store, backed by the platform keychain.
pub struct KeychainSecretStore {
    service: String,
}

impl KeychainSecretStore {
    /// Open the platform keychain and prove it works with a write/read/delete
    /// round trip. Returns [`SecretError::Unavailable`] instead of degrading.
    pub fn open() -> Result<Self, SecretError> {
        Self::open_with_service(SERVICE)
    }

    /// Like [`open`](Self::open) with a custom service name (integration tests).
    pub fn open_with_service(service: &str) -> Result<Self, SecretError> {
        if let Err(e) = keyring::Entry::store_status() {
            return Err(SecretError::Unavailable(e.to_string()));
        }
        let store = Self {
            service: service.to_owned(),
        };
        store.health_check().map_err(|e| match e {
            SecretError::Unavailable(m) | SecretError::Backend(m) => SecretError::Unavailable(m),
            other => other,
        })?;
        Ok(store)
    }

    /// Write, read back, and delete a probe value.
    pub fn health_check(&self) -> Result<(), SecretError> {
        let probe = SecretString::new(format!("probe-{}", uuid::Uuid::now_v7()));
        self.set(&SecretKey::HealthProbe, &probe)?;
        let read = self.get(&SecretKey::HealthProbe)?;
        self.delete(&SecretKey::HealthProbe)?;
        if read.as_ref() != Some(&probe) {
            return Err(SecretError::Unavailable(
                "keychain did not return the probe value".into(),
            ));
        }
        Ok(())
    }

    fn entry(&self, key: &SecretKey) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(&self.service, &key.entry_name()).map_err(backend_error)
    }

    pub fn service(&self) -> &str {
        &self.service
    }
}

impl SecretStore for KeychainSecretStore {
    fn set(&self, key: &SecretKey, value: &SecretString) -> Result<(), SecretError> {
        validate_secret(value)?;
        // Raw UTF-8 bytes, not `set_password`: the Windows store widens passwords
        // to UTF-16, which halves the 2,560-byte Credential Manager limit.
        self.entry(key)?
            .set_secret(value.expose().as_bytes())
            .map_err(backend_error)
    }

    fn get(&self, key: &SecretKey) -> Result<Option<SecretString>, SecretError> {
        match self.entry(key)?.get_secret() {
            Ok(bytes) => String::from_utf8(bytes)
                .map(|v| Some(SecretString::new(v)))
                .map_err(|e| {
                    drop(Zeroizing::new(e.into_bytes()));
                    SecretError::Backend("stored secret is not valid UTF-8".into())
                }),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(backend_error(e)),
        }
    }

    fn delete(&self, key: &SecretKey) -> Result<(), SecretError> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(backend_error(e)),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use test_support::{FailingSecretStore, MemorySecretStore};

#[cfg(any(test, feature = "test-support"))]
mod test_support {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// In-memory store for tests. Applies the same validation as the keychain.
    #[derive(Default)]
    pub struct MemorySecretStore {
        entries: Mutex<HashMap<String, SecretString>>,
    }

    impl MemorySecretStore {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn len(&self) -> usize {
            self.entries.lock().map(|m| m.len()).unwrap_or(0)
        }

        pub fn is_empty(&self) -> bool {
            self.len() == 0
        }
    }

    impl MemorySecretStore {
        fn map(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, SecretString>>, SecretError> {
            self.entries.lock().map_err(|_| SecretError::Backend("poisoned".into()))
        }
    }

    impl SecretStore for MemorySecretStore {
        fn set(&self, key: &SecretKey, value: &SecretString) -> Result<(), SecretError> {
            validate_secret(value)?;
            self.map()?.insert(key.entry_name(), value.clone());
            Ok(())
        }

        fn get(&self, key: &SecretKey) -> Result<Option<SecretString>, SecretError> {
            Ok(self.map()?.get(&key.entry_name()).cloned())
        }

        fn delete(&self, key: &SecretKey) -> Result<(), SecretError> {
            self.map()?.remove(&key.entry_name());
            Ok(())
        }
    }

    /// Store whose every operation fails, for rollback tests.
    #[derive(Default)]
    pub struct FailingSecretStore;

    impl SecretStore for FailingSecretStore {
        fn set(&self, _key: &SecretKey, _value: &SecretString) -> Result<(), SecretError> {
            Err(SecretError::Unavailable("test double".into()))
        }
        fn get(&self, _key: &SecretKey) -> Result<Option<SecretString>, SecretError> {
            Err(SecretError::Unavailable("test double".into()))
        }
        fn delete(&self, _key: &SecretKey) -> Result<(), SecretError> {
            Err(SecretError::Unavailable("test double".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> Uuid {
        Uuid::parse_str("01930000-0000-7000-8000-000000000001").expect("uuid")
    }

    #[test]
    fn entry_names_are_namespaced_and_distinct() {
        let i = id();
        let names: Vec<String> = [
            SecretKey::ClientSecret(i),
            SecretKey::AccessToken(i),
            SecretKey::RefreshToken(i),
            SecretKey::DpopKey(i),
            SecretKey::AppPassword(i),
            SecretKey::HealthProbe,
        ]
        .iter()
        .map(SecretKey::entry_name)
        .collect();
        assert_eq!(names[0], format!("cred:{i}:client_secret"));
        assert_eq!(names[1], format!("acct:{i}:access"));
        assert_eq!(names[2], format!("acct:{i}:refresh"));
        assert_eq!(names[3], format!("acct:{i}:dpop_key"));
        assert_eq!(names[4], format!("acct:{i}:app_password"));
        assert_eq!(names[5], "health:probe");
        let mut dedup = names.clone();
        dedup.sort();
        dedup.dedup();
        assert_eq!(dedup.len(), names.len());
    }

    #[test]
    fn debug_never_prints_the_value() {
        let s = SecretString::new("hunter2-super-secret");
        assert_eq!(format!("{s:?}"), "SecretString([REDACTED])");
        assert_eq!(s.expose(), "hunter2-super-secret");
    }

    #[test]
    fn validation_limits() {
        assert_eq!(validate_secret(&SecretString::new("")), Err(SecretError::Empty));
        assert!(validate_secret(&SecretString::new("x".repeat(MAX_SECRET_BYTES))).is_ok());
        assert_eq!(
            validate_secret(&SecretString::new("x".repeat(MAX_SECRET_BYTES + 1))),
            Err(SecretError::TooLarge {
                len: MAX_SECRET_BYTES + 1,
                max: MAX_SECRET_BYTES
            })
        );
        // Limit is in bytes, not chars.
        let multibyte = "\u{00e9}".repeat(MAX_SECRET_BYTES / 2 + 1);
        assert!(matches!(
            validate_secret(&SecretString::new(multibyte)),
            Err(SecretError::TooLarge { .. })
        ));
    }

    #[test]
    fn memory_store_round_trip_overwrite_delete() {
        let store = MemorySecretStore::new();
        let k = SecretKey::AccessToken(id());
        assert_eq!(store.get(&k), Ok(None));
        store.set(&k, &SecretString::new("one")).expect("set");
        assert_eq!(
            store.get(&k).expect("get").map(|s| s.expose().to_owned()),
            Some("one".into())
        );
        store.set(&k, &SecretString::new("two")).expect("overwrite");
        assert_eq!(
            store.get(&k).expect("get").map(|s| s.expose().to_owned()),
            Some("two".into())
        );
        assert_eq!(store.len(), 1);
        store.delete(&k).expect("delete");
        assert_eq!(store.get(&k), Ok(None));
        store.delete(&k).expect("delete is idempotent");
        assert!(store.is_empty());
    }

    #[test]
    fn memory_store_enforces_validation() {
        let store = MemorySecretStore::new();
        let k = SecretKey::ClientSecret(id());
        assert_eq!(store.set(&k, &SecretString::new("")), Err(SecretError::Empty));
        assert!(store.is_empty());
    }

    #[test]
    fn failing_store_fails_everything() {
        let s = FailingSecretStore;
        let k = SecretKey::HealthProbe;
        assert!(s.set(&k, &SecretString::new("v")).is_err());
        assert!(s.get(&k).is_err());
        assert!(s.delete(&k).is_err());
    }
}
