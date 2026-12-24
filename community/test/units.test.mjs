import test from "node:test";
import assert from "node:assert/strict";
import { readConfig, proxyList } from "../src/config.mjs";
import { parseUpload } from "../src/body.mjs";
import { addressKey, clientAddress, RateLimit } from "../src/limits.mjs";
import { sniffSound } from "../src/sound.mjs";
import { cleanText, escape, fileName, html } from "../src/text.mjs";
import { parseTheme, previewSvg, writeTheme } from "../src/theme.mjs";
import { parseToml } from "../src/toml.mjs";
import { tone } from "../dev/samples.mjs";

const good = {
  PUBLIC_URL: "https://c.example.com", DISCORD_CLIENT_ID: "123456789012345678", DISCORD_CLIENT_SECRET: "x",
  ADMIN_DISCORD_ID: "123456789012345678", TAKEDOWN_CONTACT: "a@example.com", OPERATOR_NAME: "A",
};

test("settings: complete ones work, anything missing or odd stops the start", () => {
  const c = readConfig(good);
  assert.equal(c.origin, "https://c.example.com");
  assert.equal(c.secureCookies, true);
  assert.equal(c.maxUpload, 10 * 1024 * 1024);
  assert.equal(c.maxTrustedUpload, 25 * 1024 * 1024);
  for (const key of Object.keys(good)) assert.throws(() => readConfig({ ...good, [key]: "" }), new RegExp(key));
  for (const bad of [
    { PUBLIC_URL: "http://c.example.com" }, { PUBLIC_URL: "http://localhost:8080" }, { PUBLIC_URL: "https://c.example.com/x" },
    { ADMIN_DISCORD_ID: "nothing" }, { TRUSTED_PROXIES: "0.0.0.0/0" }, { TRUSTED_PROXIES: "proxy" }, { TOTAL_STORAGE_MB: "lots" },
  ]) assert.throws(() => readConfig({ ...good, ...bad }), Object.keys(bad)[0]);
});

test("production has no way to sign in but Discord's", () => {
  const c = readConfig({ ...good, NODE_ENV: "development", TEST_LOGIN: "1", DISCORD_BASE: "http://localhost", discordBase: "x" });
  assert.deepEqual(Object.keys(c.discord), ["clientId", "clientSecret"]);
  assert.ok(!JSON.stringify(c).includes("localhost"));
});

test("text is escaped, and cleaned like the editor cleans it", () => {
  assert.equal(String(html`<p title="${'"><script>'}">${["<b>", html`<i>`]}${null}</p>`), '<p title="&quot;&gt;&lt;script&gt;">&lt;b&gt;<i></p>');
  assert.equal(escape("`'&"), "&#96;&#39;&amp;");
  assert.equal(cleanText(" a\u202eb\u0000c\nd\u200b\ufeff "), "abc d");
  assert.equal(cleanText("\ud800x"), "\ufffdx");
});

test("file names are plain on every system", () => {
  assert.equal(fileName('../../etc/passwd"\r\nX: y', "mp3"), "etcpasswd X y.mp3");
  assert.equal(fileName("CON", "toml"), "void CON.toml");
  assert.equal(fileName("効果音", "mp3"), "void.mp3");
  assert.equal(fileName("Café <b>", "mp3"), "Cafe b.mp3");
});

test("the visitor's address comes only from trusted proxies", () => {
  const t = proxyList(["172.18.0.0/16", "2400:cb00::/32", "173.245.48.0/20"]);
  assert.equal(clientAddress("198.51.100.7", "1.2.3.4", t), "198.51.100.7");
  assert.equal(clientAddress("::ffff:172.18.0.2", "1.2.3.4", t), "1.2.3.4");
  // The visitor made up the first one; the proxies added the rest.
  assert.equal(clientAddress("172.18.0.2", "9.9.9.9, 1.2.3.4, 173.245.48.9", t), "1.2.3.4");
  assert.equal(clientAddress("172.18.0.2", "9.9.9.9, <script>", t), "172.18.0.2");
  assert.equal(clientAddress("172.18.0.2", undefined, t), "172.18.0.2");
  assert.equal(addressKey("2001:DB8:0:1:aaaa::1"), addressKey("2001:db8::1:0:0:0:9"));
  assert.notEqual(addressKey("2001:db8:0:1::1"), addressKey("2001:db8:0:2::1"));
});

test("rate limits refill, and forget", () => {
  let now = 0;
  const l = new RateLimit(2, 10, () => now);
  assert.deepEqual([l.take("a"), l.take("a"), l.take("a"), l.take("b")], [true, true, false, true]);
  now = 5000;
  assert.deepEqual([l.take("a"), l.take("a")], [true, false]);
  now = 60_000;
  l.sweep();
  assert.equal(l.seen.size, 0);
});

test("TOML: only what themes need, and nothing else gets through", () => {
  const t = parseToml('\ufeffa = "x\\u00e9\\n" # c\r\n[__proto__]\nb = 1_000\nc = -0.5\nd = \'\\\'\ne = true\n');
  assert.equal(t.get("a"), "xé\n");
  assert.deepEqual([...t.get("__proto__").values()], [{ int: 1000 }, { float: -0.5 }, "\\", true]);
  assert.equal({}.b, undefined);
  for (const bad of [
    "a", "a =", "a = 'x", 'a = "x', 'a = "\\q"', 'a = "\\ud800"', "a = [1]", "a = {b=1}", 'a = """x"""', "a.b = 1", '"a" = 1',
    "a = 1\na = 2", "[a]\n[a]", "[[a]]", "[a.b]", "a = 1979-05-27", "a = nan", "a = inf", "a = 01", "a = 1 b", "[a] b", "a = \u0001", "=1",
  ]) assert.throws(() => parseToml(bad), /^Error: Line \d+:/, bad);
});

const THEME = 'theme_version = 1\nname = "N"\n[accent]\naccent = "#C186F9"\n';
test("themes: written again from checked values only", () => {
  const t = parseTheme(Buffer.from(`${THEME}hover = "#c186f980"\nevil = "javascript:1"\n[clip]\n[other]\nurl = "https://x"\n[style]\nfocus_width = 2\n`));
  const text = writeTheme(t);
  assert.equal(text, '# Void Editor theme\ntheme_version = 1\nname = "N"\nbase = "dark"\n\n[accent]\naccent = "#c186f9"\nhover = "#c186f980"\n\n[style]\nfocus_width = 2.0\n');
  assert.deepEqual(parseTheme(Buffer.from(text)), t);
  const quoted = parseTheme(Buffer.from(THEME.replace('"N"', '"a\\"b\\\\c <script>"')));
  assert.equal(parseTheme(Buffer.from(writeTheme(quoted))).name, 'a"b\\c <script>');
});

test("themes: everything wrong is refused in words", () => {
  const cases = [
    [Buffer.from([0xff, 0xfe, 0]), /not text/], [Buffer.alloc(65537, 32), /too large/], ["", /theme_version/],
    ["theme_version = 2\nname='x'", /theme_version/], ['theme_version = "1"', /theme_version/], ["theme_version = 1", /no name/],
    [THEME.replace("N", "x".repeat(49)), /too long/], [THEME.replace('"N"', "3"), /text in quotes/], [`base = "blue"\n${THEME}`, /base/],
    [THEME.replace("#C186F9", "red"), /colour/], [THEME.replace("#C186F9", "#fff"), /colour/],
    [THEME.replace("#C186F9", '#c186f9\\"/><script>'), /colour/], [`clip = 1\n${THEME}`, /table/],
    [`${THEME}[style]\nfocus_width = 99`, /1 to 4/], ["theme_version = 1\nname = 'x'", /no colours/],
    [tone(440), /not text/],
  ];
  for (const [data, why] of cases) assert.throws(() => parseTheme(Buffer.from(data)), why);
});

test("the picture of a theme holds colours and nothing from its texts", () => {
  const t = parseTheme(Buffer.from(THEME.replace('"N"', '"<script>alert(1)</script>"')));
  const svg = previewSvg(t);
  assert.match(svg, /^<svg [^>]*>(<rect [a-z0-9 ="#.]*\/>)+<\/svg>$/i);
  assert.ok(svg.includes("#c186f9"));
  assert.match(previewSvg({ ...t, base: "light" }), /#f3f2f7/);
});

test("sounds are known by their bytes", () => {
  assert.equal(sniffSound(tone(440)), "wav");
  assert.equal(sniffSound(Buffer.from("fLaC....")), "flac");
  assert.equal(sniffSound(Buffer.from("OggS....")), "ogg");
  assert.equal(sniffSound(Buffer.from([0xff, 0xfb, 0x90, 0x00, 0])), "mp3");
  for (const other of ["<html>", "MZ\x90\0\x03", "#EXTM3U\n", "ffconcat version 1.0\n", "PK\x03\x04", "\x7fELF", "", "RIFF....AVI "])
    assert.equal(sniffSound(Buffer.from(other, "latin1")), null, other);
});

test("uploads: broken forms are refused", () => {
  const type = "multipart/form-data; boundary=XX";
  const part = (head, body) => `--XX\r\n${head}\r\n\r\n${body}\r\n`;
  const ok = `${part('Content-Disposition: form-data; name="a"', "1")}${part('Content-Disposition: form-data; name="file"; filename="../x"', "\r\ndata")}--XX--`;
  const got = parseUpload(Buffer.from(ok), type);
  assert.deepEqual([got.fields.get("a"), got.file.toString()], ["1", "\r\ndata"]);
  for (const [body, t] of [
    [ok, "text/plain"], [ok, undefined], ["", type], ["junk", type], [ok.slice(0, 60), type], [ok.replace("--XX--", ""), type],
    [part("Content-Disposition: form-data", "1") + "--XX--", type],
    [part('Content-Disposition: form-data; name="a"', "1").repeat(2) + "--XX--", type],
    [part('Content-Disposition: form-data; name="b"; filename="x"', "1") + "--XX--", type],
    [Array.from({ length: 20 }, (_, i) => part(`Content-Disposition: form-data; name="n${i}"`, "1")).join("") + "--XX--", type],
    [part('Content-Disposition: form-data; name="a"', "x".repeat(9000)) + "--XX--", type],
  ]) assert.throws(() => parseUpload(Buffer.from(body), t), /could not be read/);
});
