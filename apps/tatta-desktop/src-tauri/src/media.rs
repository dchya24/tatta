//! Server media lokal untuk pratinjau klip.
//!
//! WebKitGTK tidak memutar `<video>` dari protokol `asset://` maupun `blob:` di Linux (teramati
//! 2026-12-03: elemen tetap hitam, `stalled`), tetapi memutar `http://127.0.0.1` dengan Range.
//! Server ini hanya mendengarkan di loopback, memakai token acak per peluncuran di path, memeriksa
//! header `Host` (melawan DNS rebinding), dan hanya melayani `projects/<proj-id>/<nama>.mp4`.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::review::is_valid_project_id;

/// Server berjalan di thread latar selama proses hidup.
#[derive(Debug, Clone)]
pub struct MediaServer {
    /// `http://127.0.0.1:<port>/<token>`
    pub base: String,
}

impl MediaServer {
    pub fn start(projects_dir: PathBuf) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let token = random_token();
        let ctx = Ctx {
            projects_dir,
            token: token.clone(),
            port,
        };
        std::thread::Builder::new()
            .name("tatta-media".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = handle(stream, &ctx);
                    });
                }
            })?;
        Ok(Self {
            base: format!("http://127.0.0.1:{port}/{token}"),
        })
    }
}

#[derive(Clone)]
struct Ctx {
    projects_dir: PathBuf,
    token: String,
    port: u16,
}

fn random_token() -> String {
    // `RandomState` diinisialisasi acak oleh OS untuk tiap instans.
    (0..4)
        .map(|_| format!("{:016x}", RandomState::new().build_hasher().finish()))
        .collect()
}

/// `/<token>/<proj-id>/<nama>.mp4` → `(proj-id, nama)`; `None` untuk apa pun di luar pola itu.
pub fn route<'a>(path: &'a str, token: &str) -> Option<(&'a str, &'a str)> {
    let path = path.split('?').next()?;
    let mut parts = path.strip_prefix('/')?.split('/');
    let (t, project, name) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || t != token || !is_valid_project_id(project) {
        return None;
    }
    let ok_name = name.len() <= 200
        && name.ends_with(".mp4")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !name.starts_with('.');
    ok_name.then_some((project, name))
}

/// Rentang byte inklusif dari header `Range`; `Err(())` bila tidak terpenuhi (416).
/// `None` = tanpa Range (kirim seluruh file). Hanya satu rentang yang didukung.
pub fn parse_range(header: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(h) = header else { return Ok(None) };
    let spec = h.trim().strip_prefix("bytes=").ok_or(())?;
    if spec.contains(',') || size == 0 {
        return Err(());
    }
    let (a, b) = spec.split_once('-').ok_or(())?;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().map_err(|_| ())?;
            if n == 0 {
                return Err(());
            }
            (size.saturating_sub(n), size - 1)
        }
        (s, "") => (s.parse().map_err(|_| ())?, size - 1),
        (s, e) => (
            s.parse().map_err(|_| ())?,
            e.parse::<u64>().map_err(|_| ())?.min(size - 1),
        ),
    };
    if start > end || start >= size {
        return Err(());
    }
    Ok(Some((start, end)))
}

struct Request {
    method: String,
    path: String,
    host: Option<String>,
    range: Option<String>,
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Option<Request>> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        if buf.len() > 8192 {
            return Ok(None);
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(path)) = (first.next(), first.next()) else {
        return Ok(None);
    };
    let (mut host, mut range) = (None, None);
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "host" => host = Some(v.trim().to_owned()),
                "range" => range = Some(v.trim().to_owned()),
                _ => {}
            }
        }
    }
    Ok(Some(Request {
        method: method.to_owned(),
        path: path.to_owned(),
        host,
        range,
    }))
}

fn respond(stream: &mut TcpStream, status: &str, extra: &[(&str, String)]) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\n");
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())
}

fn handle(mut stream: TcpStream, ctx: &Ctx) -> std::io::Result<()> {
    let Some(req) = read_request(&mut stream)? else {
        return respond(
            &mut stream,
            "400 Bad Request",
            &[("Content-Length", "0".into())],
        );
    };
    let zero = [("Content-Length", "0".to_string())];
    let host_ok = req.host.as_deref() == Some(&format!("127.0.0.1:{}", ctx.port))
        || req.host.as_deref() == Some(&format!("localhost:{}", ctx.port));
    if !host_ok {
        return respond(&mut stream, "403 Forbidden", &zero);
    }
    if req.method != "GET" && req.method != "HEAD" {
        return respond(&mut stream, "405 Method Not Allowed", &zero);
    }
    let Some((project, name)) = route(&req.path, &ctx.token) else {
        return respond(&mut stream, "404 Not Found", &zero);
    };
    let file: PathBuf = ctx.projects_dir.join(project).join(name);
    serve_file(&mut stream, &file, &req)
}

fn serve_file(stream: &mut TcpStream, file: &Path, req: &Request) -> std::io::Result<()> {
    let Ok(mut f) = std::fs::File::open(file) else {
        return respond(stream, "404 Not Found", &[("Content-Length", "0".into())]);
    };
    let size = f.metadata()?.len();
    let (status, start, end) = match parse_range(req.range.as_deref(), size) {
        Ok(None) => ("200 OK", 0, size.saturating_sub(1)),
        Ok(Some((s, e))) => ("206 Partial Content", s, e),
        Err(()) => {
            return respond(
                stream,
                "416 Range Not Satisfiable",
                &[
                    ("Content-Range", format!("bytes */{size}")),
                    ("Content-Length", "0".into()),
                ],
            );
        }
    };
    let len = if size == 0 { 0 } else { end - start + 1 };
    let mut headers = vec![
        ("Content-Type", "video/mp4".to_string()),
        ("Accept-Ranges", "bytes".to_string()),
        ("Content-Length", len.to_string()),
    ];
    if status.starts_with("206") {
        headers.push(("Content-Range", format!("bytes {start}-{end}/{size}")));
    }
    respond(stream, status, &headers)?;
    if req.method == "HEAD" || len == 0 {
        return Ok(());
    }
    f.seek(SeekFrom::Start(start))?;
    let mut left = len;
    let mut buf = vec![0u8; 64 * 1024];
    while left > 0 {
        let want = usize::try_from(left.min(buf.len() as u64)).unwrap_or(buf.len());
        let n = f.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        // Klien (pemutar) sering menutup koneksi saat seek; itu bukan galat.
        if stream.write_all(&buf[..n]).is_err() {
            break;
        }
        left -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_only_known_shapes() {
        let t = "tok";
        assert_eq!(
            route("/tok/proj-12/01_klip-satu.mp4?v=3", t),
            Some(("proj-12", "01_klip-satu.mp4"))
        );
        for bad in [
            "/x/proj-12/a.mp4",
            "/tok/proj-12/../../etc/passwd",
            "/tok/proj-12/a.txt",
            "/tok/proj-12/.mp4x",
            "/tok/proj-12/sub/a.mp4",
            "/tok/evil/a.mp4",
            "/tok/proj-/a.mp4",
            "/tok/proj-12/a b.mp4",
            "/tok/proj-12/%2e%2e.mp4",
            "/tok/proj-12",
            "/",
        ] {
            assert_eq!(route(bad, t), None, "{bad}");
        }
    }

    #[test]
    fn range_parsing() {
        assert_eq!(parse_range(None, 100), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-9"), 100), Ok(Some((0, 9))));
        assert_eq!(parse_range(Some("bytes=90-"), 100), Ok(Some((90, 99))));
        assert_eq!(parse_range(Some("bytes=-10"), 100), Ok(Some((90, 99))));
        assert_eq!(parse_range(Some("bytes=-500"), 100), Ok(Some((0, 99))));
        assert_eq!(parse_range(Some("bytes=50-5000"), 100), Ok(Some((50, 99))));
        for bad in [
            "bytes=100-",
            "bytes=9-3",
            "bytes=0-1,5-6",
            "items=0-1",
            "bytes=-0",
            "bytes=a-b",
        ] {
            assert_eq!(parse_range(Some(bad), 100), Err(()), "{bad}");
        }
        assert_eq!(parse_range(Some("bytes=0-1"), 0), Err(()));
    }

    fn get(port: u16, path: &str, extra: &str, host: &str) -> (String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n").unwrap();
        let mut all = Vec::new();
        s.read_to_end(&mut all).unwrap();
        let split = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        (
            String::from_utf8_lossy(&all[..split]).into_owned(),
            all[split + 4..].to_vec(),
        )
    }

    #[test]
    fn serves_ranges_and_rejects_bad_requests() {
        let dir = std::env::temp_dir().join(format!("tatta-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("proj-7")).unwrap();
        let data: Vec<u8> = (0..=255u8).cycle().take(200_000).collect();
        std::fs::write(dir.join("proj-7").join("01_a.mp4"), &data).unwrap();

        let srv = MediaServer::start(dir.clone()).unwrap();
        let port: u16 = srv
            .base
            .split(':')
            .nth(2)
            .unwrap()
            .split('/')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let token = srv.base.rsplit('/').next().unwrap().to_owned();
        let host = format!("127.0.0.1:{port}");
        let url = format!("/{token}/proj-7/01_a.mp4");

        let (h, body) = get(port, &url, "", &host);
        assert!(h.starts_with("HTTP/1.1 200"), "{h}");
        assert_eq!(body, data);

        let (h, body) = get(port, &url, "Range: bytes=1000-1999\r\n", &host);
        assert!(h.starts_with("HTTP/1.1 206"), "{h}");
        assert!(h.contains("Content-Range: bytes 1000-1999/200000"));
        assert_eq!(body, data[1000..2000]);

        let (h, _) = get(port, &url, "Range: bytes=999999-\r\n", &host);
        assert!(h.starts_with("HTTP/1.1 416"), "{h}");

        let (h, _) = get(port, &url, "", "evil.example:80");
        assert!(h.starts_with("HTTP/1.1 403"), "host asing ditolak: {h}");
        let (h, _) = get(port, "/salah/proj-7/01_a.mp4", "", &host);
        assert!(h.starts_with("HTTP/1.1 404"), "token salah: {h}");
        let (h, _) = get(port, &format!("/{token}/proj-7/tidak-ada.mp4"), "", &host);
        assert!(h.starts_with("HTTP/1.1 404"), "{h}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Pemeriksaan manual dengan WebKit sungguhan: menjalankan server di folder proyek asli dan
    /// menulis alamat dasarnya ke `$TATTA_MEDIA_BASE_OUT`, lalu menahan proses 40 dtk.
    /// `TATTA_MEDIA_DIR=... TATTA_MEDIA_BASE_OUT=... cargo test serve_for_webkit -- --ignored`
    #[test]
    #[ignore = "manual: butuh WebKit/GTK dan proyek nyata"]
    fn serve_for_webkit() {
        let dir = PathBuf::from(std::env::var("TATTA_MEDIA_DIR").unwrap());
        let out = std::env::var("TATTA_MEDIA_BASE_OUT").unwrap();
        let srv = MediaServer::start(dir).unwrap();
        std::fs::write(out, &srv.base).unwrap();
        std::thread::sleep(Duration::from_secs(40));
    }
}
