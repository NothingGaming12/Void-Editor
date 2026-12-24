// Text from other people: cleaning it, and putting it into HTML safely.

import { randomBytes, createHash, timingSafeEqual } from "node:crypto";

/**
 * One plain line, by the editor's own rule (`clean_text` in
 * crates/app/src/themes/file.rs): line breaks and tabs become spaces, other
 * control characters and the invisible ones that reorder or hide text go.
 */
export function cleanText(s) {
  return String(s)
    .toWellFormed()
    .replace(/[\n\r\t]/g, " ")
    .replace(/[\p{Cc}\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/gu, "")
    .trim();
}

/** Characters as people count them here: code points, as the editor does. */
export const length = (s) => [...s].length;

/** [`cleanText`], cut to `max` characters. */
export const cleanTo = (s, max) => [...cleanText(s)].slice(0, max).join("").trim();

class Safe {
  constructor(text) {
    this.text = text;
  }
  toString() {
    return this.text;
  }
}

const ESCAPES = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;", "`": "&#96;" };
export const escape = (s) => String(s).replace(/[&<>"'`]/g, (c) => ESCAPES[c]);

/**
 * An HTML template: every value put into it is escaped, unless it is itself
 * the result of `html`. Attributes must be in double quotes.
 */
export function html(parts, ...values) {
  const show = (v) => {
    if (v === null || v === undefined || v === false) return "";
    if (Array.isArray(v)) return v.map(show).join("");
    return v instanceof Safe ? v.text : escape(v);
  };
  return new Safe(parts.reduce((out, part, i) => out + show(values[i - 1]) + part));
}

/** A new unguessable id, `bytes` random bytes in hexadecimal. */
export const newId = (bytes) => randomBytes(bytes).toString("hex");

export const sha256 = (data) => createHash("sha256").update(data).digest("hex");

/** Compares two secrets without telling by the time taken where they differ. */
export function sameSecret(a, b) {
  if (typeof a !== "string" || typeof b !== "string") return false;
  return timingSafeEqual(createHash("sha256").update(a).digest(), createHash("sha256").update(b).digest());
}

/** A file name that is safe on every system, from a title. */
export function fileName(title, extension) {
  let name = cleanText(title)
    .normalize("NFKD")
    .replace(/[^A-Za-z0-9 _-]+/g, "")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 60)
    .trim();
  if (!name || /^(con|prn|aux|nul|com\d|lpt\d)$/i.test(name)) name = `void ${name}`.trim();
  return `${name}.${extension}`;
}

export function fileSize(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  const mb = bytes / 1024 / 1024;
  return `${mb >= 100 ? Math.round(mb) : Number(mb.toFixed(1))} MB`;
}

export function duration(ms) {
  if (ms < 10_000) return `${(ms / 1000).toFixed(1)} s`;
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}
