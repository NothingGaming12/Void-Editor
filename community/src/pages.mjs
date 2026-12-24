// Every page. Values are escaped by `html`; there are no inline scripts or
// styles, so the Content-Security-Policy can forbid them.

import { html, fileSize, duration } from "./text.mjs";

export const LICENCES = {
  cc0: { name: "CC0 (no conditions)", short: "CC0" },
  "cc-by": { name: "CC BY 4.0 (free to use with credit)", short: "CC BY 4.0" },
  "cc-by-sa": { name: "CC BY-SA 4.0 (with credit, changes under the same licence)", short: "CC BY-SA 4.0" },
};
export const REASONS = {
  copyright: "Copied without permission",
  offensive: "Hateful, sexual or shocking",
  misleading: "Not what it says it is",
  spam: "Spam or advertising",
  other: "Something else",
};

const day = (ms) => new Date(ms).toISOString().slice(0, 10);

/** The page around `body`. `view`: `{ me, csrf, isAdmin, config }`. */
export function page(view, title, body, { here = "", wide = false } = {}) {
  const link = (href, text, key) => html`<a href="${href}"${here === key ? html` aria-current="page"` : ""}>${text}</a>`;
  const { me } = view;
  return html`<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title ? `${title} - ` : ""}Void Community</title>
<meta name="description" content="Sounds and themes for Void Editor, shared by the people who use it.">
<meta name="referrer" content="same-origin">
<link rel="icon" href="/static/logo-32.png">
<link rel="stylesheet" href="/static/site.css">
<script src="/static/site.js" defer></script>
</head>
<body>
<a class="skip" href="#main">Skip to content</a>
<header><div class="wrap">
<a class="brand" href="/"><img class="pixel" src="/static/logo-32.png" width="32" height="32" alt=""> Void Community</a>
<nav aria-label="Main">
${link("/", "Sounds", "sound")}
${link("/themes", "Themes", "theme")}
${link("/upload", "Upload", "upload")}
</nav>
<div class="account">
${view.isAdmin ? link("/admin", "Admin", "admin") : ""}
${me ? link("/account", me.name, "account") : link("/sign-in", "Sign in", "sign-in")}
</div>
</div></header>
<main id="main" class="wrap${wide ? "" : " narrow"}">
${body}
</main>
<footer><div class="wrap">
<span>Made for <a href="https://void.nothing-gaming.site" rel="noopener">Void Editor</a>. No ads, no tracking.</span>
<nav aria-label="About this site"><a href="/rules">Rules</a><a href="/privacy">Privacy</a><a href="/takedown">Takedown</a></nav>
</div></footer>
</body>
</html>`;
}

const csrf = (view) => html`<input type="hidden" name="csrf" value="${view.csrf}">`;

/** A form that is only a button. */
function action(view, url, text, { cls = "", confirm = "", fields = {} } = {}) {
  return html`<form method="post" action="${url}" class="inline"${confirm ? html` data-confirm="${confirm}"` : ""}>${csrf(view)}
${Object.entries(fields).map(([k, v]) => html`<input type="hidden" name="${k}" value="${v}">`)}
<button class="${cls}">${text}</button></form>`;
}

function card(item) {
  const about = item.kind === "sound" ? duration(item.duration_ms) : fileSize(item.size);
  return html`<li class="card ${item.kind}">
${item.kind === "theme" ? html`<a class="shot" href="/item/${item.id}" tabindex="-1" aria-hidden="true"><img src="/preview/${item.id}.svg" width="320" height="180" alt="" loading="lazy"></a>` : html`<button class="play" type="button" data-sound="/file/${item.id}" aria-label="Play ${item.title}" hidden></button>`}
<div class="about">
<h2><a href="/item/${item.id}">${item.title}</a></h2>
<p class="meta"><span>${item.author}</span><span>${about}</span><span>${LICENCES[item.licence]?.short}</span></p>
</div>
<a class="get" href="/file/${item.id}?download=1" download aria-label="Download ${item.title}">Download</a>
</li>`;
}

export function browse(view, { kind, text, sort, page: n, items, more }) {
  const base = kind === "sound" ? "/" : "/themes";
  const url = (changes) => {
    const q = new URLSearchParams();
    const all = { q: text, sort: sort === "popular" ? "popular" : "", page: n > 1 ? n : "", ...changes };
    for (const [k, v] of Object.entries(all)) if (v) q.set(k, v);
    return q.size ? `${base}?${q}` : base;
  };
  const what = kind === "sound" ? "sounds" : "themes";
  const intro =
    kind === "sound"
      ? "Free sound effects for your videos. Listen here, or find them in the editor under Sounds, Online."
      : "Colour themes for the editor. Install one from the editor, or download the file and add it in Preferences, Appearance.";
  return page(
    view,
    kind === "sound" ? "Sounds" : "Themes",
    html`<h1>${kind === "sound" ? "Sounds" : "Themes"}</h1>
<p class="lead">${intro}</p>
<form class="search" role="search" action="${base}">
<label class="sr-only" for="q">Search ${what}</label>
<input id="q" name="q" type="search" value="${text}" maxlength="60" placeholder="Search ${what}">
${sort === "popular" ? html`<input type="hidden" name="sort" value="popular">` : ""}
<button>Search</button>
<span class="sorts" role="group" aria-label="Order">
<a href="${url({ sort: "", page: "" })}"${sort === "new" ? html` aria-current="true"` : ""}>Newest</a>
<a href="${url({ sort: "popular", page: "" })}"${sort === "popular" ? html` aria-current="true"` : ""}>Most downloaded</a>
</span>
</form>
${items.length ? html`<ul class="cards ${what}">${items.map(card)}</ul>` : html`<div class="empty"><p>${text ? `No ${what} match "${text}".` : `No ${what} yet.`}</p><p>${text ? html`<a href="${base}">Show all ${what}</a>` : html`<a href="/upload">Upload the first one</a>`}</p></div>`}
${n > 1 || more ? html`<nav class="pager" aria-label="Pages">${n > 1 ? html`<a href="${url({ page: n > 2 ? n - 1 : "" })}" rel="prev">Previous</a>` : ""}<span>Page ${n}</span>${more ? html`<a href="${url({ page: n + 1 })}" rel="next">Next</a>` : ""}</nav>` : ""}`,
    { here: kind, wide: true },
  );
}

export function itemPage(view, item, { reported }) {
  const mine = view.me?.id === item.user_id;
  const facts = [
    ["By", item.author],
    item.kind === "sound" ? ["Length", duration(item.duration_ms)] : null,
    ["File", `${item.kind === "sound" ? "MP3" : "Theme (TOML)"}, ${fileSize(item.size)}`],
    ["Licence", LICENCES[item.licence]?.name],
    ["Added", day(item.created)],
    ["Downloads", item.downloads],
  ].filter(Boolean);
  return page(
    view,
    item.title,
    html`${item.hidden ? html`<p class="note warn">This is hidden from the site${mine ? " while its reports are checked" : ""}.</p>` : ""}
<h1>${item.title}</h1>
${item.kind === "sound" ? html`<audio controls preload="none" src="/file/${item.id}"></audio>` : html`<img class="big-shot" src="/preview/${item.id}.svg" width="640" height="360" alt="The editor in the colours of ${item.title}">`}
${item.description ? html`<p class="description">${item.description}</p>` : ""}
<dl class="facts">${facts.map(([k, v]) => html`<div><dt>${k}</dt><dd>${v}</dd></div>`)}</dl>
<p class="actions"><a class="button main" href="/file/${item.id}?download=1" download>Download</a>
${mine ? action(view, `/item/${item.id}/delete`, "Delete", { cls: "danger", confirm: "Delete this for good?" }) : ""}
${view.isAdmin && !mine ? action(view, "/admin/delete", "Delete", { cls: "danger", confirm: "Delete this for good?", fields: { item: item.id } }) : ""}</p>
${mine ? "" : reportForm(view, item, reported)}`,
    { here: item.kind },
  );
}

function reportForm(view, item, reported) {
  if (reported) return html`<p class="note">Thank you, your report was sent.</p>`;
  return html`<details class="report"><summary>Report this</summary>
${
  view.me
    ? html`<form method="post" action="/item/${item.id}/report" class="stack">${csrf(view)}
<label>What is wrong?<select name="reason" required>${Object.entries(REASONS).map(([k, v]) => html`<option value="${k}">${v}</option>`)}</select></label>
<label>Details (optional)<textarea name="note" maxlength="500" rows="3"></textarea></label>
<button>Send report</button></form>`
    : html`<p><a href="/sign-in">Sign in</a> to report this. If it is your own work and you have no account here, see <a href="/takedown">Takedown</a>.</p>`
}</details>`;
}

export function uploadPage(view, { locked, error = "", kind = "sound", title = "", description = "", licence = "" }) {
  const { me, config } = view;
  if (!me)
    return page(view, "Upload", html`<h1>Upload</h1><p class="lead">Share a sound effect or a theme with everyone who uses Void Editor.</p>
<p>Uploading needs a Discord account, so that rule breakers can be kept out. Browsing and downloading never do.</p>
<p class="actions"><a class="button main" href="/sign-in">Sign in with Discord</a></p>`, { here: "upload" });
  if (locked)
    return page(view, "Upload", html`<h1>Upload</h1><p class="note warn">Uploads are paused at the moment. Please come back later.</p>`, { here: "upload" });
  const max = me.trusted || view.isAdmin ? config.maxTrustedUpload : config.maxUpload;
  const radio = (value, name, hint) => html`<label class="choice"><input type="radio" name="kind" value="${value}"${kind === value ? html` checked` : ""}><span><strong>${name}</strong><small>${hint}</small></span></label>`;
  return page(
    view,
    "Upload",
    html`<h1>Upload</h1>
${error ? html`<p class="note error" role="alert">${error}</p>` : ""}
<form method="post" action="/upload" enctype="multipart/form-data" class="stack" data-max="${max}">${csrf(view)}
<fieldset><legend>What is it?</legend>
${radio("sound", "Sound", `WAV, FLAC, MP3 or Ogg, up to ${config.maxSoundSeconds / 60} minutes`)}
${radio("theme", "Theme", "A .toml file saved from the editor")}
</fieldset>
<label>File, up to ${fileSize(max)}<input type="file" name="file" required accept=".wav,.flac,.mp3,.ogg,.oga,.opus,.toml"></label>
<label>Title<input name="title" maxlength="60" required value="${title}"></label>
<label>Description (optional)<textarea name="description" maxlength="280" rows="3">${description}</textarea></label>
<label>Licence<select name="licence" required>
<option value="">Choose what others may do</option>
${Object.entries(LICENCES).map(([k, v]) => html`<option value="${k}"${licence === k ? html` selected` : ""}>${v.name}</option>`)}
</select></label>
<label class="check"><input type="checkbox" name="agree" value="yes" required><span>I made this, or its owner allows me to share it this way, and it follows the <a href="/rules">rules</a>.</span></label>
<p class="hint">It is public right away, with your Discord name (${me.name}). Sounds are converted to MP3 and lose their tags.</p>
<button class="main">Upload</button>
</form>`,
    { here: "upload" },
  );
}

export function accountPage(view, { items, usage, allowed }) {
  const { me } = view;
  return page(
    view,
    "Your account",
    html`<h1>${me.name}</h1>
<p class="lead">${items.length} ${items.length === 1 ? "upload" : "uploads"}, ${fileSize(usage.bytes)} of ${fileSize(allowed)} used.${me.trusted ? " Your account is trusted: files up to 25 MB." : ""}</p>
${
  items.length
    ? html`<table><thead><tr><th>Title</th><th>Kind</th><th>Size</th><th>Downloads</th><th></th></tr></thead><tbody>
${items.map((i) => html`<tr><td><a href="/item/${i.id}">${i.title}</a>${i.hidden ? html` <span class="tag">hidden</span>` : ""}</td><td>${i.kind}</td><td>${fileSize(i.size)}</td><td>${i.downloads}</td><td>${action(view, `/item/${i.id}/delete`, "Delete", { cls: "danger small", confirm: `Delete "${i.title}" for good?` })}</td></tr>`)}
</tbody></table>`
    : html`<p><a href="/upload">Upload a sound or theme</a></p>`
}
<h2>Sign out</h2>
<p class="actions">${action(view, "/sign-out", "Sign out")} ${action(view, "/sign-out", "Sign out everywhere", { fields: { everywhere: "1" } })}</p>
<h2>Delete account</h2>
<p>This deletes your account, all your uploads and your reports, at once and for good. People who downloaded something keep their copy.</p>
<form method="post" action="/account/delete" class="stack">${csrf(view)}
<label>Type DELETE to confirm<input name="confirm" autocomplete="off" required pattern="DELETE"></label>
<button class="danger">Delete my account and uploads</button></form>`,
    { here: "account" },
  );
}

export function signInPage(view) {
  return page(view, "Sign in", html`<h1>Sign in</h1>
<p class="lead">You only need an account to upload or to report something.</p>
<p>Discord tells this site your account number and your display name, nothing else: no email address, no servers, no messages. Your name is shown next to what you upload. More under <a href="/privacy">Privacy</a>.</p>
<p>A cookie keeps you signed in for 14 days. It is the only cookie this site keeps.</p>
<p class="actions"><a class="button main" href="/auth/start">Sign in with Discord</a></p>`, { here: "sign-in" });
}

export function adminPage(view, { reports, hidden, users, query, bans, locked, total, log }) {
  const groups = Map.groupBy(reports, (r) => r.item_id);
  const { config } = view;
  return page(
    view,
    "Admin",
    html`<h1>Admin</h1>
<p>${total.items} uploads, ${fileSize(total.bytes)} of ${fileSize(config.totalStorage)} used.</p>
<p class="actions">${action(view, "/admin/lock", locked ? "Allow uploads" : "Lock all uploads", { cls: locked ? "main" : "danger", fields: { on: locked ? "" : "1" } })}
${locked ? html`<span class="note warn">Uploads are locked for everyone but you.</span>` : ""}</p>
<h2>Open reports</h2>
${
  groups.size
    ? [...groups].map(([id, list]) => html`<section class="panel">
<h3><a href="/item/${id}">${list[0].title}</a> <small>${list[0].kind} by ${list[0].author}</small>${list[0].hidden ? html` <span class="tag">hidden</span>` : ""}</h3>
<ul>${list.map((r) => html`<li><strong>${REASONS[r.reason]}</strong> from ${r.reporter}, ${day(r.created)}${r.note ? html`<br>${r.note}` : ""}</li>`)}</ul>
<p class="actions">${action(view, "/admin/clear", "Keep it", { fields: { item: id } })}
${action(view, "/admin/delete", "Delete it", { cls: "danger", confirm: "Delete this for good?", fields: { item: id } })}
${action(view, "/admin/ban", "Delete all and ban the author", { cls: "danger", confirm: `Ban ${list[0].author} and delete all their uploads?`, fields: { user: list[0].author_id } })}</p>
</section>`)
    : html`<p>None.</p>`
}
<h2>Hidden</h2>
${hidden.length ? html`<ul>${hidden.map((i) => html`<li><a href="/item/${i.id}">${i.title}</a> by ${i.author} ${action(view, "/admin/clear", "Show again", { cls: "small", fields: { item: i.id } })}</li>`)}</ul>` : html`<p>Nothing.</p>`}
<h2>Accounts</h2>
<form class="search" action="/admin"><label class="sr-only" for="u">Name or Discord ID</label><input id="u" name="user" type="search" value="${query}" maxlength="60" placeholder="Name or Discord ID"><button>Find</button></form>
<div class="admin"><table><thead><tr><th>Name</th><th>Discord ID</th><th>Uploads</th><th></th></tr></thead><tbody>
${users.map((u) => html`<tr><td>${u.name}${u.trusted ? html` <span class="tag">trusted</span>` : ""}${u.banned ? html` <span class="tag">banned</span>` : ""}</td><td>${u.discord_id}</td><td>${u.items}, ${fileSize(u.used)}</td><td class="actions">
${action(view, "/admin/trust", u.trusted ? "Remove trust" : "Trust", { cls: "small", fields: { user: u.id, on: u.trusted ? "" : "1" } })}
${u.discord_id === config.adminId ? "" : action(view, "/admin/ban", "Ban", { cls: "danger small", confirm: `Ban ${u.name} and delete all their uploads?`, fields: { user: u.id } })}</td></tr>`)}
</tbody></table></div>
<h2>Bans</h2>
${bans.length ? html`<ul>${bans.map((b) => html`<li>${b.name ?? "Deleted account"}, ${b.discord_id}, since ${day(b.at)} ${action(view, "/admin/unban", "Lift", { cls: "small", fields: { discord: b.discord_id } })}</li>`)}</ul>` : html`<p>None.</p>`}
<h2>What you did</h2>
${log.length ? html`<ul class="log">${log.map((l) => html`<li>${new Date(l.at).toISOString().slice(0, 16).replace("T", " ")} ${l.action} ${l.target}</li>`)}</ul>` : html`<p>Nothing yet.</p>`}`,
    { here: "admin", wide: true },
  );
}

export const rulesPage = (view) =>
  page(view, "Rules", html`<h1>Rules</h1>
<p class="lead">Short, because there are few.</p>
<ol class="prose">
<li><strong>Share only what you may share.</strong> Your own work, or work whose licence lets you pass it on under the licence you pick. No sounds cut from games, films, music, broadcasts or other libraries.</li>
<li><strong>Say what it is.</strong> A title that describes the sound or theme, no advertising, no flooding the site with near copies.</li>
<li><strong>Nothing hateful, sexual or meant to hurt.</strong> No recordings of private people without their agreement, and no sudden very loud sounds without a warning in the title.</li>
<li><strong>No tricks.</strong> Do not try to break the site, its limits or the editor.</li>
</ol>
<p>Uploads are public right away. Anyone with an account can report one; several reports hide it until it has been checked. Uploads that break the rules are deleted, and accounts that keep doing it are banned.</p>
<p>You keep your rights in what you upload. The licence you choose applies to everyone who downloads it, and it stays with their copies if you delete yours. Files come from other users as they are, without a promise that they are fit for anything.</p>`);

const contact = (config) =>
  config.contact.startsWith("https://")
    ? html`<a href="${config.contact}" rel="noopener">${config.contact}</a>`
    : html`<a href="mailto:${config.contact}">${config.contact}</a>`;

export const takedownPage = (view) =>
  page(view, "Takedown", html`<h1>Takedown</h1>
<p class="lead">Is something here yours, and you did not agree to it? It will be removed.</p>
<p>Write to ${contact(view.config)} with:</p>
<ul class="prose">
<li>the address of the page here,</li>
<li>what it is copied from, and that you own that or speak for the person who does,</li>
<li>how to reach you.</li>
</ul>
<p>If you have an account, the "Report this" button on the page is quicker. If your own upload was removed by mistake, write to the same address.</p>`);

export const privacyPage = (view) =>
  page(view, "Privacy", html`<h1>Privacy</h1>
<p class="lead">This site keeps as little as it can.</p>
<div class="prose">
<h2>If you only browse, listen or download</h2>
<p>Nothing about you is stored: no cookies, no analytics, and nothing on these pages is loaded from another company. Your network address is held in memory for up to a few hours, to stop floods of requests, and is never written down. Each file counts its downloads, without who they were.</p>
<p>The site is behind Cloudflare, which handles your request, address included, on its way here. The Void Editor app contacts this site only while its Online tab is used, and sends nothing about you or your computer.</p>
<h2>If you sign in</h2>
<p>Discord gives this site your account number and display name. Kept with them: when the account was made, whether it is trusted, what you upload, and your reports with their text. One cookie keeps you signed in for 14 days, and is deleted when you sign out.</p>
<p>Your display name is public next to your uploads. Your account number and your reports are seen only by the person who runs the site.</p>
<h2>Deleting it</h2>
<p>The <a href="/account">account page</a> deletes single uploads, or the account with everything in it, at once. Copies in backups go when those are replaced. If an account was banned, its Discord number stays on a list so the ban holds. For anything else, including a copy of your data, write to ${contact(view.config)}.</p>
<h2>Who runs this</h2>
<p>${view.config.operator}, reachable at ${contact(view.config)}.</p>
</div>`);

export const errorPage = (view, status, message) =>
  page(view, status === 404 ? "Not found" : "Sorry", html`<h1>${status === 404 ? "Not found" : "That did not work"}</h1>
<p class="lead">${message}</p><p class="actions"><a class="button" href="/">Back to the sounds</a></p>`);

export const donePage = (view, message) =>
  page(view, "Thank you", html`<h1>Thank you</h1><p class="lead">${message}</p><p class="actions"><a class="button" href="/">Back to the sounds</a></p>`);
