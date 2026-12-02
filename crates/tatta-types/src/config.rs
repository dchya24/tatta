use serde::{Deserialize, Serialize};

/// Konfigurasi provider AI. API key TIDAK disimpan di sini; ia hidup di OS keychain
/// dan dirujuk lewat `key_ref`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiProviderConfig {
    pub provider: String,
    pub model: String,
    pub key_ref: String,
}

/// Profil proxy yang diunggah ke AI untuk analisis. Angka bersifat konfigurasi karena
/// trade-off kualitas visual vs biaya token (PRD §6.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProxyProfile {
    pub height: u32,
    pub fps: f32,
    pub audio_bitrate_kbps: u32,
}

impl Default for ProxyProfile {
    fn default() -> Self {
        Self {
            height: 360,
            fps: 1.0,
            audio_bitrate_kbps: 64,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleStyle {
    pub font: String,
    pub size_px: u32,
    pub primary_color: String,
    pub highlight_color: String,
    pub outline_px: u32,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            font: "Inter".into(),
            size_px: 72,
            primary_color: "#FFFFFF".into(),
            highlight_color: "#FFD400".into(),
            outline_px: 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub clip_count: u32,
    pub min_clip_secs: u32,
    pub max_clip_secs: u32,
    pub subtitle: SubtitleStyle,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            width: 1080,
            height: 1920,
            fps: 30,
            clip_count: 3,
            min_clip_secs: 20,
            max_clip_secs: 90,
            subtitle: SubtitleStyle::default(),
        }
    }
}

/// Strategi reframe 9:16 (PRD §6.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReframeMode {
    /// Crop mengikuti subjek bila wajah cukup sering terdeteksi, jika tidak blur-fit.
    #[default]
    Auto,
    /// Selalu crop mengikuti subjek (tengah bila tidak ada wajah).
    Crop,
    /// Video penuh di tengah dengan latar blur.
    BlurFit,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub ai: Option<AiProviderConfig>,
    pub proxy: ProxyProfile,
    pub export: ExportSettings,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_vertical_1080p() {
        let c = AppConfig::default();
        assert_eq!((c.export.width, c.export.height), (1080, 1920));
        assert!(c.export.min_clip_secs < c.export.max_clip_secs);
    }
}
