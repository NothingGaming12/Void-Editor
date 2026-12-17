# Void Editor website and docs

Two hand-built static sites, generated from this repository:

| Site | Address | Made from |
|---|---|---|
| Landing and downloads | <https://void.nothing-gaming.site> | `src/landing/`, `release.json`, `CHANGELOG.md`, the app's theme and logo |
| Docs | <https://void-docs.nothing-gaming.site> | `docs/guide/*.md` (converted as they are), `src/docs/` |

No framework, no site generator, no frontend toolchain: `build.py` is Python 3.11+ with the standard library only, and the pages are plain HTML, CSS and a little JavaScript. Nothing is tracked, no cookies, nothing is stored in the browser. The only request to another host is the landing page asking `api.github.com` whether a newer release exists; if that fails, the built-in links are used.

## Files

```
website/
  build.py              builds dist/landing and dist/docs (standard library only)
  md.py                 the small Markdown converter build.py uses for the guide
  check.py              checks a build: internal links, anchors, other hosts
  release.json          the newest published release: version, file names, sizes
  src/landing/          index.html, 404.html, css/, js/, assets/ (screenshots, social image)
  src/docs/             page.html, home.html, css/, js/
  src/shared/           fonts (Inter, JetBrains Mono, OFL; licences next to them), base CSS, copy helper
  tools/make-og.py      remakes the two social preview images (needs Pillow; optional)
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

To update after changes are merged:

```sh
cd Void-Editor
git pull
cd website
docker compose up -d --build
```

Copying the repository instead of cloning works too; only these parts are used: `website/`, `docs/guide/`, `docs/screenshot.png`, `CHANGELOG.md`, `Cargo.toml`, `assets/logo/`, `crates/app/assets/theme.toml`, `crates/app/assets/icons/` and `crates/app/src/theme.rs` (`Dockerfile.dockerignore` sends Docker nothing else, so `target/` and footage never go into the build).

**Nginx Proxy Manager:** two proxy hosts, `void.nothing-gaming.site` and `void-docs.nothing-gaming.site`, both forwarding to `http://<server>:7280`. nginx inside the container picks the site by host name, so NPM must pass the original `Host` header (it does by default). HTTPS stays with NPM and Cloudflare.

**Cloudflare:** the pages send a strict Content-Security-Policy. Cloudflare features that inject scripts into pages (Rocket Loader, Email Address Obfuscation, Web Analytics automatic setup, Zaraz) would be blocked by it and are against the no-tracking promise anyway: keep them off for these two host names.

Check the running container: `docker compose ps` (it has a health check), `docker compose logs -f`. Check the nginx config inside the image: `docker compose run --rm void-site nginx -t`.

## After a release

1. Update `release.json`: the version, the date and the three download files' names and sizes (`gh release view v1.2.3 --json assets`). The build refuses file names that don't carry the version.
2. Make sure `CHANGELOG.md` has the `## 1.2.3 (date)` section: the landing page's "what's new" is built from it.
3. Rebuild on the server (above). Until then the landing page's script already offers the newer release, once GitHub's API reports it with all three files.

## Screenshots

The landing page shows a screenshot for each file in `src/landing/assets/screenshots/` named in `SHOTS` in `build.py`: `editor`, `export-dialog`, `captions`, `shorts` (`.webp` or `.png`, 16:9, about 1900 px wide). A missing file shows a marked placeholder frame and `build.py` prints a note. An optional half-width copy named `<name>-<half width>.webp` is used for small screens. Only real screenshots of the app: no mock-ups.

## Notes

- **Colours** come from `crates/app/assets/theme.toml` at build time (palette names, roles), and the accent presets from `ACCENTS` in `crates/app/src/theme.rs`, so the site follows the app.
- **Icons** are the app's own (Phosphor, MIT), inlined from `crates/app/assets/icons/`.
- **The logo** is `assets/logo/logo.png`, drawn at whole-number scales with nearest-neighbour filtering; the landing page script snaps it to whole physical pixels as the app does.
- **CSP:** the one inline script (it adds the `js` class) is allowed by its SHA-256 in `nginx/default.conf`; `build.py` stops if they disagree.
- **Caching:** files under `/assets/` get a `?v=<hash>` in every reference and are cached for a year; HTML is revalidated on every visit. `build.py` writes `.gz` copies that nginx serves directly.
