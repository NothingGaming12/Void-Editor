//! Live camera recording: with a zoom block selected, `R` (or "Record
//! camera" in its properties) plays the block while the focus follows the
//! mouse over the preview. See `docs/camera-follow-design.md`.
//!
//! - **Range:** the in/out marks where they overlap the block (re-records only
//!   that part), else the whole block. Playback starts a short pre-roll before
//!   it ([`PREROLL_SECONDS`] of wall time) and the take stops by itself at the
//!   end of the range.
//! - **Speed:** 100 % is ordinary playback. 50 % and 25 % move the playhead
//!   from here through `Player::seek` (the scrub path), silent, so the player's
//!   audio clock and decode policy are never touched.
//! - **Samples** are stamped with the time of the picture on screen
//!   (`Player::shown_time`), one per displayed frame (`void_core::Recorder`).
//! - **Stop:** release the key after holding it ([`HOLD_SECONDS`]), press it
//!   again, Space or Esc. The take is one undo step "Record camera".

use crate::app::EditorApp;
use crate::keymap::Action;
use egui::{Pos2, Rect, Stroke, StrokeKind, Vec2};
use std::time::Instant;
use void_core::{Project, Recorder, Time, ZoomBlock, ZoomId};

/// Wall-clock pre-roll before the recorded range, seconds.
pub const PREROLL_SECONDS: f64 = 1.0;
/// Holding the record key longer than this makes releasing it stop the take.
pub const HOLD_SECONDS: f64 = 0.35;
/// The recording speeds offered, percent of real time.
pub const RATES: [u32; 3] = [100, 50, 25];
/// The countdown lengths offered before a take, seconds (0 = none).
pub const COUNTDOWNS: [u32; 4] = [0, 3, 5, 10];
/// The countdown length when nothing is saved.
pub const DEFAULT_COUNTDOWN: u32 = 5;

/// A countdown before a take: the playhead is parked at the start of the
/// range, the preview shows the unzoomed frame with the focus rectangle
/// following the pointer (nothing is recorded), and at zero the take starts
/// like `R` does. Esc or the button again cancels it and changes nothing.
///
/// Pure data plus [`Countdown::tick`]: it never touches the player itself, so
/// the state machine is testable without a window.
pub struct Countdown {
    pub block: ZoomId,
    /// Length, seconds.
    pub seconds: u32,
    started: Instant,
    /// Where the playhead was before the countdown parked it.
    pub parked_from: Time,
    /// The last pointer position over the preview (frame fractions).
    pointer: Option<[f32; 2]>,
}

/// What a countdown does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    /// Still counting: the number to show (`seconds` down to 1).
    Showing(u32),
    /// Zero reached: start the take.
    Done,
}

impl Countdown {
    pub fn new(block: ZoomId, seconds: u32, parked_from: Time, now: Instant) -> Self {
        Self { block, seconds, started: now, parked_from, pointer: None }
    }

    /// The state `elapsed` seconds after the start: the whole number of
    /// seconds still to go, rounded up (5, 4, 3, 2, 1), then done.
    pub fn tick(&self, elapsed: f64) -> Tick {
        let left = self.seconds as f64 - elapsed.max(0.0);
        if left <= 0.0 { Tick::Done } else { Tick::Showing(left.ceil() as u32) }
    }
}

/// A saved countdown length, or the default when it is not one of
/// [`COUNTDOWNS`].
pub fn valid_countdown(seconds: u32) -> u32 {
    if COUNTDOWNS.contains(&seconds) { seconds } else { DEFAULT_COUNTDOWN }
}

/// A take being recorded.
pub struct Take {
    pub block: ZoomId,
    pub recorder: Recorder,
    /// Percent of real time.
    pub rate: u32,
    started: Instant,
    /// Where the playhead started (the pre-roll's start).
    from: Time,
    /// The record key is still down since the press that started the take.
    held: bool,
    /// Audio scrubbing as it was before a reduced-speed take.
    audio_scrub: bool,
    /// The last pointer position over the preview (frame fractions).
    pointer: Option<[f32; 2]>,
    /// The player has shown a picture from before the range since the take
    /// started. Until then the picture on screen may be a stale one from where
    /// the playhead was (possibly inside the range), which must not be sampled.
    primed: bool,
}

/// What a take records on `block`: the in/out marks where they overlap it
/// (at least a frame), else the whole block.
pub fn record_range(project: &Project, block: &ZoomBlock) -> (Time, Time) {
    let frame = Time::from_frame(1, project.frame_rate);
    if let Some((a, b)) = project.marked_range() {
        let (a, b) = (a.max(block.start), b.min(block.end()));
        if b - a >= frame && (a > block.start || b < block.end()) {
            return (a, b);
        }
    }
    (block.start, block.end())
}

/// Where a take of `range` at `rate` percent starts playing: a pre-roll of
/// [`PREROLL_SECONDS`] of wall time before it, not before zero.
pub fn preroll_start(range: (Time, Time), rate: u32) -> Time {
    (range.0 - Time::from_seconds(PREROLL_SECONDS * rate as f64 / 100.0)).max(Time::ZERO)
}

/// The playhead of a reduced-speed take `elapsed` seconds after it started.
pub fn driven_time(from: Time, rate: u32, elapsed: f64) -> Time {
    from + Time::from_seconds(elapsed * rate as f64 / 100.0)
}

/// Whether a picture of time `shown` proves the pre-roll seek has landed: it
/// is from before the recorded range (or its very first frame, when the range
/// starts at zero and there is no pre-roll).
pub fn primed(shown: Time, range: (Time, Time)) -> bool {
    shown <= range.0
}

/// Start a take on the selected zoom block.
pub fn start(app: &mut EditorApp) {
    let Some(block) = crate::zoom_ui::selected(&app.project, &app.selection).cloned() else {
        app.status = Some("Select a zoom block first: Record camera makes its focus follow the mouse".into());
        return;
    };
    let rate = if RATES.contains(&app.settings.camera_rate) { app.settings.camera_rate } else { 100 };
    let range = record_range(&app.project, &block);
    let from = preroll_start(range, rate);
    app.tools.zoom_drag = None;
    app.player.pause();
    app.player.seek(from);
    let audio_scrub = app.player.audio_scrub();
    if rate == 100 {
        app.player.play();
    } else {
        app.player.set_audio_scrub(false);
    }
    app.tools.camera = Some(Take {
        block: block.id,
        recorder: Recorder::new(range, app.project.frame_rate),
        rate,
        started: Instant::now(),
        from,
        held: true,
        audio_scrub,
        pointer: None,
        primed: false,
    });
    let part = if range == (block.start, block.end()) { "the block" } else { "the marked part of the block" };
    app.status = Some(format!(
        "Recording camera over {part} at {rate}%: follow the subject with the mouse on the preview. Release R (or press it again, Space, Esc) to stop"
    ));
}

/// "Record camera" from the button or its countdown action: count down first
/// (when the setting is above 0), parking the playhead at the start of the
/// range, then [`start`]. While a countdown runs, calling it again cancels it.
pub fn start_countdown(app: &mut EditorApp) {
    if app.tools.countdown.is_some() {
        cancel_countdown(app);
        return;
    }
    let seconds = valid_countdown(app.settings.camera_countdown);
    if seconds == 0 {
        start(app);
        return;
    }
    let Some(block) = crate::zoom_ui::selected(&app.project, &app.selection).cloned() else {
        app.status = Some("Select a zoom block first: Record camera makes its focus follow the mouse".into());
        return;
    };
    let range = record_range(&app.project, &block);
    let parked_from = app.player.position();
    app.tools.zoom_drag = None;
    app.player.pause();
    app.player.seek(range.0);
    app.tools.countdown = Some(Countdown::new(block.id, seconds, parked_from, Instant::now()));
    app.status = Some("Countdown: put the camera on the subject with the mouse. Esc cancels".into());
}

/// Cancel a running countdown: the playhead goes back to where it was and
/// nothing else changed.
pub fn cancel_countdown(app: &mut EditorApp) {
    if let Some(c) = app.tools.countdown.take() {
        app.player.seek(c.parked_from);
        app.status = Some("Countdown cancelled".into());
    }
}

/// Advance a countdown; at zero it becomes a take. Call once per UI frame.
pub fn step_countdown(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(c) = &app.tools.countdown else { return };
    if app.project.zoom(c.block).is_none() {
        app.tools.countdown = None;
        return;
    }
    if c.tick(c.started.elapsed().as_secs_f64()) == Tick::Done {
        app.tools.countdown = None;
        start(app);
    }
    ctx.request_repaint();
}

/// Advance a take: move a reduced-speed playhead, stop on key release or at
/// the end of the range. Call once per UI frame, before the player updates.
pub fn step(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(take) = &mut app.tools.camera else { return };
    if app.project.zoom(take.block).is_none() {
        stop(app, false);
        return;
    }
    let elapsed = take.started.elapsed().as_secs_f64();
    let keys = app.keymap.bindings(Action::RecordCamera).to_vec();
    let down = ctx.input(|i| keys.iter().any(|b| i.key_down(b.key)));
    let mut done = false;
    if take.held && !down {
        take.held = false;
        done = elapsed > HOLD_SECONDS;
    }
    let end = take.recorder.range.1;
    if take.rate == 100 {
        // Ordinary playback; it stops by itself at the end of the timeline.
        done |= !app.player.is_playing() && elapsed > 0.5;
    } else {
        let t = driven_time(take.from, take.rate, elapsed);
        app.player.seek(t.min(end));
        done |= t >= end + Time::from_seconds(0.25);
    }
    let shown = app.player.shown_time().unwrap_or(app.player.position());
    take.primed |= primed(shown, take.recorder.range);
    done |= take.primed && take.recorder.finished(shown);
    if done {
        stop(app, true);
    }
    ctx.request_repaint();
}

/// End the take; with `keep`, put it on the block as one undo step.
pub fn stop(app: &mut EditorApp, keep: bool) {
    let Some(take) = app.tools.camera.take() else { return };
    app.player.pause();
    if take.rate != 100 {
        app.player.set_audio_scrub(take.audio_scrub);
    }
    let range = take.recorder.range;
    app.player.seek(range.0);
    if !keep {
        return;
    }
    let samples = take.recorder.samples().to_vec();
    let fps = app.project.frame_rate;
    let mut points = 0;
    app.edit("Record camera", |p| {
        let Some(mut z) = p.zoom(take.block).cloned() else { return false };
        if !z.apply_take(range, &samples, fps) {
            return false;
        }
        if let Some(void_core::FocusMotion::Path(path)) = &z.motion {
            points = path.points.len();
        }
        p.set_zoom(take.block, &z)
    });
    app.status = Some(if samples.len() < 2 {
        "Nothing recorded: keep the pointer over the preview while it plays".into()
    } else {
        format!(
            "Camera recorded: {} frames, kept as {points} points. Smoothing, offset and scale are in the properties",
            samples.len()
        )
    });
}

/// The preview during a countdown: the focus rectangle under the pointer (not
/// recorded) and the number, large and centred. The pointer is swallowed, so
/// nothing else on the preview reacts. Call with the unzoomed picture's rect.
pub fn countdown_overlay(app: &mut EditorApp, ui: &mut egui::Ui, canvas: Rect) {
    let Some(block) = app.tools.countdown.as_ref().and_then(|c| app.project.zoom(c.block)).cloned() else { return };
    let _ = ui.interact(canvas, ui.scope_id().with("camera-countdown"), egui::Sense::click_and_drag());
    let pos = ui.input(|i| i.pointer.latest_pos()).map(|p| {
        [
            ((p.x - canvas.left()) / canvas.width()).clamp(0.0, 1.0),
            ((p.y - canvas.top()) / canvas.height()).clamp(0.0, 1.0),
        ]
    });
    let Some(c) = &mut app.tools.countdown else { return };
    if pos.is_some() {
        c.pointer = pos;
    }
    let number = match c.tick(c.started.elapsed().as_secs_f64()) {
        Tick::Showing(n) => n,
        Tick::Done => return,
    };
    let roles = &app.theme.overlay;
    let painter = ui.painter_at(canvas);
    let to_screen = |f: [f32; 2]| canvas.min + Vec2::new(f[0] * canvas.width(), f[1] * canvas.height());
    if let Some(f) = c.pointer {
        let r = ZoomBlock { focus: f, motion: None, ..block }.focus_rect();
        let rect =
            Rect::from_min_size(to_screen([r[0], r[1]]), Vec2::new(r[2] * canvas.width(), r[3] * canvas.height()));
        painter.rect_stroke(rect, 0.0, Stroke::new(1.5, roles.clip_zoom), StrokeKind::Middle);
    }
    let size = (canvas.height() * 0.4).clamp(48.0, 280.0);
    let galley = painter.layout_no_wrap(number.to_string(), crate::style::semibold(size), roles.accent);
    let at = canvas.center() - galley.size() / 2.0;
    painter.rect_filled(
        Rect::from_center_size(canvas.center(), galley.size() + Vec2::splat(size * 0.3)),
        size * 0.15,
        crate::theme::with_alpha(roles.letterbox, 0.55),
    );
    painter.galley(at, galley, roles.accent);
}

/// The preview while recording: sample the pointer, draw where the camera
/// looks and the path so far. Call with the unzoomed picture's rect.
pub fn overlay(app: &mut EditorApp, ui: &mut egui::Ui, canvas: Rect) {
    let Some(block) = app.tools.camera.as_ref().and_then(|t| app.project.zoom(t.block)).cloned() else { return };
    // Keep the pointer from starting other gestures on the preview.
    let _ = ui.interact(canvas, ui.scope_id().with("camera-record"), egui::Sense::click_and_drag());
    let pos = ui.input(|i| i.pointer.latest_pos()).map(|p| {
        [
            ((p.x - canvas.left()) / canvas.width()).clamp(0.0, 1.0),
            ((p.y - canvas.top()) / canvas.height()).clamp(0.0, 1.0),
        ]
    });
    let shown = app.player.shown_time().unwrap_or(app.player.position());
    let Some(take) = &mut app.tools.camera else { return };
    if pos.is_some() {
        take.pointer = pos;
    }
    take.primed |= primed(shown, take.recorder.range);
    if let Some(p) = take.pointer
        && take.primed
    {
        take.recorder.sample(shown, p);
    }
    let roles = &app.theme.overlay;
    let painter = ui.painter_at(canvas);
    let to_screen = |f: [f32; 2]| canvas.min + Vec2::new(f[0] * canvas.width(), f[1] * canvas.height());
    // The path so far.
    let trail: Vec<Pos2> = take.recorder.samples().iter().map(|s| to_screen([s.1, s.2])).collect();
    if trail.len() > 1 {
        painter.add(egui::Shape::line(trail, Stroke::new(1.5, roles.clip_zoom)));
    }
    if let Some(f) = take.pointer {
        let r = ZoomBlock { focus: f, motion: None, ..block }.focus_rect();
        let rect =
            Rect::from_min_size(to_screen([r[0], r[1]]), Vec2::new(r[2] * canvas.width(), r[3] * canvas.height()));
        painter.rect_stroke(rect, 0.0, Stroke::new(1.5, roles.clip_zoom), StrokeKind::Middle);
    }
    let range = take.recorder.range;
    let inside = shown >= range.0;
    let label = format!(
        "{}  {}%  {}",
        if inside { "REC" } else { "get ready" },
        take.rate,
        if inside { format!("{:.1} s left", (range.1 - shown).as_seconds().max(0.0)) } else { String::new() }
    );
    let galley = painter.layout_no_wrap(label, egui::FontId::proportional(12.0), roles.text);
    let pos = canvas.left_top() + Vec2::new(10.0, 10.0);
    painter.rect_filled(
        Rect::from_min_size(pos, galley.size()).expand(4.0),
        3.0,
        crate::theme::with_alpha(roles.letterbox, 0.75),
    );
    painter.galley(pos, galley, if inside { roles.danger } else { roles.text });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    #[test]
    fn the_countdown_counts_whole_seconds_down_then_finishes() {
        let c = Countdown::new(1, 5, Time::ZERO, Instant::now());
        assert_eq!(c.tick(0.0), Tick::Showing(5));
        assert_eq!(c.tick(0.9), Tick::Showing(5));
        assert_eq!(c.tick(1.0), Tick::Showing(4));
        assert_eq!(c.tick(4.2), Tick::Showing(1));
        assert_eq!(c.tick(4.999), Tick::Showing(1));
        assert_eq!(c.tick(5.0), Tick::Done);
        assert_eq!(c.tick(60.0), Tick::Done);
        // A clock that runs backwards doesn't count past the start.
        assert_eq!(c.tick(-1.0), Tick::Showing(5));
        assert_eq!(Countdown::new(1, 0, Time::ZERO, Instant::now()).tick(0.0), Tick::Done);
    }

    #[test]
    fn countdown_lengths_are_zero_three_five_or_ten() {
        for s in COUNTDOWNS {
            assert_eq!(valid_countdown(s), s);
        }
        assert_eq!(valid_countdown(7), DEFAULT_COUNTDOWN);
        assert_eq!(DEFAULT_COUNTDOWN, 5);
        assert!(COUNTDOWNS.contains(&DEFAULT_COUNTDOWN));
    }

    #[test]
    fn the_range_is_the_marked_part_of_the_block_else_all_of_it() {
        let mut p = Project::default();
        let id = p.add_zoom(secs(10.0), secs(4.0)).unwrap();
        let b = p.zoom(id).unwrap().clone();
        assert_eq!(record_range(&p, &b), (secs(10.0), secs(14.0)));
        p.in_point = Some(secs(11.0));
        p.out_point = Some(secs(12.5));
        assert_eq!(record_range(&p, &b), (secs(11.0), secs(12.5)));
        // Marks hanging over the block: clipped to it.
        p.in_point = Some(secs(8.0));
        assert_eq!(record_range(&p, &b), (secs(10.0), secs(12.5)));
        // Marks around the whole block, or beside it: the whole block.
        p.out_point = Some(secs(20.0));
        assert_eq!(record_range(&p, &b), (secs(10.0), secs(14.0)));
        p.in_point = Some(secs(1.0));
        p.out_point = Some(secs(2.0));
        assert_eq!(record_range(&p, &b), (secs(10.0), secs(14.0)));
    }

    #[test]
    fn reduced_speeds_preroll_and_play_slower() {
        let range = (secs(10.0), secs(14.0));
        assert_eq!(preroll_start(range, 100), secs(9.0));
        assert_eq!(preroll_start(range, 50), secs(9.5));
        assert_eq!(preroll_start(range, 25), secs(9.75));
        assert_eq!(preroll_start((secs(0.2), secs(1.0)), 100), Time::ZERO);
        assert_eq!(driven_time(secs(9.75), 25, 4.0), secs(10.75));
        assert_eq!(driven_time(secs(9.5), 50, 2.0), secs(10.5));
    }

    #[test]
    fn a_stale_picture_inside_the_range_is_not_sampled() {
        let range = (secs(10.0), secs(14.0));
        // The playhead sat at 12 s when R was pressed: that picture is still up.
        assert!(!primed(secs(12.0), range));
        // The pre-roll picture has arrived.
        assert!(primed(secs(9.0), range));
        assert!(primed(secs(10.0), range));
        assert!(primed(Time::ZERO, (Time::ZERO, secs(2.0))));
    }
}
