//! The animation engine (docs/design-system.md section 9): keyed animated
//! values for egui.
//!
//! Each value lives in egui's temp memory under an [`egui::Id`] and is
//! stepped with the frame's real time ([`egui::InputState::time`]) when it is
//! read, so an animation costs a few floats per frame and nothing when it is
//! not drawn. A value that is still moving asks for the next frame
//! (`request_repaint`); a settled one asks for nothing, so an idle UI
//! sleeps. With Reduce animations ([`crate::design::Effects::reduce_motion`])
//! every value jumps to its target at once.
//!
//! This is UI state only: nothing here touches the project (no keyframes).

use super::tokens::{Easing, Spring};
use egui::{Context, Id, Response};

/// Longest step a spring takes in one go (sub-stepped below this).
const MAX_STEP: f32 = 1.0 / 120.0;
/// Longest time a value advances in one frame (a stalled frame or a value
/// that was not drawn for a while does not jump).
const MAX_FRAME: f32 = 1.0 / 20.0;
/// A spring this close to its target, this slowly, is settled.
const SETTLE_DISTANCE: f32 = 0.001;
const SETTLE_SPEED: f32 = 0.01;

#[derive(Clone, Copy, Debug)]
struct SpringState {
    value: f32,
    velocity: f32,
    /// `input.time` when last stepped.
    time: f64,
}

#[derive(Clone, Copy, Debug)]
struct TweenState {
    from: f32,
    to: f32,
    start: f64,
    value: f32,
}

fn now(ctx: &Context) -> f64 {
    ctx.input(|i| i.time)
}

fn reduced(ctx: &Context) -> bool {
    crate::design::effects(ctx).reduce_motion
}

/// One semi-implicit Euler step of a mass-1 spring towards `target`.
fn step(value: &mut f32, velocity: &mut f32, target: f32, spring: Spring, dt: f32) {
    let (k, c) = (spring.stiffness(), spring.damping());
    let mut left = dt;
    while left > 0.0 {
        let h = left.min(MAX_STEP);
        let accel = -k * (*value - target) - c * *velocity;
        *velocity += accel * h;
        *value += *velocity * h;
        left -= h;
    }
}

fn settled(value: f32, velocity: f32, target: f32) -> bool {
    (value - target).abs() < SETTLE_DISTANCE && velocity.abs() < SETTLE_SPEED
}

/// The value under `id`, springing towards `target`. Starts at `target` the
/// first time it is read (use [`spring_from`] to start elsewhere).
pub fn spring(ctx: &Context, id: Id, target: f32, spring: Spring) -> f32 {
    spring_from(ctx, id, target, target, spring)
}

/// [`spring`], starting at `initial` the first time `id` is read (a pop-in
/// starts at its "from" value).
pub fn spring_from(ctx: &Context, id: Id, initial: f32, target: f32, spring: Spring) -> f32 {
    let t = now(ctx);
    let reduce = reduced(ctx);
    // Updated in place: reading a value allocates nothing once it exists.
    let (value, moving) = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_insert_with(id, || SpringState { value: initial, velocity: 0.0, time: t });
        if reduce {
            *s = SpringState { value: target, velocity: 0.0, time: t };
            return (target, false);
        }
        let dt = ((t - s.time) as f32).clamp(0.0, MAX_FRAME);
        s.time = t;
        if !settled(s.value, s.velocity, target) {
            step(&mut s.value, &mut s.velocity, target, spring, dt);
        }
        if settled(s.value, s.velocity, target) {
            s.value = target;
            s.velocity = 0.0;
            (target, false)
        } else {
            (s.value, true)
        }
    });
    if moving {
        ctx.request_repaint();
    }
    value
}

/// Forget the value under `id`: the next read starts fresh (a dialog that
/// opens again pops in again).
pub fn reset(ctx: &Context, id: Id) {
    ctx.data_mut(|d| {
        d.remove::<SpringState>(id);
        d.remove::<TweenState>(id);
    });
}

/// The value under `id`, easing to `target` over `duration` seconds on
/// `easing`; a new target restarts the ease from where the value is.
pub fn ease(ctx: &Context, id: Id, target: f32, duration: f32, easing: Easing) -> f32 {
    let t = now(ctx);
    let reduce = reduced(ctx) || duration <= 0.0;
    let (value, moving) = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_insert_with(id, || TweenState { from: target, to: target, start: t, value: target });
        if reduce {
            *s = TweenState { from: target, to: target, start: t, value: target };
            return (target, false);
        }
        if s.to != target {
            *s = TweenState { from: s.value, to: target, start: t, value: s.value };
        }
        let f = ((t - s.start) as f32 / duration).clamp(0.0, 1.0);
        s.value = s.from + (s.to - s.from) * easing.at(f);
        if f < 1.0 {
            (s.value, true)
        } else {
            s.value = s.to;
            (s.value, false)
        }
    });
    if moving {
        ctx.request_repaint();
    }
    value
}

/// Animated interaction state of a widget (0 = off, 1 = fully on).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Interact {
    pub hover: f32,
    pub press: f32,
    pub focus: f32,
}

/// Hover, press and keyboard focus of `response`, each eased so colours
/// fade instead of switching (docs/design-system.md, Motion).
pub fn interact(ctx: &Context, response: &Response) -> Interact {
    let id = response.id;
    let enabled = response.enabled();
    let hovered = enabled && (response.hovered() || response.is_pointer_button_down_on());
    let pressed = enabled && response.is_pointer_button_down_on();
    Interact {
        hover: spring(ctx, id.with("motion-hover"), hovered as u8 as f32, Spring::SNAPPY),
        press: spring(ctx, id.with("motion-press"), pressed as u8 as f32, Spring::SNAPPY),
        focus: spring(ctx, id.with("motion-focus"), response.has_focus() as u8 as f32, Spring::SNAPPY),
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default)]
struct IdleState {
    /// When the condition last stopped holding.
    since: Option<f64>,
}

/// Whether `busy` has been false for at least `after` seconds (idle
/// hints, auto-hiding overlays). Wakes the UI once when the time is up instead of
/// repainting meanwhile.
#[cfg_attr(not(test), allow(dead_code))] // the restyle's motion pass uses it (docs/design-system.md, PR plan)
pub fn idle(ctx: &Context, id: Id, busy: bool, after: f64) -> bool {
    let t = now(ctx);
    let id = id.with("motion-idle");
    let mut s = ctx.data(|d| d.get_temp::<IdleState>(id)).unwrap_or_default();
    if busy {
        s.since = None;
    } else if s.since.is_none() {
        s.since = Some(t);
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    match s.since {
        None => false,
        Some(since) if t - since >= after => true,
        Some(since) => {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(after - (t - since)));
            false
        }
    }
}

/// An opening: `(scale, opacity)` of something that appeared when
/// [`start_pop`] ran for `id` (dialogs, menus): a short eased fade and a
/// slight scale-up, no overshoot ([`super::tokens::dur::OPEN`]). With
/// reduced motion both are 1 at once.
pub fn pop_in(ctx: &Context, id: Id) -> (f32, f32) {
    use super::tokens::dur::OPEN;
    let scale = ease(ctx, id.with("pop-scale"), 1.0, OPEN, Easing::DECELERATE);
    let opacity = ease(ctx, id.with("pop-opacity"), 1.0, OPEN, Easing::DECELERATE);
    (scale, opacity)
}

/// Start an opening under `id` (call when the thing opens): the next
/// [`pop_in`] reads start from [`super::tokens::OPEN_FROM_SCALE`] and transparent.
pub fn start_pop(ctx: &Context, id: Id) {
    let t = now(ctx);
    let from = super::tokens::OPEN_FROM_SCALE;
    ctx.data_mut(|d| {
        d.insert_temp(id.with("pop-scale"), TweenState { from, to: 1.0, start: t, value: from });
        d.insert_temp(id.with("pop-opacity"), TweenState { from: 0.0, to: 1.0, start: t, value: 0.0 })
    });
}

/// Whether decorative motion runs this frame
/// ([`crate::design::Effects::decorative_motion`]).
pub fn decorative(ctx: &Context) -> bool {
    crate::design::effects(ctx).decorative_motion()
}

#[derive(Clone, Copy, Debug)]
struct ChangeState {
    key: u64,
    /// When `key` last changed (`None`: never, nothing to fade).
    since: Option<f64>,
}

/// Opacity (0 to 1) of content that cross-fades in whenever `key` changes:
/// a page of Preferences, a dialog's tab, a status message. The first read
/// shows the content at once (an opening dialog has its own pop-in); later
/// changes fade the new content in over [`super::tokens::dur::MOVE`],
/// decelerating. Decorative: none with Reduce animations or at Low quality.
pub fn fade_on_change(ctx: &Context, id: Id, key: u64) -> f32 {
    use super::tokens::dur::MOVE;
    let t = now(ctx);
    let animate = decorative(ctx);
    let since = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_insert_with(id, || ChangeState { key, since: None });
        if s.key != key {
            *s = ChangeState { key, since: animate.then_some(t) };
        }
        s.since
    });
    let Some(since) = since.filter(|_| animate) else { return 1.0 };
    let f = ((t - since) as f32 / MOVE).clamp(0.0, 1.0);
    if f < 1.0 {
        ctx.request_repaint();
    }
    Easing::DECELERATE.at(f)
}

#[derive(Clone, Copy, Debug, Default)]
struct ListState {
    /// The pass the list was last drawn in.
    pass: u64,
    /// Whether it was also drawn in the pass before that one (rows that
    /// appear in a list on screen animate; a list that just appeared does not).
    continuing: bool,
}

#[derive(Clone, Copy, Debug)]
struct RowState {
    /// The row's top, relative to its list, when last drawn.
    y: f32,
    /// Painted offset from that top (springs back to 0 after the row moved).
    offset: f32,
    velocity: f32,
    time: f64,
    /// When the row appeared in a list on screen (`None`: it was there when
    /// the list appeared).
    born: Option<f64>,
}

/// How one list row is painted this frame ([`list_row`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowMotion {
    /// Fades a new row in.
    pub opacity: f32,
    /// Vertical offset from the row's laid-out place: a row whose place
    /// changed (a row above it was removed or added) slides there.
    pub dy: f32,
}

impl RowMotion {
    pub const STILL: RowMotion = RowMotion { opacity: 1.0, dy: 0.0 };
}

/// Start drawing the list `list` this frame; returns whether rows that
/// appear or move should animate (the list was on screen last frame too).
pub fn list_begin(ctx: &Context, list: Id) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_default::<ListState>(list);
        if s.pass != pass {
            s.continuing = s.pass + 1 == pass;
            s.pass = pass;
        }
        s.continuing
    })
}

/// The motion of row `row` laid out at `y` (relative to its list's top, so
/// scrolling moves nothing) in a list that [`list_begin`] reported as
/// `continuing`: a row new to a list on screen fades in over
/// [`super::tokens::dur::MOVE`]; a row whose place changed slides there
/// with [`Spring::SNAPPY`] (a removal closes its gap smoothly). Only the
/// painting moves; the row's hit area is at its new place at once. With
/// decorative motion off every row is [`RowMotion::STILL`].
pub fn list_row(ctx: &Context, row: Id, y: f32, continuing: bool) -> RowMotion {
    use super::tokens::dur::MOVE;
    let t = now(ctx);
    let animate = continuing && decorative(ctx);
    let (motion, moving) = ctx.data_mut(|d| {
        let mut fresh = false;
        let s = d.get_temp_mut_or_insert_with(row, || {
            fresh = true;
            RowState { y, offset: 0.0, velocity: 0.0, time: t, born: None }
        });
        if fresh && animate {
            s.born = Some(t);
        }
        if !animate {
            *s = RowState { y, offset: 0.0, velocity: 0.0, time: t, born: None };
            return (RowMotion::STILL, false);
        }
        // The frame a row's place changes it is painted exactly where it
        // was; it slides from the next frame on.
        let moved = (s.y - y).abs() > 0.5;
        if moved {
            s.offset += s.y - y;
            s.y = y;
        }
        let dt = ((t - s.time) as f32).clamp(0.0, MAX_FRAME);
        s.time = t;
        if !moved && !settled(s.offset, s.velocity, 0.0) {
            step(&mut s.offset, &mut s.velocity, 0.0, Spring::SNAPPY, dt);
        }
        let mut moving = false;
        if !moved && (settled(s.offset, s.velocity, 0.0) || s.offset.abs() < 0.25 && s.velocity.abs() < 1.0) {
            (s.offset, s.velocity) = (0.0, 0.0);
        } else {
            moving = true;
        }
        let opacity = match s.born {
            Some(born) => {
                let f = ((t - born) as f32 / MOVE).clamp(0.0, 1.0);
                if f >= 1.0 {
                    s.born = None;
                } else {
                    moving = true;
                }
                Easing::DECELERATE.at(f)
            }
            None => 1.0,
        };
        (RowMotion { opacity, dy: s.offset }, moving)
    });
    if moving {
        ctx.request_repaint();
    }
    motion
}

/// Draw one row of an animated list: `add` lays the row out as usual, and
/// its painting is faded and offset by [`list_row`] (`origin` = the list's
/// top, `continuing` from [`list_begin`]).
pub fn list_item<R>(
    ui: &mut egui::Ui,
    row: Id,
    origin: f32,
    continuing: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let m = list_row(ui.ctx(), row, ui.cursor().top() - origin, continuing);
    let layer = ui.layer_id();
    let start = ui.ctx().graphics(|g| g.get(layer).map_or(egui::layers::ShapeIdx(0), |l| l.next_idx()));
    // The row's own id (not its position), so its widgets keep their state
    // when rows above it come and go.
    let (r, end) = ui
        .scope_builder(egui::UiBuilder::new().id_salt(row), |ui| {
            if m.opacity < 1.0 {
                ui.multiply_opacity(m.opacity);
            }
            let r = add(ui);
            (r, ui.cursor().top())
        })
        .inner;
    // The list continues where the row's own layout ended, as if there were
    // no scope (a scope adds item spacing after a row that ends in space).
    let gap = end - ui.cursor().top();
    if gap != 0.0 {
        ui.add_space(gap);
    }
    if m.dy != 0.0 {
        let shift = egui::emath::TSTransform::from_translation(egui::vec2(0.0, m.dy));
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(layer);
            let end = list.next_idx();
            list.transform_range(start, end, shift);
        });
    }
    r
}

#[derive(Clone, Copy, Debug)]
struct ShownState {
    pass: u64,
    since: f64,
}

/// How long (seconds) the thing under `id` has been drawn without a break:
/// a spinner shown only after a short wait, so quick work never flashes one.
pub fn shown_for(ctx: &Context, id: Id) -> f64 {
    let (t, pass) = (now(ctx), ctx.cumulative_pass_nr());
    ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_insert_with(id, || ShownState { pass, since: t });
        if s.pass + 1 < pass {
            s.since = t;
        }
        s.pass = pass;
        t - s.since
    })
}

/// The transform that scales a layer by `scale` about `center` (pop-ins
/// of whole windows: `Context::set_transform_layer`).
pub fn scale_about(center: egui::Pos2, scale: f32) -> egui::emath::TSTransform {
    egui::emath::TSTransform::new(center.to_vec2() * (1.0 - scale), scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{Effects, Quality};

    /// Run `frames` frames of `dt` seconds each, calling `f` in each; returns
    /// whether the last frame asked for a repaint.
    fn run(ctx: &Context, frames: usize, dt: f64, mut f: impl FnMut(&Context)) -> bool {
        let mut repaint = false;
        for i in 0..frames {
            let input = egui::RawInput { time: Some(i as f64 * dt), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| f(ui.ctx()));
            out.textures_delta.clear(); // no renderer in tests
            repaint = out.viewport_output.values().any(|v| v.repaint_delay.is_zero());
        }
        repaint
    }

    fn ctx_with(reduce_motion: bool) -> Context {
        let ctx = Context::default();
        // Effects are published at the start of each frame by the app; tests
        // publish once (temp memory survives frames).
        crate::design::set_effects(&ctx, Effects { quality: Quality::High, reduce_motion });
        ctx
    }

    #[test]
    fn springs_reach_their_target_and_settle() {
        let ctx = ctx_with(false);
        let id = Id::unique("s");
        let mut values = vec![];
        let still_moving = run(&ctx, 120, 1.0 / 60.0, |c| values.push(spring_from(c, id, 0.0, 1.0, Spring::SNAPPY)));
        assert_eq!(*values.last().unwrap(), 1.0, "settled exactly on the target");
        assert!(!still_moving, "a settled spring asks for no repaint");
        let peak = values.iter().copied().fold(0.0, f32::max);
        assert!(peak < 1.01, "snappy barely overshoots: {peak}");
        // Most of the way there within the 150-220 ms motion band.
        assert!(values[12] > 0.85, "after 200 ms: {}", values[12]);
        // Snappy barely overshoots; gentle never does.
        let ctx = ctx_with(false);
        let mut gentle = vec![];
        run(&ctx, 120, 1.0 / 60.0, |c| gentle.push(spring_from(c, Id::unique("g"), 0.0, 1.0, Spring::GENTLE)));
        assert!(gentle.iter().all(|v| *v <= 1.0 + 1e-4));
    }

    #[test]
    fn springs_are_frame_rate_independent_and_survive_stalls() {
        let at = |fps: f64| {
            let ctx = ctx_with(false);
            let mut v = 0.0;
            run(&ctx, (fps * 0.15) as usize, 1.0 / fps, |c| {
                v = spring_from(c, Id::unique("f"), 0.0, 1.0, Spring::SNAPPY)
            });
            v
        };
        let (a, b) = (at(60.0), at(144.0));
        assert!((a - b).abs() < 0.08, "60 Hz {a} vs 144 Hz {b}");
        // A 2 s stall advances at most one clamped frame, no explosion.
        let ctx = ctx_with(false);
        let mut v = 0.0;
        run(&ctx, 3, 2.0, |c| v = spring_from(c, Id::unique("stall"), 0.0, 1.0, Spring::SNAPPY));
        assert!(v.is_finite() && (0.0..=1.2).contains(&v), "{v}");
    }

    #[test]
    fn reduced_motion_jumps_to_targets() {
        let ctx = ctx_with(true);
        let mut v = (0.0, 0.0);
        // A few frames: egui repaints after its first frames by itself.
        let repaint = run(&ctx, 5, 1.0 / 60.0, |c| {
            v = (
                spring_from(c, Id::unique("r"), 0.0, 1.0, Spring::GENTLE),
                ease(c, Id::unique("e"), 5.0, 1.0, Easing::STANDARD),
            )
        });
        assert_eq!(v, (1.0, 5.0));
        assert!(!repaint);
    }

    #[test]
    fn eases_restart_from_where_they_are() {
        let ctx = ctx_with(false);
        let id = Id::unique("ease");
        let mut values = vec![];
        let mut target = 0.0;
        run(&ctx, 40, 0.01, |c| {
            if values.len() == 1 {
                target = 1.0;
            }
            if values.len() == 10 {
                target = 0.0; // reverse mid-way
            }
            values.push(ease(c, id, target, 0.2, Easing::LINEAR));
        });
        let turn = values[10];
        assert!(turn > 0.3 && turn < 0.6, "{turn}");
        assert!((values[11] - turn).abs() < 0.1, "no jump when the target flips");
        assert_eq!(*values.last().unwrap(), 0.0);
    }

    #[test]
    fn changes_fade_in_once_and_first_reads_do_not() {
        let ctx = ctx_with(false);
        let id = Id::unique("page");
        let mut values = vec![];
        let mut key = 1;
        let last_repaints = run(&ctx, 30, 1.0 / 60.0, |c| {
            if values.len() == 5 {
                key = 2;
            }
            values.push(fade_on_change(c, id, key));
        });
        assert!(values[..5].iter().all(|v| *v == 1.0), "the first page shows at once");
        assert!(values[5] < 0.1, "a new page starts faint: {}", values[5]);
        assert!(values[9] > 0.6, "and is mostly in after ~70 ms: {}", values[9]);
        assert_eq!(*values.last().unwrap(), 1.0);
        assert!(!last_repaints, "settled: no repaint");
        // Low quality and Reduce animations: no fade.
        for effects in [
            Effects { quality: Quality::Low, reduce_motion: false },
            Effects { quality: Quality::High, reduce_motion: true },
        ] {
            let ctx = Context::default();
            crate::design::set_effects(&ctx, effects);
            let mut v = vec![];
            run(&ctx, 4, 1.0 / 60.0, |c| v.push(fade_on_change(c, id, v.len() as u64)));
            assert!(v.iter().all(|v| *v == 1.0), "{effects:?}: {v:?}");
        }
    }

    #[test]
    fn list_rows_fade_in_and_slide_into_gaps_only_in_a_list_on_screen() {
        let ctx = ctx_with(false);
        let list = Id::unique("list");
        let (a, b, c) = (Id::unique("a"), Id::unique("b"), Id::unique("c"));
        let mut frames: Vec<Vec<RowMotion>> = vec![];
        let repaint = run(&ctx, 40, 1.0 / 60.0, |cx| {
            let n = frames.len();
            let on = list_begin(cx, list);
            let mut rows = vec![];
            // Frame 0: a, b (the list appears: still). Frame 5: c is added at
            // the end. Frame 20: a is removed, so b and c move up 22 points.
            if n < 20 {
                rows.push(list_row(cx, a, 0.0, on));
            }
            let top = if n < 20 { 22.0 } else { 0.0 };
            rows.push(list_row(cx, b, top, on));
            if n >= 5 {
                rows.push(list_row(cx, c, top + 22.0, on));
            }
            frames.push(rows);
        });
        assert!(frames[0].iter().all(|m| *m == RowMotion::STILL), "a list that appears doesn't animate");
        assert!(frames[5][2].opacity < 0.1, "a new row starts faint");
        assert_eq!(frames[16][2], RowMotion::STILL, "and is in within ~180 ms");
        let slid = frames[20][0];
        assert!(slid.dy == 22.0 && slid.opacity == 1.0, "b is painted where it was: {slid:?}");
        assert!(frames[24][0].dy < slid.dy * 0.6, "then slides up: {:?}", frames[24][0]);
        assert_eq!(frames[39][0], RowMotion::STILL);
        assert!(!repaint, "settled: no repaint");
    }

    /// Wrapping rows in [`list_item`] keeps the list's layout exactly
    /// (rows that end in `add_space`, and rows that don't).
    #[test]
    fn list_items_keep_the_list_layout() {
        let ctx = ctx_with(false);
        let row = |ui: &mut egui::Ui, trailing: bool| {
            ui.label("name");
            ui.label("detail");
            if trailing {
                ui.add_space(4.0);
            }
        };
        for trailing in [true, false] {
            let mut ends = [0.0; 2];
            for (n, wrapped) in [false, true].into_iter().enumerate() {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let list = Id::unique("layout-list");
                    let on = list_begin(ui.ctx(), list);
                    let origin = ui.cursor().top();
                    for i in 0..3 {
                        if wrapped {
                            list_item(ui, list.with(i), origin, on, |ui| row(ui, trailing));
                        } else {
                            row(ui, trailing);
                        }
                    }
                    ends[n] = ui.cursor().top();
                });
                out.textures_delta.clear();
            }
            assert_eq!(ends[0], ends[1], "trailing space: {trailing}");
        }
    }

    #[test]
    fn shown_for_counts_from_the_start_of_an_unbroken_run() {
        let ctx = ctx_with(false);
        let id = Id::unique("spin");
        let mut v = vec![];
        run(&ctx, 12, 0.1, |c| {
            // Drawn in frames 0-4 and 7-11 (a gap of two frames).
            let n = v.len();
            if !(5..7).contains(&n) {
                v.push((n, shown_for(c, id)));
            } else {
                v.push((n, -1.0));
            }
        });
        assert!((v[4].1 - 0.4).abs() < 1e-6, "{v:?}");
        assert_eq!(v[7].1, 0.0, "restarts after a gap: {v:?}");
    }

    /// The design's repaint rule: nothing moving, nothing requested.
    #[test]
    fn idle_ui_requests_no_repaint() {
        let ctx = ctx_with(false);
        let resp_id = Id::unique("button");
        let repaint = run(&ctx, 30, 1.0 / 60.0, |c| {
            spring(c, resp_id, 1.0, Spring::SNAPPY);
            ease(c, resp_id.with(1), 0.5, 0.2, Easing::STANDARD);
        });
        assert!(!repaint);
    }

    #[test]
    fn idle_timer_waits_then_fires_without_polling() {
        let ctx = ctx_with(false);
        let id = Id::unique("pill");
        let mut states = vec![];
        let mut delays = vec![];
        for i in 0..5 {
            let input = egui::RawInput { time: Some(i as f64 * 0.75), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| states.push(idle(ui.ctx(), id, i == 0, 2.0)));
            out.textures_delta.clear();
            delays.push(out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap());
        }
        assert_eq!(states, [false, false, false, false, true]);
        // While waiting it schedules one wake-up for the moment the time is up.
        let wake = delays[2];
        assert!(
            wake > std::time::Duration::from_millis(1000) && wake <= std::time::Duration::from_secs(2),
            "{delays:?}"
        );
    }

    #[test]
    fn pop_in_starts_small_and_transparent() {
        let ctx = ctx_with(false);
        let id = Id::unique("dialog");
        let mut first = None;
        let mut last = (0.0, 0.0);
        let mut peak: f32 = 0.0;
        run(&ctx, 60, 1.0 / 60.0, |c| {
            if first.is_none() {
                start_pop(c, id);
            }
            last = pop_in(c, id);
            peak = peak.max(last.0);
            first.get_or_insert(last);
        });
        assert!(peak <= 1.0, "no overshoot: {peak}");
        let (s0, o0) = first.unwrap();
        assert!(s0 < 1.0 && o0 < 0.5, "{s0} {o0}");
        assert_eq!(last, (1.0, 1.0));
        let t = scale_about(egui::pos2(100.0, 50.0), 0.5);
        assert_eq!(t * egui::pos2(100.0, 50.0), egui::pos2(100.0, 50.0), "the centre stays put");
    }
}
