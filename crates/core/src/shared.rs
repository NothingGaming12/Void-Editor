//! Copy-on-write sharing for the project's large collections.
//!
//! [`Shared<T>`] holds a value behind an [`Arc`]: cloning it bumps a reference
//! count, and the first mutable access of a clone copies the value
//! ([`Arc::make_mut`]). [`Project`](crate::Project) keeps each track's clips,
//! the sources and every block lane in one, so cloning a project (an undo
//! snapshot, the engine's copy) costs a few reference counts, and an edit
//! copies only the collections it changes. The snapshots in the undo history
//! share everything an edit left alone (audit bug 18, refactor R10).
//!
//! It is transparent everywhere else: it reads through [`Deref`], writes
//! through [`DerefMut`] (copying first if shared), compares and prints like
//! the value, and serializes exactly as the value does, so `.void` files are
//! byte-identical.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// A copy-on-write value: cheap to clone, copied on the first write to a
/// shared copy. See the [module docs](self).
#[derive(Default)]
pub struct Shared<T>(Arc<T>);

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(value))
    }

    /// Whether `a` and `b` are the same allocation (so certainly equal).
    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }
}

impl<T: Clone> Shared<T> {
    /// The value, copied out if it is shared.
    pub fn into_inner(self) -> T {
        Arc::unwrap_or_clone(self.0)
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> DerefMut for Shared<T> {
    /// Copies the value first if another clone shares it.
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T> FromIterator<T> for Shared<Vec<T>> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self::new(iter.into_iter().collect())
    }
}

/// Owned iteration: moves the items out, or copies them if shared.
impl<T: Clone> IntoIterator for Shared<Vec<T>> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_inner().into_iter()
    }
}

impl<'a, T> IntoIterator for &'a Shared<Vec<T>> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut Shared<Vec<T>> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.deref_mut().iter_mut()
    }
}

/// Equal when the values are equal. Two clones of one allocation are equal
/// without comparing the contents, which keeps comparing an edited project
/// with its undo snapshot proportional to what changed.
impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Self::ptr_eq(self, other) || *self.0 == *other.0
    }
}

impl<T: Eq> Eq for Shared<T> {}

impl<T: fmt::Debug> fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Shared<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        T::deserialize(d).map(Self::new)
    }
}

/// For `skip_serializing_if` on shared lists.
pub(crate) fn is_empty<T>(v: &Shared<Vec<T>>) -> bool {
    v.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_to_a_clone_copies_and_leaves_the_original() {
        let a = Shared::new(vec![1, 2, 3]);
        let mut b = a.clone();
        assert!(Shared::ptr_eq(&a, &b));
        b.push(4);
        assert!(!Shared::ptr_eq(&a, &b));
        assert_eq!(*a, [1, 2, 3]);
        assert_eq!(*b, [1, 2, 3, 4]);
        // A sole owner writes in place.
        let before = Arc::as_ptr(&b.0);
        b.push(5);
        assert_eq!(Arc::as_ptr(&b.0), before);
    }

    #[test]
    fn serializes_like_the_value() {
        let v = vec![(1u32, "a".to_string())];
        let s = Shared::new(v.clone());
        assert_eq!(ron::to_string(&s).unwrap(), ron::to_string(&v).unwrap());
        let back: Shared<Vec<(u32, String)>> = ron::from_str(&ron::to_string(&v).unwrap()).unwrap();
        assert_eq!(*back, v);
        assert_eq!(format!("{s:?}"), format!("{v:?}"));
    }

    /// A project clone (an undo snapshot) shares every collection; an edit
    /// copies only the ones it writes, and the snapshot keeps the old state.
    #[test]
    fn an_edit_copies_only_what_it_changes() {
        use crate::{Project, Rational, Source, SourceVideo, Time, Transform};
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let src = p.add_source(Source {
            id: 0,
            path: "/clips/a.mp4".into(),
            name: "a".into(),
            duration: Time::from_seconds(10.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![],
            fingerprint: None,
        });
        let id = p.append_source(src)[0];
        p.add_zoom(Time::ZERO, Time::from_seconds(1.0));
        p.add_track(crate::TrackKind::Video);
        let before = p.clone();
        assert!(p.set_transform(id, Transform { x: 0.5, ..Transform::default() }));
        let track = p.tracks.iter().position(|t| t.clips.iter().any(|c| c.id == id)).unwrap();
        for (i, (a, b)) in p.tracks.iter().zip(&before.tracks).enumerate() {
            assert_eq!(Shared::ptr_eq(&a.clips, &b.clips), i != track, "track {i}");
        }
        assert!(Shared::ptr_eq(&p.sources, &before.sources) && Shared::ptr_eq(&p.zooms, &before.zooms));
        assert_eq!(before.clip(id).unwrap().1.transform, Transform::default(), "the snapshot is unchanged");
        assert_ne!(p, before);
        let mut undone = before.clone();
        undone.tracks[track].clips.clear();
        assert!(!before.tracks[track].clips.is_empty());
    }
}
