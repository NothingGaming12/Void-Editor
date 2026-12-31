// Reading what a browser sends, never more than allowed.

/** An answer other than success: its status and a message for people. */
export class HttpError extends Error {
  constructor(status, message, headers = {}) {
    super(message);
    Object.assign(this, { status, headers });
  }
}

/** The whole body, or an error once it is over `max` bytes. */
export async function readBody(req, max, message = "The request is too large.") {
  const declared = Number(req.headers["content-length"] ?? 0);
  if (declared > max) throw new HttpError(413, message);
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > max) throw new HttpError(413, message);
    chunks.push(chunk);
  }
  return Buffer.concat(chunks, size);
}

/** An ordinary form. The first value counts if a name is there twice. */
export function parseForm(body) {
  const fields = new Map();
  for (const [k, v] of new URLSearchParams(body.toString("utf8"))) if (!fields.has(k)) fields.set(k, v);
  return fields;
}

/**
 * A form with one file (multipart/form-data). Returns `{ fields, file }`,
 * where `file` is the bytes: the name and type a browser gives are ignored.
 */
export function parseUpload(body, contentType) {
  const bad = () => new HttpError(400, "The upload could not be read. Reload the page and try again.");
  const boundary = /^multipart\/form-data;\s*boundary=(?:"([^"\r\n]{1,70})"|([^\s;"]{1,70}))\s*$/i.exec(contentType ?? "");
  if (!boundary) throw bad();
  const mark = Buffer.from(`\r\n--${boundary[1] ?? boundary[2]}`, "latin1");
  const all = Buffer.concat([Buffer.from("\r\n"), body]);
  const fields = new Map();
  let file = null;
  let at = all.indexOf(mark);
  if (at !== 0) throw bad();
  for (let parts = 0; ; parts++) {
    at += mark.length;
    if (all.toString("latin1", at, at + 2) === "--") return { fields, file };
    if (all.toString("latin1", at, at + 2) !== "\r\n" || parts >= 12) throw bad();
    const headEnd = all.indexOf("\r\n\r\n", at);
    const next = all.indexOf(mark, at);
    if (headEnd < 0 || next < 0 || headEnd > next || headEnd - at > 2048) throw bad();
    const head = all.toString("utf8", at + 2, headEnd);
    const disposition = /^content-disposition:\s*form-data;(.*)$/im.exec(head)?.[1] ?? "";
    const name = /(?:^|;)\s*name="([^"\r\n]{1,40})"/i.exec(disposition)?.[1];
    if (!name) throw bad();
    const data = all.subarray(headEnd + 4, next);
    if (/;\s*filename\*?=/i.test(disposition)) {
      if (file || name !== "file") throw bad();
      file = data;
    } else {
      if (data.length > 8192 || fields.has(name)) throw bad();
      fields.set(name, data.toString("utf8"));
    }
    at = next;
  }
}
