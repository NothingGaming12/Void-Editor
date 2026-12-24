// A small, strict TOML reader: exactly what a theme file needs (docs/themes.md),
// and an error for everything else. Tables, plain keys, strings, whole numbers,
// decimal numbers and booleans. No arrays, inline tables, dotted or quoted keys,
// multi-line strings or dates: no theme uses them, and what is not read cannot
// be misread. Everything is kept in Maps, so a key called `__proto__` is a key.

const KEY = /^[A-Za-z0-9_-]{1,64}/;
const ESCAPED = { b: "\b", t: "\t", n: "\n", f: "\f", r: "\r", '"': '"', "\\": "\\" };

/** Reads `text`. Returns a Map of values and, for tables, Maps of values. */
export function parseToml(text) {
  const root = new Map();
  let table = root;
  const lines = text.replace(/^\ufeff/, "").split("\n");
  if (lines.length > 2000) throw new Error("The file has too many lines for a theme.");
  lines.forEach((raw, i) => {
    const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
    const fail = (why) => {
      throw new Error(`Line ${i + 1}: ${why}.`);
    };
    if (/[\u0000-\u0008\u000a-\u001f\u007f]/.test(line)) fail("control characters are not allowed");
    const rest = line.replace(/^[ \t]+/, "");
    if (!rest || rest[0] === "#") return;
    if (rest[0] === "[") {
      const m = /^\[[ \t]*([A-Za-z0-9_-]{1,64})[ \t]*\](.*)$/.exec(rest);
      if (!m) fail("a table must be written like [accent]");
      end(m[2], fail);
      if (root.has(m[1])) fail(`"${m[1]}" is there twice`);
      table = new Map();
      root.set(m[1], table);
      return;
    }
    const key = KEY.exec(rest)?.[0];
    if (!key) fail("expected a key");
    const after = /^[ \t]*=[ \t]*(.*)$/.exec(rest.slice(key.length));
    if (!after) fail(`expected = after ${key}`);
    const [value, tail] = readValue(after[1], fail);
    end(tail, fail);
    if (table.has(key)) fail(`"${key}" is there twice`);
    table.set(key, value);
  });
  return root;
}

/** Only spaces and a comment may follow a value or a table's name. */
function end(tail, fail) {
  if (!/^[ \t]*(#.*)?$/.test(tail)) fail("unexpected text at the end");
}

function readValue(s, fail) {
  if (s.startsWith('"""') || s.startsWith("'''")) fail("texts of several lines are not used in themes");
  if (s[0] === "'") {
    const close = s.indexOf("'", 1);
    if (close < 0) fail("the closing quote is missing");
    return [s.slice(1, close), s.slice(close + 1)];
  }
  if (s[0] === '"') {
    let out = "";
    for (let i = 1; i < s.length; i++) {
      if (s[i] === '"') return [out, s.slice(i + 1)];
      if (s[i] !== "\\") {
        out += s[i];
        continue;
      }
      const c = s[++i];
      if (Object.hasOwn(ESCAPED, c ?? "")) {
        out += ESCAPED[c];
      } else if (c === "u" || c === "U") {
        const n = c === "u" ? 4 : 8;
        const hex = s.slice(i + 1, i + 1 + n);
        const code = parseInt(hex, 16);
        if (hex.length !== n || !/^[0-9A-Fa-f]+$/.test(hex) || code > 0x10ffff || (code >= 0xd800 && code < 0xe000))
          fail("a wrong \\u escape");
        out += String.fromCodePoint(code);
        i += n;
      } else fail("an unknown escape after \\");
    }
    fail("the closing quote is missing");
  }
  const word = /^[^ \t#]*/.exec(s)[0];
  const tail = s.slice(word.length);
  if (word === "true" || word === "false") return [word === "true", tail];
  if (word.length <= 32 && /^[+-]?(0|[1-9](_?\d)*)$/.test(word)) return [{ int: Number(word.replaceAll("_", "")) }, tail];
  if (word.length <= 32 && /^[+-]?(0|[1-9](_?\d)*)(\.\d(_?\d)*)?([eE][+-]?\d(_?\d)*)?$/.test(word))
    return [{ float: Number(word.replaceAll("_", "")) }, tail];
  fail("this kind of value is not used in themes");
}
