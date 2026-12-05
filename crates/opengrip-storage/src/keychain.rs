use anyhow::{Context, Result};
use std::collections::HashMap;
use std::sync::Mutex;

const KEYCHAIN_SERVICE: &str = "dev.opengrip.credentials";

pub trait SecretStore: Send + Sync {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()>;
    fn get_secret(&self, account: &str) -> Result<Option<String>>;
    fn delete_secret(&self, account: &str) -> Result<()>;
}

/// In-memory secret store used for unit tests and non-macOS fallbacks.
#[derive(Default)]
pub struct MemorySecretStore {
    entries: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemorySecretStore {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        let mut map = self
            .entries
            .lock()
            .map_err(|_| anyhow::anyhow!("Secret store lock poisoned"))?;
        map.insert(account.to_string(), secret.to_string());
        Ok(())
    }

    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        let map = self
            .entries
            .lock()
            .map_err(|_| anyhow::anyhow!("Secret store lock poisoned"))?;
        Ok(map.get(account).cloned())
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        let mut map = self
            .entries
            .lock()
            .map_err(|_| anyhow::anyhow!("Secret store lock poisoned"))?;
        map.remove(account);
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub struct MacOsKeychain;

#[cfg(target_os = "macos")]
impl SecretStore for MacOsKeychain {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        security_framework::passwords::set_generic_password(
            KEYCHAIN_SERVICE,
            account,
            secret.as_bytes(),
        )
        .with_context(|| format!("Failed to store secret in macOS Keychain for {account}"))
    }

    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        match security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, account) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(err) if err.code() == -25300 => Ok(None), // errSecItemNotFound
            Err(err) => {
                tracing::warn!("macOS Keychain read failed for {account}: {err}");
                Ok(None)
            }
        }
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        match security_framework::passwords::delete_generic_password(KEYCHAIN_SERVICE, account) {
            Ok(()) => Ok(()),
            Err(err) if err.code() == -25300 => Ok(()), // already deleted
            Err(err) => {
                Err(err).with_context(|| format!("Failed to delete Keychain item for {account}"))
            }
        }
    }
}

pub fn default_secret_store() -> std::sync::Arc<dyn SecretStore> {
    #[cfg(target_os = "macos")]
    {
        std::sync::Arc::new(MacOsKeychain)
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::sync::Arc::new(MemorySecretStore::default())
    }
}
