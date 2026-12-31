// The site: every address it answers, and who may do what.
//
// `createApp` takes finished settings (config.mjs in production, the test and
// development helpers otherwise). There is no other way to sign in than
// Discord's: tests bring their own stand-in for Discord's server.

import { createServer } from "node:http";
import { createReadStream, mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { rename, rm, stat, writeFile, readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { proxyList } from "./config.mjs";
import { HttpError, parseForm, parseUpload, readBody } from "./body.mjs";
import { openDatabase, SESSION_DAYS } from "./db.mjs";
import { discord } from "./discord.mjs";
import { addressKey, clientAddress, RateLimit, rateLimits } from "./limits.mjs";
import * as pages from "./pages.mjs";
import { convertSound, Queue, Refused, sniffSound } from "./sound.mjs";
import { cleanTo, cleanText, fileName, fileSize, length, newId, sameSecret, sha256 } from "./text.mjs";
import { parseTheme, previewSvg, writeTheme } from "./theme.mjs";

const PUBLIC = fileURLToPath(new URL("../public/", import.meta.url));
const TYPES = { ".css": "text/css; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".png": "image/png", ".woff2": "font/woff2", ".txt": "text/plain; charset=utf-8" };
const ID = /^[0-9a-f]{16}$/;
const CSP =
  "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; media-src 'self'; font-src 'self'; " +
  "form-action 'self'; base-uri 'none'; frame-ancestors 'none'";
/** For everything that came from a user: even opened directly it can do nothing. */
const FILE_CSP = "default-src 'none'; frame-ancestors 'none'; sandbox";

/** Files of `public/`, read once: requests are looked up here, never on disk. */
function staticFiles() {
  const files = new Map();
  for (const name of readdirSync(PUBLIC, { recursive: true })) {
    const type = TYPES[path.extname(name)];
    if (!type) continue;
    const data = readFileSync(path.join(PUBLIC, name));
    files.set(`/static/${name.replaceAll("\\", "/")}`, { data, type, tag: `"${sha256(data).slice(0, 24)}"` });
  }
  return files;
}

export function createApp(config, { now = Date.now, discordBase, log = console } = {}) {
  const filesDir = path.join(config.dataDir, "files");
  const tempDir = path.join(config.dataDir, "tmp");
  rmSync(tempDir, { recursive: true, force: true });
  for (const dir of [filesDir, tempDir]) mkdirSync(dir, { recursive: true });
  const db = openDatabase(path.join(config.dataDir, "community.sqlite"));
  const statics = staticFiles();
  const trusted = proxyList(config.trustedProxies);
  const limit = rateLimits(now);
  const countOnce = new RateLimit(1, 3600, now);
  const converting = new Queue(config.convertAtOnce, config.convertWaiting);
  const uploading = new Set();
  const signIn = discord({ ...config.discord, ...(discordBase && { base: discordBase }) }, `${config.origin}/auth/callback`);
  const prefix = config.secureCookies ? "__Host-" : "";
  const fileOf = (item) => path.join(filesDir, `${item.id}.${item.kind === "sound" ? "mp3" : "toml"}`);
  let warnedAboutProxy = false;

  // Files whose row is gone (a crash between the two) are removed at start.
  const known = new Set(db.itemIds().map((i) => path.basename(fileOf(i))));
  for (const name of readdirSync(filesDir)) if (!known.has(name)) rmSync(path.join(filesDir, name), { force: true });

  const removeFiles = (items) => Promise.all(items.map((i) => rm(fileOf(i), { force: true })));

  // ---------------------------------------------------------------- requests

  function cookies(req) {
    const out = new Map();
    for (const part of (req.headers.cookie ?? "").split(";")) {
      const i = part.indexOf("=");
      if (i > 0) out.set(part.slice(0, i).trim(), part.slice(i + 1).trim());
    }
    return out;
  }
  const setCookie = (name, value, seconds) =>
    `${prefix}${name}=${value}; Path=/; Max-Age=${seconds}; HttpOnly; SameSite=Lax${config.secureCookies ? "; Secure" : ""}`;

  /** Who is asking, and what pages need to know. */
  function viewer(req) {
    const token = cookies(req).get(`${prefix}session`);
    const me = token && /^[0-9a-f]{64}$/.test(token) ? db.session(sha256(token), now()) : undefined;
    if (!me || db.isBanned(me.discord_id)) return { me: null, csrf: "", isAdmin: false, config };
    return { me, csrf: me.csrf, isAdmin: me.discord_id === config.adminId, config };
  }

  function send(res, status, body, headers = {}) {
    res.writeHead(status, {
      "content-type": "text/html; charset=utf-8",
      "content-security-policy": CSP,
      "cache-control": "no-store",
      "content-length": Buffer.byteLength(body),
      ...headers,
    });
    res.end(res.req.method === "HEAD" ? undefined : body);
  }
  const sendPage = (res, body, status = 200, headers) => send(res, status, String(body), headers);
  const sendJson = (res, value, status = 200) =>
    send(res, status, JSON.stringify(value), { "content-type": "application/json; charset=utf-8", "content-security-policy": FILE_CSP });
  const go = (res, to, headers = {}) => send(res, 303, "", { location: to, ...headers });

  /** Refuses a change that did not come from this site's own pages. */
  function checkOrigin(req) {
    const { origin } = req.headers;
    const site = req.headers["sec-fetch-site"];
    if (origin ? origin !== config.origin : site !== "same-origin") throw new HttpError(403, "This request did not come from this site.");
  }
  function checkToken(view, fields) {
    if (!view.me) throw new HttpError(401, "You are signed out. Sign in and try again.");
    if (!sameSecret(fields.get("csrf"), view.csrf)) throw new HttpError(403, "This page is out of date. Reload it and try again.");
  }
  function need(ok) {
    if (!ok) throw new HttpError(429, "That was a lot at once. Wait a little and try again.", { "retry-after": "60" });
  }
  /** A small signed-in form: checks everything and returns its fields. */
  async function readChange(ctx) {
    if (!ctx.view.me) throw new HttpError(401, "You are signed out. Sign in and try again.");
    need(ctx.view.isAdmin || limit.changes.take(`u${ctx.view.me.id}`));
    const fields = parseForm(await readBody(ctx.req, 16 * 1024));
    checkToken(ctx.view, fields);
    return fields;
  }
  /** The item, for people who may see it. */
  function visibleItem(view, id) {
    const item = ID.test(id) ? db.item(id) : undefined;
    if (!item || (item.hidden && !view.isAdmin && view.me?.id !== item.user_id)) throw new HttpError(404, "There is nothing here. It may have been deleted.");
    return item;
  }

  // ---------------------------------------------------------------- browsing

  function listing(url) {
    const page = Number(url.searchParams.get("page") ?? 1);
    if (!Number.isInteger(page) || page < 1 || page > 1000) throw new HttpError(400, "There is no such page.");
    return {
      text: cleanTo((url.searchParams.get("q") ?? "").slice(0, 400), 60),
      sort: url.searchParams.get("sort") === "popular" ? "popular" : "new",
      page,
    };
  }
  const browse = (kind) => ({ res, url, view }) => {
    const l = listing(url);
    sendPage(res, pages.browse(view, { kind, ...l, ...db.browse(kind, l.text, l.sort, l.page) }));
  };

  /** The list for the editor. */
  function apiItems({ res, url }) {
    const kind = url.searchParams.get("kind");
    if (kind !== "sound" && kind !== "theme") throw new HttpError(400, "kind must be sound or theme.");
    const l = listing(url);
    const { items, more } = db.browse(kind, l.text, l.sort, l.page);
    sendJson(res, {
      items: items.map((i) => ({
        id: i.id, kind: i.kind, title: i.title, author: i.author, description: i.description, licence: i.licence,
        size: i.size, sha256: i.sha256, duration_ms: i.duration_ms, downloads: i.downloads, created: i.created,
      })),
      page: l.page,
      more,
    });
  }

  function item({ res, url, view }, id) {
    sendPage(res, pages.itemPage(view, visibleItem(view, id), { reported: url.searchParams.get("reported") === "1" }));
  }

  /** Conditional requests: true if the browser's copy is still good. */
  function unchanged(req, res, tag) {
    if (req.headers["if-none-match"] !== tag) return false;
    res.writeHead(304, { etag: tag, "cache-control": "no-cache" });
    res.end();
    return true;
  }

  async function file({ req, res, url, view, key }, id) {
    const it = visibleItem(view, id);
    need(limit.downloads.take(key));
    const tag = `"${it.sha256.slice(0, 32)}"`;
    const download = url.searchParams.get("download") === "1" || it.kind === "theme";
    if (unchanged(req, res, tag)) return;
    const size = (await stat(fileOf(it)).catch(() => null))?.size;
    if (size === undefined) throw new HttpError(404, "There is nothing here. It may have been deleted.");
    const headers = {
      "content-type": it.kind === "sound" ? "audio/mpeg" : "application/octet-stream",
      "content-disposition": `${download ? "attachment" : "inline"}; filename="${fileName(it.title, it.kind === "sound" ? "mp3" : "toml")}"`,
      "content-security-policy": FILE_CSP,
      "cache-control": "no-cache",
      "accept-ranges": "bytes",
      etag: tag,
    };
    let [from, to, status] = [0, size - 1, 200];
    // One plain range (audio players seek with it); anything else gets it all.
    const range = /^bytes=(\d{0,12})-(\d{0,12})$/.exec(req.headers.range ?? "");
    if (range && (range[1] || range[2])) {
      if (range[1]) [from, to] = [Number(range[1]), Math.min(range[2] ? Number(range[2]) : to, to)];
      else from = Math.max(0, size - Number(range[2]));
      if (from > to) {
        res.writeHead(416, { "content-range": `bytes */${size}`, "content-length": 0 });
        return void res.end();
      }
      status = 206;
      headers["content-range"] = `bytes ${from}-${to}/${size}`;
    }
    res.writeHead(status, { ...headers, "content-length": to - from + 1 });
    if (req.method === "HEAD") return void res.end();
    if (status === 200 && url.searchParams.get("download") === "1" && countOnce.take(`${key} ${id}`)) db.countDownload(id);
    const stream = createReadStream(fileOf(it), { start: from, end: to });
    stream.on("error", () => res.destroy());
    res.on("close", () => stream.destroy());
    stream.pipe(res);
  }

  async function preview({ req, res, view }, id) {
    const it = visibleItem(view, id);
    if (it.kind !== "theme") throw new HttpError(404, "There is nothing here.");
    const tag = `"p1-${it.sha256.slice(0, 32)}"`;
    if (unchanged(req, res, tag)) return;
    const svg = previewSvg(parseTheme(await readFile(fileOf(it))));
    send(res, 200, svg, { "content-type": "image/svg+xml", "content-security-policy": FILE_CSP, "cache-control": "no-cache", etag: tag });
  }

  function staticFile({ req, res, url }) {
    const f = statics.get(url.pathname);
    if (!f) throw new HttpError(404, "There is nothing here.");
    if (unchanged(req, res, f.tag)) return;
    res.writeHead(200, { "content-type": f.type, "content-length": f.data.length, etag: f.tag, "cache-control": "public, max-age=3600" });
    res.end(req.method === "HEAD" ? undefined : f.data);
  }

  // ---------------------------------------------------------------- accounts

  function startSignIn({ res, key }) {
    need(limit.signIn.take(key));
    const state = newId(32);
    go(res, signIn.signInUrl(state), { "set-cookie": setCookie("state", state, 600) });
  }

  async function finishSignIn({ req, res, url, key }) {
    need(limit.signIn.take(key));
    const expected = cookies(req).get(`${prefix}state`);
    const forget = setCookie("state", "", 0);
    if (url.searchParams.has("error")) return go(res, "/sign-in", { "set-cookie": forget });
    const code = url.searchParams.get("code") ?? "";
    if (!expected || !sameSecret(url.searchParams.get("state"), expected) || !/^[\w-]{1,200}$/.test(code))
      throw new HttpError(400, "The sign-in has expired. Start again.", { "set-cookie": forget });
    const account = await signIn.account(code);
    if (db.isBanned(account.id)) throw new HttpError(403, "This Discord account is banned from this site.", { "set-cookie": forget });
    const token = newId(32);
    db.signIn(account.id, account.name, sha256(token), newId(24), now());
    go(res, "/account", { "set-cookie": [forget, setCookie("session", token, SESSION_DAYS * 86400)] });
  }

  async function signOut(ctx) {
    const fields = await readChange(ctx);
    if (fields.get("everywhere") === "1") db.signOutEverywhere(ctx.view.me.id);
    else db.signOut(ctx.view.me.session);
    go(ctx.res, "/", { "set-cookie": setCookie("session", "", 0) });
  }

  const allowance = (view) => (view.me.trusted || view.isAdmin ? config.trustedAccountStorage : config.accountStorage);

  function account({ res, view }) {
    if (!view.me) return go(res, "/sign-in");
    const { me } = view;
    sendPage(res, pages.accountPage(view, { items: db.itemsOf(me.id), usage: db.usage(me.id), allowed: allowance(view) }));
  }

  async function deleteAccount(ctx) {
    const fields = await readChange(ctx);
    if (fields.get("confirm") !== "DELETE") throw new HttpError(400, "Type DELETE in capitals to confirm.");
    const items = db.itemsOf(ctx.view.me.id);
    db.deleteUser(ctx.view.me.id);
    await removeFiles(items);
    go(ctx.res, "/", { "set-cookie": setCookie("session", "", 0) });
  }

  // ---------------------------------------------------------------- uploads

  /** Whether `bytes` more fit in the account's and the site's storage. */
  function checkSpace(view, bytes) {
    const used = db.usage(view.me.id);
    if (used.bytes + bytes > allowance(view) || used.items >= config.accountItems)
      throw new HttpError(413, `Your account is full (${fileSize(allowance(view))}, ${config.accountItems} uploads). Delete something first.`);
    if (db.totalUsage().bytes + bytes > config.totalStorage) throw new HttpError(507, "The site is full at the moment. Please try again later.");
  }
  const locked = (view) => db.uploadsLocked() && !view.isAdmin;

  async function upload(ctx) {
    const { req, res, view, key } = ctx;
    const { me } = view;
    if (!me) throw new HttpError(401, "You are signed out. Sign in and try again.");
    if (locked(view)) throw new HttpError(403, "Uploads are paused at the moment. Please come back later.");
    checkSpace(view, 1);
    if (uploading.has(me.id)) throw new HttpError(429, "Your last upload is still being checked.");
    if (uploading.size >= 12) throw new HttpError(503, "The site is busy with other uploads. Try again in a minute.");
    need(limit.uploadsByAccount.take(me.id) && limit.uploadsByAddress.take(key));
    uploading.add(me.id);
    const temp = [];
    const fields = new Map();
    try {
      const max = me.trusted || view.isAdmin ? config.maxTrustedUpload : config.maxUpload;
      const tooLarge = `The file is too large. The limit is ${fileSize(max)}.`;
      const form = parseUpload(await readBody(req, max + 64 * 1024, tooLarge), req.headers["content-type"]);
      for (const [k, v] of form.fields) fields.set(k, v);
      checkToken(view, fields);
      const { file: data } = form;
      if (!data?.length) throw new Refused("Choose a file first.");
      if (data.length > max) throw new HttpError(413, tooLarge);
      const kind = fields.get("kind");
      if (kind !== "sound" && kind !== "theme") throw new Refused("Say whether it is a sound or a theme.");
      const title = cleanText(fields.get("title") ?? "");
      const description = cleanText(fields.get("description") ?? "");
      const licence = fields.get("licence");
      if (!title || length(title) > 60) throw new Refused("Give it a title of 1 to 60 characters.");
      if (length(description) > 280) throw new Refused("The description can have up to 280 characters.");
      if (!Object.hasOwn(pages.LICENCES, licence ?? "")) throw new Refused("Choose a licence.");
      if (fields.get("agree") !== "yes") throw new Refused("Confirm that you may share this.");

      const added = { id: newId(8), kind, userId: me.id, title, description, licence, now: now() };
      const made = path.join(tempDir, `${added.id}.out`);
      temp.push(made);
      if (kind === "theme") {
        let theme;
        try {
          theme = parseTheme(data);
        } catch (e) {
          throw new Refused(e.message);
        }
        // The theme is called what its page is called.
        theme.name = cleanTo(title, 48);
        const text = writeTheme(theme);
        await writeFile(made, text, { flag: "wx" });
        added.size = Buffer.byteLength(text);
      } else {
        const format = sniffSound(data);
        if (!format) throw new Refused("This is not a WAV, FLAC, MP3 or Ogg file.");
        const raw = path.join(tempDir, `${added.id}.in`);
        temp.push(raw);
        await writeFile(raw, data, { flag: "wx" });
        Object.assign(added, await converting.run(() => convertSound(config, format, raw, made)));
      }
      added.sha256 = sha256(await readFile(made));
      // Converting takes a while: check again, with the size it really has.
      const fresh = viewer(req);
      if (!fresh.me) throw new HttpError(401, "You are signed out. Sign in and try again.");
      if (locked(fresh)) throw new HttpError(403, "Uploads are paused at the moment. Please come back later.");
      const final = fileOf(added);
      await rename(made, final);
      try {
        db.transaction(() => {
          checkSpace(fresh, added.size);
          if (!db.user(me.id) || db.isBanned(me.discord_id)) throw new HttpError(401, "You are signed out. Sign in and try again.");
          if (db.hashExists(added.sha256)) throw new Refused("This is already on the site.");
          db.addItem(added);
        });
      } catch (e) {
        await rm(final, { force: true });
        throw e;
      }
      go(res, `/item/${added.id}`);
    } catch (e) {
      if (!(e instanceof Refused)) throw e;
      const again = { locked: false, error: e.message, kind: fields.get("kind"), licence: fields.get("licence") };
      again.title = cleanTo(fields.get("title") ?? "", 60);
      again.description = cleanTo(fields.get("description") ?? "", 280);
      sendPage(res, pages.uploadPage(view, again), 422);
    } finally {
      uploading.delete(me.id);
      await Promise.all(temp.map((f) => rm(f, { force: true })));
    }
  }

  async function deleteItem(ctx, id) {
    await readChange(ctx);
    const it = visibleItem(ctx.view, id);
    if (it.user_id !== ctx.view.me.id) throw new HttpError(403, "This is not yours.");
    db.deleteItem(id);
    await removeFiles([it]);
    go(ctx.res, "/account");
  }

  async function report(ctx, id) {
    const fields = await readChange(ctx);
    const it = visibleItem(ctx.view, id);
    if (it.user_id === ctx.view.me.id) throw new HttpError(403, "This is your own upload.");
    need(limit.reports.take(ctx.view.me.id));
    const reason = fields.get("reason") ?? "";
    if (!Object.hasOwn(pages.REASONS, reason)) throw new HttpError(400, "Choose a reason.");
    db.report(id, ctx.view.me.id, reason, cleanTo(fields.get("note") ?? "", 500), config.autoHideReports, now());
    // The same answer for a second report, and when this one hid it.
    if (db.item(id).hidden) return sendPage(ctx.res, pages.donePage(ctx.view, "Thank you, your report was sent."));
    go(ctx.res, `/item/${id}?reported=1`);
  }

  // ---------------------------------------------------------------- admin

  /** Admin pages do not exist for anyone else. */
  const forAdmin = (work) => (ctx, ...rest) => {
    if (!ctx.view.isAdmin) throw new HttpError(404, "There is nothing here.");
    return work(ctx, ...rest);
  };

  function admin({ res, url, view }) {
    const query = cleanTo((url.searchParams.get("user") ?? "").slice(0, 400), 60);
    sendPage(res, pages.adminPage(view, {
      reports: db.openReports(), hidden: db.hiddenItems(), users: db.findUsers(query), query, bans: db.bans(),
      locked: db.uploadsLocked(), total: db.totalUsage(), log: db.logEntries(),
    }));
  }

  const ADMIN = {
    lock(f) {
      const on = f.get("on") === "1";
      db.setUploadsLocked(on);
      return [on ? "locked uploads" : "allowed uploads", ""];
    },
    clear(f) {
      const it = theItem(f);
      db.resolveReports(it.id);
      db.setHidden(it.id, false);
      return ["kept", `"${it.title}" (${it.id})`];
    },
    async delete(f) {
      const it = theItem(f);
      db.deleteItem(it.id);
      await removeFiles([it]);
      return ["deleted", `"${it.title}" (${it.id}) by ${it.author_discord}`];
    },
    trust(f) {
      const user = theUser(f);
      const on = f.get("on") === "1";
      db.setTrusted(user.id, on);
      return [on ? "trusted" : "stopped trusting", `${user.name} (${user.discord_id})`];
    },
    async ban(f) {
      const user = theUser(f);
      if (user.discord_id === config.adminId) throw new HttpError(400, "You cannot ban yourself.");
      const items = db.itemsOf(user.id);
      db.transaction(() => {
        db.ban(user.discord_id, now());
        db.setTrusted(user.id, false);
        db.signOutEverywhere(user.id);
        for (const i of items) db.deleteItem(i.id);
      });
      await removeFiles(items);
      return ["banned", `${user.name} (${user.discord_id})`];
    },
    unban(f) {
      const id = f.get("discord") ?? "";
      if (!db.unban(id)) throw new HttpError(404, "There is no such ban.");
      return ["lifted the ban of", id];
    },
  };
  const theItem = (f) => {
    const it = db.item(f.get("item") ?? "");
    if (!it) throw new HttpError(404, "It is already gone.");
    return it;
  };
  const theUser = (f) => {
    const user = /^\d{1,15}$/.test(f.get("user") ?? "") ? db.user(Number(f.get("user"))) : undefined;
    if (!user) throw new HttpError(404, "There is no such account.");
    return user;
  };
  async function adminAction(ctx, name) {
    if (!Object.hasOwn(ADMIN, name)) throw new HttpError(404, "There is nothing here.");
    const [action, target] = await ADMIN[name](await readChange(ctx));
    db.log(action, target, now());
    go(ctx.res, "/admin");
  }

  // ---------------------------------------------------------------- routes

  const plain = (make) => ({ res, view }) => sendPage(res, make(view));
  const GET = [
    [/^\/$/, browse("sound"), "page"],
    [/^\/themes$/, browse("theme"), "page"],
    [/^\/item\/(\w+)$/, item, "page"],
    [/^\/file\/(\w+)$/, file],
    [/^\/preview\/(\w+)\.svg$/, preview],
    [/^\/static\//, staticFile],
    [/^\/api\/v1\/items$/, apiItems, "page"],
    [/^\/upload$/, ({ res, view }) => sendPage(res, pages.uploadPage(view, { locked: locked(view) })), "page"],
    [/^\/account$/, account, "page"],
    [/^\/sign-in$/, plain(pages.signInPage), "page"],
    [/^\/auth\/start$/, startSignIn],
    [/^\/auth\/callback$/, finishSignIn],
    [/^\/rules$/, plain(pages.rulesPage), "page"],
    [/^\/takedown$/, plain(pages.takedownPage), "page"],
    [/^\/privacy$/, plain(pages.privacyPage), "page"],
    [/^\/admin$/, forAdmin(admin)],
    [/^\/robots\.txt$/, ({ res }) => send(res, 200, "User-agent: *\nDisallow: /file/\nDisallow: /api/\nDisallow: /auth/\n", { "content-type": "text/plain" })],
  ];
  const POST = [
    [/^\/upload$/, upload],
    [/^\/sign-out$/, signOut],
    [/^\/account\/delete$/, deleteAccount],
    [/^\/item\/(\w+)\/delete$/, deleteItem],
    [/^\/item\/(\w+)\/report$/, report],
    [/^\/admin\/(\w+)$/, forAdmin(adminAction)],
  ];

  async function handle(req, res) {
    res.setHeader("x-content-type-options", "nosniff");
    res.setHeader("referrer-policy", "same-origin");
    res.setHeader("x-frame-options", "DENY");
    res.setHeader("cross-origin-opener-policy", "same-origin");
    res.setHeader("cross-origin-resource-policy", "same-origin");
    res.setHeader("permissions-policy", "camera=(), geolocation=(), microphone=(), interest-cohort=()");
    if (config.secureCookies) res.setHeader("strict-transport-security", "max-age=31536000");

    let url;
    let view = { me: null, csrf: "", isAdmin: false, config };
    try {
      // The container's own health check: no database, no limits, no view.
      if (req.url === "/healthz") return send(res, 200, "ok\n", { "content-type": "text/plain" });
      const forwarded = req.headers["x-forwarded-for"];
      const address = clientAddress(req.socket.remoteAddress, forwarded, trusted);
      const key = addressKey(address);
      if (forwarded && !warnedAboutProxy && !trusted.check(...peer(req))) {
        warnedAboutProxy = true;
        log.warn(`A request with X-Forwarded-For came from ${peer(req)[0]}, which is not in TRUSTED_PROXIES. If that is your proxy, add it: until then all visitors count as one.`);
      }
      need(limit.all.take(key));
      try {
        url = new URL(`${config.origin}${req.url.startsWith("/") ? req.url : "/"}`);
      } catch {
        throw new HttpError(400, "This address cannot be read.");
      }
      const post = req.method === "POST";
      if (!post && req.method !== "GET" && req.method !== "HEAD") throw new HttpError(405, "This is not possible here.", { allow: "GET, HEAD, POST" });
      if (post) checkOrigin(req);
      for (const [pattern, work, cost] of post ? POST : GET) {
        const m = pattern.exec(url.pathname);
        if (!m) continue;
        if (cost) need(limit.pages.take(key));
        view = viewer(req);
        return await work({ req, res, url, view, key }, ...m.slice(1));
      }
      throw new HttpError(404, "There is nothing at this address.");
    } catch (e) {
      const known = e instanceof HttpError;
      if (!known && !req.destroyed) log.error(`${req.method} ${url?.pathname ?? "?"}:`, e);
      if (res.headersSent) return void res.destroy();
      const [status, message] = known ? [e.status, e.message] : [500, "Something went wrong on the site. It was written down and will be looked at."];
      // The rest of a refused upload is read and dropped, or the browser would
      // show a broken connection instead of the reason. Not without an end, though.
      const rest = Number(req.headers["content-length"] ?? (req.headers["transfer-encoding"] ? Infinity : 0));
      const headers = { ...(e.headers ?? {}), ...(rest > 64 * 1024 * 1024 && !req.complete ? { connection: "close" } : {}) };
      if (url?.pathname.startsWith("/api/")) {
        for (const [k, v] of Object.entries(headers)) res.setHeader(k, v);
        return sendJson(res, { error: message }, status);
      }
      sendPage(res, pages.errorPage(view, status, message), status, headers);
    }
  }
  const peer = (req) => {
    const a = (req.socket.remoteAddress ?? "").replace(/^::ffff:(?=\d+\.)/i, "") || "0.0.0.0";
    return [a, a.includes(":") ? "ipv6" : "ipv4"];
  };

  const server = createServer(
    { maxHeaderSize: 16 * 1024, headersTimeout: 15_000, requestTimeout: 300_000, keepAliveTimeout: 65_000 },
    (req, res) => void handle(req, res),
  );
  server.maxConnections = 1000;
  const sweep = setInterval(() => [...Object.values(limit), countOnce].forEach((l) => l.sweep()), 600_000);
  sweep.unref();

  return {
    server,
    db,
    async close() {
      clearInterval(sweep);
      server.closeIdleConnections();
      await new Promise((done) => {
        server.close(done);
        setTimeout(() => server.closeAllConnections(), 5000).unref();
      });
      db.close();
    },
  };
}
