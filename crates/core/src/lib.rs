//! Void Editor core: project model, time math and edit operations.
//!
//! This crate is deliberately free of media, GPU and GUI dependencies so the
//! editing logic can be unit-tested in isolation.

pub mod color;
pub mod time;

pub use color::{ChromaLocation, ColorMatrix, ColorSpace, PixelLayout};
pub use time::{Rational, Time};
