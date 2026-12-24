// A stand-in for Discord's sign-in, for tests and for trying the site on your
// own computer. It is not part of the Docker image, and the site can only be
// pointed at it from code (`discordBase`), never by a setting.

import { createServer } from "node:http";
import { randomBytes } from "node:crypto";

/** Starts it on 127.0.0.1. `people`: Discord number to name. */
export async function fakeDiscord({ people, clientId, clientSecret, port = 0 }) {
  const codes = new Map();
  const tokens = new Map();
  const log = { revoked: 0, tokens: 0 };
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://localhost");
    const json = (status, value) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };
    let body = "";
    for await (const c of req) body += c;
    const form = new URLSearchParams(body);
    const signed = req.headers.authorization === `Basic ${Buffer.from(`${clientId}:${clientSecret}`).toString("base64")}`;
    if (url.pathname === "/oauth2/authorize") {
      const q = url.searchParams;
      if (q.get("client_id") !== clientId || q.get("scope") !== "identify") return json(400, { error: "bad request" });
      const as = q.get("as");
      if (people.has(as)) {
        const code = randomBytes(12).toString("hex");
        codes.set(code, { id: as, redirect: q.get("redirect_uri") });
        res.writeHead(302, { location: `${q.get("redirect_uri")}?${new URLSearchParams({ code, state: q.get("state") })}` });
        return res.end();
      }
      res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      const link = (id, name) => `<p><a href="?${new URLSearchParams([...q, ["as", id]]).toString().replaceAll("&", "&amp;")}">${name}</a></p>`;
      return res.end(`<!doctype html><title>Stand-in sign-in</title><h1>Stand-in for Discord</h1><p>Sign in as:</p>${[...people].map(([i, n]) => link(i, n)).join("")}`);
    }
    if (url.pathname === "/api/v10/oauth2/token" && signed) {
      const code = codes.get(form.get("code"));
      codes.delete(form.get("code"));
      if (!code || code.redirect !== form.get("redirect_uri")) return json(400, { error: "invalid_grant" });
      const token = randomBytes(12).toString("hex");
      tokens.set(token, code.id);
      log.tokens++;
      return json(200, { access_token: token, token_type: "Bearer", scope: "identify" });
    }
    if (url.pathname === "/api/v10/oauth2/token/revoke" && signed) {
      log.revoked += tokens.delete(form.get("token")) ? 1 : 0;
      return json(200, {});
    }
    if (url.pathname === "/api/v10/users/@me") {
      const id = tokens.get((req.headers.authorization ?? "").replace("Bearer ", ""));
      return id ? json(200, { id, username: "user", global_name: people.get(id) }) : json(401, {});
    }
    json(404, {});
  });
  await new Promise((done) => server.listen(port, "127.0.0.1", done));
  return { base: `http://localhost:${server.address().port}`, log, close: () => new Promise((d) => (server.closeAllConnections(), server.close(d))) };
}
