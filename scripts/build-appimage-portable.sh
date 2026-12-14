#!/usr/bin/env bash
# Build the release AppImage, the one that runs on common distributions.
#
# Run it in the manylinux_2_28 container (AlmaLinux 8: glibc 2.28, gcc 14), as
# root, from the repository. The release workflow does; by hand, with podman
# or docker:
#
#   podman run --rm -v "$PWD:/src" -w /src \
#     quay.io/pypa/manylinux_2_28_x86_64:2026.12.11-1 scripts/build-appimage-portable.sh
#
# AlmaLinux 8 has no FFmpeg 9.1, so FFmpeg, Rubber Band, espeak-ng and what
# they need are built from the pinned sources in packaging/appimage/sources.txt
# into $APPIMAGE_DEPS (default /opt/void-deps; each is kept until its source or
# the way it is built changes). scripts/build-appimage.sh then builds the
# editor against them and packs dist/void-editor-x86_64.AppImage, and the
# sources go to dist/void-editor-appimage-sources.tar.
#
#   --deps-only   stop after the libraries (the workflow caches them)
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
list="$root/packaging/appimage/sources.txt"
export APPIMAGE_DEPS="${APPIMAGE_DEPS:-/opt/void-deps}"
prefix="$APPIMAGE_DEPS"
tarballs="$prefix/sources"
build="${APPIMAGE_BUILD:-/tmp/void-deps-build}"
jobs="$(nproc)"

# --- The container's own packages ----------------------------------------------
# libva, libdrm, the Vulkan loader and ALSA are linked but never bundled: the
# AppImage uses the host's.
dnf -y -q install clang-devel nasm libtool gettext-devel texinfo pkgconf-pkg-config \
  alsa-lib-devel libdrm-devel libva vulkan-loader zlib-devel xz bzip2 file which >/dev/null
# AlmaLinux 8's Python is too old for a current Meson.
tools=/opt/void-tools
if [[ ! -x $tools/bin/meson ]]; then
  py=/opt/python/cp312-cp312/bin/python3
  [[ -x $py ]] || { echo "run this in the manylinux_2_28 container (see the top of the script)" >&2; exit 1; }
  "$py" -m venv "$tools"
  "$tools/bin/pip" -q --disable-pip-version-check install meson==1.8.2 ninja==1.13.0 cmake==3.31.6
fi

export PATH="$prefix/bin:$tools/bin:$PATH"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig"
export LIBRARY_PATH="$prefix/lib" LD_LIBRARY_PATH="$prefix/lib:${LD_LIBRARY_PATH:-}"

# --- Libraries -----------------------------------------------------------------
field() { awk -v n="$1" -v f="$2" '$1 == n {print $f}' "$list"; }

unpack() { # name destination
  local file url sum
  url="$(field "$1" 6)" sum="$(field "$1" 5)"
  [[ -n $url ]] || { echo "$1 is not in $list" >&2; exit 1; }
  file="$tarballs/$1-$(field "$1" 2).tar.${url##*.}"
  if ! echo "$sum  $file" | sha256sum -c --status 2>/dev/null; then
    curl -q -fsSL --proto =https --proto-redir =https --retry 5 -o "$file" "$url"
    echo "$sum  $file" | sha256sum -c --status || { echo "checksum mismatch: $url" >&2; rm -f "$file"; exit 1; }
  fi
  mkdir -p "$2"
  tar -xf "$file" -C "$2" --strip-components=1
}

autotools() { ./configure --prefix="$prefix" --enable-shared --disable-static "$@" && make -j"$jobs" && make install; }
with_meson() {
  meson setup _build --prefix="$prefix" --libdir=lib --buildtype=release --default-library=shared --wrap-mode=nodownload "$@" &&
    ninja -C _build install
}
with_cmake() { # source options...
  local src="$1"
  shift
  cmake -S "$src" -B _build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" \
    -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=ON "$@" && ninja -C _build install
}

build_x264() { ./configure --prefix="$prefix" --enable-shared --enable-pic --disable-cli && make -j"$jobs" && make install; }
build_x265() { with_cmake source -DENABLE_SHARED=ON -DENABLE_CLI=OFF; }
build_svt_av1() { with_cmake . -DBUILD_APPS=OFF -DBUILD_TESTING=OFF; }
build_dav1d() { with_meson -Denable_tools=false -Denable_tests=false; }
build_opus() { autotools --disable-doc --disable-extra-programs; }
build_lame() { autotools --disable-frontend; }
build_fftw() { # Rubber Band uses both precisions.
  autotools --enable-sse2 --enable-avx --enable-avx2 --disable-fortran --disable-doc && make distclean &&
    autotools --enable-float --enable-sse2 --enable-avx --enable-avx2 --disable-fortran --disable-doc
}
build_libsamplerate() { with_cmake . -DBUILD_TESTING=OFF -DLIBSAMPLERATE_EXAMPLES=OFF; }
# The same FFT and resampler as Arch's package.
build_rubberband() {
  with_meson -Dfft=fftw -Dresampler=libsamplerate -Djni=disabled -Dladspa=disabled -Dlv2=disabled -Dvamp=disabled \
    -Dcmdline=disabled -Dtests=disabled
}
# ALSA only: libasound comes from the host and reaches PipeWire or PulseAudio there.
build_pcaudiolib() { ./autogen.sh && autotools --without-pulseaudio --without-oss; }
build_espeak_ng() {
  # Not -j: the voice data's rules are not safe to run in parallel.
  ./autogen.sh && ./configure --prefix="$prefix" --disable-static --with-pcaudiolib=yes --with-sonic=no \
    --with-mbrola=no --with-speechplayer=no CPPFLAGS="-I$prefix/include" LDFLAGS="-L$prefix/lib" &&
    make -j1 && make install
}
build_libva() { with_meson -Dwith_x11=no -Dwith_glx=no -Dwith_wayland=no; }
build_nv_codec_headers() { make PREFIX="$prefix" install; }
build_vulkan_headers() { with_cmake . -DVULKAN_HEADERS_ENABLE_MODULE=OFF; }
build_shaderc() { # glslc, which compiles whisper.cpp's shaders
  local t
  for t in glslang spirv-headers spirv-tools; do unpack "$t" "third_party/$t"; done
  cmake -S . -B _build -G Ninja -DCMAKE_BUILD_TYPE=Release -DSHADERC_SKIP_TESTS=ON -DSHADERC_SKIP_EXAMPLES=ON \
    -DSHADERC_SKIP_COPYRIGHT_CHECK=ON -DSPIRV_SKIP_TESTS=ON && ninja -C _build glslc_exe &&
    install -Dm755 _build/glslc/glslc "$prefix/bin/glslc"
}
build_ffmpeg() {
  ./configure --prefix="$prefix" --enable-gpl --enable-version3 --enable-shared --disable-static \
    --disable-autodetect --disable-doc --disable-debug --disable-ffplay \
    --enable-zlib --enable-iconv --enable-libdrm --enable-vaapi \
    --enable-ffnvcodec --enable-cuvid --enable-nvdec --enable-nvenc \
    --enable-libx264 --enable-libx265 --enable-libsvtav1 --enable-libdav1d --enable-libopus --enable-libmp3lame \
    --extra-cflags="-I$prefix/include" --extra-ldflags="-L$prefix/lib" ||
    { tail -40 ffbuild/config.log; return 1; }
  make -j"$jobs" && make install
}

# What each library is linked or built with, so a change rebuilds its users too.
needs() {
  case $1 in
    ffmpeg) echo x264 x265 svt-av1 dav1d opus lame libva nv-codec-headers ;;
    rubberband) echo fftw libsamplerate ;;
    espeak-ng) echo pcaudiolib ;;
    shaderc) echo glslang spirv-headers spirv-tools ;;
  esac
}
# Changes with the source, the build function and everything it needs.
stamp() {
  local n
  {
    grep "^$1 " "$list"
    declare -f "build_${1//-/_}" autotools with_meson with_cmake || true
    for n in $(needs "$1"); do stamp "$n"; done
  } | sha256sum
}

mkdir -p "$tarballs" "$prefix/lib" "$prefix/done" "$build"
for name in x264 x265 svt-av1 dav1d opus lame fftw libsamplerate rubberband pcaudiolib espeak-ng libva \
  nv-codec-headers vulkan-headers shaderc ffmpeg; do
  want="$(stamp "$name")"
  [[ -f $prefix/done/$name && $(<"$prefix/done/$name") == "$want" ]] && continue
  echo "::group::$name $(field "$name" 2)"
  began=$SECONDS
  rm -rf "${build:?}/$name"
  unpack "$name" "$build/$name"
  (cd "$build/$name" && "build_${name//-/_}") >"$build/$name.log" 2>&1 ||
    { tail -80 "$build/$name.log"; echo "$name did not build" >&2; exit 1; }
  if [[ $(field "$name" 4) == bundled ]]; then
    rm -rf "${prefix:?}/licenses/$name"
    mkdir -p "$prefix/licenses/$name"
    find "$build/$name" -maxdepth 2 -type f \( -iname 'copying*' -o -iname 'licen[sc]e*' -o -iname 'patents*' \) \
      ! -name '*.py' ! -name '*.sh' -exec cp {} "$prefix/licenses/$name/" \;
    [[ -n $(ls "$prefix/licenses/$name") ]] || { echo "$name: no licence file found" >&2; exit 1; }
  fi
  echo "$want" >"$prefix/done/$name"
  rm -rf "${build:?}/$name"
  echo "built in $((SECONDS - began)) s"
  echo "::endgroup::"
done
ln -sf /usr/lib64/libvulkan.so.1 "$prefix/lib/libvulkan.so"
[[ ${1:-} == --deps-only ]] && exit 0

# --- The editor and the AppImage -------------------------------------------------
if ! command -v cargo >/dev/null; then
  export CARGO_HOME="${CARGO_HOME:-/opt/cargo}" RUSTUP_HOME="${RUSTUP_HOME:-/opt/rustup}"
  if [[ ! -x $CARGO_HOME/bin/cargo ]]; then
    curl -q -fsSL --proto =https --retry 5 https://sh.rustup.rs | sh -s -- -y -q --profile minimal --no-modify-path
  fi
  export PATH="$CARGO_HOME/bin:$PATH"
fi
# The checkout belongs to another user inside the container; build.rs reads the commit.
git config --global --add safe.directory "$root"
# whisper.cpp's CMake looks for the headers, the loader and glslc here.
export VULKAN_SDK="$prefix" LIBCLANG_PATH=/usr/lib64
# Cargo does not see a change of the shader compiler or of whisper.cpp's CPU flags.
target="$root/target/appimage/cargo"
want="$(cat "$prefix/done/shaderc") $(grep '^export GGML_' "$root/scripts/build-appimage.sh")"
if [[ ! -f $target/whisper-built-with || $(<"$target/whisper-built-with") != "$want" ]]; then
  mkdir -p "$target"
  CARGO_TARGET_DIR="$target" cargo clean --release -p whisper-rs-sys
  echo "$want" >"$target/whisper-built-with"
fi
MAX_GLIBC=2.28 "$root/scripts/build-appimage.sh" || {
  # whisper.cpp's shader generator carries on after an error, which Cargo hides.
  grep -rhs -A8 'cannot compile' "$target"/release/build/whisper-rs-sys*/ --include=stderr --include=output | cut -c1-400 | head -30 || true
  exit 1
}

# The sources of what was bundled, and how it was built.
src="$root/target/appimage/sources"
rm -rf "$src"
mkdir -p "$src/scripts" "$src/packaging"
while read -r name version _ use _ url; do
  [[ $use == bundled ]] && cp "$tarballs/$name-$version.tar.${url##*.}" "$src/"
done < <(grep -v '^#' "$list")
cp "${BASH_SOURCE[0]}" "$root/scripts/build-appimage.sh" "$src/scripts/"
cp -r "$root/packaging/appimage" "$src/packaging/"
tar -cf "$root/dist/void-editor-appimage-sources.tar" -C "$src" .
ls -l "$root/dist"
