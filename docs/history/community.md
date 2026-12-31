# The community site and the Online tab

People share sounds and themes on a website (`community/`), and the editor's Online tab lists, plays and installs them. How to deploy it is in [community/README.md](../../community/README.md).

## The site
- **Node with nothing installed**: `node:http`, `node:sqlite` and FFmpeg. Fewer parts to update and no supply chain. HTML is built with an escaping template tag (`text.mjs`), queries are always prepared statements.
- **Uploads are remade, never stored.** Sounds go through FFmpeg (one of four formats by content, `file:` protocol only, no environment, CPU, memory, file-size and clock limits) into an MP3 without tags. Themes are parsed by our own strict TOML subset and written again from checked values. The original is deleted. So no uploaded byte is ever served.
- **Sign-in**: Discord OAuth with `identify` only; the state is tied to a cookie; the token is used once and given back. Session tokens are stored hashed. Changing requests need the site's `Origin` and a token per session.
- **There is no test login.** Tests and `dev/dev.mjs` start a stand-in for Discord and pass its address in code (`createApp(config, { discordBase })`). `main.mjs` doesn't, no setting does, and `dev/` isn't in the image.
- **Rate limits** are per address (IPv6 per /64), and for uploads also per account. The address is the last one in `X-Forwarded-For` that isn't a trusted proxy, and only if the connection itself comes from one.
- **Reports** need an account, or one person could hide anything. Three accounts hide an upload. Once the admin keeps it, the same accounts can't hide it again.
- **Bans** outlive a deleted account: only the Discord number stays.
- **Licences** are CC0, CC BY and CC BY-SA. No "all rights reserved", because nobody could use such a sound.

## The Online tab (`app::online`)
- `net` runs the system `curl` like the updater: no config file, no redirects, `https` only (plain `http` for this computer), bounded size and time. A list entry that is off in any way is left out. A file must have the listed size and SHA-256; a sound must start like an MP3 and decode; a theme goes through `themes::file::parse`.
- A search is sent on Enter, not per letter.
- A sound listened to is kept in the cache (`online/`, 100 MB). Added sounds go to My sounds, with a line in `Credits.txt`.
- The checksum comes from the same site as the file. It catches damage and mix-ups, not a site that lies; the content checks are for that.
- `the_site_knows_the_same_theme_format` compares the site's schema with `TOKENS` and `STYLE`.
- Screenshot targets: `online`, `online-used`, `online-themes`, `online-themes-used`, with `VOID_COMMUNITY_SERVER` (screenshots only) naming a local site.

## Not tested
The Docker image and compose file (no Docker on the PC they were written on; the CI job builds the image), Discord's real sign-in, and running behind Nginx Proxy Manager and Cloudflare. FFmpeg's `ulimit` limits exist only on Linux, so the local tests on Windows ran with the clock limit alone.
