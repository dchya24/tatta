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
    /// Teks tebal.
    #[serde(default = "default_true")]
    pub bold: bool,
    /// Ubah semua teks menjadi huruf kapital.
    #[serde(default)]
    pub uppercase: bool,
    /// Latar kotak semi-transparan di belakang teks (menggantikan outline).
    #[serde(default)]
    pub box_background: bool,
}

fn default_true() -> bool {
    true
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        SubtitlePreset::Classic.style()
    }
}

/// Preset gaya subtitle (PRD F-09). Semua nilai bisa diubah lewat `SubtitleStyle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitlePreset {
    /// Putih dengan sorotan kuning dan outline tebal.
    #[default]
    Classic,
    /// Huruf kapital besar dengan sorotan hijau.
    Bold,
    /// Kecil dan tipis, sorotan biru muda.
    Minimal,
    /// Teks di atas kotak gelap semi-transparan.
    Boxed,
}

impl SubtitlePreset {
    pub const ALL: [SubtitlePreset; 4] = [Self::Classic, Self::Bold, Self::Minimal, Self::Boxed];

    pub fn style(self) -> SubtitleStyle {
        let base = |size_px, highlight: &str, outline_px| SubtitleStyle {
            font: "Inter".into(),
            size_px,
            primary_color: "#FFFFFF".into(),
            highlight_color: highlight.into(),
            outline_px,
            bold: true,
            uppercase: false,
            box_background: false,
        };
        match self {
            Self::Classic => base(72, "#FFD400", 6),
            Self::Bold => SubtitleStyle {
                uppercase: true,
                ..base(84, "#00FF85", 8)
            },
            Self::Minimal => SubtitleStyle {
                bold: false,
                ..base(56, "#7DD3FC", 3)
            },
            Self::Boxed => SubtitleStyle {
                box_background: true,
                ..base(64, "#FFD400", 12)
            },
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
