// The site on your own computer, with a stand-in for Discord and some samples:
//
//   node dev/dev.mjs        then open http://localhost:8787
//
// It listens on 127.0.0.1 only and keeps its files in a new temporary folder,
// unless DEV_DATA_DIR names one. This file is not in the Docker image.

import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { createApp } from "../src/app.mjs";
import { limits } from "../src/config.mjs";
import { Client } from "./client.mjs";
import { fakeDiscord } from "./fake-discord.mjs";
import { noise, sweep, theme, tone } from "./samples.mjs";

const port = Number(process.env.DEV_PORT ?? 8787);
const discord = { clientId: "100000000000000000", clientSecret: "stand-in" };
const people = new Map([
  ["200000000000000001", "Admin"],
  ["200000000000000002", "Robin"],
  ["200000000000000003", "Sam"],
]);
const fake = await fakeDiscord({ people, ...discord });
const config = {
  origin: `http://localhost:${port}`,
  secureCookies: false,
  dataDir: process.env.DEV_DATA_DIR ?? mkdtempSync(path.join(tmpdir(), "void-community-")),
  discord,
  adminId: "200000000000000001",
  contact: "takedown@example.com",
  operator: "The person running this site",
  trustedProxies: [],
  ffmpeg: process.env.FFMPEG || "ffmpeg",
  ffprobe: process.env.FFPROBE || "ffprobe",
  ...limits(),
};
const app = createApp(config, { discordBase: fake.base });
await new Promise((done) => app.server.listen(port, "127.0.0.1", done));

if (!app.db.totalUsage().items) {
  const robin = new Client(config.origin);
  await robin.signIn("200000000000000002");
  const sam = new Client(config.origin);
  await sam.signIn("200000000000000003");
  const by = "cc-by";
  await robin.add(noise(0.6), { title: "Whoosh, soft", description: "A short breath of noise for cuts." });
  await robin.add(sweep(200, 1400), { title: "Rise", licence: by });
  await robin.add(sweep(1200, 90, 0.5), { title: "Drop" });
  await sam.add(tone(880, 0.35), { title: "Pop, high" });
  await sam.add(tone(220, 0.8), { title: "Thud, low", description: "Under a zoom or a shake." });
  const t = (title, ...rest) => sam.add(theme(title, ...rest), { kind: "theme", title, licence: by });
  await t("Deep Sea", "#4fd1c5", "#04101a", "#0a1b29", '[clip]\nvideo = "#5aa9e6"\naudio = "#4fd1a0"\n');
  await t("Ember", "#ff9e64", "#140c0a", "#1f1310", '[clip]\nvideo = "#e0885a"\naudio = "#d9b36c"\n');
  await t("Moss", "#a3d977", "#0d120b", "#151d12", '[clip]\nvideo = "#7fb069"\naudio = "#c9d67a"\n');
}
console.log(`${config.origin}  (files in ${config.dataDir})`);
