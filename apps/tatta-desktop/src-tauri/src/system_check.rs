//! Pemeriksaan kesiapan sistem untuk layar "Persiapan": alat eksternal (ffmpeg dengan libx264
//! dan libass, whisper, yt-dlp), plugin GStreamer untuk pratinjau (Linux), dan keychain.
//! Pengurai keluaran dan pemilih perintah pemasangan murni agar teruji tanpa menjalankan proses.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckItem {
    pub id: &'static str,
    pub label: &'static str,
    pub ok: bool,
    /// Tanpa item ini job tidak bisa berjalan.
    pub required: bool,
    /// Dampak bila tidak ada (tampil saat `ok == false`).
    pub impact: &'static str,
    /// Versi terdeteksi (saat ini hanya yt-dlp).
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCheck {
    pub items: Vec<CheckItem>,
    /// Semua item wajib terpenuhi.
    pub ready: bool,
    /// Perintah pemasangan untuk distro/OS ini bila ada item yang kurang.
    pub install_command: Option<String>,
}

/// Baris `ffmpeg -encoders`/`-filters`: `<flags> <nama> ...`; apakah `name` terdaftar.
/// Baris judul ("Encoders:", "------") dan legenda tidak cocok karena flags-nya bukan huruf/titik.
pub fn lists_name(output: &str, name: &str) -> bool {
    output.lines().any(|l| {
        let mut it = l.split_whitespace();
        let (Some(flags), Some(n)) = (it.next(), it.next()) else {
            return false;
        };
        n == name && flags.len() >= 2 && flags.bytes().all(|b| b.is_ascii_alphabetic() || b == b'.')
    })
}

fn ffmpeg_output(arg: &str) -> String {
    Command::new("ffmpeg")
        .args(["-hide_banner", arg])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Plugin GStreamer yang dibutuhkan pratinjau MP4/H.264: file pustaka -> alasan.
pub const GST_PLUGIN_FILES: [&str; 3] = [
    "libgstisomp4.so",     // qtdemux (MP4)
    "libgstautodetect.so", // autoaudiosink
    "libgstlibav.so",      // avdec_h264, avdec_aac
];

pub fn gst_dirs() -> Vec<PathBuf> {
    [
        "/usr/lib/gstreamer-1.0",
        "/usr/lib64/gstreamer-1.0",
        "/usr/lib/x86_64-linux-gnu/gstreamer-1.0",
        "/usr/lib/aarch64-linux-gnu/gstreamer-1.0",
        "/usr/local/lib/gstreamer-1.0",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

/// Semua plugin pada `GST_PLUGIN_FILES` ada di salah satu `dirs`.
pub fn gst_plugins_present(dirs: &[PathBuf]) -> bool {
    GST_PLUGIN_FILES
        .iter()
        .all(|f| dirs.iter().any(|d| Path::new(d).join(f).is_file()))
}

/// Keluarga distro dari isi `/etc/os-release` (`ID` dan `ID_LIKE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Arch,
    Debian,
    Fedora,
    MacOs,
    Windows,
    Unknown,
}

pub fn family_from_os_release(text: &str) -> Family {
    let ids: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            matches!(k, "ID" | "ID_LIKE").then(|| v.trim_matches('"').to_ascii_lowercase())
        })
        .flat_map(|v| v.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .collect();
    let has = |names: &[&str]| ids.iter().any(|i| names.contains(&i.as_str()));
    if has(&["arch", "cachyos", "manjaro", "endeavouros"]) {
        Family::Arch
    } else if has(&["debian", "ubuntu", "linuxmint", "pop"]) {
        Family::Debian
    } else if has(&["fedora", "rhel", "centos"]) {
        Family::Fedora
    } else {
        Family::Unknown
    }
}

pub fn current_family() -> Family {
    if cfg!(target_os = "macos") {
        Family::MacOs
    } else if cfg!(target_os = "windows") {
        Family::Windows
    } else {
        std::fs::read_to_string("/etc/os-release")
            .map(|t| family_from_os_release(&t))
            .unwrap_or(Family::Unknown)
    }
}

/// Perintah pemasangan untuk item yang kurang; `None` bila tidak ada yang bisa dipasang lewat
/// paket sistem atau distro tidak dikenal.
pub fn install_command(family: Family, missing: &[&str]) -> Option<String> {
    let need = |id: &str| missing.contains(&id);
    let ffmpeg = need("ffmpeg") || need("x264") || need("libass");
    let gst = need("gstreamer");
    let keychain = need("keychain");
    if !(ffmpeg || gst || keychain) {
        return None;
    }
    let pick = |ff: &'static str, g: &'static str, k: &'static str| -> String {
        let mut p = Vec::new();
        if ffmpeg {
            p.push(ff);
        }
        if gst {
            p.push(g);
        }
        if keychain {
            p.push(k);
        }
        p.join(" ")
    };
    match family {
        Family::Arch => Some(format!(
            "sudo pacman -S {}",
            pick("ffmpeg", "gst-plugins-good gst-libav", "gnome-keyring")
        )),
        Family::Debian => Some(format!(
            "sudo apt install {}",
            pick(
                "ffmpeg",
                "gstreamer1.0-plugins-good gstreamer1.0-libav",
                "gnome-keyring"
            )
        )),
        Family::Fedora => Some(format!(
            "sudo dnf install {}  # ffmpeg (dengan x264) ada di RPM Fusion",
            pick(
                "ffmpeg",
                "gstreamer1-plugins-good gstreamer1-libav",
                "gnome-keyring"
            )
        )),
        Family::MacOs => ffmpeg.then(|| "brew install ffmpeg".to_owned()),
        Family::Windows => ffmpeg.then(|| "winget install ffmpeg".to_owned()),
        Family::Unknown => None,
    }
}

/// Merakit hasil dari fakta mentah (dipisah dari pengambilan fakta agar teruji).
pub struct Facts {
    pub ffmpeg: bool,
    pub ffprobe: bool,
    pub x264: bool,
    pub libass: bool,
    pub whisper: bool,
    /// Versi yt-dlp yang aktif; `None` = tidak ada.
    pub ytdlp: Option<String>,
    /// `None` = tidak relevan di platform ini (bukan Linux).
    pub gstreamer: Option<bool>,
    pub keychain: bool,
    pub family: Family,
}

pub fn assemble(f: &Facts) -> SystemCheck {
    let mut items = vec![
        CheckItem {
            id: "ffmpeg",
            label: "FFmpeg dan ffprobe",
            ok: f.ffmpeg && f.ffprobe,
            required: true,
            version: None,
            impact: "Tanpa FFmpeg, video tidak bisa dibaca, dipotong, atau dirender.",
        },
        CheckItem {
            id: "x264",
            label: "FFmpeg dengan encoder libx264",
            ok: f.x264,
            required: true,
            version: None,
            impact: "Render MP4 H.264 gagal (ffmpeg dibangun tanpa libx264).",
        },
        CheckItem {
            id: "libass",
            label: "FFmpeg dengan filter libass",
            ok: f.libass,
            required: false,
            version: None,
            impact: "Subtitle tidak bisa dibakar ke video.",
        },
        CheckItem {
            id: "keychain",
            label: "Keychain sistem (secret service)",
            ok: f.keychain,
            required: true,
            version: None,
            impact: "API key Gemini tidak bisa disimpan.",
        },
        CheckItem {
            id: "whisper",
            label: "Whisper (transkripsi lokal)",
            ok: f.whisper,
            required: false,
            version: None,
            impact: "Klip dibuat tanpa subtitle.",
        },
        CheckItem {
            id: "ytdlp",
            label: "yt-dlp",
            ok: f.ytdlp.is_some(),
            required: false,
            version: f.ytdlp.clone(),
            impact: "Impor dari URL YouTube tidak tersedia.",
        },
    ];
    if let Some(gst) = f.gstreamer {
        items.push(CheckItem {
            id: "gstreamer",
            label: "Plugin GStreamer (pratinjau video)",
            ok: gst,
            required: false,
            version: None,
            impact: "Pratinjau klip di aplikasi bisa hitam atau membuat tampilan macet.",
        });
    }
    let missing: Vec<&str> = items.iter().filter(|i| !i.ok).map(|i| i.id).collect();
    SystemCheck {
        ready: items.iter().all(|i| i.ok || !i.required),
        install_command: install_command(f.family, &missing),
        items,
    }
}

/// Mengumpulkan fakta dari mesin ini. `keychain` dan binary whisper/yt-dlp diberikan pemanggil
/// (lokasinya ditentukan `ToolPaths`, kunci lewat `Settings`).
pub fn gather(whisper: bool, ytdlp: Option<String>, keychain: bool) -> SystemCheck {
    let ffmpeg = tatta_core::tools::probe_tool("ffmpeg").version.is_some();
    let ffprobe = tatta_core::tools::probe_tool("ffprobe").version.is_some();
    let (x264, libass) = if ffmpeg {
        (
            lists_name(&ffmpeg_output("-encoders"), "libx264"),
            lists_name(&ffmpeg_output("-filters"), "ass"),
        )
    } else {
        (false, false)
    };
    assemble(&Facts {
        ffmpeg,
        ffprobe,
        x264,
        libass,
        whisper,
        ytdlp,
        gstreamer: cfg!(target_os = "linux").then(|| gst_plugins_present(&gst_dirs())),
        keychain,
        family: current_family(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENCODERS: &str = "Encoders:\n V..... = Video\n ------\n V....D libx264              libx264 H.264\n V....D h264_vaapi           H.264 (VAAPI)\n A....D aac                  AAC\n";
    const FILTERS: &str = "Filters:\n  T.. = Timeline support\n ... ass               V->V       Render ASS subtitles onto input video using the libass library.\n TS. asetpts           A->A       Set PTS\n";

    #[test]
    fn parses_encoder_and_filter_listings() {
        assert!(lists_name(ENCODERS, "libx264"));
        assert!(!lists_name(ENCODERS, "libx265"));
        assert!(lists_name(FILTERS, "ass"));
        assert!(!lists_name(FILTERS, "subtitles"));
        assert!(!lists_name("", "ass"));
        // Judul dan legenda bukan entri.
        assert!(!lists_name(ENCODERS, "Video"));
        assert!(!lists_name(ENCODERS, "Encoders:"));
    }

    #[test]
    fn detects_distro_family() {
        let cachy = "NAME=\"CachyOS Linux\"\nID=cachyos\nID_LIKE=arch\n";
        assert_eq!(family_from_os_release(cachy), Family::Arch);
        let ubuntu = "ID=ubuntu\nID_LIKE=debian\n";
        assert_eq!(family_from_os_release(ubuntu), Family::Debian);
        assert_eq!(family_from_os_release("ID=fedora\n"), Family::Fedora);
        assert_eq!(family_from_os_release("ID=nixos\n"), Family::Unknown);
        assert_eq!(family_from_os_release(""), Family::Unknown);
    }

    #[test]
    fn install_commands_only_list_what_is_missing() {
        assert_eq!(install_command(Family::Arch, &[]), None);
        assert_eq!(
            install_command(Family::Arch, &["gstreamer"]).as_deref(),
            Some("sudo pacman -S gst-plugins-good gst-libav")
        );
        assert_eq!(
            install_command(Family::Debian, &["x264", "libass", "gstreamer", "keychain"])
                .as_deref(),
            Some(
                "sudo apt install ffmpeg gstreamer1.0-plugins-good gstreamer1.0-libav gnome-keyring"
            )
        );
        assert!(
            install_command(Family::Fedora, &["ffmpeg"])
                .unwrap()
                .contains("RPM Fusion")
        );
        assert_eq!(install_command(Family::MacOs, &["gstreamer"]), None);
        assert_eq!(install_command(Family::Unknown, &["ffmpeg"]), None);
    }

    fn ok_facts() -> Facts {
        Facts {
            ffmpeg: true,
            ffprobe: true,
            x264: true,
            libass: true,
            whisper: true,
            ytdlp: Some("2026.11.23".into()),
            gstreamer: Some(true),
            keychain: true,
            family: Family::Arch,
        }
    }

    #[test]
    fn ready_depends_only_on_required_items() {
        let all = assemble(&ok_facts());
        assert!(all.ready && all.install_command.is_none());

        // Opsional hilang: tetap siap, tetapi ada saran pemasangan.
        let soft = assemble(&Facts {
            libass: false,
            gstreamer: Some(false),
            ..ok_facts()
        });
        assert!(soft.ready);
        assert!(soft.install_command.is_some());

        // Wajib hilang: tidak siap.
        for f in [
            Facts {
                ffmpeg: false,
                ..ok_facts()
            },
            Facts {
                x264: false,
                ..ok_facts()
            },
            Facts {
                keychain: false,
                ..ok_facts()
            },
        ] {
            assert!(!assemble(&f).ready);
        }
    }

    #[test]
    fn ytdlp_version_is_reported_and_missing_is_optional() {
        let a = assemble(&ok_facts());
        let y = a.items.iter().find(|i| i.id == "ytdlp").unwrap();
        assert!(y.ok);
        assert_eq!(y.version.as_deref(), Some("2026.11.23"));
        let b = assemble(&Facts {
            ytdlp: None,
            ..ok_facts()
        });
        let y = b.items.iter().find(|i| i.id == "ytdlp").unwrap();
        assert!(!y.ok && !y.required && y.version.is_none());
        assert!(b.ready);
    }

    #[test]
    fn gstreamer_item_absent_off_linux_and_plugins_probe_dirs() {
        let a = assemble(&Facts {
            gstreamer: None,
            ..ok_facts()
        });
        assert!(a.items.iter().all(|i| i.id != "gstreamer"));

        let dir = std::env::temp_dir().join(format!("tatta-gst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!gst_plugins_present(std::slice::from_ref(&dir)));
        for f in GST_PLUGIN_FILES {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        assert!(gst_plugins_present(std::slice::from_ref(&dir)));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Manual: mencetak hasil pemeriksaan pada mesin ini. `cargo test print_real -- --ignored --nocapture`
    #[test]
    #[ignore = "manual: tergantung mesin"]
    fn print_real() {
        let c = gather(true, Some("x".into()), true);
        println!("{}", serde_json::to_string_pretty(&c).unwrap());
    }
}
