import './polyfills';
import './style.css';
import { AudioPlayer } from './audioPlayer';
import { EngineBridge } from './engine';
import { detectCodecPlan, exportScoreVideo } from './exporter';
import {
  DEFAULT_CONFIG,
  type OrientationId,
  type QualityId,
  type RenderConfig,
  type ScoreMetadata,
  type SoundFontInfo,
  type ThemeId,
} from './types/models';
import { renderPartsList } from './ui/controls';
import type { ConvertTabController } from './ui/convertTab';
import { createExportModal } from './ui/exportModal';
import type { MixTabController } from './ui/mixTab';

const bridge = new EngineBridge();

let config: RenderConfig = { ...DEFAULT_CONFIG };
let orientation: OrientationId = 'landscape';
let resolutionBase = 720;
let exportFps = 30;
let exportQuality: QualityId = 'high';
let scoreMeta: ScoreMetadata | null = null;
let synthDebounceTimer: number | null = null;
let exportAbort: AbortController | null = null;
let toastTimer: number | null = null;
let activeMode: 'video' | 'convert' | 'mix' = 'video';

// DOM refs
const previewCanvas = document.getElementById('preview-canvas') as HTMLCanvasElement;
const previewCtx = previewCanvas.getContext('2d')!;
const emptyState = document.getElementById('empty-state')!;
const previewWrap = document.getElementById('preview-wrap')!;
const dropOverlay = document.getElementById('drop-overlay')!;
const previewBadge = document.getElementById('preview-badge')!;
const synthBadge = document.getElementById('synth-badge')!;

const scoreFileInput = document.getElementById('score-file-input') as HTMLInputElement;
const sf2FileInput = document.getElementById('sf2-file-input') as HTMLInputElement;
const samplesBtn = document.getElementById('samples-btn')!;
const samplesMenu = document.getElementById('samples-menu')!;
const exportOpenBtn = document.getElementById('export-open-btn') as HTMLButtonElement;

const sfDot = document.getElementById('sf-dot')!;
const sfLabel = document.getElementById('sf-label')!;
const sfCardName = document.getElementById('sf-card-name')!;
const sfCardMeta = document.getElementById('sf-card-meta')!;
const resetSf2Btn = document.getElementById('reset-sf2-btn') as HTMLButtonElement;

const restartBtn = document.getElementById('restart-btn') as HTMLButtonElement;
const prevMeasureBtn = document.getElementById('prev-measure-btn') as HTMLButtonElement;
const nextMeasureBtn = document.getElementById('next-measure-btn') as HTMLButtonElement;
const playBtn = document.getElementById('play-btn') as HTMLButtonElement;
const playIcon = document.getElementById('play-icon')!;
const pauseIcon = document.getElementById('pause-icon')!;
const scrubber = document.getElementById('scrubber-input') as HTMLInputElement;
const measureTicks = document.getElementById('measure-ticks')!;
const timecodeLabel = document.getElementById('timecode-label')!;
const measureLabel = document.getElementById('measure-label')!;
const speedSelect = document.getElementById('speed-select') as HTMLSelectElement;
const masterVolume = document.getElementById('master-volume') as HTMLInputElement;

const widthInput = document.getElementById('width-input') as HTMLInputElement;
const heightInput = document.getElementById('height-input') as HTMLInputElement;
const resolutionSelect = document.getElementById('resolution-select') as HTMLSelectElement;
const resolutionGroup = document.getElementById('resolution-group')!;
const codecDetectedEl = document.getElementById('codec-detected')!;
const estimateNoteEl = document.getElementById('estimate-note')!;
const partsListEl = document.getElementById('parts-list')!;
const toastEl = document.getElementById('toast')!;

const player = new AudioPlayer({
  onTimeUpdate: (timeSec) => {
    renderPreviewAt(timeSec);
    updateTransportUI(timeSec);
  },
  onEnded: () => {
    syncPlayButton();
  },
});

const exportModal = createExportModal({
  onStart: () => void runExport(),
  onAbort: () => exportAbort?.abort(),
  onResetReady: () => void openExportModal(),
});

function showToast(message: string, durationMs = 2600): void {
  toastEl.textContent = message;
  toastEl.hidden = false;
  if (toastTimer !== null) clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    toastEl.hidden = true;
  }, durationMs);
}

function formatTime(sec: number, showTenths = true): string {
  const s = Math.max(0, sec);
  const m = Math.floor(s / 60);
  const rem = s % 60;
  if (showTenths) {
    return `${String(m).padStart(2, '0')}:${rem.toFixed(1).padStart(4, '0')}`;
  }
  return `${String(m).padStart(2, '0')}:${String(Math.floor(rem)).padStart(2, '0')}`;
}

function makeEven(n: number): number {
  return Math.max(320, Math.min(3840, Math.round(n))) & ~1;
}

function computeDimensions(orient: OrientationId, base: number): [number, number] {
  switch (orient) {
    case 'landscape':
      return [makeEven((base * 16) / 9), makeEven(base)];
    case 'portrait':
      return [makeEven(base), makeEven((base * 16) / 9)];
    case 'square':
      return [makeEven(base), makeEven(base)];
    case 'classic':
      return [makeEven((base * 4) / 3), makeEven(base)];
    case 'custom':
      return [makeEven(Number(widthInput.value) || 1280), makeEven(Number(heightInput.value) || 720)];
  }
}

function getRatioLabel(): string {
  const [w, h] = [config.width, config.height];
  if (orientation === 'landscape') return '16:9';
  if (orientation === 'portrait') return '9:16';
  if (orientation === 'square') return '1:1';
  if (orientation === 'classic') return '4:3';
  const gcd = (a: number, b: number): number => (b === 0 ? a : gcd(b, a % b));
  const g = gcd(w, h);
  return `${w / g}:${h / g}`;
}

function updatePreviewBadge(): void {
  previewBadge.textContent = `${config.width} × ${config.height} · ${getRatioLabel()} · ${exportFps} fps`;
}

function updateSoundFontUI(info: SoundFontInfo): void {
  sfDot.className = 'sf-dot';
  sfLabel.textContent = info.name;
  sfCardName.textContent = info.name;
  const mb = (info.size_bytes / (1024 * 1024)).toFixed(1);
  sfCardMeta.textContent = `${info.preset_count} presets · ${mb} MB`;
  resetSf2Btn.hidden = !info.isCustom;
}

function renderPreviewAt(timeSec: number): void {
  if (!scoreMeta) return;
  try {
    bridge.renderFrameToCanvas(previewCtx, timeSec);
  } catch (err) {
    console.error('Frame render failed:', err);
  }
}

function updateTransportUI(timeSec: number): void {
  if (!scoreMeta) return;
  const dur = Math.max(0.01, bridge.getDurationSeconds());
  scrubber.value = String(Math.round((timeSec / dur) * 1000));
  timecodeLabel.textContent = `${formatTime(timeSec)} / ${formatTime(dur)}`;
  const mIdx = bridge.getMeasureAtTime(timeSec);
  const bpm = Math.round(bridge.getBpmAtTime(timeSec));
  measureLabel.textContent = `m. ${mIdx + 1}/${scoreMeta.measure_count} · ${bpm} BPM`;
}

function syncPlayButton(): void {
  const playing = player.isPlaying();
  playIcon.hidden = playing;
  pauseIcon.hidden = !playing;
  playBtn.setAttribute('aria-label', playing ? 'Pause' : 'Play');
}

function buildMeasureTicks(): void {
  measureTicks.innerHTML = '';
  if (!scoreMeta || scoreMeta.measure_count <= 1) return;
  const dur = Math.max(0.01, bridge.getDurationSeconds());
  const step = Math.max(1, Math.floor(scoreMeta.measure_count / 32));
  for (let i = 1; i < scoreMeta.measure_count; i += step) {
    const t = bridge.getMeasureStartTime(i);
    const el = document.createElement('span');
    el.className = 'measure-tick';
    el.style.left = `${(t / dur) * 100}%`;
    measureTicks.appendChild(el);
  }
}

function applyConfigAndRender(): void {
  updatePreviewBadge();
  try {
    bridge.setConfig(config);
  } catch (err) {
    console.error(err);
    return;
  }
  if (scoreMeta) {
    const dur = bridge.getDurationSeconds();
    player.setDuration(dur);
    buildMeasureTicks();
    const cur = Math.min(player.getCurrentTime(), dur);
    renderPreviewAt(cur);
    updateTransportUI(cur);
  }
  void refreshCodecSummary();
}

function scheduleAudioResynth(): void {
  if (!scoreMeta) return;
  if (synthDebounceTimer !== null) clearTimeout(synthDebounceTimer);
  synthDebounceTimer = window.setTimeout(() => {
    void resynthesizeAudio();
  }, 160);
}

async function resynthesizeAudio(): Promise<void> {
  if (!scoreMeta) return;
  bridge.cancelPendingSynthesis();
  synthBadge.hidden = false;
  synthBadge.textContent = 'Synthesizing audio…';
  try {
    const ctx = player.getAudioContext();
    const buf = await bridge.synthesizeAudioBuffer(ctx, 1.4, (pct) => {
      synthBadge.textContent = `Synthesizing audio… ${Math.round(pct * 100)}%`;
    });
    if (buf) {
      player.setBuffer(buf);
      synthBadge.hidden = true;
    }
  } catch (err) {
    console.error('Audio synthesis error:', err);
    synthBadge.hidden = true;
    showToast('Audio synthesis failed.');
  }
}

async function loadScoreBytes(bytes: Uint8Array, sourceName: string): Promise<void> {
  try {
    player.pause();
    syncPlayButton();
    const meta = bridge.loadScore(bytes);
    scoreMeta = meta;
    emptyState.hidden = true;
    previewWrap.hidden = false;

    for (const btn of [exportOpenBtn, restartBtn, prevMeasureBtn, nextMeasureBtn, playBtn, scrubber]) {
      btn.disabled = false;
    }

    player.setDuration(bridge.getDurationSeconds());
    player.seek(0);
    applyConfigAndRender();

    renderPartsList(partsListEl, meta.parts, (part, audioDirty) => {
      bridge.setPartSettings(part.index, part.visible, part.muted, part.volume, part.gm_program);
      renderPreviewAt(player.getCurrentTime());
      if (audioDirty) {
        scheduleAudioResynth();
      }
    });

    showToast(`Loaded "${meta.title}"`);
    void resynthesizeAudio();
    void refreshCodecSummary();
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    console.error(`Failed to load ${sourceName}:`, err);
    showToast(`Could not load score: ${msg}`, 4200);
  }
}

async function loadSample(filename: string): Promise<void> {
  samplesMenu.hidden = true;
  samplesBtn.setAttribute('aria-expanded', 'false');
  try {
    const res = await fetch(`./samples/${filename}`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const buf = await res.arrayBuffer();
    await loadScoreBytes(new Uint8Array(buf), filename);
  } catch (err) {
    console.error(err);
    showToast(`Failed to load sample ${filename}`);
  }
}

async function refreshCodecSummary(): Promise<void> {
  const plan = await detectCodecPlan({
    width: config.width,
    height: config.height,
    fps: exportFps,
    quality: exportQuality,
  });
  codecDetectedEl.textContent = plan.label;
  if (scoreMeta) {
    const dur = bridge.getDurationSeconds();
    const factor = exportQuality === 'standard' ? 0.08 : exportQuality === 'high' ? 0.14 : 0.22;
    const bps = Math.max(1_200_000, Math.min(28_000_000, config.width * config.height * exportFps * factor));
    const estMb = ((bps + 160_000) * (dur + 1.25)) / (8 * 1024 * 1024);
    const frames = Math.ceil((dur + 1.25) * exportFps);
    estimateNoteEl.textContent = `~${estMb.toFixed(1)} MB · ${frames}f`;
  }
}

async function openExportModal(): Promise<void> {
  if (!scoreMeta) return;
  player.pause();
  syncPlayButton();
  const plan = await detectCodecPlan({
    width: config.width,
    height: config.height,
    fps: exportFps,
    quality: exportQuality,
  });
  exportModal.openReady({
    res: `${config.width} × ${config.height}`,
    fps: `${exportFps} fps`,
    dur: formatTime(bridge.getDurationSeconds(), false),
    fmt: plan.label,
  });
}

async function runExport(): Promise<void> {
  if (!scoreMeta) return;
  exportAbort = new AbortController();
  bridge.cancelPendingSynthesis();
  try {
    const result = await exportScoreVideo(
      bridge,
      config,
      {
        width: config.width,
        height: config.height,
        fps: exportFps,
        quality: exportQuality,
      },
      scoreMeta.title,
      (p) => exportModal.showProgress(p),
      exportAbort.signal
    );
    exportModal.showDone(result);
    showToast(`Export ready (${result.filename})`);
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    if (msg === 'Export cancelled') {
      exportModal.close();
      showToast('Export cancelled');
    } else {
      console.error(err);
      exportModal.showError(msg);
    }
  } finally {
    exportAbort = null;
    renderPreviewAt(player.getCurrentTime());
  }
}

function wireEvents(): void {
  // File pickers
  document.getElementById('open-score-btn')?.addEventListener('click', () => scoreFileInput.click());
  document.getElementById('empty-open-btn')?.addEventListener('click', () => scoreFileInput.click());
  scoreFileInput.addEventListener('change', async () => {
    const file = scoreFileInput.files?.[0];
    if (!file) return;
    await loadScoreBytes(new Uint8Array(await file.arrayBuffer()), file.name);
    scoreFileInput.value = '';
  });

  const triggerSf2 = () => sf2FileInput.click();
  document.getElementById('sf-status-btn')?.addEventListener('click', triggerSf2);
  document.getElementById('empty-sf2-btn')?.addEventListener('click', triggerSf2);
  document.getElementById('upload-sf2-btn')?.addEventListener('click', triggerSf2);

  sf2FileInput.addEventListener('change', async () => {
    const file = sf2FileInput.files?.[0];
    if (!file) return;
    try {
      const info = bridge.loadSoundFont(new Uint8Array(await file.arrayBuffer()), true);
      updateSoundFontUI(info);
      showToast(`Loaded SoundFont "${info.name}"`);
      scheduleAudioResynth();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showToast(`Invalid SoundFont: ${msg}`, 4000);
    }
    sf2FileInput.value = '';
  });

  resetSf2Btn.addEventListener('click', async () => {
    sfDot.className = 'sf-dot loading';
    sfLabel.textContent = 'Reloading…';
    try {
      const info = await bridge.loadDefaultSoundFont();
      updateSoundFontUI(info);
      showToast('Restored bundled TimGM6mb SoundFont');
      scheduleAudioResynth();
    } catch (err) {
      console.error(err);
      sfDot.className = 'sf-dot error';
      sfLabel.textContent = 'Fallback synth';
    }
  });

  // Samples dropdown & quick-start cards
  samplesBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    const opening = samplesMenu.hidden;
    samplesMenu.hidden = !opening;
    samplesBtn.setAttribute('aria-expanded', String(opening));
  });
  document.addEventListener('click', () => {
    samplesMenu.hidden = true;
    samplesBtn.setAttribute('aria-expanded', 'false');
  });
  document.querySelectorAll<HTMLElement>('[data-sample]').forEach((el) => {
    el.addEventListener('click', () => {
      const name = el.dataset.sample;
      if (name) void loadSample(name);
    });
  });

  // Drag & Drop (Video tab only)
  let dragDepth = 0;
  window.addEventListener('dragenter', (e) => {
    if (activeMode !== 'video') return;
    e.preventDefault();
    dragDepth += 1;
    dropOverlay.hidden = false;
  });
  window.addEventListener('dragover', (e) => {
    if (activeMode !== 'video') return;
    e.preventDefault();
  });
  window.addEventListener('dragleave', () => {
    if (activeMode !== 'video') return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) dropOverlay.hidden = true;
  });
  window.addEventListener('drop', async (e) => {
    if (activeMode !== 'video') return;
    e.preventDefault();
    dragDepth = 0;
    dropOverlay.hidden = true;
    const file = e.dataTransfer?.files?.[0];
    if (!file) return;
    const lower = file.name.toLowerCase();
    if (lower.endsWith('.sf2')) {
      try {
        const info = bridge.loadSoundFont(new Uint8Array(await file.arrayBuffer()), true);
        updateSoundFontUI(info);
        showToast(`Loaded SoundFont "${info.name}"`);
        scheduleAudioResynth();
      } catch {
        showToast('Invalid .sf2 file');
      }
    } else {
      await loadScoreBytes(new Uint8Array(await file.arrayBuffer()), file.name);
    }
  });

  // Transport controls
  playBtn.addEventListener('click', async () => {
    if (player.isPlaying()) {
      player.pause();
    } else {
      await player.play();
    }
    syncPlayButton();
  });
  restartBtn.addEventListener('click', () => player.seek(0));
  prevMeasureBtn.addEventListener('click', () => {
    const cur = bridge.getMeasureAtTime(player.getCurrentTime());
    player.seek(bridge.getMeasureStartTime(Math.max(0, cur - 1)));
  });
  nextMeasureBtn.addEventListener('click', () => {
    if (!scoreMeta) return;
    const cur = bridge.getMeasureAtTime(player.getCurrentTime());
    player.seek(bridge.getMeasureStartTime(Math.min(scoreMeta.measure_count - 1, cur + 1)));
  });
  scrubber.addEventListener('input', () => {
    const frac = Number(scrubber.value) / 1000;
    player.seek(frac * bridge.getDurationSeconds());
  });
  speedSelect.addEventListener('change', () => {
    const prevDur = bridge.getDurationSeconds();
    const frac = prevDur > 0 ? player.getCurrentTime() / prevDur : 0;
    config.tempo_multiplier = Number(speedSelect.value) || 1.0;
    applyConfigAndRender();
    player.seek(frac * bridge.getDurationSeconds());
    scheduleAudioResynth();
  });
  masterVolume.addEventListener('input', () => {
    player.setVolume(Number(masterVolume.value));
  });

  // Keyboard shortcuts (Video tab only)
  window.addEventListener('keydown', async (e) => {
    if (activeMode !== 'video') return;
    if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement || e.target instanceof HTMLTextAreaElement) return;
    if (!scoreMeta) return;
    if (e.code === 'Space') {
      e.preventDefault();
      if (player.isPlaying()) player.pause();
      else await player.play();
      syncPlayButton();
    } else if (e.code === 'ArrowLeft') {
      const cur = bridge.getMeasureAtTime(player.getCurrentTime());
      player.seek(bridge.getMeasureStartTime(Math.max(0, cur - 1)));
    } else if (e.code === 'ArrowRight') {
      const cur = bridge.getMeasureAtTime(player.getCurrentTime());
      player.seek(bridge.getMeasureStartTime(Math.min(scoreMeta.measure_count - 1, cur + 1)));
    }
  });

  // Top-level Mode Tabs (Video | Convert | Mix) — completely isolated workspaces
  const videoWorkspace = document.getElementById('workspace-video')!;
  const convertWorkspace = document.getElementById('workspace-convert')!;
  const mixWorkspace = document.getElementById('workspace-mix')!;
  const videoOnlyEls = Array.from(document.querySelectorAll<HTMLElement>('[data-video-only]'));

  let convertTab: ConvertTabController | null = null;
  let convertTabLoading: Promise<void> | null = null;
  let mixTab: MixTabController | null = null;
  let mixTabLoading: Promise<void> | null = null;
  const switchMode = (mode: 'video' | 'convert' | 'mix') => {
    activeMode = mode;
    const isVideo = mode === 'video';
    const isConvert = mode === 'convert';
    const isMix = mode === 'mix';
    videoWorkspace.hidden = !isVideo;
    convertWorkspace.hidden = !isConvert;
    mixWorkspace.hidden = !isMix;
    for (const el of videoOnlyEls) {
      el.hidden = !isVideo;
    }
    document.querySelectorAll<HTMLButtonElement>('.mode-tab').forEach((btn) => {
      const on = btn.dataset.mode === mode;
      btn.classList.toggle('active', on);
      btn.setAttribute('aria-selected', String(on));
    });
    if (!isVideo && player.isPlaying()) {
      player.pause();
      syncPlayButton();
    }
    convertTab?.setActive(isConvert);
    mixTab?.setActive(isMix);

    if (isConvert && !convertTab && !convertTabLoading) {
      convertTabLoading = import('./ui/convertTab')
        .then(({ createConvertTab }) => {
          convertTab = createConvertTab({
            showToast,
            onSendToVideo: (msczBytes, filename) => {
              switchMode('video');
              void loadScoreBytes(msczBytes, filename);
            },
          });
          convertTab.setActive(activeMode === 'convert');
        })
        .catch((err) => {
          console.error('Convert tab failed to load:', err);
          showToast('Convert module error', 4000);
        })
        .finally(() => {
          convertTabLoading = null;
        });
    }
    if (isMix && !mixTab && !mixTabLoading) {
      mixTabLoading = import('./ui/mixTab')
        .then(({ createMixTab }) => {
          mixTab = createMixTab({ showToast });
          mixTab.setActive(activeMode === 'mix');
        })
        .catch((err) => {
          console.error('Mix tab failed to load:', err);
          showToast('Mix module error', 4000);
        })
        .finally(() => {
          mixTabLoading = null;
        });
    }
  };

  document.querySelectorAll<HTMLButtonElement>('.mode-tab').forEach((btn) => {
    btn.addEventListener('click', () => {
      const raw = btn.dataset.mode;
      const mode: 'video' | 'convert' | 'mix' = raw === 'convert' ? 'convert' : raw === 'mix' ? 'mix' : 'video';
      switchMode(mode);
    });
  });

  // Inspector tabs
  document.querySelectorAll<HTMLButtonElement>('.tab').forEach((tab) => {
    tab.addEventListener('click', () => {
      const target = tab.dataset.tab!;
      document.querySelectorAll<HTMLButtonElement>('.tab').forEach((t) => {
        const active = t === tab;
        t.classList.toggle('active', active);
        t.setAttribute('aria-selected', String(active));
      });
      document.querySelectorAll<HTMLElement>('.tab-panel').forEach((p) => {
        const show = p.id === `panel-${target}`;
        p.hidden = !show;
        p.classList.toggle('active', show);
      });
    });
  });

  // Video settings
  document.querySelectorAll<HTMLButtonElement>('[data-orientation]').forEach((btn) => {
    btn.addEventListener('click', () => {
      orientation = btn.dataset.orientation as OrientationId;
      document.querySelectorAll('[data-orientation]').forEach((b) => b.classList.toggle('active', b === btn));
      resolutionGroup.hidden = orientation === 'custom';
      const [w, h] = computeDimensions(orientation, resolutionBase);
      config.width = w;
      config.height = h;
      widthInput.value = String(w);
      heightInput.value = String(h);
      applyConfigAndRender();
    });
  });

  resolutionSelect.addEventListener('change', () => {
    resolutionBase = Number(resolutionSelect.value) || 720;
    const [w, h] = computeDimensions(orientation, resolutionBase);
    config.width = w;
    config.height = h;
    widthInput.value = String(w);
    heightInput.value = String(h);
    applyConfigAndRender();
  });

  const onCustomDimChange = () => {
    orientation = 'custom';
    document.querySelectorAll('[data-orientation]').forEach((b) =>
      b.classList.toggle('active', (b as HTMLElement).dataset.orientation === 'custom')
    );
    resolutionGroup.hidden = true;
    config.width = makeEven(Number(widthInput.value) || 1280);
    config.height = makeEven(Number(heightInput.value) || 720);
    widthInput.value = String(config.width);
    heightInput.value = String(config.height);
    applyConfigAndRender();
  };
  widthInput.addEventListener('change', onCustomDimChange);
  heightInput.addEventListener('change', onCustomDimChange);

  document.querySelectorAll<HTMLButtonElement>('[data-fps]').forEach((btn) => {
    btn.addEventListener('click', () => {
      exportFps = Number(btn.dataset.fps) || 30;
      document.querySelectorAll('[data-fps]').forEach((b) => b.classList.toggle('active', b === btn));
      updatePreviewBadge();
      void refreshCodecSummary();
    });
  });

  document.querySelectorAll<HTMLButtonElement>('[data-quality]').forEach((btn) => {
    btn.addEventListener('click', () => {
      exportQuality = btn.dataset.quality as QualityId;
      document.querySelectorAll('[data-quality]').forEach((b) => b.classList.toggle('active', b === btn));
      void refreshCodecSummary();
    });
  });

  // Score settings
  const measuresGroup = document.getElementById('measures-per-screen-group')!;
  const spacingGroup = document.getElementById('measure-spacing-group')!;
  const playheadGroup = document.getElementById('playhead-ratio-group')!;

  const syncDisplayModeControls = () => {
    const isPage = config.display_mode === 'Page';
    measuresGroup.hidden = !isPage;
    spacingGroup.hidden = isPage;
    playheadGroup.hidden = isPage;
  };
  syncDisplayModeControls();

  document.querySelectorAll<HTMLButtonElement>('[data-display-mode]').forEach((btn) => {
    btn.addEventListener('click', () => {
      config.display_mode = btn.dataset.displayMode as 'Page' | 'Scroll';
      document.querySelectorAll('[data-display-mode]').forEach((b) => b.classList.toggle('active', b === btn));
      syncDisplayModeControls();
      applyConfigAndRender();
    });
  });

  document.querySelectorAll<HTMLButtonElement>('[data-theme]').forEach((btn) => {
    btn.addEventListener('click', () => {
      config.theme = btn.dataset.theme as ThemeId;
      document.querySelectorAll('[data-theme]').forEach((b) => b.classList.toggle('active', b === btn));
      applyConfigAndRender();
    });
  });

  const bindSlider = (
    inputId: string,
    valId: string,
    apply: (v: number) => void,
    format: (v: number) => string
  ) => {
    const input = document.getElementById(inputId) as HTMLInputElement;
    const label = document.getElementById(valId)!;
    input.addEventListener('input', () => {
      const v = Number(input.value);
      label.textContent = format(v);
      apply(v);
      applyConfigAndRender();
    });
  };
  bindSlider('measures-per-screen-input', 'measures-per-screen-val', (v) => (config.measures_per_screen = Math.round(v)), (v) => String(Math.round(v)));
  bindSlider('staff-scale-input', 'staff-scale-val', (v) => (config.staff_scale = v), (v) => `${Math.round(v * 100)}%`);
  bindSlider('measure-spacing-input', 'measure-spacing-val', (v) => (config.measure_spacing = v), (v) => `${Math.round(v * 100)}%`);
  bindSlider('playhead-ratio-input', 'playhead-ratio-val', (v) => (config.playhead_ratio = v), (v) => `${Math.round(v * 100)}%`);

  const bindToggle = (id: string, apply: (checked: boolean) => void) => {
    const el = document.getElementById(id) as HTMLInputElement;
    el.addEventListener('change', () => {
      apply(el.checked);
      applyConfigAndRender();
    });
  };
  bindToggle('toggle-header', (c) => (config.show_header = c));
  bindToggle('toggle-part-names', (c) => (config.show_part_names = c));
  bindToggle('toggle-measure-numbers', (c) => (config.show_measure_numbers = c));
  bindToggle('toggle-highlight', (c) => (config.show_active_highlight = c));
  bindToggle('toggle-progress', (c) => (config.show_progress_bar = c));
  bindToggle('toggle-dynamics', (c) => (config.show_dynamics = c));
  bindToggle('toggle-clef-divider', (c) => (config.show_clef_divider = c));

  const expressiveToggle = document.getElementById('toggle-expressive') as HTMLInputElement;
  expressiveToggle.addEventListener('change', () => {
    config.expressive_audio = expressiveToggle.checked;
    applyConfigAndRender();
    scheduleAudioResynth();
  });

  const reverbInput = document.getElementById('reverb-input') as HTMLInputElement;
  const reverbVal = document.getElementById('reverb-val')!;
  reverbInput.addEventListener('input', () => {
    const v = Number(reverbInput.value);
    config.reverb_amount = v;
    reverbVal.textContent = `${Math.round(v * 100)}%`;
    applyConfigAndRender();
    scheduleAudioResynth();
  });

  exportOpenBtn.addEventListener('click', () => void openExportModal());
}

async function bootstrap(): Promise<void> {
  wireEvents();
  try {
    await bridge.init();
    bridge.setConfig(config);
  } catch (err) {
    console.error('Initialization failed:', err);
    showToast('Init error', 5000);
    return;
  }

  void refreshCodecSummary();

  // Load bundled General MIDI SoundFont automatically
  try {
    const info = await bridge.loadDefaultSoundFont();
    updateSoundFontUI(info);
    if (scoreMeta) {
      scheduleAudioResynth();
    }
  } catch (err) {
    console.warn('Default SoundFont unavailable, using built-in synth:', err);
    sfDot.className = 'sf-dot error';
    sfLabel.textContent = 'Synth';
    sfCardName.textContent = 'Built-in synth';
    sfCardMeta.textContent = '—';
  }
}

void bootstrap();
