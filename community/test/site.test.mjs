import test, { after, before } from "node:test";
import assert from "node:assert/strict";
import { connect } from "node:net";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { hasFfmpeg, message, person, site } from "./helpers.mjs";
import { sweep, theme, tone, wav } from "../dev/samples.mjs";

let s;
before(async () => (s = await site()));
after(async () => {
  assert.deepEqual(s.errors, [], "no request may end in an unexpected error");
  await s.close();
});
const sound = { skip: !hasFfmpeg && "needs ffmpeg" };
const MB = 1024 * 1024;
const aTheme = (n) => theme(`T${n}`, `#${String(100000 + n)}`, "#101010", "#202020");
const addTheme = (c, n, fields) => c.add(aTheme(n), { kind: "theme", title: `Theme ${n}`, ...fields });
/** Working files go right after the answer. */
async function cleared() {
  for (let i = 0; i < 40 && readdirSync(path.join(s.dataDir, "tmp")).length; i++) await new Promise((r) => setTimeout(r, 25));
  assert.deepEqual(readdirSync(path.join(s.dataDir, "tmp")), []);
}
const files = () => readdirSync(path.join(s.dataDir, "files"));

test("visitors browse and download without an account or a cookie", async () => {
  const robin = await s.member(0);
  const id = await addTheme(robin, 1, { title: 'Sea "blue" <b>' });
  const v = s.visitor();
  for (const p of ["/", "/themes", `/item/${id}`, "/upload", "/sign-in", "/rules", "/privacy", "/takedown", "/api/v1/items?kind=theme"]) {
    const r = await v.fetch(p);
    assert.equal(r.status, 200, p);
    assert.equal(r.headers.get("set-cookie"), null, p);
    const csp = r.headers.get("content-security-policy");
    assert.ok(csp.includes("default-src 'none'") && !/unsafe|\*|https?:/.test(csp), csp);
    assert.equal(r.headers.get("x-content-type-options"), "nosniff");
    const text = await r.text();
    if (p.startsWith("/api/")) continue;
    assert.ok(!/<b>/.test(text), "the title is escaped");
    // Nothing on the pages loads from elsewhere, and nothing is inline.
    assert.ok(!/<script(?! src="\/static\/)|<style|\sstyle=|\son\w+=|(src|<link[^>]*href)="(https?:)?\/\//.test(text), p);
  }
  const file = await v.fetch(`/file/${id}?download=1`);
  assert.equal(file.headers.get("content-type"), "application/octet-stream");
  assert.equal(file.headers.get("content-disposition"), 'attachment; filename="Sea blue b.toml"');
  assert.match(file.headers.get("content-security-policy"), /sandbox/);
  assert.match(await file.text(), /^# Void Editor theme\n/);
  const shot = await v.fetch(`/preview/${id}.svg`);
  assert.equal(shot.headers.get("content-type"), "image/svg+xml");
  assert.match(shot.headers.get("content-security-policy"), /default-src 'none'.*sandbox/);
  // Counted once, however often it is fetched.
  await v.fetch(`/file/${id}?download=1`);
  const [item] = (await (await v.fetch("/api/v1/items?kind=theme&q=blue")).json()).items;
  assert.equal(item.downloads, 1);
  assert.deepEqual(Object.keys(item).sort(), "author created description downloads duration_ms id kind licence sha256 size title".split(" "));
  assert.equal(item.author, "Person 0");
});

test("signing in: Discord's answer is checked, the token given back", async () => {
  const c = s.visitor();
  const start = await c.fetch("/auth/start");
  const to = new URL(start.headers.get("location"));
  assert.equal(to.searchParams.get("scope"), "identify");
  assert.match(start.headers.get("set-cookie"), /^state=\w{64}; Path=\/; Max-Age=600; HttpOnly; SameSite=Lax$/);
  const go = new URL((await c.fetch(`${to}&as=${person(1)}`)).headers.get("location"));
  // Someone else's sign-in link, or a changed state, signs nobody in.
  const other = await s.visitor().fetch(go.pathname + go.search);
  assert.equal(other.status, 400);
  assert.equal((await c.fetch(`/auth/callback?code=${go.searchParams.get("code")}&state=x`)).status, 400);
  const again = s.visitor();
  await again.fetch("/auth/start");
  const fake = await again.fetch(`/auth/callback?code=made-up&state=${again.jar.get("state")}`);
  assert.equal(fake.status, 502);
  const back = await s.visitor().signIn(person(1));
  assert.equal(back.headers.get("location"), "/account");
  assert.match(back.headers.getSetCookie()[1], /^session=\w{64}; Path=\/; Max-Age=1209600; HttpOnly; SameSite=Lax$/);
  assert.equal(s.fake.log.revoked, s.fake.log.tokens);
  // The database holds no session that could be used.
  const token = /session=(\w+)/.exec(back.headers.getSetCookie()[1])[1];
  assert.ok(!readFileSync(path.join(s.dataDir, "community.sqlite-wal")).includes(token));
});

test("signing out, and sessions that end", async () => {
  const [a, b] = [await s.member(2), await s.member(2)];
  const old = new Map(a.jar);
  assert.equal((await a.post("/sign-out")).status, 303);
  a.jar = old;
  assert.equal((await a.fetch("/account")).headers.get("location"), "/sign-in");
  assert.equal((await b.fetch("/account")).status, 200);
  s.clock.offset = 15 * 86_400_000;
  assert.equal((await b.fetch("/account")).status, 303);
  s.clock.offset = 0;
  b.jar.set("session", "' OR 1=1 --");
  assert.equal((await b.fetch("/account")).status, 303);
});

test("changes need this site's page, its token and an account", async () => {
  const c = await s.member(3);
  const id = await addTheme(c, 30);
  const cases = [
    [await c.post(`/item/${id}/delete`, {}, { headers: { origin: "https://evil.example" } }), 403],
    [await c.post(`/item/${id}/delete`, {}, { headers: { origin: "null" } }), 403],
    [await c.post(`/item/${id}/delete`, { csrf: "" }), 403],
    [await c.post(`/item/${id}/delete`, { csrf: "f".repeat(48) }), 403],
    [await c.upload(aTheme(31), { kind: "theme", csrf: "x" }), 403],
    [await c.upload(aTheme(31), { kind: "theme" }, { headers: { origin: "https://evil.example" } }), 403],
    [await s.visitor().upload(aTheme(31), { kind: "theme" }), 401],
    [await s.visitor().post(`/item/${id}/report`, { reason: "spam" }), 401],
    [await c.fetch(`/item/${id}/delete`), 404],
    [await c.fetch(`/item/${id}`, { method: "DELETE" }), 405],
  ];
  for (const [i, [r, status]] of cases.entries()) assert.equal(r.status, status, `case ${i}`);
  assert.equal((await c.fetch(`/item/${id}`)).status, 200);
});

test("only the owner deletes an upload", async () => {
  const [mine, other] = [await s.member(4), await s.member(5)];
  const id = await addTheme(mine, 40);
  assert.equal((await other.post(`/item/${id}/delete`)).status, 403);
  assert.ok(files().includes(`${id}.toml`));
  assert.equal((await mine.post(`/item/${id}/delete`)).status, 303);
  assert.ok(!files().includes(`${id}.toml`));
  assert.equal((await other.fetch(`/file/${id}`)).status, 404);
});

test("the admin page does not exist for others", async () => {
  const [c, v, admin] = [await s.member(6), s.visitor(), await s.member("admin")];
  for (const who of [c, v]) {
    assert.equal((await who.fetch("/admin")).status, 404);
    for (const a of ["lock", "clear", "delete", "trust", "ban", "unban"]) assert.equal((await who.post(`/admin/${a}`, { on: "1", user: "1" })).status, 404, a);
  }
  assert.ok(!s.app.db.uploadsLocked());
  assert.equal((await admin.fetch("/admin")).status, 200);
  assert.equal((await admin.post("/admin/constructor")).status, 404);
  assert.equal((await admin.post("/admin/ban", { user: "1 OR 1=1" })).status, 404);
});

test("locking stops uploads of everyone but the admin", async () => {
  const [c, admin] = [await s.member(7), await s.member("admin")];
  await admin.post("/admin/lock", { on: "1" });
  assert.match(await message(await c.upload(aTheme(70), { kind: "theme" })), /paused/);
  await admin.post("/admin/lock", { on: "" });
  await addTheme(c, 70);
});

test("reports from three accounts hide an upload, one account cannot", async () => {
  const author = await s.member(8);
  const id = await addTheme(author, 80);
  const [a, b, c, admin] = [await s.member(9), await s.member(10), await s.member(11), await s.member("admin")];
  const report = (who, reason = "spam") => who.post(`/item/${id}/report`, { reason, note: "<img src=x onerror=1>" });
  assert.equal((await report(author)).status, 403);
  assert.equal((await report(a, "constructor")).status, 400);
  for (let i = 0; i < 4; i++) assert.equal((await report(a)).status, 303);
  await report(b);
  assert.equal((await s.visitor().fetch(`/item/${id}`)).status, 200);
  assert.equal((await report(c)).status, 200);
  for (const p of [`/item/${id}`, `/file/${id}`, `/preview/${id}.svg`]) assert.equal((await s.visitor().fetch(p)).status, 404, p);
  assert.ok(!(await (await s.visitor().fetch("/api/v1/items?kind=theme")).text()).includes(id));
  assert.match(await (await author.fetch(`/item/${id}`)).text(), /hidden from the site/);
  const page = await (await admin.fetch("/admin")).text();
  assert.ok(page.includes("&lt;img src=x") && !page.includes("<img src=x"));
  // Kept by the admin: visible again, and the same people cannot hide it again.
  await admin.post("/admin/clear", { item: id });
  for (const who of [a, b, c]) await report(who);
  assert.equal((await s.visitor().fetch(`/item/${id}`)).status, 200);
});

test("a ban removes uploads, ends sessions and outlives the account", async () => {
  const [c, admin] = [await s.member(12), await s.member("admin")];
  const id = await addTheme(c, 120);
  const user = s.app.db.item(id).user_id;
  await admin.post("/admin/trust", { user, on: "1" });
  assert.equal(s.app.db.user(user).trusted, 1);
  await admin.post("/admin/ban", { user });
  assert.equal((await s.visitor().fetch(`/item/${id}`)).status, 404);
  assert.equal((await c.fetch("/account")).status, 303);
  assert.equal((await c.upload(aTheme(121), { kind: "theme" })).status, 401);
  assert.equal((await s.visitor().signIn(person(12))).status, 403);
  s.app.db.deleteUser(user);
  assert.equal((await s.visitor().signIn(person(12))).status, 403);
  await admin.post("/admin/unban", { discord: person(12) });
  assert.equal((await s.visitor().signIn(person(12))).status, 303);
  const self = s.app.db.findUsers("Admin")[0].id;
  assert.equal((await admin.post("/admin/ban", { user: self })).status, 400);
});

test("deleting an account deletes everything of it", async () => {
  const [c, other] = [await s.member(13), await s.member(14)];
  const [id, theirs] = [await addTheme(c, 130), await addTheme(other, 140)];
  await c.post(`/item/${theirs}/report`, { reason: "spam", note: "mine" });
  assert.equal((await c.post("/account/delete", { confirm: "delete" })).status, 400);
  assert.equal((await c.post("/account/delete", { confirm: "DELETE" })).status, 303);
  assert.ok(!files().includes(`${id}.toml`) && files().includes(`${theirs}.toml`));
  assert.equal(s.app.db.findUsers(person(13)).length, 0);
  assert.equal(s.app.db.openReports().filter((r) => r.item_id === theirs).length, 0);
  assert.equal((await c.fetch("/account")).status, 303);
});

test("forms are checked", async () => {
  const c = await s.member(15);
  const cases = [
    [{ title: "" }, /title/], [{ title: "\u202e\u200b " }, /title/], [{ title: "x".repeat(61) }, /title/], [{ description: "x".repeat(281) }, /description/],
    [{ licence: "mine" }, /licence/], [{ licence: "toString" }, /licence/], [{ agree: null }, /may share/], [{ kind: "exe" }, /sound or a theme/],
  ];
  for (const [fields, why] of cases) {
    const r = await c.upload(aTheme(150), { kind: "theme", ...fields });
    assert.equal(r.status, 422);
    assert.match(await message(r), why);
  }
  assert.match(await message(await c.upload(null, { kind: "theme" })), /Choose a file/);
  await addTheme(c, 150);
  assert.match(await message(await c.upload(aTheme(150), { kind: "theme", title: "Theme 150" })), /already/);
});

test("hostile searches and addresses are only text", async () => {
  const v = s.visitor();
  for (const q of ["' OR 1=1 --", "%", "_", "\\", '"><script>alert(1)</script>', "x".repeat(3000)]) {
    const r = await v.fetch(`/themes?q=${encodeURIComponent(q)}`);
    assert.equal(r.status, 200);
    const text = await r.text();
    assert.ok(!text.includes("<script>") && !text.includes('class="card'), q.slice(0, 30));
  }
  for (const p of ["/static/../src/app.mjs", "/static/..%2fsrc%2fapp.mjs", "/file/..%2f..%2fcommunity.sqlite", "/file/community", "/item/0", "/.env", "//evil.example/", "/themes/", "/%00", "/%ff"])
    assert.equal((await v.fetch(p)).status, 404, p);
  for (const p of ["/?page=0", "/?page=-1", "/?page=1e9", "/api/v1/items", "/api/v1/items?kind=x"]) assert.equal((await v.fetch(p)).status, 400, p);
  assert.match((await v.fetch("/api/v1/items?kind=x")).headers.get("content-type"), /json/);
});

test("raw connections: odd requests get an answer or a closed door", async () => {
  const { port } = new URL(s.config.origin);
  const say = (text) =>
    new Promise((done) => {
      let out = "";
      const c = connect(port, "127.0.0.1", () => c.write(text));
      c.on("data", (d) => (out += d));
      c.on("close", () => done(out));
      c.on("error", () => done(out));
      setTimeout(() => c.destroy(), 1500);
    });
  const answers = await Promise.all([
    say("GET http://evil.example/ HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n"),
    say(`GET / HTTP/1.1\r\nHost: x\r\nCookie: ${"a".repeat(20000)}\r\n\r\n`),
    say("GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n"),
    say(`POST /upload HTTP/1.1\r\nHost: x\r\nOrigin: ${s.config.origin}\r\nContent-Length: 99999999999\r\n\r\n`),
    say("\x16\x03\x01\x02\x00\x01\x00"),
  ]);
  assert.match(answers[0], /^HTTP\/1.1 200/);
  assert.ok(!answers[0].includes("evil.example"));
  assert.match(answers[1], /^HTTP\/1.1 431/);
  assert.match(answers[2], /^HTTP\/1.1 400/);
  assert.match(answers[3], /^HTTP\/1.1 401/);
  assert.match(answers[4], /^HTTP\/1.1 400/);
  assert.equal((await s.visitor().fetch("/healthz")).status, 200);
});

test("rate limits: floods are slowed down, others are not", async () => {
  const flood = s.visitor("198.51.100.9");
  const got = await Promise.all(Array.from({ length: 120 }, () => flood.fetch("/rules").then((r) => r.status)));
  assert.ok(got.includes(429) && got.filter((x) => x === 200).length >= 85);
  assert.equal((await s.visitor().fetch("/rules")).status, 200);
  const signIn = s.visitor("198.51.100.10");
  const starts = [];
  for (let i = 0; i < 14; i++) starts.push((await signIn.fetch("/auth/start")).status);
  assert.equal(starts.at(-1), 429);
  // Signing in from ever new addresses does not lift an account's own limits.
  const c = await s.member(16);
  let last;
  for (let i = 0; i < 21; i++) {
    c.headers["x-forwarded-for"] = `198.51.100.${100 + i}`;
    last = await c.upload(aTheme(1600 + i), { kind: "theme", title: `F${i}` });
  }
  assert.equal(last.status, 429);
  assert.equal(last.headers.get("retry-after"), "60");
});

test("a sound: re-encoded, without its tags, playable in parts", sound, async () => {
  const c = await s.member(17);
  const raw = path.join(s.dataDir, "tagged.flac");
  writeFileSync(`${raw}.wav`, sweep(200, 900));
  const made = spawnSync(process.env.FFMPEG || "ffmpeg", ["-v", "error", "-i", `${raw}.wav`, "-metadata", "title=SECRET-TAG", "-metadata", "comment=<script>", raw]);
  assert.equal(made.status, 0);
  const id = await c.add(readFileSync(raw), { title: "Rise" });
  const r = await s.visitor().fetch(`/file/${id}`);
  assert.equal(r.headers.get("content-type"), "audio/mpeg");
  const data = Buffer.from(await r.arrayBuffer());
  assert.ok(data[0] === 0xff && !data.includes("SECRET-TAG") && !data.includes("<script>") && !data.includes("fLaC"));
  const item = s.app.db.item(id);
  assert.ok(Math.abs(item.duration_ms - 700) < 80, `${item.duration_ms} ms`);
  const v = s.visitor();
  const range = async (value) => {
    const p = await v.fetch(`/file/${id}`, { headers: { range: value } });
    return [p.status, p.headers.get("content-range"), Buffer.from(await p.arrayBuffer())];
  };
  const n = data.length;
  assert.deepEqual(await range("bytes=10-19"), [206, `bytes 10-19/${n}`, data.subarray(10, 20)]);
  assert.deepEqual(await range("bytes=-5"), [206, `bytes ${n - 5}-${n - 1}/${n}`, data.subarray(n - 5)]);
  assert.equal((await range(`bytes=${n}-`))[0], 416);
  assert.equal((await range("bytes=0-1,4-5"))[0], 200);
  assert.equal((await v.fetch(`/file/${id}`, { headers: { "if-none-match": r.headers.get("etag") } })).status, 304);
  await cleared();
});

test("sounds that are not sounds", sound, async () => {
  const c = await s.member(18);
  const head = (magic, rest) => Buffer.concat([Buffer.from(magic, "latin1"), Buffer.from(rest)]);
  const cases = {
    "a page": Buffer.from("<html><script>alert(1)</script>"),
    "a program": head("MZ\x90\0", "x".repeat(500)),
    "a playlist reading a file": Buffer.from("#EXTM3U\n#EXTINF:1,\nfile:///etc/passwd\n"),
    "a page with a sound's first bytes": head("RIFF\0\0\0\0WAVE", "<html><script>alert(1)</script>"),
    "a cut-off header": tone(440).subarray(0, 30),
    "no samples": wav(0, () => 0),
    "random bytes as MP3": head("\xff\xfb\x90\0", Buffer.from(Array.from({ length: 5000 }, (_, i) => (i * 7919) % 251))),
    "an Ogg page of nothing": head("OggS", Buffer.alloc(300)),
    "a FLAC of nothing": head("fLaC", Buffer.alloc(300)),
  };
  let i = 0;
  for (const [what, data] of Object.entries(cases)) {
    const r = await c.upload(data, { title: `Bad ${i++}` });
    assert.equal(r.status, 422, what);
  }
  await cleared();
  assert.equal(s.app.db.itemsOf(s.app.db.findUsers(person(18))[0].id).length, 0);
});

test("a small file that unpacks to hours is refused", sound, async () => {
  const long = path.join(s.dataDir, "long.flac");
  spawnSync(process.env.FFMPEG || "ffmpeg", ["-v", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-t", "5400", "-c:a", "flac", long]);
  const data = readFileSync(long);
  assert.ok(data.length < 10 * MB);
  const c = await s.member(19);
  const began = Date.now();
  const r = await c.upload(data, { title: "Long" });
  assert.match(await message(r), /10 minutes/);
  // The same, lying about its length (total samples in STREAMINFO set to one second).
  data.writeUInt32BE(48000, 22);
  data[21] &= 0xf0;
  assert.equal((await c.upload(data, { title: "Lying" })).status, 422);
  assert.ok(Date.now() - began < 60_000);
});

test("sizes: 10 MB, 25 MB for trusted accounts, declared or not", sound, async () => {
  const [c, admin] = [await s.member(20), await s.member("admin")];
  const big = (mb) => wav((mb * MB) / 96000, (t) => Math.sin(t * 300) * 0.3);
  const over = await c.upload(big(10.2), { title: "Big" });
  assert.equal(over.status, 413);
  assert.match(await message(over), /10\.0 MB/);
  // Sent in pieces, without saying how much is coming.
  const body = new ReadableStream({
    start(q) { this.n = 0; },
    pull(q) { this.n++ < 40 ? q.enqueue(new Uint8Array(MB)) : q.close(); },
  });
  const chunked = await c.fetch("/upload", { method: "POST", body, duplex: "half", headers: { "content-type": "multipart/form-data; boundary=x" } }).then((r) => r.status, () => "closed");
  assert.ok(chunked === 413 || chunked === "closed", String(chunked));
  const user = s.app.db.findUsers(person(20))[0].id;
  await admin.post("/admin/trust", { user, on: "1" });
  await c.add(big(12), { title: "Big and trusted" });
  assert.equal((await c.upload(big(25.5), { title: "Too big" })).status, 413);
});

test("storage: an account's and the site's", async () => {
  const small = await site({ accountStorage: 400, totalStorage: 700 });
  const c = await small.member(1);
  await addTheme(c, 1);
  await addTheme(c, 2);
  let r;
  for (let i = 3; i < 6; i++) r = await c.upload(aTheme(i), { kind: "theme", title: `S${i}` });
  assert.equal(r.status, 413);
  assert.match(await message(r), /account is full/);
  const other = await small.member(2);
  for (let i = 10; i < 14; i++) r = await other.upload(aTheme(i), { kind: "theme", title: `S${i}` });
  assert.ok(small.app.db.totalUsage().bytes <= 700);
  assert.ok([413, 507].includes(r.status));
  assert.equal(readdirSync(path.join(small.dataDir, "files")).length, small.app.db.totalUsage().items);
  await small.close();
});

test("one account cannot upload twice at the same moment", sound, async () => {
  const c = await s.member(21);
  const got = await Promise.all([tone(300), tone(310), tone(320)].map((d, i) => c.upload(d, { title: `At once ${i}` }).then((r) => r.status)));
  assert.deepEqual(got.toSorted(), [303, 429, 429]);
});
