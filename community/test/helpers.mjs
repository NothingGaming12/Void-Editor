import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { createApp } from "../src/app.mjs";
import { limits } from "../src/config.mjs";
import { Client } from "../dev/client.mjs";
import { fakeDiscord } from "../dev/fake-discord.mjs";

export const ADMIN = "200000000000000001";
export const person = (n) => `3000000000000000${String(n).padStart(2, "0")}`;
export const hasFfmpeg = spawnSync(process.env.FFMPEG || "ffmpeg", ["-version"]).status === 0;

/** The site on a free port, with a stand-in for Discord. */
export async function site(changes = {}) {
  const discord = { clientId: "100000000000000000", clientSecret: "test" };
  const people = new Map([[ADMIN, "Admin"], ...Array.from({ length: 30 }, (_, i) => [person(i), `Person ${i}`])]);
  const fake = await fakeDiscord({ people, ...discord });
  const dataDir = mkdtempSync(path.join(tmpdir(), "void-community-test-"));
  const clock = { offset: 0 };
  const errors = [];
  const config = {
    origin: "http://localhost",
    secureCookies: false,
    dataDir,
    discord,
    adminId: ADMIN,
    contact: "takedown@example.com",
    operator: "Test",
    trustedProxies: ["127.0.0.1", "::1"],
    ffmpeg: process.env.FFMPEG || "ffmpeg",
    ffprobe: process.env.FFPROBE || "ffprobe",
    ...limits(),
    ...changes,
  };
  const log = { warn() {}, error: (...a) => errors.push(a) };
  // The port is known only once it listens; the origin has to match it.
  const { createServer } = await import("node:net");
  const port = await new Promise((done) => {
    const s = createServer().listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => done(port));
    });
  });
  config.origin = `http://127.0.0.1:${port}`;
  const app = createApp(config, { discordBase: fake.base, now: () => Date.now() + clock.offset, log });
  await new Promise((done) => app.server.listen(port, "127.0.0.1", done));
  let visitors = 0;
  return {
    app, config, people, fake, dataDir, errors, clock,
    /** A visitor from an address of their own. */
    visitor: (address = `203.0.113.${++visitors}`) => new Client(config.origin, { "x-forwarded-for": address }),
    async member(n) {
      const c = this.visitor();
      await c.signIn(n === "admin" ? ADMIN : person(n));
      return c;
    },
    async close() {
      app.server.closeAllConnections();
      await app.close();
      await fake.close();
      rmSync(dataDir, { recursive: true, force: true });
    },
  };
}

/** What the page tells the person: the error of a form or an error page. */
export async function message(res) {
  const text = await res.text();
  return /(?:role="alert"|class="lead")>([^<]*)/.exec(text)?.[1] ?? text.slice(0, 200);
}
