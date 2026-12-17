# Void Editor website and docs

Two hand-built static sites, generated from this repository:

| Site | Address | Made from |
|---|---|---|
| Landing and downloads | <https://void.nothing-gaming.site> | `src/landing/`, `release.json`, `CHANGELOG.md`, the app's theme and logo |
| Docs | <https://void-docs.nothing-gaming.site> | `docs/guide/*.md` (converted as they are), `src/docs/` |

No framework, no site generator, no frontend toolchain: `build.py` is Python 3.11+ with the standard library only, and the pages are plain HTML, CSS and a little JavaScript. Nothing is tracked and there are no cookies; the one thing kept in the browser is a `sessionStorage` flag (`void-gate`) so the landing page's entry gate shows once per browser session, gone when the browser closes. The only request to another host is the landing page asking `api.github.com` whether a newer release exists; if that fails, the built-in links are used.

## Files

```
website/
  build.py              builds dist/landing and dist/docs (standard library only)
  md.py                 the small Markdown converter build.py uses for the guide
  check.py              checks a build: internal links, anchors, other hosts
  release.json          the newest published release: version, file names, sizes
  update-site.sh        on the server: git pull, rebuild and restart the container, print what to check
  src/landing/          index.html, 404.html, css/, js/, assets/ (screenshots, social image)
  src/docs/             page.html, home.html, css/, js/
  src/shared/           fonts (Inter, JetBrains Mono, OFL; licences next to them), base CSS, copy helper
  tools/update-release.py  rewrites release.json from GitHub's newest release (--check only reports)
  tools/make-og.py      remakes the two social preview images (needs Pillow; optional)
  tools/make-demo-media.py  makes the demo clips for the screenshots from NASA's public-domain images (FFmpeg)
  CREDITS.md            titles, credits, sources and licences of the images in the screenshots
  nginx/default.conf    both server blocks, caching, gzip and security headers
  Dockerfile            python:3-alpine runs build.py, nginx:alpine serves the result
  docker-compose.yml    service void-site on host port 7280
```

`dist/` is generated and ignored by git.

## Build and preview on your computer

From the repository root:

```sh
python website/build.py --serve
```

Then open <http://localhost:8080> (landing) and <http://localhost:8081> (docs). Ctrl+C stops it. `--serve` points the links between the two sites at these local addresses; a plain `python website/build.py` uses the real ones. `python website/check.py` checks the last plain build's links.

With Docker instead (closest to the server):

```sh
cd website
docker compose up -d --build
```

Then <http://void.localhost:7280> and <http://void-docs.localhost:7280> (most browsers send `*.localhost` to your own computer; <http://localhost:7280> also shows the landing page).

## Deploy to the homelab

The image is built from the whole repository (the docs come from `docs/guide/`), so the server needs a checkout, not just this folder.

First time, on the server:

```sh
git clone https://github.com/NothingGaming12/Void-Editor.git
cd Void-Editor/website
docker compose up -d --build
```

To update after changes are merged, run the script in the checkout (it does `git pull --ff-only`, then `docker compose up -d --build` in `website/`, and prints the addresses to check; no sudo, no secrets):

```sh
sh Void-Editor/website/update-site.sh
```

Copying the repository instead of cloning works too; only these parts are used: `website/`, `docs/guide/`, `CHANGELOG.md`, `Cargo.toml`, `assets/logo/`, `crates/app/assets/theme.toml`, `crates/app/assets/icons/` and `crates/app/src/theme.rs` (`Dockerfile.dockerignore` sends Docker nothing else, so `target/` and footage never go into the build).

**Nginx Proxy Manager:** two proxy hosts, `void.nothing-gaming.site` and `void-docs.nothing-gaming.site`, both forwarding to `http://<server>:7280`. nginx inside the container picks the site by host name, so NPM must pass the original `Host` header (it does by default). HTTPS stays with NPM and Cloudflare.

**Cloudflare:** the pages send a strict Content-Security-Policy. Cloudflare features that inject scripts into pages (Rocket Loader, Email Address Obfuscation, Web Analytics automatic setup, Zaraz) would be blocked by it and are against the no-tracking promise anyway: keep them off for these two host names.

Check the running container: `docker compose ps` (it has a health check), `docker compose logs -f`. Check the nginx config inside the image: `docker compose run --rm void-site nginx -t`.

## After each release

The landing page has two layers: what the build writes into the HTML from `release.json` and `CHANGELOG.md`, and a small check in the visitor's browser that can bring the download links forward before the site is rebuilt.

**Updates live, in the browser.** On each visit the page asks `https://api.github.com/repos/NothingGaming12/Void-Editor/releases/latest` (no cookies, no referrer, 6 second limit). When that release is newer than the built one, and its files are found by name (the Windows installer, the Windows zip and the AppImage, all with the release's own version in the name), the page switches to it:

- the version badge and every version number on the page, and the release date;
- the main Download button's link, and the file name and size under it;
- the "other ways" links (zip, AppImage, Linux commands) and their sizes;
- `SHA256SUMS`, `SOURCE-MANIFEST.txt` and the two source tarballs (third-party sources, AppImage sources), when the release has them;
- the "release notes" link.

Drafts and pre-releases are ignored (GitHub's "latest" never returns them anyway), and so is any release that is not newer. If the request fails, is rate limited (60 an hour per visitor address), returns something unexpected, or a needed file is missing, the page silently keeps what the build wrote. Nothing else is fetched and nothing is stored.

**Generated at build time only** (stays on the old release until the site is rebuilt):

- the "what's new" notes, from the newest section of `CHANGELOG.md`;
- the version text in the terminal block and in the entry gate's boot lines;
- the `<meta>` description and social tags, and the JSON-LD (`softwareVersion`, download URL, date);
- the static fallback links and sizes the live check starts from (`release.json`), and the docs site's version.

### Checklist after each release

1. `python website/tools/update-release.py`: reads the newest release from GitHub's public API (read-only, no token) and rewrites `release.json` (version, date, file names, sizes). `--check` only reports, and exits 1 when `release.json` is out of date.
2. Check that `CHANGELOG.md` has the new `## 1.2.3 (date)` section (the script warns when it doesn't; the build stops without it).
3. `python website/build.py` and `python website/check.py` to see it build cleanly.
4. Commit `release.json` (and the changelog, if it changed) on a branch, open a PR, merge it.
5. On the server: `sh Void-Editor/website/update-site.sh`, then open the printed addresses and check the version in "what's new" and on the download button.

## Screenshots

The landing page shows the screenshots named in `SHOTS` in `build.py`, from `src/landing/assets/screenshots/`: `editor-main` (large), then `captions`, `export-dialog` and `shorts` in a row. Each is a `.webp` (1600 px wide) with a half-width copy named `<name>-800.webp` for small screens; a missing one stops the build. The docs site shows `editor-main` where the guide shows `docs/screenshot.png`.

They are real captures of the app, never mock-ups. The pictures in them are public-domain space images from NASA's image library (credited in [`CREDITS.md`](CREDITS.md)); the voice is synthetic and there is no footage, music or real voice:

1. `python website/tools/make-demo-media.py <scratch folder>` downloads the six credited images, turns them into slow 16:9 and 9:16 clips with a soft generated chord as their sound (FFmpeg), and records a synthetic voice (espeak-ng, or the speech synthesizer built into Windows). If you swap an image, add it to `CREDITS.md` with its source page and licence (public domain or CC0 only), and avoid anything with people, logos, text or watermarks.
2. Captions come from the real pipeline: `void-bench captions-run talk.mp4 --model small --out talk-captions.void` (whisper.cpp, the same job the editor's Auto captions runs).
3. The projects are put together from those files with `void-core`'s own edit functions (the ones the editor calls) and opened in the editor.
4. Each shot is the editor's own `--screenshot` mode, which saves the window's real frame: `void-editor "Demo project.void" --screenshot out.ppm --screenshot-ui main` (`captions`, `export-dual`, ...; see `crates/app/src/screenshot.rs`). The window opens at its default 1600x950 at 100 % scaling, default theme and accent.
5. Convert with `ffmpeg -i out.ppm -c:v libwebp -quality 90 -compression_level 6 name.webp` (and `-vf scale=800:-1:flags=lanczos` for the small copy).

**Always** set `VOID_CONFIG_DIR`, `VOID_DATA_DIR` and `VOID_CACHE_DIR` to scratch folders (each ending in `void-editor`) before running the editor or `void-bench` for this, so your own settings, recent projects and caches are never touched, and keep the project in a neutral folder so no personal path shows in a title bar or dialog. Copy (don't move) a Whisper model into the scratch data folder's `models/`.

## Notes

- **Colours** come from `crates/app/assets/theme.toml` at build time (palette names, roles), and the accent presets from `ACCENTS` in `crates/app/src/theme.rs`, so the site follows the app.
- **Icons** are the app's own (Phosphor, MIT), inlined from `crates/app/assets/icons/`.
- **The logo** is `assets/logo/logo.png`, drawn at whole-number scales with nearest-neighbour filtering; the landing page script snaps it to whole physical pixels as the app does.
- **CSP:** no `'unsafe-inline'`. Each site has one inline script in `<head>` (`INLINE_JS` in `build.py`): it adds the `js` class, and on the landing page it also decides, before the first paint, whether the entry gate shows. It is allowed by its SHA-256 in `nginx/default.conf`. `build.py` recomputes both hashes on every build, rewrites them in `nginx/default.conf` when a script changed (commit that), and writes the final config to `<out>/nginx/default.conf`, which the Docker image uses, so the two can't drift.
- **Entry gate:** a plain first visit to `/` on a screen at least 700 px wide shows "Want to enter the void?" over the page (the page is complete in the HTML underneath). It never shows with a `#fragment` or `?query`, on phones, without JavaScript, or again in the same browser session. Enter plays a 3.6 s "system boot" (glitch, TV-off line, typed boot lines with the built version, a burst, then a CRT turn-on that reveals the page); Escape, Space or a click during it jumps to the finished page, and Escape before it closes the gate at once. There is no skip button. With reduced motion, Enter only fades it out (200 ms). Every frame is a pure function of one animation clock, using transforms, opacity and clip-path only, so nothing shifts the layout. Code: the inline script, `#gate` in `index.html`, the entry-gate block in `main.js` and `landing.css`.
- **Back link:** the small "Nothing-Gaming" button under the logo, in the hero's top-left corner (arrow only on phones), goes to <https://nothing-gaming.site> in the same tab; it loads nothing from there. It is positioned absolutely, so it never pushes the hero down.
- **Caching:** files under `/assets/` get a `?v=<hash>` in every reference and are cached for a year; HTML is revalidated on every visit. `build.py` writes `.gz` copies that nginx serves directly.
