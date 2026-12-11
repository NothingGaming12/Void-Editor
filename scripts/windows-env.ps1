# Build environment for Windows release builds of Void Editor.
#
# Dot-source it in PowerShell before `cargo build --release`:
#
#     . .\scripts\windows-env.ps1
#
# scripts/package-windows.ps1 and the Windows CI job use it. It only sets
# environment variables for the current shell; nothing is installed or written.
#
# 1. A short CARGO_TARGET_DIR (C:\vt unless one is already set). The default
#    features build whisper.cpp with Vulkan, whose shader generator is a CMake
#    ExternalProject; MSBuild's FileTracker ignores the long-paths setting and
#    fails (FTK1011 / MSB8066) under the repository's target folder.
#
# 2. whisper.cpp's CPU flags, pinned the same way the Linux packages pin them
#    (packaging/aur/PKGBUILD, scripts/build-appimage.sh): x86-64-v3, i.e. AVX2,
#    FMA, F16C and BMI2 as the minimum. whisper-rs-sys passes every GGML_*
#    and CMAKE_* environment variable to CMake as a -D definition. On MSVC,
#    GGML_AVX2 selects /arch:AVX2 (FMA and F16C are implied; the two
#    definitions are passed only to keep the list identical to Linux).
#
# 3. MSVC optimisation flags. cmake-rs replaces CMAKE_<LANG>_FLAGS_RELEASE with
#    its own flags when the compiler is MSVC, dropping CMake's /O2 /Ob2
#    /DNDEBUG, so whisper.cpp was compiled unoptimised. Defining the variables
#    here makes cmake-rs leave them alone. /MD is the runtime Rust links;
#    /utf-8 is what whisper-rs-sys adds for whisper's sources.
#
# whisper-rs-sys does not ask Cargo to rebuild when these variables change:
# after changing them, run `cargo clean -p whisper-rs-sys --release` once
# (package-windows.ps1 does this itself when its stamp file differs).

if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = 'C:\vt'
}

$VoidWhisperFlags = [ordered]@{
    GGML_NATIVE             = 'OFF'
    GGML_SSE42              = 'ON'
    GGML_AVX                = 'ON'
    GGML_AVX2               = 'ON'
    GGML_BMI2               = 'ON'
    GGML_FMA                = 'ON'
    GGML_F16C               = 'ON'
    CMAKE_C_FLAGS_RELEASE   = '/MD /O2 /Ob2 /DNDEBUG'
    CMAKE_CXX_FLAGS_RELEASE = '/MD /O2 /Ob2 /DNDEBUG /utf-8'
}
foreach ($k in $VoidWhisperFlags.Keys) {
    Set-Item -Path "env:$k" -Value $VoidWhisperFlags[$k]
}

# One line that changes whenever the flags do (package-windows.ps1's stamp).
$VoidWhisperStamp = ($VoidWhisperFlags.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ';'
