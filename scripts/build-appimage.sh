#!/usr/bin/env bash
# Build dist/void-editor-x86_64.AppImage.
#
#   scripts/build-appimage.sh
#
# Needs the build dependencies (docs/guide/building.md) plus espeak-ng, curl
# and sha256sum. Downloads linuxdeploy, appimagetool and the AppImage runtime
# once into target/appimage/tools, each pinned by checksum. The result needs a
# glibc at least as new as this machine's: the release AppImage is built by
# scripts/build-appimage-portable.sh, which runs this in an old distribution.
#
# APPIMAGE_DEPS   prefix holding FFmpeg, Rubber Band and espeak-ng, when they
#                 are not the system's (with their licence files in licenses/)
# MAX_GLIBC       fail if the result needs a newer glibc than this
#
# Bundled: FFmpeg (libraries and the ffmpeg/ffprobe programs), Rubber Band,
# espeak-ng with its voices, and what those need. NOT bundled: anything that
# talks to the GPU or the desktop and must match the host (libva, libdrm,
# Mesa, the Vulkan loader, libglvnd, Wayland, X11, ALSA, glibc, libstdc++),
# and curl, zenity/kdialog and dbus-send, which come from the host.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
work="$root/target/appimage"
tools="$work/tools"
appdir="$work/AppDir"
out="$root/dist/void-editor-x86_64.AppImage"

[[ $(uname -m) == x86_64 ]] || { echo "only x86_64 is supported" >&2; exit 1; }
for c in cargo curl sha256sum ffmpeg ffprobe espeak-ng; do
  command -v "$c" >/dev/null || { echo "missing: $c" >&2; exit 1; }
done

fetch() { # name url sha256
  local file="$tools/$1"
  if [[ ! -f $file ]] || ! echo "$3  $file" | sha256sum -c --status; then
    echo "downloading $1"
    curl -fsSL --retry 3 -o "$file.part" "$2"
    echo "$3  $file.part" | sha256sum -c --status || { echo "checksum mismatch: $1" >&2; exit 1; }
    mv "$file.part" "$file"
  fi
  chmod +x "$file"
}

mkdir -p "$tools" "$root/dist"
gh=https://github.com
fetch linuxdeploy "$gh/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage" \
  c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
fetch appimagetool "$gh/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage" \
  ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
fetch runtime "$gh/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64" \
  2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

# whisper.cpp would otherwise optimise for this machine's CPU: fix it at
# x86-64-v3. A separate target directory so ordinary builds are not mixed in.
export GGML_NATIVE=OFF GGML_SSE42=ON GGML_AVX=ON GGML_AVX2=ON GGML_BMI2=ON GGML_FMA=ON GGML_F16C=ON
CARGO_TARGET_DIR="$work/cargo" cargo build --release --locked -p void-editor

rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/metainfo" "$appdir/usr/share/licenses/void-editor"
deps="${APPIMAGE_DEPS:-}"
cp -r "${deps:-/usr}/share/espeak-ng-data" "$appdir/usr/share/"
cp packaging/linux/*.metainfo.xml "$appdir/usr/share/metainfo/"
cp LICENSE THIRD-PARTY-LICENSES.md "$appdir/usr/share/licenses/void-editor/"
icons=()
for n in 16 24 32 48 64 128 256 512; do
  mkdir -p "$appdir/usr/share/icons/hicolor/${n}x$n/apps"
  cp "assets/logo/png/void-editor-$n.png" "$appdir/usr/share/icons/hicolor/${n}x$n/apps/void-editor.png"
  icons+=(--icon-file "$appdir/usr/share/icons/hicolor/${n}x$n/apps/void-editor.png")
done

# linuxdeploy's own strip cannot read current binaries (.relr.dyn).
NO_STRIP=1 "$tools/linuxdeploy" --appimage-extract-and-run --appdir "$appdir" \
  --executable "$work/cargo/release/void-editor" \
  --executable "$(command -v ffmpeg)" \
  --executable "$(command -v ffprobe)" \
  --executable "$(command -v espeak-ng)" \
  --desktop-file packaging/linux/void-editor.desktop \
  "${icons[@]}" \
  --custom-apprun packaging/appimage/AppRun \
  --exclude-library 'libva.so*' --exclude-library 'libva-*' --exclude-library 'libvdpau*' \
  --exclude-library 'libdrm*' --exclude-library 'libvulkan*' --exclude-library 'libOpenCL*' \
  --exclude-library 'libwayland-*' --exclude-library 'libxkbcommon*' \
  --exclude-library 'libXau*' --exclude-library 'libXdmcp*'
# libleancrypto checks its own code and crashes at load once linuxdeploy has
# rewritten its rpath. It needs only glibc, so ship the original file.
for f in "$appdir"/usr/lib/libleancrypto.so*; do
  [[ -e $f ]] && cp --remove-destination "/usr/lib/${f##*/}" "$f"
done
strip --strip-debug "$appdir/usr/bin/void-editor"

# The license files and versions of everything bundled.
if [[ -n $deps ]]; then
  # Built from packaging/appimage/sources.txt. Anything else would be a library
  # of the build system that nobody listed.
  for f in "$appdir"/usr/lib/*.so*; do
    [[ -e $deps/lib/${f##*/} ]] || { echo "bundled, but not built from a listed source: ${f##*/}" >&2; exit 1; }
  done
  awk '!/^#/ && $4 == "bundled" {print $1, $2, $3}' packaging/appimage/sources.txt \
    >"$appdir/usr/share/licenses/bundled.txt"
  while read -r name _; do
    cp -r "$deps/licenses/$name" "$appdir/usr/share/licenses/"
  done <"$appdir/usr/share/licenses/bundled.txt"
elif command -v pacman >/dev/null; then
  manifest="$appdir/usr/share/licenses/bundled.txt"
  {
    for f in "$appdir"/usr/lib/*.so* "$appdir"/usr/bin/{ffmpeg,espeak-ng}; do
      pacman -Qqo "/usr/lib/${f##*/}" 2>/dev/null || pacman -Qqo "/usr/bin/${f##*/}" 2>/dev/null || true
    done
  } | sort -u | while read -r pkg; do
    LC_ALL=C pacman -Qi "$pkg" | awk -F': *' '/^Version/{v=$2} /^Licenses/{l=$2} END{print n, v, l}' n="$pkg"
    if [[ -d /usr/share/licenses/$pkg ]]; then cp -rL "/usr/share/licenses/$pkg" "$appdir/usr/share/licenses/"; fi
  done >"$manifest"
  mkdir -p "$appdir/usr/share/licenses/spdx"
  for l in GPL-2.0-or-later GPL-3.0-or-later LGPL-2.1-or-later LGPL-3.0-or-later Apache-2.0 MPL-2.0; do
    cp "/usr/share/licenses/spdx/$l.txt" "$appdir/usr/share/licenses/spdx/" 2>/dev/null || true
  done
else
  echo "warning: no pacman; bundled libraries' license files were not collected" >&2
fi

# A damaged library shows up only when something loads it: run every program.
for c in "void-editor --icon-sheet $work/smoke.png" "ffmpeg -version" "ffprobe -version" "espeak-ng --version"; do
  read -r -a argv <<<"$c"
  env -i HOME="$work" ESPEAK_DATA_PATH="$appdir/usr/share" "$appdir/usr/bin/${argv[0]}" "${argv[@]:1}" >/dev/null ||
    { echo "bundled ${argv[0]} does not run" >&2; exit 1; }
done
rm -f "$work/smoke.png"

rm -f "$out"
ARCH=x86_64 "$tools/appimagetool" --appimage-extract-and-run --no-appstream \
  --runtime-file "$tools/runtime" "$appdir" "$out"
echo "built $out ($(du -h "$out" | cut -f1))"
# What the host must provide: the newest symbol versions anything in it asks for.
newest() {
  # objdump fails on the files that are not programs.
  { find "$appdir/usr" -type f -exec objdump -T {} + 2>/dev/null || true; } | grep -oE "\b$1_[0-9.]+" | sort -uV | tail -1 | cut -d_ -f2
}
glibc="$(newest GLIBC)"
echo "needs glibc >= $glibc and libstdc++ with GLIBCXX_$(newest GLIBCXX)"
echo "$glibc" >"$work/min-glibc"
if [[ -n ${MAX_GLIBC:-} && $(printf '%s\n' "$glibc" "$MAX_GLIBC" | sort -V | tail -1) != "$MAX_GLIBC" ]]; then
  echo "that is newer than glibc $MAX_GLIBC" >&2
  exit 1
fi
