//! Pengaturan pengguna: API key Gemini (keychain OS) dan model terpilih (file JSON non-rahasia).
//!
//! Logika ini murni Rust tanpa Tauri agar bisa diuji tanpa webview. API key tidak pernah
//! dikembalikan ke UI: hanya status `has_key`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tatta_ai::{DEFAULT_MODEL, GeminiProvider, normalize_model_id};
use tatta_core::secrets::{self, SecretStore};
use tatta_types::{TattaError, TattaResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsStatus {
    pub has_key: bool,
    pub model: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ConfigFile {
    model: Option<String>,
}

pub struct Settings {
    secrets: Arc<dyn SecretStore>,
    config_path: PathBuf,
    // Menyerialkan baca-ubah-tulis file konfigurasi.
    lock: Mutex<()>,
}

impl Settings {
    pub fn new(secrets: Arc<dyn SecretStore>, config_path: PathBuf) -> Self {
        Self {
            secrets,
            config_path,
            lock: Mutex::new(()),
        }
    }

    fn read_config(&self) -> ConfigFile {
        // File rusak atau belum ada: pakai default, jangan menggagalkan aplikasi.
        std::fs::read(&self.config_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn model(&self) -> String {
        self.read_config()
            .model
            .map(|m| normalize_model_id(&m))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| DEFAULT_MODEL.to_owned())
    }

    pub fn status(&self) -> TattaResult<SettingsStatus> {
        let has_key = secrets::load_api_key(self.secrets.as_ref()).is_ok();
        Ok(SettingsStatus {
            has_key,
            model: self.model(),
        })
    }

    pub fn save_api_key(&self, key: &str) -> TattaResult<()> {
        secrets::save_api_key(self.secrets.as_ref(), key)
    }

    /// Keychain bisa dipakai: tulis, baca, hapus entri uji (tidak menyentuh API key).
    pub fn keychain_usable(&self) -> bool {
        const PROBE: &str = "tatta_probe";
        let ok = self.secrets.set(PROBE, "ok").is_ok()
            && matches!(self.secrets.get(PROBE), Ok(Some(v)) if v == "ok");
        let _ = self.secrets.delete(PROBE);
        ok
    }

    pub fn clear_api_key(&self) -> TattaResult<()> {
        self.secrets.delete(secrets::GEMINI_API_KEY)
    }

    /// Menyimpan model terpilih (dinormalkan ke ID huruf kecil tanpa `models/`).
    pub fn set_model(&self, model: &str) -> TattaResult<()> {
        let model = normalize_model_id(model);
        if model.is_empty() || model.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(TattaError::InvalidInput("nama model tidak valid".into()));
        }
        let _guard = self
            .lock
            .lock()
            .map_err(|_| TattaError::Io("kunci konfigurasi rusak".into()))?;
        if let Some(dir) = self.config_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(&ConfigFile { model: Some(model) })
            .map_err(|e| TattaError::Io(format!("serialisasi konfigurasi: {e}")))?;
        // Tulis atomik: file sementara lalu rename, agar crash tidak merusak konfigurasi.
        let tmp = self.config_path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, &self.config_path)?;
        Ok(())
    }

    /// Provider Gemini dengan key dari keychain; `InvalidInput` bila key belum diatur.
    pub fn provider(&self, model: &str) -> TattaResult<GeminiProvider> {
        let key = secrets::load_api_key(self.secrets.as_ref())?;
        Ok(GeminiProvider::new(key, model))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tatta_core::secrets::MemorySecretStore;

    fn settings(tag: &str) -> (Settings, PathBuf) {
        let dir = std::env::temp_dir().join(format!("tatta-desktop-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("config").join("config.json");
        (
            Settings::new(Arc::new(MemorySecretStore::default()), path),
            dir,
        )
    }

    #[test]
    fn status_reflects_key_and_defaults_model() {
        let (s, dir) = settings("status");
        assert_eq!(
            s.status().unwrap(),
            SettingsStatus {
                has_key: false,
                model: DEFAULT_MODEL.into()
            }
        );
        s.save_api_key("  rahasia  ").unwrap();
        assert!(s.status().unwrap().has_key);
        s.clear_api_key().unwrap();
        s.clear_api_key().unwrap(); // idempoten
        assert!(!s.status().unwrap().has_key);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn status_never_contains_the_key() {
        let (s, dir) = settings("nokey");
        s.save_api_key("SUPER-RAHASIA-123").unwrap();
        let json = serde_json::to_string(&s.status().unwrap()).unwrap();
        assert!(!json.contains("SUPER-RAHASIA"), "{json}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn blank_key_is_rejected() {
        let (s, dir) = settings("blank");
        assert!(matches!(
            s.save_api_key("   "),
            Err(TattaError::InvalidInput(_))
        ));
        assert!(!s.status().unwrap().has_key);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn model_is_normalized_and_persisted() {
        let (s, dir) = settings("model");
        s.set_model(" Models/Gemini-3.5-Flash-Lite ").unwrap();
        assert_eq!(s.model(), "gemini-3.5-flash-lite");
        // Instance baru dengan file yang sama membaca nilai tersimpan.
        let again = Settings::new(
            Arc::new(MemorySecretStore::default()),
            s.config_path.clone(),
        );
        assert_eq!(again.model(), "gemini-3.5-flash-lite");
        assert!(s.set_model("").is_err());
        assert!(s.set_model("dua kata").is_err());
        assert_eq!(s.model(), "gemini-3.5-flash-lite", "nilai lama tetap");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_config_falls_back_to_default() {
        let (s, dir) = settings("corrupt");
        std::fs::create_dir_all(s.config_path.parent().unwrap()).unwrap();
        std::fs::write(&s.config_path, b"{bukan json").unwrap();
        assert_eq!(s.model(), DEFAULT_MODEL);
        s.set_model("gemini-3.8-flash").unwrap(); // dan bisa ditimpa
        assert_eq!(s.model(), "gemini-3.8-flash");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn provider_requires_a_key() {
        let (s, dir) = settings("provider");
        assert!(matches!(
            s.provider("gemini-3.5-flash"),
            Err(TattaError::InvalidInput(_))
        ));
        s.save_api_key("k").unwrap();
        assert!(s.provider("gemini-3.5-flash").is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}
