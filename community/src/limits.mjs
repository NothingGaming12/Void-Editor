// Rate limits, in memory only: nothing about a visitor is written down.

import { isIP } from "node:net";

/** `count` requests per `seconds` for each key, refilled evenly. */
export class RateLimit {
  constructor(count, seconds, now = Date.now) {
    Object.assign(this, { count, perMs: count / (seconds * 1000), now, seen: new Map() });
  }
  /** True if one more is allowed now (and counts it). */
  take(key) {
    const t = this.now();
    const s = this.seen.get(key);
    const left = s ? Math.min(this.count, s.left + Math.max(0, t - s.at) * this.perMs) : this.count;
    // Newest last, so the oldest can be dropped when there are too many keys.
    this.seen.delete(key);
    const ok = left >= 1;
    this.seen.set(key, { left: ok ? left - 1 : left, at: t });
    if (this.seen.size > 50_000) this.seen.delete(this.seen.keys().next().value);
    return ok;
  }
  /** Forgets keys whose allowance is full again. */
  sweep() {
    const t = this.now();
    for (const [key, s] of this.seen) if (s.left + (t - s.at) * this.perMs >= this.count) this.seen.delete(key);
  }
}

export function rateLimits(now) {
  return {
    /** Every request, by address. Pages are light; a page of sounds is about 40 requests. */
    all: new RateLimit(400, 60, now),
    pages: new RateLimit(90, 60, now),
    downloads: new RateLimit(120, 60, now),
    signIn: new RateLimit(12, 600, now),
    uploadsByAddress: new RateLimit(30, 3600, now),
    uploadsByAccount: new RateLimit(20, 3600, now),
    reports: new RateLimit(15, 3600, now),
    changes: new RateLimit(60, 600, now),
  };
}

/**
 * The visitor's address. Forwarded addresses are believed only when the
 * connection itself comes from a trusted proxy, and only back to the first
 * address that is not one: everything before it could be made up.
 */
export function clientAddress(peer, forwardedFor, trusted) {
  const plain = (a) => (a ?? "").trim().replace(/^::ffff:(?=\d+\.)/i, "");
  const isTrusted = (a) => trusted.check(a, isIP(a) === 6 ? "ipv6" : "ipv4");
  let address = plain(peer);
  if (!isIP(address)) return "unknown";
  const chain = (forwardedFor ?? "").split(",").map(plain);
  while (isTrusted(address) && chain.length) {
    const before = chain.pop();
    if (!isIP(before)) break;
    address = before;
  }
  return address;
}

/** What to count by: one IPv6 customer has a whole /64. */
export function addressKey(address) {
  if (isIP(address) !== 6) return address;
  const [head, tail] = address.toLowerCase().split("::");
  const start = head ? head.split(":") : [];
  const end = tail ? tail.split(":") : [];
  const full = tail === undefined ? start : [...start, ...Array(Math.max(0, 8 - start.length - end.length)).fill("0"), ...end];
  return full.slice(0, 4).map((g) => g.replace(/^0+(?=.)/, "")).join(":") + "::/64";
}
