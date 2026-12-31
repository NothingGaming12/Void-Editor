# Themes, looks and accent colour

Themes change the colours of the editor: panels, text, buttons, dialogs and the timeline. They never change the video preview, exported videos or project files.

Everything here is on **Preferences > Appearance** (Ctrl+,).

## Look (experimental)

**Look** changes the design of the whole interface, not only its colours. *Default* is the normal editor. The other three are experimental:

- *Liquid Glass* floats the panels as glass over soft colours taken from your video. Without a video on screen the glass is smoky and neutral. Not affiliated with or endorsed by Apple.
- *Frutiger Aero* is bright and shiny: a summer sky with bubbles, white glassy panels, blue and green buttons.
- *Cozy Pixel* looks like the menus of a cozy game: bevelled frames, buttons like keys, and its own letters and icons. It uses your theme and accent like the Default look. Everything sits on one grid of pixels, so its letters and buttons are a little larger than in the other looks. It grows with your display scale in whole steps, as far as your window has room.

A look applies at once. The picture in the preview and your exports are the same in every look. While Liquid Glass or Frutiger Aero is on, the theme and accent settings below are off, because those two bring their own colours. If your graphics card can't draw it, the editor stays in the Default look and Preferences says why.

Cozy Pixel uses the font Galmuri (SIL Open Font License).

## Choose a theme

Click a theme in the list. It applies at once and is remembered. The coloured strip shows its window, panel, text and accent colours, then its video, audio and text clip colours.

| Theme | Look |
|---|---|
| Nothing | the default: purple-tinted dark with a mauve accent |
| Catppuccin Mocha, Nord, Gruvbox Dark, Dracula, Tokyo Night | dark themes made from well-known palettes ([credits](credits.md#credits)) |
| High contrast | black and white with strong outlines, and a thick focus ring and selection |
| Light | dark text on light greys |

## Change the accent colour

Pick one of the accent dots, or click the colour button beside **Custom colour** for any colour. The accent replaces the theme's own one: playhead, selection, focus ring, active switches and main buttons. The rest of the theme stays.

**Reset accent** goes back to the theme's own accent. The accent is kept when you switch themes.

## Make your own theme

1. Choose the theme to start from.
2. Click **New theme**. The theme editor opens with a copy of it.
3. Give it a name, open a section and change colours, with the colour button or by typing a hex value such as `#c186f9`. The whole editor follows while you drag.
4. Click **Save**.

In the theme editor:

- **Base** (dark or light) is where colours come from that the theme doesn't set.
- The arrow button at the end of a row takes that colour back to the base's colour, or lets it follow the theme's other colours again.
- **Revert changes** goes back to the last save. Closing with unsaved changes asks first.
- A note at the bottom says when text would be hard to read on its background. You can save the theme anyway.
- The custom accent colour is not shown while the theme editor is open. It applies again afterwards.

**Edit**, **Duplicate** and **Delete** work on the chosen theme. Built-in themes can't be changed or deleted; duplicate one instead. Delete asks first and removes the theme's file.

## Share themes

- **Export theme...** saves the chosen theme as a small `.toml` file. A custom accent colour is not part of it.
- **Import theme...** reads such a file, shows its name and author, and asks before adding it. If you already have a theme with that name, you can add the new one as a copy or replace yours.

A theme file holds a name, a few texts, colours and numbers. It can't contain programs, links that open, or paths to other files. Files over 64 KB, files that aren't themes and files made for a newer version of the format are refused with a message that says why.

Themes other people shared are in the media panel's **Online** tab, under **Themes**: **Add** puts one with your themes, **Use** switches to it. To share your own, export it and upload the file on the community website. The editor itself never uploads anything.

To write a theme by hand, see the [theme file format](../themes.md).

## Where themes are kept

Your themes are in the `themes` folder of the settings folder. The folder button on the Appearance page opens it.

- Linux: `~/.config/void-editor/themes/`
- Windows: `%APPDATA%\void-editor\themes\`

You can copy theme files into it yourself. A file that can't be used is listed under the themes with the reason. If the theme you use is missing or damaged at start, the editor uses the default theme and tells you once. It never deletes the file.

## The older theme.toml

If you made a `theme.toml` in the settings folder for an earlier version, it still works as before: it changes the **Nothing** theme. **F5** reloads it, and your other theme files. To turn it into a normal theme, choose Nothing and click **New theme**.
