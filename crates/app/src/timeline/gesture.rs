//! Gesture state: the drag in progress (kept across frames) and what it
//! produces in the current frame.

use super::*;

/// What the gesture in progress produces this frame: the edited project it
/// previews (which becomes the edit on release) and the hints drawn over
/// the rows.
#[derive(Default)]
pub(super) struct LiveGesture {
    /// The project as the gesture would leave it, drawn instead of the
    /// committed one.
    pub(super) preview: Option<Project>,
    /// Where refused clips would go: `(row, start, end)`, in the danger colour.
    pub(super) invalid_ghost: Option<Vec<(usize, Time, Time)>>,
    /// A refused zoom, blur or shake block move:
    /// `(start, end, blur lane, shake lane, blur sub-lane)`.
    pub(super) invalid_zoom: Option<(Time, Time, bool, bool, u32)>,
    /// The snap point used, drawn as a line.
    pub(super) snap_line: Option<Time>,
    /// The selection box being dragged.
    pub(super) select_box: Option<Rect>,
}
