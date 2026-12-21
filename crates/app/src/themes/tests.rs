use super::presets::{self, DEFAULT};
use super::store::{self, Store, accent_colors, choose_in, custom_id, custom_stem, file_stem};
use super::*;
use crate::settings::Settings;
use crate::theme::{ClipKind, contrast, parse_hex};
use std::path::{Path, PathBuf};

/// A fresh folder for one test.
fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("void-themes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn chosen(id: &str, accent: &str, dir: &Path) -> store::Chosen {
    choose_in(&Settings { theme: id.into(), accent: accent.into(), ..Default::default() }, Some(dir))
}

/// Everything the interface paints with, as one comparable value.
fn colours(t: &Theme) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {:?}",
        t.roles,
        TOKENS.iter().map(|k| (k.key, (k.get)(t))).collect::<Vec<_>>(),
        STYLE.iter().map(|s| (s.get)(t)).collect::<Vec<_>>(),
        ClipKind::ALL.map(|k| (t.clip_color(k), t.clip_band(k), t.clip_fill(k))),
        (t.primary_pressed(), t.danger_fill(), t.danger_pressed(), t.selection_fill()),
    )
}

/// The default look is the one before there were themes: every role and
/// derived fill as release 1.0.2 painted it.
#[test]
fn the_default_theme_equals_the_old_style_values() {
    let t = Theme::nothing();
    let r = &t.roles;
    for (what, now, was) in [
        ("letterbox", r.letterbox, "#120e1c"),
        ("panel", r.panel, "#181224"),
        ("lanes", r.lanes, "#1e172d"),
        ("raised", r.raised, "#1e172d"),
        ("field", r.field, "#120e1c"),
        ("widget", r.widget, "#2e2542"),
        ("widget_hover", r.widget_hover, "#403558"),
        ("widget_active", r.widget_active, "#51456d"),
        ("border", r.border, "#403558"),
        ("border_subtle", r.border_subtle, "#2e2542"),
        ("clip_border", r.clip_border, "#51456d"),
        ("clip_hover", r.clip_hover, "#9082b0"),
        ("tick_minor", r.tick_minor, "#675a85"),
        ("tick_major", r.tick_major, "#7b6d9b"),
        ("text_disabled", r.text_disabled, "#7b6d9b"),
        ("text_hint", r.text_hint, "#aa9fc8"),
        ("text_secondary", r.text_secondary, "#bfb5d9"),
        ("text", r.text, "#e4ddf7"),
        ("accent", r.accent, "#c186f9"),
        ("accent_hover", r.accent_hover, "#c4a8fb"),
        ("on_accent", r.on_accent, "#120e1c"),
        ("clip_video", r.clip_video, "#98befb"),
        ("clip_audio", r.clip_audio, "#afe9df"),
        ("clip_text", r.clip_text, "#fbbe98"),
        ("clip_zoom", r.clip_zoom, "#f5c2e7"),
        ("clip_blur", r.clip_blur, "#93d3f0"),
        ("clip_shake", r.clip_shake, "#edabb6"),
        ("clip_shape", r.clip_shape, "#cef1cb"),
        ("clip_transition", r.clip_transition, "#f2cdd9"),
        ("marker", r.marker, "#f5e0e8"),
        ("danger", r.danger, "#f59eb7"),
        ("warning", r.warning, "#f9e2af"),
        ("success", r.success, "#cef1cb"),
        ("proxy_ready", r.proxy_ready, "#cef1cb"),
        ("proxy_building", r.proxy_building, "#fbbe98"),
        ("shadow", r.shadow, "#120e1c"),
        // Roles added with themes are what those places were painted with.
        ("scrim (was letterbox)", r.scrim, "#120e1c"),
        ("on_fill (was text)", r.on_fill, "#e4ddf7"),
        ("timeline (was letterbox)", r.timeline, "#120e1c"),
        ("ruler (was panel)", r.ruler, "#181224"),
        ("track_header (was panel)", r.track_header, "#181224"),
        ("focus (was accent)", r.focus, "#c186f9"),
        ("glow (was accent)", r.glow, "#c186f9"),
        ("selection (was accent)", r.selection, "#c186f9"),
        ("playhead (was accent)", r.playhead, "#c186f9"),
        ("clip_image (was clip_video)", r.clip_image, "#98befb"),
        ("destructive (was danger)", r.destructive, "#f59eb7"),
        ("primary", t.primary(), "#7c37be"),
        ("accent_fill", t.accent_fill(), "#422f59"),
    ] {
        assert_eq!(Some(now), parse_hex(was), "{what}: {now:?}, was {was}");
    }
    assert_eq!(t.accent_pressed(), mix(r.accent, r.letterbox, 0.18));
    assert_eq!((t.clip_fill_mix, t.selection_alpha, t.accent_fill_mix), (0.6, 0.2, 0.25));
    assert_eq!((t.focus_width, t.selection_width), (1.5, 2.0));
    assert!(!t.light);
    assert_eq!(t.overlay, t.roles, "overlays on the video use the same colours in a dark theme");
    // Written down as data and read back it is still the same theme.
    let preset = presets::by_id(DEFAULT).unwrap();
    assert_eq!(colours(&preset.data.resolve()), colours(t));
}

/// Settings files from before there were themes keep their look.
#[test]
fn old_settings_keep_the_look() {
    let old = Settings::from_toml("accent = \"blue\"\neffects_quality = \"low\"\n").unwrap();
    assert_eq!(old.theme, DEFAULT);
    let dir = temp("old");
    let c = choose_in(&old, Some(&dir));
    assert!(c.problem.is_none());
    assert_eq!(c.theme.roles.accent, parse_hex("#98befb").unwrap());
    assert_eq!(c.theme.roles.playhead, c.theme.roles.accent);
    assert_eq!(c.theme.roles.panel, Theme::nothing().roles.panel);
    let _ = std::fs::remove_dir_all(dir);
}

/// A preset nobody can read fails the build. High contrast reaches WCAG AAA (7:1).
#[test]
fn every_preset_is_readable() {
    let mut bad = vec![];
    for p in presets::all() {
        let high = p.id == "high-contrast";
        let mut need = |what: &str, fg, bg, min: f32| {
            let c = contrast(fg, bg);
            if c < min {
                bad.push(format!("{}: {what} {c:.2} (needs {min})", p.id));
            }
        };
        for (what, fg, bg) in contrast_pairs(&p.theme) {
            need(what, fg, bg, if high { 7.0 } else { READABLE });
        }
        let r = &p.theme.roles;
        // Overlays over the picture: light on dark in every theme.
        let o = &p.theme.overlay;
        need("overlay text", o.text, o.letterbox, 7.0);
        need("overlay accent", o.accent, o.letterbox, 4.5);
        for (bg_name, bg) in [("panels", r.panel), ("dialogs", r.raised), ("window", r.letterbox)] {
            need(&format!("focus ring on {bg_name}"), r.focus, bg, if high { 7.0 } else { 3.0 });
        }
        for (bg_name, bg) in [("tracks", r.lanes), ("ruler", r.ruler), ("timeline", r.timeline)] {
            need(&format!("playhead on {bg_name}"), r.playhead, bg, 3.0);
        }
        need("disabled text", r.text_disabled, r.panel, 2.5);
        need("dialog outline", r.border, r.raised, 1.2);
        for k in ClipKind::ALL {
            let body = p.theme.clip_fill(k);
            need(&format!("{k:?} waveform on its clip"), p.theme.clip_color(k), body, 2.4);
            need(&format!("{k:?} clip on its track"), body, r.lanes, 1.12);
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn high_contrast_has_a_thick_focus_and_selection() {
    let t = &presets::by_id("high-contrast").unwrap().theme;
    assert!(t.focus_width >= 3.0 && t.selection_width >= 3.0);
    assert!(contrast(t.roles.border, t.roles.panel) >= 7.0);
}

/// Every built-in theme sets each colour that would otherwise come from its base.
#[test]
fn presets_are_complete_and_unique() {
    let mut names: Vec<_> = presets::all().iter().map(|p| p.data.name.to_lowercase()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), presets::all().len());
    assert_eq!(presets::all()[0].id, DEFAULT);
    for p in presets::all() {
        for (t, c) in TOKENS.iter().zip(&p.data.colors) {
            assert!(t.missing != Missing::Base || c.is_some(), "{}: {}.{} is missing", p.id, t.group.key(), t.key);
        }
        assert!(!p.data.description.is_empty());
        assert_eq!(p.theme.light, p.data.base == BaseLook::Light, "{}", p.id);
    }
    assert!(presets::by_id("light").unwrap().theme.light);
}

/// The one list is sound: unique keys, and a token follows an earlier one.
#[test]
fn tokens_are_unique_and_resolve_in_order() {
    for (i, t) in TOKENS.iter().enumerate() {
        assert_eq!(token_index(t.group, t.key), Some(i), "{}.{} is listed twice", t.group.key(), t.key);
        if let Missing::Same(g, k) = t.missing {
            assert!(token_index(g, k).unwrap() < i, "{}.{} follows a later token", t.group.key(), t.key);
        }
        assert!(!t.label.contains(['→', '←']) && !t.hint.is_empty());
    }
}

/// Export, then import: the same theme, to the last bit, for every preset
/// and for one that sets every key.
#[test]
fn export_and_import_round_trip() {
    let dir = temp("roundtrip");
    let mut all: Vec<ThemeData> = presets::all().iter().map(|p| p.data.clone()).collect();
    let mut full = ThemeData::new("Käse \"quoted\" \\ back 日本", BaseLook::Light);
    full.author = "A 'b' #c".into();
    full.description = "[text] = \"x\"".into();
    for (i, c) in full.colors.iter_mut().enumerate() {
        *c = Some([i as u8, 255 - i as u8, 7, if i % 3 == 0 { 128 } else { 255 }]);
    }
    for (v, s) in full.style.iter_mut().zip(STYLE) {
        *v = Some(s.min + (s.max - s.min) / 3.0);
    }
    all.push(full);
    all.push(ThemeData::new("Empty", BaseLook::Dark));
    for data in all {
        assert_eq!(file::parse(file::to_toml(&data).as_bytes()).as_ref(), Ok(&data), "{}", data.name);
        let path = dir.join("theme.toml");
        store::write_file(&path, &data).unwrap();
        let back = file::load(&path).unwrap();
        assert_eq!(back, data);
        assert_eq!(colours(&back.resolve()), colours(&data.resolve()));
        assert_eq!(file::to_toml(&back), std::fs::read_to_string(&path).unwrap());
    }
    let _ = std::fs::remove_dir_all(dir);
}

const HEAD: &str = "theme_version = 1\nname = \"T\"\n";

#[test]
fn missing_keys_use_the_base_and_unknown_ones_are_ignored() {
    let text = "theme_version = 1\nname = \"T\"\nfuture = [1, 2]\n[accent]\naccent = \"#33CC99\"\nsparkle = 5\n\
                [plugins]\nx = \"y\"\n";
    let r = file::parse(text.as_bytes()).unwrap().resolve().roles;
    assert_eq!(r.accent, parse_hex("#33cc99").unwrap());
    assert_eq!((r.playhead, r.focus, r.selection), (r.accent, r.accent, r.accent), "they follow the accent");
    assert_eq!(r.accent_hover, mix(r.accent, r.text, 0.25));
    assert_eq!(r.panel, Theme::nothing().roles.panel);
    let light = file::parse(format!("{HEAD}base = \"light\"\n").as_bytes()).unwrap().resolve();
    assert_eq!(colours(&light), colours(presets::light()));
}

/// Translucent colours blend over the panel, so surfaces stay opaque.
#[test]
fn translucent_colours_are_blended() {
    let text = format!("{HEAD}[background]\npanel = \"#000000\"\n[widget]\nidle = \"#ffffff80\"\n");
    let w = file::parse(text.as_bytes()).unwrap().resolve().roles.widget;
    assert_eq!((w.a(), w.r()), (255, 128));
}

#[test]
fn bad_files_give_clear_messages() {
    let head = "theme_version = 1\nname = \"x\"";
    let color = |v: &str| format!("{head}\n[text]\nnormal = \"{v}\"");
    for (text, says) in [
        (String::new(), "theme_version"),
        ("name = \"x\"".into(), "theme_version"),
        ("theme_version = \"1\"\nname = \"x\"".into(), "whole number"),
        ("theme_version = 2\nname = \"x\"".into(), "newer Void Editor"),
        ("theme_version = 0\nname = \"x\"".into(), "first version"),
        ("theme_version = 1".into(), "no name"),
        ("theme_version = 1\nname = 5".into(), "`name` must be text"),
        ("theme_version = 1\nname = \"\\u0007 \\u200b\"".into(), "no name"),
        (format!("{head}\nbase = \"blue\""), "`base`"),
        (format!("{head}\naccent = \"#ffffff\""), "[accent]"),
        (color("mauve"), "`text.normal`"),
        (color("#fff"), "`text.normal`"),
        (color("../../etc/passwd"), "`text.normal`"),
        (color("https://example.com"), "`text.normal`"),
        (color("#+12345"), "`text.normal`"),
        (color("#ééé"), "`text.normal`"),
        (format!("{head}\n[text]\nnormal = 5"), "`text.normal`"),
        (format!("{head}\n[style]\nfocus_width = nan"), "`style.focus_width`"),
        (format!("{head}\n[style]\nfocus_width = 1e30"), "`style.focus_width`"),
        (format!("{head}\nname = \"y\""), "not valid TOML"),
        ("theme_version = 1\nname = \"x\n".into(), "not valid TOML"),
    ] {
        let e = file::parse(text.as_bytes()).unwrap_err();
        assert!(e.contains(says), "{text:?}: {e}");
        assert!(!e.contains("../") && !e.contains("https"), "file content is not echoed: {e}");
    }
    let named = |n: usize| file::parse(format!("theme_version = 1\nname = \"{}\"", "é".repeat(n)).as_bytes());
    assert!(named(file::MAX_NAME).is_ok(), "characters, not bytes");
    assert!(named(file::MAX_NAME + 1).unwrap_err().contains("too long"));
    let described = |n: usize| file::parse(format!("{HEAD}description = \"{}\"", "d".repeat(n)).as_bytes());
    assert!(described(file::MAX_DESCRIPTION).is_ok() && described(file::MAX_DESCRIPTION + 1).is_err());
}

#[test]
fn control_and_hidden_characters_are_stripped() {
    let t = file::parse(b"theme_version = 1\nname = \"  A\\u0000\\u001b[31m\\u202eB\\nC\\u200b \"").unwrap();
    assert_eq!(t.name, "A[31mB C");
}

#[test]
fn oversized_missing_and_odd_files_are_refused() {
    let dir = temp("limits");
    let path = dir.join("big.toml");
    let pad = |n: usize| format!("{HEAD}#{}", "x".repeat(n - HEAD.len() - 1));
    std::fs::write(&path, pad(file::MAX_BYTES as usize)).unwrap();
    assert!(file::load(&path).is_ok(), "exactly the limit");
    std::fs::write(&path, pad(file::MAX_BYTES as usize + 1)).unwrap();
    assert!(file::load(&path).unwrap_err().contains("64 KB"));
    assert!(file::parse(&vec![b'a'; 10_000_000]).unwrap_err().contains("64 KB"));
    assert!(file::load(&dir.join("none.toml")).unwrap_err().contains("can't be read"));
    assert!(file::load(&dir).is_err(), "a folder");
    std::fs::write(&path, [0xff, 0xfe, 0x00, 0xd8]).unwrap();
    assert!(file::load(&path).unwrap_err().contains("not text"));
    std::fs::write(&path, format!("\u{feff}{HEAD}")).unwrap();
    assert!(file::load(&path).is_ok(), "a byte order mark is fine");
    let _ = std::fs::remove_dir_all(dir);
}

/// Garbage of every kind: an error or a theme, never a panic, never a hang.
#[test]
fn garbage_never_panics() {
    let mut inputs: Vec<Vec<u8>> = vec![vec![], vec![0; 100], b"= = =".into(), b"[[[[".into(), b"\xff\xfe".into()];
    // Deeply nested, up to the size limit.
    let max = file::MAX_BYTES as usize - HEAD.len() - 16;
    inputs.push(format!("{HEAD}x = {}", "[".repeat(max)).into());
    inputs.push(format!("{HEAD}x = {}{}", "[".repeat(max / 2), "]".repeat(max / 2)).into());
    inputs.push(format!("{HEAD}x = {}", "{a=".repeat(max / 3)).into());
    inputs.push(format!("{HEAD}{}a = 1", "a.".repeat(max / 2)).into());
    inputs.push(format!("{HEAD}[{}a]", "a.".repeat(max / 2)).into());
    inputs.push(format!("{HEAD}{}", "[[a]]\n".repeat(max / 6)).into());
    // A small generator (fixed seed): random bytes, and a valid file with
    // bytes changed, removed, added and cut off.
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 8) as usize
    };
    let valid = file::to_toml(&presets::by_id("high-contrast").unwrap().data).into_bytes();
    for _ in 0..1500 {
        let n = next() % 200;
        inputs.push((0..n).map(|_| next() as u8).collect());
        let mut v = valid.clone();
        for _ in 0..1 + next() % 6 {
            if v.is_empty() {
                break;
            }
            let i = next() % v.len();
            match next() % 8 {
                0..3 => v[i] = next() as u8,
                3..5 => drop(v.remove(i)),
                5 => v.truncate(i.max(1)),
                _ => v.insert(i, b"\"[]=#.\n\\"[next() % 8]),
            }
        }
        inputs.push(v);
    }
    // On a small stack (1 MB, the main thread's on Windows).
    let run = move || {
        let mut read = 0;
        for i in &inputs {
            if let Ok(t) = file::parse(i) {
                let _ = t.resolve();
                assert!(t.name.chars().count() <= file::MAX_NAME);
                read += 1;
            }
        }
        assert!(read > 0, "some damaged files still load");
    };
    std::thread::Builder::new().stack_size(1 << 20).spawn(run).unwrap().join().expect("no input panics");
}

#[test]
fn file_names_come_from_the_theme_name() {
    assert_eq!(file_stem("My theme"), "My theme");
    assert_eq!(file_stem("../../evil"), "-..-evil");
    assert_eq!(file_stem("a/b\\c:d*e"), "a-b-c-d-e");
    assert_eq!(file_stem("CON"), "CON_");
    assert_eq!(file_stem("..."), "Theme");
    assert_eq!(file_stem(".hidden."), "hidden");
    for id in ["custom/../x", "custom/a/b", "custom/a\\b", "custom/", "custom/..", "custom/C:x", "custom/.x"] {
        assert_eq!(custom_stem(id), None, "{id}");
    }
    assert_eq!(custom_stem(&custom_id("My theme")), Some("My theme"));
    assert_eq!(custom_stem("nord"), None);
}

#[test]
fn custom_themes_are_added_renamed_and_deleted() {
    let root = temp("store");
    let dir = root.join("themes");
    let mut s = Store::open(Some(dir.clone()));
    assert!(s.customs.is_empty() && !dir.exists(), "opening creates nothing");
    let nord = presets::by_id("nord").unwrap().data.clone();
    // A built-in name is taken; so is a used one.
    assert_eq!(s.add(nord.clone()).unwrap(), "Nord 2");
    assert_eq!(s.add(nord.clone()).unwrap(), "Nord 3");
    assert_eq!(s.get("Nord 2").unwrap().data.name, "Nord 2");
    let long = "n".repeat(file::MAX_NAME);
    let a = s.add(ThemeData::new(long.clone(), BaseLook::Dark)).unwrap();
    let b = s.add(ThemeData::new(long.clone(), BaseLook::Dark)).unwrap();
    assert_eq!(a, long);
    assert!(b.ends_with(" 2") && b.chars().count() == file::MAX_NAME, "{b}");
    // Another file is never overwritten, even an unreadable one.
    std::fs::write(dir.join("Mine.toml"), "broken").unwrap();
    s.reload();
    assert_eq!(s.broken.len(), 1);
    assert_eq!(s.add(ThemeData::new("Mine", BaseLook::Dark)).unwrap(), "Mine 2");
    assert_eq!(std::fs::read_to_string(dir.join("Mine.toml")).unwrap(), "broken");
    // Saving colours keeps the file; a new name moves it.
    let mut d = s.get("Nord 2").unwrap().data.clone();
    d.colors[0] = Some([1, 2, 3, 255]);
    assert_eq!(s.save("Nord 2", d.clone()).unwrap(), "Nord 2");
    assert_eq!(s.get("Nord 2").unwrap().data, d);
    d.name = "Fjord".into();
    assert_eq!(s.save("Nord 2", d.clone()).unwrap(), "Fjord");
    assert!(!dir.join("Nord 2.toml").exists() && s.get("Fjord").is_some());
    d.name = "fjord".into();
    let stem = s.save("Fjord", d).unwrap();
    assert_eq!(s.get(&stem).unwrap().data.name, "fjord", "only the case changed");
    assert_eq!(s.customs.iter().filter(|c| c.stem.eq_ignore_ascii_case("fjord")).count(), 1, "one file, not two");
    // Renaming onto another theme never replaces it.
    let mut d = s.get("Nord 3").unwrap().data.clone();
    d.name = "fjord".into();
    assert_eq!(s.save("Nord 3", d).unwrap(), "fjord 2");
    let n = s.customs.len();
    s.delete("fjord 2").unwrap();
    assert_eq!(s.customs.len(), n - 1);
    assert!(s.delete("fjord 2").is_err());
    let _ = std::fs::remove_dir_all(root);
}

/// A chosen theme that is gone or damaged: the default look, a readable
/// reason, and nothing deleted.
#[test]
fn a_missing_or_broken_choice_falls_back() {
    let dir = temp("fallback");
    let c = chosen("custom/Gone", "", &dir);
    assert!(c.problem.unwrap().contains("Gone"));
    assert_eq!(colours(&c.theme), colours(&Theme::load()));
    let path = dir.join("Bad.toml");
    std::fs::write(&path, "theme_version = 9\nname = \"Bad\"").unwrap();
    assert!(chosen("custom/Bad", "", &dir).problem.unwrap().contains("newer Void Editor"));
    assert!(path.exists());
    assert!(chosen("no-such-preset", "", &dir).problem.is_some());
    assert!(chosen("custom/../../secrets", "", &dir).problem.is_some());
    std::fs::write(&path, format!("{HEAD}[accent]\naccent = \"#ff0000\"")).unwrap();
    let ok = chosen("custom/Bad", "", &dir);
    assert!(ok.problem.is_none());
    assert_eq!(ok.theme.roles.accent, Color32::from_rgb(255, 0, 0));
    let _ = std::fs::remove_dir_all(dir);
}

/// The accent override changes the accent family (and what follows it) and nothing else.
#[test]
fn the_accent_override_touches_only_the_accent() {
    let dir = temp("accent");
    for p in presets::all().iter().filter(|p| p.id != DEFAULT) {
        let t = chosen(p.id, "#33cc99", &dir).theme;
        let c = parse_hex("#33cc99").unwrap();
        assert_eq!((t.roles.accent, t.roles.focus, t.roles.glow), (c, c, c), "{}", p.id);
        assert!(contrast(t.roles.on_fill, t.primary()) >= READABLE);
        for k in TOKENS.iter().filter(|k| k.group != Group::Accent && !matches!(k.key, "playhead" | "selection")) {
            assert_eq!((k.get)(&t), (k.get)(&p.theme), "{}: {}.{}", p.id, k.group.key(), k.key);
        }
        assert_eq!(colours(&chosen(p.id, "", &dir).theme), colours(&p.theme), "no override");
        // Palette accents read on every theme, light ones included.
        for (name, _, _) in crate::theme::ACCENTS.iter().filter(|a| !a.0.is_empty()) {
            let (c, _) = accent_colors(&p.theme, name).unwrap();
            assert!(contrast(c, p.theme.roles.panel) >= 4.4, "{} {name}", p.id);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The example in docs/themes.md is a valid theme, and the page names every key.
#[test]
fn the_documentation_matches_the_format() {
    let doc = include_str!("../../../../docs/themes.md").replace("\r\n", "\n");
    let example = doc.split("```toml\n").nth(1).and_then(|s| s.split("```").next()).expect("an example");
    let t = file::parse(example.as_bytes()).expect("the example loads");
    assert!(ThemeData::weak_contrast(&t.resolve()).is_empty(), "the example is readable");
    for t in TOKENS {
        let section = doc
            .split(&format!("### `[{}]`", t.group.key()))
            .nth(1)
            .unwrap_or_else(|| panic!("no section {}", t.group.key()));
        let row = format!("| `{}` |", t.key);
        assert!(section.split("\n### ").next().unwrap().contains(&row), "{}.{}", t.group.key(), t.key);
    }
    for s in STYLE {
        assert!(doc.contains(&format!("| `{}` | {} to {} |", s.key, s.min, s.max)), "{}", s.key);
    }
}
