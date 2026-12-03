//! Pembaruan yt-dlp oleh pengguna (PRD M5): mengunduh biner mandiri resmi terbaru ke folder data
//! aplikasi, memverifikasi SHA-256 terhadap daftar checksum di rilis yang sama, memastikan biner
//! itu bisa dijalankan, lalu memasangnya secara atomik. Hanya berjalan atas permintaan pengguna.
//!
//! yt-dlp bawaan paket (mis. `/usr/bin`) tidak bisa menimpa dirinya sendiri tanpa root, jadi
//! salinan yang diperbarui disimpan terpisah dan dipilih lebih dulu oleh pencari alat.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tatta_types::{TattaError, TattaResult};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Lokasi rilis resmi terbaru (redirect ke versi terakhir).
pub const LATEST_BASE_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";

/// Nama file biner pada rilis untuk OS/arsitektur ini; `None` bila tidak didukung.
pub fn asset_name(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("yt-dlp_linux"),
        ("linux", "aarch64") => Some("yt-dlp_linux_aarch64"),
        ("macos", _) => Some("yt-dlp_macos"),
        ("windows", "x86_64") => Some("yt-dlp.exe"),
        _ => None,
    }
}

/// Nama file hasil pemasangan di folder tujuan.
pub fn installed_name(os: &str) -> &'static str {
    if os == "windows" {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    }
}

/// Mengambil hash untuk `asset` dari isi `SHA2-256SUMS` (`<hex>  <nama>` per baris).
pub fn parse_sums(text: &str, asset: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (hash, name) = (it.next()?, it.next()?);
        let name = name.trim_start_matches('*');
        (name == asset && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn net(e: reqwest::Error) -> TattaError {
    // Tanpa URL agar tidak membocorkan detail request ke log/pesan.
    TattaError::ExternalTool(format!("unduhan yt-dlp gagal: {}", e.without_url()))
}

async fn get_text(client: &reqwest::Client, url: &str) -> TattaResult<String> {
    let resp = client.get(url).send().await.map_err(net)?;
    if !resp.status().is_success() {
        return Err(TattaError::ExternalTool(format!(
            "unduhan yt-dlp gagal: HTTP {}",
            resp.status().as_u16()
        )));
    }
    resp.text().await.map_err(net)
}

/// Menjalankan `<bin> --version` dan mengambil baris pertama.
async fn version_of(bin: &Path) -> TattaResult<String> {
    let out = Command::new(bin)
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| TattaError::ExternalTool(format!("yt-dlp baru tidak bisa dijalankan: {e}")))?;
    let v = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned);
    match (out.status.success(), v) {
        (true, Some(v)) => Ok(v),
        _ => Err(TattaError::ExternalTool(
            "yt-dlp baru tidak lolos uji --version".into(),
        )),
    }
}

/// Mengunduh yt-dlp terbaru dari `base_url` ke `dest_dir`; mengembalikan (path, versi).
/// Berkas lama tidak disentuh sampai biner baru lolos checksum dan uji `--version`.
pub async fn download_latest(
    dest_dir: &Path,
    base_url: &str,
    os: &str,
    arch: &str,
) -> TattaResult<(PathBuf, String)> {
    let asset = asset_name(os, arch).ok_or_else(|| {
        TattaError::InvalidInput(format!("pembaruan yt-dlp belum didukung di {os}/{arch}"))
    })?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(net)?;

    // Checksum lebih dulu: tanpa daftar yang valid, tidak ada yang diunduh.
    let sums = get_text(&client, &format!("{base_url}/SHA2-256SUMS")).await?;
    let want = parse_sums(&sums, asset).ok_or_else(|| {
        TattaError::ExternalTool(format!("checksum untuk {asset} tidak ditemukan di rilis"))
    })?;

    std::fs::create_dir_all(dest_dir)?;
    let tmp = dest_dir.join(format!("{}.download", installed_name(os)));
    let result = download_verified(&client, &format!("{base_url}/{asset}"), &tmp, &want).await;
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    let version = match version_of(&tmp).await {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    };
    let dest = dest_dir.join(installed_name(os));
    std::fs::rename(&tmp, &dest)?;
    Ok((dest, version))
}

async fn download_verified(
    client: &reqwest::Client,
    url: &str,
    tmp: &Path,
    want_sha256: &str,
) -> TattaResult<()> {
    let mut resp = client.get(url).send().await.map_err(net)?;
    if !resp.status().is_success() {
        return Err(TattaError::ExternalTool(format!(
            "unduhan yt-dlp gagal: HTTP {}",
            resp.status().as_u16()
        )));
    }
    let mut file = tokio::fs::File::create(tmp).await?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = resp.chunk().await.map_err(net)? {
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);
    let got = hex(&hasher.finalize());
    if got != want_sha256 {
        return Err(TattaError::ExternalTool(
            "checksum yt-dlp tidak cocok; unduhan dibuang".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_asset_per_platform() {
        assert_eq!(asset_name("linux", "x86_64"), Some("yt-dlp_linux"));
        assert_eq!(asset_name("linux", "aarch64"), Some("yt-dlp_linux_aarch64"));
        assert_eq!(asset_name("macos", "aarch64"), Some("yt-dlp_macos"));
        assert_eq!(asset_name("windows", "x86_64"), Some("yt-dlp.exe"));
        assert_eq!(asset_name("freebsd", "x86_64"), None);
        assert_eq!(installed_name("windows"), "yt-dlp.exe");
        assert_eq!(installed_name("linux"), "yt-dlp");
    }

    #[test]
    fn parses_checksum_list() {
        let h1 = "a".repeat(64);
        let h2 = "B".repeat(64);
        let text =
            format!("{h1}  yt-dlp\n{h2}  yt-dlp_linux\nxyz  yt-dlp_macos\n{h1} *yt-dlp.exe\n");
        assert_eq!(parse_sums(&text, "yt-dlp_linux"), Some("b".repeat(64)));
        assert_eq!(parse_sums(&text, "yt-dlp.exe"), Some(h1));
        assert_eq!(parse_sums(&text, "yt-dlp_macos"), None, "hash tidak valid");
        assert_eq!(parse_sums(&text, "tidak-ada"), None);
    }

    #[cfg(unix)]
    mod flow {
        use std::collections::HashMap;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        use super::*;

        /// Server HTTP minimal: path -> isi.
        fn serve(files: HashMap<String, Vec<u8>>) -> String {
            let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for mut s in l.incoming().flatten() {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    match files.get(&path) {
                        Some(body) => {
                            let _ = write!(
                                s,
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = s.write_all(body);
                        }
                        None => {
                            let _ = write!(
                                s,
                                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                        }
                    }
                }
            });
            format!("http://127.0.0.1:{port}")
        }

        fn tmpdir(tag: &str) -> PathBuf {
            let d = std::env::temp_dir().join(format!("tatta-ytdlp-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            d
        }

        fn sums_for(asset: &str, body: &[u8]) -> Vec<u8> {
            format!("{}  {asset}\n", hex(&Sha256::digest(body))).into_bytes()
        }

        #[tokio::test]
        async fn installs_a_verified_binary_atomically() {
            let script = b"#!/bin/sh\necho 2099.01.02\n".to_vec();
            let base = serve(HashMap::from([
                ("/SHA2-256SUMS".into(), sums_for("yt-dlp_linux", &script)),
                ("/yt-dlp_linux".into(), script),
            ]));
            let dir = tmpdir("ok");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("yt-dlp"), b"lama").unwrap();

            let (path, version) = download_latest(&dir, &base, "linux", "x86_64")
                .await
                .unwrap();
            assert_eq!(version, "2099.01.02");
            assert_eq!(path, dir.join("yt-dlp"));
            assert!(std::fs::read(&path).unwrap().starts_with(b"#!/bin/sh"));
            assert!(!dir.join("yt-dlp.download").exists());
            let _ = std::fs::remove_dir_all(dir);
        }

        #[tokio::test]
        async fn bad_checksum_keeps_the_old_binary_and_leaves_no_temp_file() {
            let script = b"#!/bin/sh\necho 1\n".to_vec();
            let wrong = format!("{}  yt-dlp_linux\n", "0".repeat(64)).into_bytes();
            let base = serve(HashMap::from([
                ("/SHA2-256SUMS".into(), wrong),
                ("/yt-dlp_linux".into(), script),
            ]));
            let dir = tmpdir("bad");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("yt-dlp"), b"lama").unwrap();

            let e = download_latest(&dir, &base, "linux", "x86_64")
                .await
                .unwrap_err();
            assert!(
                matches!(&e, TattaError::ExternalTool(m) if m.contains("checksum")),
                "{e:?}"
            );
            assert_eq!(std::fs::read(dir.join("yt-dlp")).unwrap(), b"lama");
            assert!(!dir.join("yt-dlp.download").exists());
            let _ = std::fs::remove_dir_all(dir);
        }

        #[tokio::test]
        async fn a_binary_that_does_not_run_is_rejected() {
            let junk = b"bukan program".to_vec();
            let base = serve(HashMap::from([
                ("/SHA2-256SUMS".into(), sums_for("yt-dlp_linux", &junk)),
                ("/yt-dlp_linux".into(), junk),
            ]));
            let dir = tmpdir("junk");
            let e = download_latest(&dir, &base, "linux", "x86_64")
                .await
                .unwrap_err();
            assert!(matches!(e, TattaError::ExternalTool(_)));
            assert!(!dir.join("yt-dlp").exists());
            assert!(!dir.join("yt-dlp.download").exists());
            let _ = std::fs::remove_dir_all(dir);
        }

        #[tokio::test]
        async fn missing_files_and_unsupported_platforms_fail_cleanly() {
            let base = serve(HashMap::new());
            let dir = tmpdir("404");
            let e = download_latest(&dir, &base, "linux", "x86_64")
                .await
                .unwrap_err();
            assert!(
                matches!(&e, TattaError::ExternalTool(m) if m.contains("HTTP 404")),
                "{e:?}"
            );
            let e = download_latest(&dir, &base, "freebsd", "x86_64")
                .await
                .unwrap_err();
            assert!(matches!(e, TattaError::InvalidInput(_)));
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// Manual (jaringan): mengunduh rilis resmi terbaru ke folder sementara.
    /// `cargo test -p tatta-core live_update -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "manual: butuh internet"]
    async fn live_update() {
        let dir = std::env::temp_dir().join(format!("tatta-ytdlp-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (path, version) = download_latest(
            &dir,
            LATEST_BASE_URL,
            std::env::consts::OS,
            std::env::consts::ARCH,
        )
        .await
        .unwrap();
        println!("terpasang: {} versi {version}", path.display());
        assert!(path.is_file());
        let _ = std::fs::remove_dir_all(dir);
    }
}
