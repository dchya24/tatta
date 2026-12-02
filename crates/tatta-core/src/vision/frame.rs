//! Sampling frame RGB dari ffmpeg (pipe rawvideo) dan metrik perbedaan antar frame.

use std::path::Path;
use std::process::Stdio;

use tatta_types::{TattaError, TattaResult};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use super::detect::FaceBox;
use crate::media::ffmpeg::{arg, secs};

/// Frame RGB24 hasil sampling, `t_ms` relatif terhadap awal segmen yang disampel.
#[derive(Debug, Clone)]
pub struct Frame {
    pub t_ms: u64,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Frame {
    pub fn luma(&self, x: u32, y: u32) -> u8 {
        let i = ((y * self.width + x) * 3) as usize;
        let (r, g, b) = (
            u32::from(self.rgb[i]),
            u32::from(self.rgb[i + 1]),
            u32::from(self.rgb[i + 2]),
        );
        ((r * 77 + g * 150 + b * 29) >> 8) as u8
    }
}

/// Ukuran analisis genap dengan lebar maksimum `max_w`, mempertahankan rasio.
pub fn analysis_size(src_w: u32, src_h: u32, max_w: u32) -> (u32, u32) {
    let w = src_w.min(max_w).max(2) & !1;
    let h = ((u64::from(w) * u64::from(src_h) / u64::from(src_w.max(1))) as u32).max(2) & !1;
    (w, h)
}

pub fn frames_args(
    src: &Path,
    start_ms: u64,
    dur_ms: u64,
    fps: f32,
    (w, h): (u32, u32),
) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-loglevel".into(),
        "error".into(),
        "-ss".into(),
        secs(start_ms),
        "-i".into(),
        arg(src),
        "-t".into(),
        secs(dur_ms),
        "-an".into(),
        "-vf".into(),
        format!("fps={fps},scale={w}:{h}"),
    ];
    a.extend(
        ["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"]
            .into_iter()
            .map(String::from),
    );
    a
}

/// Mengalirkan frame satu per satu ke `f` tanpa menampung semuanya di memori.
/// `f` berjalan sinkron di task ini; inferensi ringan per frame dapat dipanggil di dalamnya.
pub async fn for_each_frame(
    src: &Path,
    start_ms: u64,
    dur_ms: u64,
    fps: f32,
    size: (u32, u32),
    mut f: impl FnMut(Frame) -> TattaResult<()>,
) -> TattaResult<()> {
    let mut child = Command::new("ffmpeg")
        .args(frames_args(src, start_ms, dur_ms, fps, size))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| TattaError::ExternalTool(format!("tidak bisa menjalankan ffmpeg: {e}")))?;

    let mut stdout = child.stdout.take().expect("stdout piped");
    let mut stderr = child.stderr.take().expect("stderr piped");
    let err_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s).await;
        s
    });

    let frame_len = (size.0 * size.1 * 3) as usize;
    let mut idx: u64 = 0;
    loop {
        let mut buf = vec![0u8; frame_len];
        match stdout.read_exact(&mut buf).await {
            Ok(_) => {
                f(Frame {
                    t_ms: (idx as f64 * 1000.0 / f64::from(fps)).round() as u64,
                    width: size.0,
                    height: size.1,
                    rgb: buf,
                })?;
                idx += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        }
    }

    let status = child.wait().await?;
    if !status.success() {
        let err = err_task.await.unwrap_or_default();
        return Err(TattaError::ExternalTool(format!(
            "ffmpeg (sampling frame) gagal ({status}): {}",
            err.lines().last().unwrap_or("")
        )));
    }
    Ok(())
}

/// Rata-rata |selisih luma| (0..1) pada subsampel piksel; indikator pergantian scene.
pub fn frame_diff(a: &Frame, b: &Frame) -> f32 {
    if (a.width, a.height) != (b.width, b.height) {
        return 1.0;
    }
    let (mut sum, mut n) = (0u64, 0u64);
    for y in (0..a.height).step_by(4) {
        for x in (0..a.width).step_by(4) {
            sum += u64::from(a.luma(x, y).abs_diff(b.luma(x, y)));
            n += 1;
        }
    }
    if n == 0 {
        0.0
    } else {
        sum as f32 / n as f32 / 255.0
    }
}

/// Gerak pada area mulut (40% bawah wajah, 70% tengah) antara dua frame. Heuristik sinyal bicara.
pub fn mouth_motion(a: &Frame, b: &Frame, face: &FaceBox) -> f32 {
    if (a.width, a.height) != (b.width, b.height) {
        return 0.0;
    }
    let (fw, fh) = (a.width as f32, a.height as f32);
    let x0 = ((face.x + face.w * 0.15) * fw).max(0.0) as u32;
    let x1 = (((face.x + face.w * 0.85) * fw) as u32).min(a.width);
    let y0 = ((face.y + face.h * 0.55) * fh).max(0.0) as u32;
    let y1 = (((face.y + face.h * 0.95) * fh) as u32).min(a.height);
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    let (mut sum, mut n) = (0u64, 0u64);
    for y in y0..y1 {
        for x in x0..x1 {
            sum += u64::from(a.luma(x, y).abs_diff(b.luma(x, y)));
            n += 1;
        }
    }
    sum as f32 / n as f32 / 255.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, v: u8) -> Frame {
        Frame {
            t_ms: 0,
            width: w,
            height: h,
            rgb: vec![v; (w * h * 3) as usize],
        }
    }

    #[test]
    fn analysis_size_is_even_and_keeps_ratio() {
        assert_eq!(analysis_size(1920, 1080, 640), (640, 360));
        assert_eq!(analysis_size(1280, 720, 2000), (1280, 720));
        let (w, h) = analysis_size(1000, 563, 641);
        assert!(w % 2 == 0 && h % 2 == 0);
    }

    #[test]
    fn diff_detects_cut() {
        let a = solid(64, 64, 10);
        assert_eq!(frame_diff(&a, &a), 0.0);
        assert!(frame_diff(&a, &solid(64, 64, 200)) > 0.5);
        assert_eq!(frame_diff(&a, &solid(32, 32, 10)), 1.0);
    }

    #[test]
    fn mouth_motion_only_counts_mouth_region() {
        let a = solid(100, 100, 0);
        let mut b = a.clone();
        let face = FaceBox {
            x: 0.3,
            y: 0.2,
            w: 0.4,
            h: 0.5,
            score: 0.9,
        };
        // ubah piksel di area mulut (y ~ 0.2+0.5*0.75 = 0.575)
        for y in 55..60 {
            for x in 40..60 {
                let i = ((y * 100 + x) * 3) as usize;
                b.rgb[i..i + 3].fill(255);
            }
        }
        assert!(mouth_motion(&a, &b, &face) > 0.05);
        // ubah area dahi saja -> tidak terhitung
        let mut c = a.clone();
        for y in 20..25 {
            for x in 40..60 {
                let i = ((y * 100 + x) * 3) as usize;
                c.rgb[i..i + 3].fill(255);
            }
        }
        assert_eq!(mouth_motion(&a, &c, &face), 0.0);
    }

    #[test]
    fn frames_args_request_raw_rgb() {
        let a = frames_args(Path::new("a b.mp4"), 1500, 4000, 8.0, (640, 360));
        assert!(a.contains(&"a b.mp4".to_string()));
        assert!(a.contains(&"fps=8,scale=640:360".to_string()));
        assert!(a.windows(2).any(|w| w == ["-pix_fmt", "rgb24"]));
        assert_eq!(a.last().unwrap(), "pipe:1");
    }
}
