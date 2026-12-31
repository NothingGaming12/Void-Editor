// Sounds: what an upload really is, and re-encoding it.
//
// The uploaded bytes are never served. FFmpeg decodes them, with time, CPU and
// memory limits, and writes a new MP3 with no tags, pictures or chapters.

import { spawn } from "node:child_process";
import { stat } from "node:fs/promises";

/** An error whose message is for the person who uploaded the file. */
export class Refused extends Error {}

/** The container by its first bytes: the FFmpeg reader to use, or null. */
export function sniffSound(b) {
  const at = (i, s) => b.length >= i + s.length && b.toString("latin1", i, i + s.length) === s;
  if (at(0, "RIFF") && at(8, "WAVE")) return "wav";
  if (at(0, "fLaC")) return "flac";
  if (at(0, "OggS")) return "ogg";
  if (at(0, "ID3")) return "mp3";
  // An MPEG audio frame: sync, layer III, a real bit rate and sample rate.
  if (b.length > 4 && b[0] === 0xff && (b[1] & 0xe6) === 0xe2 && b[2] >> 4 !== 15 && b[2] >> 4 !== 0 && (b[2] & 12) !== 12)
    return "mp3";
  return null;
}

/** At most `atOnce` jobs running and `waiting` in line; more are refused. */
export class Queue {
  constructor(atOnce, waiting) {
    Object.assign(this, { free: atOnce, waiting, line: [] });
  }
  async run(job) {
    if (this.free > 0) this.free--;
    else {
      if (this.line.length >= this.waiting) throw new Refused("The site is busy with other uploads. Try again in a minute.");
      await new Promise((go) => this.line.push(go));
    }
    try {
      return await job();
    } finally {
      const next = this.line.shift();
      if (next) next();
      else this.free++;
    }
  }
}

/** Runs a program with no environment to speak of and hard limits. */
function run(program, args, seconds) {
  let command = program;
  let list = args;
  if (process.platform === "linux") {
    // Memory (KB), CPU seconds, file size (blocks of 512 bytes) and no core files.
    const script = `ulimit -v 1500000; ulimit -t ${seconds}; ulimit -f 200000; ulimit -c 0; exec "$@"`;
    [command, list] = ["/bin/sh", ["-c", script, "sh", program, ...args]];
  }
  const env = { PATH: process.env.PATH, LANG: "C" };
  if (process.platform === "win32") env.SystemRoot = process.env.SystemRoot;
  return new Promise((done, failed) => {
    const child = spawn(command, list, { env, stdio: ["ignore", "pipe", "ignore"], windowsHide: true });
    let out = "";
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill("SIGKILL");
    }, seconds * 1000);
    child.stdout.on("data", (d) => {
      if (out.length < 65536) out += d.toString("latin1");
    });
    child.on("error", (e) => {
      clearTimeout(timer);
      failed(e);
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      done({ ok: code === 0 && !timedOut, timedOut, out });
    });
  });
}

/** FFmpeg may only open the one file it is given, with the one reader we chose. */
const input = (format, file) => ["-protocol_whitelist", "file", "-format_whitelist", format, "-f", format, "-i", `file:${file}`];

async function probe(config, format, file) {
  const args = ["-v", "error", "-max_alloc", "268435456", ...input(format, file)];
  args.push("-select_streams", "a:0", "-show_entries", "stream=channels,sample_rate:format=duration", "-of", "json");
  const { ok, out } = await run(config.ffprobe, args, 15);
  if (!ok) return null;
  try {
    const info = JSON.parse(out);
    const s = info.streams?.[0];
    return s ? { channels: Number(s.channels), rate: Number(s.sample_rate), seconds: Number(info.format?.duration) } : null;
  } catch {
    return null;
  }
}

/** Re-encodes `from` to the MP3 `to`. Returns its size and length. */
export async function convertSound(config, format, from, to) {
  const broken = "This file could not be read as a sound. Export it again as WAV, FLAC, MP3 or Ogg.";
  const info = await probe(config, format, from);
  if (!info || !(info.channels >= 1 && info.channels <= 8) || !(info.rate >= 4000 && info.rate <= 384000)) throw new Refused(broken);
  const tooLong = `Sounds can be up to ${config.maxSoundSeconds / 60} minutes long.`;
  if (info.seconds > config.maxSoundSeconds + 1) throw new Refused(tooLong);

  const args = ["-v", "error", "-nostdin", "-max_alloc", "268435456", "-threads", "1", ...input(format, from)];
  args.push("-map", "0:a:0", "-vn", "-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1");
  // One second more than allowed, so a file that lies about its length is caught.
  args.push("-t", String(config.maxSoundSeconds + 1), "-ar", "48000", "-ac", info.channels === 1 ? "1" : "2");
  args.push("-c:a", "libmp3lame", "-q:a", "0", "-write_xing", "1", "-id3v2_version", "0", "-fflags", "+bitexact");
  args.push("-flags:a", "+bitexact", "-fs", "60000000", "-f", "mp3", "-y", `file:${to}`);
  const { ok, timedOut } = await run(config.ffmpeg, args, config.convertSeconds);
  if (timedOut) throw new Refused("Converting this file took too long. Try a shorter or simpler one.");
  if (!ok) throw new Refused(broken);

  const made = await probe(config, "mp3", to);
  const size = (await stat(to)).size;
  if (!made || !(made.seconds >= 0.02) || !size) throw new Refused("There is no sound in this file.");
  if (made.seconds > config.maxSoundSeconds + 0.5) throw new Refused(tooLong);
  return { size, ms: Math.round(made.seconds * 1000) };
}
