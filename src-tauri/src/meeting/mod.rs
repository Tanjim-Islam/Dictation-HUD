//! Notetaker: long two-channel recordings ("You" from the microphone, "Them" from the system
//! audio) with live text, a clean pass from the stored audio, notes, a summary and a chat.
//!
//! Everything stays on this computer except what the chosen speech and chat models are sent.

pub mod commands;
pub mod llm;
pub mod permissions;
pub mod pipeline;
pub mod prompts;
pub mod recorder;
pub mod service;
pub mod store;
pub mod system;
pub mod vad;
pub mod window;
#[cfg(target_os = "macos")]
pub mod window_mac;
