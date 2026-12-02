//! Kompilasi jalur crop dan mode reframe menjadi graph filter FFmpeg.
//!
//! Jalur dinyatakan sebagai ekspresi piecewise-linear *datar* (jumlah suku `clip(t,a,b)`),
//! bukan `if()` bersarang, agar aman untuk ratusan keyframe. Waktu relatif awal klip
//! (input di-`-ss` sehingga `t` dimulai dari 0).

use tatta_types::CropKeyframe;

#[derive(Debug, Clone, PartialEq)]
pub enum VideoGraph {
    /// Untuk `-vf`.
    Simple(String),
    /// Untuk `-filter_complex`; label keluaran wajib `[v]`.
    Complex(String),
}

/// Ekspresi nilai piecewise-linear terhadap `t` dari titik (detik, nilai). Dua titik berjarak
/// ≤ 1.5 ms dengan nilai berbeda dianggap lompatan.
pub fn piecewise_expr(points: &[(f64, f64)]) -> String {
    let Some(&(_, v0)) = points.first() else {
        return "0".into();
    };
    let mut e = format!("{v0:.2}");
    for w in points.windows(2) {
        let ((ti, vi), (tj, vj)) = (w[0], w[1]);
        let dt = tj - ti;
        if dt <= 0.0015 {
            if (vj - vi).abs() > 1e-9 {
                e.push_str(&format!("+gte(t,{tj:.3})*({:.2})", vj - vi));
            }
        } else if (vj - vi).abs() > 1e-9 {
            e.push_str(&format!(
                "+({:.5})*(clip(t,{ti:.3},{tj:.3})-{ti:.3})",
                (vj - vi) / dt
            ));
        }
    }
    e
}

fn even(v: f32) -> u32 {
    ((v.floor() as u32).max(2)) & !1
}

fn with_subtitle(chain: String, subtitle: Option<&str>) -> String {
    match subtitle {
        Some(name) => format!("{chain},ass={name}"),
        None => chain,
    }
}

/// Tanpa reframe: hanya subtitle bila ada.
pub fn plain_graph(subtitle: Option<&str>) -> Option<VideoGraph> {
    subtitle.map(|n| VideoGraph::Simple(format!("ass={n}")))
}

/// Crop mengikuti jalur → scale ke `out_w`×`out_h` → subtitle.
pub fn crop_graph(
    path: &[CropKeyframe],
    out_w: u32,
    out_h: u32,
    subtitle: Option<&str>,
) -> VideoGraph {
    let (cw, ch) = path
        .first()
        .map(|k| (even(k.crop.w), even(k.crop.h)))
        .unwrap_or((out_w, out_h));
    let axis = |f: fn(&CropKeyframe) -> f32| -> Vec<(f64, f64)> {
        path.iter()
            .map(|k| (k.t_ms as f64 / 1000.0, f64::from(f(k))))
            .collect()
    };
    let xe = piecewise_expr(&axis(|k| k.crop.x));
    let ye = piecewise_expr(&axis(|k| k.crop.y));
    let chain = format!(
        "crop=w={cw}:h={ch}:x='clip({xe},0,iw-ow)':y='clip({ye},0,ih-oh)',\
         scale={out_w}:{out_h}:flags=lanczos,setsar=1"
    );
    VideoGraph::Simple(with_subtitle(chain, subtitle))
}

/// Video penuh di tengah dengan latar blur dari video yang sama.
pub fn blurfit_graph(out_w: u32, out_h: u32, subtitle: Option<&str>) -> VideoGraph {
    let mut g = format!(
        "[0:v]split=2[bg][fg];\
         [bg]scale={out_w}:{out_h}:force_original_aspect_ratio=increase,\
         crop={out_w}:{out_h},boxblur=luma_radius=30:luma_power=2[b];\
         [fg]scale={out_w}:{out_h}:force_original_aspect_ratio=decrease[f];\
         [b][f]overlay=(W-w)/2:(H-h)/2,setsar=1"
    );
    match subtitle {
        Some(n) => g.push_str(&format!("[o];[o]ass={n}[v]")),
        None => g.push_str("[v]"),
    }
    VideoGraph::Complex(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tatta_types::CropBox;

    fn kf(t_ms: u64, x: f32) -> CropKeyframe {
        CropKeyframe {
            t_ms,
            crop: CropBox {
                x,
                y: 0.0,
                w: 607.5,
                h: 1080.0,
            },
        }
    }

    #[test]
    fn constant_and_linear_expr() {
        assert_eq!(piecewise_expr(&[(0.0, 100.0), (5.0, 100.0)]), "100.00");
        let e = piecewise_expr(&[(0.0, 100.0), (2.0, 300.0)]);
        assert_eq!(e, "100.00+(100.00000)*(clip(t,0.000,2.000)-0.000)");
    }

    #[test]
    fn step_expr() {
        let e = piecewise_expr(&[(0.0, 100.0), (3.0, 100.0), (3.001, 500.0)]);
        assert_eq!(e, "100.00+gte(t,3.001)*(400.00)");
    }

    /// Mengevaluasi ekspresi hasil `piecewise_expr` secara manual untuk memeriksa semantiknya.
    fn eval(points: &[(f64, f64)], t: f64) -> f64 {
        let mut v = points[0].1;
        for w in points.windows(2) {
            let ((ti, vi), (tj, vj)) = (w[0], w[1]);
            if tj - ti <= 0.0015 {
                if t >= tj {
                    v += vj - vi;
                }
            } else {
                v += (vj - vi) / (tj - ti) * (t.clamp(ti, tj) - ti);
            }
        }
        v
    }

    #[test]
    fn semantics_match_interpolation() {
        let pts = [
            (0.0, 0.0),
            (2.0, 200.0),
            (4.0, 200.0),
            (4.001, 50.0),
            (6.0, 250.0),
        ];
        assert!((eval(&pts, 1.0) - 100.0).abs() < 1e-9);
        assert!((eval(&pts, 3.0) - 200.0).abs() < 1e-9);
        assert!((eval(&pts, 4.5) - 50.0 - 0.5 * 100.0).abs() < 0.2);
        assert!((eval(&pts, 10.0) - 250.0).abs() < 1e-9);
    }

    #[test]
    fn crop_graph_shape() {
        let VideoGraph::Simple(g) = crop_graph(
            &[kf(0, 100.0), kf(2000, 300.0)],
            1080,
            1920,
            Some("clip-01.ass"),
        ) else {
            panic!("harus Simple")
        };
        assert!(g.starts_with("crop=w=606:h=1080:x='clip("));
        assert!(g.contains("scale=1080:1920:flags=lanczos,setsar=1,ass=clip-01.ass"));
    }

    #[test]
    fn blurfit_graph_labels_output() {
        let VideoGraph::Complex(g) = blurfit_graph(1080, 1920, None) else {
            panic!()
        };
        assert!(g.ends_with("setsar=1[v]"));
        let VideoGraph::Complex(g) = blurfit_graph(1080, 1920, Some("a.ass")) else {
            panic!()
        };
        assert!(g.ends_with("[o];[o]ass=a.ass[v]"));
    }

    #[test]
    fn plain_graph_only_with_subtitle() {
        assert_eq!(plain_graph(None), None);
        assert_eq!(
            plain_graph(Some("a.ass")),
            Some(VideoGraph::Simple("ass=a.ass".into()))
        );
    }
}
