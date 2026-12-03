//! Penyimpanan rahasia (API key BYOK, PRD F-03). Nilai rahasia tidak pernah masuk log atau
//! pesan error.
//!
//! CLI memakai `EnvSecretStore` (variabel lingkungan); aplikasi desktop memakai `KeyringStore`
//! (keychain OS, fitur `keyring`). Trait ini sinkron: dari konteks async panggil lewat
//! `spawn_blocking` (keychain bisa memblokir sementara menunggu dialog OS).

use std::collections::HashMap;
use std::sync::Mutex;

use tatta_types::{TattaError, TattaResult};

/// Nama rahasia API key Gemini.
pub const GEMINI_API_KEY: &str = "gemini_api_key";

pub trait SecretStore: Send + Sync {
    /// `Ok(None)` bila belum tersimpan.
    fn get(&self, name: &str) -> TattaResult<Option<String>>;
    fn set(&self, name: &str, value: &str) -> TattaResult<()>;
    /// Menghapus rahasia; tidak error bila memang belum ada.
    fn delete(&self, name: &str) -> TattaResult<()>;
}

/// API key dari store; spasi di tepi dibuang, nilai kosong dianggap belum diatur.
pub fn load_api_key(store: &dyn SecretStore) -> TattaResult<String> {
    store
        .get(GEMINI_API_KEY)?
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
        .ok_or_else(|| TattaError::InvalidInput("API key Gemini belum diatur".into()))
}

/// Menyimpan API key (spasi di tepi dibuang). Nilai kosong ditolak.
pub fn save_api_key(store: &dyn SecretStore, key: &str) -> TattaResult<()> {
    let key = key.trim();
    if key.is_empty() {
        return Err(TattaError::InvalidInput("API key kosong".into()));
    }
    store.set(GEMINI_API_KEY, key)
}

/// Hanya-baca: rahasia `GEMINI_API_KEY` dibaca dari variabel lingkungan dengan nama yang sama
/// (huruf besar).
#[derive(Debug, Default)]
pub struct EnvSecretStore;

impl SecretStore for EnvSecretStore {
    fn get(&self, name: &str) -> TattaResult<Option<String>> {
        Ok(std::env::var(name.to_ascii_uppercase())
            .ok()
            .filter(|v| !v.trim().is_empty()))
    }

    fn set(&self, _: &str, _: &str) -> TattaResult<()> {
        Err(TattaError::InvalidInput(
            "variabel lingkungan tidak bisa diubah dari aplikasi".into(),
        ))
    }

    fn delete(&self, _: &str) -> TattaResult<()> {
        self.set("", "")
    }
}

/// Di memori (tes).
#[derive(Debug, Default)]
pub struct MemorySecretStore(Mutex<HashMap<String, String>>);

impl MemorySecretStore {
    fn map(&self) -> TattaResult<std::sync::MutexGuard<'_, HashMap<String, String>>> {
        self.0
            .lock()
            .map_err(|_| TattaError::Io("store rahasia rusak".into()))
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, name: &str) -> TattaResult<Option<String>> {
        Ok(self.map()?.get(name).cloned())
    }

    fn set(&self, name: &str, value: &str) -> TattaResult<()> {
        self.map()?.insert(name.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, name: &str) -> TattaResult<()> {
        self.map()?.remove(name);
        Ok(())
    }
}

/// Keychain OS lewat crate `keyring`.
#[cfg(feature = "keyring")]
pub struct KeyringStore {
    service: String,
}

#[cfg(feature = "keyring")]
impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, name: &str) -> TattaResult<keyring::Entry> {
        keyring::Entry::new(&self.service, name).map_err(keyring_err)
    }
}

/// Pesan error keychain tidak memuat nilai rahasia.
#[cfg(feature = "keyring")]
fn keyring_err(e: keyring::Error) -> TattaError {
    TattaError::Io(format!("keychain: {e}"))
}

#[cfg(feature = "keyring")]
impl SecretStore for KeyringStore {
    fn get(&self, name: &str) -> TattaResult<Option<String>> {
        match self.entry(name)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keyring_err(e)),
        }
    }

    fn set(&self, name: &str, value: &str) -> TattaResult<()> {
        self.entry(name)?.set_password(value).map_err(keyring_err)
    }

    fn delete(&self, name: &str) -> TattaResult<()> {
        match self.entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keyring_err(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip() {
        let s = MemorySecretStore::default();
        assert_eq!(s.get("a").unwrap(), None);
        s.set("a", "v1").unwrap();
        assert_eq!(s.get("a").unwrap().as_deref(), Some("v1"));
        s.set("a", "v2").unwrap();
        assert_eq!(s.get("a").unwrap().as_deref(), Some("v2"));
        s.delete("a").unwrap();
        s.delete("a").unwrap(); // idempoten
        assert_eq!(s.get("a").unwrap(), None);
    }

    #[test]
    fn api_key_helpers_trim_and_reject_blank() {
        let s = MemorySecretStore::default();
        assert!(load_api_key(&s).is_err());
        assert!(save_api_key(&s, "   ").is_err());
        save_api_key(&s, "  rahasia-uji \n").unwrap();
        assert_eq!(load_api_key(&s).unwrap(), "rahasia-uji");
        s.set(GEMINI_API_KEY, "  ").unwrap();
        assert!(load_api_key(&s).is_err());
    }

    #[test]
    fn env_store_is_read_only() {
        let s = EnvSecretStore;
        assert!(s.set(GEMINI_API_KEY, "x").is_err());
        assert!(s.delete(GEMINI_API_KEY).is_err());
        assert_eq!(s.get("tatta_nonexistent_secret").unwrap(), None);
    }

    #[test]
    fn errors_never_contain_the_secret() {
        let e = EnvSecretStore
            .set(GEMINI_API_KEY, "SUPER-RAHASIA")
            .unwrap_err();
        assert!(!e.to_string().contains("SUPER-RAHASIA"));
    }

    /// Manual: menyentuh keychain OS sungguhan. Jalankan dengan
    /// `cargo test -p tatta-core --features keyring -- --ignored keychain`.
    #[cfg(feature = "keyring")]
    #[test]
    #[ignore = "menyentuh keychain OS"]
    fn keychain_roundtrip() {
        let s = KeyringStore::new(format!("tatta-test-{}", std::process::id()));
        assert_eq!(s.get("k").unwrap(), None);
        s.set("k", "nilai-uji").unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("nilai-uji"));
        s.delete("k").unwrap();
        assert_eq!(s.get("k").unwrap(), None);
        s.delete("k").unwrap();
    }
}
