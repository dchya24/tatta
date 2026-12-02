//! Fake provider dan sink untuk tes deterministik tanpa jaringan.

use std::sync::Mutex;

use async_trait::async_trait;
use tatta_ai::{
    AiError, ClipCuratorProvider, CurateRequest, ProviderCapabilities, TranscriptionProvider,
};
use tatta_types::{ClipCandidate, JobId, JobProgressEvent, ProgressSink, Transcript};

/// Mengumpulkan event progres untuk diperiksa di tes.
#[derive(Default)]
pub struct CollectingSink {
    events: Mutex<Vec<JobProgressEvent>>,
}

impl CollectingSink {
    pub fn events(&self) -> Vec<JobProgressEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl ProgressSink for CollectingSink {
    fn emit(&self, event: JobProgressEvent) {
        self.events.lock().unwrap().push(event);
    }
}

/// Curator palsu yang mengembalikan kandidat tetap.
pub struct FakeCurator {
    pub clips: Vec<ClipCandidate>,
}

#[async_trait]
impl ClipCuratorProvider for FakeCurator {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_video: false,
            native_audio: false,
            max_context_tokens: 1_000_000,
        }
    }

    async fn curate(
        &self,
        _req: CurateRequest,
        _progress: &dyn ProgressSink,
    ) -> Result<Vec<ClipCandidate>, AiError> {
        Ok(self.clips.clone())
    }
}

/// Transcriber palsu yang mengembalikan transkrip tetap.
pub struct FakeTranscriber {
    pub transcript: Transcript,
}

#[async_trait]
impl TranscriptionProvider for FakeTranscriber {
    async fn transcribe(
        &self,
        _job_id: &JobId,
        _audio_path: std::path::PathBuf,
        _language: Option<String>,
        _progress: &dyn ProgressSink,
    ) -> Result<Transcript, AiError> {
        Ok(self.transcript.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fake_curator_returns_fixed_clips() {
        let clip = ClipCandidate {
            id: "c1".into(),
            title: "t".into(),
            reason: "r".into(),
            score: 0.9,
            start_ms: 0,
            end_ms: 30_000,
        };
        let curator = FakeCurator {
            clips: vec![clip.clone()],
        };
        let sink = CollectingSink::default();
        let out = curator
            .curate(
                CurateRequest {
                    job_id: "j1".into(),
                    proxy_path: "x.mp4".into(),
                    transcript: Transcript::default(),
                    source_duration_ms: 60_000,
                    clip_count: 1,
                    min_clip_secs: 20,
                    max_clip_secs: 90,
                    language: None,
                    extra_instructions: None,
                },
                &sink,
            )
            .await
            .unwrap();
        assert_eq!(out, vec![clip]);
    }
}
