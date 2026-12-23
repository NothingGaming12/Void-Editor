//! Void Editor core: project model, time math and edit operations.
//!
//! This crate is deliberately free of media, GPU and GUI dependencies so the
//! editing logic can be unit-tested in isolation.

pub mod blocks;
pub mod camera;
pub mod caption_style;
pub mod captions;
pub mod clamp;
pub mod color;
pub mod ducking;
pub mod edit;
pub mod effects;
pub mod file;
pub mod fx;
pub mod grade;
pub mod lut;
pub mod markers;
mod open_enum;
pub mod project;
pub mod ramp;
pub mod repair;
pub mod shake;
pub mod shape;
pub mod shared;
pub mod stream_name;
pub mod template;
pub mod text;
pub mod time;
pub mod transition;
pub mod zoom;

pub use blocks::{Block, BlockKind, BlockSpan};
pub use camera::{FocusMotion, FocusPath, FocusPoint, Recorder};
pub use caption_style::{Builtin as BuiltinCaptionStyle, CaptionStyle};
pub use captions::{CaptionItem, CaptionSetId};
pub use clamp::clamp_move;
pub use color::{ChromaLocation, ColorMatrix, ColorSpace, PixelLayout};
pub use ducking::{DuckRole, Ducking};
pub use edit::Edge;
pub use effects::{
    BlurBlock, BlurFill, BlurId, BlurKind, BlurRegion, BlurShape, ChromaKey, DEFAULT_BLUR_SECONDS, Glow,
    MAX_BLUR_LANES, MIN_SHAPE_SIDE, Vignette,
};
pub use file::{Fingerprint, ProjectFile};
pub use fx::{
    ClipEffect, EFFECTS, EffectChain, EffectGroup, EffectOp, EffectSet, EffectSpec, MAX_CLIP_EFFECTS, ParamKind,
    ParamSpec, StackEdit, effect_spec,
};
pub use grade::{ColorGrade, LutEntry, LutId, LutUse};
pub use markers::{Marker, MarkerId, chapter_stamp};
pub use project::{
    Clip, ClipId, Crop, NO_SOURCE, Project, Source, SourceAudio, SourceId, SourceVideo, Speed, StreamRef, Track,
    TrackId, TrackKind, Transform, VideoHit, VideoKind,
};
pub use ramp::{RampError, RampId, RampParams, RampPreset, SpeedRamp, ramp_window};
pub use repair::{DEFAULT_FPS, MAX_DIM, MIN_DIM, finite_or, sane_dim};
pub use shake::{
    DEFAULT_SHAKE_SECONDS, MAX_SHAKE_EDGE, MAX_SHAKE_HZ, MIN_SHAKE_HZ, ShakeBlock, ShakeId, ShakeView, cover_scale,
};
pub use shape::{DEFAULT_SHAPE_SECONDS, ShapeClip, ShapeDraw, ShapeKind, ShapeShadow, ShapeStyle, ShapeStylePreset};
pub use shared::Shared;
pub use text::{
    AnimKind, CaptionWord, DEFAULT_FONT, DEFAULT_TEXT_SECONDS, Highlight, LoopKind, MAX_TEXT_DETAIL, Rgba, TextAlign,
    TextAnim, TextBox, TextClip, TextFx, TextLoop, TextStyle, text_detail, unstack,
};
pub use time::{Rational, STANDARD_FRAME_RATES, Time};
pub use transition::{
    ActiveTransition, DEFAULT_TRANSITION_SECONDS, Ease, MAX_TRANSITION_SECONDS, PlacedTransition, Transition,
    TransitionGroup, TransitionId, TransitionKind, TransitionLook,
};
pub use zoom::{
    DEFAULT_ZOOM_AMOUNT, DEFAULT_ZOOM_EASE_SECONDS, DEFAULT_ZOOM_SECONDS, MAX_ZOOM_AMOUNT, MIN_ZOOM_AMOUNT, ZoomBlock,
    ZoomId,
};
