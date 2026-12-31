import {
  applyMixerState,
  computeCombinedResponseDb,
  createMixerGraph,
  renderMixedAudioOffline,
  type LiveMixerNodes,
} from '../audio/mixerGraph';
import {
  MIX_PRESETS,
  buildPresetState,
  computeWaveformPeaks,
  createDefaultMixerState,
  dbToLinear,
  findBufferPeak,
  linearToDb,
  type AudioLayer,
  type EqBand,
  type MixPresetId,
  type MixerState,
  type ReverbPresetId,
} from '../audio/mixerTypes';
import {
  chooseOutputAudioCodec,
  decodeExternalAudioFile,
  exportVideoWithMixedAudio,
  importVideoFile,
  type ImportedVideoInfo,
  type MixAudioCodecPref,
  type MixExportFormat,
} from '../audio/videoMedia';

interface ActiveSourceRef {
  layerId: string;
  src: AudioBufferSourceNode;
  gain: GainNode;
  pan: StereoPannerNode;
}

function fmtTime(sec: number): string {
  const s = Math.max(0, Number.isFinite(sec) ? sec : 0);
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${String(m).padStart(2, '0')}:${rem.toFixed(1).padStart(4, '0')}`;
}

function fmtDb(db: number): string {
  const rounded = Math.round(db * 10) / 10;
  if (Math.abs(rounded) < 0.05) return '0.0 dB';
  return `${rounded > 0 ? '+' : ''}${rounded.toFixed(1)} dB`;
}

function fmtFreq(freq: number): string {
  if (freq >= 1000) return `${(freq / 1000).toFixed(freq >= 10000 ? 0 : 1)}k`;
  return `${Math.round(freq)}`;
}

function fmtSize(bytes: number): string {
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

const EQ_MIN_FREQ = 20;
const EQ_MAX_FREQ = 20000;
const EQ_MAX_DB = 15;

function freqToNormX(freq: number): number {
  const clamped = Math.max(EQ_MIN_FREQ, Math.min(EQ_MAX_FREQ, freq));
  return Math.log(clamped / EQ_MIN_FREQ) / Math.log(EQ_MAX_FREQ / EQ_MIN_FREQ);
}

function normXToFreq(x: number): number {
  const clamped = Math.max(0, Math.min(1, x));
  return EQ_MIN_FREQ * Math.pow(EQ_MAX_FREQ / EQ_MIN_FREQ, clamped);
}

function dbToNormY(db: number): number {
  return 0.5 - Math.max(-EQ_MAX_DB, Math.min(EQ_MAX_DB, db)) / (EQ_MAX_DB * 2);
}

function normYToDb(y: number): number {
  return Math.max(-12, Math.min(12, (0.5 - Math.max(0, Math.min(1, y))) * EQ_MAX_DB * 2));
}

export interface MixTabController {
  setActive: (active: boolean) => void;
  stopAudio: () => void;
}

export function createMixTab(opts: {
  showToast: (msg: string, ms?: number) => void;
}): MixTabController {
  let isActive = false;
  let state: MixerState = createDefaultMixerState();
  let videoInfo: ImportedVideoInfo | null = null;
  let videoObjectUrl: string | null = null;
  let exportObjectUrl: string | null = null;
  let layers: AudioLayer[] = [];
  let layerSeq = 1;

  // Audio playback state
  let audioCtx: AudioContext | null = null;
  let graph: LiveMixerNodes | null = null;
  let mediaElSource: MediaElementAudioSourceNode | null = null;
  let mediaElGain: GainNode | null = null;
  let mediaElPan: StereoPannerNode | null = null;
  let usingDirectVideoAudio = false;
  let activeSources: ActiveSourceRef[] = [];
  let isPlaying = false;
  let playStartCtxTime = 0;
  let playStartOffsetSec = 0;
  let currentTimeSec = 0;
  let loopEnabled = false;
  let rafId: number | null = null;
  let clipLatched = false;
  let clipTimer: number | null = null;
  let preFftBuf: Uint8Array<ArrayBuffer> | null = null;
  let fftBuf: Uint8Array<ArrayBuffer> | null = null;
  let preTimeBuf: Float32Array<ArrayBuffer> | null = null;
  let postTimeBuf: Float32Array<ArrayBuffer> | null = null;
  let meterBufL: Float32Array<ArrayBuffer> | null = null;
  let meterBufR: Float32Array<ArrayBuffer> | null = null;
  let draggingEqIdx: number | null = null;
  let hoveredEqIdx: number | null = null;
  let scrubbingWave = false;
  let exportAbort: AbortController | null = null;

  // DOM refs
  const workspace = document.getElementById('workspace-mix')!;
  const videoFileInput = document.getElementById('mix-video-input') as HTMLInputElement;
  const audioFileInput = document.getElementById('mix-audio-input') as HTMLInputElement;
  const openBtn = document.getElementById('mix-open-btn') as HTMLButtonElement;
  const emptyOpenBtn = document.getElementById('mix-empty-open-btn') as HTMLButtonElement;
  const addAudioBtn = document.getElementById('mix-add-audio-btn') as HTMLButtonElement;
  const presetSelect = document.getElementById('mix-preset-select') as HTMLSelectElement;
  const bypassBtn = document.getElementById('mix-bypass-btn') as HTMLButtonElement;
  const normBtn = document.getElementById('mix-norm-btn') as HTMLButtonElement;
  const resetBtn = document.getElementById('mix-reset-btn') as HTMLButtonElement;
  const formatSelect = document.getElementById('mix-format-select') as HTMLSelectElement;
  const codecSelect = document.getElementById('mix-codec-select') as HTMLSelectElement;
  const exportBtn = document.getElementById('mix-export-btn') as HTMLButtonElement;

  const videoTrackRow = document.getElementById('mix-track-picker-wrap')!;
  const videoTrackSelect = document.getElementById('mix-video-track-select') as HTMLSelectElement;

  const dropOverlay = document.getElementById('mix-drop-overlay')!;
  const stageEmpty = document.getElementById('mix-stage-empty')!;
  const videoWrap = document.getElementById('mix-video-wrap')!;
  const videoEl = document.getElementById('mix-video-el') as HTMLVideoElement;
  const mediaBadge = document.getElementById('mix-media-badge')!;
  const busyOverlay = document.getElementById('mix-busy')!;
  const busyLabel = document.getElementById('mix-busy-label')!;

  const restartBtn = document.getElementById('mix-restart-btn') as HTMLButtonElement;
  const playBtn = document.getElementById('mix-play-btn') as HTMLButtonElement;
  const playIcon = document.getElementById('mix-play-icon')!;
  const pauseIcon = document.getElementById('mix-pause-icon')!;
  const loopBtn = document.getElementById('mix-loop-btn') as HTMLButtonElement;
  const timecodeEl = document.getElementById('mix-timecode')!;
  const meterL = document.getElementById('mix-meter-l')!;
  const meterR = document.getElementById('mix-meter-r')!;
  const meterClip = document.getElementById('mix-meter-clip')!;
  const grBar = document.getElementById('mix-gr-bar')!;
  const grVal = document.getElementById('mix-gr-val')!;

  const waveCanvas = document.getElementById('mix-wave-canvas') as HTMLCanvasElement;
  const waveCtx = waveCanvas.getContext('2d')!;
  const scopeCanvas = document.getElementById('mix-scope-canvas') as HTMLCanvasElement;
  const scopeCtx = scopeCanvas.getContext('2d')!;
  const tracksList = document.getElementById('mix-tracks-list')!;

  const eqCanvas = document.getElementById('mix-eq-canvas') as HTMLCanvasElement;
  const eqCtx = eqCanvas.getContext('2d')!;
  const fxStatusEl = document.getElementById('mix-fx-status')!;
  const eqToggle = document.getElementById('mix-eq-enabled') as HTMLInputElement;
  const eqReadout = document.getElementById('mix-eq-readout')!;

  // Controls helper
  const el = (id: string) => document.getElementById(id) as HTMLInputElement;
  const txt = (id: string) => document.getElementById(id)!;

  const hpfInput = el('mix-hpf');
  const lpfInput = el('mix-lpf');
  const gateInput = el('mix-gate');

  const compToggle = el('mix-comp-enabled');
  const compThresh = el('mix-comp-thresh');
  const compRatio = el('mix-comp-ratio');
  const compAttack = el('mix-comp-attack');
  const compRelease = el('mix-comp-release');
  const compMakeup = el('mix-comp-makeup');

  const revToggle = el('mix-rev-enabled');
  const revMix = el('mix-rev-mix');
  const revDecay = el('mix-rev-decay');
  const revPre = el('mix-rev-pre');

  const dlyToggle = el('mix-dly-enabled');
  const dlyTime = el('mix-dly-time');
  const dlyFb = el('mix-dly-fb');
  const dlyMix = el('mix-dly-mix');

  const inGain = el('mix-in-gain');
  const inPan = el('mix-in-pan');
  const inWidth = el('mix-in-width');
  const phaseBtn = document.getElementById('mix-phase-btn') as HTMLButtonElement;
  const fadeInInput = el('mix-fade-in');
  const fadeOutInput = el('mix-fade-out');
  const masterGain = el('mix-master-gain');
  const limiterToggle = el('mix-limiter-enabled');
  const limiterCeil = el('mix-limiter-ceil');

  // Export modal refs
  const expModal = document.getElementById('mix-export-modal')!;
  const expCloseBtn = document.getElementById('mix-exp-close') as HTMLButtonElement;
  const expReady = document.getElementById('mix-exp-ready')!;
  const expProgress = document.getElementById('mix-exp-progress')!;
  const expDone = document.getElementById('mix-exp-done')!;
  const expError = document.getElementById('mix-exp-error')!;
  const expSpecFmt = document.getElementById('mix-exp-spec-fmt')!;
  const expSpecVid = document.getElementById('mix-exp-spec-vid')!;
  const expSpecAud = document.getElementById('mix-exp-spec-aud')!;
  const expSpecDur = document.getElementById('mix-exp-spec-dur')!;
  const expCancelReady = document.getElementById('mix-exp-cancel-ready') as HTMLButtonElement;
  const expStartBtn = document.getElementById('mix-exp-start') as HTMLButtonElement;
  const expStage = document.getElementById('mix-exp-stage')!;
  const expPct = document.getElementById('mix-exp-pct')!;
  const expFill = document.getElementById('mix-exp-fill')!;
  const expAbortBtn = document.getElementById('mix-exp-abort') as HTMLButtonElement;
  const expPreviewVid = document.getElementById('mix-exp-video') as HTMLVideoElement;
  const expPreviewAud = document.getElementById('mix-exp-audio') as HTMLAudioElement;
  const expDoneName = document.getElementById('mix-exp-name')!;
  const expDoneSize = document.getElementById('mix-exp-size')!;
  const expDoneCodec = document.getElementById('mix-exp-codec')!;
  const expAgainBtn = document.getElementById('mix-exp-again') as HTMLButtonElement;
  const expDlLink = document.getElementById('mix-exp-dl') as HTMLAnchorElement;
  const expErrMsg = document.getElementById('mix-exp-err-msg')!;
  const expErrClose = document.getElementById('mix-exp-err-close') as HTMLButtonElement;

  // Populate presets
  for (const p of MIX_PRESETS) {
    const o = document.createElement('option');
    o.value = p.id;
    o.textContent = p.label;
    presetSelect.appendChild(o);
  }

  function enableMediaAudioSession(): void {
    try {
      const nav = navigator as Navigator & { audioSession?: { type: string } };
      if (nav.audioSession && nav.audioSession.type !== 'playback') {
        nav.audioSession.type = 'playback';
      }
    } catch {
      // ignore on browsers without AudioSession API
    }
  }

  async function ensureAudioContext(): Promise<AudioContext> {
    enableMediaAudioSession();
    if (!audioCtx || audioCtx.state === 'closed') {
      audioCtx = new AudioContext();
      graph = createMixerGraph(audioCtx, state, true);
      graph.output.connect(audioCtx.destination);
      preFftBuf = new Uint8Array(new ArrayBuffer(graph.analyserPreFFT.frequencyBinCount));
      fftBuf = new Uint8Array(new ArrayBuffer(graph.analyserFFT.frequencyBinCount));
      preTimeBuf = new Float32Array(new ArrayBuffer(graph.analyserPreTime.fftSize * 4));
      postTimeBuf = new Float32Array(new ArrayBuffer(graph.analyserPostTime.fftSize * 4));
      meterBufL = new Float32Array(new ArrayBuffer(graph.analyserL.fftSize * 4));
      meterBufR = new Float32Array(new ArrayBuffer(graph.analyserR.fftSize * 4));
    }
    if (audioCtx.state !== 'running') {
      try {
        await audioCtx.resume();
      } catch {
        // user gesture retry handled on next play click
      }
    }
    return audioCtx;
  }

  function ensureMediaElementRouting(ctx: AudioContext, g: LiveMixerNodes): boolean {
    try {
      if (!mediaElSource) {
        mediaElSource = ctx.createMediaElementSource(videoEl);
        mediaElGain = ctx.createGain();
        mediaElPan = ctx.createStereoPanner();
        mediaElSource.connect(mediaElGain);
        mediaElGain.connect(mediaElPan);
        mediaElPan.connect(g.input);
      }
      return true;
    } catch (err) {
      console.warn('MediaElementAudioSource unavailable, using direct video audio:', err);
      return false;
    }
  }

  function syncFxStatusBadge(): void {
    if (state.bypass) {
      fxStatusEl.textContent = 'Bypass';
      fxStatusEl.className = 'mix-fx-pill mono is-bypass';
      fxStatusEl.title = 'Original unmixed audio (A/B bypass)';
    } else if (usingDirectVideoAudio) {
      fxStatusEl.textContent = 'Direct';
      fxStatusEl.className = 'mix-fx-pill mono is-direct';
      fxStatusEl.title = 'Browser played video audio directly without Web Audio FX';
    } else {
      fxStatusEl.textContent = 'FX';
      fxStatusEl.className = 'mix-fx-pill mono';
      fxStatusEl.title = 'Live Web Audio DSP active';
    }
  }

  function totalDuration(): number {
    return videoInfo ? Math.max(0.1, videoInfo.durationSec) : 0;
  }

  function syncAudioGraph(immediate = false): void {
    if (audioCtx && graph) {
      applyMixerState(graph, audioCtx, state, immediate);
    }
    syncFxStatusBadge();
    drawEqCurve();
    drawWaveform();
    drawScope();
  }

  function syncControlsFromState(): void {
    hpfInput.value = String(state.hpfFreq);
    txt('mix-hpf-val').textContent = state.hpfFreq <= 21 ? 'Off' : `${Math.round(state.hpfFreq)} Hz`;
    lpfInput.value = String(state.lpfFreq);
    txt('mix-lpf-val').textContent = state.lpfFreq >= 19900 ? 'Off' : `${fmtFreq(state.lpfFreq)} Hz`;
    gateInput.value = String(state.gateThresholdDb);
    txt('mix-gate-val').textContent = state.gateThresholdDb <= -69 ? 'Off' : `${Math.round(state.gateThresholdDb)} dB`;

    eqToggle.checked = state.eqEnabled;

    compToggle.checked = state.compEnabled;
    compThresh.value = String(state.compThresholdDb);
    txt('mix-comp-thresh-val').textContent = `${Math.round(state.compThresholdDb)} dB`;
    compRatio.value = String(state.compRatio);
    txt('mix-comp-ratio-val').textContent = `${state.compRatio.toFixed(1)}:1`;
    compAttack.value = String(state.compAttackMs);
    txt('mix-comp-attack-val').textContent = `${Math.round(state.compAttackMs)} ms`;
    compRelease.value = String(state.compReleaseMs);
    txt('mix-comp-release-val').textContent = `${Math.round(state.compReleaseMs)} ms`;
    compMakeup.value = String(state.compMakeupDb);
    txt('mix-comp-makeup-val').textContent = `+${state.compMakeupDb.toFixed(1)} dB`;

    revToggle.checked = state.reverbEnabled;
    workspace.querySelectorAll<HTMLButtonElement>('[data-mix-rev]').forEach((b) => {
      b.classList.toggle('active', b.dataset.mixRev === state.reverbPreset);
    });
    revMix.value = String(Math.round(state.reverbMix * 100));
    txt('mix-rev-mix-val').textContent = `${Math.round(state.reverbMix * 100)}%`;
    revDecay.value = String(state.reverbDecaySec);
    txt('mix-rev-decay-val').textContent = `${state.reverbDecaySec.toFixed(1)}s`;
    revPre.value = String(state.reverbPreDelayMs);
    txt('mix-rev-pre-val').textContent = `${Math.round(state.reverbPreDelayMs)} ms`;

    dlyToggle.checked = state.delayEnabled;
    dlyTime.value = String(state.delayTimeMs);
    txt('mix-dly-time-val').textContent = `${Math.round(state.delayTimeMs)} ms`;
    dlyFb.value = String(Math.round(state.delayFeedback * 100));
    txt('mix-dly-fb-val').textContent = `${Math.round(state.delayFeedback * 100)}%`;
    dlyMix.value = String(Math.round(state.delayMix * 100));
    txt('mix-dly-mix-val').textContent = `${Math.round(state.delayMix * 100)}%`;

    inGain.value = String(state.inputGainDb);
    txt('mix-in-gain-val').textContent = fmtDb(state.inputGainDb);
    inPan.value = String(state.pan);
    txt('mix-in-pan-val').textContent = Math.abs(state.pan) < 0.02 ? 'C' : state.pan < 0 ? `L${Math.round(-state.pan * 100)}` : `R${Math.round(state.pan * 100)}`;
    inWidth.value = String(Math.round(state.stereoWidth * 100));
    txt('mix-in-width-val').textContent = `${Math.round(state.stereoWidth * 100)}%`;
    phaseBtn.classList.toggle('active', state.phaseInvert);

    fadeInInput.value = String(state.fadeInSec);
    txt('mix-fade-in-val').textContent = `${state.fadeInSec.toFixed(1)}s`;
    fadeOutInput.value = String(state.fadeOutSec);
    txt('mix-fade-out-val').textContent = `${state.fadeOutSec.toFixed(1)}s`;

    masterGain.value = String(state.masterGainDb);
    txt('mix-master-gain-val').textContent = fmtDb(state.masterGainDb);
    limiterToggle.checked = state.limiterEnabled;
    limiterCeil.value = String(state.limiterCeilingDb);
    txt('mix-limiter-ceil-val').textContent = `${state.limiterCeilingDb.toFixed(1)} dB`;

    bypassBtn.classList.toggle('active', state.bypass);
    bypassBtn.textContent = state.bypass ? 'Original' : 'Bypass';
    syncAudioGraph();
  }

  function syncButtons(): void {
    const hasVideo = videoInfo !== null;
    addAudioBtn.disabled = !hasVideo;
    bypassBtn.disabled = !hasVideo;
    normBtn.disabled = !hasVideo || layers.length === 0;
    resetBtn.disabled = !hasVideo;
    exportBtn.disabled = !hasVideo;
    playBtn.disabled = !hasVideo;
    restartBtn.disabled = !hasVideo;
    loopBtn.disabled = !hasVideo;
    codecSelect.disabled = formatSelect.value === 'wav';
  }

  function syncPlayIcons(): void {
    playIcon.hidden = isPlaying;
    pauseIcon.hidden = !isPlaying;
  }

  function stopLiveSources(): void {
    for (const ref of activeSources) {
      try {
        ref.src.onended = null;
        ref.src.stop();
        ref.src.disconnect();
        ref.gain.disconnect();
        ref.pan.disconnect();
      } catch {
        // ignore
      }
    }
    activeSources = [];
  }

  function scheduleLiveFade(ctx: AudioContext, g: LiveMixerNodes, startSec: number): void {
    const dur = totalDuration();
    const fadeGain = g.fadeGain.gain;
    fadeGain.cancelScheduledValues(ctx.currentTime);

    const fadeIn = state.bypass ? 0 : Math.max(0, Math.min(dur * 0.5, state.fadeInSec));
    const fadeOut = state.bypass ? 0 : Math.max(0, Math.min(dur * 0.5, state.fadeOutSec));
    const now = ctx.currentTime;

    if (fadeIn > 0.01 && startSec < fadeIn) {
      const curVal = startSec / fadeIn;
      fadeGain.setValueAtTime(curVal, now);
      fadeGain.linearRampToValueAtTime(1, now + (fadeIn - startSec));
    } else if (fadeOut > 0.01 && startSec >= dur - fadeOut) {
      const curVal = Math.max(0, (dur - startSec) / fadeOut);
      fadeGain.setValueAtTime(curVal, now);
      fadeGain.linearRampToValueAtTime(0, now + Math.max(0.01, dur - startSec));
    } else {
      fadeGain.setValueAtTime(1, now);
    }

    if (fadeOut > 0.01 && startSec < dur - fadeOut) {
      const fadeOutAt = now + (dur - fadeOut - startSec);
      fadeGain.setValueAtTime(1, fadeOutAt);
      fadeGain.linearRampToValueAtTime(0, fadeOutAt + fadeOut);
    }
  }

  let playRequestSeq = 0;

  async function startPlaybackAt(offsetSec: number): Promise<void> {
    if (!videoInfo) return;
    const reqId = ++playRequestSeq;
    const dur = totalDuration();
    const startSec = Math.max(0, Math.min(dur, offsetSec >= dur - 0.03 ? 0 : offsetSec));
    const ctx = await ensureAudioContext();
    if (reqId !== playRequestSeq || !graph || !videoInfo) return;

    stopLiveSources();
    applyMixerState(graph, ctx, state, true);
    scheduleLiveFade(ctx, graph, startSec);

    const now = ctx.currentTime;
    const anySolo = layers.some((l) => l.solo);
    const useNativeVideoAudio = !videoInfo.hasOriginalAudio && videoInfo.audioTracks.length > 0;
    const mainLayer = layers.find((l) => l.isVideoTrack);

    usingDirectVideoAudio = false;
    if (useNativeVideoAudio) {
      const routed = ensureMediaElementRouting(ctx, graph);
      if (routed && mediaElGain && mediaElPan && mainLayer) {
        const audible = anySolo ? mainLayer.solo : !mainLayer.muted;
        mediaElGain.gain.value = audible ? dbToLinear(mainLayer.gainDb) : 0;
        mediaElPan.pan.value = Math.max(-1, Math.min(1, mainLayer.pan));
        videoEl.muted = false;
        videoEl.volume = 1;
      } else {
        usingDirectVideoAudio = true;
        const nativeAudible = mainLayer ? (anySolo ? mainLayer.solo : !mainLayer.muted) : false;
        videoEl.muted = !nativeAudible;
        if (nativeAudible && mainLayer) {
          videoEl.volume = Math.max(0, Math.min(1, dbToLinear(mainLayer.gainDb + state.masterGainDb)));
        }
      }
    } else {
      if (mediaElGain) mediaElGain.gain.value = 0;
      videoEl.muted = true;
    }

    for (const layer of layers) {
      if (layer.isVideoTrack && useNativeVideoAudio) continue;
      const src = ctx.createBufferSource();
      src.buffer = layer.buffer;

      const lGain = ctx.createGain();
      const audible = anySolo ? layer.solo : !layer.muted;
      lGain.gain.value = audible ? dbToLinear(layer.gainDb) : 0;

      const lPan = ctx.createStereoPanner();
      lPan.pan.value = Math.max(-1, Math.min(1, layer.pan));

      src.connect(lGain);
      lGain.connect(lPan);
      lPan.connect(graph.input);

      const relStart = startSec - layer.offsetSec;
      if (relStart >= 0) {
        if (relStart < layer.buffer.duration) {
          src.start(now, relStart);
        }
      } else {
        src.start(now + -relStart, 0);
      }

      activeSources.push({ layerId: layer.id, src, gain: lGain, pan: lPan });
    }

    playStartCtxTime = now;
    playStartOffsetSec = startSec;
    currentTimeSec = startSec;
    isPlaying = true;
    syncPlayIcons();
    syncFxStatusBadge();

    videoEl.currentTime = startSec;
    void videoEl.play().catch(() => {
      // Some unsupported codecs (e.g. HEVC on Linux) can't play in <video>, audio mixing still works!
    });

    startMeterLoop();
  }

  function pausePlayback(): void {
    playRequestSeq += 1;
    if (isPlaying && audioCtx) {
      currentTimeSec = Math.min(totalDuration(), playStartOffsetSec + (audioCtx.currentTime - playStartCtxTime));
    }
    isPlaying = false;
    stopLiveSources();
    if (mediaElGain && audioCtx) {
      mediaElGain.gain.setTargetAtTime(0, audioCtx.currentTime, 0.005);
    }
    videoEl.pause();
    syncPlayIcons();
    stopMeterLoop();
    decayMetersToZero();
    updateTimecode();
    drawWaveform();
    drawEqCurve();
    drawScope();
  }

  function updateLiveLayerGains(): void {
    const anySolo = layers.some((l) => l.solo);
    for (const ref of activeSources) {
      const layer = layers.find((l) => l.id === ref.layerId);
      if (!layer || !audioCtx) continue;
      const audible = anySolo ? layer.solo : !layer.muted;
      ref.gain.gain.setTargetAtTime(audible ? dbToLinear(layer.gainDb) : 0, audioCtx.currentTime, 0.01);
      ref.pan.pan.setTargetAtTime(Math.max(-1, Math.min(1, layer.pan)), audioCtx.currentTime, 0.01);
    }
    if (videoInfo && !videoInfo.hasOriginalAudio && videoInfo.audioTracks.length > 0) {
      const mainLayer = layers.find((l) => l.isVideoTrack);
      const nativeAudible = mainLayer ? (anySolo ? mainLayer.solo : !mainLayer.muted) : false;
      if (mediaElGain && mediaElPan && audioCtx && !usingDirectVideoAudio && mainLayer) {
        mediaElGain.gain.setTargetAtTime(nativeAudible ? dbToLinear(mainLayer.gainDb) : 0, audioCtx.currentTime, 0.01);
        mediaElPan.pan.setTargetAtTime(Math.max(-1, Math.min(1, mainLayer.pan)), audioCtx.currentTime, 0.01);
      } else {
        videoEl.muted = !nativeAudible;
        if (nativeAudible && mainLayer) {
          videoEl.volume = Math.max(0, Math.min(1, dbToLinear(mainLayer.gainDb + state.masterGainDb)));
        }
      }
    }
  }

  function updateTimecode(): void {
    timecodeEl.textContent = `${fmtTime(currentTimeSec)} / ${fmtTime(totalDuration())}`;
  }

  function decayMetersToZero(): void {
    meterL.style.width = '0%';
    meterR.style.width = '0%';
    grBar.style.width = '0%';
    grVal.textContent = '0.0';
  }

  function startMeterLoop(): void {
    if (rafId !== null) return;
    const tick = () => {
      if (!isPlaying || !audioCtx || !graph) {
        rafId = null;
        return;
      }

      const dur = totalDuration();
      currentTimeSec = playStartOffsetSec + (audioCtx.currentTime - playStartCtxTime);
      if (currentTimeSec >= dur) {
        if (loopEnabled) {
          startPlaybackAt(0);
          rafId = requestAnimationFrame(tick);
          return;
        }
        currentTimeSec = dur;
        pausePlayback();
        return;
      }

      if (!videoEl.paused && Math.abs(videoEl.currentTime - currentTimeSec) > 0.14) {
        videoEl.currentTime = currentTimeSec;
      }

      // L/R Peak VU
      let peakL = 0;
      let peakR = 0;
      if (meterBufL && meterBufR) {
        graph.analyserL.getFloatTimeDomainData(meterBufL);
        graph.analyserR.getFloatTimeDomainData(meterBufR);
        for (let i = 0; i < meterBufL.length; i++) {
          const a = Math.abs(meterBufL[i]);
          if (a > peakL) peakL = a;
        }
        for (let i = 0; i < meterBufR.length; i++) {
          const a = Math.abs(meterBufR[i]);
          if (a > peakR) peakR = a;
        }
      }
      const dbToPct = (db: number) => Math.max(0, Math.min(100, ((db + 48) / 48) * 100));
      meterL.style.width = `${dbToPct(linearToDb(peakL))}%`;
      meterR.style.width = `${dbToPct(linearToDb(peakR))}%`;
      if (peakL >= 0.99 || peakR >= 0.99) {
        clipLatched = true;
        meterClip.classList.add('clipped');
        if (clipTimer !== null) clearTimeout(clipTimer);
        clipTimer = window.setTimeout(() => {
          clipLatched = false;
          meterClip.classList.remove('clipped');
        }, 1200);
      } else if (!clipLatched) {
        meterClip.classList.remove('clipped');
      }

      // Compressor gain reduction
      const gr = state.compEnabled && !state.bypass ? Math.abs(Math.min(0, graph.compressor.reduction)) : 0;
      grBar.style.width = `${Math.min(100, (gr / 18) * 100)}%`;
      grVal.textContent = gr > 0.05 ? `-${gr.toFixed(1)}` : '0.0';

      updateTimecode();
      drawWaveform();
      drawEqCurve();
      drawScope();
      rafId = requestAnimationFrame(tick);
    };
    rafId = requestAnimationFrame(tick);
  }

  function stopMeterLoop(): void {
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
  }

  function resizeCanvasHiDpi(canvas: HTMLCanvasElement): { w: number; h: number } {
    const rect = canvas.getBoundingClientRect();
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const w = Math.max(120, Math.round(rect.width));
    const h = Math.max(40, Math.round(rect.height));
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const ctx = canvas.getContext('2d')!;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    return { w, h };
  }

  function drawScope(): void {
    const { w, h } = resizeCanvasHiDpi(scopeCanvas);
    scopeCtx.clearRect(0, 0, w, h);
    scopeCtx.fillStyle = '#0c0e13';
    scopeCtx.fillRect(0, 0, w, h);

    // Center zero line
    scopeCtx.strokeStyle = 'rgba(255,255,255,0.08)';
    scopeCtx.lineWidth = 1;
    scopeCtx.beginPath();
    scopeCtx.moveTo(0, h * 0.5);
    scopeCtx.lineTo(w, h * 0.5);
    scopeCtx.stroke();

    if (!isPlaying || !graph || !preTimeBuf || !postTimeBuf) return;

    const plot = (buf: Float32Array<ArrayBuffer>, stroke: string, width: number) => {
      // Find first rising zero-crossing so the wave stays visually stable
      let start = 0;
      for (let i = 1; i < buf.length >> 1; i++) {
        if (buf[i - 1] <= 0 && buf[i] > 0) {
          start = i;
          break;
        }
      }
      const len = Math.max(64, buf.length - start);
      scopeCtx.beginPath();
      for (let i = 0; i < len; i++) {
        const x = (i / (len - 1)) * w;
        const y = h * 0.5 - Math.max(-1, Math.min(1, buf[start + i])) * (h * 0.44);
        if (i === 0) scopeCtx.moveTo(x, y);
        else scopeCtx.lineTo(x, y);
      }
      scopeCtx.strokeStyle = stroke;
      scopeCtx.lineWidth = width;
      scopeCtx.stroke();
    };

    graph.analyserPreTime.getFloatTimeDomainData(preTimeBuf);
    graph.analyserPostTime.getFloatTimeDomainData(postTimeBuf);
    plot(preTimeBuf, 'rgba(156, 163, 175, 0.55)', 1.25);
    plot(postTimeBuf, '#4a9eff', 1.75);
  }

  function drawWaveform(): void {
    const { w, h } = resizeCanvasHiDpi(waveCanvas);
    waveCtx.clearRect(0, 0, w, h);
    waveCtx.fillStyle = '#0c0e13';
    waveCtx.fillRect(0, 0, w, h);

    // Subtle center line
    waveCtx.strokeStyle = 'rgba(255,255,255,0.08)';
    waveCtx.lineWidth = 1;
    waveCtx.beginPath();
    waveCtx.moveTo(0, h * 0.5);
    waveCtx.lineTo(w, h * 0.5);
    waveCtx.stroke();

    const dur = totalDuration();
    if (!videoInfo || layers.length === 0 || dur <= 0) return;

    const anySolo = layers.some((l) => l.solo);
    const primary = layers[0];
    const barCount = Math.max(40, Math.floor(w / 2.2));
    const barW = w / barCount;

    // Draw each visible layer (main in accent blue, added layers in emerald)
    for (const layer of layers) {
      const audible = anySolo ? layer.solo : !layer.muted;
      const gainScale = audible ? Math.min(2.2, dbToLinear(layer.gainDb + (layer.isVideoTrack ? state.inputGainDb : 0))) : 0.15;
      waveCtx.fillStyle = layer.isVideoTrack
        ? audible ? 'rgba(47, 129, 247, 0.72)' : 'rgba(100, 107, 124, 0.25)'
        : audible ? 'rgba(34, 197, 94, 0.58)' : 'rgba(100, 107, 124, 0.2)';

      const peaks = layer.peaks;
      const layerDur = layer.buffer.duration;
      for (let i = 0; i < barCount; i++) {
        const t = (i / barCount) * dur;
        const lt = t - layer.offsetSec;
        if (lt < 0 || lt > layerDur) continue;
        const pIdx = Math.min(peaks.length - 1, Math.floor((lt / layerDur) * peaks.length));
        const amp = Math.min(1, peaks[pIdx] * gainScale);
        const bh = Math.max(1.5, amp * (h * 0.84));
        const x = i * barW;
        waveCtx.fillRect(x, (h - bh) * 0.5, Math.max(1, barW - 0.8), bh);
      }
    }

    // Draw Fade In / Fade Out envelopes
    if (!state.bypass && primary) {
      if (state.fadeInSec > 0.01) {
        const fx = Math.min(w, (state.fadeInSec / dur) * w);
        waveCtx.fillStyle = 'rgba(0, 0, 0, 0.42)';
        waveCtx.beginPath();
        waveCtx.moveTo(0, 0);
        waveCtx.lineTo(fx, 0);
        waveCtx.lineTo(0, h);
        waveCtx.closePath();
        waveCtx.fill();

        waveCtx.strokeStyle = 'rgba(234, 179, 8, 0.75)';
        waveCtx.lineWidth = 1.5;
        waveCtx.beginPath();
        waveCtx.moveTo(0, h - 2);
        waveCtx.lineTo(fx, 2);
        waveCtx.stroke();
      }
      if (state.fadeOutSec > 0.01) {
        const fx = Math.max(0, w - (state.fadeOutSec / dur) * w);
        waveCtx.fillStyle = 'rgba(0, 0, 0, 0.42)';
        waveCtx.beginPath();
        waveCtx.moveTo(w, 0);
        waveCtx.lineTo(fx, 0);
        waveCtx.lineTo(w, h);
        waveCtx.closePath();
        waveCtx.fill();

        waveCtx.strokeStyle = 'rgba(234, 179, 8, 0.75)';
        waveCtx.lineWidth = 1.5;
        waveCtx.beginPath();
        waveCtx.moveTo(fx, 2);
        waveCtx.lineTo(w, h - 2);
        waveCtx.stroke();
      }
    }

    // Playhead
    const px = Math.max(0, Math.min(w, (currentTimeSec / dur) * w));
    waveCtx.fillStyle = 'rgba(255,255,255,0.06)';
    waveCtx.fillRect(0, 0, px, h);
    waveCtx.strokeStyle = '#f3f4f6';
    waveCtx.lineWidth = 1.75;
    waveCtx.beginPath();
    waveCtx.moveTo(px, 0);
    waveCtx.lineTo(px, h);
    waveCtx.stroke();
  }

  function drawEqCurve(): void {
    const { w, h } = resizeCanvasHiDpi(eqCanvas);
    eqCtx.clearRect(0, 0, w, h);
    eqCtx.fillStyle = '#0c0e13';
    eqCtx.fillRect(0, 0, w, h);

    const gridFreqs = [50, 100, 250, 500, 1000, 2000, 5000, 10000];
    const gridDbs = [-12, -6, 0, 6, 12];

    eqCtx.font = '10px "JetBrains Mono", monospace';
    eqCtx.textAlign = 'center';
    for (const f of gridFreqs) {
      const x = freqToNormX(f) * w;
      eqCtx.strokeStyle = 'rgba(255,255,255,0.06)';
      eqCtx.lineWidth = 1;
      eqCtx.beginPath();
      eqCtx.moveTo(x, 0);
      eqCtx.lineTo(x, h);
      eqCtx.stroke();
      eqCtx.fillStyle = 'rgba(152,160,176,0.55)';
      eqCtx.fillText(fmtFreq(f), x, h - 5);
    }

    eqCtx.textAlign = 'left';
    for (const d of gridDbs) {
      const y = dbToNormY(d) * h;
      eqCtx.strokeStyle = d === 0 ? 'rgba(255,255,255,0.16)' : 'rgba(255,255,255,0.05)';
      eqCtx.lineWidth = 1;
      eqCtx.beginPath();
      eqCtx.moveTo(0, y);
      eqCtx.lineTo(w, y);
      eqCtx.stroke();
      if (d !== 0) {
        eqCtx.fillStyle = 'rgba(152,160,176,0.45)';
        eqCtx.fillText(`${d > 0 ? '+' : ''}${d}`, 4, y - 3);
      }
    }

    // Dual live FFT spectrum analyzer (Pre = gray ghost line, Post = blue filled curve)
    if (isPlaying && graph && audioCtx && preFftBuf && fftBuf) {
      const sr = audioCtx.sampleRate;
      const drawSpectrum = (
        data: Uint8Array<ArrayBuffer>,
        fill: string | null,
        stroke: string,
        lineWidth: number
      ) => {
        const binCount = data.length;
        const steps = Math.max(90, Math.floor(w / 2));
        eqCtx.beginPath();
        if (fill) eqCtx.moveTo(0, h);
        for (let i = 0; i <= steps; i++) {
          const x = (i / steps) * w;
          const freq = normXToFreq(i / steps);
          const bin = Math.min(binCount - 1, Math.max(0, Math.round((freq / (sr * 0.5)) * binCount)));
          const v = data[bin] / 255;
          const y = h - v * (h * 0.88);
          if (i === 0 && !fill) eqCtx.moveTo(x, y);
          else eqCtx.lineTo(x, y);
        }
        if (fill) {
          eqCtx.lineTo(w, h);
          eqCtx.closePath();
          eqCtx.fillStyle = fill;
          eqCtx.fill();
        }
        eqCtx.strokeStyle = stroke;
        eqCtx.lineWidth = lineWidth;
        eqCtx.stroke();
      };

      graph.analyserPreFFT.getByteFrequencyData(preFftBuf);
      graph.analyserFFT.getByteFrequencyData(fftBuf);
      drawSpectrum(preFftBuf, null, 'rgba(156, 163, 175, 0.55)', 1.2);
      drawSpectrum(fftBuf, 'rgba(47, 129, 247, 0.16)', 'rgba(96, 165, 250, 0.65)', 1.3);
    }

    // Combined EQ + HPF + LPF frequency response curve
    const sr = audioCtx?.sampleRate ?? 48000;
    const isEqActive = state.eqEnabled && !state.bypass;
    const curveColor = isEqActive ? '#4a9eff' : '#646b7c';
    const fillColor = isEqActive ? 'rgba(47, 129, 247, 0.18)' : 'rgba(100, 107, 124, 0.08)';
    const samples = Math.max(100, Math.floor(w / 2));

    // Individual band lobe highlight while hovering/dragging
    const focusIdx = draggingEqIdx ?? hoveredEqIdx;
    if (focusIdx !== null && isEqActive) {
      const band = state.eq[focusIdx];
      eqCtx.beginPath();
      for (let i = 0; i <= samples; i++) {
        const nx = i / samples;
        const f = normXToFreq(nx);
        const db = computeCombinedResponseDb([band], true, 20, 20000, f, sr);
        const x = nx * w;
        const y = dbToNormY(db) * h;
        if (i === 0) eqCtx.moveTo(x, y);
        else eqCtx.lineTo(x, y);
      }
      eqCtx.lineTo(w, h * 0.5);
      eqCtx.lineTo(0, h * 0.5);
      eqCtx.closePath();
      eqCtx.fillStyle = 'rgba(255, 255, 255, 0.10)';
      eqCtx.fill();
    }

    eqCtx.beginPath();
    for (let i = 0; i <= samples; i++) {
      const nx = i / samples;
      const f = normXToFreq(nx);
      const db = state.bypass ? 0 : computeCombinedResponseDb(state.eq, state.eqEnabled, state.hpfFreq, state.lpfFreq, f, sr);
      const x = nx * w;
      const y = dbToNormY(db) * h;
      if (i === 0) eqCtx.moveTo(x, y);
      else eqCtx.lineTo(x, y);
    }
    eqCtx.strokeStyle = curveColor;
    eqCtx.lineWidth = 2;
    eqCtx.stroke();

    eqCtx.lineTo(w, h * 0.5);
    eqCtx.lineTo(0, h * 0.5);
    eqCtx.closePath();
    eqCtx.fillStyle = fillColor;
    eqCtx.fill();

    // 5 draggable control nodes
    state.eq.forEach((band, idx) => {
      const x = freqToNormX(band.freq) * w;
      const y = dbToNormY(state.eqEnabled ? band.gainDb : 0) * h;
      const isHot = draggingEqIdx === idx || hoveredEqIdx === idx;
      eqCtx.beginPath();
      eqCtx.arc(x, y, isHot ? 7.5 : 6, 0, Math.PI * 2);
      eqCtx.fillStyle = isHot ? '#ffffff' : isEqActive ? '#2f81f7' : '#4b5563';
      eqCtx.fill();
      eqCtx.lineWidth = 2;
      eqCtx.strokeStyle = '#0c0e13';
      eqCtx.stroke();
    });
  }

  function updateEqReadout(band: EqBand | null): void {
    if (!band) {
      eqReadout.textContent = 'Drag · Wheel Q · Dbl-click';
      return;
    }
    eqReadout.textContent = `${band.label} · ${fmtFreq(band.freq)} Hz · ${fmtDb(band.gainDb)} · Q ${band.q.toFixed(1)}`;
  }

  function renderTracksList(): void {
    tracksList.innerHTML = '';
    for (const layer of layers) {
      const row = document.createElement('div');
      row.className = `mix-track-row${layer.isVideoTrack ? '' : ' is-added'}`;

      const head = document.createElement('div');
      head.className = 'mix-track-head';

      const nameEl = document.createElement('span');
      nameEl.className = 'mix-track-name';
      nameEl.textContent = layer.name;
      nameEl.title = layer.name;

      const btns = document.createElement('div');
      btns.className = 'mix-track-btns';

      const mBtn = document.createElement('button');
      mBtn.type = 'button';
      mBtn.className = `chip-toggle${layer.muted ? ' active is-mute' : ''}`;
      mBtn.textContent = 'M';
      mBtn.title = 'Mute';
      mBtn.addEventListener('click', () => {
        layer.muted = !layer.muted;
        mBtn.classList.toggle('active', layer.muted);
        mBtn.classList.toggle('is-mute', layer.muted);
        updateLiveLayerGains();
        drawWaveform();
      });

      const sBtn = document.createElement('button');
      sBtn.type = 'button';
      sBtn.className = `chip-toggle${layer.solo ? ' active is-solo' : ''}`;
      sBtn.textContent = 'S';
      sBtn.title = 'Solo';
      sBtn.addEventListener('click', () => {
        layer.solo = !layer.solo;
        sBtn.classList.toggle('active', layer.solo);
        sBtn.classList.toggle('is-solo', layer.solo);
        updateLiveLayerGains();
        drawWaveform();
      });

      btns.append(mBtn, sBtn);

      if (!layer.isVideoTrack) {
        const rmBtn = document.createElement('button');
        rmBtn.type = 'button';
        rmBtn.className = 'chip-toggle';
        rmBtn.textContent = '×';
        rmBtn.title = 'Remove';
        rmBtn.addEventListener('click', () => {
          const wasPlaying = isPlaying;
          const pos = currentTimeSec;
          if (wasPlaying) pausePlayback();
          layers = layers.filter((l) => l.id !== layer.id);
          renderTracksList();
          drawWaveform();
          if (wasPlaying) startPlaybackAt(pos);
        });
        btns.append(rmBtn);
      }

      head.append(nameEl, btns);

      const ctrls = document.createElement('div');
      ctrls.className = 'mix-track-ctrls';

      const gainLbl = document.createElement('span');
      gainLbl.className = 'mono';
      gainLbl.textContent = fmtDb(layer.gainDb);

      const gainSlider = document.createElement('input');
      gainSlider.type = 'range';
      gainSlider.min = '-24';
      gainSlider.max = '12';
      gainSlider.step = '0.5';
      gainSlider.value = String(layer.gainDb);
      gainSlider.addEventListener('input', () => {
        layer.gainDb = Number(gainSlider.value);
        gainLbl.textContent = fmtDb(layer.gainDb);
        updateLiveLayerGains();
        drawWaveform();
      });

      const panSlider = document.createElement('input');
      panSlider.type = 'range';
      panSlider.min = '-1';
      panSlider.max = '1';
      panSlider.step = '0.05';
      panSlider.value = String(layer.pan);
      panSlider.title = 'Pan';
      panSlider.addEventListener('input', () => {
        layer.pan = Number(panSlider.value);
        updateLiveLayerGains();
      });

      const offWrap = document.createElement('label');
      offWrap.className = 'mix-offset-field mono';
      const offInput = document.createElement('input');
      offInput.type = 'number';
      offInput.className = 'conv-input conv-num mono';
      offInput.step = '10';
      offInput.min = '-10000';
      offInput.max = '60000';
      offInput.value = String(Math.round(layer.offsetSec * 1000));
      offInput.title = 'Offset (ms)';
      offInput.addEventListener('change', () => {
        layer.offsetSec = (Number(offInput.value) || 0) / 1000;
        drawWaveform();
        if (isPlaying) startPlaybackAt(currentTimeSec);
      });
      const offUnit = document.createElement('span');
      offUnit.textContent = 'ms';
      offWrap.append(offInput, offUnit);

      ctrls.append(gainSlider, gainLbl, panSlider, offWrap);
      row.append(head, ctrls);
      tracksList.appendChild(row);
    }
  }

  function updateMediaBadge(): void {
    if (!videoInfo) {
      mediaBadge.textContent = '';
      return;
    }
    const vCodec = (videoInfo.videoCodec ?? 'video').toUpperCase();
    const tr = videoInfo.audioTracks[videoInfo.selectedAudioTrackIndex];
    const aPart = tr ? `${(tr.codec ?? 'audio').toUpperCase()} · ${tr.sampleRate / 1000}kHz` : 'No audio';
    mediaBadge.textContent = `${videoInfo.displayWidth} × ${videoInfo.displayHeight} · ${fmtTime(videoInfo.durationSec)} · ${vCodec} / ${aPart} · ${videoInfo.extension.toUpperCase()}`;
  }

  async function loadVideo(file: File, trackIndex = 0): Promise<void> {
    pausePlayback();
    busyOverlay.hidden = false;
    busyLabel.textContent = 'Loading…';

    try {
      const info = await importVideoFile(file, trackIndex, (_pct, label) => {
        busyLabel.textContent = label;
      });
      videoInfo = info;

      if (videoObjectUrl) URL.revokeObjectURL(videoObjectUrl);
      videoObjectUrl = URL.createObjectURL(file);
      videoEl.src = videoObjectUrl;
      videoEl.muted = true;
      videoEl.currentTime = 0;
      currentTimeSec = 0;

      // Keep any externally added audio layers only when switching audio tracks of same file
      const isTrackSwitch = trackIndex !== 0 || layers.some((l) => l.isVideoTrack && l.name.startsWith(file.name));
      const addedLayers = isTrackSwitch ? layers.filter((l) => !l.isVideoTrack) : [];
      const mainTrack = info.audioTracks[info.selectedAudioTrackIndex];
      const mainLayer: AudioLayer = {
        id: 'video-main',
        name: mainTrack ? `Video · Trk ${mainTrack.index + 1}` : 'Video (silent)',
        buffer: info.audioBuffer,
        peaks: computeWaveformPeaks(info.audioBuffer, 1024),
        gainDb: 0,
        pan: 0,
        offsetSec: 0,
        muted: !info.hasOriginalAudio,
        solo: false,
        isVideoTrack: true,
      };
      layers = [mainLayer, ...addedLayers];

      // Match output container to input extension (.mov -> MOV by default!)
      if (!isTrackSwitch) {
        formatSelect.value = info.extension;
      }

      // Populate audio track picker if video has multiple audio streams
      videoTrackSelect.innerHTML = '';
      if (info.audioTracks.length > 1) {
        info.audioTracks.forEach((t, i) => {
          const o = document.createElement('option');
          o.value = String(i);
          o.textContent = `Trk ${i + 1} · ${(t.codec ?? '?').toUpperCase()} · ${t.numberOfChannels}ch`;
          videoTrackSelect.appendChild(o);
        });
        videoTrackSelect.value = String(info.selectedAudioTrackIndex);
        videoTrackRow.hidden = false;
      } else {
        videoTrackRow.hidden = true;
      }

      stageEmpty.hidden = true;
      videoWrap.hidden = false;
      updateMediaBadge();
      renderTracksList();
      updateTimecode();
      syncButtons();
      syncControlsFromState();

      if (info.audioDecodeWarning) {
        opts.showToast(info.audioDecodeWarning, 4500);
      } else {
        opts.showToast(`Loaded "${file.name}"`, 2200);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      opts.showToast(`Open error: ${msg}`, 4200);
    } finally {
      busyOverlay.hidden = true;
    }
  }

  async function addExternalAudio(file: File): Promise<void> {
    if (!videoInfo) return;
    busyOverlay.hidden = false;
    busyLabel.textContent = 'Decoding audio…';
    try {
      const buffer = await decodeExternalAudioFile(file);
      const id = `ext-${layerSeq++}`;
      layers.push({
        id,
        name: file.name,
        buffer,
        peaks: computeWaveformPeaks(buffer, 1024),
        gainDb: 0,
        pan: 0,
        offsetSec: 0,
        muted: false,
        solo: false,
        isVideoTrack: false,
      });
      renderTracksList();
      drawWaveform();
      syncButtons();
      opts.showToast(`Added "${file.name}"`, 2000);
      if (isPlaying) startPlaybackAt(currentTimeSec);
    } catch (err) {
      opts.showToast(`Audio error: ${err instanceof Error ? err.message : String(err)}`, 4000);
    } finally {
      busyOverlay.hidden = true;
    }
  }

  function runNormalize(): void {
    if (layers.length === 0) return;
    const anySolo = layers.some((l) => l.solo);
    let maxPeak = 0;
    for (const l of layers) {
      const audible = anySolo ? l.solo : !l.muted;
      if (!audible) continue;
      const p = findBufferPeak(l.buffer) * dbToLinear(l.gainDb);
      if (p > maxPeak) maxPeak = p;
    }
    if (maxPeak < 1e-5) {
      opts.showToast('Audio is silent', 2000);
      return;
    }
    const target = dbToLinear(-1.0);
    const deltaDb = Math.max(-24, Math.min(24, linearToDb(target / maxPeak)));
    state.inputGainDb = Math.round(deltaDb * 2) / 2;
    syncControlsFromState();
    opts.showToast(`Gain ${fmtDb(state.inputGainDb)}`, 1800);
  }

  function showExportView(view: 'ready' | 'progress' | 'done' | 'error'): void {
    expReady.hidden = view !== 'ready';
    expProgress.hidden = view !== 'progress';
    expDone.hidden = view !== 'done';
    expError.hidden = view !== 'error';
  }

  async function openExportModal(): Promise<void> {
    if (!videoInfo) return;
    pausePlayback();
    const fmt = formatSelect.value as MixExportFormat;
    const pref = codecSelect.value as MixAudioCodecPref;
    const sr = layers[0]?.buffer.sampleRate || 48000;

    expSpecFmt.textContent = fmt.toUpperCase();
    expSpecVid.textContent = fmt === 'wav' ? 'Audio only' : `${(videoInfo.videoCodec ?? 'video').toUpperCase()} copy`;
    expSpecDur.textContent = fmtTime(totalDuration());

    if (fmt === 'wav') {
      expSpecAud.textContent = 'PCM 16-bit';
    } else {
      try {
        const chosen = await chooseOutputAudioCodec(fmt, pref, sr, 2);
        expSpecAud.textContent = chosen.label;
      } catch (e) {
        expSpecAud.textContent = 'Unavailable';
        expErrMsg.textContent = e instanceof Error ? e.message : String(e);
        showExportView('error');
        expModal.hidden = false;
        return;
      }
    }

    showExportView('ready');
    expModal.hidden = false;
  }

  async function runExport(): Promise<void> {
    if (!videoInfo) return;
    const fmt = formatSelect.value as MixExportFormat;
    const pref = codecSelect.value as MixAudioCodecPref;
    const sr = layers[0]?.buffer.sampleRate || 48000;

    exportAbort = new AbortController();
    expFill.style.width = '4%';
    expPct.textContent = '4%';
    expStage.textContent = 'Mixing audio…';
    showExportView('progress');

    try {
      const mixed = await renderMixedAudioOffline(layers, totalDuration(), sr, state);
      exportAbort.signal.throwIfAborted();

      const res = await exportVideoWithMixedAudio({
        sourceFile: videoInfo.file,
        mixedBuffer: mixed,
        format: fmt,
        audioCodecPref: pref,
        signal: exportAbort.signal,
        onProgress: (pct, stage) => {
          expFill.style.width = `${pct}%`;
          expPct.textContent = `${pct}%`;
          expStage.textContent = stage;
        },
      });

      if (exportObjectUrl) URL.revokeObjectURL(exportObjectUrl);
      exportObjectUrl = URL.createObjectURL(res.blob);

      if (fmt === 'wav') {
        expPreviewVid.hidden = true;
        expPreviewAud.hidden = false;
        expPreviewAud.src = exportObjectUrl;
      } else {
        expPreviewAud.hidden = true;
        expPreviewVid.hidden = false;
        expPreviewVid.src = exportObjectUrl;
      }

      expDoneName.textContent = res.filename;
      expDoneSize.textContent = fmtSize(res.sizeBytes);
      expDoneCodec.textContent = res.codecSummary;
      expDlLink.href = exportObjectUrl;
      expDlLink.download = res.filename;
      showExportView('done');
    } catch (err) {
      if (exportAbort.signal.aborted) {
        expModal.hidden = true;
        return;
      }
      expErrMsg.textContent = err instanceof Error ? err.message : String(err);
      showExportView('error');
    } finally {
      exportAbort = null;
    }
  }

  function closeExportModal(): void {
    if (exportAbort) return;
    expPreviewVid.pause();
    expPreviewAud.pause();
    expModal.hidden = true;
  }

  function wireControls(): void {
    openBtn.addEventListener('click', () => videoFileInput.click());
    emptyOpenBtn.addEventListener('click', () => videoFileInput.click());
    addAudioBtn.addEventListener('click', () => audioFileInput.click());

    videoFileInput.addEventListener('change', () => {
      const f = videoFileInput.files?.[0];
      if (f) void loadVideo(f, 0);
      videoFileInput.value = '';
    });

    audioFileInput.addEventListener('change', () => {
      const f = audioFileInput.files?.[0];
      if (f) void addExternalAudio(f);
      audioFileInput.value = '';
    });

    videoTrackSelect.addEventListener('change', () => {
      if (!videoInfo) return;
      const idx = Number(videoTrackSelect.value) || 0;
      void loadVideo(videoInfo.file, idx);
    });

    // Drag & drop on Mix workspace
    workspace.addEventListener('dragover', (e) => {
      e.preventDefault();
      dropOverlay.hidden = false;
    });
    workspace.addEventListener('dragleave', (e) => {
      if (e.target === workspace || !workspace.contains(e.relatedTarget as Node)) {
        dropOverlay.hidden = true;
      }
    });
    workspace.addEventListener('drop', (e) => {
      e.preventDefault();
      dropOverlay.hidden = true;
      const f = e.dataTransfer?.files?.[0];
      if (!f) return;
      const isAudio = f.type.startsWith('audio/') || /\.(wav|mp3|flac|ogg|m4a|aac)$/i.test(f.name);
      if (isAudio && videoInfo) {
        void addExternalAudio(f);
      } else {
        void loadVideo(f, 0);
      }
    });

    presetSelect.addEventListener('change', () => {
      const id = presetSelect.value as MixPresetId;
      state = buildPresetState(id, { fadeInSec: state.fadeInSec, fadeOutSec: state.fadeOutSec });
      syncControlsFromState();
    });

    bypassBtn.addEventListener('click', () => {
      state.bypass = !state.bypass;
      syncControlsFromState();
      if (isPlaying && audioCtx && graph) scheduleLiveFade(audioCtx, graph, currentTimeSec);
    });

    normBtn.addEventListener('click', runNormalize);

    resetBtn.addEventListener('click', () => {
      state = createDefaultMixerState();
      presetSelect.value = 'flat';
      syncControlsFromState();
      if (isPlaying && audioCtx && graph) scheduleLiveFade(audioCtx, graph, currentTimeSec);
    });

    formatSelect.addEventListener('change', syncButtons);
    exportBtn.addEventListener('click', () => void openExportModal());

    // Transport
    playBtn.addEventListener('click', () => {
      if (isPlaying) pausePlayback();
      else startPlaybackAt(currentTimeSec);
    });
    restartBtn.addEventListener('click', () => {
      if (isPlaying) startPlaybackAt(0);
      else {
        currentTimeSec = 0;
        videoEl.currentTime = 0;
        updateTimecode();
        drawWaveform();
      }
    });
    loopBtn.addEventListener('click', () => {
      loopEnabled = !loopEnabled;
      loopBtn.classList.toggle('active', loopEnabled);
    });

    // Waveform click/drag scrubbing
    const scrubFromClientX = (clientX: number) => {
      const dur = totalDuration();
      if (dur <= 0) return;
      const rect = waveCanvas.getBoundingClientRect();
      const frac = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
      currentTimeSec = frac * dur;
      videoEl.currentTime = currentTimeSec;
      updateTimecode();
      drawWaveform();
      if (isPlaying) startPlaybackAt(currentTimeSec);
    };
    waveCanvas.addEventListener('pointerdown', (e) => {
      if (!videoInfo) return;
      scrubbingWave = true;
      waveCanvas.setPointerCapture(e.pointerId);
      scrubFromClientX(e.clientX);
    });
    waveCanvas.addEventListener('pointermove', (e) => {
      if (!scrubbingWave) return;
      scrubFromClientX(e.clientX);
    });
    waveCanvas.addEventListener('pointerup', () => {
      scrubbingWave = false;
    });

    // Interactive 5-band EQ canvas
    const hitEqNode = (clientX: number, clientY: number): number | null => {
      const rect = eqCanvas.getBoundingClientRect();
      const x = clientX - rect.left;
      const y = clientY - rect.top;
      let best: { idx: number; dist: number } | null = null;
      state.eq.forEach((band, idx) => {
        const bx = freqToNormX(band.freq) * rect.width;
        const by = dbToNormY(state.eqEnabled ? band.gainDb : 0) * rect.height;
        const d = Math.hypot(bx - x, by - y);
        if (d <= 22 && (!best || d < best.dist)) best = { idx, dist: d };
      });
      return best ? (best as { idx: number; dist: number }).idx : null;
    };

    eqCanvas.addEventListener('pointerdown', (e) => {
      const idx = hitEqNode(e.clientX, e.clientY);
      if (idx === null) return;
      draggingEqIdx = idx;
      hoveredEqIdx = idx;
      eqCanvas.setPointerCapture(e.pointerId);
      updateEqReadout(state.eq[idx]);
      drawEqCurve();
    });
    eqCanvas.addEventListener('pointermove', (e) => {
      if (draggingEqIdx === null) {
        const hover = hitEqNode(e.clientX, e.clientY);
        eqCanvas.style.cursor = hover !== null ? 'grab' : 'crosshair';
        if (hover !== hoveredEqIdx) {
          hoveredEqIdx = hover;
          updateEqReadout(hover !== null ? state.eq[hover] : null);
          drawEqCurve();
        }
        return;
      }
      eqCanvas.style.cursor = 'grabbing';
      const rect = eqCanvas.getBoundingClientRect();
      const nx = (e.clientX - rect.left) / Math.max(1, rect.width);
      const ny = (e.clientY - rect.top) / Math.max(1, rect.height);
      const band = state.eq[draggingEqIdx];
      band.freq = Math.round(normXToFreq(nx));
      band.gainDb = Math.round(normYToDb(ny) * 2) / 2;
      state.eqEnabled = true;
      eqToggle.checked = true;
      updateEqReadout(band);
      syncAudioGraph();
    });
    eqCanvas.addEventListener('pointerleave', () => {
      if (draggingEqIdx !== null || hoveredEqIdx === null) return;
      hoveredEqIdx = null;
      updateEqReadout(null);
      drawEqCurve();
    });
    eqCanvas.addEventListener('pointerup', () => {
      draggingEqIdx = null;
      eqCanvas.style.cursor = 'crosshair';
      drawEqCurve();
    });
    eqCanvas.addEventListener('dblclick', (e) => {
      const idx = hitEqNode(e.clientX, e.clientY);
      if (idx === null) return;
      state.eq[idx].gainDb = 0;
      updateEqReadout(state.eq[idx]);
      syncAudioGraph();
    });
    eqCanvas.addEventListener('wheel', (e) => {
      const idx = hitEqNode(e.clientX, e.clientY);
      if (idx === null) return;
      e.preventDefault();
      const band = state.eq[idx];
      band.q = Math.max(0.3, Math.min(6.0, band.q + (e.deltaY < 0 ? 0.15 : -0.15)));
      updateEqReadout(band);
      syncAudioGraph();
    }, { passive: false });

    // Bind sliders
    const bindRange = (input: HTMLInputElement, apply: (v: number) => void, onFade = false) => {
      input.addEventListener('input', () => {
        apply(Number(input.value));
        syncControlsFromState();
        if (onFade && isPlaying && audioCtx && graph) scheduleLiveFade(audioCtx, graph, currentTimeSec);
      });
    };

    bindRange(hpfInput, (v) => (state.hpfFreq = v));
    bindRange(lpfInput, (v) => (state.lpfFreq = v));
    bindRange(gateInput, (v) => (state.gateThresholdDb = v));
    eqToggle.addEventListener('change', () => { state.eqEnabled = eqToggle.checked; syncAudioGraph(); });

    compToggle.addEventListener('change', () => { state.compEnabled = compToggle.checked; syncAudioGraph(); });
    bindRange(compThresh, (v) => (state.compThresholdDb = v));
    bindRange(compRatio, (v) => (state.compRatio = v));
    bindRange(compAttack, (v) => (state.compAttackMs = v));
    bindRange(compRelease, (v) => (state.compReleaseMs = v));
    bindRange(compMakeup, (v) => (state.compMakeupDb = v));

    revToggle.addEventListener('change', () => { state.reverbEnabled = revToggle.checked; syncAudioGraph(); });
    workspace.querySelectorAll<HTMLButtonElement>('[data-mix-rev]').forEach((b) => {
      b.addEventListener('click', () => {
        state.reverbPreset = b.dataset.mixRev as ReverbPresetId;
        state.reverbEnabled = true;
        syncControlsFromState();
      });
    });
    bindRange(revMix, (v) => (state.reverbMix = v / 100));
    bindRange(revDecay, (v) => (state.reverbDecaySec = v));
    bindRange(revPre, (v) => (state.reverbPreDelayMs = v));

    dlyToggle.addEventListener('change', () => { state.delayEnabled = dlyToggle.checked; syncAudioGraph(); });
    bindRange(dlyTime, (v) => (state.delayTimeMs = v));
    bindRange(dlyFb, (v) => (state.delayFeedback = v / 100));
    bindRange(dlyMix, (v) => (state.delayMix = v / 100));

    bindRange(inGain, (v) => (state.inputGainDb = v));
    bindRange(inPan, (v) => (state.pan = v));
    bindRange(inWidth, (v) => (state.stereoWidth = v / 100));
    phaseBtn.addEventListener('click', () => { state.phaseInvert = !state.phaseInvert; syncControlsFromState(); });

    bindRange(fadeInInput, (v) => (state.fadeInSec = v), true);
    bindRange(fadeOutInput, (v) => (state.fadeOutSec = v), true);
    bindRange(masterGain, (v) => (state.masterGainDb = v));
    limiterToggle.addEventListener('change', () => { state.limiterEnabled = limiterToggle.checked; syncAudioGraph(); });
    bindRange(limiterCeil, (v) => (state.limiterCeilingDb = v));

    // Export modal controls
    expCloseBtn.addEventListener('click', closeExportModal);
    expCancelReady.addEventListener('click', closeExportModal);
    expErrClose.addEventListener('click', closeExportModal);
    expAgainBtn.addEventListener('click', () => void openExportModal());
    expStartBtn.addEventListener('click', () => void runExport());
    expAbortBtn.addEventListener('click', () => exportAbort?.abort());

    // Keyboard shortcuts when Mix tab is active
    window.addEventListener('keydown', (e) => {
      if (!isActive || !videoInfo) return;
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if (e.code === 'Space') {
        e.preventDefault();
        if (isPlaying) pausePlayback();
        else startPlaybackAt(currentTimeSec);
      } else if (e.key.toLowerCase() === 'b' && !e.metaKey && !e.ctrlKey) {
        state.bypass = !state.bypass;
        syncControlsFromState();
      }
    });

    window.addEventListener('resize', () => {
      if (!isActive) return;
      drawWaveform();
      drawEqCurve();
      drawScope();
    });
  }

  wireControls();
  syncButtons();
  syncControlsFromState();
  updateEqReadout(null);

  return {
    setActive: (active: boolean) => {
      isActive = active;
      if (!active) {
        pausePlayback();
      } else {
        requestAnimationFrame(() => {
          drawWaveform();
          drawEqCurve();
          drawScope();
        });
      }
    },
    stopAudio: () => {
      pausePlayback();
    },
  };
}
