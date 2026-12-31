//! The user's own themes: one `.toml` file each in the `themes` folder of
//! the config folder, named after the theme. Built-in themes are compiled in
//! and never touched here.

use super::presets::{self, DEFAULT};
use super::{BaseLook, ThemeData, file};
use crate::fs_util::safe_file_name;
use crate::settings::Settings;
use crate::theme::{ACCENTS, Theme, deep_on, parse_hex};
use std::path::{Path, PathBuf};

/// `settings.theme` of a custom theme: this, then its file name without extension.
const CUSTOM: &str = "custom/";
/// The most theme files listed (a folder full of files must not stall the window).
const MAX_FILES: usize = 500;

/// The settings value of the custom theme in `<stem>.toml`.
pub fn custom_id(stem: &str) -> String {
    format!("{CUSTOM}{stem}")
}

/// The file stem behind a custom theme's id. `None` for built-in ids and for
/// anything that is not a plain file name (settings.toml can be edited by
/// hand; an id never leads outside the themes folder).
pub fn custom_stem(id: &str) -> Option<&str> {
    let stem = id.strip_prefix(CUSTOM)?;
    let plain = !stem.is_empty()
        && !stem.starts_with('.')
        && !stem.contains(['/', '\\', ':', '\0'])
        && Path::new(stem).file_name().is_some_and(|n| n == stem);
    plain.then_some(stem)
}

/// The themes folder (it may not exist yet).
pub fn dir() -> Option<PathBuf> {
    void_media::paths::config().map(|d| d.join("themes"))
}

/// One of the user's themes.
#[derive(Clone, Debug)]
pub struct Custom {
    /// The file name without extension.
    pub stem: String,
    pub data: ThemeData,
    pub theme: Theme,
}

/// The themes folder as last read.
#[derive(Clone, Debug, Default)]
pub struct Store {
    dir: Option<PathBuf>,
    pub customs: Vec<Custom>,
    /// Files in the folder that are not usable themes: name and reason.
    pub broken: Vec<(String, String)>,
}

impl Store {
    /// Read the themes folder.
    pub fn open(dir: Option<PathBuf>) -> Self {
        let mut store = Self { dir, ..Default::default() };
        store.reload();
        store
    }

    /// Read the folder again.
    pub fn reload(&mut self) {
        self.customs.clear();
        self.broken.clear();
        let Some(entries) = self.dir.as_ref().and_then(|d| std::fs::read_dir(d).ok()) else { return };
        let is_theme = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(file::EXTENSION));
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(is_theme).take(MAX_FILES).collect();
        paths.sort();
        for path in paths {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else { continue };
            // A name the settings could not point at again is not offered.
            let named = custom_stem(&custom_id(&stem)).is_some();
            match file::load(&path) {
                Ok(data) if named => self.customs.push(Custom { theme: data.resolve(), stem, data }),
                Ok(_) => {
                    self.broken.push((format!("{stem}.{}", file::EXTENSION), "Its file name can't be used.".into()))
                }
                Err(e) => self.broken.push((format!("{stem}.{}", file::EXTENSION), e)),
            }
        }
        self.customs.sort_by_key(|c| c.data.name.to_lowercase());
    }

    pub fn get(&self, stem: &str) -> Option<&Custom> {
        self.customs.iter().find(|c| c.stem == stem)
    }

    /// The custom theme called `name` (any case).
    pub fn by_name(&self, name: &str) -> Option<&Custom> {
        self.customs.iter().find(|c| c.data.name.to_lowercase() == name.to_lowercase())
    }

    /// The custom theme that looks exactly like `data`, whatever its texts say.
    pub fn same_colours(&self, data: &ThemeData) -> Option<&str> {
        let same = |c: &&Custom| (c.data.base, &c.data.colors, &c.data.style) == (data.base, &data.colors, &data.style);
        self.customs.iter().find(same).map(|c| c.stem.as_str())
    }

    /// `name`, or `name 2`, `name 3`, ... if a theme or a theme file already
    /// uses it (within the length limit).
    pub fn free_name(&self, name: &str) -> String {
        self.free_name_except(name, None)
    }

    /// [`Store::free_name`], ignoring the theme `own` (a rename).
    fn free_name_except(&self, name: &str, own: Option<&str>) -> String {
        let base = file::clean_to(name, file::MAX_NAME);
        let base = if base.is_empty() { "My theme".to_string() } else { base };
        let taken = |n: &str| {
            let (lower, stem) = (n.to_lowercase(), file_stem(n));
            let stem_lower = stem.to_lowercase();
            let is_own_file = own.is_some_and(|o| o.to_lowercase() == stem_lower);
            let mut others = self.customs.iter().filter(|c| own != Some(c.stem.as_str()));
            presets::all().iter().any(|p| p.data.name.to_lowercase() == lower)
                || others.any(|c| c.data.name.to_lowercase() == lower || c.stem.to_lowercase() == stem_lower)
                || (!is_own_file && self.path_of(&stem).is_some_and(|p| p.exists()))
        };
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|n| {
                let tail = format!(" {n}");
                format!("{}{tail}", file::clean_to(&base, file::MAX_NAME - tail.len()))
            })
            .find(|n| !taken(n))
            .expect("some number is free")
    }

    fn path_of(&self, stem: &str) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("{stem}.{}", file::EXTENSION)))
    }

    /// The folder has a theme file spelled exactly `stem` (upper and lower case included).
    fn lists(&self, stem: &str) -> bool {
        let name = format!("{stem}.{}", file::EXTENSION);
        let entries = self.dir.as_ref().and_then(|d| std::fs::read_dir(d).ok());
        entries.is_some_and(|e| e.flatten().any(|e| e.file_name().to_str() == Some(name.as_str())))
    }

    /// Add `data` as a new custom theme under a free name; returns its file
    /// stem. Never overwrites a file.
    pub fn add(&mut self, mut data: ThemeData) -> Result<String, String> {
        data.name = self.free_name(&data.name);
        let stem = file_stem(&data.name);
        self.write(&stem, &data)?;
        self.reload();
        Ok(stem)
    }

    /// Write `data` over the custom theme `stem`; a new name renames the file
    /// too. Returns the file stem it has now.
    pub fn save(&mut self, stem: &str, mut data: ThemeData) -> Result<String, String> {
        let old_name = self.get(stem).map(|c| c.data.name.clone());
        // Keep the file when only the colours changed (its name may be one the user picked).
        let mut new = stem.to_string();
        if old_name.as_deref() != Some(data.name.as_str()) {
            data.name = self.free_name_except(&data.name, Some(stem));
            new = file_stem(&data.name);
        }
        self.write(&new, &data)?;
        // Where file names ignore case, a change of case is still the one file
        // just written: the old name goes only if the folder lists both.
        if new != stem
            && (new.to_lowercase() != stem.to_lowercase() || (self.lists(stem) && self.lists(&new)))
            && let Some(old) = self.path_of(stem)
            && let Err(e) = std::fs::remove_file(&old)
        {
            log::warn!("removing {}: {e}", old.display());
        }
        self.reload();
        // The stem as the folder has it (a change of case may keep the old one).
        let shown = self.customs.iter().find(|c| c.stem.to_lowercase() == new.to_lowercase());
        Ok(shown.map_or(new, |c| c.stem.clone()))
    }

    /// Replace the custom theme `stem` with `data` (an import the user
    /// chose to replace).
    pub fn replace(&mut self, stem: &str, data: &ThemeData) -> Result<(), String> {
        self.write(stem, data)?;
        self.reload();
        Ok(())
    }

    /// Delete the custom theme `stem`'s file.
    pub fn delete(&mut self, stem: &str) -> Result<(), String> {
        let path = self.path_of(stem).ok_or("There is no themes folder.")?;
        std::fs::remove_file(&path).map_err(|e| format!("The theme can't be deleted: {e}."))?;
        self.reload();
        Ok(())
    }

    fn write(&self, stem: &str, data: &ThemeData) -> Result<(), String> {
        let path = self.path_of(stem).ok_or("There is no config folder to keep themes in.")?;
        write_file(&path, data)
    }
}

/// Write `data` as a theme file at `path` (atomically).
pub fn write_file(path: &Path, data: &ThemeData) -> Result<(), String> {
    let write = || {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        void_core::file::write_atomic(path, file::to_toml(data).as_bytes())
    };
    write().map_err(|e| format!("The theme can't be saved: {e}."))
}

/// The file name (without extension) for a theme called `name`: the shared
/// file name sanitizer with the Windows rules everywhere, so theme files can
/// be moved between systems.
pub fn file_stem(name: &str) -> String {
    let stem = safe_file_name(&file::clean_text(name), true);
    let stem = stem.trim_start_matches('.').trim();
    if stem.is_empty() { "Theme".to_string() } else { stem.to_string() }
}

/// What the settings ask for: the theme, and why the default is shown
/// instead if the chosen one can't be used.
pub struct Chosen {
    pub theme: Theme,
    pub problem: Option<String>,
}

/// The theme and accent chosen in `settings`. Reads only the chosen theme's file.
pub fn choose(settings: &Settings) -> Chosen {
    choose_in(settings, dir().as_deref())
}

/// [`choose`] with the themes folder given (tests).
pub fn choose_in(settings: &Settings, dir: Option<&Path>) -> Chosen {
    let id = settings.theme.as_str();
    if id.is_empty() || id == DEFAULT {
        // The default theme keeps the older `theme.toml` override and the
        // palette accents exactly as they were before there was a choice.
        return Chosen { theme: Theme::load_with_accent(&settings.accent), problem: None };
    }
    if let Some(p) = presets::by_id(id) {
        return Chosen { theme: accented(&p.data, &p.theme, &settings.accent), problem: None };
    }
    let found = match custom_stem(id) {
        Some(stem) => {
            let path = dir.map(|d| d.join(format!("{stem}.{}", file::EXTENSION)));
            match path.filter(|p| p.exists()) {
                Some(path) => file::load(&path).map_err(|e| format!("Your theme \"{stem}\" can't be used. {e}")),
                None => Err(format!("Your theme \"{stem}\" was not found in the themes folder.")),
            }
        }
        None => Err(format!("This version has no theme called \"{}\".", file::clean_to(id, file::MAX_NAME))),
    };
    match found {
        Ok(data) => Chosen { theme: accented(&data, &data.resolve(), &settings.accent), problem: None },
        Err(problem) => {
            log::warn!("theme: {problem} Using the default theme.");
            Chosen { theme: Theme::load_with_accent(&settings.accent), problem: Some(problem) }
        }
    }
}

/// `theme` (resolved from `data`) with the accent override `accent` on top:
/// a palette name, `#rrggbb`, or empty for the theme's own.
pub fn accented(data: &ThemeData, theme: &Theme, accent: &str) -> Theme {
    match accent_colors(theme, accent) {
        Some((c, hover)) => data.with_accent(c, hover).resolve(),
        None => theme.clone(),
    }
}

/// The colour (and hover colour) of an accent choice on `theme`: a colour
/// typed or picked is used as it is; a palette accent is deepened on a light
/// theme until it reads there.
pub fn accent_colors(theme: &Theme, accent: &str) -> Option<(egui::Color32, Option<egui::Color32>)> {
    let accent = accent.trim();
    if let Some(c) = parse_hex(accent) {
        return Some((c, None));
    }
    let (name, _, hover) = ACCENTS.iter().find(|(n, _, _)| !n.is_empty() && *n == accent)?;
    let palette = &Theme::nothing().palette;
    let c = *palette.get(*name)?;
    if theme.light { Some((deep_on(c, theme.roles.panel), None)) } else { Some((c, palette.get(*hover).copied())) }
}

/// The chosen theme written down, without the accent override: what "New
/// theme", "Duplicate" and "Export theme" start from. The default theme
/// includes the user's `theme.toml`, if there is one.
pub fn data_of(id: &str, store: &Store) -> Option<ThemeData> {
    if id.is_empty() || id == DEFAULT {
        let mut data = ThemeData::of(&Theme::load(), BaseLook::Dark);
        let preset = &presets::all()[0].data;
        (data.name, data.author, data.description) =
            (preset.name.clone(), preset.author.clone(), preset.description.clone());
        return Some(data);
    }
    presets::by_id(id)
        .map(|p| p.data.clone())
        .or_else(|| custom_stem(id).and_then(|s| store.get(s)).map(|c| c.data.clone()))
}
