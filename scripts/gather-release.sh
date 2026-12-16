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

[[ ! -e $files ]] || { echo "$files exists already" >&2; exit 1; }
mkdir -p "$files"
cp "$artifacts"/linux/* "$artifacts"/windows/* "$files/"
# The source of the FFmpeg in the Windows packages, by its pinned hash.
"$py" "$root/scripts/release.py" ffmpeg-source "$files"
# And of the libraries compiled into what is shipped, with SOURCE-MANIFEST.txt.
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
  "$name-licenses.tar.gz" LICENSE THIRD-PARTY-LICENSES.md; do
  [[ -s $files/$f ]] || { echo "missing: $f" >&2; exit 1; }
done
compgen -G "$files/ffmpeg-*-windows-build-configuration.txt" >/dev/null || { echo "missing: FFmpeg configuration" >&2; exit 1; }
[[ -s $files/SOURCE-MANIFEST.txt ]] || { echo "missing: SOURCE-MANIFEST.txt" >&2; exit 1; }
count="$(find "$files" -type f ! -name 'src-*' | wc -l)"
[[ $count -eq 10 ]] || { ls "$files" >&2; echo "expected 10 files besides the sources, found $count" >&2; exit 1; }
listed="$(grep -c '^  file:     src-' "$files/SOURCE-MANIFEST.txt")"
count="$(find "$files" -type f -name 'src-*' | wc -l)"
[[ $count -eq $listed ]] || { echo "the manifest lists $listed sources, found $count" >&2; exit 1; }

"$py" "$root/scripts/release.py" checksums "$files"
(cd "$files" && sha256sum -c --quiet SHA256SUMS)
"$py" "$root/scripts/release.py" notes --out "$notes" ${glibc:+--min-glibc "$glibc"}
