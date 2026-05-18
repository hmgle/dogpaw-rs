export const sound = {
  enabled: localStorage.getItem("xiangqi-sound") !== "off",
  pools: null,
  cursors: new Map(),
  primed: false,
  unlockPromise: null,
  ensurePools() {
    if (this.pools) return this.pools;

    const variants = {
      move: [
        { seed: 11, pitch: 1, brightness: 0.78, weight: 0.9, volume: 0.82 },
        { seed: 17, pitch: 0.96, brightness: 0.72, weight: 0.96, volume: 0.8 },
        { seed: 23, pitch: 1.04, brightness: 0.84, weight: 0.86, volume: 0.78 },
      ],
      capture: [
        { seed: 31, pitch: 0.88, brightness: 0.96, weight: 1.2, volume: 0.9 },
        { seed: 37, pitch: 0.92, brightness: 1, weight: 1.14, volume: 0.88 },
        { seed: 41, pitch: 0.84, brightness: 0.9, weight: 1.26, volume: 0.86 },
      ],
      check: [
        { seed: 53, pitch: 1.08, brightness: 1.04, weight: 0.94, volume: 0.84, accent: 1 },
        { seed: 59, pitch: 1.12, brightness: 1.1, weight: 0.9, volume: 0.82, accent: 1 },
        { seed: 61, pitch: 1.04, brightness: 1, weight: 0.98, volume: 0.84, accent: 1 },
      ],
    };

    this.pools = new Map(
      Object.entries(variants).map(([type, configs]) => [
        type,
        configs.map((config) => this.createAudio(makePieceDropUrl(config))),
      ]),
    );
    return this.pools;
  },
  createAudio(url) {
    const audio = new Audio(url);
    audio.preload = "auto";
    audio.volume = 1;
    audio.load();
    return audio;
  },
  unlock() {
    if (!this.enabled) return Promise.resolve(false);
    if (this.primed) return Promise.resolve(true);
    if (this.unlockPromise) return this.unlockPromise;

    const audios = [...this.ensurePools().values()].flat();
    this.unlockPromise = Promise.allSettled(
      audios.map((audio) => {
        audio.muted = true;
        this.rewind(audio);
        return audio.play();
      }),
    )
      .then((results) => {
        for (const audio of audios) {
          if (audio.muted) {
            audio.pause();
            this.rewind(audio);
            audio.muted = false;
          }
        }
        this.primed = results.some((result) => result.status === "fulfilled");
        return this.primed;
      })
      .finally(() => {
        this.unlockPromise = null;
      });

    return this.unlockPromise;
  },
  play(type = "move") {
    if (!this.enabled) return;

    const pool = this.ensurePools().get(type) ?? this.ensurePools().get("move");
    if (!pool?.length) {
      return;
    }

    const cursor = this.cursors.get(type) ?? 0;
    const audio = pool[cursor % pool.length];
    this.cursors.set(type, cursor + 1);

    audio.pause();
    audio.muted = false;
    this.rewind(audio);
    audio.play().catch(() => {
      void this.unlock();
    });
  },
  rewind(audio) {
    try {
      if (audio.readyState > 0) audio.currentTime = 0;
    } catch (_) {
      // Some browsers reject seeking before metadata is available.
    }
  },
};

export function bindSoundUnlock() {
  for (const eventName of ["pointerdown", "keydown"]) {
    // Firefox is more reliable when the audio source starts during a user gesture.
    document.addEventListener(
      eventName,
      () => {
        void sound.unlock();
      },
      { capture: true, passive: true },
    );
  }
}

export function syncSoundToggleButton(button) {
  button.textContent = sound.enabled ? "声" : "静";
  button.setAttribute("aria-label", sound.enabled ? "关闭音效" : "开启音效");
  button.title = sound.enabled ? "关闭音效" : "开启音效";
}

export function toggleSound(button) {
  sound.enabled = !sound.enabled;
  localStorage.setItem("xiangqi-sound", sound.enabled ? "on" : "off");
  syncSoundToggleButton(button);
  if (sound.enabled) void sound.unlock();
}

function makePieceDropUrl({
  seed,
  pitch = 1,
  brightness = 1,
  weight = 1,
  volume = 0.8,
  accent = 0,
}) {
  const sampleRate = 44100;
  const duration = 0.18;
  const frameCount = Math.ceil(sampleRate * duration);
  const bytesPerSample = 2;
  const dataOffset = 44;
  const buffer = new ArrayBuffer(dataOffset + frameCount * bytesPerSample);
  const view = new DataView(buffer);
  const random = mulberry32(seed);
  const modes = [
    { frequency: 185 * pitch, gain: 0.3 * weight, decay: 28 },
    { frequency: 420 * pitch, gain: 0.22, decay: 38 },
    { frequency: 690 * pitch, gain: 0.17 * brightness, decay: 50 },
    { frequency: 1040 * pitch, gain: 0.08 * brightness, decay: 72 },
  ].map((mode) => ({
    ...mode,
    phase: random() * Math.PI * 2,
    detune: 1 + (random() - 0.5) * 0.03,
  }));

  writeAscii(view, 0, "RIFF");
  view.setUint32(4, 36 + frameCount * bytesPerSample, true);
  writeAscii(view, 8, "WAVE");
  writeAscii(view, 12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * bytesPerSample, true);
  view.setUint16(32, bytesPerSample, true);
  view.setUint16(34, 8 * bytesPerSample, true);
  writeAscii(view, 36, "data");
  view.setUint32(40, frameCount * bytesPerSample, true);

  for (let frame = 0; frame < frameCount; frame += 1) {
    const t = frame / sampleRate;
    const progress = frame / frameCount;
    const attackNoise = (random() * 2 - 1) * Math.exp(-t * 360) * 0.38 * brightness;
    const feltNoise = (random() * 2 - 1) * Math.exp(-t * 90) * 0.055 * weight;
    const firstImpact = Math.sin(2 * Math.PI * 120 * pitch * t) * Math.exp(-t * 52) * 0.22 * weight;
    const secondTap =
      t > 0.018
        ? Math.sin(2 * Math.PI * 310 * pitch * (t - 0.018)) * Math.exp(-(t - 0.018) * 110) * 0.075
        : 0;
    const resonance = modes.reduce((sum, mode) => {
      return (
        sum +
        Math.sin(2 * Math.PI * mode.frequency * mode.detune * t + mode.phase) *
          Math.exp(-t * mode.decay) *
          mode.gain
      );
    }, 0);
    const checkAccent =
      accent * Math.sin(2 * Math.PI * 1450 * pitch * t + 0.4) * Math.exp(-t * 34) * 0.045;
    const fadeOut = Math.min(1, (1 - progress) / 0.18);
    const sample =
      (attackNoise + feltNoise + firstImpact + secondTap + resonance + checkAccent) *
      volume *
      fadeOut;
    view.setInt16(dataOffset + frame * bytesPerSample, clampPcm16(softClip(sample)), true);
  }

  return URL.createObjectURL(new Blob([buffer], { type: "audio/wav" }));
}

function mulberry32(seed) {
  return function nextRandom() {
    let value = (seed += 0x6d2b79f5);
    value = Math.imul(value ^ (value >>> 15), value | 1);
    value ^= value + Math.imul(value ^ (value >>> 7), value | 61);
    return ((value ^ (value >>> 14)) >>> 0) / 4294967296;
  };
}

function softClip(value) {
  return Math.tanh(value * 1.35);
}

function clampPcm16(value) {
  const clamped = Math.max(-1, Math.min(1, value));
  return Math.round(clamped * 32767);
}

function writeAscii(view, offset, value) {
  for (let index = 0; index < value.length; index += 1) {
    view.setUint8(offset + index, value.charCodeAt(index));
  }
}
