//! Enums that survive a value from a later version.
//!
//! A project file stores a transition type or a text animation by name
//! (`WipeLeft`). A plain derived enum refuses a name it doesn't know and the
//! whole project with it; the enums here keep it instead (their `Unknown`
//! variant), so the clip loads, the thing is shown as unavailable and
//! skipped, and saving writes the same name back.

use serde::de::{DeserializeSeed, Deserializer, EnumAccess, VariantAccess, Visitor};
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Mutex;

/// Longest unknown name kept (anything longer is not a name).
const MAX_NAME: usize = 64;

/// One shared copy of `name` for the life of the program, so the enums stay
/// `Copy`. Only names found in project files that this build doesn't know
/// end up here.
fn intern(name: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(have) = names.get(name) {
        return have;
    }
    let kept: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.insert(kept);
    kept
}

/// Read a field-less variant by name: `known` finds the ones this build has,
/// `unknown` wraps any other.
pub(crate) fn deserialize<'de, D: Deserializer<'de>, T>(
    deserializer: D,
    name: &'static str,
    known: fn(&str) -> Option<T>,
    unknown: fn(&'static str) -> T,
) -> Result<T, D::Error> {
    struct Name;
    impl<'de> DeserializeSeed<'de> for Name {
        type Value = String;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<String, D::Error> {
            struct Text;
            impl Visitor<'_> for Text {
                type Value = String;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a name")
                }
                fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<String, E> {
                    if v.len() > MAX_NAME {
                        return Err(E::custom("name too long"));
                    }
                    Ok(v.to_owned())
                }
            }
            d.deserialize_identifier(Text)
        }
    }
    struct Variant<T>(fn(&str) -> Option<T>, fn(&'static str) -> T);
    impl<'de, T> Visitor<'de> for Variant<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a name")
        }
        fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<T, A::Error> {
            let (name, variant) = data.variant_seed(Name)?;
            variant.unit_variant()?;
            Ok((self.0)(&name).unwrap_or_else(|| (self.1)(intern(&name))))
        }
    }
    deserializer.deserialize_enum(name, &[], Variant(known, unknown))
}

/// Serde for a field-less enum with `ALL`, `id()` and an `Unknown(&'static str)`.
macro_rules! open_enum_serde {
    ($t:ident) => {
        impl serde::Serialize for $t {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_unit_variant(stringify!($t), 0, self.id())
            }
        }

        impl<'de> serde::Deserialize<'de> for $t {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                $crate::open_enum::deserialize(d, stringify!($t), Self::from_id, Self::Unknown)
            }
        }
    };
}
pub(crate) use open_enum_serde;
