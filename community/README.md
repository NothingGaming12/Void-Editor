# Void Community

A small website and API where people share sounds and themes for Void Editor. It has its own container and its own data, and has nothing to do with the website in [`website/`](../website/README.md).

- Browsing, listening and downloading need no account and set no cookie.
- Uploading and reporting need signing in with Discord. Only the `identify` permission is asked for: the account number and name.
- Uploads are public at once. Reports from three different accounts hide one until you have looked at it.
- No analytics, no ads, and the pages load nothing from another host.

Node, its built-in SQLite and FFmpeg do everything: there are no npm packages to keep up to date.

> **Not tested yet:** the Docker image and compose file were written on a PC without Docker, and signing in was tested with a stand-in, not with Discord itself. Go through "After the first start" below before telling anyone the address.

## Try it on your own computer

Needs Node 24 or newer and `ffmpeg` / `ffprobe`. From this folder:

```
node dev/dev.mjs
```

Open <http://localhost:8787>. It listens on this computer only, comes with made-up samples, and signs you in through a stand-in for Discord (choose "Admin" for the admin page). `dev/` is not part of the Docker image, and no setting of the real server can turn the stand-in on: `src/main.mjs` never passes it.

Tests, about 15 seconds: `node --test`

## Setting it up

### 1. The Discord application

1. Open <https://discord.com/developers/applications>, **New Application**, and give it the site's name.
2. Under **OAuth2**, copy the **Client ID**, then **Reset Secret** and copy the **Client Secret**.
3. Under **OAuth2 > Redirects**, add exactly `https://YOUR-ADDRESS/auth/callback`, for example `https://void-community.nothing-gaming.site/auth/callback`, and save.

No bot, no scopes to tick, no privileged intents. For your own ID: Discord **Settings > Advanced > Developer Mode**, then right-click your name and **Copy User ID**.

### 2. The settings

```
cp .env.example .env
chmod 600 .env
```

Fill in `.env`. Git ignores it; never commit it. The server refuses to start and says what is missing if a value is absent or wrong.

### 3. Start it

```
docker compose up -d --build
docker compose logs -f
```

It is on host port **7281**. The container runs as a normal user with a read-only file system, no capabilities and a limit on memory, processors and processes; only the `data` volume can be written.

Port 7281 speaks plain HTTP and is only for the proxy. If the proxy runs on the same computer, keep the port off the network with `"127.0.0.1:7281:8080"` (when the proxy is not in a container) or a firewall rule.

### 4. Nginx Proxy Manager and Cloudflare

- **Proxy host**: your address, scheme `http`, port `7281`. Turn on **Force SSL** and **HTTP/2**. Leave **Cache Assets** off.
- **Advanced**, so that uploads of 25 MB pass: `client_max_body_size 26m;`
- **Cloudflare**: SSL mode **Full (strict)**. Leave features that add scripts to pages off for this host (Rocket Loader, Web Analytics, Email Address Obfuscation): the site's policy blocks them, and it promises no trackers.

### 5. Trusted proxies

Limits count per visitor address. The server believes a forwarded address only from the proxies in `TRUSTED_PROXIES`. Without them it still works, but all visitors share one limit.

1. Open the site once, then look at `docker compose logs`. The line about `X-Forwarded-For` names the address your proxy comes from. Add it.
2. Behind Cloudflare, add Cloudflare's ranges as well, from <https://www.cloudflare.com/ips/>.
3. `docker compose up -d` to restart with the new values.

Never add a range that visitors can come from. `0.0.0.0/0` is refused.

### After the first start

- Sign in, open **Admin**, and check that a friend's account gets "Not found" there.
- Upload a sound and a theme, listen, download, report and delete them.
- Sign in from two networks and look for the `X-Forwarded-For` line: it must be gone.
- `curl -I https://YOUR-ADDRESS/` shows `content-security-policy` and `strict-transport-security`.

## Running it

| On the admin page | |
|---|---|
| **Lock all uploads** | nobody but you can upload; everything else goes on |
| **Trust** | 25 MB a file instead of 10, and more storage |
| **Keep it** | closes an upload's reports and shows it again; the same accounts cannot hide it a second time |
| **Ban** | deletes the account's uploads, signs it out, and keeps its Discord number so that it cannot come back |

**Updates**: `git pull`, then `docker compose up -d --build`. Build again now and then without changes too: that brings FFmpeg's and Node's security fixes (`docker compose build --pull --no-cache`).

**Backups**: everything is in the `data` volume (the database and `files/`). Stop first, so that both belong together:

```
docker compose stop
docker run --rm -v void-community_data:/data:ro -v "$PWD":/backup alpine tar czf /backup/void-community-backup.tar.gz -C /data .
docker compose start
```

Backups hold Discord numbers. Delete old ones, because the Privacy page says deleted data goes when backups are replaced.

**Someone else runs the site?** Read the Rules, Takedown and Privacy pages (`src/pages.mjs`) and make sure they are true for you. They were not written by a lawyer.

## How uploads are treated

- **Sounds**: WAV, FLAC, MP3 or Ogg, known by their first bytes and never by their name. FFmpeg, limited to those four formats and to reading one local file, turns each into a new MP3 without tags or pictures. It has 40 seconds, limited memory use, and 10 minutes of sound at most; two run at once. The uploaded file is thrown away.
- **Themes**: read by a small parser that knows only what themes need, checked against `src/theme-schema.json`, and written again from the checked values. Comments, unknown keys and anything else in the file are gone. The picture is drawn by the server from the colours.
- **Files** are stored under random names. Downloads are sent as attachments with `nosniff` and a policy that allows nothing.
- `src/theme-schema.json` lists the editor's colours. A test in the editor (`themes`) fails when the two differ.

## API

Read-only, for the editor and anyone else. No key.

`GET /api/v1/items?kind=sound|theme` with `q` (search), `sort` (`new` or `popular`) and `page` (from 1):

```json
{ "items": [ { "id": "6d0ce9174ed37da4", "kind": "sound", "title": "Thud, low", "author": "Sam", "description": "", "licence": "cc0", "size": 7100, "sha256": "...", "duration_ms": 800, "downloads": 3, "created": 1798095659000 } ], "page": 1, "more": false }
```

`GET /file/<id>` is the file, `GET /file/<id>?download=1` counts as a download, `GET /preview/<id>.svg` is a theme's picture. Too many requests get `429` with `Retry-After`.

## Files

```
src/main.mjs     starts it from the environment
src/config.mjs   settings and limits
src/app.mjs      requests, sessions, permissions, uploads
src/pages.mjs    every page
src/db.mjs       the database
src/sound.mjs    checking and converting sounds
src/theme.mjs    checking, writing and drawing themes (src/toml.mjs reads them)
src/limits.mjs   rate limits, visitor addresses
src/body.mjs     reading forms and uploads
src/discord.mjs  signing in
src/text.mjs     escaping, clean text, file names
public/          style, script, fonts (Inter, OFL), logo
dev/             for your own computer and the tests only
test/            node --test
```
