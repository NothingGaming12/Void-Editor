// Theme files: checked against the format (docs/themes.md, with the list of
// keys in theme-schema.json), then written again from the checked values. What
// the site stores and serves is only ever its own output, never the uploaded
// bytes: comments, unknown keys and odd spellings do not survive.

import schema from "./theme-schema.json" with { type: "json" };
import { parseToml } from "./toml.mjs";
import { cleanText, length } from "./text.mjs";

const COLOUR = /^#([0-9a-f]{6}|[0-9a-f]{8})$/i;

/** Checks the bytes of a theme file. Throws with a reason in plain words. */
export function parseTheme(bytes) {
  if (bytes.length > schema.max_bytes) throw new Error("The file is too large for a theme (the limit is 64 KB).");
  let text;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    throw new Error("The file is not text (UTF-8).");
  }
  const doc = parseToml(text);
  const version = doc.get("theme_version");
  if (version === undefined) throw new Error("This is not a Void Editor theme: `theme_version` is missing.");
  if (version.int !== schema.version) throw new Error(`\`theme_version\` must be ${schema.version}.`);

  const field = (key) => {
    const v = doc.get(key) ?? "";
    if (typeof v !== "string") throw new Error(`\`${key}\` must be text in quotes.`);
    const clean = cleanText(v);
    if (length(clean) > schema.text[key])
      throw new Error(`\`${key}\` is too long (the limit is ${schema.text[key]} characters).`);
    return clean;
  };
  const theme = { name: field("name"), author: field("author"), description: field("description") };
  if (!theme.name) throw new Error("The theme has no name.");
  theme.base = doc.get("base") ?? "dark";
  if (theme.base !== "dark" && theme.base !== "light") throw new Error('`base` must be "dark" or "light".');

  const table = (key) => {
    const t = doc.get(key) ?? new Map();
    if (!(t instanceof Map)) throw new Error(`\`${key}\` must be a table, written [${key}].`);
    return t;
  };
  theme.colours = {};
  for (const [group, keys] of Object.entries(schema.groups)) {
    const t = table(group);
    for (const key of keys) {
      const v = t.get(key);
      if (v === undefined) continue;
      if (typeof v !== "string" || !COLOUR.test(v))
        throw new Error(`\`${group}.${key}\` must be a colour such as "#c186f9" or "#c186f980".`);
      theme.colours[`${group}.${key}`] = v.toLowerCase();
    }
  }
  theme.style = {};
  const style = table("style");
  for (const [key, [min, max]] of Object.entries(schema.style)) {
    const v = style.get(key);
    if (v === undefined) continue;
    const n = v.int ?? v.float;
    if (typeof n !== "number" || !(n >= min && n <= max))
      throw new Error(`\`style.${key}\` must be a number from ${min} to ${max}.`);
    theme.style[key] = n;
  }
  if (!Object.keys(theme.colours).length) throw new Error("The theme sets no colours.");
  return theme;
}

/** The theme as a file, the way the editor writes one. */
export function writeTheme(theme) {
  const out = ["# Void Editor theme", `theme_version = ${schema.version}`];
  for (const key of ["name", "author", "description"]) if (theme[key]) out.push(`${key} = ${quoted(theme[key])}`);
  out.push(`base = ${quoted(theme.base)}`);
  for (const [group, keys] of Object.entries(schema.groups)) {
    const set = keys.filter((k) => theme.colours[`${group}.${k}`]);
    if (set.length) out.push("", `[${group}]`, ...set.map((k) => `${k} = "${theme.colours[`${group}.${k}`]}"`));
  }
  const style = Object.keys(schema.style).filter((k) => theme.style[k] !== undefined);
  if (style.length) out.push("", "[style]", ...style.map((k) => `${k} = ${decimal(theme.style[k])}`));
  return out.join("\n") + "\n";
}

const quoted = (s) => `"${s.replace(/["\\]/g, "\\$&")}"`;
/** Plain decimals: `String` writes small numbers as 1e-7, which is fine in TOML too. */
const decimal = (n) => (Number.isInteger(n) ? `${n}.0` : String(n));

/**
 * A small picture of the editor in the theme's colours. Made of rectangles
 * whose colours were checked above; no text of the theme is in it.
 */
export function previewSvg(theme) {
  const c = (key, follow) => {
    const own = theme.colours[key] ?? (follow && theme.colours[follow]);
    // Opacity is shown as solid here: close enough for a thumbnail.
    return (own ?? schema.preview_base[theme.base][follow && !theme.colours[key] ? follow : key]).slice(0, 7);
  };
  const box = (x, y, w, h, colour, r = 0) =>
    `<rect x="${x}" y="${y}" width="${w}" height="${h}" fill="${colour}"${r ? ` rx="${r}"` : ""}/>`;
  const panel = c("background.panel");
  const line = c("border.subtle");
  const shapes = [
    box(0, 0, 320, 180, c("background.window")),
    box(0, 0, 320, 14, panel),
    box(8, 5, 14, 4, c("text.secondary"), 2),
    box(27, 5, 14, 4, c("text.secondary"), 2),
    box(46, 5, 14, 4, c("text.secondary"), 2),
    box(284, 3, 30, 8, c("accent.button", "accent.accent"), 2),
    box(0, 15, 62, 79, panel),
    box(6, 21, 24, 8, c("widget.idle"), 2),
    box(6, 35, 18, 11, c("clip.video"), 1),
    box(28, 36, 26, 3, c("text.normal"), 1),
    box(28, 42, 18, 3, c("text.dim"), 1),
    box(6, 51, 18, 11, c("clip.shape"), 1),
    box(28, 52, 22, 3, c("text.normal"), 1),
    box(28, 58, 18, 3, c("text.dim"), 1),
    box(94, 21, 120, 67, "#000000"),
    box(114, 50, 80, 8, "#ffffff", 1),
    box(246, 15, 74, 79, panel),
    box(252, 21, 30, 4, c("text.normal"), 1),
    ...[33, 45, 57, 69].flatMap((y) => [
      box(252, y, 24, 3, c("text.secondary"), 1),
      box(288, y - 3, 26, 8, c("background.input"), 2),
    ]),
    box(252, 80, 20, 6, c("accent.accent"), 3),
    box(0, 95, 320, 13, panel),
    ...[150, 160, 170].map((x) => box(x, 99, 5, 5, c("text.normal"), 1)),
    box(0, 109, 320, 71, c("timeline.background", "background.window")),
    box(0, 109, 320, 11, c("timeline.ruler", "background.panel")),
    box(0, 120, 40, 60, c("timeline.header", "background.panel")),
    ...[122, 142, 162].flatMap((y) => [
      box(40, y - 1, 280, 19, c("timeline.track")),
      box(6, y + 6, 16, 4, c("text.secondary"), 1),
      box(0, y + 18, 320, 0.75, line),
    ]),
    box(70, 123, 46, 15, c("clip.text"), 2),
    box(190, 123, 60, 15, c("clip.zoom"), 2),
    box(48, 143, 90, 15, c("clip.video"), 2),
    box(140, 143, 120, 15, c("clip.video"), 2),
    box(48, 163, 212, 14, c("clip.audio"), 2),
    box(230, 111, 4, 5, c("timeline.marker")),
    box(158, 110, 1.5, 70, c("timeline.playhead", "accent.accent")),
    box(155.5, 110, 6.5, 6, c("timeline.playhead", "accent.accent"), 2),
  ];
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 180" width="640" height="360">${shapes.join("")}</svg>`;
}
