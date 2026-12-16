#!/usr/bin/env bash
# Put the files of a release into one folder, with checksums and notes:
#
#   scripts/gather-release.sh ARTIFACTS FILES NOTES.md [MIN_GLIBC]
#
# ARTIFACTS holds what the jobs of release.yml uploaded: linux/, windows/,
# linux-licenses/ and windows-licenses/. Downloads the sources of FFmpeg and of
# the libraries in the binaries (hash checked) and nothing else. Publishes
# nothing.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
artifacts="$1" files="$2" notes="$3" glibc="${4:-}"
py="$(command -v python3 || command -v python)"
version="$("$py" "$root/scripts/release.py" version | tr -d '\r')"
name="void-editor-$version"
# The sources bundle's file times: the commit's, so a re-run gives the same bytes.
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct 2>/dev/null || echo 0)}"
export SOURCE_DATE_EPOCH

[[ ! -e $files ]] || { echo "$files exists already" >&2; exit 1; }
mkdir -p "$files"
cp "$artifacts"/linux/* "$artifacts"/windows/* "$files/"
# The source of the FFmpeg in the Windows packages, by its pinned hash.
"$py" "$root/scripts/release.py" ffmpeg-source "$files"
# And of the libraries compiled into what is shipped: each fetched and checked
# against its pin, then packed into one $name-third-party-sources.tar, with
# SOURCE-MANIFEST.txt beside it.
"$py" "$root/scripts/release.py" sources "$files"
cp "$root/LICENSE" "$root/THIRD-PARTY-LICENSES.md" "$files/"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
texts="$work/$name-licenses"
mkdir "$texts"
cp "$root/LICENSE" "$root/THIRD-PARTY-LICENSES.md" "$texts/"
cp -r "$artifacts"/linux-licenses/. "$texts/"
cp -r "$artifacts/windows-licenses" "$texts/windows"
tar -czf "$files/$name-licenses.tar.gz" -C "$work" "$name-licenses"

# Every file the notes name must be there, and nothing unexpected.
for f in "$name-x86_64.AppImage" "$name-appimage-sources.tar" "$name-windows-x64.zip" "$name-windows-x64-setup.exe" \
  "$name-licenses.tar.gz" "$name-third-party-sources.tar" LICENSE THIRD-PARTY-LICENSES.md SOURCE-MANIFEST.txt; do
  [[ -s $files/$f ]] || { echo "missing: $f" >&2; exit 1; }
done
compgen -G "$files/ffmpeg-*-windows-build-configuration.txt" >/dev/null || { echo "missing: FFmpeg configuration" >&2; exit 1; }
count="$(find "$files" -mindepth 1 | wc -l)"
[[ $count -eq 11 ]] || { ls -a "$files" >&2; echo "expected 11 files, found $count" >&2; exit 1; }
# The bundle holds exactly the sources the manifest names, with its hashes.
"$py" "$root/scripts/release.py" check-sources "$files"

"$py" "$root/scripts/release.py" checksums "$files"
(cd "$files" && sha256sum -c --quiet SHA256SUMS)
"$py" "$root/scripts/release.py" notes --out "$notes" ${glibc:+--min-glibc "$glibc"}
