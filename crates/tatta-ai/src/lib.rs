//! Abstraksi provider AI. Implementasi Gemini hadir di M1; OpenAI/Claude menyusul di Fase 2.

pub mod gemini;
pub mod prompts;
pub mod provider;

pub use gemini::{ConnectionInfo, DEFAULT_MODEL, GeminiProvider, ModelInfo, normalize_model_id};
pub use provider::{
    AiError, ClipCuratorProvider, CurateRequest, ProviderCapabilities, TranscriptionProvider,
};
