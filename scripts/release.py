#!/usr/bin/env python3
"""Release helpers. Python 3.9+, standard library only. Nothing is published.

    python scripts/release.py version               the version in Cargo.toml
    python scripts/release.py set 1.0.0-rc.2        change it everywhere
    python scripts/release.py check [--tag v1.2.3]  every copy agrees (and the tag)
    python scripts/release.py notes [--out FILE]    release notes from CHANGELOG.md
    python scripts/release.py checksums DIR         write DIR/SHA256SUMS
    python scripts/release.py ffmpeg-source DIR     fetch and verify the FFmpeg source
    python scripts/release.py licenses DIR          collect the crates' licence files
    python scripts/release.py sources DIR           fetch and verify the libraries' sources,
                                                    write DIR/SOURCE-MANIFEST.txt

`workspace.package.version` in Cargo.toml is the only version to edit, and
`set` edits it. The program, the Windows exe's version information, the zip and
the installer read it when they are built. Files that other tools read as they
are (Cargo.lock, the AppStream metainfo, the PKGBUILDs) hold a copy that `set`
writes and `check` compares; the release workflow fails when `check` does.
"""

import argparse
import concurrent.futures
import datetime
import gzip
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO_URL = "https://github.com/NothingGaming12/Void-Editor"
METAINFO = "packaging/linux/io.github.nothinggaming12.voideditor.metainfo.xml"
PKGBUILD = "packaging/aur/PKGBUILD"
FFMPEG_PIN = "packaging/ffmpeg-windows.json"
# Sources of the libraries inside the binaries (docs/RELEASING.md).
SOURCE_LIST = "packaging/third-party-sources.json"
APPIMAGE_LIST = "packaging/appimage/sources.txt"
APPIMAGE_SCRIPT = "scripts/build-appimage-portable.sh"
# The groups of SOURCE_LIST, with their headings in the manifest.
SOURCE_GROUPS = (
    ("windows_ffmpeg", "Compiled into the FFmpeg DLLs and programs of the Windows packages"),
    ("windows_package", "Rubber Band and its libraries in the Windows packages (built with vcpkg)"),
    ("appimage_runtime", "In the AppImage's own start-up program (the AppImage runtime)"),
)

VERSION = re.compile(r"\d+\.\d+\.\d+(-(alpha|beta|rc)\.\d+)?")
CARGO_VERSION = re.compile(r'(?ms)(^\[workspace\.package\]\n(?:(?!\[).*\n)*?version = ")([^"]+)(")')
LICENSE_FILE = re.compile(r"(?i)^(un)?(licen[sc]e|copying|copyright|notice|patents|authors)")


class Problem(Exception):
    """Something the person running the script has to fix."""


def read(path, root=None):
    return ((root or ROOT) / path).read_text(encoding="utf-8")


def write(path, text, root=None):
    # Bytes, so Windows does not turn line ends into CRLF.
    ((root or ROOT) / path).write_bytes(text.encode("utf-8"))


# ------------------------------------------------------------------- version


def is_prerelease(version):
    return "-" in version


def appstream_version(version):
    """AppStream orders `1.0.0~rc.1` before `1.0.0`; with `-` it would not."""
    return version.replace("-", "~")


def pacman_version(version):
    """pacman allows no `-`, and orders `1.0.0rc1` before `1.0.0`."""
    core, _, pre = version.partition("-")
    return core + pre.replace(".", "")


def cargo_version(root=None):
    m = CARGO_VERSION.search(read("Cargo.toml", root))
    if not m:
        raise Problem("Cargo.toml has no workspace.package.version")
    return m.group(2)


def workspace_crates(root=None):
    names = []
    for manifest in sorted(((root or ROOT) / "crates").glob("*/Cargo.toml")):
        text = manifest.read_text(encoding="utf-8")
        name = re.search(r'(?m)^name = "([^"]+)"', text).group(1)
        names.append((name, re.search(r"(?m)^version\.workspace = true$", text) is not None))
    return names


def lock_entry(name):
    return re.compile(r'(\[\[package\]\]\nname = "%s"\nversion = ")([^"]+)(")' % re.escape(name))


def release_line(version, date):
    kind = "development" if is_prerelease(version) else "stable"
    return f'<release version="{appstream_version(version)}" date="{date}" type="{kind}"/>'


def set_version(version, date, root=None):
    if not VERSION.fullmatch(version):
        raise Problem(f"{version!r} is not a version like 1.2.3 or 1.2.3-rc.1 (alpha, beta or rc)")
    write("Cargo.toml", CARGO_VERSION.sub(rf"\g<1>{version}\g<3>", read("Cargo.toml", root), count=1), root)

    lock = read("Cargo.lock", root)
    for name, _ in workspace_crates(root):
        lock = lock_entry(name).sub(rf"\g<1>{version}\g<3>", lock)
    write("Cargo.lock", lock, root)

    # Newest first. Setting the same version again only moves its date.
    meta = read(METAINFO, root)
    same = re.compile(r' *<release version="%s"[^>]*/>\n' % re.escape(appstream_version(version)))
    meta = same.sub("", meta)
    meta = meta.replace("  <releases>\n", f"  <releases>\n    {release_line(version, date)}\n", 1)
    write(METAINFO, meta, root)

    pkg = read(PKGBUILD, root)
    pkg = re.sub(r"(?m)^pkgver=.*$", f"pkgver={pacman_version(version)}", pkg)
    pkg = re.sub(r"(?m)^_version=.*$", f"_version={version}", pkg)
    pkg = re.sub(r"(?m)^pkgrel=.*$", "pkgrel=1", pkg)
    # The old release's checksum would be wrong: `updpkgsums` fills it in.
    pkg = re.sub(r"(?m)^sha256sums=.*$", "sha256sums=('SKIP')", pkg)
    write(PKGBUILD, pkg, root)


def check(tag=None, root=None):
    """(errors, warnings) about the version's copies, and the tag if given."""
    errors, warnings = [], []
    version = cargo_version(root)

    def same(where, found, want):
        if found != want:
            errors.append(f"{where}: {found or 'missing'}, expected {want}")

    if not VERSION.fullmatch(version):
        errors.append(f"Cargo.toml: {version!r} is not a version like 1.2.3 or 1.2.3-rc.1")
    if tag is not None:
        same("git tag", tag, f"v{version}")
    lock = read("Cargo.lock", root)
    for name, inherits in workspace_crates(root):
        if not inherits:
            errors.append(f"crate {name}: use `version.workspace = true`")
        m = lock_entry(name).search(lock)
        same(f"Cargo.lock, {name}", m and m.group(2), version)

    m = re.search(r'<release version="([^"]+)"[^>]*type="([^"]+)"', read(METAINFO, root))
    same("AppStream metainfo, newest release", m and m.group(1), appstream_version(version))
    same("AppStream metainfo, release type", m and m.group(2), "development" if is_prerelease(version) else "stable")

    pkg = read(PKGBUILD, root)
    for key, want in (("pkgver", pacman_version(version)), ("_version", version)):
        m = re.search(rf"(?m)^{key}=(.*)$", pkg)
        same(f"{PKGBUILD}, {key}", m and m.group(1), want)

    try:
        source_list(root)
    except Problem as e:
        errors.append(str(e))

    try:
        heading, _ = changelog_section(version, root)
        if "unreleased" in heading.lower():
            warnings.append(f"CHANGELOG.md still says {heading!r}: put the date there before the tag")
    except Problem as e:
        errors.append(str(e))
    return errors, warnings


# --------------------------------------------------------------------- notes


def changelog_section(version, root=None):
    """(heading, body) of `## <version>` in CHANGELOG.md, exactly that version."""
    lines = read("CHANGELOG.md", root).splitlines()
    start = next((i for i, l in enumerate(lines) if re.match(rf"## \[?{re.escape(version)}\]?(\s|$)", l)), None)
    if start is None:
        raise Problem(f"CHANGELOG.md has no section `## {version}`")
    end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith("## ")), len(lines))
    body = "\n".join(lines[start + 1 : end]).strip()
    if not body:
        raise Problem(f"CHANGELOG.md's section `## {version}` is empty")
    return lines[start], body


def release_notes(version, min_glibc=None, root=None):
    _, body = changelog_section(version, root)
    pin = json.loads(read(FFMPEG_PIN, root))
    source = pin["source_url"].rsplit("/", 1)[1]
    glibc = f" Needs glibc {min_glibc} or newer." if min_glibc else ""
    early = "**This is a pre-release.** Keep copies of projects you care about.\n\n" if is_prerelease(version) else ""
    return f"""{early}{body}

## Downloads

| System | File |
|---|---|
| Windows 10/11, installer | `void-editor-{version}-windows-x64-setup.exe` |
| Windows 10/11, portable | `void-editor-{version}-windows-x64.zip` |
| Linux | `void-editor-{version}-x86_64.AppImage`.{glibc} |

A 64-bit processor with AVX2 (2013 or newer) is needed. The Windows files are not code-signed, so Windows may warn about them. `SHA256SUMS` lists the checksum of every file: `sha256sum -c --ignore-missing SHA256SUMS`, or `Get-FileHash` on Windows.

## Licences and source code

Void Editor is licensed under GPL-3.0-or-later (`LICENSE`). `THIRD-PARTY-LICENSES.md` lists what it is built from and `void-editor-{version}-licenses.tar.gz` holds the licence texts.

- `{source}`: the source of the FFmpeg {pin["version"]} in the Windows files (commit {pin["commit"][:10]}). `ffmpeg-{pin["version"]}-windows-build-configuration.txt`: how its builder configured it.
- `void-editor-{version}-appimage-sources.tar`: the sources of FFmpeg and the other libraries built for the AppImage, with the build scripts.
- `src-*`: the sources of the libraries compiled into the Windows FFmpeg, of Rubber Band and its libraries in the Windows packages, and of the AppImage runtime. `SOURCE-MANIFEST.txt` lists every library with its version, licence, origin and checksum.
"""


# ------------------------------------------------------------ release files


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()


def checksums(folder):
    """DIR/SHA256SUMS over every file in DIR, in `sha256sum` format."""
    folder = Path(folder)
    files = sorted(p for p in folder.iterdir() if p.is_file() and p.name != "SHA256SUMS")
    if not files:
        raise Problem(f"{folder} holds no files")
    text = "".join(f"{sha256(p)}  {p.name}\n" for p in files)
    (folder / "SHA256SUMS").write_bytes(text.encode())
    return text


def ffmpeg_source(folder, root=None):
    """Download the source of the bundled Windows FFmpeg; refuse another hash."""
    pin = json.loads(read(FFMPEG_PIN, root))
    out = Path(folder) / pin["source_url"].rsplit("/", 1)[1]
    out.parent.mkdir(parents=True, exist_ok=True)
    if not (out.is_file() and sha256(out) == pin["source_sha256"]):
        part = out.with_name(out.name + ".part")
        curl(pin["source_url"], part)
        got = sha256(part)
        if got != pin["source_sha256"]:
            part.unlink()
            raise Problem(f"{pin['source_url']} has SHA-256 {got}, expected {pin['source_sha256']}")
        part.replace(out)
    return out


def curl(url, out):
    cmd = ["curl", "-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "5"]
    subprocess.run([*cmd, "-o", str(out), url], check=True)


def source_file_name(entry):
    """The release file of one entry of SOURCE_LIST."""
    # GitHub renames release files with other characters in their names.
    stem = "src-" + re.sub(r"[^A-Za-z0-9._-]+", "-", f"{entry['name']}-{entry['version']}").strip("-")
    if "commit" in entry:
        return stem + ".tar.gz"
    suffix = re.search(r"(\.src)?\.tar\.(gz|xz|bz2|zst)$", entry["url"])
    return stem + suffix.group(0)


def git_tar(url, commit, name, out):
    """`git archive` of one commit: the same bytes on every system."""
    out = Path(out).resolve()  # git runs in the temporary folder
    with tempfile.TemporaryDirectory() as tmp:
        # No setting of this machine may change line ends or abbreviations.
        env = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0"}
        settings = ("core.autocrlf=false", "core.eol=lf", "core.abbrev=12", f"core.attributesFile={os.devnull}")
        git = ["git", "-C", tmp, *(arg for s in settings for arg in ("-c", s))]
        subprocess.run([*git, "init", "-q", "--bare"], check=True, env=env)
        for attempt in (1, 2, 3):
            fetch = subprocess.run([*git, "fetch", "-q", "--depth", "1", "--no-tags", url, commit], env=env)
            if fetch.returncode == 0:
                break
            if attempt == 3:
                raise Problem(f"could not fetch {commit} from {url}")
        archive = ["-c", "tar.umask=0022", "archive", "--format=tar", f"--prefix={name}/", "-o", str(out), commit]
        subprocess.run([*git, *archive], check=True, env=env)


def fetch_source(entry, folder, pin=False):
    """Download one source into `folder` and check its hash. With `pin`, fill in
    a missing hash instead. A git source's hash is that of the uncompressed tar,
    because compressed bytes depend on the zlib that wrote them."""
    out = Path(folder) / source_file_name(entry)
    out.parent.mkdir(parents=True, exist_ok=True)
    part = out.with_name(out.name + ".part")
    key = "tar_sha256" if "commit" in entry else "sha256"
    if "commit" in entry:
        git_tar(entry["url"], entry["commit"], entry["name"], part)
    else:
        curl(entry["url"], part)
    got = sha256(part)
    if pin and not entry.get(key):
        entry[key] = got
    if got != entry.get(key):
        part.unlink()
        raise Problem(f"{entry['name']}: {entry['url']} has SHA-256 {got}, expected {entry.get(key)}")
    if "commit" in entry:
        with open(part, "rb") as tar, open(out, "wb") as raw:
            with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0, compresslevel=6) as gz:
                shutil.copyfileobj(tar, gz)
        part.unlink()
    else:
        part.replace(out)
    return out


def source_list(root=None):
    """SOURCE_LIST, refused when it describes another FFmpeg build than the pin."""
    data = json.loads(read(SOURCE_LIST, root))
    pin = json.loads(read(FFMPEG_PIN, root))
    if data["ffmpeg_build"] != pin["build"]:
        raise Problem(
            f"{SOURCE_LIST} lists the libraries of FFmpeg {data['ffmpeg_build']}, but {FFMPEG_PIN} "
            f"pins {pin['build']}: update the versions and hashes (docs/RELEASING.md)"
        )
    return data


def appimage_sources(root=None):
    """(name, version, licence, sha256, url) of what the AppImage bundles."""
    rows = [line.split() for line in read(APPIMAGE_LIST, root).splitlines() if not line.startswith("#")]
    return [(r[0], r[1], r[2], r[4], r[5]) for r in rows if r and r[3] == "bundled"]


def appimage_configure(root=None):
    """The FFmpeg configure command of the AppImage, as its build script has it."""
    m = re.search(r"(?ms)^build_ffmpeg\(\) \{\n\s*(\./configure.*?)\s*\|\|$", read(APPIMAGE_SCRIPT, root))
    if not m:
        raise Problem(f"{APPIMAGE_SCRIPT} has no FFmpeg configure command")
    return m.group(1)


def source_manifest(data, hashes, root=None):
    """SOURCE-MANIFEST.txt. `hashes` maps a release file to its SHA-256."""
    pin = json.loads(read(FFMPEG_PIN, root))
    version = cargo_version(root)
    out = [
        f"Source code of the libraries in Void Editor {version}",
        "",
        "Every file named here is on the same release page as this one, or inside",
        f"void-editor-{version}-appimage-sources.tar where said.",
        "",
        "match = exact: the version is stated by the builder of the binary, found",
        "in the binary itself, or is the pin our own build uses.",
        "match = best: the library is in the binary, but its exact version could not",
        "be proven; this is the version that fits the build's date.",
        "",
        "Not included: patches or build scripts of the Windows FFmpeg's builder",
        "(gyan.dev), which are not published with that build; the runtime libraries",
        "of the compiler (GCC and MinGW-w64, under their runtime exceptions) and of",
        "Microsoft Visual C++; Rust crates (from crates.io, see Cargo.lock), among",
        "them whisper.cpp as vendored by whisper-rs-sys (MIT).",
        "",
        "== FFmpeg in the Windows packages ==",
        f"build:    {pin['build']}",
        f"commit:   {pin['commit']}",
        f"upstream: {pin['source_url']}",
        f"file:     {pin['source_url'].rsplit('/', 1)[1]}",
        f"sha256:   {pin['source_sha256']}",
        "",
        "configure:",
        "  " + " ".join(data["windows_configure"]),
        "",
        "== FFmpeg in the AppImage ==",
        "configure:",
        "  " + re.sub(r"\s*\\\n\s*", " ", appimage_configure(root)),
    ]
    for group, title in SOURCE_GROUPS:
        out += ["", f"== {title} =="]
        for e in data[group]:
            name = source_file_name(e)
            out += ["", f"{e['name']} {e['version']}", f"  licence:  {e['license']}", f"  match:    {e['match']}"]
            out += [f"  upstream: {e['url']}"]
            if "commit" in e:
                out += [f"  commit:   {e['commit']}"]
            out += [f"  file:     {name}", f"  sha256:   {hashes[name]}"]
    out += ["", f"== Built for the AppImage (inside void-editor-{version}-appimage-sources.tar) =="]
    for name, ver, licence, digest, url in appimage_sources(root):
        inner = f"{name}-{ver}.tar.{url.rsplit('.', 1)[1]}"
        out += ["", f"{name} {ver}", f"  licence:  {licence}", "  match:    exact", f"  upstream: {url}"]
        out += [f"  file:     {inner}", f"  sha256:   {digest}"]
    return "\n".join(out) + "\n"


def sources(folder, only=None, root=None):
    """Fetch every source of SOURCE_LIST into `folder` and write the manifest.
    `only` (names) fetches a few and writes no manifest, for trying it out."""
    data = source_list(root)
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    entries = [e for group, _ in SOURCE_GROUPS for e in data[group]]
    if only:
        unknown = sorted(set(only) - {e["name"] for e in entries})
        if unknown:
            raise Problem(f"not in {SOURCE_LIST}: {', '.join(unknown)}")
        entries = [e for e in entries if e["name"] in only]
    hashes, errors = {}, []
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        jobs = [pool.submit(fetch_source, e, folder) for e in entries]
        for job in concurrent.futures.as_completed(jobs):
            try:
                out = job.result()
                hashes[out.name] = sha256(out)
            except (Problem, subprocess.CalledProcessError) as e:
                errors.append(str(e))
    if errors:
        raise Problem("\n".join(sorted(errors)))
    if not only:
        (folder / "SOURCE-MANIFEST.txt").write_bytes(source_manifest(data, hashes, root).encode())
    return len(hashes)


def license_files(crate_dir):
    """Licence files in a crate's root, its `licenses` folder, or one level of vendored code."""
    found = [p for p in crate_dir.iterdir() if p.is_file() and LICENSE_FILE.match(p.name)]
    for sub in (p for p in crate_dir.iterdir() if p.is_dir()):
        everything = LICENSE_FILE.match(sub.name)
        found += [p for p in sub.iterdir() if p.is_file() and (everything or LICENSE_FILE.match(p.name))]
    return sorted(found)


def licenses(folder, root=None):
    """Copy each dependency's licence files to DIR/<crate>-<version>/.

    Covers every crate in the dependency graph of the Linux and Windows
    builds, including build-time and test-only ones. INDEX.txt lists each with
    its licence and says which crates ship no licence file.
    """
    root, folder = root or ROOT, Path(folder)
    packages = {}
    for target in ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"):
        cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target]
        meta = json.loads(subprocess.run(cmd, cwd=root, check=True, stdout=subprocess.PIPE).stdout)
        used = {n["id"] for n in meta["resolve"]["nodes"]}
        packages.update({p["id"]: p for p in meta["packages"] if p["id"] in used and p["source"]})
    index, missing = [], 0
    for p in sorted(packages.values(), key=lambda p: (p["name"], p["version"])):
        crate_dir = Path(p["manifest_path"]).parent
        files = license_files(crate_dir)
        name = f"{p['name']}-{p['version']}"
        for f in files:
            dest = folder / name / f.relative_to(crate_dir)
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(f, dest)
        note = "" if files else "  (the crate ships no licence file)"
        missing += not files
        index.append(f"{name}: {p['license'] or 'see its licence file'}  {p['repository'] or ''}{note}".rstrip())
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "INDEX.txt").write_bytes(("\n".join(index) + "\n").encode())
    return len(packages), missing


# ---------------------------------------------------------------------- main


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("version")
    p = sub.add_parser("set")
    p.add_argument("version")
    p.add_argument("--date", default=datetime.date.today().isoformat())
    p = sub.add_parser("check")
    p.add_argument("--tag")
    p = sub.add_parser("notes")
    p.add_argument("--out")
    p.add_argument("--min-glibc")
    for name in ("checksums", "ffmpeg-source", "licenses"):
        sub.add_parser(name).add_argument("dir")
    p = sub.add_parser("sources")
    p.add_argument("dir")
    p.add_argument("--only", nargs="+", metavar="NAME")
    a = ap.parse_args(argv)

    if a.cmd == "version":
        print(cargo_version())
    elif a.cmd == "set":
        set_version(a.version, a.date)
        print(f"version is now {a.version}; add a CHANGELOG.md section `## {a.version}` if there is none")
    elif a.cmd == "check":
        errors, warnings = check(a.tag)
        for w in warnings:
            print(f"warning: {w}", file=sys.stderr)
        for e in errors:
            print(f"error: {e}", file=sys.stderr)
        if errors:
            return 1
        print(f"version {cargo_version()} is the same everywhere" + (f" and matches {a.tag}" if a.tag else ""))
    elif a.cmd == "notes":
        text = release_notes(cargo_version(), a.min_glibc)
        if a.out:
            Path(a.out).write_bytes(text.encode("utf-8"))
        else:
            sys.stdout.buffer.write(text.encode("utf-8"))
    elif a.cmd == "checksums":
        print(checksums(a.dir), end="")
    elif a.cmd == "ffmpeg-source":
        print(ffmpeg_source(a.dir))
    elif a.cmd == "sources":
        print(f"{sources(a.dir, a.only)} source files verified")
    elif a.cmd == "licenses":
        total, missing = licenses(a.dir)
        print(f"{total} crates, {missing} without a licence file of their own")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Problem as e:
        sys.exit(f"error: {e}")
