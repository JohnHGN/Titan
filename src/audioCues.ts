// Titan Audio Cues — 44.1 kHz STEREO freshly synthesized crystalline chimes.
// Zero external audio files, zero temp/AppData cache, zero OS beep calls.
// Every trigger (click, global hotkey, voice command, language switch) routes strictly here.

const SAMPLE_RATE = 44_100;

/** Smooth raised-cosine fade-in / fade-out guarantee (exact 0 at both endpoints, zero click). */
function applyClickFreeEnds(ch: Float32Array, fadeInSamples: number, fadeOutSamples: number): void {
  const n = ch.length;
  const fi = Math.min(fadeInSamples, Math.floor(n / 2));
  const fo = Math.min(fadeOutSamples, Math.floor(n / 2));
  for (let i = 0; i < fi; i++) {
    const w = 0.5 * (1 - Math.cos((Math.PI * i) / fi));
    ch[i] *= w;
  }
  for (let i = 0; i < fo; i++) {
    const idx = n - 1 - i;
    const w = 0.5 * (1 - Math.cos((Math.PI * i) / fo));
    ch[idx] *= w;
  }
}

/** Gentle 1-pole low-pass filter to warm the descending Stop chime. */
function lowPassInPlace(ch: Float32Array, sampleRate: number, cutoffHz: number): void {
  const rc = 1 / (2 * Math.PI * cutoffHz);
  const dt = 1 / sampleRate;
  const alpha = dt / (rc + dt);
  let y = 0;
  for (let i = 0; i < ch.length; i++) {
    y += alpha * (ch[i] - y);
    ch[i] = y;
  }
}

/** Adds subtle stereo ethereal tail shimmer baked offline into L/R buffers. */
function addEtherealTail(
  left: Float32Array,
  right: Float32Array,
  sampleRate: number,
  mix: number
): void {
  const tap1 = Math.floor(sampleRate * 0.032);
  const tap2 = Math.floor(sampleRate * 0.061);
  for (let i = left.length - 1; i >= tap2; i--) {
    left[i] += right[i - tap1] * mix * 0.65 + left[i - tap2] * mix * 0.35;
    right[i] += left[i - tap1] * mix * 0.65 + right[i - tap2] * mix * 0.35;
  }
}

export class GlassAudioCues {
  private ctx: AudioContext | null = null;
  private startBuf: AudioBuffer | null = null;
  private stopBuf: AudioBuffer | null = null;
  private tickBuf: AudioBuffer | null = null;
  private enabled = true;
  private volume = 0.45;

  public configure(enabled: boolean, volume: number): void {
    this.enabled = enabled;
    this.volume = Math.max(0, Math.min(1, volume));
  }

  private ensureContextAndBuffers(): AudioContext | null {
    if (!this.ctx) {
      const AudioCtx =
        window.AudioContext ||
        (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!AudioCtx) return null;
      this.ctx = new AudioCtx({ sampleRate: SAMPLE_RATE });
    }
    if (!this.startBuf || !this.stopBuf || !this.tickBuf) {
      this.startBuf = this.buildStartChime(this.ctx);
      this.stopBuf = this.buildStopChime(this.ctx);
      this.tickBuf = this.buildTickChime(this.ctx);
    }
    return this.ctx;
  }

  /** Pre-generate buffers cleanly on startup without blocking UI. */
  public warmUp(): void {
    if (!this.enabled) return;
    window.setTimeout(() => {
      try {
        this.ensureContextAndBuffers();
      } catch {
        // Defer safely until first user interaction if blocked by policy
      }
    }, 80);
  }

  /**
   * Start Listening Chime (44.1 kHz stereo, ~205ms):
   * Crisp, uplifting two-note ascending crystalline harmonic chime: E5 (659.25 Hz) -> B5 (987.77 Hz)
   * with delicate stereo octave shimmer and smooth click-free ADSR envelope.
   */
  private buildStartChime(ctx: AudioContext): AudioBuffer {
    const sr = ctx.sampleRate || SAMPLE_RATE;
    const dur = 0.205;
    const len = Math.floor(sr * dur);
    const buf = ctx.createBuffer(2, len, sr);
    const L = buf.getChannelData(0);
    const R = buf.getChannelData(1);

    const addCrystalNote = (
      tStart: number,
      noteDur: number,
      f0: number,
      amp: number,
      pan: number
    ) => {
      const i0 = Math.floor(tStart * sr);
      const n = Math.floor(noteDur * sr);
      const gainL = Math.cos(((pan + 1) * Math.PI) / 4);
      const gainR = Math.sin(((pan + 1) * Math.PI) / 4);
      for (let i = 0; i < n && i0 + i < len; i++) {
        const t = i / sr;
        // Smooth attack (5.5ms), graceful exponential decay + gentle release
        const attack = 1 - Math.exp(-t / 0.0055);
        const decay = Math.exp(-t / (noteDur * 0.36));
        const env = attack * decay;
        const shim = Math.exp(-t / 0.055);

        const baseL =
          Math.sin(2 * Math.PI * f0 * t) * 0.64 +
          Math.sin(2 * Math.PI * (f0 * 2.0) * t) * 0.22 * shim +
          Math.sin(2 * Math.PI * (f0 * 3.002) * t) * 0.09 * Math.exp(-t / 0.032) +
          Math.sin(2 * Math.PI * (f0 * 4.0) * t) * 0.05 * Math.exp(-t / 0.022);
        // Very subtle harmonic detune across stereo channels creates airy crystalline width
        const baseR =
          Math.sin(2 * Math.PI * (f0 * 1.0012) * t) * 0.64 +
          Math.sin(2 * Math.PI * (f0 * 2.0018) * t) * 0.22 * shim +
          Math.sin(2 * Math.PI * (f0 * 3.0) * t) * 0.09 * Math.exp(-t / 0.032) +
          Math.sin(2 * Math.PI * (f0 * 3.998) * t) * 0.05 * Math.exp(-t / 0.022);

        L[i0 + i] += baseL * env * amp * gainL;
        R[i0 + i] += baseR * env * amp * gainR;
      }
    };

    addCrystalNote(0.0, 0.135, 659.25, 0.30, -0.18);   // E5
    addCrystalNote(0.064, 0.141, 987.77, 0.32, 0.20);  // B5

    addEtherealTail(L, R, sr, 0.14);
    applyClickFreeEnds(L, Math.floor(sr * 0.004), Math.floor(sr * 0.028));
    applyClickFreeEnds(R, Math.floor(sr * 0.004), Math.floor(sr * 0.028));
    return buf;
  }

  /**
   * Stop Listening Chime (44.1 kHz stereo, ~222ms):
   * Soft, warm two-note descending resonant chime: B5 (987.77 Hz) -> E5 (659.25 Hz),
   * low-pass softened for a calm closing feel with gentle stereo ethereal tail.
   */
  private buildStopChime(ctx: AudioContext): AudioBuffer {
    const sr = ctx.sampleRate || SAMPLE_RATE;
    const dur = 0.222;
    const len = Math.floor(sr * dur);
    const buf = ctx.createBuffer(2, len, sr);
    const L = buf.getChannelData(0);
    const R = buf.getChannelData(1);

    const addWarmNote = (
      tStart: number,
      noteDur: number,
      f0: number,
      amp: number,
      pan: number
    ) => {
      const i0 = Math.floor(tStart * sr);
      const n = Math.floor(noteDur * sr);
      const gainL = Math.cos(((pan + 1) * Math.PI) / 4);
      const gainR = Math.sin(((pan + 1) * Math.PI) / 4);
      for (let i = 0; i < n && i0 + i < len; i++) {
        const t = i / sr;
        const attack = 1 - Math.exp(-t / 0.0085);
        const decay = Math.exp(-t / (noteDur * 0.40));
        const env = attack * decay;

        const toneL =
          Math.sin(2 * Math.PI * f0 * t) * 0.62 +
          Math.sin(2 * Math.PI * (f0 * 1.0022) * t) * 0.22 +
          Math.sin(2 * Math.PI * (f0 * 1.5) * t) * 0.09 * Math.exp(-t / 0.055) +
          Math.sin(2 * Math.PI * (f0 * 2.0) * t) * 0.07 * Math.exp(-t / 0.036);
        const toneR =
          Math.sin(2 * Math.PI * (f0 * 0.999) * t) * 0.62 +
          Math.sin(2 * Math.PI * (f0 * 1.0014) * t) * 0.22 +
          Math.sin(2 * Math.PI * (f0 * 1.5) * t) * 0.09 * Math.exp(-t / 0.055) +
          Math.sin(2 * Math.PI * (f0 * 2.0) * t) * 0.07 * Math.exp(-t / 0.036);

        L[i0 + i] += toneL * env * amp * gainL;
        R[i0 + i] += toneR * env * amp * gainR;
      }
    };

    addWarmNote(0.0, 0.138, 987.77, 0.26, 0.16);   // B5
    addWarmNote(0.070, 0.152, 659.25, 0.28, -0.16); // E5

    lowPassInPlace(L, sr, 2350);
    lowPassInPlace(R, sr, 2350);
    addEtherealTail(L, R, sr, 0.16);
    applyClickFreeEnds(L, Math.floor(sr * 0.005), Math.floor(sr * 0.034));
    applyClickFreeEnds(R, Math.floor(sr * 0.005), Math.floor(sr * 0.034));
    return buf;
  }

  /** Ultra-soft 56ms crystalline E6 micro-pulse for voice command / language toggle. */
  private buildTickChime(ctx: AudioContext): AudioBuffer {
    const sr = ctx.sampleRate || SAMPLE_RATE;
    const dur = 0.056;
    const len = Math.floor(sr * dur);
    const buf = ctx.createBuffer(2, len, sr);
    const L = buf.getChannelData(0);
    const R = buf.getChannelData(1);
    for (let i = 0; i < len; i++) {
      const t = i / sr;
      const env = (1 - Math.exp(-t / 0.0035)) * Math.exp(-t / 0.017);
      const l =
        (Math.sin(2 * Math.PI * 1318.51 * t) * 0.74 +
          Math.sin(2 * Math.PI * 2637.02 * t) * 0.26 * Math.exp(-t / 0.012)) *
        env *
        0.16;
      const r =
        (Math.sin(2 * Math.PI * 1320.0 * t) * 0.74 +
          Math.sin(2 * Math.PI * 2637.02 * t) * 0.26 * Math.exp(-t / 0.012)) *
        env *
        0.16;
      L[i] = l;
      R[i] = r;
    }
    applyClickFreeEnds(L, Math.floor(sr * 0.002), Math.floor(sr * 0.012));
    applyClickFreeEnds(R, Math.floor(sr * 0.002), Math.floor(sr * 0.012));
    return buf;
  }

  private playBufferAsync(getBuf: () => AudioBuffer | null): void {
    if (!this.enabled || this.volume <= 0.001) return;
    const ctx = this.ensureContextAndBuffers();
    const buf = getBuf();
    if (!ctx || !buf) return;

    const trigger = () => {
      try {
        const src = ctx.createBufferSource();
        const gain = ctx.createGain();
        src.buffer = buf;
        gain.gain.value = this.volume;
        src.connect(gain);
        gain.connect(ctx.destination);
        src.start();
      } catch {
        // Ignore transient audio device glitches without blocking UI
      }
    };

    if (ctx.state === "suspended") {
      void ctx.resume().then(trigger).catch(() => undefined);
    } else {
      trigger();
    }
  }

  public playStart(): void {
    this.playBufferAsync(() => this.startBuf);
  }

  public playStop(): void {
    this.playBufferAsync(() => this.stopBuf);
  }

  public playCommandTick(): void {
    this.playBufferAsync(() => this.tickBuf);
  }
}
