use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

const KEYCHAIN_SERVICE: &str = "dev.opengrip.credentials";

/// User-selectable credential storage backend (mirrors DataGrip's Password Settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PasswordStorageBackend {
    /// AES-256-GCM encrypted local vault (`chmod 600`), zero OS Keychain prompts across rebuilds.
    #[default]
    LocalVault,
    /// Native OS credential store (macOS Keychain, Linux Secret Service / libsecret, or Windows Credential Manager).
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
            "macos_keychain"
            | "os_keychain"
            | "linux_secret_service"
            | "windows_credential_manager" => Self::MacOsKeychain,
            _ => Self::LocalVault,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LocalVault => "Local Encrypted Vault (AES-256-GCM)",
            Self::MacOsKeychain => {
                #[cfg(target_os = "macos")]
                {
                    "macOS Keychain"
                }
                #[cfg(target_os = "linux")]
                {
                    "Linux Secret Service (libsecret)"
                }
                #[cfg(target_os = "windows")]
                {
                    "Windows Credential Manager"
                }
                #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
                {
                    "System Keychain"
                }
            }
        }
    }

    pub fn os_backend_description() -> &'static str {
        #[cfg(target_os = "macos")]
        {
            "Credentials are loaded lazily from macOS Keychain only when connecting or editing."
        }
        #[cfg(target_os = "linux")]
        {
            "Credentials are stored in your desktop keyring via Linux Secret Service (libsecret / secret-tool)."
        }
        #[cfg(target_os = "windows")]
        {
            "Credentials are stored natively in Windows Credential Manager (CredWriteW / CredReadW)."
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            "Credentials are loaded lazily from the system credential store."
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

/// Build `secret-tool` arguments for Linux Secret Service (`libsecret`) operations.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn linux_store_args(account: &str) -> Vec<String> {
    vec![
        "store".to_string(),
        format!("--label=OpenGrip ({account})"),
        "service".to_string(),
        KEYCHAIN_SERVICE.to_string(),
        "account".to_string(),
        account.to_string(),
    ]
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn linux_lookup_args(account: &str) -> Vec<String> {
    vec![
        "lookup".to_string(),
        "service".to_string(),
        KEYCHAIN_SERVICE.to_string(),
        "account".to_string(),
        account.to_string(),
    ]
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn linux_clear_args(account: &str) -> Vec<String> {
    vec![
        "clear".to_string(),
        "service".to_string(),
        KEYCHAIN_SERVICE.to_string(),
        "account".to_string(),
        account.to_string(),
    ]
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_linux_lookup_output(success: bool, stdout: &[u8]) -> Option<String> {
    if !success {
        return None;
    }
    let text = String::from_utf8_lossy(stdout);
    let trimmed = text.strip_suffix('\n').unwrap_or(&text);
    let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Native Linux Secret Service (`libsecret`) credential store via `secret-tool`.
#[cfg(target_os = "linux")]
pub struct LinuxSecretService {
    program: String,
}

#[cfg(target_os = "linux")]
impl LinuxSecretService {
    pub fn new() -> Self {
        Self {
            program: "secret-tool".to_string(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_program(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
        }
    }
}

#[cfg(target_os = "linux")]
impl Default for LinuxSecretService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "linux")]
impl SecretStore for LinuxSecretService {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        use std::io::Write as _;
        use std::process::{Command, Stdio};

        let mut child = Command::new(&self.program)
            .args(linux_store_args(account))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| {
                "Failed to launch `secret-tool` (install libsecret-tools or switch to Local Encrypted Vault)"
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(secret.as_bytes())
                .context("Failed to write secret to secret-tool stdin")?;
        }
        let output = child
            .wait_with_output()
            .context("Failed waiting for secret-tool store")?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(anyhow!(
                "Linux Secret Service store failed for {account}: {err}"
            ));
        }
        Ok(())
    }

    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        use std::process::Command;

        let output = match Command::new(&self.program)
            .args(linux_lookup_args(account))
            .output()
        {
            Ok(out) => out,
            Err(err) => {
                tracing::warn!("Linux Secret Service lookup failed for {account}: {err}");
                return Ok(None);
            }
        };
        Ok(parse_linux_lookup_output(
            output.status.success(),
            &output.stdout,
        ))
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        use std::process::Command;

        let output = Command::new(&self.program)
            .args(linux_clear_args(account))
            .output()
            .with_context(|| {
                "Failed to launch `secret-tool` (install libsecret-tools or switch to Local Encrypted Vault)"
            })?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if !err.is_empty() {
                return Err(anyhow!(
                    "Linux Secret Service delete failed for {account}: {err}"
                ));
            }
        }
        Ok(())
    }

    fn backend(&self) -> PasswordStorageBackend {
        PasswordStorageBackend::MacOsKeychain
    }
}

/// Format the generic target name stored in Windows Credential Manager.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_target_name(account: &str) -> String {
    format!("{KEYCHAIN_SERVICE}/{account}")
}

/// Encode a UTF-8 string as a NUL-terminated UTF-16 buffer for Win32 wide APIs.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn encode_utf16_nul(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Native Windows Credential Manager store using Win32 `advapi32` APIs.
#[cfg(target_os = "windows")]
pub struct WindowsCredentialManager;

#[cfg(target_os = "windows")]
mod win_cred_ffi {
    use std::ffi::c_void;

    pub const CRED_TYPE_GENERIC: u32 = 1;
    pub const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
    pub const ERROR_NOT_FOUND: i32 = 1168;

    #[repr(C)]
    pub struct FILETIME {
        pub dw_low_date_time: u32,
        pub dw_high_date_time: u32,
    }

    #[repr(C)]
    pub struct CREDENTIALW {
        pub flags: u32,
        pub cred_type: u32,
        pub target_name: *mut u16,
        pub comment: *mut u16,
        pub last_written: FILETIME,
        pub credential_blob_size: u32,
        pub credential_blob: *mut u8,
        pub persist: u32,
        pub attribute_count: u32,
        pub attributes: *mut c_void,
        pub target_alias: *mut u16,
        pub user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub fn CredWriteW(credential: *const CREDENTIALW, flags: u32) -> i32;
        pub fn CredReadW(
            target_name: *const u16,
            cred_type: u32,
            flags: u32,
            credential: *mut *mut CREDENTIALW,
        ) -> i32;
        pub fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;
        pub fn CredFree(buffer: *const c_void);
    }
}

#[cfg(target_os = "windows")]
impl SecretStore for WindowsCredentialManager {
    fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        let mut target = encode_utf16_nul(&windows_target_name(account));
        let mut user = encode_utf16_nul(account);
        let mut blob = secret.as_bytes().to_vec();
        let blob_size = u32::try_from(blob.len())
            .context("Secret exceeds Windows Credential Manager maximum size")?;

        let cred = win_cred_ffi::CREDENTIALW {
            flags: 0,
            cred_type: win_cred_ffi::CRED_TYPE_GENERIC,
            target_name: target.as_mut_ptr(),
            comment: std::ptr::null_mut(),
            last_written: win_cred_ffi::FILETIME {
                dw_low_date_time: 0,
                dw_high_date_time: 0,
            },
            credential_blob_size: blob_size,
            credential_blob: if blob.is_empty() {
                std::ptr::null_mut()
            } else {
                blob.as_mut_ptr()
            },
            persist: win_cred_ffi::CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: std::ptr::null_mut(),
            target_alias: std::ptr::null_mut(),
            user_name: user.as_mut_ptr(),
        };

        let ok = unsafe { win_cred_ffi::CredWriteW(&cred, 0) };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            return Err(anyhow!(
                "Windows Credential Manager write failed for {account}: {err}"
            ));
        }
        Ok(())
    }

    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        let target = encode_utf16_nul(&windows_target_name(account));
        let mut cred_ptr: *mut win_cred_ffi::CREDENTIALW = std::ptr::null_mut();

        let ok = unsafe {
            win_cred_ffi::CredReadW(
                target.as_ptr(),
                win_cred_ffi::CRED_TYPE_GENERIC,
                0,
                &mut cred_ptr,
            )
        };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(win_cred_ffi::ERROR_NOT_FOUND) {
                return Ok(None);
            }
            tracing::warn!("Windows Credential Manager read failed for {account}: {err}");
            return Ok(None);
        }

        let result = unsafe {
            let cred = &*cred_ptr;
            if cred.credential_blob.is_null() || cred.credential_blob_size == 0 {
                Ok(Some(String::new()))
            } else {
                let bytes = std::slice::from_raw_parts(
                    cred.credential_blob,
                    cred.credential_blob_size as usize,
                );
                Ok(Some(String::from_utf8_lossy(bytes).into_owned()))
            }
        };
        unsafe { win_cred_ffi::CredFree(cred_ptr.cast()) };
        result
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        let target = encode_utf16_nul(&windows_target_name(account));
        let ok = unsafe {
            win_cred_ffi::CredDeleteW(target.as_ptr(), win_cred_ffi::CRED_TYPE_GENERIC, 0)
        };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(win_cred_ffi::ERROR_NOT_FOUND) {
                return Ok(());
            }
            return Err(anyhow!(
                "Windows Credential Manager delete failed for {account}: {err}"
            ));
        }
        Ok(())
    }

    fn backend(&self) -> PasswordStorageBackend {
        PasswordStorageBackend::MacOsKeychain
    }
}

/// Runtime-switchable secret store supporting Local AES-256-GCM Vault (default, zero OS prompts)
/// and the native OS credential store (macOS Keychain, Linux Secret Service, or Windows Credential Manager).
pub struct SwitchableSecretStore {
    mode: RwLock<PasswordStorageBackend>,
    local_vault: Arc<dyn SecretStore>,
    keychain: Arc<dyn SecretStore>,
}

impl SwitchableSecretStore {
    pub fn new(dir: impl AsRef<Path>, initial: PasswordStorageBackend) -> Self {
        let local_vault: Arc<dyn SecretStore> = Arc::new(LocalEncryptedVault::open_in_dir(dir));
        #[cfg(target_os = "macos")]
        let keychain: Arc<dyn SecretStore> = Arc::new(MacOsKeychain);
        #[cfg(target_os = "linux")]
        let keychain: Arc<dyn SecretStore> = Arc::new(LinuxSecretService::new());
        #[cfg(target_os = "windows")]
        let keychain: Arc<dyn SecretStore> = Arc::new(WindowsCredentialManager);
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let keychain: Arc<dyn SecretStore> = Arc::clone(&local_vault);

        Self {
            mode: RwLock::new(initial),
            local_vault,
            keychain,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_backends(
        initial: PasswordStorageBackend,
        local_vault: Arc<dyn SecretStore>,
        keychain: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            mode: RwLock::new(initial),
            local_vault,
            keychain,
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
            PasswordStorageBackend::MacOsKeychain => self.keychain.set_secret(account, secret),
        }
    }

    fn get_secret(&self, account: &str) -> Result<Option<String>> {
        match self.active_mode() {
            PasswordStorageBackend::LocalVault => self.local_vault.get_secret(account),
            PasswordStorageBackend::MacOsKeychain => self.keychain.get_secret(account),
        }
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        match self.active_mode() {
            PasswordStorageBackend::LocalVault => self.local_vault.delete_secret(account),
            PasswordStorageBackend::MacOsKeychain => self.keychain.delete_secret(account),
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
    fn password_storage_backend_id_from_id_and_label() {
        assert_eq!(
            PasswordStorageBackend::default(),
            PasswordStorageBackend::LocalVault
        );
        assert_eq!(PasswordStorageBackend::LocalVault.id(), "local_vault");
        assert_eq!(PasswordStorageBackend::MacOsKeychain.id(), "macos_keychain");

        assert_eq!(
            PasswordStorageBackend::from_id("local_vault"),
            PasswordStorageBackend::LocalVault
        );
        assert_eq!(
            PasswordStorageBackend::from_id("macos_keychain"),
            PasswordStorageBackend::MacOsKeychain
        );
        assert_eq!(
            PasswordStorageBackend::from_id("unknown_backend"),
            PasswordStorageBackend::LocalVault
        );
        assert_eq!(
            PasswordStorageBackend::from_id(""),
            PasswordStorageBackend::LocalVault
        );

        assert!(
            PasswordStorageBackend::LocalVault
                .label()
                .contains("AES-256-GCM")
        );
        let os_label = PasswordStorageBackend::MacOsKeychain.label();
        #[cfg(target_os = "macos")]
        assert!(os_label.contains("Keychain"));
        #[cfg(target_os = "linux")]
        assert!(os_label.contains("Secret Service"));
        #[cfg(target_os = "windows")]
        assert!(os_label.contains("Credential Manager"));
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        assert!(!os_label.is_empty());
    }

    #[test]
    fn memory_secret_store_crud_and_default_backend() {
        let store = MemorySecretStore::default();
        assert_eq!(store.backend(), PasswordStorageBackend::LocalVault);
        store.set_backend(PasswordStorageBackend::MacOsKeychain);
        assert_eq!(store.backend(), PasswordStorageBackend::LocalVault);

        assert_eq!(store.get_secret("missing").unwrap(), None);
        store.set_secret("acct", "pw1").unwrap();
        assert_eq!(store.get_secret("acct").unwrap().as_deref(), Some("pw1"));

        store.set_secret("acct", "pw2").unwrap();
        assert_eq!(store.get_secret("acct").unwrap().as_deref(), Some("pw2"));

        store.delete_secret("acct").unwrap();
        assert_eq!(store.get_secret("acct").unwrap(), None);
        // Deleting missing key is a no-op
        store.delete_secret("acct").unwrap();
    }

    #[test]
    fn local_encrypted_vault_roundtrips_and_persists_encrypted() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = LocalEncryptedVault::open_in_dir(tmp.path());

        vault.set_secret("conn:1:db_password", "s3cr3t!").unwrap();
        assert_eq!(
            vault.get_secret("conn:1:db_password").unwrap().as_deref(),
            Some("s3cr3t!")
        );

        // Verify ciphertext on disk does NOT contain plaintext secret
        let raw = std::fs::read_to_string(vault.vault_path()).unwrap();
        assert!(!raw.contains("s3cr3t!"));

        // Re-open fresh instance from disk and decrypt
        let vault2 = LocalEncryptedVault::open_in_dir(tmp.path());
        assert_eq!(
            vault2.get_secret("conn:1:db_password").unwrap().as_deref(),
            Some("s3cr3t!")
        );

        vault2.delete_secret("conn:1:db_password").unwrap();
        assert_eq!(vault2.get_secret("conn:1:db_password").unwrap(), None);

        // Re-open after deletion confirms persistence
        let vault3 = LocalEncryptedVault::open_in_dir(tmp.path());
        assert_eq!(vault3.get_secret("conn:1:db_password").unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn local_encrypted_vault_enforces_0600_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let tmp = tempfile::tempdir().unwrap();
        let vault = LocalEncryptedVault::open_in_dir(tmp.path());
        vault.set_secret("k", "v").unwrap();

        let vault_mode = std::fs::metadata(vault.vault_path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let key_mode = std::fs::metadata(tmp.path().join("vault.key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(vault_mode, 0o600);
        assert_eq!(key_mode, 0o600);
    }

    #[test]
    fn local_encrypted_vault_uses_unique_nonces_and_multi_key_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = LocalEncryptedVault::open_in_dir(tmp.path());

        vault.set_secret("k1", "val1").unwrap();
        let env1: VaultEnvelope =
            serde_json::from_str(&std::fs::read_to_string(vault.vault_path()).unwrap()).unwrap();

        vault.set_secret("k2", "val2").unwrap();
        let env2: VaultEnvelope =
            serde_json::from_str(&std::fs::read_to_string(vault.vault_path()).unwrap()).unwrap();

        vault.set_secret("k1", "val1_updated").unwrap();
        let env3: VaultEnvelope =
            serde_json::from_str(&std::fs::read_to_string(vault.vault_path()).unwrap()).unwrap();

        assert_ne!(env1.nonce_b64, env2.nonce_b64);
        assert_ne!(env2.nonce_b64, env3.nonce_b64);
        assert_ne!(env1.nonce_b64, env3.nonce_b64);

        let reopened = LocalEncryptedVault::open_in_dir(tmp.path());
        assert_eq!(
            reopened.get_secret("k1").unwrap().as_deref(),
            Some("val1_updated")
        );
        assert_eq!(reopened.get_secret("k2").unwrap().as_deref(), Some("val2"));
    }

    #[test]
    fn local_encrypted_vault_delete_missing_noop_and_nested_dir_autocreate() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("a").join("b").join("vault_dir");
        let vault = LocalEncryptedVault::open_in_dir(&nested);

        // Deleting when vault doesn't exist is a no-op and does not create files
        vault.delete_secret("nonexistent").unwrap();
        assert!(!vault.vault_path().exists());

        // Setting auto-creates nested directories
        vault.set_secret("alpha", "secret").unwrap();
        assert!(vault.vault_path().exists());

        // Deleting a missing key when vault exists is a no-op
        let before = std::fs::read_to_string(vault.vault_path()).unwrap();
        vault.delete_secret("does_not_exist").unwrap();
        let after = std::fs::read_to_string(vault.vault_path()).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn local_encrypted_vault_load_map_unlocked_error_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = LocalEncryptedVault::open_in_dir(tmp.path());
        vault.set_secret("k", "v").unwrap();

        let orig_vault_json = std::fs::read_to_string(vault.vault_path()).unwrap();
        let orig_key = std::fs::read(&vault.key_path).unwrap();

        // 1. Tampered ciphertext
        let mut env: VaultEnvelope = serde_json::from_str(&orig_vault_json).unwrap();
        let mut ct = B64.decode(&env.ciphertext_b64).unwrap();
        ct[0] ^= 0xFF;
        env.ciphertext_b64 = B64.encode(&ct);
        std::fs::write(vault.vault_path(), serde_json::to_vec(&env).unwrap()).unwrap();
        assert!(vault.load_map_unlocked().is_err());

        // 2. Wrong key (valid 32 bytes, different from encryption key)
        std::fs::write(vault.vault_path(), &orig_vault_json).unwrap();
        let wrong_key = [0x42u8; 32];
        std::fs::write(&vault.key_path, B64.encode(wrong_key)).unwrap();
        assert!(vault.load_map_unlocked().is_err());

        // 3. Invalid key length (16 bytes instead of 32)
        std::fs::write(&vault.key_path, B64.encode([1u8; 16])).unwrap();
        let err = vault.load_map_unlocked().unwrap_err();
        assert!(err.to_string().contains("Invalid local vault key length"));

        // 4. Malformed base64 key
        std::fs::write(&vault.key_path, "!!!not-base64!!!").unwrap();
        assert!(vault.load_map_unlocked().is_err());

        // Restore valid key
        std::fs::write(&vault.key_path, &orig_key).unwrap();

        // 5. Invalid envelope JSON
        std::fs::write(vault.vault_path(), "{not json").unwrap();
        assert!(vault.load_map_unlocked().is_err());

        // 6. Malformed nonce base64
        let bad_nonce_b64 = VaultEnvelope {
            v: 1,
            nonce_b64: "%%%bad%%%".into(),
            ciphertext_b64: B64.encode(b"abc"),
        };
        std::fs::write(
            vault.vault_path(),
            serde_json::to_vec(&bad_nonce_b64).unwrap(),
        )
        .unwrap();
        assert!(vault.load_map_unlocked().is_err());

        // 7. Invalid nonce length (8 bytes instead of 12)
        let bad_nonce_len = VaultEnvelope {
            v: 1,
            nonce_b64: B64.encode([0u8; 8]),
            ciphertext_b64: B64.encode(b"abc"),
        };
        std::fs::write(
            vault.vault_path(),
            serde_json::to_vec(&bad_nonce_len).unwrap(),
        )
        .unwrap();
        let err = vault.load_map_unlocked().unwrap_err();
        assert!(err.to_string().contains("Invalid AES-GCM nonce length"));

        // 8. Malformed ciphertext base64
        let bad_ct_b64 = VaultEnvelope {
            v: 1,
            nonce_b64: B64.encode([0u8; 12]),
            ciphertext_b64: "@@@bad@@@".into(),
        };
        std::fs::write(vault.vault_path(), serde_json::to_vec(&bad_ct_b64).unwrap()).unwrap();
        assert!(vault.load_map_unlocked().is_err());

        // 9. Validly encrypted non-JSON payload
        let key_bytes = B64
            .decode(String::from_utf8_lossy(&orig_key).trim())
            .unwrap();
        let mut key_arr = [0u8; 32];
        key_arr.copy_from_slice(&key_bytes);
        let cipher = Aes256Gcm::new(&key_arr.into());
        let nonce = [7u8; 12];
        let bad_json_ct = cipher
            .encrypt(&nonce.into(), b"not-a-json-map".as_ref())
            .unwrap();
        let bad_payload_env = VaultEnvelope {
            v: 1,
            nonce_b64: B64.encode(nonce),
            ciphertext_b64: B64.encode(bad_json_ct),
        };
        std::fs::write(
            vault.vault_path(),
            serde_json::to_vec(&bad_payload_env).unwrap(),
        )
        .unwrap();
        let err = vault.load_map_unlocked().unwrap_err();
        assert!(
            err.to_string()
                .contains("Corrupted local vault JSON payload")
        );
    }

    #[test]
    fn switchable_secret_store_routes_between_backends() {
        let local = Arc::new(MemorySecretStore::default());
        let mock_keychain = Arc::new(MemorySecretStore::default());

        let switchable = SwitchableSecretStore::with_backends(
            PasswordStorageBackend::LocalVault,
            local.clone(),
            mock_keychain.clone(),
        );
        assert_eq!(switchable.backend(), PasswordStorageBackend::LocalVault);

        // Operations go to local vault
        switchable.set_secret("acct1", "local_pw").unwrap();
        assert_eq!(
            switchable.get_secret("acct1").unwrap().as_deref(),
            Some("local_pw")
        );
        assert_eq!(
            local.get_secret("acct1").unwrap().as_deref(),
            Some("local_pw")
        );
        assert_eq!(mock_keychain.get_secret("acct1").unwrap(), None);

        // Switch to MacOsKeychain mode (backed by mock, never touches host OS keychain)
        switchable.set_backend(PasswordStorageBackend::MacOsKeychain);
        assert_eq!(switchable.backend(), PasswordStorageBackend::MacOsKeychain);
        assert_eq!(switchable.get_secret("acct1").unwrap(), None);

        switchable.set_secret("acct1", "kc_pw").unwrap();
        assert_eq!(
            switchable.get_secret("acct1").unwrap().as_deref(),
            Some("kc_pw")
        );
        assert_eq!(
            mock_keychain.get_secret("acct1").unwrap().as_deref(),
            Some("kc_pw")
        );
        assert_eq!(
            local.get_secret("acct1").unwrap().as_deref(),
            Some("local_pw")
        );

        switchable.delete_secret("acct1").unwrap();
        assert_eq!(mock_keychain.get_secret("acct1").unwrap(), None);
        // Local vault unaffected
        assert_eq!(
            local.get_secret("acct1").unwrap().as_deref(),
            Some("local_pw")
        );

        // Switch back and delete from local vault
        switchable.set_backend(PasswordStorageBackend::LocalVault);
        switchable.delete_secret("acct1").unwrap();
        assert_eq!(local.get_secret("acct1").unwrap(), None);
    }

    #[test]
    fn default_secret_store_in_dir_works_in_local_vault_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let store = default_secret_store_in_dir(tmp.path(), PasswordStorageBackend::LocalVault);
        assert_eq!(store.backend(), PasswordStorageBackend::LocalVault);

        store.set_secret("k", "secret_val").unwrap();
        assert_eq!(
            store.get_secret("k").unwrap().as_deref(),
            Some("secret_val")
        );
        store.delete_secret("k").unwrap();
        assert_eq!(store.get_secret("k").unwrap(), None);
    }

    #[test]
    fn linux_and_windows_credential_helpers_format_and_parse_correctly() {
        assert_eq!(
            PasswordStorageBackend::from_id("os_keychain"),
            PasswordStorageBackend::MacOsKeychain
        );
        assert_eq!(
            PasswordStorageBackend::from_id("linux_secret_service"),
            PasswordStorageBackend::MacOsKeychain
        );
        assert_eq!(
            PasswordStorageBackend::from_id("windows_credential_manager"),
            PasswordStorageBackend::MacOsKeychain
        );
        assert!(!PasswordStorageBackend::os_backend_description().is_empty());

        let store_args = linux_store_args("conn:42:password");
        assert_eq!(store_args[0], "store");
        assert!(store_args[1].contains("conn:42:password"));
        assert_eq!(
            store_args[2..],
            ["service", KEYCHAIN_SERVICE, "account", "conn:42:password"]
        );

        assert_eq!(
            linux_lookup_args("conn:42:password"),
            vec![
                "lookup",
                "service",
                KEYCHAIN_SERVICE,
                "account",
                "conn:42:password"
            ]
        );
        assert_eq!(
            linux_clear_args("conn:42:password"),
            vec![
                "clear",
                "service",
                KEYCHAIN_SERVICE,
                "account",
                "conn:42:password"
            ]
        );

        assert_eq!(
            parse_linux_lookup_output(true, b"s3cr3t\n"),
            Some("s3cr3t".to_string())
        );
        assert_eq!(
            parse_linux_lookup_output(true, b"s3cr3t\r\n"),
            Some("s3cr3t".to_string())
        );
        assert_eq!(parse_linux_lookup_output(true, b""), None);
        assert_eq!(parse_linux_lookup_output(false, b"s3cr3t\n"), None);

        assert_eq!(
            windows_target_name("conn:42:password"),
            "dev.opengrip.credentials/conn:42:password"
        );
        let wide = encode_utf16_nul("abc");
        assert_eq!(wide, vec![b'a' as u16, b'b' as u16, b'c' as u16, 0]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_secret_service_crud_and_error_paths_with_mock_secret_tool() {
        use std::os::unix::fs::PermissionsExt as _;

        let tmp = tempfile::tempdir().unwrap();
        let store_file = tmp.path().join("mock_secret.txt");
        let script_path = tmp.path().join("mock-secret-tool.sh");
        let script = format!(
            "#!/usr/bin/env sh\n\
             set -eu\n\
             FILE=\"{}\"\n\
             case \"$1\" in\n\
               store)\n\
                 cat > \"$FILE\"\n\
                 ;;\n\
               lookup)\n\
                 if [ -f \"$FILE\" ]; then cat \"$FILE\"; printf '\\n'; else exit 1; fi\n\
                 ;;\n\
               clear)\n\
                 rm -f \"$FILE\"\n\
                 ;;\n\
             esac\n",
            store_file.display()
        );
        std::fs::write(&script_path, script).unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();

        let svc = LinuxSecretService::with_program(script_path.to_string_lossy().into_owned());
        assert_eq!(svc.backend(), PasswordStorageBackend::MacOsKeychain);
        assert_eq!(svc.get_secret("acct1").unwrap(), None);
        svc.set_secret("acct1", "linux_pw_123").unwrap();
        assert_eq!(
            svc.get_secret("acct1").unwrap().as_deref(),
            Some("linux_pw_123")
        );
        svc.delete_secret("acct1").unwrap();
        assert_eq!(svc.get_secret("acct1").unwrap(), None);

        // Missing binary returns Ok(None) on lookup and Err on store/delete
        let missing = LinuxSecretService::with_program("/nonexistent-secret-tool-binary");
        assert_eq!(missing.get_secret("acct1").unwrap(), None);
        assert!(missing.set_secret("acct1", "pw").is_err());
        assert!(missing.delete_secret("acct1").is_err());
    }
}
