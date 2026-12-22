//! Music ducking: tracks marked [`DuckRole::Music`] get quieter while a track
//! marked [`DuckRole::Voice`] is heard. Off until both roles are given out.
//! The gain is worked out from the voice when mixing (`void_engine::duck`);
//! nothing is stored per moment in time.

use crate::project::{Project, TrackId, TrackKind};
use serde::{Deserialize, Serialize};

/// What an audio track is to music ducking.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DuckRole {
    /// Neither: heard as it is, and never lowers anything.
    #[default]
    None,
    /// Lowers the music while it is heard.
    Voice,
    /// Is lowered.
    Music,
}

impl DuckRole {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

/// How the music is lowered, for the whole project.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ducking {
    /// How far the music goes down, dB (positive).
    pub amount_db: f32,
    /// The voice counts as heard from this peak level on, dBFS.
    pub threshold_db: f32,
    /// How long the music takes to go down, seconds. It is down when the
    /// voice starts.
    pub attack: f32,
    /// How long it takes to come back up, seconds.
    pub release: f32,
}

impl Default for Ducking {
    fn default() -> Self {
        Self { amount_db: 12.0, threshold_db: -35.0, attack: 0.2, release: 0.6 }
    }
}

impl Ducking {
    pub const AMOUNT: std::ops::RangeInclusive<f32> = 1.0..=40.0;
    pub const THRESHOLD: std::ops::RangeInclusive<f32> = -60.0..=-6.0;
    pub const ATTACK: std::ops::RangeInclusive<f32> = 0.02..=2.0;
    pub const RELEASE: std::ops::RangeInclusive<f32> = 0.05..=5.0;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Every number finite and in range.
    pub fn clamped(self) -> Self {
        let d = Self::default();
        let fit = |v: f32, r: std::ops::RangeInclusive<f32>, d: f32| crate::finite_or(v, d).clamp(*r.start(), *r.end());
        Self {
            amount_db: fit(self.amount_db, Self::AMOUNT, d.amount_db),
            threshold_db: fit(self.threshold_db, Self::THRESHOLD, d.threshold_db),
            attack: fit(self.attack, Self::ATTACK, d.attack),
            release: fit(self.release, Self::RELEASE, d.release),
        }
    }
}

impl Project {
    /// Give an audio track its part in ducking. Returns whether it changed.
    pub fn set_duck_role(&mut self, id: TrackId, role: DuckRole) -> bool {
        match self.track_mut(id) {
            Some(t) if t.kind == TrackKind::Audio && t.duck != role => {
                t.duck = role;
                true
            }
            _ => false,
        }
    }

    pub fn set_ducking(&mut self, d: Ducking) -> bool {
        let d = d.clamped();
        std::mem::replace(&mut self.ducking, d) != d
    }

    /// Whether there is both a voice and music to lower.
    pub fn ducks(&self) -> bool {
        let has = |role| self.tracks_of(TrackKind::Audio).any(|t| t.duck == role);
        has(DuckRole::Voice) && has(DuckRole::Music)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_and_settings_are_kept_and_checked() {
        let mut p = Project::default();
        let plain = crate::file::to_string(&crate::file::ProjectFile::new(p.clone()));
        assert!(!plain.contains("duck"), "nothing is written while unused");
        let (video, a1) = (p.tracks[0].id, p.tracks[1].id);
        let a2 = p.add_track(TrackKind::Audio);
        assert!(!p.set_duck_role(video, DuckRole::Voice));
        assert!(p.set_duck_role(a1, DuckRole::Voice) && !p.set_duck_role(a1, DuckRole::Voice));
        assert!(!p.ducks());
        assert!(p.set_duck_role(a2, DuckRole::Music) && p.ducks());
        assert!(p.set_ducking(Ducking { amount_db: f32::NAN, threshold_db: 5.0, attack: 0.0, release: 1.0 }));
        assert_eq!(p.ducking, Ducking { amount_db: 12.0, threshold_db: -6.0, attack: 0.02, release: 1.0 });
        let saved = crate::file::to_string(&crate::file::ProjectFile::new(p.clone()));
        assert_eq!(crate::file::from_str(&saved).unwrap().project, p);
        let wild = saved.replace("amount_db: 12.0", "amount_db: inf");
        assert_eq!(crate::file::from_str(&wild).unwrap().project.ducking.amount_db, 12.0);
    }
}
