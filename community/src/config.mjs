// Settings, all from environment variables (.env.example lists them).
// A missing or wrong value stops the server at start: it never guesses.

import path from "node:path";

const MB = 1024 * 1024;

/** Reads and checks the settings. Throws with every problem found, in plain words. */
export function readConfig(env) {
  const problems = [];
  const text = (key, fallback) => {
    const v = (env[key] ?? "").trim();
    if (v) return v;
    if (fallback === undefined) problems.push(`${key} is not set`);
    return fallback;
  };
  const number = (key, fallback, min, max) => {
    const raw = (env[key] ?? "").trim();
    if (!raw) return fallback;
    const n = Number(raw);
    if (!/^\d+$/.test(raw) || n < min || n > max) problems.push(`${key} must be a whole number from ${min} to ${max}`);
    return n;
  };

  let publicUrl;
  try {
    publicUrl = new URL(text("PUBLIC_URL", "invalid"));
  } catch {
    problems.push("PUBLIC_URL must be the site's address, such as https://void-community.example.com");
  }
  if (publicUrl) {
    if (publicUrl.protocol !== "https:") problems.push("PUBLIC_URL must start with https://");
    if (publicUrl.pathname !== "/" || publicUrl.search || publicUrl.hash || publicUrl.username)
      problems.push("PUBLIC_URL must be only a scheme and a host name");
  }
  const clientId = text("DISCORD_CLIENT_ID");
  if (clientId && !/^\d{15,22}$/.test(clientId)) problems.push("DISCORD_CLIENT_ID must be the application's number");
  const adminId = text("ADMIN_DISCORD_ID");
  if (adminId && !/^\d{15,22}$/.test(adminId)) problems.push("ADMIN_DISCORD_ID must be your Discord user ID (a number)");
  const trustedProxies = (env.TRUSTED_PROXIES ?? "").split(/[\s,]+/).filter(Boolean);
  try {
    proxyList(trustedProxies);
  } catch (e) {
    problems.push(`TRUSTED_PROXIES: ${e.message}`);
  }

  const config = {
    origin: publicUrl?.origin,
    secureCookies: true,
    host: text("LISTEN_HOST", "0.0.0.0"),
    port: number("PORT", 8080, 1, 65535),
    dataDir: path.resolve(text("DATA_DIR", "/data")),
    discord: { clientId, clientSecret: text("DISCORD_CLIENT_SECRET") },
    adminId,
    contact: text("TAKEDOWN_CONTACT"),
    operator: text("OPERATOR_NAME"),
    trustedProxies,
    ffmpeg: text("FFMPEG", "ffmpeg"),
    ffprobe: text("FFPROBE", "ffprobe"),
    ...limits({
      accountMb: number("ACCOUNT_STORAGE_MB", 200, 1, 1_000_000),
      trustedAccountMb: number("TRUSTED_ACCOUNT_STORAGE_MB", 1000, 1, 1_000_000),
      totalMb: number("TOTAL_STORAGE_MB", 20_000, 1, 10_000_000),
      autoHide: number("AUTO_HIDE_REPORTS", 3, 2, 1000),
    }),
  };
  if (problems.length) throw new Error(`The settings are not complete:\n- ${problems.join("\n- ")}`);
  return config;
}

/** The limits; the upload sizes are part of the site's promise and fixed here. */
export function limits({ accountMb = 200, trustedAccountMb = 1000, totalMb = 20_000, autoHide = 3 } = {}) {
  return {
    maxUpload: 10 * MB,
    maxTrustedUpload: 25 * MB,
    accountStorage: accountMb * MB,
    trustedAccountStorage: trustedAccountMb * MB,
    totalStorage: totalMb * MB,
    accountItems: 500,
    autoHideReports: autoHide,
    maxSoundSeconds: 600,
    /** Seconds one conversion may take, on the clock and of CPU time. */
    convertSeconds: 40,
    convertAtOnce: 2,
    convertWaiting: 8,
  };
}

import { BlockList, isIP } from "node:net";

/** The proxies whose forwarded addresses are believed. */
export function proxyList(entries) {
  const list = new BlockList();
  for (const entry of entries) {
    const [address, bits, extra] = entry.split("/");
    const version = isIP(address);
    const max = version === 6 ? 128 : 32;
    const n = bits === undefined ? max : Number(bits);
    if (!version || extra !== undefined || (bits !== undefined && !/^\d+$/.test(bits)) || n > max)
      throw new Error(`"${entry}" is not an address or a range such as 172.18.0.0/16`);
    // Trusting everyone would let anybody choose their address.
    if (n === 0) throw new Error(`"${entry}" would trust every address`);
    list.addSubnet(address, n, version === 6 ? "ipv6" : "ipv4");
  }
  return list;
}
