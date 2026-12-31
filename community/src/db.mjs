// The database: SQLite in one file. Every value goes in as a parameter; no
// statement is ever put together from input.

import { DatabaseSync } from "node:sqlite";

const SCHEMA = `
CREATE TABLE IF NOT EXISTS users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  discord_id TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  trusted INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL
) STRICT;
-- Kept apart from users, so deleting an account does not lift its ban.
CREATE TABLE IF NOT EXISTS bans (discord_id TEXT PRIMARY KEY, at INTEGER NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS sessions (
  hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  csrf TEXT NOT NULL,
  expires INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS items (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('sound', 'theme')),
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  title TEXT NOT NULL,
  description TEXT NOT NULL,
  licence TEXT NOT NULL,
  size INTEGER NOT NULL,
  sha256 TEXT NOT NULL,
  duration_ms INTEGER,
  hidden INTEGER NOT NULL DEFAULT 0,
  downloads INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS items_by_kind ON items (kind, hidden, created);
CREATE INDEX IF NOT EXISTS items_by_user ON items (user_id);
CREATE UNIQUE INDEX IF NOT EXISTS items_by_hash ON items (sha256);
CREATE TABLE IF NOT EXISTS reports (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  reason TEXT NOT NULL,
  note TEXT NOT NULL,
  created INTEGER NOT NULL,
  resolved INTEGER NOT NULL DEFAULT 0,
  UNIQUE (item_id, user_id)
) STRICT;
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS admin_log (at INTEGER NOT NULL, action TEXT NOT NULL, target TEXT NOT NULL) STRICT;
`;

export const PAGE = 24;
export const SESSION_DAYS = 14;
const DAY = 86_400_000;

export function openDatabase(file) {
  const db = new DatabaseSync(file, { enableForeignKeyConstraints: true });
  db.exec("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA secure_delete = ON; PRAGMA trusted_schema = OFF;");
  db.exec(SCHEMA);
  const cache = new Map();
  const q = (sql) => {
    if (!cache.has(sql)) cache.set(sql, db.prepare(sql));
    return cache.get(sql);
  };
  const get = (sql, ...v) => q(sql).get(...v);
  const all = (sql, ...v) => q(sql).all(...v);
  const run = (sql, ...v) => Number(q(sql).run(...v).changes);

  const ITEM = `SELECT items.*, users.name AS author, users.discord_id AS author_discord FROM items JOIN users ON users.id = items.user_id`;

  /** Everything `work` does, or nothing. It must not wait for anything. */
  const transaction = (work) => {
    db.exec("BEGIN IMMEDIATE");
    try {
      const out = work();
      db.exec("COMMIT");
      return out;
    } catch (e) {
      db.exec("ROLLBACK");
      throw e;
    }
  };

  return {
    close: () => db.close(),
    transaction,

    // ---- accounts and sessions
    signIn(discordId, name, hash, csrf, now) {
      return transaction(() => {
        run(
          `INSERT INTO users (discord_id, name, created) VALUES (?, ?, ?)
           ON CONFLICT (discord_id) DO UPDATE SET name = excluded.name`,
          discordId, name, now,
        );
        const user = get("SELECT * FROM users WHERE discord_id = ?", discordId);
        run("DELETE FROM sessions WHERE expires < ?", now);
        // The ten newest sessions stay.
        run(
          "DELETE FROM sessions WHERE user_id = ? AND hash NOT IN (SELECT hash FROM sessions WHERE user_id = ? ORDER BY expires DESC LIMIT 9)",
          user.id, user.id,
        );
        run("INSERT INTO sessions VALUES (?, ?, ?, ?)", hash, user.id, csrf, now + SESSION_DAYS * DAY);
        return user;
      });
    },
    session: (hash, now) =>
      get(
        `SELECT users.*, sessions.csrf, sessions.hash AS session FROM sessions JOIN users ON users.id = sessions.user_id
         WHERE sessions.hash = ? AND sessions.expires > ?`,
        hash, now,
      ),
    signOut: (hash) => run("DELETE FROM sessions WHERE hash = ?", hash),
    signOutEverywhere: (userId) => run("DELETE FROM sessions WHERE user_id = ?", userId),
    user: (id) => get("SELECT * FROM users WHERE id = ?", id),
    findUsers: (text) =>
      all(
        `SELECT users.*, (SELECT count(*) FROM items WHERE user_id = users.id) AS items,
           (SELECT coalesce(sum(size), 0) FROM items WHERE user_id = users.id) AS used,
           EXISTS (SELECT 1 FROM bans WHERE bans.discord_id = users.discord_id) AS banned
         FROM users WHERE name LIKE ? ESCAPE '\\' OR discord_id = ? ORDER BY users.id DESC LIMIT 50`,
        like(text), text,
      ),
    deleteUser: (id) => run("DELETE FROM users WHERE id = ?", id),
    setTrusted: (id, on) => run("UPDATE users SET trusted = ? WHERE id = ?", on ? 1 : 0, id),
    isBanned: (discordId) => !!get("SELECT 1 AS x FROM bans WHERE discord_id = ?", discordId),
    ban: (discordId, now) => run("INSERT OR IGNORE INTO bans VALUES (?, ?)", discordId, now),
    unban: (discordId) => run("DELETE FROM bans WHERE discord_id = ?", discordId),
    bans: () =>
      all("SELECT bans.discord_id, bans.at, users.name FROM bans LEFT JOIN users USING (discord_id) ORDER BY at DESC LIMIT 200"),

    // ---- sounds and themes
    item: (id) => get(`${ITEM} WHERE items.id = ?`, id),
    itemsOf: (userId) => all(`${ITEM} WHERE items.user_id = ? ORDER BY items.created DESC`, userId),
    browse(kind, text, sort, page) {
      const where = `WHERE items.kind = ? AND items.hidden = 0
        AND (? = '' OR items.title LIKE ? ESCAPE '\\' OR items.description LIKE ? ESCAPE '\\' OR users.name LIKE ? ESCAPE '\\')`;
      const order = sort === "popular" ? "items.downloads DESC, items.created DESC, items.id" : "items.created DESC, items.id";
      const l = like(text);
      const rows = all(`${ITEM} ${where} ORDER BY ${order} LIMIT ? OFFSET ?`, kind, text, l, l, l, PAGE + 1, (page - 1) * PAGE);
      return { items: rows.slice(0, PAGE), more: rows.length > PAGE };
    },
    usage: (userId) => get("SELECT coalesce(sum(size), 0) AS bytes, count(*) AS items FROM items WHERE user_id = ?", userId),
    totalUsage: () => get("SELECT coalesce(sum(size), 0) AS bytes, count(*) AS items FROM items"),
    hashExists: (sha) => !!get("SELECT 1 AS x FROM items WHERE sha256 = ?", sha),
    addItem: (i) =>
      run(
        `INSERT INTO items (id, kind, user_id, title, description, licence, size, sha256, duration_ms, created)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        i.id, i.kind, i.userId, i.title, i.description, i.licence, i.size, i.sha256, i.ms ?? null, i.now,
      ),
    deleteItem: (id) => run("DELETE FROM items WHERE id = ?", id),
    setHidden: (id, on) => run("UPDATE items SET hidden = ? WHERE id = ?", on ? 1 : 0, id),
    countDownload: (id) => run("UPDATE items SET downloads = downloads + 1 WHERE id = ?", id),
    itemIds: () => all("SELECT id, kind FROM items"),

    // ---- reports
    /** Adds a report; hides the item at `threshold` open ones. False if this account already reported it. */
    report(itemId, userId, reason, note, threshold, now) {
      return transaction(() => {
        const added = run(
          "INSERT OR IGNORE INTO reports (item_id, user_id, reason, note, created) VALUES (?, ?, ?, ?, ?)",
          itemId, userId, reason, note, now,
        );
        const open = get("SELECT count(*) AS n FROM reports WHERE item_id = ? AND resolved = 0", itemId).n;
        if (added && open >= threshold) run("UPDATE items SET hidden = 1 WHERE id = ?", itemId);
        return added > 0;
      });
    },
    openReports: () =>
      all(
        `SELECT reports.*, items.title, items.kind, items.hidden, items.user_id AS author_id, author.name AS author, reporter.name AS reporter
         FROM reports JOIN items ON items.id = reports.item_id JOIN users AS author ON author.id = items.user_id
         JOIN users AS reporter ON reporter.id = reports.user_id
         WHERE reports.resolved = 0 ORDER BY reports.item_id, reports.created LIMIT 200`,
      ),
    resolveReports: (itemId) => run("UPDATE reports SET resolved = 1 WHERE item_id = ?", itemId),
    hiddenItems: () => all(`${ITEM} WHERE items.hidden = 1 ORDER BY items.created DESC LIMIT 200`),

    // ---- the admin's switches and log
    uploadsLocked: () => get("SELECT value FROM settings WHERE key = 'uploads_locked'")?.value === "1",
    setUploadsLocked: (on) => run("INSERT OR REPLACE INTO settings VALUES ('uploads_locked', ?)", on ? "1" : "0"),
    log: (action, target, now) => run("INSERT INTO admin_log VALUES (?, ?, ?)", now, action, String(target)),
    logEntries: () => all("SELECT * FROM admin_log ORDER BY at DESC, rowid DESC LIMIT 50"),
  };
}

/** `text` anywhere, with LIKE's own wildcards taken literally. */
const like = (text) => `%${text.replace(/[\\%_]/g, "\\$&")}%`;
