#!/usr/bin/env python3
"""Build the Void Editor website and docs site.

    python build.py                 # writes dist/landing and dist/docs
    python build.py --serve         # builds for localhost and serves both sites
    python build.py --out DIR       # another output folder (the Docker build uses /out)

Python 3.11 or newer, standard library only. Everything is read from the
repository at build time: the palette and accent presets from the app's theme
code, the version and release notes from CHANGELOG.md and release.json, and the
docs pages from docs/guide/*.md. Nothing is fetched from the network.
"""

from __future__ import annotations

import argparse
import base64
import datetime as dt
import functools
import gzip
import hashlib
import html
import http.server
import json
import os
import re
import shutil
import struct
import sys
import threading
import tomllib
from pathlib import Path

WEB = Path(__file__).resolve().parent
sys.path.insert(0, str(WEB))
import md  # noqa: E402  (website/md.py)

REPO = Path(os.environ.get("VOID_REPO", WEB.parent)).resolve()
SRC = WEB / "src"
SLUG = "NothingGaming12/Void-Editor"
GH = f"https://github.com/{SLUG}"
LANDING_URL = "https://void.nothing-gaming.site"
DOCS_URL = "https://void-docs.nothing-gaming.site"
# The one inline script on each site's pages, in <head>. nginx/default.conf
# allows it by its SHA-256 (no 'unsafe-inline'); build() recomputes the hashes,
# rewrites them in nginx/default.conf when a script changed, and writes the
# final config to <out>/nginx/default.conf, which the Docker image uses.
# Docs: marks that JavaScript runs. Landing: the same, plus the entry gate's
# decision, made before the first paint so the page never flashes before the
# gate: only a plain visit to / (no query, no #fragment) on a screen at least
# 700 px wide, once per browser session (sessionStorage "void-gate", set by
# main.js on Enter or Escape). If storage is blocked the gate never shows.
INLINE_JS = {
    "docs": "document.documentElement.classList.add('js')",
    "landing": (
        "(function(c){c.add('js');try{if(location.pathname==='/'&&!location.search&&!location.hash"
        "&&innerWidth>=700&&!sessionStorage.getItem('void-gate'))c.add('gate')}catch(e){}})"
        "(document.documentElement.classList)"
    ),
}

# Docs sidebar: groups in order. Guide pages not listed here go to Reference.
GROUPS = [
    ("Getting started", ["getting-started", "overview"]),
    ("Install", ["install-windows", "install-linux", "building"]),
    (
        "Using the editor",
        ["usage", "editing", "playback", "overlays-and-text", "effects", "audio", "export", "projects"],
    ),
    ("Reference", ["configuration", "hardware", "privacy", "status", "credits"]),
]

# Screenshots for the landing page, in order: file stem in
# src/landing/assets/screenshots/ (a .webp, plus a half-width copy named
# <stem>-<half width>.webp for small screens), caption, alt text. The first is
# shown large; the rest sit in a row under it. All are real captures of the
# app (its --screenshot mode); the pictures in them are credited in CREDITS.md; see README.md.
SHOTS = [
    (
        "editor-main",
        "The whole editor on one screen: a title and auto captions, transitions, zoom, blur and mosaic blocks, "
        "markers, a voice-over, and every clip's sound with its waveform.",
        "Void Editor with a 49-second project open: the media list on the left with seven clips, the preview showing "
        "the Crab Nebula with the boxed caption \"drop your clips on the timeline.\", the properties panel with three "
        "markers on the right, and below them a timeline with a title and caption clips on V2, six space clips with "
        "transitions on V1 (an aurora, the Crab Nebula, the Whirlpool Galaxy, Mystic Mountain, Webb's deep field and "
        "the Veil Nebula), the voice on A1, the clips' sound on A2, two zoom blocks, a blur and a mosaic block",
    ),
    (
        "captions",
        "Auto captions run offline with whisper.cpp. These came from a synthetic voice; pick one of six styles.",
        "The Generate captions window in Void Editor: audio track A1 Voice, the whole track, the Small model, the "
        "GPU switched on, and six caption style previews. Behind it, the two-line caption \"Today we are making a "
        "short video from scratch.\" sits at the top of the preview over an aurora seen from space",
    ),
    (
        "export-dialog",
        "One export, two files: the 16:9 video and a 9:16 vertical version in the same go.",
        "The Void Editor export dialog in Advanced mode: H.264 in MP4 at 24 Mbit/s, matching the project's "
        "1920×1080 at 60 fps, with Also export a vertical 9:16 version ticked at 1080×1920, cropped to fill",
    ),
    (
        "shorts",
        "A vertical 1080×1920 Short: big captions in the Shorts pop style over vertical b-roll.",
        "A 1080×1920 Short in Void Editor: the large centred caption \"and add a zoom where it matters.\" with the "
        "current word in yellow over the Crab Nebula, and a timeline with caption clips, four vertical space clips "
        "with transitions and the voice track",
    ),
]

notes: list[str] = []  # things worth reporting (printed at the end)


def die(msg: str) -> None:
    print(f"build.py: error: {msg}", file=sys.stderr)
    sys.exit(1)


def note(msg: str) -> None:
    notes.append(msg)


def esc(s: str) -> str:
    return html.escape(s, quote=True)


def fill(template: str, values: dict[str, str], where: str) -> str:
    def sub(m: re.Match) -> str:
        key = m.group(1)
        if key not in values:
            die(f"{where}: no value for {{{{{key}}}}}")
        return values[key]

    return re.sub(r"\{\{([A-Z0-9_]+)\}\}", sub, template)


def read(p: Path) -> str:
    return p.read_text(encoding="utf-8")


def write(p: Path, text: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text, encoding="utf-8", newline="\n")


def size_mb(n: int) -> str:
    return f"{n / 1048576:.1f} MB"


def image_size(p: Path) -> tuple[int, int]:
    """Width and height of a PNG or WebP file."""
    b = p.read_bytes()[:64]
    if b[:8] == b"\x89PNG\r\n\x1a\n":
        return struct.unpack(">II", b[16:24])
    if b[:4] == b"RIFF" and b[8:12] == b"WEBP":
        kind = b[12:16]
        if kind == b"VP8 ":
            w, h = struct.unpack("<HH", b[26:30])
            return w & 0x3FFF, h & 0x3FFF
        if kind == b"VP8L":
            v = int.from_bytes(b[21:25], "little")
            return (v & 0x3FFF) + 1, ((v >> 14) & 0x3FFF) + 1
        if kind == b"VP8X":
            return int.from_bytes(b[24:27], "little") + 1, int.from_bytes(b[27:30], "little") + 1
    die(f"{p}: not a PNG or WebP file")


def shot_figure(shots_dir: Path, index: int, stem: str, caption: str, alt: str) -> str:
    """One screenshot <figure>: lazy, sized (no layout shift), with a half-width copy for small screens."""
    found = shots_dir / f"{stem}.webp"
    if not found.exists():
        die(f"screenshot missing: {found.relative_to(WEB)} (take it with the app's --screenshot mode; see README.md)")
    w, h = image_size(found)
    srcset = ""
    small = shots_dir / f"{stem}-{w // 2}.webp"
    if small.exists():
        sizes = "(min-width: 1200px) 1100px, 92vw" if index == 0 else "(min-width: 1200px) 360px, (min-width: 761px) 31vw, 92vw"
        srcset = f' srcset="/assets/screenshots/{small.name} {w // 2}w, /assets/screenshots/{found.name} {w}w" sizes="{sizes}"'
    kind = "shot-main" if index == 0 else f"shot-side d{index}"
    # The frame links to the full-size file, so it opens without JS too; with
    # JS, main.js shows it in a <dialog> instead (see #lightbox).
    return (
        f'<figure class="shot {kind} reveal"><a class="shot-frame" href="/assets/screenshots/{found.name}" '
        f'data-lightbox data-w="{w}" data-h="{h}"><img src="/assets/screenshots/{found.name}"{srcset} '
        f'width="{w}" height="{h}" alt="{esc(alt)}" loading="lazy" decoding="async">'
        f'<span class="shot-zoom" aria-hidden="true">{icon("magnifying-glass-plus")}</span>'
        f'<span class="sr-only"> (open full size)</span></a>'
        f"<figcaption>{esc(caption)}</figcaption></figure>"
    )


# ---------------------------------------------------------------- inputs


def load_theme() -> tuple[dict[str, str], dict[str, str], list[tuple[str, str, str]]]:
    theme = tomllib.loads(read(REPO / "crates/app/assets/theme.toml"))
    palette: dict[str, str] = theme["palette"]
    roles: dict[str, str] = {}
    for role, value in theme["roles"].items():
        roles[role] = value if value.startswith("#") else palette[value]
    src = read(REPO / "crates/app/src/theme.rs")
    block = re.search(r"pub const ACCENTS[^=]*=\s*&\[(.*?)\];", src, re.S)
    if not block:
        die("could not find ACCENTS in crates/app/src/theme.rs")
    accents = [a for a in re.findall(r'\("(\w*)",\s*"([^"]+)",\s*"(\w*)"\)', block.group(1)) if a[0]]
    for name, _, hover in accents:
        if name not in palette or hover not in palette:
            die(f"accent preset {name}/{hover} is not in the palette")
    return palette, theme["roles"], accents


def load_release() -> dict:
    rel = json.loads(read(WEB / "release.json"))
    cargo = tomllib.loads(read(REPO / "Cargo.toml"))["workspace"]["package"]["version"]
    if cargo != rel["version"]:
        note(f"Cargo.toml says {cargo} but release.json says {rel['version']}: the site offers {rel['version']}.")
    for key, a in rel["assets"].items():
        if rel["version"] not in a["name"] and key in ("setup", "zip", "appimage"):
            die(f"release.json: asset {a['name']} does not carry version {rel['version']}")
        a["url"] = f"{GH}/releases/download/v{rel['version']}/{a['name']}"
        a["mb"] = size_mb(a["size"])
    return rel


def changelog_section(version: str) -> tuple[str, str]:
    """(date, html) of the CHANGELOG.md section for `version`."""
    text = read(REPO / "CHANGELOG.md")
    m = re.search(rf"^## {re.escape(version)} \(([^)]*)\)\s*$(.*?)(?=^## |\Z)", text, re.M | re.S)
    if not m:
        die(f"CHANGELOG.md has no '## {version} (...)' section")
    body = re.sub(r"\(#(\d+)\)", rf"([#\1]({GH}/pull/\1))", m.group(2).strip())

    def link(href: str) -> str:
        if href.startswith(("http://", "https://", "#")):
            return href
        return f"{GH}/blob/main/{href}"

    out, _ = md.convert(body, link=link)
    return m.group(1), out


# ---------------------------------------------------------------- shared assets


def icon(name: str, cls: str = "") -> str:
    """One of the app's own icons (crates/app/assets/icons, Phosphor, MIT) as inline SVG."""
    svg = read(REPO / "crates/app/assets/icons" / f"{name}.svg").strip()
    svg = re.sub(r'<rect width="256" height="256" fill="none"/>', "", svg)
    svg = svg.replace(' xmlns="http://www.w3.org/2000/svg"', "")
    extra = f' class="{cls}"' if cls else ""
    return svg.replace("<svg ", f'<svg aria-hidden="true" focusable="false"{extra} ', 1)


ICONS = {"ICON_DOWNLOAD": ("download-simple", ""), "ICON_CHECK": ("check", ""), "ICON_CARET": ("caret-right", "caret"), "ICON_X": ("x", "")}


def css_bundle(site: str, palette, roles_raw, accents) -> str:
    lines = [":root{"]
    for name, hexv in palette.items():
        lines.append(f"--p-{name}:{hexv};")
    for role, value in roles_raw.items():
        ref = value if value.startswith("#") else f"var(--p-{value})"
        lines.append(f"--{role.replace('_', '-')}:{ref};")
    lines.append("}")
    for name in palette:
        lines.append(f".sw-{name}{{--c:var(--p-{name})}}")
    for name, _, hover in accents:
        lines.append(f".acc-{name}{{--c:var(--p-{name})}}")
    tokens = "\n".join(lines)
    fonts = read(SRC / "shared/css/fonts.css")
    base = read(SRC / "shared/css/base.css")
    own = read(SRC / site / "css" / f"{site}.css")
    banner = "/* Void Editor website. GPL-3.0-or-later. Colours are generated from crates/app/assets/theme.toml. */"
    return "\n".join([banner, fonts, tokens, base, own])


def copy_common(out: Path) -> None:
    shutil.copytree(SRC / "shared/fonts", out / "assets/fonts", dirs_exist_ok=True)
    img = out / "assets/img"
    img.mkdir(parents=True, exist_ok=True)
    logo = REPO / "assets/logo"
    shutil.copy2(logo / "logo.png", img / "logo-32.png")
    for n in (32, 64, 256):
        shutil.copy2(logo / f"png/void-editor-{n}.png", img / f"icon-{n}.png")


def head_common(title: str, desc: str, canonical: str, og_image: str, site_name: str, site: str) -> str:
    return f"""<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(title)}</title>
<meta name="description" content="{esc(desc)}">
<link rel="canonical" href="{esc(canonical)}">
<meta name="color-scheme" content="dark">
<meta name="theme-color" content="#120e1c">
<link rel="icon" type="image/png" sizes="32x32" href="/assets/img/icon-32.png">
<link rel="icon" type="image/png" sizes="64x64" href="/assets/img/icon-64.png">
<link rel="apple-touch-icon" href="/assets/img/icon-256.png">
<meta property="og:type" content="website">
<meta property="og:site_name" content="{esc(site_name)}">
<meta property="og:title" content="{esc(title)}">
<meta property="og:description" content="{esc(desc)}">
<meta property="og:url" content="{esc(canonical)}">
<meta property="og:image" content="{esc(og_image)}">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="The Void Editor pixel-art logo, a ringed black hole, on a dark purple background">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="{esc(title)}">
<meta name="twitter:description" content="{esc(desc)}">
<meta name="twitter:image" content="{esc(og_image)}">
<script>{INLINE_JS[site]}</script>
<link rel="preload" href="/assets/fonts/Inter-Regular.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="/assets/css/site.css">"""


def site_files(out: Path, base_url: str, paths: list[str]) -> None:
    today = dt.date.today().isoformat()
    urls = "".join(f"<url><loc>{esc(base_url + p)}</loc><lastmod>{today}</lastmod></url>" for p in paths)
    write(
        out / "sitemap.xml",
        f'<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">{urls}</urlset>\n',
    )
    write(out / "robots.txt", f"User-agent: *\nAllow: /\n\nSitemap: {base_url}/sitemap.xml\n")


# ---------------------------------------------------------------- landing


def build_landing(out: Path, landing_url: str, docs_url: str, palette, roles_raw, accents) -> None:
    rel = load_release()
    version = rel["version"]
    date, notes_html = changelog_section(version)
    a = rel["assets"]
    src = SRC / "landing"
    shutil.copytree(src / "assets", out / "assets", dirs_exist_ok=True, ignore=shutil.ignore_patterns("og-docs.png"))
    copy_common(out)
    write(out / "assets/css/site.css", css_bundle("landing", palette, roles_raw, accents))
    write(out / "assets/js/main.js", read(SRC / "shared/js/copy.js") + "\n" + read(src / "js/main.js"))

    # palette swatches, grouped as the theme file reads
    used_by: dict[str, list[str]] = {}
    for role, value in roles_raw.items():
        if not value.startswith("#"):
            used_by.setdefault(value, []).append(role.replace("_", " "))
    names = list(palette)
    groups = [
        ("Colours", names[: names.index("lavender") + 1]),
        ("Text", names[names.index("text") : names.index("overlay0") + 1]),
        ("Surfaces", names[names.index("surface2") :]),
    ]
    sw = []
    for label, group in groups:
        sw.append(f'<div class="swatch-group"><h3 class="mono-label">{esc(label.lower())}</h3><ul class="swatches">')
        for name in group:
            roles = used_by.get(name, [])
            role_txt = f'<span class="sw-role">{esc(", ".join(roles[:2]))}</span>' if roles else ""
            sw.append(
                f'<li><button type="button" class="swatch sw-{name}" data-copy="{palette[name]}" '
                f'aria-label="Copy {name} {palette[name]}"><span class="sw-chip" aria-hidden="true"></span>'
                f'<span class="sw-name">{name}</span><span class="sw-hex">{palette[name]}</span>{role_txt}</button></li>'
            )
        sw.append("</ul></div>")
    default_accent = roles_raw["accent"]
    acc = []
    for name, label, hover in accents:
        pressed = "true" if name == default_accent else "false"
        acc.append(
            f'<button type="button" class="accent-dot acc-{name}" data-accent="{name}" data-hover="{hover}" '
            f'aria-pressed="{pressed}"><span class="accent-dot-chip" aria-hidden="true"></span>'
            f'<span class="accent-dot-name">{esc(label)}</span></button>'
        )

    # screenshots: the first large, the rest in a row (all must exist)
    figs = [shot_figure(src / "assets/screenshots", i, *shot) for i, shot in enumerate(SHOTS)]
    desc = (
        "Void Editor is a free, open-source video editor for Linux and Windows, written in Rust. "
        "GPU decoding, smooth scrubbing, offline auto captions, zoom and blur without keyframes. No telemetry."
    )
    title = "Void Editor – a fast, native video editor for Linux and Windows"
    og = f"{landing_url}/assets/img/og.png"
    jsonld = {
        "@context": "https://schema.org",
        "@type": "SoftwareApplication",
        "name": "Void Editor",
        "description": desc,
        "url": landing_url + "/",
        "image": og,
        "screenshot": f"{landing_url}/assets/screenshots/{SHOTS[0][0]}.webp",
        "applicationCategory": "MultimediaApplication",
        "applicationSubCategory": "Video editor",
        "operatingSystem": "Windows 10, Windows 11, Linux",
        "softwareVersion": version,
        "datePublished": date,
        "downloadUrl": f"{GH}/releases/latest",
        "license": "https://www.gnu.org/licenses/gpl-3.0.html",
        "isAccessibleForFree": True,
        "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
        "author": {"@type": "Person", "name": "NothingGaming", "url": "https://github.com/NothingGaming12"},
        "codeRepository": GH,
        "softwareHelp": {"@type": "CreativeWork", "url": docs_url + "/"},
    }
    values = {
        "HEAD": head_common(title, desc, landing_url + "/", og, "Void Editor", "landing"),
        "JSONLD": json.dumps(jsonld, ensure_ascii=False).replace("</", "<\\/"),
        "VERSION": esc(version),
        "DATE": esc(date),
        "GH": GH,
        "DOCS_URL": docs_url,
        "LANDING_URL": landing_url,
        "SWATCHES": "\n".join(sw),
        "ACCENTS": "\n".join(acc),
        "SHOTS": "\n".join(figs),
        "WHATS_NEW": notes_html,
        "YEAR": str(dt.date.today().year),
        **{k: icon(*v) for k, v in ICONS.items()},
    }
    for key, asset in a.items():
        values[f"URL_{key.upper()}"] = esc(asset["url"])
        values[f"SIZE_{key.upper()}"] = asset["mb"]
        values[f"NAME_{key.upper()}"] = esc(asset["name"])
    # optional files an older release.json may lack: link the release page instead
    for key, name in (("sums", "SHA256SUMS"), ("manifest", "SOURCE-MANIFEST.txt"), ("sources", "third-party sources"), ("appimage_sources", "AppImage sources")):
        if key not in a:
            values[f"URL_{key.upper()}"] = f"{GH}/releases/tag/v{esc(version)}"
            values[f"SIZE_{key.upper()}"] = "on the release page"
            values[f"NAME_{key.upper()}"] = name
            note(f"release.json has no {key} file: its links point at the release page")
    page = fill(read(src / "index.html"), values, "landing/index.html")
    write(out / "index.html", page)
    write(
        out / "404.html",
        fill(
            read(src / "404.html"),
            {**values, "HEAD": head_common("Not found – Void Editor", desc, landing_url + "/", og, "Void Editor", "landing")},
            "landing/404.html",
        ),
    )
    site_files(out, landing_url, ["/"])


# ---------------------------------------------------------------- docs


def guide_table() -> tuple[dict[str, str], dict[str, str]]:
    """From docs/guide/README.md's table: page stem -> its name there, and -> 'What is in it'."""
    names, descs = {}, {}
    for m in re.finditer(r"^\|\s*\[([^\]]+)\]\(([\w-]+)\.md\)\s*\|\s*(.+?)\s*\|\s*$", read(REPO / "docs/guide/README.md"), re.M):
        names[m.group(2)] = md.plain(m.group(1))
        descs[m.group(2)] = md.plain(m.group(3))
    return names, descs


def build_docs(out: Path, landing_url: str, docs_url: str, palette, roles_raw, accents) -> None:
    guide = REPO / "docs/guide"
    stems = sorted(p.stem for p in guide.glob("*.md") if p.stem != "README")
    listed = [s for _, group in GROUPS for s in group]
    groups = [(g, [s for s in group if s in stems]) for g, group in GROUPS]
    extra = [s for s in stems if s not in listed]
    if extra:
        groups[-1][1].extend(extra)
        note(f"guide pages not in the sidebar plan, added to Reference: {', '.join(extra)}")
    for s in listed:
        if s not in stems:
            note(f"sidebar lists {s}.md but docs/guide has no such page")
    order = [s for _, group in groups for s in group]
    names, descs = guide_table()
    src = SRC / "docs"
    copy_common(out)
    shutil.copytree(src / "assets", out / "assets", dirs_exist_ok=True) if (src / "assets").exists() else None
    write(out / "assets/css/site.css", css_bundle("docs", palette, roles_raw, accents))
    write(out / "assets/js/docs.js", read(SRC / "shared/js/copy.js") + "\n" + read(src / "js/docs.js"))
    shot = SRC / "landing/assets/screenshots"
    (out / "assets/img").mkdir(parents=True, exist_ok=True)
    main_stem, _, main_alt = SHOTS[0]
    main = shot / f"{main_stem}.webp"
    main_w, main_h = image_size(main)
    for f in (main.name, f"{main_stem}-{main_w // 2}.webp"):
        shutil.copy2(shot / f, out / "assets/img" / f)
    rel = json.loads(read(WEB / "release.json"))

    # pass 1: convert every page, collecting headings and links to check
    pages: dict[str, dict] = {}
    links: list[tuple[str, str, str]] = []  # (page, stem, fragment)

    for stem in order:
        text = read(guide / f"{stem}.md")

        def link(href: str, stem=stem) -> str:
            if href.startswith(("http://", "https://", "mailto:")):
                return href
            if href.startswith("#"):
                links.append((stem, stem, href[1:]))
                return href
            path, _, frag = href.partition("#")
            target = (guide / path).resolve()
            if target.parent == guide.resolve() and target.suffix == ".md":
                if target.stem == "README":
                    return "/"
                if target.stem not in stems:
                    note(f"{stem}.md links to {path}, which is not a guide page")
                links.append((stem, target.stem, frag))
                return f"/{target.stem}/" + (f"#{frag}" if frag else "")
            try:
                rel_path = target.relative_to(REPO).as_posix()
            except ValueError:
                note(f"{stem}.md links outside the repository: {href}")
                return href
            kind = "tree" if target.is_dir() else "blob"
            note(f"{stem}.md: {href} is outside the guide, linked to GitHub ({kind}/main/{rel_path})")
            return f"{GH}/{kind}/main/{rel_path}" + (f"#{frag}" if frag else "")

        def image(src_: str, alt: str, stem=stem) -> str:
            target = (guide / src_).resolve()
            if target == (REPO / "docs/screenshot.png").resolve():
                # The guide's old screenshot: the site shows the landing page's
                # main shot instead, with that shot's own description.
                return (
                    f'<img class="doc-shot" src="/assets/img/{main.name}" '
                    f'srcset="/assets/img/{main_stem}-{main_w // 2}.webp {main_w // 2}w, /assets/img/{main.name} {main_w}w" '
                    f'sizes="(min-width: 1100px) 760px, 94vw" width="{main_w}" height="{main_h}" '
                    f'alt="{esc(main_alt)}" loading="lazy" decoding="async">'
                )
            if target.exists():
                dest = out / "assets/img" / target.name
                shutil.copy2(target, dest)
                w, h = image_size(target)
                return f'<img src="/assets/img/{target.name}" width="{w}" height="{h}" alt="{esc(alt)}" loading="lazy">'
            note(f"{stem}.md: image {src_} not found")
            return f"<em>[image: {esc(alt)}]</em>"

        body, heads = md.convert(text, link=link, image=image)
        # bold-led list items ("- **Remove silence.** ...") get anchors and go into search
        seen = {h[1] for h in heads}
        terms: list[tuple[str, str]] = []

        def anchor(m: re.Match) -> str:
            label = html.unescape(re.sub(r"<[^>]+>", "", m.group(1))).strip().rstrip(".:")
            sid = md.slugify(label)
            if not sid or sid in seen or len(label) > 60:
                return m.group(0)
            seen.add(sid)
            terms.append((label, sid))
            return f'<li id="{sid}"><strong>{m.group(1)}</strong>'

        body = re.sub(r"<li><strong>(.+?)</strong>", anchor, body)
        title = next((t for lvl, _, t in heads if lvl == 1), stem.replace("-", " ").capitalize())
        first_p = re.search(r"<p>(.*?)</p>", body, re.S)
        plain_p = re.sub(r"<[^>]+>", "", first_p.group(1)) if first_p else ""
        desc = descs.get(stem)
        desc = f"{title}: {desc}." if desc else html.unescape(plain_p)
        desc = re.sub(r"\s+", " ", desc).strip()
        if len(desc) > 158:
            desc = desc[:155].rsplit(" ", 1)[0] + "…"
        pages[stem] = {"title": title, "nav": names.get(stem, title), "body": body, "heads": heads, "desc": desc, "terms": terms}

    for page, target, frag in links:
        ids = {h[1] for h in pages.get(target, {}).get("heads", [])} | {t[1] for t in pages.get(target, {}).get("terms", [])}
        if frag and target in pages and frag not in ids:
            note(f"{page}.md links to {target}.md#{frag}, which has no such heading")

    def sidebar(current: str | None) -> str:
        parts = ['<nav class="side-nav" aria-label="Docs pages">']
        for gname, group in groups:
            if not group:
                continue
            parts.append(f'<h2 class="mono-label">{esc(gname.lower())}</h2><ul>')
            for s in group:
                cur = ' aria-current="page"' if s == current else ""
                parts.append(f'<li><a href="/{s}/"{cur}>{esc(pages[s]["nav"])}</a></li>')
            parts.append("</ul>")
        parts.append("</nav>")
        return "".join(parts)

    template = read(src / "page.html")
    og = f"{docs_url}/assets/img/og-docs.png"
    shutil.copy2(SRC / "landing/assets/img/og-docs.png", out / "assets/img/og-docs.png")
    common = {
        "VERSION": esc(rel["version"]),
        "GH": GH,
        "LANDING_URL": landing_url,
        "DOCS_URL": docs_url,
        **{k: icon(*v) for k, v in ICONS.items()},
    }

    for k, stem in enumerate(order):
        p = pages[stem]
        toc_items = [h for h in p["heads"] if h[0] in (2, 3)]
        toc = ""
        if len(toc_items) >= 2:
            toc = '<nav class="toc" aria-label="On this page"><h2 class="mono-label">on this page</h2><ul>'
            toc += "".join(
                f'<li class="toc-l{lvl}"><a href="#{hid}">{esc(t)}</a></li>' for lvl, hid, t in toc_items
            )
            toc += "</ul></nav>"
        prev_s = order[k - 1] if k > 0 else None
        next_s = order[k + 1] if k + 1 < len(order) else None
        pn = '<nav class="prev-next" aria-label="Previous and next page">'
        pn += (
            f'<a class="pn pn-prev" href="/{prev_s}/" rel="prev"><span class="mono-label">previous</span>'
            f'<span class="pn-title">{esc(pages[prev_s]["nav"])}</span></a>'
            if prev_s
            else '<a class="pn pn-prev" href="/" rel="prev"><span class="mono-label">previous</span><span class="pn-title">Docs home</span></a>'
        )
        if next_s:
            pn += (
                f'<a class="pn pn-next" href="/{next_s}/" rel="next"><span class="mono-label">next</span>'
                f'<span class="pn-title">{esc(pages[next_s]["nav"])}</span></a>'
            )
        pn += "</nav>"
        group = next(g for g, members in groups if stem in members)
        values = {
            **common,
            "HEAD": head_common(f"{p['title']} – Void Editor docs", p["desc"], f"{docs_url}/{stem}/", og, "Void Editor docs", "docs"),
            "SIDEBAR": sidebar(stem),
            "CONTENT": f'<p class="crumb mono-label">{esc(group.lower())}</p>' + p["body"],
            "TOC": toc,
            "PREVNEXT": pn,
            "EDIT": f'<a class="edit-link" href="{GH}/edit/main/docs/guide/{stem}.md">Edit this page on GitHub</a>',
            "LAYOUT": "has-toc" if toc else "no-toc",
        }
        write(out / stem / "index.html", fill(template, values, f"docs/{stem}"))

    # home
    home = fill(
        read(src / "home.html"),
        {
            **common,
            "WIN_TITLE": esc(pages.get("install-windows", {}).get("title", "Installing on Windows")),
            "LIN_TITLE": esc(pages.get("install-linux", {}).get("title", "Installing on Linux")),
            "ALL_PAGES": "".join(
                f'<section class="home-group"><h2 class="mono-label">{esc(g.lower())}</h2><ul class="page-list">'
                + "".join(
                    f'<li><a href="/{s}/"><span class="pl-title">{esc(pages[s]["nav"])}</span>'
                    f'<span class="pl-desc">{esc(descs.get(s, ""))}</span></a></li>'
                    for s in members
                )
                + "</ul></section>"
                for g, members in groups
                if members
            ),
        },
        "docs/home.html",
    )
    home_desc = "Plain-language help for Void Editor, the free video editor for Linux and Windows: install it, cut your first video, add captions and export."
    page = fill(
        template,
        {
            **common,
            "HEAD": head_common("Void Editor docs – install, edit, caption and export", home_desc, docs_url + "/", og, "Void Editor docs", "docs"),
            "SIDEBAR": sidebar(None),
            "CONTENT": home,
            "TOC": "",
            "PREVNEXT": "",
            "EDIT": f'<a class="edit-link" href="{GH}/tree/main/docs/guide">These pages on GitHub</a>',
            "LAYOUT": "no-toc is-home",
        },
        "docs/home",
    )
    write(out / "index.html", page)
    nf = fill(
        template,
        {
            **common,
            "HEAD": head_common("Not found – Void Editor docs", home_desc, docs_url + "/", og, "Void Editor docs", "docs"),
            "SIDEBAR": sidebar(None),
            "CONTENT": '<p class="crumb mono-label">404</p><h1>Page not found</h1><p>That page doesn\'t exist, '
            'or it moved. Try the search above, or start from the <a href="/">docs home</a>.</p>',
            "TOC": "",
            "PREVNEXT": "",
            "EDIT": "",
            "LAYOUT": "no-toc",
        },
        "docs/404",
    )
    write(out / "404.html", nf)

    index = [
        {
            "t": pages[s]["nav"],
            "u": f"/{s}/",
            "g": next(g for g, m in groups if s in m),
            "h": [[t, hid] for lvl, hid, t in pages[s]["heads"] if lvl in (2, 3)] + [list(x) for x in pages[s]["terms"]],
        }
        for s in order
    ]
    write(
        out / "assets/js/search-index.js",
        "/* Generated by build.py from docs/guide: page titles and headings. */\nwindow.VOID_DOCS_INDEX="
        + json.dumps(index, ensure_ascii=False, separators=(",", ":"))
        + ";\n",
    )
    site_files(out, docs_url, ["/"] + [f"/{s}/" for s in order])


# ---------------------------------------------------------------- finishing


def version_assets(out: Path) -> None:
    """Append ?v=<hash> to every /assets/ reference in HTML and CSS, so nginx can cache them for a year."""
    hashes: dict[str, str] = {}

    @functools.cache
    def h(path: str) -> str | None:
        f = out / path.lstrip("/")
        if not f.is_file():
            return None
        return hashlib.sha256(f.read_bytes()).hexdigest()[:10]

    pat = re.compile(r"""(?<=["'(\s,])(/assets/[^"'()\s?#,]+)(?=["')\s,])""")
    # CSS first (fonts), then HTML (which also hashes the finished CSS)
    files = sorted(out.rglob("*.css")) + sorted(out.rglob("*.html"))
    for f in files:
        text = read(f)

        def sub(m: re.Match) -> str:
            v = h(m.group(1))
            if v is None:
                die(f"{f.relative_to(out)} refers to missing {m.group(1)}")
            hashes[m.group(1)] = v
            return f"{m.group(1)}?v={v}"

        write(f, pat.sub(sub, text))
        h.cache_clear()


def precompress(out: Path) -> None:
    for f in out.rglob("*"):
        if f.suffix in (".html", ".css", ".js", ".svg", ".xml", ".txt", ".json") and f.stat().st_size > 512:
            data = f.read_bytes()
            (f.parent / (f.name + ".gz")).write_bytes(gzip.compress(data, compresslevel=9, mtime=0))


def csp_hash(site: str) -> str:
    return "sha256-" + base64.b64encode(hashlib.sha256(INLINE_JS[site].encode()).digest()).decode()


def sync_csp(out: Path) -> None:
    """Put each site's inline-script hash into its server block's CSP.

    The result goes to <out>/nginx/default.conf (what the Docker image serves
    with); when the source file is out of date it is rewritten too, with a note,
    so the change can be committed."""
    src = WEB / "nginx/default.conf"
    conf = read(src)
    seen: set[str] = set()

    def sub(m: re.Match) -> str:
        site = "docs" if "void-docs." in m.group(2) else "landing"
        seen.add(site)
        return m.group(1) + csp_hash(site) + m.group(4)

    fixed = re.sub(r"(server_name ([^;]+);.*?script-src 'self' ')(sha256-[A-Za-z0-9+/=]+)(')", sub, conf, flags=re.S)
    if seen != {"landing", "docs"}:
        die("nginx/default.conf: could not find both server blocks' script-src 'sha256-...'")
    if "unsafe-inline" in fixed:
        die("nginx/default.conf: the CSP must not allow 'unsafe-inline'")
    if fixed != conf:
        write(src, fixed)
        note("the inline scripts changed: updated their hashes in nginx/default.conf (commit it)")
    write(out / "nginx/default.conf", fixed)


def build(out: Path, landing_url: str, docs_url: str) -> None:
    palette, roles_raw, accents = load_theme()
    if out.exists():
        shutil.rmtree(out)
    sync_csp(out)
    build_landing(out / "landing", landing_url, docs_url, palette, roles_raw, accents)
    build_docs(out / "docs", landing_url, docs_url, palette, roles_raw, accents)
    for site in ("landing", "docs"):
        version_assets(out / site)
        precompress(out / site)
    total = {s: sum(f.stat().st_size for f in (out / s).rglob("*") if f.is_file() and f.suffix != ".gz") for s in ("landing", "docs")}
    print(f"built {out}: landing {total['landing'] / 1024:.0f} KB, docs {total['docs'] / 1024:.0f} KB (uncompressed)")
    for n in notes:
        print(f"  note: {n}")


def serve(out: Path, ports: tuple[int, int]) -> None:
    class Handler(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def send_error(self, code, message=None, explain=None):
            if code == 404 and (Path(self.directory) / "404.html").exists():
                body = (Path(self.directory) / "404.html").read_bytes()
                self.send_response(404)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            super().send_error(code, message, explain)

    servers = []
    for site, port in zip(("landing", "docs"), ports):
        handler = functools.partial(Handler, directory=str(out / site))
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
        servers.append(srv)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        print(f"  {site}: http://localhost:{port}/")
    print("Ctrl+C stops.")
    try:
        threading.Event().wait()
    except KeyboardInterrupt:
        pass


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", type=Path, default=WEB / "dist", help="output folder (default: website/dist)")
    ap.add_argument("--landing-url", help=f"public address of the landing page (default {LANDING_URL})")
    ap.add_argument("--docs-url", help=f"public address of the docs (default {DOCS_URL})")
    ap.add_argument("--serve", action="store_true", help="build for localhost and serve both sites")
    ap.add_argument("--port", type=int, default=8080, help="landing port for --serve; the docs get the next one")
    args = ap.parse_args()
    if sys.version_info < (3, 11):
        die("needs Python 3.11 or newer")
    local = (f"http://localhost:{args.port}", f"http://localhost:{args.port + 1}")
    landing = (args.landing_url or (local[0] if args.serve else LANDING_URL)).rstrip("/")
    docs = (args.docs_url or (local[1] if args.serve else DOCS_URL)).rstrip("/")
    out = args.out.resolve()
    build(out, landing, docs)
    if args.serve:
        serve(out, (args.port, args.port + 1))


if __name__ == "__main__":
    main()
