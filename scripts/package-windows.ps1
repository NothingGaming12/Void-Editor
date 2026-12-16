# Build the portable Windows zip of Void Editor, and its installer:
#
#     .\scripts\package-windows.ps1 [-Installer] [-SkipBuild] [-Verify] [-OutDir dist]
#
# Builds a release with the DEFAULT features (Vulkan GPU captions) in a short
# target folder (C:\vt unless CARGO_TARGET_DIR is set) with whisper.cpp's CPU
# flags pinned (scripts/windows-env.ps1), then writes
# <OutDir>\void-editor-<version>-windows-x64.zip holding void-editor.exe, the
# FFmpeg programs and DLLs it runs and links, Rubber Band and its DLLs, the
# Microsoft C++ runtime DLLs, the licence files and a README.txt.
#
# -Installer then packs the same staging folder into
# <OutDir>\void-editor-<version>-windows-x64-setup.exe with the pinned Inno
# Setup (scripts/installer/; fetched once into <target folder>\tools, or taken
# from INNO_SETUP_DIR). Each artifact gets a <name>.sha256 next to it
# (sha256sum format).
#
# The network is used only to fetch what is pinned: Inno Setup (by SHA-256)
# and crates missing from Cargo's cache (by Cargo.lock). Nothing is signed.
#
# Needs the setup of docs/windows-port.md section 2.2: FFMPEG_DIR (the shared
# FFmpeg build that packaging/ffmpeg-windows.json names: the source offer in the
# package describes that one, so any other is refused), RUBBERBAND_DIR (vcpkg's x64-windows prefix), VULKAN_SDK,
# LIBCLANG_PATH and Visual Studio's C++ build tools.
#
# -Verify extracts the zip into an empty folder and runs it there with PATH
# stripped of the FFmpeg and vcpkg folders, so a DLL missing from the zip
# fails the script. Nothing is uploaded anywhere.

[CmdletBinding()]
param(
    [switch]$Installer,
    [switch]$SkipBuild,
    [switch]$Verify,
    [string]$OutDir = 'dist'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

. (Join-Path $PSScriptRoot 'windows-env.ps1')
$target = $env:CARGO_TARGET_DIR

function Need-Env([string]$name) {
    $v = [Environment]::GetEnvironmentVariable($name)
    if (-not $v -or -not (Test-Path $v)) { throw "$name is not set or does not exist (docs/windows-port.md, 2.2)" }
    return $v
}
$ffmpegDir = Need-Env 'FFMPEG_DIR'
$rubberDir = Need-Env 'RUBBERBAND_DIR'

# Version from the workspace manifest.
$version = (Select-String -Path (Join-Path $repo 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value

# The FFmpeg to ship must be the one whose source the release publishes.
$ffmpegPin = Get-Content (Join-Path $repo 'packaging\ffmpeg-windows.json') -Raw | ConvertFrom-Json
$ffVersion = (& (Join-Path $ffmpegDir 'bin\ffmpeg.exe') -hide_banner -version | Select-Object -First 1)
if ($ffVersion -notlike "ffmpeg version $($ffmpegPin.build) *") {
    throw "FFMPEG_DIR holds '$ffVersion', expected $($ffmpegPin.build) (packaging\ffmpeg-windows.json)"
}
# Likewise the libraries compiled into it, and Rubber Band's from vcpkg.
$sources = Get-Content (Join-Path $repo 'packaging\third-party-sources.json') -Raw | ConvertFrom-Json
if ($sources.ffmpeg_build -ne $ffmpegPin.build) {
    throw 'packaging\third-party-sources.json is for another FFmpeg build (docs/RELEASING.md)'
}
$flags = (& (Join-Path $ffmpegDir 'bin\ffmpeg.exe') -hide_banner -buildconf 2>&1) |
    ForEach-Object { "$_".Trim() } | Where-Object { $_.StartsWith('--') }
if (($flags -join ' ') -ne ($sources.windows_configure -join ' ')) {
    throw 'the configure line of FFMPEG_DIR differs from packaging\third-party-sources.json'
}
foreach ($port in $sources.windows_vcpkg.PSObject.Properties) {
    $spdx = Join-Path $rubberDir "share\$($port.Name)\vcpkg.spdx.json"
    if (-not (Test-Path $spdx)) { continue }
    $found = (Get-Content $spdx -Raw | ConvertFrom-Json).name -replace '^.*@| .*$|#.*$', ''
    if ($found -ne $port.Value) {
        throw "vcpkg has $($port.Name) $found, but its source is pinned at $($port.Value) (packaging\third-party-sources.json)"
    }
}
$name = "void-editor-$version-windows-x64"
Write-Host "Packaging $name (target folder $target)"

# --- Build -------------------------------------------------------------------
if (-not $SkipBuild) {
    # whisper-rs-sys does not rebuild when GGML_* / CMAKE_* change: clean it
    # once whenever the pinned flags differ from the last packaged build.
    $stamp = Join-Path $target 'void-whisper-flags.txt'
    $old = if (Test-Path $stamp) { (Get-Content $stamp -Raw).Trim() } else { '' }
    if ($old -ne $VoidWhisperStamp) {
        Write-Host 'whisper.cpp flags changed: cleaning whisper-rs-sys'
        cargo clean --release -p whisper-rs-sys
        if ($LASTEXITCODE -ne 0) { throw 'cargo clean failed' }
    }
    cargo build --release --locked -p void-editor
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    New-Item -ItemType Directory -Force $target | Out-Null
    Set-Content -Path $stamp -Value $VoidWhisperStamp -NoNewline
}
$exe = Join-Path $target 'release\void-editor.exe'
if (-not (Test-Path $exe)) { throw "$exe is missing: build first" }
$info = (Get-Item $exe).VersionInfo
if ($info.ProductName -ne 'Void Editor') {
    throw "$exe has no version information (was the icon resource embedded? see crates/app/build.rs)"
}
if ($info.ProductVersion -ne $version) { throw "$exe is version $($info.ProductVersion), not $($version): build again" }

# --- Find dumpbin (DLL imports) and the C++ runtime --------------------------
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path $vswhere)) { throw 'vswhere.exe not found: install the Visual Studio C++ build tools' }
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'no Visual Studio installation with the C++ tools' }
$dumpbin = Get-ChildItem (Join-Path $vs 'VC\Tools\MSVC') -Directory | Sort-Object Name -Descending |
    ForEach-Object { Join-Path $_.FullName 'bin\Hostx64\x64\dumpbin.exe' } | Where-Object { Test-Path $_ } |
    Select-Object -First 1
if (-not $dumpbin) { throw 'dumpbin.exe not found' }
$crtDir = Get-ChildItem (Join-Path $vs 'VC\Redist\MSVC') -Directory -ErrorAction SilentlyContinue |
    Sort-Object Name -Descending |
    ForEach-Object { Get-ChildItem (Join-Path $_.FullName 'x64') -Directory -Filter 'Microsoft.VC*.CRT' -ErrorAction SilentlyContinue } |
    Select-Object -First 1

function Get-Imports([string]$file) {
    & $dumpbin /nologo /dependents $file | ForEach-Object { $_.Trim() } | Where-Object { $_ -match '\.dll$' }
}

# --- Stage -------------------------------------------------------------------
$out = Join-Path $repo $OutDir
$stage = Join-Path $out $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null

Copy-Item $exe $stage
# The FFmpeg programs come from the same build as the libraries the editor
# links (proxies, reverse renders and export run them).
foreach ($p in 'ffmpeg.exe', 'ffprobe.exe') { Copy-Item (Join-Path $ffmpegDir "bin\$p") $stage }

# Every DLL the shipped programs import, found in the FFmpeg or vcpkg folders,
# and theirs in turn. Anything else is a Windows system DLL (or vulkan-1.dll,
# which comes with the GPU driver) and is not shipped.
$search = @((Join-Path $ffmpegDir 'bin'), (Join-Path $rubberDir 'bin'))
$queue = [System.Collections.Generic.Queue[string]]::new()
foreach ($f in Get-ChildItem $stage -Filter *.exe) { $queue.Enqueue($f.FullName) }
$shipped = @{}
$crtNeeded = $false
while ($queue.Count -gt 0) {
    foreach ($dll in Get-Imports $queue.Dequeue()) {
        $key = $dll.ToLowerInvariant()
        if ($shipped.ContainsKey($key)) { continue }
        if ($key -match '^(vcruntime140(_1)?|msvcp140(_\w+)?|concrt140|vcomp140)\.dll$') { $crtNeeded = $true; continue }
        $src = $search | ForEach-Object { Join-Path $_ $dll } | Where-Object { Test-Path $_ } | Select-Object -First 1
        if (-not $src) { continue }
        $shipped[$key] = $true
        Copy-Item $src $stage
        $queue.Enqueue((Join-Path $stage $dll))
    }
}
# The C++ runtime, app-local, so the zip runs without the VC++ redistributable.
if ($crtNeeded) {
    if (-not $crtDir) { throw 'the program needs the C++ runtime but VC\Redist was not found' }
    Copy-Item (Join-Path $crtDir.FullName '*.dll') $stage
}

# Licences and notes.
$lic = Join-Path $stage 'licenses'
New-Item -ItemType Directory -Force $lic | Out-Null
Copy-Item (Join-Path $repo 'LICENSE') (Join-Path $stage 'LICENSE.txt')
Copy-Item (Join-Path $repo 'THIRD-PARTY-LICENSES.md') $stage
foreach ($f in 'LICENSE', 'LICENSE.txt', 'README.txt') {
    $p = Join-Path $ffmpegDir $f
    if (Test-Path $p) { Copy-Item $p (Join-Path $lic "FFmpeg-$f") }
}
foreach ($port in 'rubberband', 'libsamplerate', 'sleef') {
    $p = Join-Path $rubberDir "share\$port\copyright"
    if (Test-Path $p) { Copy-Item $p (Join-Path $lic "$port-copyright.txt") }
}
# Where the release workflow publishes the source and the build configuration.
$repoUrl = 'https://github.com/NothingGaming12/Void-Editor'
$releaseUrl = "$repoUrl/releases/tag/v$version"
$assetUrl = "$repoUrl/releases/download/v$version"
$ffSource = Split-Path -Leaf $ffmpegPin.source_url
$ffConfig = "ffmpeg-$($ffmpegPin.version)-windows-build-configuration.txt"
# The src-* archives of the libraries, packed into one by release.py sources.
$srcBundle = "void-editor-$version-third-party-sources.tar"
@"
FFmpeg source code
==================

void-editor.exe uses FFmpeg's libraries (the av*.dll and sw*.dll files) and
runs ffmpeg.exe and ffprobe.exe. They are covered by the GNU General Public
License, version 3 (FFmpeg-LICENSE), and are shipped unmodified, exactly as
their builder published them:

  Version: $ffVersion
  Commit:  $($ffmpegPin.commit)
  Builder: $($ffmpegPin.binary_url)

The source code of this FFmpeg, how it was configured, and the source code of
the libraries compiled into it are published on the release page of this version
of Void Editor, next to the installer and the zip:

  Release page:  $releaseUrl
  Source:        $assetUrl/$ffSource
                 SHA-256 $($ffmpegPin.source_sha256)
  Configuration: $assetUrl/$ffConfig
  Libraries:     $assetUrl/$srcBundle
                 one archive (unpack it with tar -xf) that holds the source
                 archive of each library, unchanged, as listed in
                 $assetUrl/SOURCE-MANIFEST.txt
                 with each library's version, licence, origin and SHA-256

The same FFmpeg source archive is at $($ffmpegPin.source_url).

The libraries include x264, x265 and the others that FFmpeg-README.txt, next to
this file, lists, and the libraries those need. The manifest marks a version
"best" where the exact one used by the builder could not be proven. Patches or
build scripts of the builder are not published with that build and are not
included. The same archive holds the source of Rubber Band, libsamplerate
and SLEEF as used here.

Offer: these source files are offered for at least three years from the date
this version of Void Editor was released. If you cannot get them from the
release page, ask at $repoUrl/issues
and name the version above; you will be given them for no more than the cost of
sending them. Void Editor's own source is at $repoUrl.
"@ -replace "(?<!`r)`n", "`r`n" | Set-Content -Path (Join-Path $lic 'FFmpeg-SOURCE-OFFER.txt') -Encoding utf8
# The same configuration as a file of its own, for the release.
$config = @(
    'The FFmpeg in the Windows packages of Void Editor', ''
    "Build:         $($ffmpegPin.build)"
    "Archive:       $($ffmpegPin.binary_url)"
    "               SHA-256 $($ffmpegPin.binary_sha256)"
    "Source commit: $($ffmpegPin.commit)"
    "Source:        $($ffmpegPin.source_url)"
    "               SHA-256 $($ffmpegPin.source_sha256)"
    '', '--- ffmpeg -version ---', ''
    & (Join-Path $ffmpegDir 'bin\ffmpeg.exe') -hide_banner -version
    '', '--- ffmpeg -buildconf ---', ''
    & (Join-Path $ffmpegDir 'bin\ffmpeg.exe') -hide_banner -buildconf
    '', "--- the builder's README.txt ---", ''
    Get-Content (Join-Path $ffmpegDir 'README.txt')
)
[IO.File]::WriteAllText((Join-Path $out $ffConfig), (($config -join "`n") + "`n"))
$commit = (git rev-parse --short=10 HEAD 2>$null)
$files = (Get-ChildItem $stage -File | Sort-Object Name | ForEach-Object { "  $($_.Name)" }) -join "`r`n"
@"
Void Editor $version for Windows (64-bit)
Commit: $commit

Run void-editor.exe. Settings, caches and caption models go to
%APPDATA%\void-editor and %LOCALAPPDATA%\void-editor, not into this folder.

From the zip: nothing is installed; delete this folder to remove the program.
From the installer: remove it in Windows Settings > Apps > Installed apps.

Needs 64-bit Windows 10 or 11, a processor with AVX2 (2013 or newer) and a
current graphics driver. Vulkan is optional: with it, auto captions run on
the GPU, otherwise on the processor.

Void Editor is free software under the GNU General Public License, version 3
or later (LICENSE.txt). Source: https://github.com/NothingGaming12/Void-Editor

Bundled third-party programs and libraries (licences in licenses\ and
THIRD-PARTY-LICENSES.md):
- FFmpeg ($ffVersion), GPL build. How to get its
  source code: licenses\FFmpeg-SOURCE-OFFER.txt.
- Rubber Band Library (GPL-2.0-or-later), with libsamplerate (BSD-2-Clause)
  and SLEEF (BSL-1.0) where present, built with vcpkg.
- Microsoft Visual C++ runtime DLLs (vcruntime/msvcp), redistributed under
  the Visual Studio redistribution terms.

Files:
$files
"@ -replace "(?<!`r)`n", "`r`n" | Set-Content -Path (Join-Path $stage 'README.txt') -NoNewline -Encoding utf8

# sha256sum's format, so `sha256sum -c` and Get-FileHash can both check it.
function Write-Checksum([string]$file) {
    $hash = (Get-FileHash $file -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$file.sha256", "$hash *$(Split-Path -Leaf $file)`n")
    Write-Host "SHA-256 $hash"
}

$zip = Join-Path $out "$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $stage -DestinationPath $zip -CompressionLevel Optimal
$mb = [math]::Round((Get-Item $zip).Length / 1MB, 1)
Write-Host "Wrote $zip ($mb MB)"
Write-Checksum $zip
Write-Host "Shipped DLLs: $(($shipped.Keys | Sort-Object) -join ', ')"

# --- Verify --------------------------------------------------------------------
if ($Verify) {
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "void-zip-check-$PID"
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
    Expand-Archive -Path $zip -DestinationPath $tmp
    $dir = Join-Path $tmp $name
    $strip = @((Join-Path $ffmpegDir 'bin'), (Join-Path $rubberDir 'bin'), $ffmpegDir, $rubberDir) |
        ForEach-Object { $_.TrimEnd('\').ToLowerInvariant() }
    $savedPath = $env:Path
    try {
        $env:Path = (($env:Path -split ';') | Where-Object {
                $_ -and ($strip -notcontains $_.TrimEnd('\').ToLowerInvariant()) -and ($_ -notmatch 'vcpkg|ffmpeg')
            }) -join ';'
        Write-Host "Verifying in $dir with PATH stripped of FFmpeg and vcpkg"
        foreach ($p in 'ffmpeg.exe', 'ffprobe.exe') {
            & (Join-Path $dir $p) -hide_banner -version | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "$p does not start from the zip (exit $LASTEXITCODE)" }
        }
        # A short clip through the bundled ffmpeg, then the editor opens it,
        # draws a frame and exits: decode (FFmpeg DLLs), Rubber Band (linked),
        # the GPU and whisper (static) all load.
        $clip = Join-Path $tmp 'check.mp4'
        & (Join-Path $dir 'ffmpeg.exe') -v error -y -f lavfi -i testsrc2=s=640x360:r=30 -f lavfi -i sine=f=440 `
            -t 2 -c:v libx264 -pix_fmt yuv420p -c:a aac $clip
        if ($LASTEXITCODE -ne 0) { throw 'bundled ffmpeg could not encode a test clip' }
        $shot = Join-Path $tmp 'check.ppm'
        $p = Start-Process -FilePath (Join-Path $dir 'void-editor.exe') -ArgumentList @("`"$clip`"", '--screenshot', "`"$shot`"") `
            -WorkingDirectory $dir -PassThru -Wait
        if ($p.ExitCode -ne 0) {
            throw ('void-editor.exe failed from the zip (exit 0x{0:X8}; 0xC0000135 means a missing DLL)' -f $p.ExitCode)
        }
        if (-not (Test-Path $shot) -or (Get-Item $shot).Length -lt 1000) { throw 'void-editor.exe wrote no screenshot' }
        Write-Host 'Verified: the zip runs on its own.'
    } finally {
        $env:Path = $savedPath
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

# --- Installer -----------------------------------------------------------------
# Last, so with -Verify nothing is packed from a staging folder that doesn't run.
if ($Installer) {
    . (Join-Path $PSScriptRoot 'installer\inno-setup.ps1')
    $iscc = Get-InnoSetup (Join-Path $target 'tools')
    $setup = Join-Path $out "$name-setup.exe"
    if (Test-Path $setup) { Remove-Item -Force $setup }
    & $iscc /Q "/DAppVersion=$version" "/DStageDir=$stage" "/DOutputDir=$out" "/DOutputName=$name-setup" "/DInnoVersion=$InnoVersion" `
        (Join-Path $PSScriptRoot 'installer\void-editor.iss')
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed (exit $LASTEXITCODE)" }
    $mb = [math]::Round((Get-Item $setup).Length / 1MB, 1)
    Write-Host "Wrote $setup ($mb MB)"
    Write-Checksum $setup
}
