//! Deteksi binary eksternal (subprocess/sidecar, PRD §6.6).

use std::process::Command;

/// Binary eksternal yang dibutuhkan Tatta.
pub const REQUIRED_TOOLS: [&str; 2] = ["ffmpeg", "ffprobe"];
/// Binary opsional: `whisper-cli` untuk transkripsi/subtitle, `yt-dlp` untuk impor URL.
pub const OPTIONAL_TOOLS: [&str; 2] = ["whisper-cli", "yt-dlp"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolStatus {
    pub name: String,
    /// Baris versi pertama, atau `None` bila binary tidak ditemukan/gagal dijalankan.
    pub version: Option<String>,
}

fn version_args(name: &str) -> &'static [&'static str] {
    match name {
        "ffmpeg" | "ffprobe" => &["-version"],
        "whisper-cli" => &["--help"],
        _ => &["--version"],
    }
}

/// Menjalankan `<name> --version` dan mengambil baris pertama.
pub fn probe_tool(name: &str) -> ToolStatus {
    let version = Command::new(name)
        .args(version_args(name))
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .map(str::to_owned)
        });
    ToolStatus {
        name: name.to_owned(),
        version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_tool_reports_none() {
        assert_eq!(probe_tool("tatta-nonexistent-binary").version, None);
    }
}
