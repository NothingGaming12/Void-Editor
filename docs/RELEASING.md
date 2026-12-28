# Releasing

Pushing a tag `v1.2.3` or `v1.2.3-rc.1` runs [release.yml](../.github/workflows/release.yml). It builds everything and creates a **draft** release. Nobody but you sees the draft until you publish it by hand. Nothing in this repository publishes anything on its own: not the release, not the AUR, winget or Scoop.

Commands are the same in bash and PowerShell unless noted. `python` is `python3` on Linux. The examples release `1.0.0`; for a release candidate put `1.0.0-rc.2` and `v1.0.0-rc.2` in their place.

## What a release holds

Twelve files:

| File | From |
|---|---|
| `void-editor-<version>-windows-x64-setup.exe` | `scripts/package-windows.ps1 -Installer -Verify`: the per-user installer |
| `void-editor-<version>-windows-x64.zip` | the same script: the portable zip |
| `void-editor-<version>-x86_64.AppImage` | `scripts/build-appimage-portable.sh`, in an AlmaLinux 8 container |
| `SHA256SUMS` | every other file |
| `LICENSE`, `THIRD-PARTY-LICENSES.md` | the repository |
| `void-editor-<version>-licenses.tar.gz` | licence texts: Rust crates, the AppImage's libraries, the Windows package's |
| `ffmpeg-<version>.tar.xz` | the source of the FFmpeg in the Windows files, checked against [packaging/ffmpeg-windows.json](../packaging/ffmpeg-windows.json) |
| `ffmpeg-<version>-windows-build-configuration.txt` | how that FFmpeg was built, from the build itself |
| `void-editor-<version>-appimage-sources.tar` | the sources of what the AppImage bundles ([list](../packaging/appimage/sources.txt)) and its build scripts |
| `void-editor-<version>-third-party-sources.tar` | about 140 `src-*` archives, 900 MB: the source of every library compiled into the Windows FFmpeg, of Rubber Band, libsamplerate, SLEEF and vcpkg's ports, and of the AppImage runtime. Each is checked against [packaging/third-party-sources.json](../packaging/third-party-sources.json) before it is packed. A plain tar (the archives inside are compressed already), with sorted names, fixed owners and modes and the commit's time, so the same commit gives the same bytes. A copy of the manifest is inside |
| `SOURCE-MANIFEST.txt` | every library in the bundle with its file name, version, licence, origin and SHA-256, and the FFmpeg configure lines |

`scripts/gather-release.sh` builds this list from the jobs' artifacts and refuses any other: a missing file, an extra one, or a bundle that differs from the manifest (`python scripts/release.py check-sources DIR`). The draft job checks that all of them were uploaded. Until 1.0.0-rc.1 every `src-*` archive was a release file of its own (152 files); the licences only need the sources to be on the same page, not one file each.

## Before the first release from a changed pipeline: dry run on main

A tag's run can only use caches made on `main`. After the build, the dependencies or this pipeline changed (as for 1.0.0), do a dry run on `main` once the PR is merged: it finds problems without a tag and fills the caches.

```sh
gh workflow run release.yml --ref main -f dry_run=true -f build=all
gh run watch
```

`-f build=linux` or `-f build=windows` builds one half. GitHub drops caches that were not used for 7 days. The dry run uploads the three downloads, the notes, `SHA256SUMS`, the manifest, the licences and the FFmpeg files as workflow artifacts, but **not** the 900 MB sources bundle (it is built and checked, then dropped) and it creates no release: uploading to a draft is first tested by a tag.

**Actions minutes.** While the repository is private, a run uses the plan's minutes, and Windows minutes count double; a public repository's runs are free. Times are in [linux-packaging.md](history/linux-packaging.md#release-builds-in-actions).

## The checklist, in order

### 1. Version bump commit and CHANGELOG date

One PR, merged before the tag. The version is `workspace.package.version` in `Cargo.toml`; one command changes it and its copies in `Cargo.lock`, the AppStream metainfo (with today's date) and the AUR package:

```sh
git fetch origin
git switch -c release-1.0.0 origin/main
python scripts/release.py set 1.0.0
```

Then, in the same commit:

- `CHANGELOG.md`: replace `(unreleased)` in `## 1.0.0 (unreleased)` with the date, `## 1.0.0 (2026-12-20)`. That section becomes the release notes (the final release's notes do not include the release candidates' sections). The Known issues and the Downloads and Licences sections come from `release_notes` in `scripts/release.py`: edit them there if they changed.
- `docs/guide/status.md`: the version in its first line.
- `THIRD-PARTY-LICENSES.md`: regenerate it if dependencies changed.

```sh
python scripts/release.py check --tag v1.0.0     # no warning about "unreleased" may be left
python scripts/release.py notes                  # read them
git commit -am "Release 1.0.0"
git push -u origin release-1.0.0
gh pr create --base main --fill
```

If the date slips, run `release.py set 1.0.0` again on the day (it moves the metainfo date) and fix the CHANGELOG date.

### 2. Tag

Only after that PR is merged, on the merged commit:

```sh
git fetch origin
git tag -a v1.0.0 -m "Void Editor 1.0.0" origin/main
git push origin v1.0.0
gh run watch
```

The first job fails within a minute if the tag and the Cargo version differ. A tag with a hyphen (`-rc.N`) becomes a pre-release.

### 3. Wait for the draft

About 10 minutes when the dry run filled the caches (rc.1: 10 min; a cold dry run took 44 min). Then:

```sh
gh release view v1.0.0 --json isDraft,isPrerelease,assets --jq '{isDraft, isPrerelease, files: [.assets[].name]}'
gh release view v1.0.0 --web
```

- It says **Draft**, and not **Pre-release** for `1.0.0` (**Pre-release** for an `-rc` tag).
- **12 files**, the ones in the table above.
- The notes read well: the changes, Known issues, Downloads, Licences and source code. Edit them on the page if needed.
- `SOURCE-MANIFEST.txt` names the bundle and every `src-*` file in it.

### 4. Test the installer and the AppImage

Test the draft's files, not a local build:

```sh
gh release download v1.0.0 --dir rel-test --pattern '*.exe' --pattern '*.zip' --pattern '*.AppImage' --pattern SHA256SUMS
cd rel-test
sha256sum -c --ignore-missing SHA256SUMS     # PowerShell: Get-FileHash *, and compare
```

| Where | What |
|---|---|
| Linux | `chmod +x *.AppImage`, then `scripts/test-appimage.sh <AppImage>` from the repository |
| Linux | start the AppImage; open a real recording; scrub and play (Preferences shows VAAPI); export H.264, HEVC and AV1; auto captions on the GPU on the mic track; text to speech, preview included; a file dialog |
| Linux | the same start-up test on an older distribution, for example a Debian 12 or Ubuntu 22.04 live USB |
| Windows | run the installer over the previous release; open a `.void` by double-click; play, scrub, export, captions; uninstall |
| Windows | unzip the portable zip to a new folder and start it, best on a PC without developer tools; read `licenses\FFmpeg-SOURCE-OFFER.txt`: it names this release's page, `ffmpeg-9.1.tar.xz`, the configuration file, the `third-party-sources` bundle and `SOURCE-MANIFEST.txt` |
| Both | open a project saved by the previous release: it looks the same; if the project format changed, say so in the CHANGELOG section |
| Both | Help and Preferences > About show the new version |
| Optional | `gh release download v1.0.0 --pattern '*third-party-sources.tar' --pattern SOURCE-MANIFEST.txt`, then `python scripts/release.py check-sources <that folder>` (900 MB) |

### 5. Publish

On the release page choose **Publish release**, or:

```sh
gh release edit v1.0.0 --draft=false --latest
```

Then check, signed out of GitHub, that the page, the downloads and the links in the source offer open (they work only once the release is published). Keep the source files published for as long as the binaries are, and for the time the offer promises (three years).

What installed copies do: 1.0.0 and other stable versions only hear of stable releases. A release candidate hears of newer candidates and of the release. The notice appears within a day.

From 1.2.0 on, the AppImage and the Windows installer copies also offer **Update now**. It downloads the release's `void-editor-<version>-x86_64.AppImage` or `-windows-x64-setup.exe` and `SHA256SUMS` by those exact names, so never rename release files. Copies of 1.1.0 and older have no such button: their users update by hand once (say so in the 1.2.0 notes). Test the first real one-click update with the release after 1.2.0.

**The update from 1.2.0 and 1.2.1 on Windows** is started by their old updater, but done by the *new* release's installer, so any release with the current `void-editor.iss` updates them safely. Their users need the installer by hand only if an earlier try left them without DLLs (say so in the notes of the first such release, see [Updating](guide/updating.md)). Before publishing, run `scripts\installer\test-update.ps1`, and once click **Update now** in the previous release and open the editor again while it updates: the new version must be installed all the same.

### 6. AUR (blocked while AUR registration is closed)

AUR account registration is closed at the time of writing, so this waits; nothing else depends on it. When it opens, on Arch or Artix (needs the published tag, because the package downloads its source from it):

`void-editor` (the release):

```sh
cd packaging/aur
grep -E '^(pkgver|_version)=' PKGBUILD   # 1.0.0 and 1.0.0, written by release.py
updpkgsums                               # replaces SKIP with the real checksum
makepkg -sri                             # builds, tests, installs
makepkg --printsrcinfo > .SRCINFO
```

Copy `PKGBUILD` and `.SRCINFO` into the AUR repository (`ssh://aur@aur.archlinux.org/void-editor.git`), commit and push. Bring the checksum back to `main` in a normal PR. If only the packaging changes later, raise `pkgrel` instead.

pacman allows no hyphen in a version, so `1.0.0-rc.1` is `1.0.0rc1`, which sorts before `1.0.0`. The AUR's convention keeps pre-releases out of the plain package: publish `void-editor` first with 1.0.0.

`void-editor-git` builds the latest `main`, so it has no source checksum (`SKIP` is correct there). After a release, refresh the version it shows:

```sh
cd packaging/aur-git
makepkg -od                              # fetches the source and updates pkgver
makepkg -si
makepkg --printsrcinfo > .SRCINFO
```

Copy both files into `ssh://aur@aur.archlinux.org/void-editor-git.git` and push.

### 7. winget

Stable releases only: pre-releases are not submitted (the script refuses them). The templates are [packaging/winget/](../packaging/winget/); the script fills them in from the published release and writes the finished files into [packaging/published/](../packaging/published/README.md), which is committed (through a normal PR here) so the repository records exactly what was submitted:

```sh
python scripts/make-package-manifests.py v1.0.0 --out packaging/published
```

It reads the release's `SHA256SUMS` and date (no sign-in; the repository is public) and writes `packaging/published/winget/manifests/n/NothingGaming12/VoidEditor/1.0.0/` (three files, the layout of winget-pkgs) and `packaging/published/scoop/void-editor.json`. Without `--out` it writes to `dist/manifests/` (ignored by git) for a dry run.

**Package identifier `NothingGaming12.VoidEditor`.** winget's convention is `Publisher.Package`, where the publisher is the name the installer writes to *Installed apps*. The Inno Setup script writes `AppPublisher=NothingGaming12`, so that is the publisher part; winget-pkgs' checks compare the manifest's publisher and product code (`{CAFEB311-…}_is1`, from the never-changing `AppId`) with what the installer really writes. The identifier cannot be changed later without a new package, so keep it.

Submitting the first version (on Windows, PowerShell, in the repository):

1. Check the hashes against the real files, validate, and try the installer:

   ```powershell
   $m = "packaging\published\winget\manifests\n\NothingGaming12\VoidEditor\1.0.0"
   $t = Join-Path $env:TEMP "void-check"; gh release download v1.0.0 --repo NothingGaming12/Void-Editor --dir $t --pattern "*windows-x64*"
   Get-FileHash "$t\*" | Format-List Hash, Path      # must equal InstallerSha256 and the Scoop hash
   winget validate --manifest $m
   ```

   Trying the manifest itself needs local manifests switched on, which needs an **administrator** PowerShell once: `winget settings --enable LocalManifestFiles`. Then, as yourself (not elevated): `winget install --manifest $m`, check that no administrator prompt came and that *Installed apps* shows **Void Editor** by **NothingGaming12**, then `winget uninstall --manifest $m`. Without administrator rights, run the installer the way winget does (winget's default for `inno` is *silentWithProgress*: a progress window, no questions) and uninstall the way `winget uninstall` does:

   ```powershell
   Start-Process "$t\void-editor-1.0.0-windows-x64-setup.exe" -ArgumentList '/SP-','/SILENT','/SUPPRESSMSGBOXES','/NORESTART','/CURRENTUSER' -Wait
   $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{CAFEB311-6B70-4ACA-BA6C-92A0FC4E9B10}_is1'
   Get-ItemProperty $key | Select-Object DisplayName, DisplayVersion, Publisher    # Void Editor, 1.0.0, NothingGaming12
   Start-Process (Get-ItemProperty $key).UninstallString.Trim('"') -ArgumentList '/SP-','/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART' -Wait
   Remove-Item -Recurse $t
   ```

   A silent uninstall keeps settings, caches, models and every `.void` file (only `/REMOVEDATA=1` removes the first three). If Void Editor is already installed from the setup.exe, the same version installs over it (same folder, same entry) and a newer installed version makes the installer refuse; afterwards install it again if you uninstalled it for the test.
2. Submit with **wingetcreate** (it forks microsoft/winget-pkgs to your account, makes the branch and opens the PR):

   ```powershell
   winget install --id Microsoft.WingetCreate --source winget
   wingetcreate submit --prtitle "New package: NothingGaming12.VoidEditor version 1.0.0" $m
   ```

   With no `--token` it signs you in to GitHub in the browser (as NothingGaming12) and keeps the token in the Windows credential store, so no token ends up in the shell history. By hand instead: fork <https://github.com/microsoft/winget-pkgs>, copy the folder to `manifests/n/NothingGaming12/VoidEditor/1.0.0/` on a new branch, commit `New package: NothingGaming12.VoidEditor version 1.0.0`, and open a PR to `microsoft/winget-pkgs` `master`, ticking its checklist. One package version per PR.
3. What happens next: the validation pipeline checks the manifest schema, downloads the installer and checks its SHA-256, installs and uninstalls it in a clean Windows VM and scans it with Microsoft Defender and other engines; the installer's publisher, version and product code in *Installed apps* must match the manifest. The bot labels the PR (`Azure-Pipeline-Passed`, `Validation-Completed`, or an error label such as `Validation-Installation-Error`). Then a moderator reviews it; a new package gets a closer look (is it a real, public project, is the publisher name right). Answer on the PR; `Needs-Author-Feedback` closes the PR after some days without an answer.
4. **Unsigned installer.** winget accepts unsigned installers. The scan may still flag a fresh unsigned file (`Binary-Validation-Error` or a Defender false positive); if so, submit the file at <https://www.microsoft.com/wdsi/filesubmission> as a false positive and say so on the PR. Users installing through winget skip the browser's download warning, but the program itself is still unsigned: SmartScreen can show "Windows protected your PC" (unknown publisher) the first time it runs, until the file has gained reputation.

Later versions: generate them with the script as above, commit them here, then `wingetcreate submit --prtitle "New version: NothingGaming12.VoidEditor version 1.0.1" packaging\published\winget\manifests\n\NothingGaming12\VoidEditor\1.0.1` (`wingetcreate update NothingGaming12.VoidEditor --version 1.0.1 --urls <installer URL> --submit` also works, but then the PR is not what is committed here). winget-pkgs' own bots may also notice new GitHub releases and open a PR first; check it matches. Never edit or remove a published version's manifest to point at a changed file: release a new version.

When it is accepted, add `winget install NothingGaming12.VoidEditor` to [install-windows.md](guide/install-windows.md).

### 8. Scoop

The template is [packaging/scoop/void-editor.json](../packaging/scoop/void-editor.json) (the portable zip; settings and models stay in `%APPDATA%` and `%LOCALAPPDATA%`, so nothing needs `persist`); the filled-in file is `packaging/published/scoop/void-editor.json` (section 7). It goes into a bucket of our own.

Check it first with Scoop's own tools (they only read; `-Dir` points them at a copy):

```powershell
$s = "$(scoop prefix scoop)\bin"; $b = Join-Path $env:TEMP "void-bucket"; New-Item -ItemType Directory $b | Out-Null
Copy-Item packaging\published\scoop\void-editor.json $b
Test-Json -Path "$b\void-editor.json" -SchemaFile "$(scoop prefix scoop)\schema.json"
& "$s\checkver.ps1" -App void-editor -Dir $b; & "$s\checkurls.ps1" -App void-editor -Dir $b; & "$s\checkhashes.ps1" -App void-editor -Dir $b
& "$s\checkver.ps1" -App void-editor -Dir $b -ForceUpdate    # what Excavator does: must rewrite the same file
Remove-Item -Recurse $b
```

1. Once: create the public repository **NothingGaming12/scoop-void** from GitHub's template <https://github.com/ScoopInstaller/BucketTemplate> (*Use this template* > *Create a new repository*, owner NothingGaming12, name `scoop-void`, public), or with `gh repo create NothingGaming12/scoop-void --public --template ScoopInstaller/BucketTemplate --clone`. It brings a `bucket/` folder, Scoop's bucket tests and the **Excavator** workflow, which runs `checkver` every few hours and commits new versions by itself through `autoupdate` (it hashes the zip from the release's `SHA256SUMS`). In the new repository: *Settings* > *Actions* > *General* > *Workflow permissions*: **Read and write** (Excavator pushes commits).
2. In the clone: delete the template's sample manifest in `bucket/`, copy `packaging/published/scoop/void-editor.json` to `bucket/void-editor.json`, replace `README.md` with [packaging/scoop/bucket-README.md](../packaging/scoop/bucket-README.md), commit and push to its `main`. Check that the *Tests* workflow passes.
3. Try it on Windows:

   ```powershell
   scoop bucket add void https://github.com/NothingGaming12/scoop-void
   scoop install void/void-editor
   scoop uninstall void-editor
   ```

4. Add those two lines (bucket add, install) to [install-windows.md](guide/install-windows.md). Users update with `scoop update void-editor`.

Later versions: nothing to do if Excavator runs (check its commit a few hours after publishing; *Actions* > *Excavator* > *Run workflow* starts it at once). By hand: copy the new `packaging/published/scoop/void-editor.json` to `bucket/void-editor.json`, commit `void-editor: Update to version 1.0.1` and push.

`checkver` follows GitHub's *latest* release, which is never a pre-release, so the bucket stays on stable versions. The official **Extras** bucket would make `scoop install void-editor` work without adding a bucket, but it only takes reasonably popular, established apps (its contributing guide asks for a well-known project, judged by stars and use); ask there once the project qualifies, and keep our bucket meanwhile.

### 9. Website

On <https://void.nothing-gaming.site> (not in this repository): point the download buttons at the new release's three files (or at `releases/latest`), show the new version and its date, link the release notes, and add the winget and Scoop commands once they work. Then check the links signed out.

## Roll back

**A bad tag or draft (nothing published).** For a passing fault (a download, the network), use *Re-run failed jobs*. Otherwise delete the draft and the tag, here and on GitHub, fix `main` through a PR, and tag the fixed commit with the same name:

```sh
gh release delete v1.0.0 --cleanup-tag --yes   # the draft and the remote tag
git push origin :refs/tags/v1.0.0               # the remote tag, if there was no draft yet
git tag -d v1.0.0                               # your local tag
```

The workflow refuses to run over an existing release or draft, so delete a draft before re-running the last job. Until the release is published nobody can have downloaded it, so reusing the tag name is safe. Do not push a tag again while its run is still going: cancel the run first (`gh run cancel`).

**It is published and broken.** Never replace its files or move its tag: people may have them, the AUR checksum and the winget and Scoop hashes would break, and the updater would not offer a changed version again.

1. Stop new installs. Mark it as a pre-release so that stable copies no longer hear of it and "latest" points to the previous release:

   ```sh
   gh release edit v1.0.0 --prerelease
   ```

   Turning it back into a draft also hides its source files, so prefer the pre-release mark if anyone has downloaded it.
2. Say what is wrong at the top of its notes: `gh release edit v1.0.0 --notes-file notes.md`.
3. Fix it and release the next version (`1.0.1`). That is the only way to reach people who already updated: the updater never offers an older version.
4. winget: open a PR in winget-pkgs that removes the broken version's folder (moderators accept removals for broken versions). Scoop: point `bucket/void-editor.json` back at the previous version, or wait for 1.0.1.
5. AUR: going back to an older version needs `epoch=1` in the PKGBUILD. Releasing the fix is simpler.
6. Windows: the installer refuses to install over a newer version, so going back means uninstalling first (settings and projects stay).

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
