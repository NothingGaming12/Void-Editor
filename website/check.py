#!/usr/bin/env python3
"""Check a built site: internal links and anchors, and which other hosts it names.

    python check.py [dist]            # default: website/dist

Internal: every href/src/srcset that points into the same site must name a file
that exists (directory URLs need an index.html) and every #fragment must be an
id on the target page. Cross-site links between the landing page and the docs
(production addresses) are checked against the other site's folder.
External: lists every http(s) host found in the output, split into hosts the
page *loads* from (must be none) and hosts it only *links* to.
Standard library only.
"""

from __future__ import annotations

import re
import sys
from collections import defaultdict
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urldefrag, urlparse

SITES = {
    "landing": ("https://void.nothing-gaming.site", "http://localhost:8080"),
    "docs": ("https://void-docs.nothing-gaming.site", "http://localhost:8081"),
}


class Page(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.ids: set[str] = set()
        self.links: list[tuple[str, str, str]] = []  # (tag, attr, url)

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if "id" in a:
            self.ids.add(a["id"])
        for attr in ("href", "src"):
            if a.get(attr):
                self.links.append((tag, attr, a[attr]))
        if a.get("srcset"):
            for part in a["srcset"].split(","):
                self.links.append((tag, "srcset", part.strip().split(" ")[0]))
        if tag == "meta" and a.get("property", a.get("name", "")) in ("og:image", "twitter:image", "og:url"):
            self.links.append((tag, "content", a.get("content", "")))


def target_file(root: Path, path: str) -> Path | None:
    f = root / path.lstrip("/")
    if path.endswith("/") or f.is_dir():
        f = f / "index.html"
    return f if f.is_file() else None


def main() -> int:
    dist = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent / "dist"
    parsed: dict[Path, Page] = {}
    for site in SITES:
        for f in (dist / site).rglob("*.html"):
            p = Page()
            p.feed(f.read_text(encoding="utf-8"))
            parsed[f] = p
    errors, loads, links = [], defaultdict(set), defaultdict(set)
    checked = 0
    for f, page in parsed.items():
        site = f.relative_to(dist).parts[0]
        for tag, attr, url in page.links:
            u = urlparse(url)
            if u.scheme in ("mailto",):
                continue
            root, path = dist / site, u.path
            if u.scheme in ("http", "https"):
                other = next((s for s, bases in SITES.items() if any(url.startswith(b) for b in bases)), None)
                if other is None:
                    # <a> and social-card <meta> only link; <img>, <script>, <link> load
                    kind = links if tag == "a" or attr == "content" else loads
                    kind[u.hostname].add(f"{f.relative_to(dist)}: {url}")
                    continue
                root = dist / other
            elif u.scheme:
                errors.append(f"{f.relative_to(dist)}: odd URL {url}")
                continue
            if not path and u.fragment:
                ids, where = page.ids, f
            else:
                if not path.startswith("/"):
                    path = "/" + str(f.parent.relative_to(dist / site)).replace("\\", "/").strip(".") + "/" + path
                where = target_file(root, path)
                checked += 1
                if where is None:
                    errors.append(f"{f.relative_to(dist)}: {tag}[{attr}] {url} -> missing")
                    continue
                ids = parsed[where].ids if where in parsed else set()
            if u.fragment and where.suffix == ".html" and u.fragment not in ids:
                errors.append(f"{f.relative_to(dist)}: {url} -> no id #{u.fragment}")
    # text files: any URL in CSS/JS is a load
    for f in list((dist).rglob("*.css")) + list(dist.rglob("*.js")):
        for m in re.finditer(r"https?://[^\s\"')]+", f.read_text(encoding="utf-8")):
            host = urlparse(m.group(0)).hostname
            if host not in ("www.w3.org",):
                loads[host].add(f"{f.relative_to(dist)}: {m.group(0)}")
    print(f"pages: {len(parsed)}, internal links checked: {checked}, problems: {len(errors)}")
    for e in errors:
        print("  ERROR", e)
    print("hosts a page loads from or calls (other than itself):")
    for h, refs in sorted(loads.items()):
        print(f"  {h}: {len(refs)}")
        for r in sorted(refs)[:3]:
            print(f"      {r}")
    print("hosts only linked to:")
    for h, refs in sorted(links.items()):
        print(f"  {h}: {len(refs)}")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
