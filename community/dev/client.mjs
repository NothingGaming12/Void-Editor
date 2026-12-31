// A tiny browser for tests and samples: keeps cookies, fills in forms.

export class Client {
  constructor(origin, headers = {}) {
    Object.assign(this, { origin, headers, jar: new Map() });
  }
  async fetch(path, { headers = {}, ...options } = {}) {
    const url = path.startsWith("http") ? path : this.origin + path;
    const own = url.startsWith(this.origin);
    const cookie = [...this.jar].map(([k, v]) => `${k}=${v}`).join("; ");
    const res = await fetch(url, {
      redirect: "manual",
      ...options,
      headers: { ...(own && { ...this.headers, ...(cookie && { cookie }) }), ...(options.method === "POST" && own && { origin: this.origin }), ...headers },
    });
    if (own)
      for (const c of res.headers.getSetCookie()) {
        const [, k, v] = /^([^=]+)=([^;]*)/.exec(c);
        if (/max-age=0/i.test(c)) this.jar.delete(k);
        else this.jar.set(k, v);
      }
    return res;
  }
  /** Signs in as `id` of the stand-in Discord. */
  async signIn(id) {
    const start = await this.fetch("/auth/start");
    const authorize = await this.fetch(`${start.headers.get("location")}&as=${id}`);
    const back = await this.fetch(authorize.headers.get("location"));
    this.csrf = /name="csrf" value="(\w+)"/.exec(await (await this.fetch("/account")).text())?.[1];
    return back;
  }
  post(path, fields = {}, options = {}) {
    return this.fetch(path, { method: "POST", body: new URLSearchParams({ csrf: this.csrf ?? "", ...fields }), ...options });
  }
  upload(data, fields = {}, options = {}) {
    const form = new FormData();
    const all = { csrf: this.csrf ?? "", kind: "sound", title: "Test", description: "", licence: "cc0", agree: "yes", ...fields };
    for (const [k, v] of Object.entries(all)) if (v !== null) form.set(k, v);
    if (data) form.set("file", new Blob([data]), "file.bin");
    return this.fetch("/upload", { method: "POST", body: form, ...options });
  }
  /** Uploads something that must work; returns its id. */
  async add(data, fields) {
    const res = await this.upload(data, fields);
    if (res.status !== 303) throw new Error(`upload: ${res.status} ${/role="alert">([^<]*)/.exec(await res.text())?.[1]}`);
    return res.headers.get("location").split("/").pop();
  }
}
