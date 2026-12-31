// Small sounds, made on the spot with Web Audio: no files to load. Off until the visitor asks.

let context = null;
let on = false;
let lastTick = 0;

export function setSound(wanted) {
  on = wanted;
  if (on && !context) {
    const Audio = window.AudioContext ?? window.webkitAudioContext;
    if (Audio) context = new Audio();
  }
  if (context?.state === "suspended") context.resume();
}

function tone(freq, start, length, { type = "sine", gain = 0.12, slide = 0 } = {}) {
  const t = context.currentTime + start;
  const osc = context.createOscillator();
  const amp = context.createGain();
  osc.type = type;
  osc.frequency.setValueAtTime(freq, t);
  if (slide) osc.frequency.exponentialRampToValueAtTime(Math.max(30, freq + slide), t + length);
  amp.gain.setValueAtTime(0.0001, t);
  amp.gain.exponentialRampToValueAtTime(gain, t + 0.01);
  amp.gain.exponentialRampToValueAtTime(0.0001, t + length);
  osc.connect(amp).connect(context.destination);
  osc.start(t);
  osc.stop(t + length + 0.05);
}

function noise(start, length, { from = 1200, to = 300, gain = 0.15 } = {}) {
  const t = context.currentTime + start;
  const frames = Math.floor(context.sampleRate * length);
  const buffer = context.createBuffer(1, frames, context.sampleRate);
  const data = buffer.getChannelData(0);
  for (let i = 0; i < frames; i += 1) data[i] = Math.random() * 2 - 1;
  const source = context.createBufferSource();
  source.buffer = buffer;
  const filter = context.createBiquadFilter();
  filter.type = "lowpass";
  filter.frequency.setValueAtTime(from, t);
  filter.frequency.exponentialRampToValueAtTime(to, t + length);
  const amp = context.createGain();
  amp.gain.setValueAtTime(gain, t);
  amp.gain.exponentialRampToValueAtTime(0.0001, t + length);
  source.connect(filter).connect(amp).connect(context.destination);
  source.start(t);
}

const SOUNDS = {
  // A till printing, then a small bell.
  receipt() {
    for (let i = 0; i < 7; i += 1) noise(i * 0.045, 0.03, { from: 4000, to: 2000, gain: 0.05 });
    tone(1568, 0.36, 0.5, { type: "triangle", gain: 0.08 });
    tone(2093, 0.4, 0.6, { type: "sine", gain: 0.04 });
  },
  noticed() {
    tone(660, 0, 0.14, { type: "square", gain: 0.05 });
    tone(520, 0.16, 0.22, { type: "square", gain: 0.05 });
  },
  mended() {
    tone(523, 0, 0.2, { type: "triangle", gain: 0.06 });
    tone(784, 0.12, 0.35, { type: "triangle", gain: 0.06 });
  },
  dead() {
    tone(110, 0, 0.5, { type: "sawtooth", gain: 0.08, slide: -60 });
    noise(0, 0.35, { from: 2500, to: 200, gain: 0.12 });
  },
  flood() {
    noise(0, 1.6, { from: 600, to: 120, gain: 0.25 });
    tone(80, 0.2, 1.2, { type: "sine", gain: 0.08, slide: -30 });
  },
  zap() {
    tone(1800, 0, 0.08, { type: "square", gain: 0.04, slide: -1200 });
  },
  proof() {
    tone(392, 0, 0.18, { type: "sine", gain: 0.07 });
    tone(392, 0.22, 0.18, { type: "sine", gain: 0.07 });
  },
  tick() {
    tone(2400, 0, 0.03, { type: "sine", gain: 0.015 });
  },
};

export function play(name) {
  if (!on || !context) return;
  if (name === "tick") {
    const now = performance.now();
    if (now - lastTick < 120) return;
    lastTick = now;
  }
  SOUNDS[name]?.();
}
