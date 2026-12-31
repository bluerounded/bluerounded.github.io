import {
  dbToLinear,
  type AudioLayer,
  type EqBand,
  type MixerState,
  type ReverbPresetId,
} from './mixerTypes';

// Deterministic PRNG so synthesized impulse responses are identical between preview and offline export
function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function buildReverbImpulseResponse(
  ctx: BaseAudioContext,
  preset: ReverbPresetId,
  decaySec: number,
  preDelayMs: number
): AudioBuffer {
  const sr = ctx.sampleRate;
  const clampedDecay = Math.max(0.35, Math.min(5.0, decaySec));
  const preDelaySamples = Math.round((Math.max(0, Math.min(100, preDelayMs)) / 1000) * sr);
  const length = Math.max(256, Math.round(sr * (clampedDecay + 0.12)) + preDelaySamples);
  const buffer = ctx.createBuffer(2, length, sr);

  const seed = preset === 'room' ? 101 : preset === 'chamber' ? 202 : preset === 'hall' ? 303 : 404;
  const rand = mulberry32(seed);

  // Preset damping & early reflection shaping
  const damping = preset === 'plate' ? 0.15 : preset === 'room' ? 0.52 : preset === 'chamber' ? 0.36 : 0.42;
  const earlyTaps =
    preset === 'room'
      ? [0.004, 0.009, 0.014, 0.021, 0.029]
      : preset === 'chamber'
        ? [0.007, 0.013, 0.022, 0.031, 0.044, 0.056]
        : preset === 'hall'
          ? [0.012, 0.021, 0.033, 0.047, 0.062, 0.079, 0.095]
          : [];

  const curvePow = preset === 'plate' ? 2.4 : preset === 'room' ? 3.4 : 2.8;

  for (let ch = 0; ch < 2; ch++) {
    const out = buffer.getChannelData(ch);
    let lp = 0;
    const chOffset = ch === 0 ? 0 : 0.0023;
    for (const tap of earlyTaps) {
      const idx = preDelaySamples + Math.round((tap + chOffset) * sr);
      if (idx >= 0 && idx < length) {
        const amp = (0.45 + rand() * 0.35) * (ch === 0 ? 1 : -0.92);
        out[idx] += amp * 0.55;
      }
    }

    for (let i = preDelaySamples; i < length; i++) {
      const t = (i - preDelaySamples) / Math.max(1, length - preDelaySamples);
      const env = Math.pow(1 - t, curvePow);
      const white = rand() * 2 - 1;
      // Progressive high-frequency absorption as tail decays
      const coeff = damping * (0.35 + 0.65 * t);
      lp = lp * coeff + white * (1 - coeff);
      out[i] += lp * env * 0.48;
    }

    // Smooth initial fade-in (4 ms) to prevent any impulse click
    const fadeLen = Math.min(length - preDelaySamples, Math.round(sr * 0.004));
    for (let i = 0; i < fadeLen; i++) {
      out[preDelaySamples + i] *= i / Math.max(1, fadeLen);
    }
  }

  return buffer;
}

export interface LiveMixerNodes {
  input: GainNode;
  inputGain: GainNode;
  inputPan: StereoPannerNode;
  hpf: BiquadFilterNode;
  lpf: BiquadFilterNode;
  eqFilters: [BiquadFilterNode, BiquadFilterNode, BiquadFilterNode, BiquadFilterNode, BiquadFilterNode];
  compressor: DynamicsCompressorNode;
  compMakeup: GainNode;
  msMidGain: GainNode;
  msSideGainL: GainNode;
  msSideGainR: GainNode;
  reverbDry: GainNode;
  reverbWet: GainNode;
  reverbNode: ConvolverNode;
  delayDry: GainNode;
  delayWet: GainNode;
  delayNode: DelayNode;
  delayFeedback: GainNode;
  delayTone: BiquadFilterNode;
  fadeGain: GainNode;
  masterGain: GainNode;
  limiter: DynamicsCompressorNode;
  analyserPreFFT: AnalyserNode;
  analyserFFT: AnalyserNode;
  analyserPreTime: AnalyserNode;
  analyserPostTime: AnalyserNode;
  analyserL: AnalyserNode;
  analyserR: AnalyserNode;
  output: GainNode;
  bypassInput: GainNode;
  bypassGain: GainNode;
  wetBusGain: GainNode;
  lastIrKey: string;
  dispose: () => void;
}

function makeEqFilter(ctx: BaseAudioContext, band: EqBand): BiquadFilterNode {
  const f = ctx.createBiquadFilter();
  f.type = band.type;
  f.frequency.value = band.freq;
  f.Q.value = band.q;
  f.gain.value = band.gainDb;
  return f;
}

function buildMidSideStage(ctx: BaseAudioContext): {
  inNode: GainNode;
  outNode: GainNode;
  midGain: GainNode;
  sideGainL: GainNode;
  sideGainR: GainNode;
} {
  // Encode L/R -> Mid (0.5*(L+R)) and Side (0.5*(L-R)), scale Side by stereoWidth, decode back
  const inNode = ctx.createGain();
  const splitter = ctx.createChannelSplitter(2);
  const outNode = ctx.createGain();
  const merger = ctx.createChannelMerger(2);

  const lToM = ctx.createGain(); lToM.gain.value = 0.5;
  const rToM = ctx.createGain(); rToM.gain.value = 0.5;
  const lToS = ctx.createGain(); lToS.gain.value = 0.5;
  const rToS = ctx.createGain(); rToS.gain.value = -0.5;

  const midSum = ctx.createGain();
  const sideSum = ctx.createGain();

  const midGain = ctx.createGain(); midGain.gain.value = 1;
  const sideGainL = ctx.createGain(); sideGainL.gain.value = 1;
  const sideGainR = ctx.createGain(); sideGainR.gain.value = -1;

  inNode.connect(splitter);
  splitter.connect(lToM, 0);
  splitter.connect(rToM, 1);
  splitter.connect(lToS, 0);
  splitter.connect(rToS, 1);

  lToM.connect(midSum);
  rToM.connect(midSum);
  lToS.connect(sideSum);
  rToS.connect(sideSum);

  midSum.connect(midGain);
  sideSum.connect(sideGainL);
  sideSum.connect(sideGainR);

  // L = M + S, R = M - S
  midGain.connect(merger, 0, 0);
  midGain.connect(merger, 0, 1);
  sideGainL.connect(merger, 0, 0);
  sideGainR.connect(merger, 0, 1);

  merger.connect(outNode);
  return { inNode, outNode, midGain, sideGainL, sideGainR };
}

export function createMixerGraph(ctx: BaseAudioContext, initial: MixerState, includeMeters: boolean): LiveMixerNodes {
  const input = ctx.createGain();

  // Bypass parallel path (direct original audio for instant A/B compare)
  const bypassInput = ctx.createGain();
  const bypassGain = ctx.createGain();
  const wetBusGain = ctx.createGain();
  input.connect(bypassInput);
  bypassInput.connect(bypassGain);

  // Main FX chain
  const inputGain = ctx.createGain();
  const inputPan = ctx.createStereoPanner();
  const hpf = ctx.createBiquadFilter();
  hpf.type = 'highpass';
  hpf.Q.value = 0.707;
  const lpf = ctx.createBiquadFilter();
  lpf.type = 'lowpass';
  lpf.Q.value = 0.707;

  const eqFilters: [BiquadFilterNode, BiquadFilterNode, BiquadFilterNode, BiquadFilterNode, BiquadFilterNode] = [
    makeEqFilter(ctx, initial.eq[0]),
    makeEqFilter(ctx, initial.eq[1]),
    makeEqFilter(ctx, initial.eq[2]),
    makeEqFilter(ctx, initial.eq[3]),
    makeEqFilter(ctx, initial.eq[4]),
  ];

  const compressor = ctx.createDynamicsCompressor();
  compressor.knee.value = 6;
  const compMakeup = ctx.createGain();

  const ms = buildMidSideStage(ctx);

  // Reverb parallel send
  const reverbPreBus = ctx.createGain();
  const reverbDry = ctx.createGain();
  const reverbWet = ctx.createGain();
  const reverbNode = ctx.createConvolver();
  reverbNode.normalize = true;
  const reverbMerge = ctx.createGain();

  // Delay parallel send
  const delayDry = ctx.createGain();
  const delayWet = ctx.createGain();
  const delayNode = ctx.createDelay(1.0);
  const delayFeedback = ctx.createGain();
  const delayTone = ctx.createBiquadFilter();
  delayTone.type = 'lowpass';
  delayTone.frequency.value = 4200;
  const delayMerge = ctx.createGain();

  const fadeGain = ctx.createGain();
  fadeGain.gain.value = 1;

  const masterGain = ctx.createGain();
  const limiter = ctx.createDynamicsCompressor();
  limiter.knee.value = 0;
  limiter.ratio.value = 20;
  limiter.attack.value = 0.001;
  limiter.release.value = 0.08;

  const output = ctx.createGain();

  // Meters & audio diagrams (Pre = raw input before FX, Post = processed output)
  const analyserPreFFT = ctx.createAnalyser();
  analyserPreFFT.fftSize = 1024;
  analyserPreFFT.smoothingTimeConstant = 0.78;
  analyserPreFFT.minDecibels = -90;
  analyserPreFFT.maxDecibels = -6;

  const analyserFFT = ctx.createAnalyser();
  analyserFFT.fftSize = 1024;
  analyserFFT.smoothingTimeConstant = 0.78;
  analyserFFT.minDecibels = -90;
  analyserFFT.maxDecibels = -6;

  const analyserPreTime = ctx.createAnalyser();
  analyserPreTime.fftSize = 256;

  const analyserPostTime = ctx.createAnalyser();
  analyserPostTime.fftSize = 256;

  const meterSplit = ctx.createChannelSplitter(2);
  const analyserL = ctx.createAnalyser();
  analyserL.fftSize = 256;
  const analyserR = ctx.createAnalyser();
  analyserR.fftSize = 256;

  // Wire chain
  input.connect(inputGain);
  inputGain.connect(inputPan);
  inputPan.connect(hpf);
  hpf.connect(lpf);
  lpf.connect(eqFilters[0]);
  eqFilters[0].connect(eqFilters[1]);
  eqFilters[1].connect(eqFilters[2]);
  eqFilters[2].connect(eqFilters[3]);
  eqFilters[3].connect(eqFilters[4]);
  eqFilters[4].connect(compressor);
  compressor.connect(compMakeup);
  compMakeup.connect(ms.inNode);
  ms.outNode.connect(reverbPreBus);

  reverbPreBus.connect(reverbDry);
  reverbDry.connect(reverbMerge);
  reverbPreBus.connect(reverbNode);
  reverbNode.connect(reverbWet);
  reverbWet.connect(reverbMerge);

  reverbMerge.connect(delayDry);
  delayDry.connect(delayMerge);
  reverbMerge.connect(delayNode);
  delayNode.connect(delayTone);
  delayTone.connect(delayFeedback);
  delayFeedback.connect(delayNode);
  delayTone.connect(delayWet);
  delayWet.connect(delayMerge);

  delayMerge.connect(fadeGain);
  fadeGain.connect(masterGain);
  masterGain.connect(limiter);
  limiter.connect(wetBusGain);

  wetBusGain.connect(output);
  bypassGain.connect(output);

  if (includeMeters) {
    input.connect(analyserPreFFT);
    input.connect(analyserPreTime);
    output.connect(analyserFFT);
    output.connect(analyserPostTime);
    output.connect(meterSplit);
    meterSplit.connect(analyserL, 0);
    meterSplit.connect(analyserR, 1);
  }

  const nodes: LiveMixerNodes = {
    input,
    inputGain,
    inputPan,
    hpf,
    lpf,
    eqFilters,
    compressor,
    compMakeup,
    msMidGain: ms.midGain,
    msSideGainL: ms.sideGainL,
    msSideGainR: ms.sideGainR,
    reverbDry,
    reverbWet,
    reverbNode,
    delayDry,
    delayWet,
    delayNode,
    delayFeedback,
    delayTone,
    fadeGain,
    masterGain,
    limiter,
    analyserPreFFT,
    analyserFFT,
    analyserPreTime,
    analyserPostTime,
    analyserL,
    analyserR,
    output,
    bypassInput,
    bypassGain,
    wetBusGain,
    lastIrKey: '',
    dispose: () => {
      try {
        input.disconnect();
        output.disconnect();
        reverbNode.disconnect();
        delayNode.disconnect();
      } catch {
        // already disconnected
      }
    },
  };

  applyMixerState(nodes, ctx, initial, true);
  return nodes;
}

function setParam(param: AudioParam, value: number, ctx: BaseAudioContext, immediate: boolean): void {
  if (immediate || !(ctx instanceof AudioContext)) {
    param.value = value;
  } else {
    param.setTargetAtTime(value, ctx.currentTime, 0.015);
  }
}

export function applyMixerState(
  nodes: LiveMixerNodes,
  ctx: BaseAudioContext,
  state: MixerState,
  immediate = false
): void {
  // Bypass routing
  setParam(nodes.bypassGain.gain, state.bypass ? 1 : 0, ctx, immediate);
  setParam(nodes.wetBusGain.gain, state.bypass ? 0 : 1, ctx, immediate);

  // Input stage
  const pol = state.phaseInvert ? -1 : 1;
  setParam(nodes.inputGain.gain, dbToLinear(state.inputGainDb) * pol, ctx, immediate);
  setParam(nodes.inputPan.pan, Math.max(-1, Math.min(1, state.pan)), ctx, immediate);

  // Stereo width (M/S)
  const w = Math.max(0, Math.min(2, state.stereoWidth));
  setParam(nodes.msMidGain.gain, 1, ctx, immediate);
  setParam(nodes.msSideGainL.gain, w, ctx, immediate);
  setParam(nodes.msSideGainR.gain, -w, ctx, immediate);

  // Cleanup filters (bypass smoothly when at extreme ends; keep >= 10 Hz for WebKit safety)
  setParam(nodes.hpf.frequency, state.hpfFreq <= 21 ? 10 : state.hpfFreq, ctx, immediate);
  setParam(nodes.lpf.frequency, state.lpfFreq >= 19900 ? ctx.sampleRate * 0.49 : state.lpfFreq, ctx, immediate);

  // 5-band EQ
  for (let i = 0; i < 5; i++) {
    const band = state.eq[i];
    const f = nodes.eqFilters[i];
    setParam(f.frequency, Math.max(20, Math.min(ctx.sampleRate * 0.48, band.freq)), ctx, immediate);
    setParam(f.Q, Math.max(0.25, Math.min(8, band.q)), ctx, immediate);
    setParam(f.gain, state.eqEnabled ? band.gainDb : 0, ctx, immediate);
  }

  // Compressor (bypass via ratio=1, threshold=0, makeup=1 when disabled)
  if (state.compEnabled) {
    setParam(nodes.compressor.threshold, Math.max(-60, Math.min(0, state.compThresholdDb)), ctx, immediate);
    setParam(nodes.compressor.ratio, Math.max(1, Math.min(20, state.compRatio)), ctx, immediate);
    setParam(nodes.compressor.attack, Math.max(0.001, Math.min(0.25, state.compAttackMs / 1000)), ctx, immediate);
    setParam(nodes.compressor.release, Math.max(0.01, Math.min(1.0, state.compReleaseMs / 1000)), ctx, immediate);
    setParam(nodes.compMakeup.gain, dbToLinear(state.compMakeupDb), ctx, immediate);
  } else {
    setParam(nodes.compressor.threshold, 0, ctx, immediate);
    setParam(nodes.compressor.ratio, 1, ctx, immediate);
    setParam(nodes.compMakeup.gain, 1, ctx, immediate);
  }

  // Reverb (lazy IR build so disabled reverb costs zero FFT convolution CPU)
  const irKey = `${state.reverbPreset}:${state.reverbDecaySec.toFixed(2)}:${Math.round(state.reverbPreDelayMs)}`;
  if (state.reverbEnabled && irKey !== nodes.lastIrKey) {
    nodes.reverbNode.buffer = buildReverbImpulseResponse(
      ctx,
      state.reverbPreset,
      state.reverbDecaySec,
      state.reverbPreDelayMs
    );
    nodes.lastIrKey = irKey;
  }
  const rMix = state.reverbEnabled ? Math.max(0, Math.min(1, state.reverbMix)) : 0;
  setParam(nodes.reverbDry.gain, Math.cos(rMix * Math.PI * 0.5), ctx, immediate);
  setParam(nodes.reverbWet.gain, Math.sin(rMix * Math.PI * 0.5) * 1.15, ctx, immediate);

  // Delay
  setParam(nodes.delayNode.delayTime, Math.max(0.02, Math.min(0.95, state.delayTimeMs / 1000)), ctx, immediate);
  setParam(nodes.delayFeedback.gain, state.delayEnabled ? Math.max(0, Math.min(0.75, state.delayFeedback)) : 0, ctx, immediate);
  setParam(nodes.delayDry.gain, 1, ctx, immediate);
  setParam(nodes.delayWet.gain, state.delayEnabled ? Math.max(0, Math.min(0.75, state.delayMix)) : 0, ctx, immediate);

  // Master & limiter
  setParam(nodes.masterGain.gain, dbToLinear(state.masterGainDb), ctx, immediate);
  if (state.limiterEnabled) {
    setParam(nodes.limiter.threshold, Math.max(-12, Math.min(0, state.limiterCeilingDb)), ctx, immediate);
    setParam(nodes.limiter.ratio, 20, ctx, immediate);
  } else {
    setParam(nodes.limiter.threshold, 0, ctx, immediate);
    setParam(nodes.limiter.ratio, 1, ctx, immediate);
  }
}

export function applyNoiseGateToBuffer(buffer: AudioBuffer, thresholdDb: number): AudioBuffer {
  if (thresholdDb <= -69) return buffer;
  const sr = buffer.sampleRate;
  const len = buffer.length;
  const chs = buffer.numberOfChannels;
  const thresh = dbToLinear(thresholdDb);
  const attackCoeff = Math.exp(-1 / (sr * 0.004));
  const releaseCoeff = Math.exp(-1 / (sr * 0.095));
  const holdSamples = Math.round(sr * 0.04);

  const out = new AudioBuffer({ length: len, numberOfChannels: chs, sampleRate: sr });
  const src: Float32Array[] = [];
  const dst: Float32Array[] = [];
  for (let c = 0; c < chs; c++) {
    src.push(buffer.getChannelData(c));
    dst.push(out.getChannelData(c));
  }

  let env = 0;
  let gate = 1;
  let hold = 0;

  for (let i = 0; i < len; i++) {
    let peak = 0;
    for (let c = 0; c < chs; c++) {
      const a = Math.abs(src[c][i]);
      if (a > peak) peak = a;
    }
    env = peak > env ? env * 0.9 + peak * 0.1 : env * 0.9992 + peak * 0.0008;
    let target: number;
    if (env >= thresh) {
      target = 1;
      hold = holdSamples;
    } else if (hold > 0) {
      target = 1;
      hold--;
    } else {
      // Smooth downward expander (floor ~ -32 dB so room tone feels natural)
      target = Math.max(0.025, Math.pow(env / thresh, 2));
    }
    const coeff = target > gate ? attackCoeff : releaseCoeff;
    gate = gate * coeff + target * (1 - coeff);
    for (let c = 0; c < chs; c++) {
      dst[c][i] = src[c][i] * gate;
    }
  }

  return out;
}

export async function renderMixedAudioOffline(
  layers: AudioLayer[],
  durationSec: number,
  sampleRate: number,
  state: MixerState
): Promise<AudioBuffer> {
  const sr = Math.max(22050, Math.min(96000, sampleRate || 48000));
  const totalFrames = Math.max(1, Math.ceil(Math.max(0.05, durationSec) * sr));
  const offline = new OfflineAudioContext(2, totalFrames, sr);

  const graph = createMixerGraph(offline, state, false);
  graph.output.connect(offline.destination);

  // Schedule fades accurately on offline bus
  const fadeIn = state.bypass ? 0 : Math.max(0, Math.min(durationSec * 0.5, state.fadeInSec));
  const fadeOut = state.bypass ? 0 : Math.max(0, Math.min(durationSec * 0.5, state.fadeOutSec));
  if (fadeIn > 0.01) {
    graph.fadeGain.gain.setValueAtTime(0, 0);
    graph.fadeGain.gain.linearRampToValueAtTime(1, fadeIn);
  } else {
    graph.fadeGain.gain.setValueAtTime(1, 0);
  }
  if (fadeOut > 0.01) {
    const start = Math.max(fadeIn, durationSec - fadeOut);
    graph.fadeGain.gain.setValueAtTime(1, start);
    graph.fadeGain.gain.linearRampToValueAtTime(0, durationSec);
  }

  const anySolo = layers.some((l) => l.solo);
  for (const layer of layers) {
    const audible = anySolo ? layer.solo : !layer.muted;
    if (!audible) continue;

    let buf = layer.buffer;
    if (!state.bypass && state.gateThresholdDb > -69 && layer.isVideoTrack) {
      buf = applyNoiseGateToBuffer(buf, state.gateThresholdDb);
    }

    const src = offline.createBufferSource();
    src.buffer = buf;

    const lGain = offline.createGain();
    lGain.gain.value = dbToLinear(layer.gainDb);

    const lPan = offline.createStereoPanner();
    lPan.pan.value = Math.max(-1, Math.min(1, layer.pan));

    src.connect(lGain);
    lGain.connect(lPan);
    lPan.connect(graph.input);

    if (layer.offsetSec >= 0) {
      src.start(layer.offsetSec, 0);
    } else {
      const skip = -layer.offsetSec;
      if (skip < buf.duration) {
        src.start(0, skip);
      }
    }
  }

  const rendered = await offline.startRendering();
  graph.dispose();

  // Hard ceiling clamp safety when limiter enabled
  if (!state.bypass && state.limiterEnabled) {
    const ceiling = dbToLinear(state.limiterCeilingDb);
    for (let c = 0; c < rendered.numberOfChannels; c++) {
      const d = rendered.getChannelData(c);
      for (let i = 0; i < d.length; i++) {
        if (d[i] > ceiling) d[i] = ceiling;
        else if (d[i] < -ceiling) d[i] = -ceiling;
      }
    }
  }

  return rendered;
}

// Exact biquad magnitude response (dB) matching Web Audio API RBJ Cookbook formulas
function biquadMagDb(
  type: BiquadFilterType,
  freq: number,
  q: number,
  gainDb: number,
  sampleRate: number,
  testFreq: number
): number {
  const w0 = (2 * Math.PI * Math.max(1, Math.min(sampleRate * 0.49, freq))) / sampleRate;
  const w = (2 * Math.PI * testFreq) / sampleRate;
  const cosw0 = Math.cos(w0);
  const sinw0 = Math.sin(w0);
  const alpha = sinw0 / (2 * Math.max(0.1, q));
  const A = Math.pow(10, gainDb / 40);

  let b0 = 1, b1 = 0, b2 = 0, a0 = 1, a1 = 0, a2 = 0;
  if (type === 'peaking') {
    b0 = 1 + alpha * A;
    b1 = -2 * cosw0;
    b2 = 1 - alpha * A;
    a0 = 1 + alpha / A;
    a1 = -2 * cosw0;
    a2 = 1 - alpha / A;
  } else if (type === 'lowshelf') {
    const sq = 2 * Math.sqrt(A) * alpha;
    b0 = A * ((A + 1) - (A - 1) * cosw0 + sq);
    b1 = 2 * A * ((A - 1) - (A + 1) * cosw0);
    b2 = A * ((A + 1) - (A - 1) * cosw0 - sq);
    a0 = (A + 1) + (A - 1) * cosw0 + sq;
    a1 = -2 * ((A - 1) + (A + 1) * cosw0);
    a2 = (A + 1) + (A - 1) * cosw0 - sq;
  } else if (type === 'highshelf') {
    const sq = 2 * Math.sqrt(A) * alpha;
    b0 = A * ((A + 1) + (A - 1) * cosw0 + sq);
    b1 = -2 * A * ((A - 1) + (A + 1) * cosw0);
    b2 = A * ((A + 1) + (A - 1) * cosw0 - sq);
    a0 = (A + 1) - (A - 1) * cosw0 + sq;
    a1 = 2 * ((A - 1) - (A + 1) * cosw0);
    a2 = (A + 1) - (A - 1) * cosw0 - sq;
  } else if (type === 'highpass') {
    b0 = (1 + cosw0) / 2;
    b1 = -(1 + cosw0);
    b2 = (1 + cosw0) / 2;
    a0 = 1 + alpha;
    a1 = -2 * cosw0;
    a2 = 1 - alpha;
  } else if (type === 'lowpass') {
    b0 = (1 - cosw0) / 2;
    b1 = 1 - cosw0;
    b2 = (1 - cosw0) / 2;
    a0 = 1 + alpha;
    a1 = -2 * cosw0;
    a2 = 1 - alpha;
  }

  const cosw = Math.cos(w);
  const sinw = Math.sin(w);
  const cos2w = Math.cos(2 * w);
  const sin2w = Math.sin(2 * w);

  const numRe = b0 + b1 * cosw + b2 * cos2w;
  const numIm = -(b1 * sinw + b2 * sin2w);
  const denRe = a0 + a1 * cosw + a2 * cos2w;
  const denIm = -(a1 * sinw + a2 * sin2w);

  const mag = Math.sqrt((numRe * numRe + numIm * numIm) / Math.max(1e-18, denRe * denRe + denIm * denIm));
  return 20 * Math.log10(Math.max(1e-6, mag));
}

export function computeCombinedResponseDb(
  eq: readonly EqBand[],
  eqEnabled: boolean,
  hpfFreq: number,
  lpfFreq: number,
  testFreq: number,
  sampleRate = 48000
): number {
  let db = 0;
  if (hpfFreq > 21) {
    db += biquadMagDb('highpass', hpfFreq, 0.707, 0, sampleRate, testFreq);
  }
  if (lpfFreq < 19900) {
    db += biquadMagDb('lowpass', lpfFreq, 0.707, 0, sampleRate, testFreq);
  }
  if (eqEnabled) {
    for (const band of eq) {
      db += biquadMagDb(band.type, band.freq, band.q, band.gainDb, sampleRate, testFreq);
    }
  }
  return Math.max(-24, Math.min(24, db));
}
