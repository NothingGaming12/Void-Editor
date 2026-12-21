//! The built-in themes. Nothing is `assets/theme.toml` (see
//! [`crate::theme`]); the others are ordinary theme files compiled in from
//! `assets/themes/`, read by the same loader as anyone's. They can't be
//! edited, deleted or overwritten. Credits: THIRD-PARTY-LICENSES.md.

use super::{BaseLook, ThemeData, file};
use crate::theme::Theme;
use std::sync::LazyLock;

/// The id of the default theme in settings.toml.
pub const DEFAULT: &str = "nothing";

/// A built-in theme.
pub struct Preset {
    /// Its id in settings.toml.
    pub id: &'static str,
    pub data: ThemeData,
    pub theme: Theme,
}

/// The theme files, in display order (after Nothing).
const FILES: &[(&str, &str)] = &[
    ("catppuccin", include_str!("../../assets/themes/catppuccin.toml")),
    ("nord", include_str!("../../assets/themes/nord.toml")),
    ("gruvbox", include_str!("../../assets/themes/gruvbox.toml")),
    ("dracula", include_str!("../../assets/themes/dracula.toml")),
    ("tokyo-night", include_str!("../../assets/themes/tokyo-night.toml")),
    ("high-contrast", include_str!("../../assets/themes/high-contrast.toml")),
    ("light", LIGHT_FILE),
];
const LIGHT_FILE: &str = include_str!("../../assets/themes/light.toml");

/// The Light theme, also the base of every theme with `base = "light"`.
pub fn light() -> &'static Theme {
    static LIGHT: LazyLock<Theme> = LazyLock::new(|| {
        let data = file::parse(LIGHT_FILE.as_bytes()).expect("built-in themes are valid");
        // It sets every colour that has no fallback of its own (tested), so
        // nothing of the dark theme shows through.
        data.resolve_on(Theme::nothing())
    });
    &LIGHT
}

/// Every built-in theme, Nothing first. Parsed once, on first use.
pub fn all() -> &'static [Preset] {
    static ALL: LazyLock<Vec<Preset>> = LazyLock::new(|| {
        let mut nothing = ThemeData::of(Theme::nothing(), BaseLook::Dark);
        nothing.name = "Nothing".into();
        nothing.author = "Void Editor".into();
        nothing.description = "The default: purple darks and a mauve accent.".into();
        let first = Preset { id: DEFAULT, theme: Theme::nothing().clone(), data: nothing };
        let rest = FILES.iter().map(|(id, text)| {
            let data = file::parse(text.as_bytes()).expect("built-in themes are valid");
            Preset { id, theme: data.resolve(), data }
        });
        std::iter::once(first).chain(rest).collect()
    });
    &ALL
}

/// The built-in theme with this id.
pub fn by_id(id: &str) -> Option<&'static Preset> {
    all().iter().find(|p| p.id == id)
}
