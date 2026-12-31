// Signing in with Discord (OAuth 2, scope `identify` only). The access token
// is used once, for the account's number and name, then given back.

import { cleanTo } from "./text.mjs";
import { HttpError } from "./body.mjs";

export function discord({ clientId, clientSecret, base = "https://discord.com" }, redirectUri) {
  const failed = () => new HttpError(502, "Discord did not answer as expected. Try signing in again.");
  const ask = async (path, options) => {
    try {
      const r = await fetch(`${base}/api/v10${path}`, { ...options, redirect: "error", signal: AbortSignal.timeout(10_000) });
      return r.ok ? await r.json() : null;
    } catch {
      return null;
    }
  };
  const form = (fields) => ({
    method: "POST",
    headers: {
      "content-type": "application/x-www-form-urlencoded",
      authorization: `Basic ${Buffer.from(`${clientId}:${clientSecret}`).toString("base64")}`,
    },
    body: new URLSearchParams(fields),
  });
  return {
    /** Where the browser goes to sign in. */
    signInUrl(state) {
      const q = { client_id: clientId, response_type: "code", scope: "identify", redirect_uri: redirectUri, state, prompt: "none" };
      return `${base}/oauth2/authorize?${new URLSearchParams(q)}`;
    },
    /** The account a sign-in code stands for. */
    async account(code) {
      const token = await ask("/oauth2/token", form({ grant_type: "authorization_code", code, redirect_uri: redirectUri }));
      if (typeof token?.access_token !== "string") throw failed();
      const me = await ask("/users/@me", { headers: { authorization: `Bearer ${token.access_token}` } });
      ask("/oauth2/token/revoke", form({ token: token.access_token, token_type_hint: "access_token" }));
      if (typeof me?.id !== "string" || !/^\d{15,22}$/.test(me.id)) throw failed();
      return { id: me.id, name: cleanTo(me.global_name || me.username || "", 32) || "Someone" };
    },
  };
}
