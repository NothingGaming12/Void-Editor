#!/usr/bin/env python3
"""Write the winget and Scoop manifests of a published release. Python 3.9+,
standard library only. Submits nothing (docs/RELEASING.md says how).

    python scripts/make-package-manifests.py v1.0.0 [--out DIR]

Reads the release's SHA256SUMS and publication date from GitHub (the
repository is public, so no sign-in), fills in the templates in
packaging/winget/ and packaging/scoop/, and writes:

    DIR/winget/manifests/n/NothingGaming12/VoidEditor/<version>/*.yaml
        the layout of github.com/microsoft/winget-pkgs
    DIR/scoop/void-editor.json
        for the bucket NothingGaming12/scoop-void

DIR defaults to dist/manifests (a dry run); --out packaging/published writes
the copies that are committed and submitted. Offline, or for a test, give the files
yourself: --sums SHA256SUMS --date 2027-01-02.

Pre-releases are refused: winget does not take them and Scoop's checkver only
follows stable releases. --allow-prerelease writes them anyway, for a dry run.
"""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "NothingGaming12/Void-Editor"
PACKAGE_ID = "NothingGaming12.VoidEditor"
WINGET_DIR = ROOT / "packaging" / "winget"
SCOOP_TEMPLATE = ROOT / "packaging" / "scoop" / "void-editor.json"
TAG = re.compile(r"v(\d+\.\d+\.\d+(-(alpha|beta|rc)\.\d+)?)")
FIELD = re.compile(r"@[A-Z_0-9]+@")


class Problem(Exception):
    """Something the person running the script has to fix."""


def curl(url):
    cmd = ["curl", "-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "3", url]
    run = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if run.returncode != 0:
        raise Problem(f"could not read {url}: {run.stderr.decode(errors='replace').strip()}")
    return run.stdout.decode("utf-8")


def parse_sums(text):
    """{file name: SHA-256} from `sha256sum` output."""
    sums = {}
    for line in text.splitlines():
        m = re.fullmatch(r"([0-9a-fA-F]{64}) [ *](.+)", line.strip())
        if m:
            sums[m.group(2)] = m.group(1).lower()
    return sums


def fill(template, fields):
    out = template
    for key, value in fields.items():
        out = out.replace(f"@{key}@", value)
    left = sorted(set(FIELD.findall(out)))
    if left:
        raise Problem(f"fields left unfilled: {', '.join(left)}")
    return out


def release_data(tag, sums_file=None, date=None):
    """(SHA256SUMS text, release date) of a published release."""
    base = f"https://github.com/{REPO}/releases/download/{tag}"
    sums = Path(sums_file).read_text(encoding="utf-8") if sums_file else curl(f"{base}/SHA256SUMS")
    if not date:
        info = json.loads(curl(f"https://api.github.com/repos/{REPO}/releases/tags/{tag}"))
        if info.get("draft") or not info.get("published_at"):
            raise Problem(f"{tag} is not published yet")
        date = info["published_at"][:10]
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", date):
        raise Problem(f"{date!r} is not a date like 2027-01-02")
    return sums, date


def manifests(tag, sums_text, date):
    """{relative path: text} of every manifest for `tag`."""
    m = TAG.fullmatch(tag)
    if not m:
        raise Problem(f"{tag!r} is not a tag like v1.0.0")
    version = m.group(1)
    base = f"https://github.com/{REPO}/releases/download/{tag}"
    sums = parse_sums(sums_text)
    installer = f"void-editor-{version}-windows-x64-setup.exe"
    zip_name = f"void-editor-{version}-windows-x64.zip"
    for name in (installer, zip_name):
        if name not in sums:
            raise Problem(f"SHA256SUMS of {tag} has no {name}")
    fields = {
        "VERSION": version,
        "RELEASE_DATE": date,
        "RELEASE_URL": f"https://github.com/{REPO}/releases/tag/{tag}",
        "INSTALLER_URL": f"{base}/{installer}",
        "INSTALLER_SHA256": sums[installer].upper(),  # winget's own tools write upper case
        "ZIP_URL": f"{base}/{zip_name}",
        "ZIP_SHA256": sums[zip_name],
    }
    out = {}
    winget = Path("winget/manifests") / PACKAGE_ID[0].lower() / Path(*PACKAGE_ID.split(".")) / version
    for template in sorted(WINGET_DIR.glob(f"{PACKAGE_ID}*.yaml")):
        text = template.read_text(encoding="utf-8")
        # The template's own note is not part of a finished manifest.
        text = re.sub(r"(?m)\A# Template:.*\n", "# Created with scripts/make-package-manifests.py\n", text)
        out[winget / template.name] = fill(text, fields)
    scoop = json.loads(SCOOP_TEMPLATE.read_text(encoding="utf-8"))
    scoop.pop("##", None)
    scoop = json.loads(fill(json.dumps(scoop), fields))
    out[Path("scoop/void-editor.json")] = json.dumps(scoop, indent=4) + "\n"
    check(out, version)
    return out


def check(files, version):
    """What can be checked without winget or Scoop (both Windows-only)."""
    for path, text in files.items():
        if path.suffix == ".json":
            data = json.loads(text)
            if data["version"] != version or not re.fullmatch(r"[0-9a-f]{64}", data["architecture"]["64bit"]["hash"]):
                raise Problem(f"{path}: wrong version or hash")
            continue
        top = dict(re.findall(r"(?m)^([A-Za-z]+): *(.*)$", text))
        for key in ("PackageIdentifier", "PackageVersion", "ManifestType", "ManifestVersion"):
            if key not in top:
                raise Problem(f"{path}: no {key}")
        if top["PackageIdentifier"] != PACKAGE_ID or top["PackageVersion"].strip("'") != version:
            raise Problem(f"{path}: wrong identifier or version")
        if top["ManifestType"] == "installer":
            sha = re.search(r"InstallerSha256: '([0-9A-F]{64})'", text)
            if not sha:
                raise Problem(f"{path}: no InstallerSha256")
        if top["ManifestType"] == "defaultLocale":
            if len(top["ShortDescription"]) > 256:
                raise Problem(f"{path}: ShortDescription is longer than 256 characters")
            tags = re.findall(r"(?m)^  - ([^\n]+)$", text.split("Tags:\n", 1)[1].split("\n" + "Documentations", 1)[0])
            if len(tags) > 16 or any(not re.fullmatch(r"[a-z0-9-]{1,40}", t) for t in tags):
                raise Problem(f"{path}: at most 16 tags, lower case, no spaces")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("tag", help="a published tag, like v1.0.0")
    ap.add_argument("--out", default=str(ROOT / "dist" / "manifests"))
    ap.add_argument("--sums", help="a local SHA256SUMS instead of the release's")
    ap.add_argument("--date", help="the release date (YYYY-MM-DD) instead of the release's")
    ap.add_argument("--allow-prerelease", action="store_true", help="for a dry run only: never submit these")
    a = ap.parse_args(argv)
    if "-" in a.tag and not a.allow_prerelease:
        raise Problem(f"{a.tag} is a pre-release: winget and Scoop get stable releases only (--allow-prerelease for a dry run)")
    sums, date = release_data(a.tag, a.sums, a.date)
    files = manifests(a.tag, sums, date)
    out = Path(a.out)
    for path, text in files.items():
        (out / path).parent.mkdir(parents=True, exist_ok=True)
        (out / path).write_bytes(text.encode("utf-8"))
        print(out / path)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Problem as e:
        sys.exit(f"error: {e}")
