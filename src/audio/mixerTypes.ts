export type EqBandId = 'low' | 'lowMid' | 'mid' | 'highMid' | 'high';

export interface EqBand {
  id: EqBandId;
  label: string;
  type: BiquadFilterType;
  freq: number;
  gainDb: number;
  q: number;
}

export type ReverbPresetId = 'room' | 'chamber' | 'hall' | 'plate';

export interface MixerState {
  // Input stage
  inputGainDb: number;
  pan: number; // -1 .. +1
  stereoWidth: number; // 0 (mono) .. 1 (normal) .. 2 (wide)
  phaseInvert: boolean;

  // Cleanup filters
  hpfFreq: number; // 20 = off .. 300
  lpfFreq: number; // 2000 .. 20000 (20000 = off)
  gateThresholdDb: number; // -70 = off .. -20

  // 5-band parametric EQ
  eqEnabled: boolean;
  eq: [EqBand, EqBand, EqBand, EqBand, EqBand];

  // Compressor
  compEnabled: boolean;
  compThresholdDb: number; // -48 .. 0
  compRatio: number; // 1 .. 12
  compAttackMs: number; // 1 .. 100
  compReleaseMs: number; // 20 .. 600
  compMakeupDb: number; // 0 .. 18

  // Reverb
  reverbEnabled: boolean;
  reverbPreset: ReverbPresetId;
  reverbMix: number; // 0 .. 1
  reverbDecaySec: number; // 0.4 .. 4.5
  reverbPreDelayMs: number; // 0 .. 80

  // Delay
  delayEnabled: boolean;
  delayTimeMs: number; // 40 .. 600
  delayFeedback: number; // 0 .. 0.7
  delayMix: number; // 0 .. 0.6

  // Fades
  fadeInSec: number; // 0 .. 5
  fadeOutSec: number; // 0 .. 5

  // Master
  masterGainDb: number; // -24 .. +12
  limiterEnabled: boolean;
  limiterCeilingDb: number; // -6 .. 0

  // Global A/B compare
  bypass: boolean;
}

export type MixPresetId = 'flat' | 'vocal' | 'acoustic' | 'piano' | 'strings' | 'hall' | 'warm' | 'broadcast';

export interface AudioLayer {
  id: string;
  name: string;
  buffer: AudioBuffer;
  peaks: Float32Array;
  gainDb: number;
  pan: number;
  offsetSec: number;
  muted: boolean;
  solo: boolean;
  isVideoTrack: boolean;
}

export function dbToLinear(db: number): number {
  if (!Number.isFinite(db)) return 1;
  return Math.pow(10, db / 20);
}

export function linearToDb(lin: number): number {
  if (lin <= 1e-6) return -96;
  return 20 * Math.log10(lin);
}

export function createDefaultEq(): [EqBand, EqBand, EqBand, EqBand, EqBand] {
  return [
    { id: 'low', label: 'Low', type: 'lowshelf', freq: 85, gainDb: 0, q: 0.7 },
    { id: 'lowMid', label: 'L-Mid', type: 'peaking', freq: 260, gainDb: 0, q: 1.0 },
    { id: 'mid', label: 'Mid', type: 'peaking', freq: 1000, gainDb: 0, q: 1.1 },
    { id: 'highMid', label: 'H-Mid', type: 'peaking', freq: 3500, gainDb: 0, q: 1.2 },
    { id: 'high', label: 'High', type: 'highshelf', freq: 10000, gainDb: 0, q: 0.7 },
  ];
}

export function createDefaultMixerState(): MixerState {
  return {
    inputGainDb: 0,
    pan: 0,
    stereoWidth: 1,
    phaseInvert: false,

    hpfFreq: 20,
    lpfFreq: 20000,
    gateThresholdDb: -70,

    eqEnabled: true,
    eq: createDefaultEq(),

    compEnabled: false,
    compThresholdDb: -18,
    compRatio: 3,
    compAttackMs: 12,
    compReleaseMs: 180,
    compMakeupDb: 2,

    reverbEnabled: false,
    reverbPreset: 'chamber',
    reverbMix: 0.22,
    reverbDecaySec: 1.8,
    reverbPreDelayMs: 18,

    delayEnabled: false,
    delayTimeMs: 220,
    delayFeedback: 0.28,
    delayMix: 0.14,

    fadeInSec: 0,
    fadeOutSec: 0,

    masterGainDb: 0,
    limiterEnabled: true,
    limiterCeilingDb: -1.0,

    bypass: false,
  };
}

export function cloneMixerState(s: MixerState): MixerState {
  return {
    ...s,
    eq: [
      { ...s.eq[0] },
      { ...s.eq[1] },
      { ...s.eq[2] },
      { ...s.eq[3] },
      { ...s.eq[4] },
    ],
  };
}

export const MIX_PRESETS: ReadonlyArray<{ id: MixPresetId; label: string }> = [
  { id: 'flat', label: 'Flat' },
  { id: 'vocal', label: 'Vocal' },
  { id: 'acoustic', label: 'Acoustic' },
  { id: 'piano', label: 'Piano' },
  { id: 'strings', label: 'Strings' },
  { id: 'hall', label: 'Hall' },
  { id: 'warm', label: 'Warm' },
  { id: 'broadcast', label: 'Broadcast' },
];

export function buildPresetState(id: MixPresetId, keepGlobal?: Pick<MixerState, 'fadeInSec' | 'fadeOutSec'>): MixerState {
  const s = createDefaultMixerState();
  if (keepGlobal) {
    s.fadeInSec = keepGlobal.fadeInSec;
    s.fadeOutSec = keepGlobal.fadeOutSec;
  }

  switch (id) {
    case 'flat':
      return s;
    case 'vocal':
      s.hpfFreq = 90;
      s.eq[0].gainDb = -2.0;
      s.eq[1].gainDb = -2.5;
      s.eq[2].gainDb = 1.0;
      s.eq[3].gainDb = 3.0;
      s.eq[3].freq = 3200;
      s.eq[4].gainDb = 2.0;
      s.compEnabled = true;
      s.compThresholdDb = -20;
      s.compRatio = 3.5;
      s.compAttackMs = 8;
      s.compReleaseMs = 150;
      s.compMakeupDb = 3;
      s.reverbEnabled = true;
      s.reverbPreset = 'plate';
      s.reverbMix = 0.16;
      s.reverbDecaySec = 1.4;
      s.reverbPreDelayMs = 24;
      return s;
    case 'acoustic':
      s.hpfFreq = 75;
      s.stereoWidth = 1.15;
      s.eq[0].gainDb = -1.0;
      s.eq[1].gainDb = -2.0;
      s.eq[1].freq = 300;
      s.eq[2].gainDb = 0.5;
      s.eq[3].gainDb = 2.5;
      s.eq[3].freq = 4000;
      s.eq[4].gainDb = 3.0;
      s.compEnabled = true;
      s.compThresholdDb = -19;
      s.compRatio = 2.5;
      s.compAttackMs = 18;
      s.compReleaseMs = 200;
      s.compMakeupDb = 2;
      s.reverbEnabled = true;
      s.reverbPreset = 'room';
      s.reverbMix = 0.18;
      s.reverbDecaySec = 1.2;
      return s;
    case 'piano':
      s.hpfFreq = 42;
      s.stereoWidth = 1.2;
      s.eq[0].gainDb = 1.5;
      s.eq[1].gainDb = -1.8;
      s.eq[1].freq = 280;
      s.eq[2].gainDb = 0.5;
      s.eq[3].gainDb = 1.8;
      s.eq[3].freq = 2800;
      s.eq[4].gainDb = 2.0;
      s.compEnabled = true;
      s.compThresholdDb = -22;
      s.compRatio = 2.0;
      s.compAttackMs = 25;
      s.compReleaseMs = 280;
      s.compMakeupDb = 2;
      s.reverbEnabled = true;
      s.reverbPreset = 'chamber';
      s.reverbMix = 0.24;
      s.reverbDecaySec = 2.0;
      s.reverbPreDelayMs = 20;
      return s;
    case 'strings':
      s.hpfFreq = 55;
      s.stereoWidth = 1.25;
      s.eq[0].gainDb = 1.0;
      s.eq[1].gainDb = -1.5;
      s.eq[1].freq = 320;
      s.eq[2].gainDb = 1.2;
      s.eq[2].freq = 950;
      s.eq[3].gainDb = 1.5;
      s.eq[3].freq = 3800;
      s.eq[4].gainDb = 2.5;
      s.compEnabled = true;
      s.compThresholdDb = -24;
      s.compRatio = 1.8;
      s.compAttackMs = 30;
      s.compReleaseMs = 320;
      s.compMakeupDb = 2;
      s.reverbEnabled = true;
      s.reverbPreset = 'hall';
      s.reverbMix = 0.30;
      s.reverbDecaySec = 2.6;
      s.reverbPreDelayMs = 28;
      return s;
    case 'hall':
      s.hpfFreq = 45;
      s.stereoWidth = 1.3;
      s.eq[0].gainDb = 1.0;
      s.eq[4].gainDb = 1.0;
      s.reverbEnabled = true;
      s.reverbPreset = 'hall';
      s.reverbMix = 0.42;
      s.reverbDecaySec = 3.2;
      s.reverbPreDelayMs = 36;
      return s;
    case 'warm':
      s.hpfFreq = 35;
      s.lpfFreq = 13500;
      s.eq[0].gainDb = 2.8;
      s.eq[1].gainDb = 1.5;
      s.eq[2].gainDb = -0.8;
      s.eq[3].gainDb = -1.5;
      s.eq[4].gainDb = -2.0;
      s.compEnabled = true;
      s.compThresholdDb = -20;
      s.compRatio = 2.5;
      s.compAttackMs = 20;
      s.compReleaseMs = 220;
      s.compMakeupDb = 2;
      return s;
    case 'broadcast':
      s.hpfFreq = 100;
      s.lpfFreq = 16500;
      s.gateThresholdDb = -48;
      s.eq[0].gainDb = 1.5;
      s.eq[1].gainDb = -3.0;
      s.eq[1].freq = 250;
      s.eq[2].gainDb = 1.0;
      s.eq[3].gainDb = 3.5;
      s.eq[3].freq = 3600;
      s.eq[4].gainDb = 2.0;
      s.compEnabled = true;
      s.compThresholdDb = -24;
      s.compRatio = 4.5;
      s.compAttackMs = 5;
      s.compReleaseMs = 120;
      s.compMakeupDb = 6;
      s.limiterEnabled = true;
      s.limiterCeilingDb = -1.0;
      return s;
  }
}

export function computeWaveformPeaks(buffer: AudioBuffer, buckets = 1024): Float32Array {
  const len = buffer.length;
  const chs = buffer.numberOfChannels;
  const out = new Float32Array(buckets);
  if (len === 0 || chs === 0) return out;
  const step = len / buckets;
  const data: Float32Array[] = [];
  for (let c = 0; c < chs; c++) data.push(buffer.getChannelData(c));

  for (let i = 0; i < buckets; i++) {
    const start = Math.floor(i * step);
    const end = Math.min(len, Math.max(start + 1, Math.floor((i + 1) * step)));
    const stride = Math.max(1, Math.floor((end - start) / 64));
    let peak = 0;
    for (let s = start; s < end; s += stride) {
      let sample = 0;
      for (let c = 0; c < chs; c++) {
        sample = Math.max(sample, Math.abs(data[c][s]));
      }
      if (sample > peak) peak = sample;
    }
    out[i] = peak;
  }
  return out;
}

export function findBufferPeak(buffer: AudioBuffer): number {
  let peak = 0;
  for (let c = 0; c < buffer.numberOfChannels; c++) {
    const d = buffer.getChannelData(c);
    for (let i = 0; i < d.length; i++) {
      const a = Math.abs(d[i]);
      if (a > peak) peak = a;
    }
  }
  return peak;
}

export function encodeWav16Bit(buffer: AudioBuffer): Blob {
  const numChannels = Math.min(2, buffer.numberOfChannels);
  const sampleRate = buffer.sampleRate;
  const numFrames = buffer.length;
  const bytesPerSample = 2;
  const blockAlign = numChannels * bytesPerSample;
  const dataSize = numFrames * blockAlign;
  const ab = new ArrayBuffer(44 + dataSize);
  const view = new DataView(ab);

  const writeStr = (off: number, str: string) => {
    for (let i = 0; i < str.length; i++) view.setUint8(off + i, str.charCodeAt(i));
  };

  writeStr(0, 'RIFF');
  view.setUint32(4, 36 + dataSize, true);
  writeStr(8, 'WAVE');
  writeStr(12, 'fmt ');
  view.setUint32(16, 16, true); // PCM
  view.setUint16(20, 1, true); // linear PCM
  view.setUint16(22, numChannels, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * blockAlign, true);
  view.setUint16(32, blockAlign, true);
  view.setUint16(34, 16, true);
  writeStr(36, 'data');
  view.setUint32(40, dataSize, true);

  const channels: Float32Array[] = [];
  for (let c = 0; c < numChannels; c++) channels.push(buffer.getChannelData(c));

  let offset = 44;
  for (let i = 0; i < numFrames; i++) {
    for (let c = 0; c < numChannels; c++) {
      const s = Math.max(-1, Math.min(1, channels[c][i]));
      view.setInt16(offset, s < 0 ? s * 0x8000 : s * 0x7fff, true);
      offset += 2;
    }
  }

  return new Blob([ab], { type: 'audio/wav' });
}
