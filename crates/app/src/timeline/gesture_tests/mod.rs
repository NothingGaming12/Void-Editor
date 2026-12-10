//! Gesture tests: drive the real widget with synthetic pointer input (no
//! window, no GPU) and check the edits it produces.

use super::*;
use void_core::{BlurKind, Rational, Source, SourceVideo};

const W: f32 = 1200.0;
const H: f32 = 400.0;
// Layout: ruler 0..26, zoom lane 26..50, blur lane 52..74, V1 76..138, A1 140..184; with a shake block the
// shake lane is 76..92 and the rows below move down by 18;
// lanes from x = HEADER_W.
const V1_Y: f32 = 101.0;
const ZOOM_Y: f32 = 38.0;
const BLUR_Y: f32 = 63.0;
const SHAKE_Y: f32 = 84.0;
const PX_PER_SEC: f32 = 50.0;

fn x_at(secs: f32) -> f32 {
    HEADER_W + secs * PX_PER_SEC
}

struct Harness {
    ctx: egui::Context,
    view: TimelineView,
    project: Project,
    player: Player,
    selection: BTreeSet<ClipId>,
    thumbs: ThumbCache,
    waveforms: void_engine::WaveformCache,
    theme: Theme,
    time: f64,
    /// The app's snapping toggle.
    snapping: bool,
}

impl Harness {
    /// Two back-to-back 10 s video clips on V1 (no audio, nothing decoded).
    fn new() -> Self {
        let mut project = Project::default();
        let src = project.add_source(Source {
            id: 0,
            path: "/nonexistent.mp4".into(),
            name: "a".into(),
            duration: Time::from_seconds(30.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![void_core::SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None }],
            fingerprint: None,
        });
        for _ in 0..2 {
            let ids = project.append_source(src);
            project.trim(ids[0], Edge::End, project.clip(ids[0]).unwrap().1.start + Time::from_seconds(10.0), false);
        }
        let mut player = Player::new(void_media::HwAccel::Software, || {}).unwrap();
        player.set_project(std::sync::Arc::new(project.clone()));
        let view = TimelineView { px_per_sec: PX_PER_SEC, ..Default::default() };
        Self {
            ctx: egui::Context::default(),
            view,
            project,
            player,
            selection: BTreeSet::new(),
            thumbs: ThumbCache::default(),
            waveforms: void_engine::WaveformCache::new(|| {}),
            theme: Theme::load(),
            time: 0.0,
            snapping: true,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>, modifiers: egui::Modifiers) -> Option<TimelineAction> {
        self.time += 1.0 / 60.0;
        let mut all = vec![egui::Event::ModifiersChanged(modifiers)];
        all.extend(events);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(W, H))),
            time: Some(self.time),
            events: all,
            ..Default::default()
        };
        let mut action = None;
        let project = self.project.clone();
        let snapping = self.snapping;
        let mut out = self.ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                action = self.view.show(
                    ui,
                    &self.theme,
                    &project,
                    &mut self.player,
                    &mut self.selection,
                    &self.thumbs,
                    &self.waveforms,
                    snapping,
                );
            });
        });
        out.textures_delta.clear(); // no renderer here
        action
    }

    /// Press at `from`, drag in steps to `to`, release. Returns the last action.
    fn drag(&mut self, from: Pos2, to: Pos2, modifiers: egui::Modifiers) -> Option<TimelineAction> {
        let button =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
        self.frame(vec![egui::Event::PointerMoved(from)], modifiers);
        self.frame(vec![button(from, true)], modifiers);
        let mut last = None;
        for i in 1..=8 {
            let p = from + (to - from) * (i as f32 / 8.0);
            last = self.frame(vec![egui::Event::PointerMoved(p)], modifiers).or(last);
        }
        last = self.frame(vec![button(to, false)], modifiers).or(last);
        last.or_else(|| self.frame(vec![], modifiers))
    }

    fn click(&mut self, at: Pos2, modifiers: egui::Modifiers) {
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
        for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] {
            let a = self.frame(events, modifiers);
            self.apply(a);
        }
    }

    fn apply(&mut self, action: Option<TimelineAction>) -> &'static str {
        match action {
            Some(TimelineAction::Edit(label, p)) => {
                self.project = p;
                label
            }
            Some(TimelineAction::Live { label, project, .. }) => {
                self.project = project;
                label
            }
            Some(TimelineAction::PlaceSource(..)) => "place",
            Some(TimelineAction::PlaceSound(..)) => "place sound",
            Some(TimelineAction::AddTrack(..)) => "add track",
            Some(TimelineAction::DeleteTrack(..)) => "delete track",
            None => "none",
        }
    }

    /// `(start, duration)` in seconds of the blur blocks.
    fn blurs(&self) -> Vec<(f64, f64)> {
        self.project.blurs.iter().map(|b| (b.start.as_seconds(), b.duration.as_seconds())).collect()
    }

    /// `(start, duration)` in seconds of the zoom blocks.
    fn zooms(&self) -> Vec<(f64, f64)> {
        self.project.zooms.iter().map(|z| (z.start.as_seconds(), z.duration.as_seconds())).collect()
    }

    fn v1(&self) -> Vec<(f64, f64)> {
        self.project
            .tracks_of(TrackKind::Video)
            .next()
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start.as_seconds(), c.duration.as_seconds()))
            .collect()
    }
}

fn pos(secs: f32, y: f32) -> Pos2 {
    Pos2::new(x_at(secs), y)
}

mod blocks;
mod clamp;
mod clips;
mod history;
mod input;
mod release;
mod tracks;
