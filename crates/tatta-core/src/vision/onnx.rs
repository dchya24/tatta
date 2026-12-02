//! Detektor wajah UltraFace (RFB-320) via ONNX Runtime (`ort`). Aktif dengan feature `onnx`.
//!
//! Model tidak dibundel: unduh `version-RFB-320.onnx` (UltraFace) dan arahkan ke path-nya
//! (lihat README). Kualitas pada wajah kecil/jauh perlu dievaluasi pada footage nyata (PRD §13).

use std::path::Path;

use ort::session::Session;
use ort::value::Tensor;
use tatta_types::{TattaError, TattaResult};

use super::detect::{
    FaceBox, FaceDetector, ULTRAFACE_H, ULTRAFACE_W, ultraface_decode, ultraface_preprocess,
};
use super::frame::Frame;

pub struct OnnxFaceDetector {
    session: Session,
    input_name: String,
    pub score_thr: f32,
    pub iou_thr: f32,
}

fn ort_err(what: &str, e: impl std::fmt::Display) -> TattaError {
    TattaError::ExternalTool(format!("ONNX Runtime ({what}): {e}"))
}

impl OnnxFaceDetector {
    pub fn new(model: &Path) -> TattaResult<Self> {
        let session = Session::builder()
            .map_err(|e| ort_err("builder", e))?
            .commit_from_file(model)
            .map_err(|e| ort_err(&format!("memuat {}", model.display()), e))?;
        let input_name = session
            .inputs
            .first()
            .map(|i| i.name.clone())
            .ok_or_else(|| TattaError::InvalidInput("model ONNX tanpa input".into()))?;
        Ok(Self {
            session,
            input_name,
            score_thr: 0.7,
            iou_thr: 0.3,
        })
    }
}

impl FaceDetector for OnnxFaceDetector {
    fn detect(&mut self, frame: &Frame) -> TattaResult<Vec<FaceBox>> {
        let data = ultraface_preprocess(frame);
        let shape = [1usize, 3, ULTRAFACE_H as usize, ULTRAFACE_W as usize];
        let input = Tensor::from_array((shape, data)).map_err(|e| ort_err("tensor", e))?;
        let outputs = self
            .session
            .run(ort::inputs![self.input_name.as_str() => input])
            .map_err(|e| ort_err("run", e))?;
        let (_, scores) = outputs["scores"]
            .try_extract_tensor::<f32>()
            .map_err(|e| ort_err("scores", e))?;
        let (_, boxes) = outputs["boxes"]
            .try_extract_tensor::<f32>()
            .map_err(|e| ort_err("boxes", e))?;
        Ok(ultraface_decode(
            scores,
            boxes,
            self.score_thr,
            self.iou_thr,
        ))
    }
}
