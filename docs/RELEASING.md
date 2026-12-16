# Releasing

Pushing a tag `v1.2.3` or `v1.2.3-rc.1` runs [release.yml](../.github/workflows/release.yml). It builds everything and creates a **draft** release. Nobody but you sees the draft until you publish it by hand.

Commands are the same in bash and PowerShell unless noted. `python` is `python3` on Linux. The examples release `1.0.0-rc.1`.

## What a release holds

| File | From |
|---|---|
| `void-editor-<version>-x86_64.AppImage` | `scripts/build-appimage-portable.sh`, in an AlmaLinux 8 container |
| `void-editor-<version>-windows-x64.zip`, `…-setup.exe` | `scripts/package-windows.ps1 -Installer -Verify` |
| `ffmpeg-<version>.tar.xz` | the source of the FFmpeg in the Windows files, checked against [packaging/ffmpeg-windows.json](../packaging/ffmpeg-windows.json) |
| `ffmpeg-<version>-windows-build-configuration.txt` | how that FFmpeg was built, from the build itself |
| `void-editor-<version>-appimage-sources.tar` | the sources of what the AppImage bundles ([list](../packaging/appimage/sources.txt)) and its build scripts |
| `src-*` (about 140 files, 900 MB) | the source of every library compiled into the Windows FFmpeg, of Rubber Band, libsamplerate, SLEEF and vcpkg's ports, and of the AppImage runtime, each checked against [packaging/third-party-sources.json](../packaging/third-party-sources.json) |
| `SOURCE-MANIFEST.txt` | every library with its version, licence, origin and SHA-256, and the FFmpeg configure lines |
| `void-editor-<version>-licenses.tar.gz` | licence texts: Rust crates, the AppImage's libraries, the Windows package's |
| `LICENSE`, `THIRD-PARTY-LICENSES.md` | the repository |
| `SHA256SUMS` | every file above |

## 1. Bump the version

The version is `workspace.package.version` in `Cargo.toml`. One command changes it and the copies in `Cargo.lock`, the AppStream metainfo and the AUR package:

```sh
git fetch origin
git switch -c release-1.0.0-rc.1 origin/main
python scripts/release.py set 1.0.0-rc.1
```

For a release later than the day you ran it, run it again on the day: it also writes the metainfo's date.

## 2. Changelog

`CHANGELOG.md` needs a section with exactly this version; it becomes the release notes. Put the date where it says `(unreleased)`:

```md
## 1.0.0-rc.1 (2026-12-20)
```

The final `1.0.0` needs its own `## 1.0.0` section: the notes do not include the release candidates' sections.

If dependencies changed, regenerate `THIRD-PARTY-LICENSES.md` too. Check, commit, open a PR and merge it:

```sh
python scripts/release.py check --tag v1.0.0-rc.1
python scripts/release.py notes
git commit -am "Release 1.0.0-rc.1"
git push -u origin release-1.0.0-rc.1
gh pr create --base main --fill
```

## 3. Dry run (when the build changed)

A tag's run can only use caches made on `main`. After changing dependencies or the build, and before the very first release, do a dry run on `main`: it finds problems without a tag and fills the caches.

```sh
gh workflow run release.yml --ref main -f dry_run=true -f build=all
gh run watch
```

`-f build=linux` or `-f build=windows` builds one half. GitHub drops caches that were not used for 7 days.

**Actions minutes.** While the repository is private, a run uses the plan's minutes, and Windows minutes count double. Times are in [linux-packaging.md](history/linux-packaging.md#release-builds-in-actions). Build artifacts also count against the plan's artifact storage; they are deleted after 7 days.

## 4. Tag

Only after the PR is merged, on the merged commit:

```sh
git fetch origin
git tag -a v1.0.0-rc.1 -m "Void Editor 1.0.0-rc.1" origin/main
git push origin v1.0.0-rc.1
gh run watch
```

The first job fails within a minute if the tag and the Cargo version differ. A tag with a hyphen becomes a pre-release.

## 5. Review the draft

```sh
gh release view v1.0.0-rc.1 --web
```

- It says **Draft**, and **Pre-release** for an `-rc` tag.
- The notes read well. Edit them on the page if needed.
- 11 files and the `src-*` files are there (150 in all today); `SOURCE-MANIFEST.txt` names every `src-*` file.
- Read `licenses\FFmpeg-SOURCE-OFFER.txt` in the zip: it names this release's page and files. Its links work once the release is published.

## 6. Test the files

Test the draft's files, not a local build:

```sh
gh release download v1.0.0-rc.1 --dir rc-test     # about 1.4 GB with the sources
cd rc-test
sha256sum -c SHA256SUMS     # PowerShell: Get-FileHash *, and compare
```

| Where | What |
|---|---|
| Linux | `chmod +x *.AppImage`, then `scripts/test-appimage.sh <AppImage>` from the repository |
| Linux | start the AppImage; open a real recording; scrub and play (Preferences shows VAAPI); export H.264, HEVC and AV1; auto captions on the GPU; text to speech, preview included; a file dialog |
| Linux | the same start-up test on an older distribution, for example a Debian 12 or Ubuntu 22.04 live USB |
| Windows | run the installer over the previous version; open a `.void` by double-click; play, scrub, export; uninstall |
| Windows | unzip the portable zip to a new folder and start it, best on a PC without developer tools |
| Both | Help and Preferences > About show the new version |

## 7. Publish

On the release page choose **Publish release**, or:

```sh
gh release edit v1.0.0-rc.1 --draft=false
```

Then check, signed out of GitHub, that the page, the downloads and the links in the source offer open. Keep the source files published for as long as the binaries are, and for the time the offer promises.

What installed copies do: 1.0.0 and other stable versions only hear of stable releases. A release candidate hears of newer candidates and of the release. The notice appears within a day.

## 8. AUR

Needs the published tag, because the package downloads its source from it. Do this on Arch or Artix.

`void-editor` (the release):

```sh
cd packaging/aur
grep -E '^(pkgver|_version)=' PKGBUILD   # 1.0.0rc1 and 1.0.0-rc.1, written by release.py
updpkgsums                               # replaces SKIP with the real checksum
makepkg -sri                             # builds, tests, installs
makepkg --printsrcinfo > .SRCINFO
```

Copy `PKGBUILD` and `.SRCINFO` into the AUR repository (`ssh://aur@aur.archlinux.org/void-editor.git`), commit and push. Bring the checksum back to `main` in a normal PR. If only the packaging changes later, raise `pkgrel` instead.

pacman allows no hyphen in a version, so `1.0.0-rc.1` is `1.0.0rc1`, which sorts before `1.0.0`. The AUR's convention is to keep pre-releases out of the plain package; you may want to publish `void-editor` with 1.0.0 and only `void-editor-git` before that.

`void-editor-git` builds the latest `main`, so it has no source checksum (`SKIP` is correct there). After a release, refresh the version it shows:

```sh
cd packaging/aur-git
makepkg -od                              # fetches the source and updates pkgver
makepkg -si
makepkg --printsrcinfo > .SRCINFO
```

Copy both files into `ssh://aur@aur.archlinux.org/void-editor-git.git` and push.

## Roll back

**The run failed, or the draft is wrong (nothing published).** For a passing fault (a download, the network), use *Re-run failed jobs*. Otherwise delete the draft and the tag, fix `main`, and tag again:

```sh
gh release delete v1.0.0-rc.1 --cleanup-tag
git tag -d v1.0.0-rc.1
```

The workflow refuses to run over an existing release or draft, so delete a draft before re-running the last job.

**It is published and broken.** Never replace its files or move its tag: people may have them, the AUR checksum would break, and the updater would not offer a changed version again.

1. Stop new installs. Turn it back into a draft, or mark it as a pre-release so that stable copies no longer hear of it and "latest" points to the previous release:

   ```sh
   gh release edit v1.0.0 --prerelease
   ```

   Back as a draft, its source files are no longer public either, so prefer the pre-release mark if anyone has downloaded it.
2. Say what is wrong at the top of its notes: `gh release edit v1.0.0 --notes-file notes.md`.
3. Fix it and release the next version (`1.0.1`, or `rc.2`). That is the only way to reach people who already updated: the updater never offers an older version.
4. AUR: going back to an older version needs `epoch=1` in the PKGBUILD. Releasing the fix is simpler.
5. Windows: the installer refuses to install over a newer version, so going back means uninstalling first (settings and projects stay).

A project saved by a newer version may not open in an older one; see the format rules in [CLAUDE.md](../CLAUDE.md). Autosaves are kept through all of this.

## Changing the bundled FFmpeg

**Windows:** change every value in [packaging/ffmpeg-windows.json](../packaging/ffmpeg-windows.json) together. `build` is what `ffmpeg -version` prints, `commit` is in the build's `README.txt`, and the source archive must be that commit: compare it with `https://github.com/FFmpeg/FFmpeg/archive/<commit>.tar.gz`. `package-windows.ps1` refuses any other build.

**AppImage:** change its line in [packaging/appimage/sources.txt](../packaging/appimage/sources.txt). A test keeps the two versions equal.

### The sources of the libraries

[packaging/third-party-sources.json](../packaging/third-party-sources.json) lists what is compiled into the Windows FFmpeg. It belongs to one build: `release.py check`, the packaging script and the release refuse it for any other.

Checklist for a new FFmpeg build:

- [ ] **Update the pinned versions and sha256 when changing the FFmpeg build.** Set `ffmpeg_build` and `windows_configure` (from `ffmpeg -buildconf`).
- [ ] Take each library's version from the build's `README.txt`. A `-g<hash>` suffix is the upstream commit (write the full 40 characters); `X-N` versions are usually MSYS2 packages, whose source packages are at <https://repo.msys2.org/mingw/sources/>.
- [ ] Add libraries a new `--enable-` flag brings in, and check the ones the README gives no version for (gnutls, nettle, glib, openssl, ...): most leave their version or source path in the DLLs' strings. Mark `"match": "best"` where it cannot be proven.
- [ ] Delete `sha256` / `tar_sha256` of each changed entry, run the command below, and put the new hashes in. It reports each hash it did not expect.
- [ ] Run `python scripts/release.py sources some-empty-folder`: all downloads must pass.

A `git` source is pinned by its commit and by the SHA-256 of `git archive`'s uncompressed tar. A `file` source is pinned by the SHA-256 of the file. `--only NAME ...` fetches a few of them.

**Rubber Band on Windows** comes from the vcpkg of the GitHub runner, which moves on its own. `windows_vcpkg` in the same file holds the versions whose source is listed; `package-windows.ps1` stops if vcpkg has others. Then update those entries, and the `vcpkg` entry's commit (the CI log prints it under *Build environment*, or `git -C $env:VCPKG_INSTALLATION_ROOT rev-parse HEAD`).
