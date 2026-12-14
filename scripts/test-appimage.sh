#!/usr/bin/env bash
# Check that an AppImage runs on this machine:
#
#   scripts/test-appimage.sh path/to/void-editor-….AppImage
#
# It unpacks the AppImage into a temporary folder (no FUSE needed), runs every
# bundled program, encodes a short clip with every codec the editor offers in
# software, has the editor open it and draw a picture, and speaks a word into
# a file. Needs a desktop session (or xvfb-run). Your settings are not touched.
# It does not test hardware video: open a real recording for that.
set -euo pipefail

image="$(readlink -f "$1")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
chmod +x "$image"
"$image" --appimage-extract >/dev/null
app="$work/squashfs-root"
bin="$app/usr/bin"

echo "host: $(. /etc/os-release && echo "$PRETTY_NAME"), $(ldd --version | head -1)"
missing="$(find "$app/usr" -type f \( -name '*.so*' -o -path '*/bin/*' \) -exec ldd {} + 2>/dev/null | grep 'not found' | sort -u || true)"
[[ -z $missing ]] || { echo "libraries or symbols this system lacks:" >&2; echo "$missing" >&2; exit 1; }

"$bin/ffmpeg" -hide_banner -version | sed -n 1p
"$bin/ffmpeg" -hide_banner -encoders 2>/dev/null >encoders
for e in h264_vaapi hevc_vaapi av1_vaapi h264_nvenc hevc_nvenc av1_nvenc libx264 libx265 libsvtav1 aac libmp3lame libopus flac; do
  grep -qw "$e" encoders || { echo "the bundled ffmpeg has no $e encoder" >&2; exit 1; }
done
"$bin/ffmpeg" -hide_banner -decoders 2>/dev/null >decoders
grep -qw libdav1d decoders || { echo "no libdav1d decoder" >&2; exit 1; }

src=(-f lavfi -i 'testsrc2=s=640x360:r=30' -f lavfi -i 'sine=f=440' -t 1 -pix_fmt yuv420p)
encode() { # name codecs...
  "$bin/ffmpeg" -nostdin -v error -y "${src[@]}" "${@:2}" "$1" 2>"$1.log" || { cat "$1.log" >&2; exit 1; }
  "$bin/ffmpeg" -nostdin -v error -xerror -i "$1" -f null -
  echo "encoded and decoded: ${*:2}"
}
encode h264.mp4 -c:v libx264 -c:a aac
encode hevc.mp4 -c:v libx265 -tag:v hvc1 -c:a flac
encode av1.mp4 -c:v libsvtav1 -preset 10 -c:a libopus
encode mp3.mkv -c:v libx264 -c:a libmp3lame

ESPEAK_DATA_PATH="$app/usr/share" "$bin/espeak-ng" -v en-us -w hello.wav hello
[[ $(stat -c %s hello.wav) -gt 10000 ]] || { echo "espeak-ng wrote no speech" >&2; exit 1; }
echo "spoke: $(stat -c %s hello.wav) bytes"

# Empty folders, so neither settings nor caches of a real installation are used.
for d in CONFIG DATA CACHE; do mkdir "$d"; done
for clip in h264.mp4 av1.mp4; do
  XDG_CONFIG_HOME="$work/CONFIG" XDG_DATA_HOME="$work/DATA" XDG_CACHE_HOME="$work/CACHE" \
    timeout 120 "$app/AppRun" "$work/$clip" --screenshot "$work/$clip.ppm" >editor.log 2>&1 ||
    { tail -40 editor.log >&2; echo "the editor failed on $clip" >&2; exit 1; }
  # More than a blank window: a picture of many colours.
  colours="$(tail -c +20 "$clip.ppm" | od -An -v -tx1 -w3 | sort -u | wc -l)"
  echo "the editor opened $clip and drew $colours colours"
  [[ $colours -gt 500 ]] || exit 1
done
echo "passed"
