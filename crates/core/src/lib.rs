//! Void Editor core: project model, time math and edit operations.
//!
//! This crate is deliberately free of media, GPU and GUI dependencies so the
//! editing logic can be unit-tested in isolation.

pub mod color;
pub mod edit;
pub mod file;
pub mod project;
pub mod text;
pub mod time;

pub use color::{ChromaLocation, ColorMatrix, ColorSpace, PixelLayout};
pub use edit::Edge;
pub use file::{Fingerprint, ProjectFile};
pub use project::{
    Clip, ClipId, NO_SOURCE, Project, Source, SourceAudio, SourceId, SourceVideo, Speed, StreamRef, Track, TrackId,
    TrackKind, Transform, VideoKind,
};
pub use text::{DEFAULT_FONT, DEFAULT_TEXT_SECONDS, Rgba, TextAlign, TextClip, TextStyle};
pub use time::{Rational, Time};
