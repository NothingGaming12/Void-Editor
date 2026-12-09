//! Clamping a requested move to the nearest valid one.
//!
//! A drag asks to move something by `delta`. When that spot is taken (it
//! would overlap a neighbour) or lies before zero, the move does not snap
//! back: it lands on the valid position closest to the requested one
//! between where it started and where it was dragged, i.e. flush against
//! the neighbour or zero it ran into. A free requested spot is always taken
//! whole, even past a neighbour.

use crate::Time;

/// The delta a move of `delta` actually makes.
///
/// `floor` is the smallest allowed delta (minus the earliest moving start,
/// so nothing goes before zero). `forbidden` holds the open intervals
/// `(a, b)` of deltas that overlap something: a moving span `[s, e)` and an
/// obstacle `[os, oe)` overlap for every delta in `(os - e, oe - s)`, so
/// touching ends (the interval's bounds) are allowed.
///
/// Returns `delta` itself when it is allowed; otherwise the allowed delta in
/// `[min(0, delta), max(0, delta)]` closest to `delta` (zero, the start
/// position, is a candidate too); `None` if no delta in that range is
/// allowed (e.g. a move onto another track with no room on the way).
pub fn clamp_move(delta: Time, floor: Time, forbidden: &[(Time, Time)]) -> Option<Time> {
    let ok = |d: Time| d >= floor && !forbidden.iter().any(|&(a, b)| a < d && d < b);
    if ok(delta) {
        return Some(delta);
    }
    let (lo, hi) = if delta < Time::ZERO { (delta, Time::ZERO) } else { (Time::ZERO, delta) };
    // The allowed set is a union of closed intervals whose ends are among
    // zero, the floor and the forbidden bounds: the closest allowed point
    // to `delta` is one of them.
    [Time::ZERO, floor]
        .into_iter()
        .chain(forbidden.iter().flat_map(|&(a, b)| [a, b]))
        .filter(|&d| d >= lo && d <= hi && ok(d))
        .min_by_key(|&d| (d - delta).0.abs())
}

/// The open interval of deltas for which the span `[start, end)` moved by
/// the delta overlaps the obstacle `[o_start, o_end)`.
pub fn overlap_deltas((start, end): (Time, Time), (o_start, o_end): (Time, Time)) -> (Time, Time) {
    (o_start - end, o_end - start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// A 0-10 span with a neighbour at `o`: its forbidden deltas.
    fn against(o: (f64, f64)) -> (Time, Time) {
        overlap_deltas((t(0.0), t(10.0)), (t(o.0), t(o.1)))
    }

    #[test]
    fn a_free_spot_is_taken_whole() {
        assert_eq!(clamp_move(t(3.0), t(0.0), &[against((20.0, 30.0))]), Some(t(3.0)));
        // Past the neighbour (12-14) to 15-25: free, so it goes there.
        assert_eq!(clamp_move(t(15.0), t(0.0), &[against((12.0, 14.0))]), Some(t(15.0)));
        // Touching ends is not an overlap.
        assert_eq!(clamp_move(t(2.0), t(0.0), &[against((12.0, 14.0))]), Some(t(2.0)));
    }

    #[test]
    fn before_zero_lands_on_zero() {
        // A span at 5-15 (floor -5) dragged 8 s left stops at 0.
        assert_eq!(clamp_move(t(-8.0), t(-5.0), &[]), Some(t(-5.0)));
    }

    #[test]
    fn into_a_right_neighbour_lands_flush_against_it() {
        assert_eq!(clamp_move(t(4.0), t(0.0), &[against((12.0, 20.0))]), Some(t(2.0)));
    }

    #[test]
    fn into_a_left_neighbour_lands_flush_against_it() {
        // A span at 20-30 (floor -20), a neighbour at 5-12: dragged 12 s left it stops at 12.
        let f = overlap_deltas((t(20.0), t(30.0)), (t(5.0), t(12.0)));
        assert_eq!(clamp_move(t(-12.0), t(-20.0), &[f]), Some(t(-8.0)));
    }

    #[test]
    fn the_nearest_gap_towards_the_pointer_wins() {
        // Neighbours at 12-14 and 25-30; dragged 16 s right (16-26 overlaps
        // the second): the gap 14-25 is reached, flush against 25.
        let f = [against((12.0, 14.0)), against((25.0, 30.0))];
        assert_eq!(clamp_move(t(16.0), t(0.0), &f), Some(t(15.0)));
        // Dragged 13 s (13-23 overlaps the first): the gap 14-25 holds a
        // 10 s span from 14, past the requested position, so it stops
        // before the first neighbour instead.
        assert_eq!(clamp_move(t(13.0), t(0.0), &f), Some(t(2.0)));
    }

    #[test]
    fn the_most_restrictive_member_decides() {
        // Two spans moving together: one 0-10 with a neighbour at 12, the
        // other 30-35 with a neighbour at 36.
        let f = [against((12.0, 20.0)), overlap_deltas((t(30.0), t(35.0)), (t(36.0), t(40.0)))];
        assert_eq!(clamp_move(t(5.0), t(0.0), &f), Some(t(1.0)));
    }

    #[test]
    fn no_room_on_the_way_is_refused() {
        // Moving straight onto another track (delta 0) where a clip sits.
        assert_eq!(clamp_move(t(0.0), t(0.0), &[against((5.0, 8.0))]), None);
        // A 10 s span between neighbours 6 s apart: no position fits.
        let f = [against((-20.0, 3.0)), against((9.0, 20.0))];
        assert_eq!(clamp_move(t(1.0), t(0.0), &f), None);
    }
}
