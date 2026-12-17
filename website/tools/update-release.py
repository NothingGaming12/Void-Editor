#!/usr/bin/env python3
"""Bring website/release.json up to date with the newest GitHub release.

    python website/tools/update-release.py           # rewrite release.json if a newer release exists
    python website/tools/update-release.py --check   # only report; exit 1 if release.json is out of date
    python website/tools/update-release.py --from-json saved.json   # use a saved API answer (offline)

The landing page's version, dates, file names and sizes are read from
release.json when the site is built (build.py), so after a release this file
has to change and the site has to be rebuilt; see website/README.md, "After
each release". This script only *reads* GitHub's public API
(api.github.com/repos/NothingGaming12/Void-Editor/releases/latest): no token,
no account, nothing is changed on GitHub. Python 3 standard library only.

Exit codes: 0 up to date (or updated), 1 out of date (--check), 2 error.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

WEB = Path(__file__).resolve().parent.parent
RELEASE_JSON = WEB / "release.json"
CHANGELOG = WEB.parent / "CHANGELOG.md"
API = "https://api.github.com/repos/NothingGaming12/Void-Editor/releases/latest"

# release.json key -> file name pattern (the same patterns as src/landing/js/main.js)
PATTERNS = {
    "setup": r"^void-editor-(.+)-windows-x64-setup\.exe$",
    "zip": r"^void-editor-(.+)-windows-x64\.zip$",
    "appimage": r"^void-editor-(.+)-x86_64\.AppImage$",
    "sums": r"^SHA256SUMS$",
    "manifest": r"^SOURCE-MANIFEST\.txt$",
    "sources": r"^void-editor-(.+)-third-party-sources\.tar$",
    "appimage_sources": r"^void-editor-(.+)-appimage-sources\.tar$",
}
REQUIRED = ("setup", "zip", "appimage", "sums")


def fail(msg: str) -> None:
    print(f"update-release: error: {msg}", file=sys.stderr)
    sys.exit(2)


def fetch() -> dict:
    req = urllib.request.Request(
        API, headers={"Accept": "application/vnd.github+json", "User-Agent": "void-editor-site-update-release"}
    )
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            return json.load(r)
    except urllib.error.HTTPError as e:
        fail(f"GitHub answered {e.code} for {API}" + (" (rate limit? try again in an hour)" if e.code == 403 else ""))
    except (urllib.error.URLError, TimeoutError, OSError) as e:
        fail(f"could not reach GitHub: {e}")


def from_release(rel: dict, old: dict) -> dict:
    """The release.json content for this API answer, keeping the file's comment."""
    if rel.get("draft") or rel.get("prerelease"):
        fail(f"the latest release {rel.get('tag_name')} is a draft or pre-release")
    version = str(rel.get("tag_name", "")).removeprefix("v")
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        fail(f"unexpected tag name {rel.get('tag_name')!r}")
    date = str(rel.get("published_at") or rel.get("created_at") or "")[:10]
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", date):
        fail("the release has no publish date")
    assets: dict[str, dict] = {}
    for a in rel.get("assets", []):
        for key, pat in PATTERNS.items():
            m = re.match(pat, a.get("name", ""))
            if m and (m.groups() == () or m.group(1) == version):
                assets[key] = {"name": a["name"], "size": int(a["size"])}
    missing = [k for k in REQUIRED if k not in assets]
    if missing:
        fail(f"release v{version} has no {', '.join(missing)} file yet (still uploading?)")
    out = {}
    if "_comment" in old:
        out["_comment"] = old["_comment"]
    out.update({"version": version, "date": date, "assets": {k: assets[k] for k in PATTERNS if k in assets}})
    return out


def dump(d: dict) -> str:
    """release.json's own layout: one line per field, one line per file."""
    j = lambda v: json.dumps(v, ensure_ascii=False)  # noqa: E731
    lines = ["{"]
    if "_comment" in d:
        lines.append(f'  "_comment": {j(d["_comment"])},')
    lines += [f'  "version": {j(d["version"])},', f'  "date": {j(d["date"])},', '  "assets": {']
    items = list(d["assets"].items())
    for i, (k, a) in enumerate(items):
        comma = "," if i < len(items) - 1 else ""
        lines.append(f'    {j(k)}: {{ "name": {j(a["name"])}, "size": {a["size"]} }}{comma}')
    lines += ["  }", "}"]
    return "\n".join(lines) + "\n"


def comparable(d: dict) -> dict:
    return {k: v for k, v in d.items() if k != "_comment"}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check", action="store_true", help="only report; exit 1 if release.json is out of date")
    ap.add_argument("--from-json", type=Path, help="read the API answer from this file instead of GitHub")
    args = ap.parse_args()

    old = json.loads(RELEASE_JSON.read_text(encoding="utf-8"))
    rel = json.loads(args.from_json.read_text(encoding="utf-8")) if args.from_json else fetch()
    new = from_release(rel, old)

    if comparable(new) == comparable(old):
        print(f"release.json is up to date (v{old['version']}, {old['date']}).")
        return 0

    print(f"release.json: v{old.get('version')} ({old.get('date')}) -> v{new['version']} ({new['date']})")
    for k, a in new["assets"].items():
        before = old.get("assets", {}).get(k)
        if before != a:
            print(f"  {k}: {a['name']} ({a['size']} bytes)")
    has_notes = CHANGELOG.exists() and re.search(
        rf"^## {re.escape(new['version'])} \(", CHANGELOG.read_text(encoding="utf-8"), re.M
    )
    if not has_notes:
        print(f"  note: CHANGELOG.md has no '## {new['version']} (...)' section yet; build.py needs it.")
    if args.check:
        return 1

    tmp = RELEASE_JSON.with_suffix(".json.tmp")
    tmp.write_text(dump(new), encoding="utf-8", newline="\n")
    os.replace(tmp, RELEASE_JSON)
    print(f"wrote {RELEASE_JSON.relative_to(WEB.parent)}; rebuild the site to publish it (see website/README.md).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
