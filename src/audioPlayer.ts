export interface AudioPlayerCallbacks {
  onTimeUpdate: (timeSec: number) => void;
  onEnded: () => void;
}

export class AudioPlayer {
  private ctx: AudioContext | null = null;
  private gainNode: GainNode | null = null;
  private sourceNode: AudioBufferSourceNode | null = null;
  private buffer: AudioBuffer | null = null;
  private playing = false;
  private startCtxTime = 0;
  private offsetSec = 0;
  private durationSec = 0;
  private volume = 0.85;
  private rafId: number | null = null;
  private callbacks: AudioPlayerCallbacks;

  constructor(callbacks: AudioPlayerCallbacks) {
    this.callbacks = callbacks;
  }

  getAudioContext(): AudioContext {
    if (!this.ctx) {
      this.ctx = new AudioContext();
      this.gainNode = this.ctx.createGain();
      this.gainNode.gain.value = this.volume;
      this.gainNode.connect(this.ctx.destination);
    }
    return this.ctx;
  }

  setDuration(sec: number): void {
    this.durationSec = Math.max(0, sec);
    if (this.offsetSec > this.durationSec) {
      this.offsetSec = this.durationSec;
    }
  }

  setBuffer(buffer: AudioBuffer | null): void {
    const wasPlaying = this.playing;
    const pos = this.getCurrentTime();
    this.stopSourceOnly();
    this.buffer = buffer;
    if (wasPlaying && this.buffer) {
      this.playFrom(Math.min(pos, this.durationSec));
    }
  }

  setVolume(val: number): void {
    this.volume = Math.max(0, Math.min(1, val));
    if (this.gainNode && this.ctx) {
      this.gainNode.gain.setValueAtTime(this.volume, this.ctx.currentTime);
    }
  }

  isPlaying(): boolean {
    return this.playing;
  }

  getCurrentTime(): number {
    if (this.playing && this.ctx) {
      const elapsed = Math.max(0, this.ctx.currentTime - this.startCtxTime);
      return Math.min(this.offsetSec + elapsed, this.durationSec);
    }
    return this.offsetSec;
  }

  async play(): Promise<void> {
    if (this.playing || this.durationSec <= 0) return;
    if (this.offsetSec >= this.durationSec - 0.02) {
      this.offsetSec = 0;
    }
    const ctx = this.getAudioContext();
    if (ctx.state === 'suspended') {
      await ctx.resume();
    }
    this.playFrom(this.offsetSec);
  }

  private playFrom(sec: number): void {
    const ctx = this.getAudioContext();
    this.stopSourceOnly();
    this.offsetSec = Math.max(0, Math.min(sec, this.durationSec));
    this.startCtxTime = ctx.currentTime;
    this.playing = true;

    if (this.buffer && this.gainNode) {
      const src = ctx.createBufferSource();
      src.buffer = this.buffer;
      src.connect(this.gainNode);
      const remaining = Math.max(0, this.buffer.duration - this.offsetSec);
      if (remaining > 0.01) {
        src.start(0, this.offsetSec);
      }
      this.sourceNode = src;
    }

    this.startLoop();
  }

  pause(): void {
    if (!this.playing) return;
    this.offsetSec = this.getCurrentTime();
    this.playing = false;
    this.stopSourceOnly();
    this.stopLoop();
    this.callbacks.onTimeUpdate(this.offsetSec);
  }

  seek(sec: number): void {
    const clamped = Math.max(0, Math.min(sec, this.durationSec));
    if (this.playing) {
      this.playFrom(clamped);
    } else {
      this.offsetSec = clamped;
    }
    this.callbacks.onTimeUpdate(clamped);
  }

  private stopSourceOnly(): void {
    if (this.sourceNode) {
      try {
        this.sourceNode.stop();
      } catch {
        // ignore already stopped
      }
      try {
        this.sourceNode.disconnect();
      } catch {
        // ignore
      }
      this.sourceNode = null;
    }
  }

  private startLoop(): void {
    this.stopLoop();
    const tick = () => {
      if (!this.playing) return;
      const now = this.getCurrentTime();
      this.callbacks.onTimeUpdate(now);
      if (now >= this.durationSec) {
        this.pause();
        this.callbacks.onEnded();
        return;
      }
      this.rafId = requestAnimationFrame(tick);
    };
    this.rafId = requestAnimationFrame(tick);
  }

  private stopLoop(): void {
    if (this.rafId !== null) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
  }

  dispose(): void {
    this.pause();
    if (this.ctx) {
      void this.ctx.close();
      this.ctx = null;
    }
  }
}
