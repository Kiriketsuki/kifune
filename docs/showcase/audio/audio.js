// Live and offline contexts share the instrument rack and the event-clock scheduler.
class Sounding {
  constructor(context) {
    this.ctx = context;
    const bus = context.createGain(),
      limiter = context.createDynamicsCompressor();
    this.bus = bus;
    this.analyser = context.createAnalyser();
    this.analyser.fftSize = 512;
    const echo = context.createDelay(),
      wet = context.createGain(),
      filter = context.createBiquadFilter();
    echo.delayTime.value = 0.238;
    wet.gain.value = 0.18;
    filter.frequency.value = 2100;
    bus.connect(echo).connect(filter).connect(wet).connect(limiter);
    limiter.threshold.value = -17;
    limiter.ratio.value = 5;
    bus.connect(limiter).connect(this.analyser).connect(context.destination);
    const noise = context.createBuffer(
      1,
      context.sampleRate * 2,
      context.sampleRate,
    );
    const data = noise.getChannelData(0);
    let seed = 617;
    for (let i = 0; i < data.length; i++) {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      data[i] = seed / 2147483648 - 1;
    }
    this.noise = noise;
    this.sources = new Set();
  }
  reset() {
    for (const s of this.sources) {
      try {
        s.stop();
      } catch {}
    }
    this.sources.clear();
  }
  note(when, length, midi, voice, level, pan) {
    if (length <= 0.001) return;
    const c = this.ctx,
      start = Math.max(when, c.currentTime),
      end = start + length;
    const gain = c.createGain(),
      p = c.createStereoPanner(),
      filter = c.createBiquadFilter();
    p.pan.value = pan;
    filter.connect(gain).connect(p).connect(this.bus);
    const swell = ["reed", "flute", "drone", "surf", "storm", "bow"].includes(
      voice,
    );
    const attack = Math.min(length * 0.34, swell ? 0.32 : 0.009);
    gain.gain.setValueAtTime(0.0001, start);
    gain.gain.exponentialRampToValueAtTime(
      Math.max(0.0002, level),
      start + attack,
    );
    gain.gain.exponentialRampToValueAtTime(0.0001, end);
    filter.type = "lowpass";
    filter.frequency.value =
      voice === "storm"
        ? 970
        : voice === "surf"
          ? 1550
          : voice === "drone"
            ? 260
            : 4200;
    const hz = 440 * 2 ** ((midi - 69) / 12);
    let parts = 0;
    const connect = (s, vol) => {
      const g = c.createGain();
      g.gain.value = vol;
      s.connect(g).connect(filter);
      parts++;
      this.sources.add(s);
      s.onended = () => {
        this.sources.delete(s);
        s.disconnect();
        g.disconnect();
        if (--parts === 0) {
          filter.disconnect();
          gain.disconnect();
          p.disconnect();
        }
      };
      s.start(start);
      s.stop(end);
    };
    function osc(type, ratio, vol, detune = 0) {
      const s = c.createOscillator();
      s.type = type;
      s.frequency.value = hz * ratio;
      s.detune.value = detune;
      connect(s, vol);
    }
    if (voice === "storm" || voice === "surf") {
      const s = c.createBufferSource();
      s.buffer = this.noise;
      s.loop = true;
      connect(s, voice === "storm" ? 1.1 : 0.7);
      filter.frequency.setValueAtTime(voice === "storm" ? 1800 : 900, start);
      filter.frequency.exponentialRampToValueAtTime(180, end);
      osc("triangle", 0.5, 0.65);
    } else if (voice === "bell" || voice === "glass") {
      osc("sine", 1, 1);
      osc("sine", voice === "bell" ? 2.71 : 2.001, 0.34);
      osc("sine", 4.09, 0.12);
    } else if (voice === "wire" || voice === "wood") {
      osc("triangle", 1, 0.85);
      osc("sine", voice === "wood" ? 3.97 : 2.01, 0.31);
      filter.frequency.setValueAtTime(3700, start);
      filter.frequency.exponentialRampToValueAtTime(460, end);
    } else {
      osc(voice === "reed" ? "sawtooth" : "sine", 1, 0.72);
      osc("triangle", voice === "flute" ? 2 : 1, 0.32, 6);
      filter.frequency.value = voice === "reed" ? 750 : 1200;
    }
  }
  window(score, left, right, clock, restore = false) {
    for (const e of score.during(left, right)) {
      const [name, voice, root, pattern, speed] = Harbour.motifs[e.key];
      const state = score.stats(e.start),
        span = e.end - e.start;
      const beat = 60 / state.bpm;
      const gap = Math.min(beat * speed, span / pattern.length);
      const emit = (t, d, n, v, a, p = e.boat.pan) => {
        d = Math.min(d, e.end - t);
        if (t >= right || t + d <= left || (t < left && !restore)) return;
        const offset = Math.max(0, left - t);
        this.note(clock + Math.max(0, t - left), d - offset, n, v, a, p);
      };
      const first = Math.max(
        0,
        Math.floor((left - e.start) / gap) - (restore ? 4 : 0),
      );
      for (let j = first; ; j++) {
        const t = e.start + j * gap;
        if (t >= Math.min(right, e.end) - 1e-9) break;
        const shift = [0, 7, -5, 0][e.boat.n % 4];
        const n = root + pattern[j % pattern.length] + shift;
        emit(t, gap * (voice === "bell" ? 2.8 : 1.44), n, voice, 0.22);
        if (state.density >= 2 && j % 2 === 0) {
          emit(t + gap * 0.5, gap * 0.45, n - 12, "wood", 0.095);
        }
        if (state.density >= 4)
          emit(t + gap * 0.75, gap * 0.35, n + 7, "glass", 0.065);
        if (e.key === "rollback") {
          emit(t, gap * 1.85, 31 + (j % 3), "storm", 0.39);
          emit(t + gap * 0.22, 0.11, 88 - (j % 4), "wire", 0.13, -e.boat.pan);
        }
      }
      const bar = Math.min(span, beat * 4);
      for (let j = Math.max(0, Math.floor((left - e.start) / bar) - 1); ; j++) {
        const t = e.start + j * bar;
        if (t >= Math.min(right, e.end) - 1e-9) break;
        const s = score.stats(t),
          bass = [38, 43, 45, 38][(j + e.boat.n) % 4];
        emit(t, bar, bass, "bow", 0.16);
        emit(
          t,
          bar,
          bass + (s.rate >= 0.5 ? 16 : 15),
          "flute",
          0.05 + s.rate * 0.055,
        );
        if (s.rate > 0.6) emit(t, bar, bass + 21, "flute", 0.075);
        if (s.cost > 0)
          emit(
            t,
            bar,
            26,
            "drone",
            Math.min(0.27, 0.055 * Math.log1p(s.cost / 800)),
          );
      }
    }
  }
}
class Transport {
  constructor(score) {
    this.score = score;
    this.position = 0;
    this.running = false;
  }
  get time() {
    return this.running
      ? Math.min(this.score.duration, this.ctx.currentTime - this.origin)
      : this.position;
  }
  async start() {
    this.ctx ??= new AudioContext();
    this.rack ??= new Sounding(this.ctx);
    await this.ctx.resume();
    if (this.running) return;
    if (this.position >= this.score.duration) this.position = 0;
    this.running = true;
    this.restart();
    this.timer = setInterval(() => this.pump(), 40);
  }
  restart() {
    this.rack.reset();
    this.origin = this.ctx.currentTime - this.position;
    this.cursor = this.position;
    this.restore = true;
    this.pump();
  }
  pump() {
    if (!this.running) return;
    const now = this.time;
    if (now >= this.score.duration) {
      this.pause();
      return;
    }
    if (this.cursor < now - 0.12) {
      this.cursor = now;
      this.restore = true;
    }
    const until = Math.min(this.score.duration, now + 0.18);
    if (until > this.cursor)
      this.rack.window(
        this.score,
        this.cursor,
        until,
        this.origin + this.cursor,
        this.restore,
      );
    this.cursor = until;
    this.restore = false;
  }
  pause() {
    this.position = this.time;
    this.running = false;
    clearInterval(this.timer);
    this.rack?.reset();
  }
  seek(t) {
    this.position = Math.max(0, Math.min(this.score.duration, t));
    if (this.running) this.restart();
  }
}
async function suiteWave(score) {
  const rate = 32000,
    c = new OfflineAudioContext(2, Math.ceil(score.duration * rate), rate);
  new Sounding(c).window(score, 0, score.duration, 0);
  const rendered = await c.startRendering(),
    n = rendered.length;
  const bytes = new ArrayBuffer(44 + 4 * n),
    view = new DataView(bytes);
  const tag = (p, s) =>
    [...s].forEach((ch, i) => view.setUint8(p + i, ch.charCodeAt(0)));
  tag(0, "RIFF");
  view.setUint32(4, 36 + 4 * n, true);
  tag(8, "WAVE");
  tag(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 2, true);
  view.setUint32(24, rate, true);
  view.setUint32(28, rate * 4, true);
  view.setUint16(32, 4, true);
  view.setUint16(34, 16, true);
  tag(36, "data");
  view.setUint32(40, n * 4, true);
  for (let side = 0; side < 2; side++) {
    const d = rendered.getChannelData(side);
    for (let i = 0; i < n; i++)
      view.setInt16(
        44 + i * 4 + side * 2,
        Math.round(Math.max(-1, Math.min(1, d[i])) * 32767),
        true,
      );
  }
  return new Blob([bytes], { type: "audio/wav" });
}
