//! Auto captions: a local speech-to-text pipeline for one audio track.
//!
//! - [`plan`] decides *what* to transcribe: the audio clips of one track (all
//!   of them, the selected ones, or those inside the in/out range) as ranges
//!   of their **source files**. The raw source audio is decoded, so clip
//!   gain, fades, mute and track volume never change what is heard, and no
//!   other track is ever involved.
//! - [`transcribe`] runs whisper.cpp (Vulkan when it works, else the CPU) and
//!   returns timed words.
//! - [`speech`] finds where in the audio someone is talking and moves each
//!   word onto it (whisper's word spans cover the pauses around them).
//! - [`layout`] groups words into short one- or two-line phrases, and
//!   [`plan::captions_for_piece`] maps them back onto the timeline through the
//!   clip's speed, trim, split position and direction.
//! - [`job`] runs all of it on a background thread with progress and cancel.
//! - [`model`] lists the models and downloads one on request (the only network
//!   use in the program).
//!
//! The result is plain [`void_core::CaptionItem`]s; adding them to the project
//! is `Project::add_caption_set`.

/// Whether this build can run whisper on the GPU (the `vulkan` feature).
/// Without it the GPU choice does nothing, so the interface hides it.
pub const GPU_BUILD: bool = cfg!(feature = "vulkan");

pub mod clean;
pub mod dump;
pub mod gate;
pub mod job;
pub mod layout;
pub mod model;
pub mod plan;
pub mod speech;
pub mod transcribe;
pub mod vulkan;
pub mod words;

pub use job::{CaptionJob, JobState, Request};
pub use layout::{Layout, Phrase, Word};
pub use model::{Model, ModelState};
pub use vulkan::{gpu_available, gpu_unavailable_reason};
pub use words::Vocabulary;
