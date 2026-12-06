use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "dev.opengrip.credentials";

/// User-selectable credential storage backend (mirrors DataGrip's Password Settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PasswordStorageBackend {
    /// AES-256-GCM encrypted local vault (`chmod 600`), zero macOS Keychain prompts across rebuilds.
    #[default]
    LocalVault,
    /// Native macOS Keychain (per-item ACL).
    MacOsKeychain,
}

impl PasswordStorageBackend {
    pub fn id(self) -> &'static str {
        match self {
            Self::LocalVault => "local_vault",
            Self::MacOsKeychain => "macos_keychain",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "macos_keychain" => Self::MacOsKeychain,
            _ => Self::LocalVault,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LocalVault => "Local Encrypted Vault (AES-256-GCM)",
            Self::MacOsKeychain => "macOS Keychain",
        }
    }
}

pub trait SecretStore: Send + Sync {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()>;
    fn get_secret(&self, account: &str) -> Result<Option<String>>;
    fn delete_secret(&self, account: &str) -> Result<()>;
    fn backend(&self) -> PasswordStorageBackend {
        PasswordStorageBackend::LocalVault
    }
    fn set_backend(&self, _backend: PasswordStorageBackend) {}
}

/// In-memory secret store used for unit tests and ephemeral workspaces.
#[derive(Default)]
pub struct MemorySecretStore {
    entries: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemorySecretStore {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        let mut map = self
            .entries
            .lock()
            .map_err(|_| anyhow!("Secret store lock poisoned"))?;
        map.insert(account.to_string(), secret.to_string());
        Ok(())
    }

    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        let map = self
            .entries
            .lock()
            .map_err(|_| anyhow!("Secret store lock poisoned"))?;
        Ok(map.get(account).cloned())
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        let mut map = self
            .entries
            .lock()
            .map_err(|_| anyhow!("Secret store lock poisoned"))?;
        map.remove(account);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct VaultEnvelope {
    v: u8,
    nonce_b64: String,
    ciphertext_b64: String,
}

/// Local AES-256-GCM encrypted credentials vault stored with `0600` permissions in the
/// user's OpenGrip application support directory. Avoids macOS Keychain ACL prompts on launch
/// and across ad-hoc rebuilds while keeping passwords encrypted at rest.
pub struct LocalEncryptedVault {
    vault_path: PathBuf,
    key_path: PathBuf,
    cache: Mutex<Option<HashMap<String, String>>>,
}

impl LocalEncryptedVault {
    pub fn open_in_dir(dir: impl AsRef<Path>) -> Self {
        let dir = dir.as_ref();
        Self {
            vault_path: dir.join("vault.enc"),
            key_path: dir.join("vault.key"),
            cache: Mutex::new(None),
        }
    }

    pub fn vault_path(&self) -> &Path {
        &self.vault_path
    }

    fn load_or_create_key(&self) -> Result<[u8; 32]> {
        if self.key_path.exists() {
            let raw = std::fs::read(&self.key_path).with_context(|| {
                format!("Failed to read vault key at {}", self.key_path.display())
            })?;
            let decoded = B64
                .decode(String::from_utf8_lossy(&raw).trim())
                .context("Corrupted local vault key encoding")?;
            if decoded.len() == 32 {
                let mut key = [0u8; 32];
                key.copy_from_slice(&decoded);
                return Ok(key);
            }
            return Err(anyhow!("Invalid local vault key length"));
        }

        if let Some(parent) = self.key_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|e| anyhow!("OS CSPRNG error: {e}"))?;
        let encoded = B64.encode(key);
        write_private_file(&self.key_path, encoded.as_bytes())?;
        Ok(key)
    }

    fn load_map_unlocked(&self) -> Result<HashMap<String, String>> {
        if !self.vault_path.exists() {
            return Ok(HashMap::new());
        }
        let key = self.load_or_create_key()?;
        let data = std::fs::read_to_string(&self.vault_path)
            .with_context(|| format!("Failed to read vault at {}", self.vault_path.display()))?;
        let env: VaultEnvelope =
            serde_json::from_str(&data).context("Invalid local vault envelope JSON")?;
        let nonce_bytes = B64
            .decode(&env.nonce_b64)
            .context("Invalid vault nonce encoding")?;
        if nonce_bytes.len() != 12 {
            return Err(anyhow!("Invalid AES-GCM nonce length"));
        }
        let ciphertext = B64
            .decode(&env.ciphertext_b64)
            .context("Invalid vault ciphertext encoding")?;
        let cipher = Aes256Gcm::new(&key.into());
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&nonce_bytes);
        let plaintext = cipher
            .decrypt(&nonce.into(), ciphertext.as_ref())
            .map_err(|_| anyhow!("Failed to decrypt local credentials vault"))?;
        let map: HashMap<String, String> =
            serde_json::from_slice(&plaintext).context("Corrupted local vault JSON payload")?;
        Ok(map)
    }

    fn persist_map_unlocked(&self, map: &HashMap<String, String>) -> Result<()> {
        if let Some(parent) = self.vault_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let key = self.load_or_create_key()?;
        let plaintext = serde_json::to_vec(map)?;
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|e| anyhow!("OS CSPRNG error: {e}"))?;
        let cipher = Aes256Gcm::new(&key.into());
        let ciphertext = cipher
            .encrypt(&nonce.into(), plaintext.as_ref())
            .map_err(|_| anyhow!("Failed to encrypt local credentials vault"))?;
        let env = VaultEnvelope {
            v: 1,
            nonce_b64: B64.encode(nonce),
            ciphertext_b64: B64.encode(ciphertext),
        };
        let encoded = serde_json::to_vec_pretty(&env)?;
        write_private_file(&self.vault_path, &encoded)?;
        Ok(())
    }
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)
        .with_context(|| format!("Failed to write temp file {}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path)
        .with_context(|| format!("Failed to move {} into {}", tmp.display(), path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

impl SecretStore for LocalEncryptedVault {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        let mut guard = self
            .cache
            .lock()
            .map_err(|_| anyhow!("Local vault lock poisoned"))?;
        if guard.is_none() {
            *guard = Some(self.load_map_unlocked().unwrap_or_default());
        }
        if let Some(map) = guard.as_mut() {
            map.insert(account.to_string(), secret.to_string());
            self.persist_map_unlocked(map)?;
        }
        Ok(())
    }

    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        let mut guard = self
            .cache
            .lock()
            .map_err(|_| anyhow!("Local vault lock poisoned"))?;
        if guard.is_none() {
            *guard = Some(self.load_map_unlocked().unwrap_or_default());
        }
        Ok(guard.as_ref().and_then(|m| m.get(account).cloned()))
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        let mut guard = self
            .cache
            .lock()
            .map_err(|_| anyhow!("Local vault lock poisoned"))?;
        if guard.is_none() {
            *guard = Some(self.load_map_unlocked().unwrap_or_default());
        }
        if let Some(map) = guard.as_mut() {
            if map.remove(account).is_some() {
                self.persist_map_unlocked(map)?;
            }
        }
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

    fn backend(&self) -> PasswordStorageBackend {
        PasswordStorageBackend::MacOsKeychain
    }
}

/// Runtime-switchable secret store supporting Local AES-256-GCM Vault (default, zero Keychain
/// popups) and optional macOS Keychain mode.
pub struct SwitchableSecretStore {
    mode: RwLock<PasswordStorageBackend>,
    local_vault: Arc<LocalEncryptedVault>,
    #[cfg(target_os = "macos")]
    keychain: Arc<MacOsKeychain>,
}

impl SwitchableSecretStore {
    pub fn new(dir: impl AsRef<Path>, initial: PasswordStorageBackend) -> Self {
        Self {
            mode: RwLock::new(initial),
            local_vault: Arc::new(LocalEncryptedVault::open_in_dir(dir)),
            #[cfg(target_os = "macos")]
            keychain: Arc::new(MacOsKeychain),
        }
    }

    fn active_mode(&self) -> PasswordStorageBackend {
        *self
            .mode
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl SecretStore for SwitchableSecretStore {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        match self.active_mode() {
            PasswordStorageBackend::LocalVault => self.local_vault.set_secret(account, secret),
            PasswordStorageBackend::MacOsKeychain => {
                #[cfg(target_os = "macos")]
                {
                    self.keychain.set_secret(account, secret)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    self.local_vault.set_secret(account, secret)
                }
            }
        }
    }

    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        match self.active_mode() {
            PasswordStorageBackend::LocalVault => self.local_vault.get_secret(account),
            PasswordStorageBackend::MacOsKeychain => {
                #[cfg(target_os = "macos")]
                {
                    self.keychain.get_secret(account)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    self.local_vault.get_secret(account)
                }
            }
        }
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        match self.active_mode() {
            PasswordStorageBackend::LocalVault => self.local_vault.delete_secret(account),
            PasswordStorageBackend::MacOsKeychain => {
                #[cfg(target_os = "macos")]
                {
                    self.keychain.delete_secret(account)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    self.local_vault.delete_secret(account)
                }
            }
        }
    }

    fn backend(&self) -> PasswordStorageBackend {
        self.active_mode()
    }

    fn set_backend(&self, backend: PasswordStorageBackend) {
        if let Ok(mut guard) = self.mode.write() {
            *guard = backend;
        }
    }
}

pub fn default_secret_store_in_dir(
    dir: impl AsRef<Path>,
    backend: PasswordStorageBackend,
) -> Arc<dyn SecretStore> {
    Arc::new(SwitchableSecretStore::new(dir, backend))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_encrypted_vault_roundtrips_and_persists_encrypted() {
        let dir =
            std::env::temp_dir().join(format!("opengrip_vault_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let vault = LocalEncryptedVault::open_in_dir(&dir);
        vault.set_secret("conn:1:db_password", "s3cr3t!").unwrap();
        assert_eq!(
            vault.get_secret("conn:1:db_password").unwrap().as_deref(),
            Some("s3cr3t!")
        );

        // Verify ciphertext on disk does NOT contain plaintext secret
        let raw = std::fs::read_to_string(vault.vault_path()).unwrap();
        assert!(!raw.contains("s3cr3t!"));

        // Re-open fresh instance from disk and decrypt
        let vault2 = LocalEncryptedVault::open_in_dir(&dir);
        assert_eq!(
            vault2.get_secret("conn:1:db_password").unwrap().as_deref(),
            Some("s3cr3t!")
        );

        vault2.delete_secret("conn:1:db_password").unwrap();
        assert_eq!(vault2.get_secret("conn:1:db_password").unwrap(), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
