//! Abstraksi provider AI. Implementasi Gemini hadir di M1; OpenAI/Claude menyusul di Fase 2.

pub mod gemini;
pub mod prompts;
pub mod provider;

pub use gemini::GeminiProvider;
pub use provider::{
    AiError, ClipCuratorProvider, CurateRequest, ProviderCapabilities, TranscriptionProvider,
};
