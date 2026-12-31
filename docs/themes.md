# Void Editor theme files

This page describes the theme file format completely, for people who write themes by hand and for tools and sites that make or check them. To use themes in the editor, read [Themes, looks and accent colour](guide/themes.md).

A theme file is a small [TOML](https://toml.io) text file that ends in `.toml`. It holds a name and colours, nothing else. A theme changes the colours of the editor's own interface only. It never changes the video preview, exported videos or project files.

## Example

```toml
theme_version = 1
name = "Deep Sea"
author = "Jane Example"
description = "Dark blue panels with a teal accent"
base = "dark"

[background]
window = "#04101a"
panel = "#0a1b29"
popup = "#112638"
input = "#06141f"

[text]
normal = "#dcebf5"
secondary = "#a9c2d3"
dim = "#8da8ba"

[accent]
accent = "#4fd1c5"

[border]
normal = "#2f4c61"
subtle = "#1b3347"

[clip]
video = "#5aa9e6"
audio = "#4fd1a0"

[style]
focus_width = 2.0
```

Everything the file leaves out comes from its base, so a theme can set as little as one colour.

## Head

| Key | Required | Value |
|---|---|---|
| `theme_version` | yes | The format's version, a whole number. This page describes version `1` |
| `name` | yes | Text, 1 to 48 characters |
| `author` | no | Text, up to 80 characters |
| `description` | no | Text, up to 280 characters |
| `base` | no | `"dark"` (the default) or `"light"` |

`base` chooses two things: the theme that missing colours come from (dark: Nothing, light: Light), and whether controls that the theme doesn't colour, such as the shade of pressed buttons, are made for a dark or a light interface.

Texts are one line. Line breaks and tabs become spaces, and control characters and invisible characters that reorder text are removed. Web addresses in a text are shown as plain text and are never opened.

## Colours

A colour is text in quotes: `"#rrggbb"`, or `"#rrggbbaa"` with opacity (`00` is clear, `ff` is solid). Upper and lower case both work. Nothing else is accepted: no colour names, no `rgb()`, no short `#rgb`.

A colour with opacity is blended over the theme's `background.panel` colour when the theme is loaded, because interface surfaces are solid.

### `[background]`

Surfaces, from the back to the front.

| Key | Used for | If left out |
|---|---|---|
| `window` | Behind the picture and between panels | The base's colour |
| `panel` | Media list, properties, bars and Preferences pages | The base's colour |
| `popup` | Dialogs, menus and tooltips | The base's colour |
| `input` | Text and number fields, sunken areas | The base's colour |
| `shadow` | Soft shadows of menus and dialogs | The base's colour |
| `scrim` | Dims the window behind a dialog; also the darker shade of pressed buttons | The base's colour |

### `[text]`

| Key | Used for | If left out |
|---|---|---|
| `normal` | Most text | The base's colour |
| `secondary` | Labels and track names | The base's colour |
| `dim` | Hints, notes and timecodes | The base's colour |
| `disabled` | Controls that are switched off | The base's colour |
| `on_accent` | Labels on accent buttons and on clips | The base's colour |
| `on_destructive` | Label of a destructive button under the pointer | The base's colour |

### `[accent]`

Set `accent` alone and the rest follows it.

| Key | Used for | If left out |
|---|---|---|
| `accent` | Active switches, links and highlights | The base's colour |
| `hover` | The accent under the pointer | Worked out from `accent.accent` |
| `active` | The accent while pressed | Worked out from `accent.accent` |
| `selection` | Behind selected rows, selected text and active switches | Worked out from `accent.accent` |
| `focus` | Around the control with keyboard focus | Same as `accent.accent` |
| `glow` | The soft glow behind the Export dialog | Same as `accent.accent` |
| `button` | Export, Create and other main buttons, progress bars, selected clip labels | Worked out from `accent.accent` |
| `button_hover` | The same button under the pointer | Worked out from `accent.accent` |

### `[border]`

| Key | Used for | If left out |
|---|---|---|
| `normal` | Outlines of dialogs, menus and hovered fields | The base's colour |
| `subtle` | Lines between panels and sections, field edges | The base's colour |

### `[timeline]`

| Key | Used for | If left out |
|---|---|---|
| `background` | Below and between the tracks | Same as `background.window` |
| `ruler` | Behind the time ruler | Same as `background.panel` |
| `header` | Behind the track names and buttons | Same as `background.panel` |
| `track` | Behind the clips; also faint panel areas | The base's colour |
| `tick_minor` | Short lines of the ruler | The base's colour |
| `tick_major` | Long lines of the ruler | The base's colour |
| `grid` | Reserved: the timeline has no grid lines yet | Same as `timeline.tick_minor` |
| `playhead` | The playhead line and its handle | Same as `accent.accent` |
| `selection` | Outline of selected clips, the selection box and the in / out range | Same as `accent.accent` |
| `clip_border` | Around clips and blocks | The base's colour |
| `clip_hover` | Around the clip under the pointer | The base's colour |
| `marker` | Timeline markers | The base's colour |

### `[clip]`

The colour of each kind of clip or block. A clip shows its colour as a stripe and a tint.

| Key | Used for | If left out |
|---|---|---|
| `video` | Video clips and tracks | The base's colour |
| `audio` | Audio clips, tracks and waveforms | The base's colour |
| `image` | Still images and GIFs | Same as `clip.video` |
| `text` | Text clips and captions | The base's colour |
| `shape` | Shapes and callouts | The base's colour |
| `zoom` | Zoom blocks | The base's colour |
| `blur` | Blur blocks | The base's colour |
| `shake` | Shake blocks | The base's colour |
| `transition` | Transitions between clips | The base's colour |

### `[status]`

| Key | Used for | If left out |
|---|---|---|
| `success` | Finished and ready, the level meter | The base's colour |
| `warning` | Warnings, solo, the snap line | The base's colour |
| `error` | Errors, mute, clipping | The base's colour |
| `info` | Reserved: neutral notices use the normal text colour | The base's colour |
| `proxy_ready` | A finished proxy | Same as `status.success` |
| `proxy_building` | A proxy being made, the proxy tag | The base's colour |

### `[widget]`

Buttons, fields and lists.

| Key | Used for | If left out |
|---|---|---|
| `idle` | Buttons and other controls at rest | The base's colour |
| `hover` | Controls under the pointer | The base's colour |
| `active` | Controls while pressed | The base's colour |
| `destructive` | Delete and Reset buttons | Same as `status.error` |

`timeline.grid` and `status.info` are reserved: they are read and kept, but nothing in the editor uses them yet.

## Numbers

### `[style]`

| Key | Range | Used for |
|---|---|---|
| `clip_fill_mix` | 0 to 1 | How strongly a clip's colour fills its body |
| `selection_alpha` | 0 to 1 | How strongly the in / out range is tinted |
| `accent_fill_mix` | 0 to 1 | How much accent is behind selected rows (when `accent.selection` is left out) |
| `focus_width` | 1 to 4 | Width of the ring around the control with keyboard focus, in points |
| `selection_width` | 1 to 4 | Width of the outline around selected clips, in points |

Numbers that are left out come from the base.

## Limits and checks

Theme files can come from anywhere, so the editor treats them as untrusted data:

- A file is at most 64 KB and must be UTF-8 text and valid TOML.
- A known key with a wrong value (a colour that isn't one, a number out of range, a text that is too long) makes the whole file invalid. The message names the key.
- Unknown keys and tables are ignored.
- There is no way to name another file, a folder, a web address, a font, an image or a program. A theme can't run anything or load anything.
- The editor never updates or uploads themes. A theme arrives as a file you import or as one you add in the Online tab, and both go through the same checks. The community site checks uploads against the same list of keys (`community/src/theme-schema.json`; a test in `app::online` fails when it differs from the editor's).

## Versions

`theme_version` is the version of the format, not of your theme. It goes up only when an older editor would misread a newer file. A file with a higher version than the editor knows is refused with a message that says so. New optional keys don't raise the version: older editors ignore them.

## Where files are kept

Themes you add or make are kept in the `themes` folder of the settings folder:

- Linux: `~/.config/void-editor/themes/`
- Windows: `%APPDATA%\void-editor\themes\`

Each theme is one file named after the theme. Characters that a file name can't have are replaced, and a number is added when the name is taken (`Deep Sea 2.toml`). You can also copy files into the folder yourself; the list is read again each time Preferences > Appearance opens. Built-in themes are part of the program and have no files.

## For sites and tools

- Serve the file as it is, with a `.toml` name. The importer needs nothing else.
- Check files with the rules above. To catch hard to read themes, compare text with its background: the editor warns below a contrast ratio of 4.5:1 (WCAG AA) but accepts the theme.
- Exporting a theme and importing it again gives the same theme. Comments are not kept.
