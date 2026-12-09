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
    let mut s =
        ctx.data(|d| d.get_temp::<SpringState>(id)).unwrap_or(SpringState { value: initial, velocity: 0.0, time: t });
    if reduce {
        s = SpringState { value: target, velocity: 0.0, time: t };
    } else {
        let dt = ((t - s.time) as f32).clamp(0.0, MAX_FRAME);
        s.time = t;
        if !settled(s.value, s.velocity, target) {
            step(&mut s.value, &mut s.velocity, target, spring, dt);
        }
        if settled(s.value, s.velocity, target) {
            s.value = target;
            s.velocity = 0.0;
        } else {
            ctx.request_repaint();
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    s.value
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
    let mut s = ctx.data(|d| d.get_temp::<TweenState>(id)).unwrap_or(TweenState {
        from: target,
        to: target,
        start: t,
        value: target,
    });
    if reduce {
        s = TweenState { from: target, to: target, start: t, value: target };
    } else {
        if s.to != target {
            s = TweenState { from: s.value, to: target, start: t, value: s.value };
        }
        let f = ((t - s.start) as f32 / duration).clamp(0.0, 1.0);
        s.value = s.from + (s.to - s.from) * easing.at(f);
        if f < 1.0 {
            ctx.request_repaint();
        } else {
            s.value = s.to;
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    s.value
}

/// Animated interaction state of a widget (0 = off, 1 = fully on).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Interact {
    pub hover: f32,
    pub press: f32,
    pub focus: f32,
}

/// Hover, press and keyboard focus of `response`, each eased so colours,
/// glows and scales blend instead of switching (design system section 9.2).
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

#[derive(Clone, Copy, Debug, Default)]
struct ShineState {
    was_hovered: bool,
    start: Option<f64>,
}

/// The one-shot shine sweep across a hovered surface: `Some(progress 0…1)`
/// while it crosses, once per hover entry; `None` otherwise. Only when the
/// effects allow it (High, animations on).
pub fn shine(ctx: &Context, id: Id, hovered: bool) -> Option<f32> {
    if !crate::design::effects(ctx).shine() {
        return None;
    }
    let t = now(ctx);
    let id = id.with("motion-shine");
    let mut s = ctx.data(|d| d.get_temp::<ShineState>(id)).unwrap_or_default();
    if hovered && !s.was_hovered {
        s.start = Some(t);
    }
    s.was_hovered = hovered;
    let progress = s.start.map(|start| ((t - start) as f32 / super::tokens::dur::SHINE).clamp(0.0, 1.0));
    if progress.is_some_and(|p| p >= 1.0) {
        s.start = None;
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    let p = progress.filter(|p| *p < 1.0)?;
    ctx.request_repaint();
    Some(Easing::STANDARD.at(p))
}

#[derive(Clone, Copy, Debug, Default)]
struct IdleState {
    /// When the condition last stopped holding.
    since: Option<f64>,
}

/// Whether `busy` has been false for at least `after` seconds (the pill
/// toolbar's idle fade). Wakes the UI once when the time is up instead of
/// repainting meanwhile.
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

/// A pop-in: `(scale, opacity)` of something that appeared when `id` was
/// first read after a [`reset`] (dialogs, menus). With reduced motion: no
/// scale, opacity jumps to 1.
pub fn pop_in(ctx: &Context, id: Id) -> (f32, f32) {
    use super::tokens::POP_FROM_SCALE;
    let scale = spring_from(ctx, id.with("pop-scale"), POP_FROM_SCALE, 1.0, Spring::POP);
    let opacity = ease(ctx, id.with("pop-opacity"), 1.0, super::tokens::dur::SHORT, Easing::DECELERATE);
    // `ease` starts at its target the first time; start the fade at 0.
    (scale, opacity)
}

/// Start a pop-in under `id` (call when the thing opens): the next
/// [`pop_in`] reads start from the "from" values.
pub fn start_pop(ctx: &Context, id: Id) {
    reset(ctx, id.with("pop-scale"));
    let t = now(ctx);
    ctx.data_mut(|d| d.insert_temp(id.with("pop-opacity"), TweenState { from: 0.0, to: 1.0, start: t, value: 0.0 }));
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
        crate::design::set_effects(&ctx, Effects { quality: Quality::High, glass: true, reduce_motion });
        ctx
    }

    #[test]
    fn springs_reach_their_target_and_settle() {
        let ctx = ctx_with(false);
        let id = Id::unique("s");
        let mut values = vec![];
        let still_moving = run(&ctx, 120, 1.0 / 60.0, |c| values.push(spring_from(c, id, 0.0, 1.0, Spring::POP)));
        assert_eq!(*values.last().unwrap(), 1.0, "settled exactly on the target");
        assert!(!still_moving, "a settled spring asks for no repaint");
        let peak = values.iter().copied().fold(0.0, f32::max);
        assert!(peak > 1.01 && peak < 1.12, "pop overshoots a little: {peak}");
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
        run(&ctx, 3, 2.0, |c| v = spring_from(c, Id::unique("stall"), 0.0, 1.0, Spring::POP));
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
        assert!(shine(&ctx, Id::unique("x"), true).is_none(), "no shine with reduced motion");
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

    /// The design's repaint rule: nothing moving, nothing requested.
    #[test]
    fn idle_ui_requests_no_repaint() {
        let ctx = ctx_with(false);
        let resp_id = Id::unique("button");
        let repaint = run(&ctx, 30, 1.0 / 60.0, |c| {
            spring(c, resp_id, 1.0, Spring::SNAPPY);
            ease(c, resp_id.with(1), 0.5, 0.2, Easing::STANDARD);
            assert!(shine(c, resp_id, false).is_none());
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
        run(&ctx, 60, 1.0 / 60.0, |c| {
            if first.is_none() {
                start_pop(c, id);
            }
            last = pop_in(c, id);
            first.get_or_insert(last);
        });
        let (s0, o0) = first.unwrap();
        assert!(s0 < 1.0 && o0 < 0.5, "{s0} {o0}");
        assert_eq!(last, (1.0, 1.0));
        let t = scale_about(egui::pos2(100.0, 50.0), 0.5);
        assert_eq!(t * egui::pos2(100.0, 50.0), egui::pos2(100.0, 50.0), "the centre stays put");
    }
}
