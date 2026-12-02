//! Perencana jalur crop: dari target subjek per sampel menjadi keyframe crop yang halus.
//!
//! Urutan: isi celah (hold) → dead zone → filter One-Euro → batas kecepatan pan → sederhanakan
//! (Ramer–Douglas–Peucker) tanpa menghilangkan lompatan pada pergantian scene.
//! Parameter awal adalah tebakan yang perlu disetel pada footage nyata (PRD §6.4, M3).

use tatta_types::{CropBox, CropKeyframe};

/// Target subjek (pusat ternormalisasi 0..1) pada satu sampel. `cut` = awal scene baru.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub t_ms: u64,
    pub target: Option<(f32, f32)>,
    pub cut: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct PlanParams {
    /// One-Euro: cutoff minimum (Hz) dan koefisien kecepatan. Satuan posisi = lebar crop.
    pub min_cutoff: f32,
    pub beta: f32,
    /// Selisih target (dalam fraksi ukuran crop) yang diabaikan.
    pub deadzone: f32,
    /// Kecepatan pan maksimum (ukuran crop per detik).
    pub max_speed: f32,
    /// Toleransi penyederhanaan (piksel sumber).
    pub simplify_tol_px: f32,
}

impl Default for PlanParams {
    fn default() -> Self {
        Self {
            min_cutoff: 0.6,
            beta: 2.0,
            deadzone: 0.04,
            max_speed: 1.5,
            simplify_tol_px: 2.0,
        }
    }
}

/// Crop terbesar dengan rasio `out_w:out_h` di dalam frame sumber (piksel, float).
pub fn crop_size(src_w: u32, src_h: u32, out_w: u32, out_h: u32) -> (f32, f32) {
    let (sw, sh) = (src_w as f32, src_h as f32);
    let aspect = out_w as f32 / out_h as f32;
    if sw / sh > aspect {
        (sh * aspect, sh)
    } else {
        (sw, sw / aspect)
    }
}

struct OneEuro {
    min_cutoff: f32,
    beta: f32,
    prev: Option<(f32, f32)>, // (x, dx_hat)
}

impl OneEuro {
    fn new(min_cutoff: f32, beta: f32) -> Self {
        Self {
            min_cutoff,
            beta,
            prev: None,
        }
    }
    fn reset(&mut self) {
        self.prev = None;
    }
    fn alpha(cutoff: f32, dt: f32) -> f32 {
        let tau = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
        1.0 / (1.0 + tau / dt)
    }
    fn filter(&mut self, x: f32, dt: f32) -> f32 {
        let Some((px, pdx)) = self.prev else {
            self.prev = Some((x, 0.0));
            return x;
        };
        let dx = (x - px) / dt;
        let a_d = Self::alpha(1.0, dt);
        let dx_hat = a_d * dx + (1.0 - a_d) * pdx;
        let cutoff = self.min_cutoff + self.beta * dx_hat.abs();
        let a = Self::alpha(cutoff, dt);
        let xh = a * x + (1.0 - a) * px;
        self.prev = Some((xh, dx_hat));
        xh
    }
}

/// Satu sumbu: posisi dalam piksel, rentang [0, max_pos], ukuran crop `size` pada sumbu itu.
struct Axis {
    size: f32,
    max_pos: f32,
    held: Option<f32>,
    out: Option<f32>,
    filt: OneEuro,
}

impl Axis {
    fn new(size: f32, max_pos: f32, p: &PlanParams) -> Self {
        Self {
            size,
            max_pos,
            held: None,
            out: None,
            filt: OneEuro::new(p.min_cutoff, p.beta),
        }
    }

    /// `desired`: posisi pojok crop yang diinginkan (piksel). Mengembalikan posisi keluaran.
    fn step(&mut self, desired: f32, dt: f32, cut: bool, p: &PlanParams) -> f32 {
        let desired = desired.clamp(0.0, self.max_pos);
        if cut || self.held.is_none() {
            self.held = Some(desired);
            self.out = Some(desired);
            self.filt.reset();
            self.filt.filter(desired / self.size, dt);
            return desired;
        }
        if (desired - self.held.unwrap()).abs() > p.deadzone * self.size {
            self.held = Some(desired);
        }
        let target = self.held.unwrap();
        let filtered = self.filt.filter(target / self.size, dt) * self.size;
        let prev = self.out.unwrap();
        let limit = p.max_speed * self.size * dt;
        let next = (prev + (filtered - prev).clamp(-limit, limit)).clamp(0.0, self.max_pos);
        self.out = Some(next);
        next
    }
}

/// Merencanakan jalur crop. `samples` urut waktu (relatif awal klip). `clip_len_ms` dipakai
/// untuk memperpanjang keyframe terakhir hingga akhir klip.
pub fn plan_crop_path(
    samples: &[Sample],
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    clip_len_ms: u64,
    p: &PlanParams,
) -> Vec<CropKeyframe> {
    let (cw, ch) = crop_size(src_w, src_h, out_w, out_h);
    let (sw, sh) = (src_w as f32, src_h as f32);
    let mk = |t_ms: u64, x: f32, y: f32| CropKeyframe {
        t_ms,
        crop: CropBox { x, y, w: cw, h: ch },
    };

    // Isi celah: target kosong memakai target terakhir (hold); awal yang kosong memakai target
    // pertama yang ada; tidak ada sama sekali → tengah frame.
    let first_target = samples.iter().find_map(|s| s.target).unwrap_or((0.5, 0.5));
    let mut last = first_target;
    let filled: Vec<(Sample, (f32, f32))> = samples
        .iter()
        .map(|s| {
            if let Some(t) = s.target {
                last = t;
            }
            (*s, last)
        })
        .collect();

    let mut ax = Axis::new(cw, (sw - cw).max(0.0), p);
    let mut ay = Axis::new(ch, (sh - ch).max(0.0), p);
    let mut kfs: Vec<CropKeyframe> = Vec::new();
    let mut prev_t: Option<u64> = None;

    for (s, (tx, ty)) in &filled {
        let dt = prev_t
            .map(|pt| (s.t_ms.saturating_sub(pt)) as f32 / 1000.0)
            .unwrap_or(0.1)
            .max(0.001);
        let before = kfs.last().map(|k| (k.crop.x, k.crop.y));
        let x = ax.step(tx * sw - cw / 2.0, dt, s.cut, p);
        let y = ay.step(ty * sh - ch / 2.0, dt, s.cut, p);
        if s.cut
            && let Some((bx, by)) = before
        {
            // lompatan: tahan posisi lama sampai 1 ms sebelum scene baru
            kfs.push(mk(s.t_ms.saturating_sub(1), bx, by));
        }
        kfs.push(mk(s.t_ms, x, y));
        prev_t = Some(s.t_ms);
    }

    if kfs.is_empty() {
        let (x, y) = ((sw - cw) / 2.0, (sh - ch) / 2.0);
        return vec![mk(0, x, y), mk(clip_len_ms, x, y)];
    }
    if kfs[0].t_ms > 0 {
        let f = kfs[0];
        kfs.insert(0, mk(0, f.crop.x, f.crop.y));
    }
    let end = kfs.last().copied().expect("tidak kosong");
    if end.t_ms < clip_len_ms {
        kfs.push(mk(clip_len_ms, end.crop.x, end.crop.y));
    }
    simplify(&kfs, p.simplify_tol_px)
}

fn is_step(a: &CropKeyframe, b: &CropKeyframe) -> bool {
    b.t_ms.saturating_sub(a.t_ms) <= 1 && (a.crop.x != b.crop.x || a.crop.y != b.crop.y)
}

/// RDP per run di antara lompatan; jarak = galat maksimum x/y terhadap interpolasi linear.
fn simplify(kfs: &[CropKeyframe], tol: f32) -> Vec<CropKeyframe> {
    let mut out: Vec<CropKeyframe> = Vec::new();
    let mut run_start = 0;
    for i in 1..=kfs.len() {
        let end_of_run = i == kfs.len() || is_step(&kfs[i - 1], &kfs[i]);
        if end_of_run {
            let run = &kfs[run_start..i];
            let mut keep = vec![false; run.len()];
            keep[0] = true;
            *keep.last_mut().expect("run tidak kosong") = true;
            rdp(run, 0, run.len() - 1, tol, &mut keep);
            out.extend(run.iter().zip(&keep).filter(|(_, k)| **k).map(|(k, _)| *k));
            run_start = i;
        }
    }
    out
}

fn rdp(pts: &[CropKeyframe], a: usize, b: usize, tol: f32, keep: &mut [bool]) {
    if b <= a + 1 {
        return;
    }
    let (ka, kb) = (&pts[a], &pts[b]);
    let span = (kb.t_ms - ka.t_ms).max(1) as f32;
    let (mut worst, mut idx) = (0.0f32, a);
    for (i, k) in pts.iter().enumerate().take(b).skip(a + 1) {
        let f = (k.t_ms - ka.t_ms) as f32 / span;
        let ex = ka.crop.x + (kb.crop.x - ka.crop.x) * f;
        let ey = ka.crop.y + (kb.crop.y - ka.crop.y) * f;
        let err = (k.crop.x - ex).abs().max((k.crop.y - ey).abs());
        if err > worst {
            (worst, idx) = (err, i);
        }
    }
    if worst > tol {
        keep[idx] = true;
        rdp(pts, a, idx, tol, keep);
        rdp(pts, idx, b, tol, keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(f: impl Fn(u64) -> Option<(f32, f32)>, n: u64) -> Vec<Sample> {
        (0..n)
            .map(|i| Sample {
                t_ms: i * 125,
                target: f(i),
                cut: false,
            })
            .collect()
    }

    fn plan(s: &[Sample], len: u64) -> Vec<CropKeyframe> {
        plan_crop_path(s, 1920, 1080, 1080, 1920, len, &PlanParams::default())
    }

    #[test]
    fn crop_size_for_landscape_and_portrait() {
        let (w, h) = crop_size(1920, 1080, 1080, 1920);
        assert!((w - 607.5).abs() < 0.01 && h == 1080.0);
        let (w, h) = crop_size(1080, 1920, 1080, 1920);
        assert_eq!((w, h), (1080.0, 1920.0));
        let (w, h) = crop_size(1000, 1000, 1080, 1920);
        assert!((h - 1000.0).abs() < 0.01 && (w - 562.5).abs() < 0.01);
    }

    #[test]
    fn static_subject_gives_flat_path() {
        let kfs = plan(&samples(|_| Some((0.3, 0.5)), 80), 10_000);
        assert_eq!(kfs.len(), 2);
        assert_eq!(kfs[0].crop.x, kfs[1].crop.x);
        assert!((kfs[0].crop.x - (0.3 * 1920.0 - 303.75)).abs() < 1.0);
        assert_eq!(kfs.last().unwrap().t_ms, 10_000);
    }

    #[test]
    fn jitter_within_deadzone_is_ignored() {
        let kfs = plan(
            &samples(
                |i| Some((0.5 + if i % 2 == 0 { 0.004 } else { -0.004 }, 0.5)),
                80,
            ),
            10_000,
        );
        assert_eq!(kfs.len(), 2);
    }

    #[test]
    fn moving_subject_pans_monotonically_within_speed_limit() {
        let kfs = plan(
            &samples(|i| Some((0.25 + 0.5 * i as f32 / 79.0, 0.5)), 80),
            10_000,
        );
        assert!(kfs.len() > 2);
        assert!(kfs.windows(2).all(|w| w[1].crop.x >= w[0].crop.x - 0.01));
        assert!(kfs.last().unwrap().crop.x - kfs[0].crop.x > 400.0);
        for w in kfs.windows(2) {
            let dt = (w[1].t_ms - w[0].t_ms) as f32 / 1000.0;
            assert!((w[1].crop.x - w[0].crop.x).abs() <= 1.5 * 607.5 * dt + 2.5);
        }
    }

    #[test]
    fn crop_stays_inside_frame() {
        let kfs = plan(&samples(|_| Some((0.99, 0.5)), 40), 5_000);
        assert!(
            kfs.iter()
                .all(|k| k.crop.x + k.crop.w <= 1920.01 && k.crop.x >= 0.0)
        );
        let kfs = plan(&samples(|_| Some((0.0, 0.5)), 40), 5_000);
        assert!(kfs.iter().all(|k| k.crop.x >= 0.0));
    }

    #[test]
    fn scene_cut_produces_a_step() {
        let mut s = samples(|i| Some(if i < 40 { (0.2, 0.5) } else { (0.8, 0.5) }), 80);
        s[40].cut = true;
        let kfs = plan(&s, 10_000);
        let steps = kfs.windows(2).filter(|w| is_step(&w[0], &w[1])).count();
        assert_eq!(steps, 1);
    }

    #[test]
    fn missing_targets_hold_and_empty_centers() {
        // celah di tengah: tahan posisi terakhir
        let kfs = plan(
            &samples(|i| if i < 10 { Some((0.3, 0.5)) } else { None }, 40),
            5_000,
        );
        assert_eq!(kfs.len(), 2);
        // tanpa target sama sekali: tengah
        let kfs = plan(&samples(|_| None, 40), 5_000);
        assert!((kfs[0].crop.x - (1920.0 - 607.5) / 2.0).abs() < 1.0);
    }
}
