//! Theme files: small TOML files with a name and colours (docs/themes.md).
//!
//! A theme file can come from anywhere, so it is untrusted data. [`parse`]
//! accepts nothing but short text, numbers in a range and `#rrggbb` /
//! `#rrggbbaa` colours; there is no way to name another file, a link or
//! anything to run. It never panics and says in plain words what is wrong.
//! Keys it doesn't know are ignored, so newer files with extra colours load.

use super::{BaseLook, Group, STYLE, TOKENS, ThemeData};
use std::io::Read;
use std::path::Path;

/// The `theme_version` this build writes and the newest it reads.
pub const VERSION: i64 = 1;
/// Largest theme file, bytes.
pub const MAX_BYTES: u64 = 64 * 1024;
/// Longest texts, characters.
pub const MAX_NAME: usize = 48;
pub const MAX_AUTHOR: usize = 80;
pub const MAX_DESCRIPTION: usize = 280;
/// A theme file's extension.
pub const EXTENSION: &str = "toml";

/// Read and check the theme file at `path`.
pub fn load(path: &Path) -> Result<ThemeData, String> {
    // A regular file only: opening a device or pipe could wait forever.
    let meta = std::fs::metadata(path).map_err(|e| format!("The file can't be read: {e}."))?;
    if !meta.is_file() {
        return Err("This is not a file.".into());
    }
    if meta.len() > MAX_BYTES {
        return Err(too_large());
    }
    // Never read past the limit, whatever the size said.
    let mut bytes = vec![];
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("The file can't be read: {e}."))?;
    parse(&bytes)
}

fn too_large() -> String {
    format!("The file is too large for a theme (the limit is {} KB).", MAX_BYTES / 1024)
}

/// Check the bytes of a theme file.
pub fn parse(bytes: &[u8]) -> Result<ThemeData, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "The file is not text (UTF-8).".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc: toml::Table = toml::from_str(text).map_err(|e| {
        let line = e.span().map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
        match line {
            Some(n) => format!("The file is not valid TOML (line {n})."),
            None => "The file is not valid TOML.".to_string(),
        }
    })?;
    let version = match doc.get("theme_version") {
        Some(toml::Value::Integer(v)) => *v,
        Some(_) => return Err("`theme_version` must be a whole number.".into()),
        None => return Err("This is not a Void Editor theme: `theme_version` is missing.".into()),
    };
    if version > VERSION {
        return Err(format!(
            "This theme needs a newer Void Editor (it has theme version {version}, this build reads up to {VERSION})."
        ));
    }
    if version < 1 {
        return Err(format!("`theme_version` is {version}; the first version is 1."));
    }

    let name = text_field(&doc, "name", MAX_NAME)?;
    if name.is_empty() {
        return Err("The theme has no name.".into());
    }
    let base = match doc.get("base") {
        None => BaseLook::Dark,
        Some(v) => BaseLook::ALL
            .into_iter()
            .find(|b| v.as_str() == Some(b.key()))
            .ok_or("`base` must be \"dark\" or \"light\".")?,
    };
    let mut theme = ThemeData::new(name, base);
    theme.author = text_field(&doc, "author", MAX_AUTHOR)?;
    theme.description = text_field(&doc, "description", MAX_DESCRIPTION)?;

    for group in Group::ALL {
        let Some(table) = table(&doc, group.key())? else { continue };
        for (i, token) in TOKENS.iter().enumerate().filter(|(_, t)| t.group == group) {
            let Some(v) = table.get(token.key) else { continue };
            let color = v.as_str().and_then(parse_color);
            theme.colors[i] = Some(color.ok_or_else(|| {
                format!("`{}.{}` must be a colour such as \"#c186f9\" or \"#c186f980\".", group.key(), token.key)
            })?);
        }
    }
    if let Some(table) = table(&doc, "style")? {
        for (i, s) in STYLE.iter().enumerate() {
            let Some(v) = table.get(s.key) else { continue };
            let n = v.as_float().or(v.as_integer().map(|n| n as f64)).map(|n| n as f32);
            let ok = n.filter(|n| (s.min..=s.max).contains(n));
            theme.style[i] =
                Some(ok.ok_or_else(|| format!("`style.{}` must be a number from {} to {}.", s.key, s.min, s.max))?);
        }
    }
    Ok(theme)
}

/// The table `key`; an error if it is something else.
fn table<'a>(doc: &'a toml::Table, key: &str) -> Result<Option<&'a toml::Table>, String> {
    match doc.get(key) {
        None => Ok(None),
        Some(toml::Value::Table(t)) => Ok(Some(t)),
        Some(_) => Err(format!("`{key}` must be a table, written [{key}].")),
    }
}

/// The text `key`, cleaned; empty if left out.
fn text_field(doc: &toml::Table, key: &str, max: usize) -> Result<String, String> {
    let text = match doc.get(key) {
        None => return Ok(String::new()),
        Some(toml::Value::String(s)) => clean_text(s),
        Some(_) => return Err(format!("`{key}` must be text in quotes.")),
    };
    if text.chars().count() > max {
        return Err(format!("`{key}` is too long (the limit is {max} characters)."));
    }
    Ok(text)
}

/// `s` as one plain line: line breaks and tabs become spaces, other control
/// characters and the invisible ones that reorder or hide text are removed.
pub fn clean_text(s: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let line: String =
        s.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).filter(|c| !hidden(*c)).collect();
    line.trim().to_string()
}

/// [`clean_text`], cut to `max` characters (for the editor's fields).
pub fn clean_to(s: &str, max: usize) -> String {
    clean_text(s).chars().take(max).collect::<String>().trim_end().to_string()
}

/// `#rrggbb` or `#rrggbbaa` (any case).
pub fn parse_color(s: &str) -> Option<[u8; 4]> {
    let hex = s.strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?, if hex.len() == 8 { byte(6)? } else { 255 }])
}

/// The colour as written in a file.
pub fn color_text([r, g, b, a]: [u8; 4]) -> String {
    if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
}

/// The theme as a file. [`parse`] reads back exactly `theme`.
pub fn to_toml(theme: &ThemeData) -> String {
    let quoted = |s: &str| toml::Value::String(s.to_owned()).to_string();
    let mut out = String::from("# Void Editor theme\n");
    out += &format!("theme_version = {VERSION}\nname = {}\n", quoted(&clean_to(&theme.name, MAX_NAME)));
    for (key, text, max) in
        [("author", &theme.author, MAX_AUTHOR), ("description", &theme.description, MAX_DESCRIPTION)]
    {
        if !text.is_empty() {
            out += &format!("{key} = {}\n", quoted(&clean_to(text, max)));
        }
    }
    out += &format!("base = {}\n", quoted(theme.base.key()));
    for group in Group::ALL {
        let mut head = format!("\n[{}]\n", group.key());
        for (token, color) in TOKENS.iter().zip(&theme.colors).filter(|(t, _)| t.group == group) {
            if let Some(c) = color {
                out += &std::mem::take(&mut head);
                out += &format!("{} = \"{}\"\n", token.key, color_text(*c));
            }
        }
    }
    let mut head = "\n[style]\n".to_string();
    for (s, v) in STYLE.iter().zip(&theme.style) {
        if let Some(v) = v {
            out += &std::mem::take(&mut head);
            // `{:?}` keeps the decimal point and every digit an f32 needs.
            out += &format!("{} = {v:?}\n", s.key);
        }
    }
    out
}
