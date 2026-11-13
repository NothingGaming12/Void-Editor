# Keyboard presets

Void Editor can start from another editor's shortcuts. The first start asks
"Which shortcuts do you want?"; switch any time from the **Keyboard preset**
dropdown in the shortcuts window (F1) or **Help → Keyboard presets…**.

How a preset is built (`crates/app/src/keymap_presets.rs`):

- It is Void Editor's defaults with the other editor's keys laid over them.
  A listed action gets exactly the keys below.
- An action the other editor has no default key for keeps its Void key,
  unless the preset gives that key to another action. Then it loses it (the
  preset wins), so a preset never binds one key twice (a test checks every
  preset).
- Only keys we are confident are that editor's real defaults are listed.
  Anything uncertain stays at the Void default and is listed under "Left at
  the Void default" below.
- Final Cut Pro is a Mac editor, so its keys are mapped with **Cmd as Ctrl**,
  the same way Void reads Cmd everywhere.
- **J / K / L:** Void has no reverse playback. **J** steps back one second at
  a time and repeats while held, **K** pauses and **L** plays forward. The
  `play` and `pause` actions have no key in Void's own preset.
- Your own rebinds are stored in `keymap.toml` as overrides on top of the
  preset (`preset = "premiere"` at the top, then `[bindings]` with only the
  actions that differ from the preset). If you switch presets while you have
  overrides, the window asks whether to keep them on top of the new preset
  or use the preset only.
- If you already had a `keymap.toml` before presets existed, you are not
  asked and your keys stay as they were (the file has no `preset` key, which
  means Void's own).

Keys not mentioned here keep Void's defaults (F1 lists them all).

## Adobe Premiere Pro

| Action | Keys |
|---|---|
| Back 1 second (shuttle back) | Shift+Left, J |
| Pause / Play forward | K / L |
| Split (Add Edit) | Ctrl+K |
| Deselect | Ctrl+Shift+A, Esc |
| Clear in/out | Ctrl+Shift+X |
| Next / previous marker | Shift+M / Ctrl+Shift+M |
| Toggle snapping | S |
| New project | Ctrl+Alt+N |

Same as Void already: Space, Left/Right, Up/Down (edit points), Home/End,
Q / W (ripple trim), Shift+Delete (ripple delete), I / O, M, Ctrl+Z /
Ctrl+Shift+Z, Ctrl+A, `=` / `-` / `\` (timeline zoom), Ctrl+D (default
transition), Ctrl+I, Ctrl+M (export), Ctrl+O, Ctrl+S, Ctrl+Shift+S.

Lost their Void key: Remove silence (Ctrl+Shift+X), Add shake (J). S no
longer splits.

## DaVinci Resolve

| Action | Keys |
|---|---|
| Back 1 second (shuttle back) | Shift+Left, J |
| Pause / Play forward | K / L |
| Split (Razor) | Ctrl+B |
| Deselect | Ctrl+Shift+A, Esc |
| Next / previous marker | Shift+Down / Shift+Up |
| Zoom timeline in / out | Ctrl+= / Ctrl+- |
| Zoom to fit | Shift+Z |
| Add transition | Ctrl+T |
| Freeze frame | Shift+R |

Same as Void already: Space, Left/Right, Up/Down, Home/End, I / O, Alt+X
(clear in/out), M, N (snapping), Ctrl+Z / Ctrl+Shift+Z, Ctrl+A, Ctrl+I,
Ctrl+S.

Lost their Void key: Speed ramp (Shift+R), Zoom edit view (Shift+Z), Add
shake (J). S and Ctrl+K no longer split.

## Kdenlive

| Action | Keys |
|---|---|
| Back 1 second (shuttle back) | Shift+Left, J |
| Pause / Play forward | K / L |
| Split (Cut clip) | Shift+R |
| Zoom timeline in / out | Ctrl+= / Ctrl+- |
| Export (Render) | Ctrl+Enter |

Same as Void already: Space, Left/Right, Shift+Left/Right (1 s), Home/End,
I / O (zone), Delete, Ctrl+Z / Ctrl+Shift+Z, Ctrl+A, Ctrl+N / Ctrl+O / Ctrl+S /
Ctrl+Shift+S.

Lost their Void key: Speed ramp (Shift+R), Add shake (J).

## Shotcut

| Action | Keys |
|---|---|
| Back 1 second (shuttle back) | Shift+Left, J |
| Pause / Play forward | K / L |
| Split | S |
| Ripple delete | X, Shift+Delete, Shift+Backspace |
| Delete, leaving a gap (Lift) | Z, Delete, Backspace |
| Zoom timeline in / out | Ctrl+= / Ctrl+- |
| Zoom to fit | Ctrl+0 |
| Toggle snapping | Ctrl+P |
| Export | Ctrl+E |

Same as Void already: Space, Left/Right, Home/End, I / O, M, Ctrl+Z /
Ctrl+Y / Ctrl+Shift+Z, Ctrl+N / Ctrl+O / Ctrl+S.

Lost their Void key: Add zoom block (Z), Add shake (J). Ctrl+K no longer
splits.

## CapCut

| Action | Keys |
|---|---|
| Split | Ctrl+B |
| Zoom timeline in / out | Ctrl+= / Ctrl+- |
| Export | Ctrl+E |

Same as Void already: Space, Left/Right, Q / W (delete left / right of the
playhead), Delete / Backspace, M, N (snapping), Ctrl+Z / Ctrl+Shift+Z,
Ctrl+A, Ctrl+I.

No J/K/L (CapCut has no shuttle keys); no Void key was lost.

## Final Cut Pro style (Cmd as Ctrl)

| Action | Keys |
|---|---|
| Back 1 second (shuttle back) | Shift+Left, J |
| Pause / Play forward | K / L |
| Split (Blade) | Ctrl+B |
| Ripple delete (Delete) | Delete, Backspace |
| Delete, leaving a gap (Replace with gap) | Shift+Delete, Shift+Backspace |
| Trim start / end to the playhead | Alt+[ / Alt+] |
| Deselect | Ctrl+Shift+A, Esc |
| Zoom timeline in / out | Ctrl+= / Ctrl+- |
| Zoom to fit | Shift+Z |
| Add cross dissolve | Ctrl+T |
| Freeze frame | Alt+F |
| Export (Share) | Ctrl+E |

Same as Void already: Space, Left/Right, Up/Down, Home/End, I / O, Alt+X
(clear range), M, N (snapping), Ctrl+Z / Ctrl+Shift+Z, Ctrl+A, Ctrl+I.

Lost their Void key: Zoom edit view (Shift+Z), Add shake (J). Delete now
ripples and Shift+Delete leaves a gap (the reverse of Void's).

## Left at the Void default (not confident enough)

These have a well-known equivalent in some editors, but we were not sure
of the exact default key (or it means something different there), so they
keep Void's key:

- **Premiere Pro:** Shift+Left/Right move 5 frames there (Void: 1 second);
  Ctrl+R opens Speed/Duration (Void: reverse); ripple delete on Alt+Backspace
  in newer versions; nudge keys.
- **DaVinci Resolve:** ripple delete (Backspace vs Shift+Backspace differs by
  version and platform); trim start / end (Shift+[ / Shift+]); retime
  controls (Ctrl+R).
- **Kdenlive:** previous / next snap point (Alt+Left / Alt+Right); add
  guide / marker; trim to playhead; ripple delete; snapping.
- **Shotcut:** previous / next edit point; previous / next marker; trim
  clip in / out to the playhead.
- **CapCut:** zoom to fit; reverse; freeze frame; markers navigation; redo
  on Ctrl+Y.
- **Final Cut Pro:** next / previous marker (Ctrl+' / Ctrl+; on a Mac uses
  the Control key, which collides with Cmd once Cmd is Ctrl); add basic
  title (Ctrl+T, same collision with Cmd+T); retime (Cmd+R); save (Final Cut
  saves automatically, so Ctrl+S stays Void's).
- **All:** tools (razor / select / hand tools), insert / overwrite / append
  edits, match frame and anything else Void has no action for.
