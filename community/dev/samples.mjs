// Made-up sounds and themes to try things with. Nothing here is a recording.

/** A mono 16-bit WAV of `seconds`, each sample from `wave(t)` (-1 to 1). */
export function wav(seconds, wave, rate = 48000) {
  const n = Math.round(seconds * rate);
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(Math.max(-1, Math.min(1, wave(i / rate))) * 32000), 44 + i * 2);
  return b;
}
const TAU = Math.PI * 2;
export const tone = (hz, seconds = 0.4) => wav(seconds, (t) => 0.5 * Math.sin(TAU * hz * t) * Math.exp(-6 * t));
export const sweep = (from, to, seconds = 0.7) =>
  wav(seconds, (t) => 0.5 * Math.sin(TAU * (from * t + ((to - from) * t * t) / (2 * seconds))) * Math.sin((Math.PI * t) / seconds));
export const noise = (seconds = 0.6) => wav(seconds, (t) => (Math.random() * 2 - 1) * 0.6 * Math.sin((Math.PI * t) / seconds) ** 2);

export const theme = (name, accent, window, panel, extra = "") =>
  Buffer.from(`theme_version = 1\nname = "${name}"\nbase = "dark"\n[background]\nwindow = "${window}"\npanel = "${panel}"\n[accent]\naccent = "${accent}"\n${extra}`);
