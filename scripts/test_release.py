#!/usr/bin/env python3
"""Tests for release.py: python scripts/test_release.py (no network, no cargo)."""

import hashlib
import json
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release  # noqa: E402


class Release(unittest.TestCase):
    """Works on a copy of the files that hold the version."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)  # git objects are read-only
        files = ["Cargo.toml", "Cargo.lock", "CHANGELOG.md", release.METAINFO, release.PKGBUILD, release.FFMPEG_PIN]
        files += [release.SOURCE_LIST, release.APPIMAGE_LIST, release.APPIMAGE_SCRIPT]
        files += [str(p.relative_to(release.ROOT)) for p in release.ROOT.glob("crates/*/Cargo.toml")]
        for f in files:
            (self.root / f).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(release.ROOT / f, self.root / f)

    def changelog(self, text):
        release.write("CHANGELOG.md", text, self.root)

    def test_the_repository_is_consistent(self):
        self.assertEqual(release.check()[0], [])

    def test_set_changes_every_copy(self):
        for version in ("2.0.0-rc.1", "2.0.0", "2.0.1-beta.12"):
            self.changelog(f"# Changelog\n\n## {version} (2027-01-02)\n\nNews.\n")
            release.set_version(version, "2027-01-02", self.root)
            self.assertEqual(release.check(f"v{version}", self.root), ([], []))
        meta = release.read(release.METAINFO, self.root)
        self.assertIn('<release version="2.0.1~beta.12" date="2027-01-02" type="development"/>', meta)
        self.assertIn('<release version="2.0.0" date="2027-01-02" type="stable"/>', meta)
        pkg = release.read(release.PKGBUILD, self.root)
        self.assertIn("\npkgver=2.0.1beta12\n", pkg)
        self.assertIn("\n_version=2.0.1-beta.12\n", pkg)
        # Nothing but the workspace's own crates moved in the lock file.
        old = release.read("Cargo.lock").replace(release.cargo_version(), "X")
        new = release.read("Cargo.lock", self.root).replace("2.0.1-beta.12", "X")
        self.assertEqual(old, new)

    def test_setting_the_same_version_twice_keeps_one_entry(self):
        release.set_version("2.0.0", "2027-01-02", self.root)
        release.set_version("2.0.0", "2027-01-03", self.root)
        meta = release.read(release.METAINFO, self.root)
        self.assertEqual(meta.count('version="2.0.0"'), 1)
        self.assertIn("2027-01-03", meta)

    def test_bad_versions_are_refused(self):
        for bad in ("1.0", "v1.0.0", "1.0.0-rc", "1.0.0rc1", "1.0.0-rc.1+x", "", "1.0.0\n"):
            with self.assertRaises(release.Problem, msg=bad):
                release.set_version(bad, "2027-01-02", self.root)

    def test_a_wrong_tag_fails(self):
        version = release.cargo_version(self.root)
        self.assertEqual(release.check(f"v{version}", self.root)[0], [])
        for tag in (version, "v0.0.1", f"v{version}.1", f"V{version}", ""):
            self.assertEqual(len(release.check(tag, self.root)[0]), 1, tag)

    def test_every_stale_copy_is_reported(self):
        text = release.read("Cargo.toml", self.root)
        release.write("Cargo.toml", text.replace(release.cargo_version(self.root), "9.9.9"), self.root)
        errors = "\n".join(release.check(None, self.root)[0])
        for where in ("Cargo.lock, void-editor", "metainfo, newest", "metainfo, release type", "pkgver", "_version", "CHANGELOG"):
            self.assertIn(where, errors)

    def test_notes_are_the_matching_section_only(self):
        self.changelog(
            "# Changelog\n\n## 1.0.0 (2027-02-01)\n\n- final\n\n### Fixes\n\n- one\n\n"
            "## 1.0.0-rc.10\n\n- ten\n\n## 1.0.0-rc.1 (unreleased)\n\n- first\n"
        )
        section = lambda v: release.changelog_section(v, self.root)[1]
        self.assertEqual(section("1.0.0"), "- final\n\n### Fixes\n\n- one")
        self.assertEqual(section("1.0.0-rc.1"), "- first")
        self.assertEqual(section("1.0.0-rc.10"), "- ten")
        for absent in ("1.0", "1.0.0-rc", "1.0.1", "1a0.0"):
            with self.assertRaises(release.Problem):
                section(absent)
        self.changelog("## 1.0.0\n\n## 0.9.0\n\n- old\n")
        with self.assertRaises(release.Problem):
            section("1.0.0")

    def test_notes_name_the_files(self):
        self.changelog("## 1.0.0-rc.1\n\n- first\n\n## 1.0.0\n\n- final\n")
        pre = release.release_notes("1.0.0-rc.1", "2.28", self.root)
        self.assertIn("pre-release", pre)
        self.assertIn("void-editor-1.0.0-rc.1-x86_64.AppImage", pre)
        self.assertIn("glibc 2.28 or newer", pre)
        self.assertIn("ffmpeg-9.1.tar.xz", pre)
        self.assertNotIn("This is a pre-release", release.release_notes("1.0.0", None, self.root))

    def test_checksums_cover_every_file_but_themselves(self):
        d = self.root / "files"
        d.mkdir()
        (d / "b.zip").write_bytes(b"bb")
        (d / "a.txt").write_bytes(b"a")
        for _ in range(2):  # again with SHA256SUMS present
            text = release.checksums(d)
            want = f"{hashlib.sha256(b'a').hexdigest()}  a.txt\n{hashlib.sha256(b'bb').hexdigest()}  b.zip\n"
            self.assertEqual(text, want)
            self.assertEqual((d / "SHA256SUMS").read_bytes().decode(), want)
        with self.assertRaises(release.Problem):
            release.checksums(self.root / "crates")

    def test_an_ffmpeg_source_with_another_hash_is_refused(self):
        pin = json.loads(release.read(release.FFMPEG_PIN, self.root))

        def download(content):
            def run(cmd, check):
                Path(cmd[cmd.index("-o") + 1]).write_bytes(content)

            return mock.patch.object(release.subprocess, "run", run)

        out = self.root / "out"
        with download(b"something else"), self.assertRaises(release.Problem):
            release.ffmpeg_source(out, self.root)
        self.assertEqual(list(out.iterdir()), [])
        pin["source_sha256"] = hashlib.sha256(b"good").hexdigest()
        release.write(release.FFMPEG_PIN, json.dumps(pin), self.root)
        with download(b"good"):
            self.assertEqual(release.ffmpeg_source(out, self.root).read_bytes(), b"good")

    def test_the_appimage_and_windows_use_the_same_ffmpeg_source(self):
        pin = json.loads(release.read(release.FFMPEG_PIN))
        lines = [l.split() for l in release.read("packaging/appimage/sources.txt").splitlines() if l[:1] != "#"]
        for l in lines:
            self.assertEqual(len(l), 6, l)
            self.assertIn(l[3], ("bundled", "build"))
            self.assertRegex(l[4], r"^[0-9a-f]{64}$")
            self.assertTrue(l[5].startswith("https://"))
        ffmpeg = next(l for l in lines if l[0] == "ffmpeg")
        self.assertEqual((ffmpeg[1], ffmpeg[4]), (pin["version"], pin["source_sha256"]))

    def test_every_listed_source_is_pinned(self):
        data = release.source_list(self.root)
        entries = [e for group, _ in release.SOURCE_GROUPS for e in data[group]]
        for e in entries:
            self.assertIn(e["match"], ("exact", "best"), e)
            self.assertTrue(e["license"], e)
            self.assertTrue(e["url"].startswith("https://"), e)
            if "commit" in e:
                self.assertRegex(e["commit"], r"^[0-9a-f]{40}$")
                self.assertRegex(e["tar_sha256"], r"^[0-9a-f]{64}$")
            else:
                self.assertRegex(e["sha256"], r"^[0-9a-f]{64}$")
        names = [release.source_file_name(e) for e in entries]
        self.assertEqual(len(set(names)), len(names))
        for name in names:
            self.assertRegex(name, r"^src-[A-Za-z0-9._-]+$")

    def test_the_manifest_lists_every_library(self):
        data = release.source_list(self.root)
        entries = [e for group, _ in release.SOURCE_GROUPS for e in data[group]]
        hashes = {release.source_file_name(e): "ab" * 32 for e in entries}
        text = release.source_manifest(data, hashes, self.root)
        self.assertEqual(text.count("\n  file:     src-"), len(entries))
        self.assertIn("--enable-libx264", text)
        self.assertIn("./configure --prefix=", text)
        for name, *_ in release.appimage_sources(self.root):
            self.assertIn(f"\n{name} ", text)

    def test_a_source_list_for_another_ffmpeg_build_is_refused(self):
        pin = json.loads(release.read(release.FFMPEG_PIN, self.root))
        pin["build"] = "9.2-full_build-www.gyan.dev"
        release.write(release.FFMPEG_PIN, json.dumps(pin), self.root)
        with self.assertRaises(release.Problem):
            release.source_list(self.root)
        self.assertIn("update the versions and hashes", "\n".join(release.check(None, self.root)[0]))

    def test_a_library_source_with_another_hash_is_refused(self):
        def run(cmd, check):
            Path(cmd[cmd.index("-o") + 1]).write_bytes(b"something else")

        entry = {"name": "x", "version": "1", "url": "https://example.org/x-1.tar.gz", "sha256": "0" * 64}
        with mock.patch.object(release.subprocess, "run", run), self.assertRaises(release.Problem):
            release.fetch_source(entry, self.root)
        self.assertEqual(list(self.root.glob("src-*")), [])

    def test_a_git_source_is_archived_into_a_relative_folder(self):
        repo = self.root / "repo"
        git = ["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@example.org", "-c", "commit.gpgsign=false"]
        repo.mkdir()
        release.subprocess.run([*git, "init", "-q"], check=True)
        (repo / "a.txt").write_bytes(b"one\n")
        release.subprocess.run([*git, "add", "a.txt"], check=True)
        release.subprocess.run([*git, "commit", "-q", "-m", "a"], check=True)
        head = release.subprocess.run([*git, "rev-parse", "HEAD"], check=True, capture_output=True, text=True)
        entry = {"name": "x", "version": "1", "url": repo.as_uri(), "commit": head.stdout.strip()}
        cwd = os.getcwd()
        self.addCleanup(os.chdir, cwd)
        os.chdir(self.root)
        first = release.fetch_source(entry, "out", pin=True).read_bytes()
        # The same bytes again, checked against the hash just pinned.
        self.assertEqual(release.fetch_source(entry, "out").read_bytes(), first)
        entry["tar_sha256"] = "0" * 64
        with self.assertRaises(release.Problem):
            release.fetch_source(entry, "other")
        self.assertEqual(list((self.root / "other").glob("*")), [])
        os.chdir(cwd)


if __name__ == "__main__":
    unittest.main()
