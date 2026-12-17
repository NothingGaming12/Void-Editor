#!/usr/bin/env python3
"""Make the demo media used for the landing page screenshots.

    python website/tools/make-demo-media.py OUT_DIR [--seconds 24]

The pictures are real public-domain space images from NASA's image library
(Hubble, Webb and a photo taken from the International Space Station), listed
in IMAGES below and credited in website/CREDITS.md. They are downloaded once
into OUT_DIR/sources/, cropped (16:9 and 9:16) and turned into slow 1920x1080
(and 1080x1920) 60 fps clips with FFmpeg's zoompan: a gentle push in and
drift, nothing else. Nothing is drawn, generated or altered beyond the crop
and the camera move.

Every clip gets a soft generated chord as its sound, so the timeline draws
waveforms. `talk.mp4` and `talk-vertical.mp4` carry a synthetic voice
reading a short generic script, for the auto captions shots: made with
`espeak-ng` when it is installed, else with the speech synthesizer built into
Windows (System.Speech, through Windows PowerShell). Without either, they are
skipped. No footage, music or recorded voice is used.

The screenshots themselves are taken with the editor's own `--screenshot`
mode (see website/README.md, Screenshots); always launch it with
VOID_CONFIG_DIR, VOID_DATA_DIR and VOID_CACHE_DIR pointing at scratch folders.

Needs `ffmpeg` and `ffprobe` on PATH, and network access for the first run.
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
import urllib.request
from pathlib import Path

ASSETS = "https://images-assets.nasa.gov/image/{id}/{id}~orig.{ext}"
PAGE = "https://images.nasa.gov/details/{id}"

# key: NASA id, file type, 16:9 crop and 9:16 crop (x, y, w, h as fractions of
# the original; None: no vertical version), and the drift direction (dx, dy).
# Titles, credits and licences: website/CREDITS.md.
IMAGES = {
    "veil": ("GSFC_20171208_Archive_e000607", "jpg", (0.25, 0.25, 0.75, 0.75), None, (-1, -0.5)),
    "crab": ("PIA21474", "jpg", (0.0, 0.144, 1.0, 0.712), (0.28, 0.0, 0.444, 1.0), (1, 0)),
    "whirlpool": ("GSFC_20171208_Archive_e001925", "jpg", (0.0, 0.26, 1.0, 0.4175), (0.12, 0.0, 0.758, 1.0), (0, 1)),
    "aurora": ("iss030e177670", "jpg", (0.0, 0.08, 1.0, 0.845), (0.3, 0.0, 0.374, 1.0), (1, 0)),
    "mystic": ("PIA15985", "jpg", (0.0, 0.16, 1.0, 0.611), (0.36, 0.0, 0.518, 1.0), (0, -1)),
    "deepfield": ("webb_first_deep_field", "png", (0.0, 0.225, 1.0, 0.551), (0.21, 0.0, 0.574, 1.0), (-1, 1)),
}

# A soft chord per clip (Hz), so every clip has a sound and a waveform.
CHORDS = {
    "veil": (110.0, 164.8, 220.0),
    "crab": (98.0, 146.8, 233.1),
    "whirlpool": (130.8, 196.0, 261.6),
    "aurora": (87.3, 130.8, 207.7),
    "mystic": (116.5, 174.6, 233.1),
    "deepfield": (73.4, 110.0, 174.6),
}

SCRIPT = (
    "Hi everyone, and welcome back. "
    "Today we are making a short video from scratch. "
    "First, drop your clips on the timeline. "
    "Then trim the slow parts, and add a zoom where it matters. "
    "Pick a caption style you like. "
    "When it looks good, export it in one click. "
    "Thanks for watching, and see you next time!"
)


def run(cmd: list[str]) -> None:
    print(">", " ".join(str(c) for c in cmd[:8]), "...")
    subprocess.run([str(c) for c in cmd], check=True)


def fetch(sources: Path) -> dict[str, Path]:
    """Download each original once (from NASA's image library)."""
    sources.mkdir(parents=True, exist_ok=True)
    got = {}
    for key, (nid, ext, *_rest) in IMAGES.items():
        dst = sources / f"{nid}.{ext}"
        if not dst.exists():
            url = ASSETS.format(id=nid, ext=ext)
            print("download", url)
            req = urllib.request.Request(url, headers={"User-Agent": "void-editor-website-demo-media"})
            with urllib.request.urlopen(req, timeout=120) as r, open(dst.with_suffix(".part"), "wb") as f:
                shutil.copyfileobj(r, f)
            dst.with_suffix(".part").replace(dst)
        got[key] = dst
    return got


def chord(key: str, secs: float) -> list[str]:
    a, b, c = CHORDS[key]
    swell = "(0.55+0.45*sin(2*PI*t/5))"
    expr = f"0.22*{swell}*(sin(2*PI*{a}*t)+0.6*sin(2*PI*{b}*t)+0.35*sin(2*PI*{c}*t))*min(1,t/1.5)"
    return ["-f", "lavfi", "-i", f"aevalsrc='{expr}|{expr}':s=48000:d={secs}"]


def motion(src: Path, crop: tuple, drift: tuple, size: tuple[int, int], secs: float) -> str:
    """The filter: crop, scale to twice the output, then a slow push in and drift."""
    x, y, w, h = crop
    ow, oh = size
    n = round(secs * 60)
    dx, dy = drift
    # zoom 1.0 to 1.10; the window drifts across the spare room it leaves.
    z = f"1+0.10*on/{n}"
    px = f"(iw-iw/zoom)*(0.5+{0.5 * dx}*on/{n})"
    py = f"(ih-ih/zoom)*(0.5+{0.5 * dy}*on/{n})"
    return (
        f"crop=iw*{w}:ih*{h}:iw*{x}:ih*{y},scale={ow * 2}:{oh * 2}:flags=lanczos,setsar=1,"
        # the picture is decoded, cropped and scaled once, then repeated
        f"loop=loop={n - 1}:size=1:start=0,"
        f"zoompan=z='{z}':x='{px}':y='{py}':d=1:s={ow}x{oh}:fps=60,format=yuv420p"
    )


def clip(out: Path, img: Path, vf: str, aud: list[str], secs: float, handler: str) -> None:
    run(
        ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-i", img, *aud, "-vf", vf, "-map", "0:v", "-map", "1:a", "-t", f"{secs}"]
        + ["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-c:a", "aac", "-b:a", "160k"]
        + ["-metadata:s:a:0", f"handler_name={handler}", "-metadata:s:a:0", f"title={handler}", out]
    )


def voice(wav: Path) -> bool:
    if shutil.which("espeak-ng"):
        run(["espeak-ng", "-v", "en-us", "-s", "150", "-w", wav, SCRIPT])
        return True
    if sys.platform == "win32" and shutil.which("powershell"):
        ps = (
            "Add-Type -AssemblyName System.Speech;"
            "$s = New-Object System.Speech.Synthesis.SpeechSynthesizer;"
            "$s.Rate = 0;"
            f"$s.SetOutputToWaveFile('{wav}');"
            f"$s.Speak('{SCRIPT.replace(chr(39), chr(39) * 2)}');"
            "$s.Dispose()"
        )
        run(["powershell", "-NoProfile", "-Command", ps])
        return wav.exists()
    return False


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("out", type=Path)
    ap.add_argument("--seconds", type=float, default=24.0)
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    imgs = fetch(a.out / "sources")
    for key, (_nid, _ext, crop, vcrop, drift) in IMAGES.items():
        vf = motion(imgs[key], crop, drift, (1920, 1080), a.seconds)
        if (a.out / f"{key}.mp4").exists() and (not vcrop or (a.out / f"{key}-vertical.mp4").exists()):
            continue  # already made (delete it to remake)
        clip(a.out / f"{key}.mp4", imgs[key], vf, chord(key, a.seconds), a.seconds, "Ambience")
        if vcrop:
            vf = motion(imgs[key], vcrop, drift, (1080, 1920), a.seconds)
            clip(a.out / f"{key}-vertical.mp4", imgs[key], vf, chord(key, a.seconds), a.seconds, "Ambience")
    wav = a.out / "voice.wav"
    if voice(wav):
        # The voice over a slow move on a picture, with a second of quiet before
        # it and 1.5 s after; audio and video the same length (auto captions
        # need the audio to last as long as the video): talk.mp4 (16:9) and
        # talk-vertical.mp4 (9:16, for the Shorts shot).
        probe = ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(wav)]
        total = float(subprocess.run(probe, check=True, capture_output=True, text=True).stdout) + 2.5
        for name, key, crop, size in (
            ("talk", "aurora", IMAGES["aurora"][2], (1920, 1080)),
            ("talk-vertical", "mystic", IMAGES["mystic"][3], (1080, 1920)),
        ):
            vf = motion(imgs[key], crop, IMAGES[key][4], size, total)
            aud = ["-i", wav]
            run(
                ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y"]
                + ["-i", imgs[key], *aud, "-filter_complex"]
                + [f"[0:v]{vf}[v];[1:a]adelay=1000|1000,apad,aformat=sample_rates=48000:channel_layouts=stereo[a]"]
                + ["-map", "[v]", "-map", "[a]", "-t", f"{total:.3f}", "-c:v", "libx264", "-crf", "18"]
                + ["-c:a", "aac", "-b:a", "160k", "-metadata:s:a:0", "handler_name=Voice"]
                + ["-metadata:s:a:0", "title=Voice", a.out / f"{name}.mp4"]
            )
        wav.unlink()
    else:
        print("no espeak-ng or Windows speech: talk.mp4 skipped")
    print("done:", a.out)
    print("credits: website/CREDITS.md; sources:", ", ".join(PAGE.format(id=v[0]) for v in IMAGES.values()))


if __name__ == "__main__":
    main()
