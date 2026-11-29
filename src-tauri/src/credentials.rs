//! Provider secrets. Stored only in the OS credential store (macOS Keychain or Windows Credential Manager via
//! `keyring`). Never in the Tauri Store, SQLite, logs, or command results. There is no
//! plaintext fallback: if the OS store fails, saving fails.

use std::collections::HashMap;
use std::sync::Mutex;

pub const SERVICE: &str = "com.r0ju.dictationhud";

#[derive(Debug, PartialEq)]
pub enum CredentialError {
  Store(String),
  Verify,
}

impl std::fmt::Display for CredentialError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      CredentialError::Store(kind) => write!(f, "credential store error: {kind}"),
      CredentialError::Verify => write!(f, "credential could not be verified after saving"),
    }
  }
}

/// Minimal secret store interface so logic can be tested without the OS store.
pub trait SecretStore: Send + Sync {
  fn get(&self, name: &str) -> Option<String>;
  fn read(&self, name: &str) -> Result<Option<String>, CredentialError> {
    Ok(self.get(name))
  }
  fn read_for_edit(&self, name: &str) -> Result<Option<String>, CredentialError> {
    self.read(name)
  }
  fn set(&self, name: &str, secret: &str) -> Result<(), CredentialError>;
  fn delete(&self, name: &str) -> Result<(), CredentialError>;
}

/// Native credentials. macOS groups the keys under one Keychain access decision.
pub struct OsSecretStore {
  service: String,
  #[cfg(target_os = "macos")]
  cached_keys: Mutex<Option<HashMap<String, String>>>,
}

impl OsSecretStore {
  pub fn new(service: impl Into<String>) -> Self {
    Self {
      service: service.into(),
      #[cfg(target_os = "macos")]
      cached_keys: Mutex::new(None),
    }
  }

  fn entry(&self, name: &str) -> Result<keyring::Entry, CredentialError> {
    keyring::Entry::new(&self.service, name).map_err(|e| CredentialError::Store(error_kind(&e)))
  }
}

fn error_kind(e: &keyring::Error) -> String {
  // Variant name only; platform errors never contain the secret, but keep logs minimal.
  match e {
    keyring::Error::NoEntry => "no entry".into(),
    keyring::Error::PlatformFailure(_) => "platform failure".into(),
    keyring::Error::NoStorageAccess(_) => "no storage access".into(),
    keyring::Error::BadEncoding(_) => "bad encoding".into(),
    keyring::Error::TooLong(..) => "too long".into(),
    keyring::Error::Invalid(..) => "invalid".into(),
    keyring::Error::Ambiguous(_) => "ambiguous".into(),
    _ => "other".into(),
  }
}

// An ad hoc signed update can prompt for Keychain access again. Keep all provider keys in
// one protected login Keychain item so an update does not require a prompt for every key.
#[cfg(target_os = "macos")]
impl OsSecretStore {
  fn mac_keys(&self) -> Result<(keyring::Entry, HashMap<String, String>), CredentialError> {
    let entry = self.entry("provider-keys")?;
    let keys = match entry.get_password() {
      Ok(data) => serde_json::from_str(&data).map_err(|_| CredentialError::Store("invalid key data".into()))?,
      Err(keyring::Error::NoEntry) => HashMap::new(),
      Err(e) => return Err(CredentialError::Store(error_kind(&e))),
    };
    Ok((entry, keys))
  }
  fn update_mac_key(&self, name: &str, value: Option<&str>) -> Result<(), CredentialError> {
    static WRITER: Mutex<()> = Mutex::new(());
    let _lock = WRITER.lock().unwrap();
    let mut cache = self.cached_keys.lock().unwrap_or_else(|e| e.into_inner());
    *cache = None;
    let (entry, mut keys) = self.mac_keys()?;
    if let Some(secret) = value {
      keys.insert(name.to_owned(), secret.to_owned());
    } else if keys.remove(name).is_none() {
      *cache = Some(keys);
      return Ok(());
    }
    if keys.is_empty() {
      entry
        .delete_credential()
        .map_err(|e| CredentialError::Store(error_kind(&e)))?;
    } else {
      let data = serde_json::to_string(&keys).map_err(|_| CredentialError::Store("invalid key data".into()))?;
      entry
        .set_password(&data)
        .map_err(|e| CredentialError::Store(error_kind(&e)))?;
    }
    let (_, saved) = self.mac_keys()?;
    if saved.get(name).map(String::as_str) == value {
      *cache = Some(saved);
      Ok(())
    } else {
      Err(CredentialError::Verify)
    }
  }
}

#[cfg(target_os = "macos")]
impl SecretStore for OsSecretStore {
  fn get(&self, name: &str) -> Option<String> {
    self.read(name).ok().flatten()
  }
  fn read(&self, name: &str) -> Result<Option<String>, CredentialError> {
    // One access decision serves the provider pool and its status refreshes for this launch.
    let mut cache = self.cached_keys.lock().unwrap_or_else(|e| e.into_inner());
    if cache.is_none() {
      *cache = Some(self.mac_keys()?.1);
    }
    Ok(
      cache
        .as_ref()
        .and_then(|keys| keys.get(name))
        .filter(|v| !v.is_empty())
        .cloned(),
    )
  }
  fn read_for_edit(&self, name: &str) -> Result<Option<String>, CredentialError> {
    // Reconcile external Keychain edits before deciding whether a write is needed.
    let mut cache = self.cached_keys.lock().unwrap_or_else(|e| e.into_inner());
    *cache = None;
    let (_, keys) = self.mac_keys()?;
    let value = keys.get(name).filter(|v| !v.is_empty()).cloned();
    *cache = Some(keys);
    Ok(value)
  }
  fn set(&self, name: &str, secret: &str) -> Result<(), CredentialError> {
    self.update_mac_key(name, Some(secret))
  }
  fn delete(&self, name: &str) -> Result<(), CredentialError> {
    self.update_mac_key(name, None)
  }
}

#[cfg(not(target_os = "macos"))]
impl SecretStore for OsSecretStore {
  fn get(&self, name: &str) -> Option<String> {
    self.read(name).ok().flatten()
  }
  fn read(&self, name: &str) -> Result<Option<String>, CredentialError> {
    match self.entry(name)?.get_password() {
      Ok(s) => Ok(Some(s).filter(|s| !s.is_empty())),
      Err(keyring::Error::NoEntry) => Ok(None),
      Err(e) => Err(CredentialError::Store(error_kind(&e))),
    }
  }

  fn set(&self, name: &str, secret: &str) -> Result<(), CredentialError> {
    let entry = self.entry(name)?;
    entry
      .set_password(secret)
      .map_err(|e| CredentialError::Store(error_kind(&e)))?;
    // Read back so a silently failing store never reports success.
    match entry.get_password() {
      Ok(v) if v == secret => Ok(()),
      _ => Err(CredentialError::Verify),
    }
  }

  fn delete(&self, name: &str) -> Result<(), CredentialError> {
    match self.entry(name)?.delete_credential() {
      Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
      Err(e) => Err(CredentialError::Store(error_kind(&e))),
    }
  }
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemorySecretStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemorySecretStore {
  fn get(&self, name: &str) -> Option<String> {
    self.0.lock().unwrap().get(name).cloned()
  }
  fn set(&self, name: &str, secret: &str) -> Result<(), CredentialError> {
    self.0.lock().unwrap().insert(name.into(), secret.into());
    Ok(())
  }
  fn delete(&self, name: &str) -> Result<(), CredentialError> {
    self.0.lock().unwrap().remove(name);
    Ok(())
  }
}

/// Secret names used by the app.
pub mod names {
  pub const DEEPGRAM: &str = "deepgram";
  pub const OPENROUTER: &str = "openrouter";
  pub fn elevenlabs(key_id: &str) -> String {
    format!("elevenlabs:{key_id}")
  }
}

/// Legacy plaintext store keys (Tauri Store `prefs.json`) and their secure names.
pub const LEGACY_KEYS: &[(&str, &str)] = &[("deepgram_key", names::DEEPGRAM), ("openrouter_key", names::OPENROUTER)];
pub const LEGACY_ELEVENLABS_KEY: &str = "elevenlabs_key";

/// Moves one legacy plaintext secret into the secure store. Order matters: write secure, verify
/// by reading back, and only then report that the plaintext copy may be deleted.
/// Returns Ok(true) when the caller must delete the plaintext value.
pub fn migrate_secret(store: &dyn SecretStore, secure_name: &str, plaintext: &str) -> Result<bool, CredentialError> {
  if plaintext.trim().is_empty() {
    return Ok(true);
  }
  match store.get(secure_name) {
    // A secure value already exists (set by the user after the plaintext was written). Keep it.
    Some(_) => Ok(true),
    None => {
      store.set(secure_name, plaintext.trim())?;
      match store.get(secure_name) {
        Some(v) if v == plaintext.trim() => Ok(true),
        _ => Err(CredentialError::Verify),
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct FailingStore;
  impl SecretStore for FailingStore {
    fn get(&self, _: &str) -> Option<String> {
      None
    }
    fn set(&self, _: &str, _: &str) -> Result<(), CredentialError> {
      Err(CredentialError::Store("platform failure".into()))
    }
    fn delete(&self, _: &str) -> Result<(), CredentialError> {
      Ok(())
    }
  }

  #[test]
  fn migration_writes_then_allows_delete() {
    let s = MemorySecretStore::default();
    assert_eq!(migrate_secret(&s, names::DEEPGRAM, "  abc123  "), Ok(true));
    assert_eq!(s.get(names::DEEPGRAM).as_deref(), Some("abc123"));
  }

  #[test]
  fn migration_keeps_existing_secure_value() {
    let s = MemorySecretStore::default();
    s.set(names::OPENROUTER, "newer").unwrap();
    assert_eq!(migrate_secret(&s, names::OPENROUTER, "older"), Ok(true));
    assert_eq!(s.get(names::OPENROUTER).as_deref(), Some("newer"));
  }

  #[test]
  fn failed_secure_write_never_allows_plaintext_delete() {
    assert!(migrate_secret(&FailingStore, names::DEEPGRAM, "abc").is_err());
  }

  #[test]
  fn errors_do_not_contain_secrets() {
    let e = CredentialError::Store("platform failure".into()).to_string();
    assert!(!e.contains("abc"));
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn explicit_edit_refreshes_the_launch_cache_after_an_external_keychain_removal() {
    let service = format!("{SERVICE}.test-{}", uuid::Uuid::new_v4());
    let app = OsSecretStore::new(&service);
    app.set("fixture", "test-only").unwrap();
    assert!(app.get("fixture").is_some());
    OsSecretStore::new(&service).delete("fixture").unwrap();
    assert_eq!(app.read_for_edit("fixture").unwrap(), None);
    assert_eq!(app.get("fixture"), None);
  }

  /// Exercises the real Windows Credential Manager with an isolated test service name and
  /// removes the entry afterwards.
  #[test]
  #[cfg(any(windows, target_os = "macos"))]
  fn os_store_round_trip() {
    let store = OsSecretStore::new(format!("{SERVICE}.test-{}", uuid::Uuid::new_v4()));
    store.set("probe", "value-1").unwrap();
    assert_eq!(store.get("probe").as_deref(), Some("value-1"));
    store.set("probe", "value-2").unwrap();
    assert_eq!(store.get("probe").as_deref(), Some("value-2"));
    store.delete("probe").unwrap();
    assert_eq!(store.get("probe"), None);
    store.delete("probe").unwrap();
  }
}
