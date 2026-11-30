//! Refresh tokens in the OS secret store, keyed by Account.id (research R5).

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

/// The service name under which tokens are stored.
pub const SERVICE: &str = "astro-calendar";

/// Secret store failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    /// The store cannot be reached now (for example ksecretd has not started yet).
    Unavailable(String),
    /// Anything else.
    Other(String),
}

impl SecretError {
    /// Whether the next sync should try again.
    pub fn is_retryable(&self) -> bool {
        matches!(self, SecretError::Unavailable(_))
    }
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecretError::Unavailable(e) => write!(f, "secret store unavailable: {e}"),
            SecretError::Other(e) => write!(f, "secret store error: {e}"),
        }
    }
}

impl std::error::Error for SecretError {}

/// Where refresh tokens live.
pub trait SecretStore: Send + Sync {
    fn save(&self, account_id: i64, secret: &str) -> Result<(), SecretError>;
    fn load(&self, account_id: i64) -> Result<Option<String>, SecretError>;
    /// Deleting a missing entry is not an error.
    fn delete(&self, account_id: i64) -> Result<(), SecretError>;
}

fn user_for(account_id: i64) -> String {
    format!("account-{account_id}")
}

/// An in-memory store for tests.
#[derive(Default)]
pub struct MemorySecretStore {
    entries: Mutex<HashMap<i64, String>>,
    unavailable: bool,
}

impl MemorySecretStore {
    /// A store that always fails as if the Secret Service were not running.
    pub fn unavailable() -> MemorySecretStore {
        MemorySecretStore {
            entries: Mutex::default(),
            unavailable: true,
        }
    }

    fn check(&self) -> Result<(), SecretError> {
        if self.unavailable {
            Err(SecretError::Unavailable(
                "test store is unavailable".to_owned(),
            ))
        } else {
            Ok(())
        }
    }
}

impl SecretStore for MemorySecretStore {
    fn save(&self, account_id: i64, secret: &str) -> Result<(), SecretError> {
        self.check()?;
        self.entries
            .lock()
            .expect("lock")
            .insert(account_id, secret.to_owned());
        Ok(())
    }

    fn load(&self, account_id: i64) -> Result<Option<String>, SecretError> {
        self.check()?;
        Ok(self.entries.lock().expect("lock").get(&account_id).cloned())
    }

    fn delete(&self, account_id: i64) -> Result<(), SecretError> {
        self.check()?;
        self.entries.lock().expect("lock").remove(&account_id);
        Ok(())
    }
}

/// The OS store through `keyring-core`: Secret Service, Keychain or Credential Manager.
///
/// The platform store is selected on first use and again after a failure, because on Plasma
/// ksecretd may start after the daemon (research R5).
#[derive(Default)]
pub struct OsSecretStore {
    ready: Mutex<bool>,
}

impl OsSecretStore {
    pub fn new() -> OsSecretStore {
        OsSecretStore::default()
    }

    fn ensure(&self) -> Result<(), SecretError> {
        let mut ready = self.ready.lock().expect("lock");
        if *ready {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        let store = dbus_secret_service_keyring_store::Store::new();
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new();
        #[cfg(target_os = "windows")]
        let store = windows_native_keyring_store::Store::new();
        let store = store.map_err(|e| SecretError::Unavailable(e.to_string()))?;
        keyring_core::set_default_store(store);
        *ready = true;
        Ok(())
    }

    fn entry(&self, account_id: i64) -> Result<keyring_core::Entry, SecretError> {
        self.ensure()?;
        keyring_core::Entry::new(SERVICE, &user_for(account_id)).map_err(map_keyring)
    }
}

fn map_keyring(error: keyring_core::Error) -> SecretError {
    match error {
        keyring_core::Error::PlatformFailure(_) | keyring_core::Error::NoStorageAccess(_) => {
            SecretError::Unavailable(error.to_string())
        }
        other => SecretError::Other(other.to_string()),
    }
}

impl SecretStore for OsSecretStore {
    fn save(&self, account_id: i64, secret: &str) -> Result<(), SecretError> {
        self.entry(account_id)?
            .set_password(secret)
            .map_err(map_keyring)
    }

    fn load(&self, account_id: i64) -> Result<Option<String>, SecretError> {
        match self.entry(account_id)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_keyring(e)),
        }
    }

    fn delete(&self, account_id: i64) -> Result<(), SecretError> {
        match self.entry(account_id)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring(e)),
        }
    }
}
