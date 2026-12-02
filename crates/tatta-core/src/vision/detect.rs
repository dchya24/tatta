//! Deteksi wajah: tipe `FaceBox`, trait `FaceDetector`, dan pra/pasca-proses model
//! UltraFace (RFB-320). Sesi ONNX ada di `onnx.rs` (feature `onnx`).

use tatta_types::TattaResult;

use super::frame::Frame;

/// Kotak wajah ternormalisasi (0..1) relatif terhadap frame; (x, y) = pojok kiri-atas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
}

impl FaceBox {
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }
    pub fn iou(&self, o: &FaceBox) -> f32 {
        let ix = (self.x + self.w).min(o.x + o.w) - self.x.max(o.x);
        let iy = (self.y + self.h).min(o.y + o.h) - self.y.max(o.y);
        if ix <= 0.0 || iy <= 0.0 {
            return 0.0;
        }
        let inter = ix * iy;
        inter / (self.area() + o.area() - inter)
    }
}

/// Detektor wajah. `&mut self` karena sesi inferensi biasanya stateful.
pub trait FaceDetector: Send {
    fn detect(&mut self, frame: &Frame) -> TattaResult<Vec<FaceBox>>;
}

/// Non-maximum suppression: skor tertinggi menang, buang yang IoU-nya > `iou_thr`.
pub fn nms(mut boxes: Vec<FaceBox>, iou_thr: f32) -> Vec<FaceBox> {
    boxes.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<FaceBox> = Vec::new();
    for b in boxes {
        if kept.iter().all(|k| k.iou(&b) <= iou_thr) {
            kept.push(b);
        }
    }
    kept
}

pub const ULTRAFACE_W: u32 = 320;
pub const ULTRAFACE_H: u32 = 240;

/// Frame RGB → tensor CHW float32 320×240, resize nearest-neighbor, normalisasi `(v-127)/128`.
pub fn ultraface_preprocess(frame: &Frame) -> Vec<f32> {
    let (w, h) = (ULTRAFACE_W as usize, ULTRAFACE_H as usize);
    let mut out = vec![0f32; 3 * w * h];
    for y in 0..h {
        let sy = (y * frame.height as usize / h).min(frame.height as usize - 1);
        for x in 0..w {
            let sx = (x * frame.width as usize / w).min(frame.width as usize - 1);
            let i = (sy * frame.width as usize + sx) * 3;
            for c in 0..3 {
                out[c * w * h + y * w + x] = (f32::from(frame.rgb[i + c]) - 127.0) / 128.0;
            }
        }
    }
    out
}

/// Mengurai keluaran UltraFace: `scores` berbentuk N×2 (background, wajah) dan `boxes` N×4
/// (x1, y1, x2, y2 ternormalisasi). Memfilter skor, memangkas ke [0,1], lalu NMS.
pub fn ultraface_decode(
    scores: &[f32],
    boxes: &[f32],
    score_thr: f32,
    iou_thr: f32,
) -> Vec<FaceBox> {
    let n = (scores.len() / 2).min(boxes.len() / 4);
    let mut cands = Vec::new();
    for i in 0..n {
        let score = scores[i * 2 + 1];
        if score < score_thr {
            continue;
        }
        let b = &boxes[i * 4..i * 4 + 4];
        let (x1, y1, x2, y2) = (
            b[0].clamp(0.0, 1.0),
            b[1].clamp(0.0, 1.0),
            b[2].clamp(0.0, 1.0),
            b[3].clamp(0.0, 1.0),
        );
        if x2 > x1 && y2 > y1 {
            cands.push(FaceBox {
                x: x1,
                y: y1,
                w: x2 - x1,
                h: y2 - y1,
                score,
            });
        }
    }
    nms(cands, iou_thr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fb(x: f32, y: f32, w: f32, h: f32, score: f32) -> FaceBox {
        FaceBox { x, y, w, h, score }
    }

    #[test]
    fn iou_basics() {
        let a = fb(0.0, 0.0, 0.5, 0.5, 1.0);
        assert_eq!(a.iou(&a), 1.0);
        assert_eq!(a.iou(&fb(0.6, 0.6, 0.2, 0.2, 1.0)), 0.0);
        let half = fb(0.25, 0.0, 0.5, 0.5, 1.0);
        assert!((a.iou(&half) - 1.0 / 3.0).abs() < 1e-5);
    }

    #[test]
    fn nms_keeps_best_of_overlaps() {
        let out = nms(
            vec![
                fb(0.1, 0.1, 0.3, 0.3, 0.8),
                fb(0.11, 0.1, 0.3, 0.3, 0.95),
                fb(0.6, 0.6, 0.2, 0.2, 0.7),
            ],
            0.3,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].score, 0.95);
    }

    #[test]
    fn preprocess_shape_and_range() {
        let f = Frame {
            t_ms: 0,
            width: 640,
            height: 360,
            rgb: vec![255; 640 * 360 * 3],
        };
        let t = ultraface_preprocess(&f);
        assert_eq!(t.len(), 3 * 320 * 240);
        assert!((t[0] - 1.0).abs() < 0.01);
    }

    #[test]
    fn decode_filters_by_score_and_clamps() {
        // 3 anchor: wajah jelas, wajah skor rendah, kotak tidak valid
        let scores = [0.1, 0.9, 0.8, 0.2, 0.0, 0.99];
        let boxes = [
            0.2, 0.2, 0.4, 0.5, //
            0.5, 0.5, 0.7, 0.7, //
            -0.5, 0.3, -0.2, 0.6, // setelah clamp x1=x2=0 -> dibuang
        ];
        let out = ultraface_decode(&scores, &boxes, 0.7, 0.3);
        assert_eq!(out.len(), 1);
        assert!((out[0].w - 0.2).abs() < 1e-6 && (out[0].h - 0.3).abs() < 1e-6);
    }
}
