import * as pdfjsLib from 'pdfjs-dist';
import pdfWorkerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url';
import { createRecognizer, staffInPage, type Progress, type Recognizer } from 'homr-web';

import { AudioPlayer } from '../audioPlayer';
import { EngineBridge } from '../engine';
import {
  DEFAULT_CONFIG,
  GM_INSTRUMENTS,
  type ClefType,
  type DurationType,
  type EditableEvent,
  type EditableScore,
  type EditorLayoutEvent,
  type EditorLayoutMap,
  type OmrOverlayBox,
  type RenderConfig,
} from '../types/models';

pdfjsLib.GlobalWorkerOptions.workerSrc = pdfWorkerUrl;

// CORS-enabled mirror of homr-web@0.6.3 ONNX checkpoints (CC BY-SA 4.0) and onnxruntime-web WASM
const HOMR_MODEL_BASE_URL = 'https://huggingface.co/lemonC-C/chandi-omr-models/resolve/main';
const ORT_WASM_PATHS = 'https://cdn.jsdelivr.net/npm/onnxruntime-web@1.30.0/dist/';

interface Selection {
  staffIndex: number;
  measureIndex: number;
  eventIndex: number;
  noteIndex: number;
}

const KEY_LABELS: Array<[number, string]> = [
  [-7, '7♭ (C♭)'],
  [-6, '6♭ (G♭)'],
  [-5, '5♭ (D♭)'],
  [-4, '4♭ (A♭)'],
  [-3, '3♭ (E♭)'],
  [-2, '2♭ (B♭)'],
  [-1, '1♭ (F)'],
  [0, '0 (C)'],
  [1, '1♯ (G)'],
  [2, '2♯ (D)'],
  [3, '3♯ (A)'],
  [4, '4♯ (E)'],
  [5, '5♯ (B)'],
  [6, '6♯ (F♯)'],
  [7, '7♯ (C♯)'],
];

const DUR_ORDER: DurationType[] = ['Whole', 'Half', 'Quarter', 'Eighth', 'Sixteenth'];

function diatonicToMidi(diatonicPos: number, keySig: number): number {
  const oct = Math.floor(diatonicPos / 7);
  const step = ((diatonicPos % 7) + 7) % 7;
  const semi = [0, 2, 4, 5, 7, 9, 11][step];
  const sharpOrder = [3, 0, 4, 1, 5, 2, 6];
  const flatOrder = [6, 2, 5, 1, 4, 0, 3];
  let acc = 0;
  if (keySig > 0 && sharpOrder.slice(0, Math.min(7, keySig)).includes(step)) acc = 1;
  if (keySig < 0 && flatOrder.slice(0, Math.min(7, -keySig)).includes(step)) acc = -1;
  return Math.max(24, Math.min(108, (oct + 1) * 12 + semi + acc));
}

function midiToDiatonic(midi: number): number {
  const oct = Math.floor(midi / 12) - 1;
  const pc = midi % 12;
  const steps = [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6];
  return oct * 7 + steps[pc];
}

function createBlankScore(): EditableScore {
  const makeMeasure = () => ({
    events: [
      { is_rest: false, duration_type: 'Quarter' as DurationType, dots: 0, notes: [{ midi_pitch: 60 }] },
      { is_rest: false, duration_type: 'Quarter' as DurationType, dots: 0, notes: [{ midi_pitch: 64 }] },
      { is_rest: false, duration_type: 'Quarter' as DurationType, dots: 0, notes: [{ midi_pitch: 67 }] },
      { is_rest: false, duration_type: 'Quarter' as DurationType, dots: 0, notes: [{ midi_pitch: 72 }] },
    ],
  });
  return {
    title: 'Untitled Score',
    subtitle: '',
    composer: '',
    bpm: 100,
    key_sig: 0,
    time_sig_num: 4,
    time_sig_den: 4,
    parts: [{ name: 'Piano', short_name: 'Pno.', gm_program: 0, is_percussion: false }],
    staves: [
      {
        part_index: 0,
        clef: 'Treble',
        measures: [makeMeasure(), { events: [{ is_rest: true, duration_type: 'Whole', dots: 0, is_measure_rest: true, notes: [] }] }, { events: [{ is_rest: true, duration_type: 'Whole', dots: 0, is_measure_rest: true, notes: [] }] }, { events: [{ is_rest: true, duration_type: 'Whole', dots: 0, is_measure_rest: true, notes: [] }] }],
      },
    ],
  };
}

function downloadBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function sanitizeFilename(name: string): string {
  return (
    name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '') || 'converted-score'
  );
}

export interface ConvertTabController {
  setActive: (active: boolean) => void;
  stopAudio: () => void;
}

export function createConvertTab(opts: {
  showToast: (msg: string, ms?: number) => void;
  onSendToVideo: (msczBytes: Uint8Array, filename: string) => void;
}): ConvertTabController {
  // Completely isolated WASM engine & audio player (zero shared state with Video tab!)
  const bridge = new EngineBridge();
  let bridgeReady = false;
  let sfLoaded = false;
  let isActive = false;

  const editorConfig: RenderConfig = {
    ...DEFAULT_CONFIG,
    width: 1280,
    height: 540,
    theme: 'ConcertIvory',
    display_mode: 'Page',
    measures_per_screen: 4,
    show_header: false,
    show_part_names: true,
    show_measure_numbers: true,
    show_active_highlight: true,
    show_progress_bar: false,
    show_dynamics: true,
    show_clef_divider: false,
  };

  let editableScore: EditableScore | null = null;
  let undoStack: string[] = [];
  let redoStack: string[] = [];
  let selection: Selection | null = null;
  let currentPage = 0;
  let activeDuration: DurationType = 'Quarter';
  let layoutMap: EditorLayoutMap | null = null;

  // Source image / PDF state
  let pdfDoc: pdfjsLib.PDFDocumentProxy | null = null;
  let pdfPageNum = 1;
  let pdfPageCount = 0;
  const skippedPdfPages = new Set<number>();
  let sourceImageCanvas: HTMLCanvasElement | null = null;
  let sourceFilename = 'converted-score';
  let overlays: OmrOverlayBox[] = [];
  let showOverlay = true;
  let scanThreshold = 0.5;
  let scanDeskew = true;
  let scanEngine: 'ml' | 'fast' = 'ml';
  let mlRecognizer: Recognizer | null = null;
  let mlAbort: AbortController | null = null;
  let playTimeSec = 0;

  // DOM refs
  const workspace = document.getElementById('workspace-convert')!;
  const fileInput = document.getElementById('conv-file-input') as HTMLInputElement;
  const openBtn = document.getElementById('conv-open-btn') as HTMLButtonElement;
  const blankBtn = document.getElementById('conv-blank-btn') as HTMLButtonElement;
  const rescanBtn = document.getElementById('conv-rescan-btn') as HTMLButtonElement;
  const scanAllBtn = document.getElementById('conv-scan-all-btn') as HTMLButtonElement;
  const engineMlBtn = document.getElementById('conv-engine-ml') as HTMLButtonElement;
  const engineFastBtn = document.getElementById('conv-engine-fast') as HTMLButtonElement;
  const fastOnlyEls = Array.from(document.querySelectorAll<HTMLElement>('#workspace-convert [data-fast-only]'));

  const pdfNav = document.getElementById('conv-pdf-nav')!;
  const pdfPrevBtn = document.getElementById('conv-pdf-prev') as HTMLButtonElement;
  const pdfNextBtn = document.getElementById('conv-pdf-next') as HTMLButtonElement;
  const pdfPageLabel = document.getElementById('conv-pdf-page')!;

  const thresholdInput = document.getElementById('conv-threshold') as HTMLInputElement;
  const thresholdVal = document.getElementById('conv-threshold-val')!;
  const deskewToggle = document.getElementById('conv-deskew') as HTMLInputElement;
  const overlayToggle = document.getElementById('conv-overlay') as HTMLInputElement;

  const statsEl = document.getElementById('conv-stats')!;
  const sourcePane = document.getElementById('conv-source-pane')!;
  const sourceEmpty = document.getElementById('conv-source-empty')!;
  const sourceWrap = document.getElementById('conv-source-wrap')!;
  const sourceCanvas = document.getElementById('conv-source-canvas') as HTMLCanvasElement;
  const sourceCtx = sourceCanvas.getContext('2d')!;
  const sourceDropBtn = document.getElementById('conv-source-open-btn')!;
  const scanningOverlay = document.getElementById('conv-scanning')!;
  const scanLabelEl = document.getElementById('conv-scan-label')!;
  const scanCancelBtn = document.getElementById('conv-scan-cancel') as HTMLButtonElement;

  const editorEmpty = document.getElementById('conv-editor-empty')!;
  const editorWrap = document.getElementById('conv-editor-wrap')!;
  const scoreCanvas = document.getElementById('conv-score-canvas') as HTMLCanvasElement;
  const scoreCtx = scoreCanvas.getContext('2d')!;
  const scoreSvg = document.getElementById('conv-score-overlay') as unknown as SVGSVGElement;

  const metaTitle = document.getElementById('conv-title') as HTMLInputElement;
  const metaComposer = document.getElementById('conv-composer') as HTMLInputElement;
  const metaBpm = document.getElementById('conv-bpm') as HTMLInputElement;
  const metaKey = document.getElementById('conv-key') as HTMLSelectElement;
  const metaTime = document.getElementById('conv-time') as HTMLSelectElement;
  const metaClef = document.getElementById('conv-clef') as HTMLSelectElement;
  const metaInst = document.getElementById('conv-inst') as HTMLSelectElement;

  const playBtn = document.getElementById('conv-play-btn') as HTMLButtonElement;
  const undoBtn = document.getElementById('conv-undo-btn') as HTMLButtonElement;
  const redoBtn = document.getElementById('conv-redo-btn') as HTMLButtonElement;
  const pagePrevBtn = document.getElementById('conv-page-prev') as HTMLButtonElement;
  const pageNextBtn = document.getElementById('conv-page-next') as HTMLButtonElement;
  const pageLabel = document.getElementById('conv-page-label')!;

  const pitchUpBtn = document.getElementById('conv-pitch-up') as HTMLButtonElement;
  const pitchDownBtn = document.getElementById('conv-pitch-down') as HTMLButtonElement;
  const dotBtn = document.getElementById('conv-dot-btn') as HTMLButtonElement;
  const restToggleBtn = document.getElementById('conv-rest-toggle') as HTMLButtonElement;
  const addNoteBtn = document.getElementById('conv-add-note') as HTMLButtonElement;
  const addRestBtn = document.getElementById('conv-add-rest') as HTMLButtonElement;
  const delBtn = document.getElementById('conv-del-btn') as HTMLButtonElement;
  const addMeasureBtn = document.getElementById('conv-add-measure') as HTMLButtonElement;
  const delMeasureBtn = document.getElementById('conv-del-measure') as HTMLButtonElement;

  const xmlToggleBtn = document.getElementById('conv-xml-btn') as HTMLButtonElement;
  const xmlDrawer = document.getElementById('conv-xml-drawer')!;
  const xmlArea = document.getElementById('conv-xml-area') as HTMLTextAreaElement;
  const xmlApplyBtn = document.getElementById('conv-xml-apply') as HTMLButtonElement;

  const dlMsczBtn = document.getElementById('conv-dl-mscz') as HTMLButtonElement;
  const dlMscxBtn = document.getElementById('conv-dl-mscx') as HTMLButtonElement;
  const sendVideoBtn = document.getElementById('conv-send-video') as HTMLButtonElement;

  // Populate Key & GM Instrument selects
  for (const [val, label] of KEY_LABELS) {
    const o = document.createElement('option');
    o.value = String(val);
    o.textContent = label;
    metaKey.appendChild(o);
  }
  metaKey.value = '0';
  GM_INSTRUMENTS.forEach((name, idx) => {
    const o = document.createElement('option');
    o.value = String(idx);
    o.textContent = `${String(idx + 1).padStart(3, '0')} · ${name}`;
    metaInst.appendChild(o);
  });

  const player = new AudioPlayer({
    onTimeUpdate: (t) => {
      playTimeSec = t;
      renderScoreCanvas();
    },
    onEnded: () => {
      playBtn.textContent = 'Play';
      playTimeSec = bridgeReady && editableScore ? bridge.getMeasureStartTime(currentPage * editorConfig.measures_per_screen) : 0;
      renderScoreCanvas();
    },
  });

  async function ensureBridge(): Promise<void> {
    if (!bridgeReady) {
      await bridge.init();
      bridge.setConfig(editorConfig);
      bridgeReady = true;
    }
  }

  async function ensureSoundFont(): Promise<void> {
    if (sfLoaded) return;
    try {
      await bridge.loadDefaultSoundFont();
      sfLoaded = true;
    } catch {
      // Fallback synth still plays audition audio
    }
  }

  function pushUndo(): void {
    if (!editableScore) return;
    undoStack.push(JSON.stringify(editableScore));
    if (undoStack.length > 50) undoStack.shift();
    redoStack = [];
    syncActionButtons();
  }

  function syncActionButtons(): void {
    const hasScore = editableScore !== null;
    playBtn.disabled = !hasScore;
    undoBtn.disabled = undoStack.length === 0;
    redoBtn.disabled = redoStack.length === 0;
    dlMsczBtn.disabled = !hasScore;
    dlMscxBtn.disabled = !hasScore;
    sendVideoBtn.disabled = !hasScore;
    xmlToggleBtn.disabled = !hasScore;
    rescanBtn.disabled = !sourceImageCanvas;
    scanAllBtn.hidden = !(pdfDoc && pdfPageCount > 1);
    pdfNav.hidden = !(pdfDoc && pdfPageCount > 1);

    const hasSel = selection !== null;
    pitchUpBtn.disabled = !hasSel;
    pitchDownBtn.disabled = !hasSel;
    dotBtn.disabled = !hasSel;
    restToggleBtn.disabled = !hasSel;
    delBtn.disabled = !hasSel;
    document.querySelectorAll<HTMLButtonElement>('[data-conv-acc]').forEach((b) => {
      b.disabled = !hasSel;
    });
    addNoteBtn.disabled = !hasScore;
    addRestBtn.disabled = !hasScore;
    addMeasureBtn.disabled = !hasScore;
    delMeasureBtn.disabled = !hasScore;
  }

  function syncMetaInputs(): void {
    if (!editableScore) return;
    metaTitle.value = editableScore.title;
    metaComposer.value = editableScore.composer;
    metaBpm.value = String(Math.round(editableScore.bpm));
    metaKey.value = String(editableScore.key_sig);
    metaTime.value = `${editableScore.time_sig_num}/${editableScore.time_sig_den}`;
    if (editableScore.staves.length > 0) {
      const si = selection?.staffIndex ?? 0;
      const st = editableScore.staves[si] ?? editableScore.staves[0];
      metaClef.value = st.clef;
      const part = editableScore.parts[st.part_index] ?? editableScore.parts[0];
      if (part) metaInst.value = String(part.gm_program);
    }
  }

  function syncToolStates(): void {
    document.querySelectorAll<HTMLButtonElement>('[data-conv-dur]').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.convDur === activeDuration);
    });
    const ev = getSelectedEvent();
    if (ev) {
      dotBtn.classList.toggle('active', ev.dots > 0);
      restToggleBtn.classList.toggle('active', ev.is_rest);
      const selNote = !ev.is_rest ? ev.notes[selection?.noteIndex ?? 0] : null;
      document.querySelectorAll<HTMLButtonElement>('[data-conv-acc]').forEach((btn) => {
        const val = btn.dataset.convAcc;
        const target = val === 'none' ? null : Number(val);
        btn.classList.toggle('active', selNote ? (selNote.explicit_accidental ?? null) === target : false);
      });
    } else {
      dotBtn.classList.remove('active');
      restToggleBtn.classList.remove('active');
      document.querySelectorAll<HTMLButtonElement>('[data-conv-acc]').forEach((b) => b.classList.remove('active'));
    }
  }

  function getSelectedEvent(): EditableEvent | null {
    if (!editableScore || !selection) return null;
    return editableScore.staves[selection.staffIndex]?.measures[selection.measureIndex]?.events[selection.eventIndex] ?? null;
  }

  function applyScoreToEngine(keepPage = true): void {
    if (!editableScore || !bridgeReady) return;
    // Dynamically adjust canvas height for grand staff / multi-staff scores
    const staffCount = Math.max(1, editableScore.staves.length);
    const idealH = staffCount === 1 ? 380 : Math.min(820, 220 + staffCount * 160);
    if (editorConfig.height !== idealH) {
      editorConfig.height = idealH;
      bridge.setConfig(editorConfig);
    }
    bridge.loadEditableScore(editableScore);
    const pageCount = Math.max(1, bridge.getPageCount());
    if (!keepPage || currentPage >= pageCount) {
      currentPage = Math.max(0, Math.min(currentPage, pageCount - 1));
    }
    playTimeSec = bridge.getMeasureStartTime(currentPage * editorConfig.measures_per_screen);
    pageLabel.textContent = `${currentPage + 1} / ${pageCount}`;
    pagePrevBtn.disabled = currentPage <= 0;
    pageNextBtn.disabled = currentPage >= pageCount - 1;

    editorEmpty.hidden = true;
    editorWrap.hidden = false;
    syncMetaInputs();
    syncToolStates();
    syncActionButtons();
    renderScoreCanvas();
    if (!xmlDrawer.hidden) {
      xmlArea.value = bridge.exportMscx();
    }
  }

  function renderScoreCanvas(): void {
    if (!bridgeReady || !editableScore) return;
    bridge.renderFrameToCanvas(scoreCtx, playTimeSec);
    layoutMap = bridge.getEditorLayoutMap(playTimeSec);
    renderSelectionOverlay();
  }

  function renderSelectionOverlay(): void {
    if (!layoutMap) return;
    const { width, height, staff_space: sp, events } = layoutMap;
    scoreSvg.setAttribute('viewBox', `0 0 ${width} ${height}`);
    while (scoreSvg.firstChild) scoreSvg.removeChild(scoreSvg.firstChild);

    if (!selection) return;
    const hit = events.find(
      (e) =>
        e.staff_index === selection!.staffIndex &&
        e.measure_index === selection!.measureIndex &&
        e.event_index === selection!.eventIndex &&
        (e.is_rest || e.note_index === selection!.noteIndex)
    );
    if (!hit) return;

    const svgNS = 'http://www.w3.org/2000/svg';
    const ring = document.createElementNS(svgNS, 'ellipse');
    ring.setAttribute('cx', String(hit.x));
    ring.setAttribute('cy', String(hit.y));
    ring.setAttribute('rx', String(Math.max(10, sp * 1.15)));
    ring.setAttribute('ry', String(Math.max(9, sp * 0.95)));
    ring.setAttribute('fill', 'rgba(47, 129, 247, 0.22)');
    ring.setAttribute('stroke', '#2f81f7');
    ring.setAttribute('stroke-width', '2.5');
    scoreSvg.appendChild(ring);
  }

  function renderSourcePreview(): void {
    if (!sourceImageCanvas) {
      sourceEmpty.hidden = false;
      sourceWrap.hidden = true;
      return;
    }
    sourceEmpty.hidden = true;
    sourceWrap.hidden = false;

    const w = sourceImageCanvas.width;
    const h = sourceImageCanvas.height;
    sourceCanvas.width = w;
    sourceCanvas.height = h;
    sourceCtx.drawImage(sourceImageCanvas, 0, 0);

    if (!showOverlay || overlays.length === 0) return;

    for (const box of overlays) {
      const bx = box.x * w;
      const by = box.y * h;
      const bw = box.w * w;
      const bh = box.h * h;
      if (box.kind === 'staff') {
        sourceCtx.fillStyle = 'rgba(47, 129, 247, 0.08)';
        sourceCtx.fillRect(bx, by, bw, bh);
        sourceCtx.strokeStyle = 'rgba(47, 129, 247, 0.55)';
        sourceCtx.lineWidth = Math.max(1, w / 900);
        sourceCtx.strokeRect(bx, by, bw, bh);
      } else if (box.kind === 'barline') {
        sourceCtx.strokeStyle = 'rgba(234, 179, 8, 0.85)';
        sourceCtx.lineWidth = Math.max(1.5, w / 700);
        sourceCtx.beginPath();
        sourceCtx.moveTo(bx + bw * 0.5, by);
        sourceCtx.lineTo(bx + bw * 0.5, by + bh);
        sourceCtx.stroke();
      } else if (box.kind === 'note') {
        sourceCtx.strokeStyle = 'rgba(34, 197, 94, 0.9)';
        sourceCtx.lineWidth = Math.max(1.5, w / 750);
        sourceCtx.strokeRect(bx - 1, by - 1, bw + 2, bh + 2);
      } else if (box.kind === 'rest') {
        sourceCtx.strokeStyle = 'rgba(168, 85, 247, 0.9)';
        sourceCtx.lineWidth = Math.max(1.5, w / 750);
        sourceCtx.strokeRect(bx - 1, by - 1, bw + 2, bh + 2);
      }
    }
  }

  async function renderPdfCanvasForPage(pageNum: number, targetW: number): Promise<HTMLCanvasElement> {
    const page = await pdfDoc!.getPage(pageNum);
    const baseVp = page.getViewport({ scale: 1 });
    const scale = Math.max(1.2, Math.min(2.6, targetW / baseVp.width));
    const vp = page.getViewport({ scale });
    const c = document.createElement('canvas');
    c.width = Math.round(vp.width);
    c.height = Math.round(vp.height);
    const cctx = c.getContext('2d')!;
    cctx.fillStyle = '#ffffff';
    cctx.fillRect(0, 0, c.width, c.height);
    await page.render({ canvas: c, canvasContext: cctx, viewport: vp }).promise;
    return c;
  }

  function updatePdfNavControls(): void {
    pdfPageLabel.textContent = `${pdfPageNum} / ${pdfPageCount}`;
    pdfPrevBtn.disabled = pdfPageNum <= 1;
    pdfNextBtn.disabled = pdfPageNum >= pdfPageCount;
  }

  function formatMlProgress(p: Progress, prefix = ''): string {
    const pct = p.total > 0 ? Math.round((p.done / p.total) * 100) : 0;
    let msg: string;
    switch (p.stage) {
      case 'models':
        msg = `Model ${pct}%`;
        break;
      case 'segment':
        msg = `Segment ${p.done}/${p.total}`;
        break;
      case 'detect':
        msg = `Detect ${p.done}/${p.total}`;
        break;
      case 'dewarp':
        msg = `Dewarp ${p.done}/${p.total}`;
        break;
      case 'staff':
        msg = `Staff ${p.done}/${p.total}`;
        break;
      case 'xml':
        msg = 'MusicXML…';
        break;
      default:
        msg = p.total > 0 ? `${p.stage} ${p.done}/${p.total}` : 'Scanning…';
    }
    return prefix ? `${prefix} · ${msg}` : msg;
  }

  async function ensureMlRecognizer(): Promise<Recognizer> {
    if (mlRecognizer) return mlRecognizer;
    scanLabelEl.textContent = 'Starting ML…';
    mlRecognizer = await createRecognizer({
      baseUrl: HOMR_MODEL_BASE_URL,
      wasmPaths: ORT_WASM_PATHS,
      prefer: 'webgpu',
    });
    return mlRecognizer;
  }

  function applyLoadedBridgeScore(): void {
    if (!editableScore || !bridgeReady) return;
    const staffCount = Math.max(1, editableScore.staves.length);
    const idealH = staffCount === 1 ? 380 : Math.min(820, 220 + staffCount * 160);
    if (editorConfig.height !== idealH) {
      editorConfig.height = idealH;
      bridge.setConfig(editorConfig);
    }
    const pageCount = Math.max(1, bridge.getPageCount());
    currentPage = 0;
    playTimeSec = 0;
    pageLabel.textContent = `1 / ${pageCount}`;
    pagePrevBtn.disabled = true;
    pageNextBtn.disabled = pageCount <= 1;

    editorEmpty.hidden = true;
    editorWrap.hidden = false;
    syncMetaInputs();
    syncToolStates();
    syncActionButtons();
    renderScoreCanvas();
    if (!xmlDrawer.hidden) {
      xmlArea.value = bridge.exportMscx();
    }
  }

  function loadLosslessMusicXmlIntoBridge(musicXml: string, fallbackTitle: string): { staves: number; measures: number; notes: number } {
    const meta = bridge.loadScore(new TextEncoder().encode(musicXml));
    const ed = bridge.getEditableScore();
    if (!ed.title || ed.title === 'Untitled') {
      ed.title = fallbackTitle;
    }
    editableScore = ed;
    // Note: keep the lossless Score inside WASM (do NOT overwrite with loadEditableScore)
    // so playback, .mscx, .mscz, and -> Video preserve all voices, mid-piece clefs, slurs, etc.
    const measures = ed.staves[0]?.measures.length ?? meta.measure_count;
    const notes = ed.staves.reduce(
      (sum, st) => sum + st.measures.reduce((ms, m) => ms + m.events.reduce((es, e) => es + e.notes.length, 0), 0),
      0
    );
    return { staves: ed.staves.length, measures, notes };
  }

  async function scanCanvasWithMl(
    canvas: HTMLCanvasElement,
    progressPrefix = ''
  ): Promise<
    | { ok: true; musicXml: string; overlays: OmrOverlayBox[]; durationMs: number; backend: string }
    | { ok: false; skipped: boolean; cancelled: boolean; error: string }
  > {
    let rec: Recognizer;
    try {
      rec = await ensureMlRecognizer();
    } catch (err) {
      return {
        ok: false,
        skipped: false,
        cancelled: false,
        error: err instanceof Error ? err.message : String(err),
      };
    }

    const ctrl = new AbortController();
    mlAbort = ctrl;
    scanCancelBtn.hidden = false;

    const cctx = canvas.getContext('2d')!;
    const imgData = cctx.getImageData(0, 0, canvas.width, canvas.height);

    const res = await rec.recognizePage(imgData, {
      ocr: false,
      signal: ctrl.signal,
      onProgress: (p) => {
        scanLabelEl.textContent = formatMlProgress(p, progressPrefix);
      },
    });

    if (mlAbort === ctrl) mlAbort = null;
    scanCancelBtn.hidden = true;

    if (res.ok) {
      const crop = res.crop ?? { x0: 0, y0: 0, x1: 1, y1: 1 };
      const boxes: OmrOverlayBox[] = (res.staves ?? []).map((s) => {
        const mapped = staffInPage(s, crop);
        return {
          x: mapped.cx - mapped.w * 0.5,
          y: mapped.cy - mapped.h * 0.5,
          w: mapped.w,
          h: mapped.h,
          kind: 'staff',
        };
      });
      return { ok: true, musicXml: res.musicXml, overlays: boxes, durationMs: res.durationMs, backend: res.backend };
    }

    if (res.error === 'worker_lost') {
      void mlRecognizer?.dispose();
      mlRecognizer = null;
    }
    const skipped = res.error === 'not_music' || res.error === 'tablature_only';
    const cancelled = res.error === 'cancelled' || res.error === 'timeout';
    return { ok: false, skipped, cancelled, error: res.error };
  }

  async function scanCurrentSourceCanvas(silentIfNoScore = false): Promise<boolean> {
    if (!sourceImageCanvas) return false;
    await ensureBridge();
    scanningOverlay.hidden = false;
    scanLabelEl.textContent = scanEngine === 'ml' ? 'Starting ML…' : 'Scanning…';
    scanCancelBtn.hidden = true;
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));

    try {
      if (scanEngine === 'ml') {
        const mlRes = await scanCanvasWithMl(sourceImageCanvas);
        if (mlRes.ok) {
          pushUndo();
          const counts = loadLosslessMusicXmlIntoBridge(mlRes.musicXml, sourceFilename);
          overlays = mlRes.overlays;
          selection = null;
          const sec = (mlRes.durationMs / 1000).toFixed(1);
          const threads = mlRecognizer?.numThreads ?? 1;
          const backendTag = mlRes.backend === 'webgpu' ? `webgpu+${threads}t` : `${mlRes.backend} ${threads}t`;
          statsEl.textContent = `ML (${backendTag}) · ${counts.staves}st · ${counts.measures}m · ${counts.notes}n · ${sec}s`;
          statsEl.title = mlRecognizer?.backendReason ?? '';
          renderSourcePreview();
          applyLoadedBridgeScore();
          return true;
        }
        overlays = [];
        renderSourcePreview();
        if (mlRes.cancelled) {
          statsEl.textContent = 'Cancelled';
        } else if (mlRes.skipped) {
          if (silentIfNoScore) {
            statsEl.textContent = 'Skipped';
          } else {
            statsEl.textContent = 'No score';
            opts.showToast('No score detected on page', 3200);
          }
        } else {
          statsEl.textContent = 'ML error';
          opts.showToast(`ML failed (${mlRes.error}) — try Fast`, 4200);
        }
        return false;
      }

      const w = sourceImageCanvas.width;
      const h = sourceImageCanvas.height;
      const tempCtx = sourceImageCanvas.getContext('2d')!;
      const imgData = tempCtx.getImageData(0, 0, w, h);
      const rgba = new Uint8Array(imgData.data.buffer);
      const res = bridge.recognizeImageRgba(rgba, w, h, {
        threshold: scanThreshold,
        deskew: scanDeskew,
        title: sourceFilename,
        bpm: editableScore?.bpm ?? 100,
      });
      pushUndo();
      editableScore = res.score;
      overlays = res.overlays;
      currentPage = 0;
      selection = null;
      statsEl.textContent = `${res.stats.staves_detected}st · ${res.stats.measures_detected}m · ${res.stats.notes_detected}n${res.stats.deskew_deg ? ` · ${res.stats.deskew_deg.toFixed(1)}°` : ''}`;
      renderSourcePreview();
      applyScoreToEngine(false);
      return true;
    } catch (err) {
      overlays = [];
      renderSourcePreview();
      if (silentIfNoScore) {
        statsEl.textContent = 'Skipped';
      } else {
        const msg = err instanceof Error ? err.message : String(err);
        opts.showToast(msg, 3600);
        statsEl.textContent = 'No score';
      }
      return false;
    } finally {
      scanCancelBtn.hidden = true;
      scanningOverlay.hidden = true;
    }
  }

  async function renderPdfPage(num: number): Promise<void> {
    if (!pdfDoc) return;
    pdfPageNum = Math.max(1, Math.min(pdfPageCount, num));
    updatePdfNavControls();

    sourceImageCanvas = await renderPdfCanvasForPage(pdfPageNum, scanEngine === 'ml' ? 2000 : 1600);
    renderSourcePreview();
    const ok = await scanCurrentSourceCanvas(true);
    if (ok) {
      skippedPdfPages.delete(pdfPageNum);
    } else {
      skippedPdfPages.add(pdfPageNum);
    }
  }

  async function scanAllPdfPages(): Promise<void> {
    if (!pdfDoc || pdfPageCount <= 1) return;
    await ensureBridge();
    scanningOverlay.hidden = false;
    scanLabelEl.textContent = 'Scanning…';
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    try {
      let merged: EditableScore | null = null;
      let firstLosslessXml: string | null = null;
      let totalNotes = 0;
      let totalMeasures = 0;
      let scorePages = 0;
      let firstScorePage = 0;
      let firstScoreCanvas: HTMLCanvasElement | null = null;
      let firstScoreOverlays: OmrOverlayBox[] = [];
      let aborted = false;
      skippedPdfPages.clear();

      for (let p = 1; p <= pdfPageCount; p++) {
        const targetW = scanEngine === 'ml' ? 1900 : 1500;
        const c = await renderPdfCanvasForPage(p, targetW);
        scanLabelEl.textContent = `p.${p}/${pdfPageCount}`;

        if (scanEngine === 'ml') {
          const mlRes = await scanCanvasWithMl(c, `p.${p}/${pdfPageCount}`);
          if (!mlRes.ok) {
            if (mlRes.cancelled) {
              aborted = true;
              break;
            }
            if (mlRes.skipped) {
              skippedPdfPages.add(p);
              continue;
            }
            throw new Error(`ML failed (${mlRes.error}) — try Fast`);
          }
          bridge.loadScore(new TextEncoder().encode(mlRes.musicXml));
          const ed = bridge.getEditableScore();
          const mCount = ed.staves[0]?.measures.length ?? 0;
          const nCount = ed.staves.reduce(
            (sum, st) => sum + st.measures.reduce((ms, m) => ms + m.events.reduce((es, e) => es + e.notes.length, 0), 0),
            0
          );
          scorePages += 1;
          totalMeasures += mCount;
          totalNotes += nCount;
          if (!merged) {
            merged = ed;
            merged.title = sourceFilename;
            firstLosslessXml = mlRes.musicXml;
            firstScorePage = p;
            firstScoreCanvas = c;
            firstScoreOverlays = mlRes.overlays;
          } else {
            for (let si = 0; si < Math.min(merged.staves.length, ed.staves.length); si++) {
              merged.staves[si].measures.push(...ed.staves[si].measures);
            }
          }
          continue;
        }

        const cctx = c.getContext('2d')!;
        const imgData = cctx.getImageData(0, 0, c.width, c.height);
        try {
          const res = bridge.recognizeImageRgba(new Uint8Array(imgData.data.buffer), c.width, c.height, {
            threshold: scanThreshold,
            deskew: scanDeskew,
            title: sourceFilename,
            bpm: editableScore?.bpm ?? 100,
          });
          scorePages += 1;
          totalNotes += res.stats.notes_detected;
          totalMeasures += res.stats.measures_detected;
          if (!merged) {
            merged = res.score;
            firstScorePage = p;
            firstScoreCanvas = c;
            firstScoreOverlays = res.overlays;
          } else {
            for (let si = 0; si < Math.min(merged.staves.length, res.score.staves.length); si++) {
              merged.staves[si].measures.push(...res.score.staves[si].measures);
            }
          }
        } catch {
          skippedPdfPages.add(p);
        }
      }

      if (aborted) {
        statsEl.textContent = 'Cancelled';
        return;
      }
      if (!merged) {
        statsEl.textContent = 'No score';
        overlays = [];
        renderSourcePreview();
        throw new Error('No score detected across PDF pages');
      }
      pushUndo();
      currentPage = 0;
      selection = null;
      if (skippedPdfPages.has(pdfPageNum) && firstScoreCanvas) {
        pdfPageNum = firstScorePage;
        sourceImageCanvas = firstScoreCanvas;
        overlays = firstScoreOverlays;
        updatePdfNavControls();
        renderSourcePreview();
      }
      const skipCount = skippedPdfPages.size;
      const mlThreads = mlRecognizer?.numThreads ?? 1;
      const mlBackend = mlRecognizer?.backend ?? 'wasm';
      const mlTag = mlBackend === 'webgpu' ? `webgpu+${mlThreads}t` : `${mlBackend} ${mlThreads}t`;
      const prefix = scanEngine === 'ml' ? `ML (${mlTag}) · ` : '';
      statsEl.textContent = skipCount > 0
        ? `${prefix}${scorePages}/${pdfPageCount}p · ${skipCount} skip · ${totalMeasures}m · ${totalNotes}n`
        : `${prefix}${pdfPageCount}p · ${totalMeasures}m · ${totalNotes}n`;
      statsEl.title = scanEngine === 'ml' ? (mlRecognizer?.backendReason ?? '') : '';

      if (scorePages === 1 && firstLosslessXml) {
        loadLosslessMusicXmlIntoBridge(firstLosslessXml, sourceFilename);
        applyLoadedBridgeScore();
      } else {
        editableScore = merged;
        applyScoreToEngine(false);
      }
    } catch (err) {
      opts.showToast(err instanceof Error ? err.message : String(err), 3800);
    } finally {
      scanCancelBtn.hidden = true;
      scanningOverlay.hidden = true;
    }
  }

  async function handleFile(file: File): Promise<void> {
    sourceFilename = file.name.replace(/\.[^.]+$/, '') || 'Scanned Score';
    const lower = file.name.toLowerCase();
    const isPdf = file.type === 'application/pdf' || lower.endsWith('.pdf');

    if (isPdf) {
      try {
        const data = new Uint8Array(await file.arrayBuffer());
        pdfDoc = await pdfjsLib.getDocument({ data }).promise;
        pdfPageCount = pdfDoc.numPages;
        pdfPageNum = 1;
        skippedPdfPages.clear();
        syncActionButtons();
        await ensureBridge();
        scanningOverlay.hidden = true;

        // Automatically skip leading cover/TOC/non-score pages until the first score page
        let found = false;
        let wasCancelled = false;
        let firstCanvas: HTMLCanvasElement | null = null;
        for (let p = 1; p <= pdfPageCount; p++) {
          const c = await renderPdfCanvasForPage(p, scanEngine === 'ml' ? 2000 : 1600);
          if (!firstCanvas) firstCanvas = c;
          pdfPageNum = p;
          sourceImageCanvas = c;
          updatePdfNavControls();
          renderSourcePreview();
          const ok = await scanCurrentSourceCanvas(true);
          if (ok) {
            found = true;
            if (skippedPdfPages.size > 0) {
              statsEl.textContent = `${statsEl.textContent} · ${skippedPdfPages.size} skip`;
            }
            break;
          }
          if (statsEl.textContent === 'Cancelled' || statsEl.textContent === 'ML error') {
            wasCancelled = true;
            break;
          }
          skippedPdfPages.add(p);
        }
        if (!found && !wasCancelled) {
          pdfPageNum = 1;
          sourceImageCanvas = firstCanvas;
          overlays = [];
          updatePdfNavControls();
          renderSourcePreview();
          statsEl.textContent = 'No score';
          opts.showToast('No score detected in PDF', 3600);
        }
      } catch (err) {
        opts.showToast(`PDF error: ${err instanceof Error ? err.message : String(err)}`, 4000);
      }
      return;
    }

    // Image file
    pdfDoc = null;
    pdfPageCount = 0;
    skippedPdfPages.clear();
    try {
      const bitmap = await createImageBitmap(file);
      const maxDim = 2200;
      const scale = bitmap.width > maxDim ? maxDim / bitmap.width : 1;
      const c = document.createElement('canvas');
      c.width = Math.max(1, Math.round(bitmap.width * scale));
      c.height = Math.max(1, Math.round(bitmap.height * scale));
      const cctx = c.getContext('2d')!;
      cctx.fillStyle = '#ffffff';
      cctx.fillRect(0, 0, c.width, c.height);
      cctx.drawImage(bitmap, 0, 0, c.width, c.height);
      bitmap.close();
      sourceImageCanvas = c;
      syncActionButtons();
      renderSourcePreview();
      await scanCurrentSourceCanvas(false);
    } catch (err) {
      opts.showToast(`Image error: ${err instanceof Error ? err.message : String(err)}`, 4000);
    }
  }

  function mutateSelectedEvent(fn: (ev: EditableEvent, sel: Selection) => void): void {
    const ev = getSelectedEvent();
    if (!ev || !selection) return;
    pushUndo();
    fn(ev, selection);
    applyScoreToEngine(true);
  }

  function shiftPitch(delta: number, semitone: boolean): void {
    mutateSelectedEvent((ev, sel) => {
      if (ev.is_rest || !editableScore) return;
      const note = ev.notes[sel.noteIndex];
      if (!note) return;
      if (semitone) {
        note.midi_pitch = Math.max(24, Math.min(108, note.midi_pitch + delta));
        note.explicit_accidental = null;
      } else {
        const d = midiToDiatonic(note.midi_pitch) + delta;
        note.midi_pitch = diatonicToMidi(d, editableScore.key_sig);
        note.explicit_accidental = null;
      }
    });
  }

  function setAccidental(acc: number | null): void {
    mutateSelectedEvent((ev, sel) => {
      if (ev.is_rest) return;
      const note = ev.notes[sel.noteIndex];
      if (!note) return;
      const prev = note.explicit_accidental ?? 0;
      const next = acc ?? 0;
      if (acc !== null && prev !== next) {
        note.midi_pitch = Math.max(24, Math.min(108, note.midi_pitch + (next - prev)));
      }
      note.explicit_accidental = acc;
    });
  }

  function setDuration(dur: DurationType): void {
    activeDuration = dur;
    syncToolStates();
    if (!selection) return;
    mutateSelectedEvent((ev) => {
      ev.duration_type = dur;
      ev.is_measure_rest = false;
    });
  }

  function moveSelection(delta: number): void {
    if (!editableScore) return;
    const sel = selection ?? { staffIndex: 0, measureIndex: currentPage * editorConfig.measures_per_screen, eventIndex: 0, noteIndex: 0 };
    const st = editableScore.staves[sel.staffIndex];
    if (!st) return;
    let mIdx = sel.measureIndex;
    let eIdx = sel.eventIndex + delta;
    while (mIdx >= 0 && mIdx < st.measures.length) {
      const len = st.measures[mIdx].events.length;
      if (eIdx >= 0 && eIdx < len) {
        selection = { staffIndex: sel.staffIndex, measureIndex: mIdx, eventIndex: eIdx, noteIndex: 0 };
        const targetPage = Math.floor(mIdx / editorConfig.measures_per_screen);
        if (targetPage !== currentPage) {
          currentPage = targetPage;
          playTimeSec = bridge.getMeasureStartTime(currentPage * editorConfig.measures_per_screen);
          pageLabel.textContent = `${currentPage + 1} / ${Math.max(1, bridge.getPageCount())}`;
        }
        syncToolStates();
        syncActionButtons();
        renderScoreCanvas();
        return;
      }
      if (delta > 0) {
        mIdx += 1;
        eIdx = 0;
      } else {
        mIdx -= 1;
        eIdx = (st.measures[mIdx]?.events.length ?? 1) - 1;
      }
    }
  }

  function handleCanvasClick(clientX: number, clientY: number): void {
    if (!editableScore || !layoutMap) return;
    const rect = scoreCanvas.getBoundingClientRect();
    const x = ((clientX - rect.left) / rect.width) * layoutMap.width;
    const y = ((clientY - rect.top) / rect.height) * layoutMap.height;
    const sp = layoutMap.staff_space;

    // 1. Hit-test existing noteheads/rests
    let closest: { ev: EditorLayoutEvent; dist: number } | null = null;
    for (const ev of layoutMap.events) {
      const dist = Math.hypot(ev.x - x, ev.y - y);
      if (dist <= sp * 1.45 && (!closest || dist < closest.dist)) {
        closest = { ev, dist };
      }
    }
    if (closest) {
      selection = {
        staffIndex: closest.ev.staff_index,
        measureIndex: closest.ev.measure_index,
        eventIndex: closest.ev.event_index,
        noteIndex: closest.ev.note_index,
      };
      syncMetaInputs();
      syncToolStates();
      syncActionButtons();
      renderSelectionOverlay();
      return;
    }

    // 2. Otherwise insert a new note inside the clicked staff & measure
    const targetStaff = layoutMap.staves.find(
      (s) => y >= s.top_y - sp * 2.5 && y <= s.bottom_y + sp * 2.5
    );
    const targetMeasure = layoutMap.measures.find((m) => x >= m.x && x <= m.x + m.w);
    if (!targetStaff || !targetMeasure) return;

    const midY = targetStaff.top_y + sp * 2.0;
    const step = Math.round((midY - y) / (sp * 0.5));
    const diatonic = targetStaff.mid_diatonic + step;
    const midi = diatonicToMidi(diatonic, editableScore.key_sig);

    pushUndo();
    const m = editableScore.staves[targetStaff.staff_index].measures[targetMeasure.measure_index];
    // Replace sole whole-measure rest when inserting first note
    if (m.events.length === 1 && m.events[0].is_rest && m.events[0].is_measure_rest) {
      m.events = [
        { is_rest: false, duration_type: activeDuration, dots: 0, notes: [{ midi_pitch: midi }] },
      ];
      selection = {
        staffIndex: targetStaff.staff_index,
        measureIndex: targetMeasure.measure_index,
        eventIndex: 0,
        noteIndex: 0,
      };
    } else {
      // Insert ordered by horizontal position relative to existing events
      const mEvents = layoutMap.events.filter(
        (e) => e.staff_index === targetStaff.staff_index && e.measure_index === targetMeasure.measure_index
      );
      let insertIdx = m.events.length;
      for (const me of mEvents) {
        if (x < me.x) {
          insertIdx = Math.min(insertIdx, me.event_index);
          break;
        }
      }
      m.events.splice(insertIdx, 0, {
        is_rest: false,
        duration_type: activeDuration,
        dots: 0,
        notes: [{ midi_pitch: midi }],
      });
      selection = {
        staffIndex: targetStaff.staff_index,
        measureIndex: targetMeasure.measure_index,
        eventIndex: insertIdx,
        noteIndex: 0,
      };
    }
    applyScoreToEngine(true);
  }

  async function toggleAuditionPlay(): Promise<void> {
    if (!editableScore || !bridgeReady) return;
    if (player.isPlaying()) {
      player.pause();
      playBtn.textContent = 'Play';
      return;
    }
    await ensureSoundFont();
    playBtn.disabled = true;
    playBtn.textContent = '…';
    try {
      const ctx = player.getAudioContext();
      player.setDuration(bridge.getDurationSeconds());
      const buf = await bridge.synthesizeAudioBuffer(ctx, 1.0);
      if (buf) {
        player.setBuffer(buf);
        player.seek(0);
        await player.play();
        playBtn.textContent = 'Stop';
      }
    } finally {
      playBtn.disabled = false;
    }
  }

  function doUndo(): void {
    if (undoStack.length === 0 || !editableScore) return;
    redoStack.push(JSON.stringify(editableScore));
    editableScore = JSON.parse(undoStack.pop()!) as EditableScore;
    selection = null;
    applyScoreToEngine(true);
  }

  function doRedo(): void {
    if (redoStack.length === 0 || !editableScore) return;
    undoStack.push(JSON.stringify(editableScore));
    editableScore = JSON.parse(redoStack.pop()!) as EditableScore;
    selection = null;
    applyScoreToEngine(true);
  }

  // ==================== WIRE EVENTS ====================
  openBtn.addEventListener('click', () => fileInput.click());
  sourceDropBtn.addEventListener('click', () => fileInput.click());
  fileInput.addEventListener('change', () => {
    const f = fileInput.files?.[0];
    if (f) void handleFile(f);
    fileInput.value = '';
  });

  blankBtn.addEventListener('click', async () => {
    await ensureBridge();
    pushUndo();
    editableScore = createBlankScore();
    overlays = [];
    selection = { staffIndex: 0, measureIndex: 0, eventIndex: 0, noteIndex: 0 };
    currentPage = 0;
    statsEl.textContent = '4m · 4n';
    applyScoreToEngine(false);
  });

  function setScanEngine(next: 'ml' | 'fast'): void {
    scanEngine = next;
    const isMl = next === 'ml';
    engineMlBtn.classList.toggle('active', isMl);
    engineMlBtn.setAttribute('aria-checked', String(isMl));
    engineFastBtn.classList.toggle('active', !isMl);
    engineFastBtn.setAttribute('aria-checked', String(!isMl));
    for (const el of fastOnlyEls) {
      el.hidden = isMl;
    }
  }
  setScanEngine('ml');

  engineMlBtn.addEventListener('click', () => setScanEngine('ml'));
  engineFastBtn.addEventListener('click', () => setScanEngine('fast'));
  scanCancelBtn.addEventListener('click', () => {
    mlAbort?.abort();
  });

  rescanBtn.addEventListener('click', () => void scanCurrentSourceCanvas(false));
  scanAllBtn.addEventListener('click', () => void scanAllPdfPages());

  pdfPrevBtn.addEventListener('click', () => void renderPdfPage(pdfPageNum - 1));
  pdfNextBtn.addEventListener('click', () => void renderPdfPage(pdfPageNum + 1));

  thresholdInput.addEventListener('input', () => {
    scanThreshold = Number(thresholdInput.value);
    thresholdVal.textContent = `${Math.round(scanThreshold * 100)}%`;
  });
  deskewToggle.addEventListener('change', () => {
    scanDeskew = deskewToggle.checked;
  });
  overlayToggle.addEventListener('change', () => {
    showOverlay = overlayToggle.checked;
    renderSourcePreview();
  });

  // Drag & drop onto source pane
  sourcePane.addEventListener('dragover', (e) => {
    e.preventDefault();
    sourcePane.classList.add('drag-over');
  });
  sourcePane.addEventListener('dragleave', () => sourcePane.classList.remove('drag-over'));
  sourcePane.addEventListener('drop', (e) => {
    e.preventDefault();
    sourcePane.classList.remove('drag-over');
    const f = e.dataTransfer?.files?.[0];
    if (f) void handleFile(f);
  });

  scoreSvg.addEventListener('click', (e) => handleCanvasClick(e.clientX, e.clientY));

  // Metadata edits
  metaTitle.addEventListener('change', () => {
    if (!editableScore) return;
    pushUndo();
    editableScore.title = metaTitle.value;
    applyScoreToEngine(true);
  });
  metaComposer.addEventListener('change', () => {
    if (!editableScore) return;
    pushUndo();
    editableScore.composer = metaComposer.value;
    applyScoreToEngine(true);
  });
  metaBpm.addEventListener('change', () => {
    if (!editableScore) return;
    pushUndo();
    editableScore.bpm = Math.max(20, Math.min(320, Number(metaBpm.value) || 100));
    applyScoreToEngine(true);
  });
  metaKey.addEventListener('change', () => {
    if (!editableScore) return;
    pushUndo();
    editableScore.key_sig = Number(metaKey.value) || 0;
    applyScoreToEngine(true);
  });
  metaTime.addEventListener('change', () => {
    if (!editableScore) return;
    const [n, d] = metaTime.value.split('/').map(Number);
    if (n && d) {
      pushUndo();
      editableScore.time_sig_num = n;
      editableScore.time_sig_den = d;
      applyScoreToEngine(true);
    }
  });
  metaClef.addEventListener('change', () => {
    if (!editableScore) return;
    const si = selection?.staffIndex ?? 0;
    const st = editableScore.staves[si];
    if (!st) return;
    pushUndo();
    st.clef = metaClef.value as ClefType;
    applyScoreToEngine(true);
  });
  metaInst.addEventListener('change', () => {
    if (!editableScore) return;
    const si = selection?.staffIndex ?? 0;
    const st = editableScore.staves[si] ?? editableScore.staves[0];
    const part = st ? editableScore.parts[st.part_index] : editableScore.parts[0];
    if (!part) return;
    pushUndo();
    part.gm_program = Number(metaInst.value) || 0;
    applyScoreToEngine(true);
  });

  // Note / Measure edits
  pitchUpBtn.addEventListener('click', () => shiftPitch(1, false));
  pitchDownBtn.addEventListener('click', () => shiftPitch(-1, false));

  document.querySelectorAll<HTMLButtonElement>('[data-conv-acc]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const v = btn.dataset.convAcc;
      setAccidental(v === 'none' ? null : Number(v));
    });
  });

  document.querySelectorAll<HTMLButtonElement>('[data-conv-dur]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const dur = btn.dataset.convDur as DurationType;
      if (dur) setDuration(dur);
    });
  });

  dotBtn.addEventListener('click', () => {
    mutateSelectedEvent((ev) => {
      ev.dots = ev.dots > 0 ? 0 : 1;
    });
  });

  restToggleBtn.addEventListener('click', () => {
    mutateSelectedEvent((ev) => {
      ev.is_rest = !ev.is_rest;
      ev.is_measure_rest = false;
      if (!ev.is_rest && ev.notes.length === 0) {
        ev.notes = [{ midi_pitch: 67 }];
      }
    });
  });

  addNoteBtn.addEventListener('click', () => {
    if (!editableScore) return;
    pushUndo();
    const si = selection?.staffIndex ?? 0;
    const mi = selection?.measureIndex ?? currentPage * editorConfig.measures_per_screen;
    const m = editableScore.staves[si]?.measures[mi];
    if (!m) return;
    const pitch = editableScore.staves[si].clef === 'Bass' ? 50 : 67;
    if (m.events.length === 1 && m.events[0].is_rest && m.events[0].is_measure_rest) {
      m.events = [{ is_rest: false, duration_type: activeDuration, dots: 0, notes: [{ midi_pitch: pitch }] }];
      selection = { staffIndex: si, measureIndex: mi, eventIndex: 0, noteIndex: 0 };
    } else {
      const at = selection ? selection.eventIndex + 1 : m.events.length;
      m.events.splice(at, 0, { is_rest: false, duration_type: activeDuration, dots: 0, notes: [{ midi_pitch: pitch }] });
      selection = { staffIndex: si, measureIndex: mi, eventIndex: at, noteIndex: 0 };
    }
    applyScoreToEngine(true);
  });

  addRestBtn.addEventListener('click', () => {
    if (!editableScore) return;
    pushUndo();
    const si = selection?.staffIndex ?? 0;
    const mi = selection?.measureIndex ?? currentPage * editorConfig.measures_per_screen;
    const m = editableScore.staves[si]?.measures[mi];
    if (!m) return;
    const at = selection ? selection.eventIndex + 1 : m.events.length;
    m.events.splice(at, 0, { is_rest: true, duration_type: activeDuration, dots: 0, notes: [] });
    selection = { staffIndex: si, measureIndex: mi, eventIndex: at, noteIndex: 0 };
    applyScoreToEngine(true);
  });

  delBtn.addEventListener('click', () => {
    if (!editableScore || !selection) return;
    const m = editableScore.staves[selection.staffIndex]?.measures[selection.measureIndex];
    if (!m) return;
    pushUndo();
    m.events.splice(selection.eventIndex, 1);
    if (m.events.length === 0) {
      m.events.push({ is_rest: true, duration_type: 'Whole', dots: 0, is_measure_rest: true, notes: [] });
    }
    selection = {
      ...selection,
      eventIndex: Math.min(selection.eventIndex, m.events.length - 1),
      noteIndex: 0,
    };
    applyScoreToEngine(true);
  });

  addMeasureBtn.addEventListener('click', () => {
    if (!editableScore) return;
    pushUndo();
    for (const st of editableScore.staves) {
      st.measures.push({
        events: [{ is_rest: true, duration_type: 'Whole', dots: 0, is_measure_rest: true, notes: [] }],
      });
    }
    const lastM = editableScore.staves[0].measures.length - 1;
    currentPage = Math.floor(lastM / editorConfig.measures_per_screen);
    applyScoreToEngine(true);
  });

  delMeasureBtn.addEventListener('click', () => {
    if (!editableScore || editableScore.staves[0].measures.length <= 1) return;
    pushUndo();
    const mi = selection?.measureIndex ?? editableScore.staves[0].measures.length - 1;
    for (const st of editableScore.staves) {
      if (st.measures.length > 1) st.measures.splice(Math.min(mi, st.measures.length - 1), 1);
    }
    selection = null;
    applyScoreToEngine(true);
  });

  undoBtn.addEventListener('click', doUndo);
  redoBtn.addEventListener('click', doRedo);
  playBtn.addEventListener('click', () => void toggleAuditionPlay());

  pagePrevBtn.addEventListener('click', () => {
    if (currentPage > 0) {
      currentPage -= 1;
      applyScoreToEngine(true);
    }
  });
  pageNextBtn.addEventListener('click', () => {
    const pc = bridgeReady ? bridge.getPageCount() : 1;
    if (currentPage + 1 < pc) {
      currentPage += 1;
      applyScoreToEngine(true);
    }
  });

  // Raw XML drawer
  xmlToggleBtn.addEventListener('click', () => {
    const opening = xmlDrawer.hidden;
    xmlDrawer.hidden = !opening;
    xmlToggleBtn.classList.toggle('active', opening);
    if (opening && bridgeReady && editableScore) {
      xmlArea.value = bridge.exportMscx();
    }
  });
  xmlApplyBtn.addEventListener('click', () => {
    if (!bridgeReady) return;
    try {
      const bytes = new TextEncoder().encode(xmlArea.value);
      bridge.loadScore(bytes);
      pushUndo();
      editableScore = bridge.getEditableScore();
      selection = null;
      applyScoreToEngine(false);
      opts.showToast('XML applied');
    } catch (err) {
      opts.showToast(`XML error: ${err instanceof Error ? err.message : String(err)}`, 4000);
    }
  });

  // Downloads & Send to Video
  dlMsczBtn.addEventListener('click', () => {
    if (!bridgeReady || !editableScore) return;
    const bytes = bridge.exportMscz();
    const copy = new Uint8Array(bytes.byteLength);
    copy.set(bytes);
    const filename = `${sanitizeFilename(editableScore.title)}.mscz`;
    downloadBlob(new Blob([copy], { type: 'application/x-musescore+zip' }), filename);
    opts.showToast(`Downloaded ${filename}`);
  });

  dlMscxBtn.addEventListener('click', () => {
    if (!bridgeReady || !editableScore) return;
    const xml = bridge.exportMscx();
    const filename = `${sanitizeFilename(editableScore.title)}.mscx`;
    downloadBlob(new Blob([xml], { type: 'application/xml' }), filename);
    opts.showToast(`Downloaded ${filename}`);
  });

  sendVideoBtn.addEventListener('click', () => {
    if (!bridgeReady || !editableScore) return;
    const bytes = bridge.exportMscz();
    const copy = new Uint8Array(bytes.byteLength);
    copy.set(bytes);
    const filename = `${sanitizeFilename(editableScore.title)}.mscz`;
    opts.onSendToVideo(copy, filename);
  });

  // Keyboard shortcuts (only active when Convert tab is visible & not editing text)
  window.addEventListener('keydown', (e) => {
    if (!isActive || workspace.hidden || !editableScore) return;
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA') return;

    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z') {
      e.preventDefault();
      if (e.shiftKey) doRedo();
      else doUndo();
      return;
    }
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'y') {
      e.preventDefault();
      doRedo();
      return;
    }
    if (e.code === 'Space') {
      e.preventDefault();
      void toggleAuditionPlay();
      return;
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault();
      shiftPitch(1, e.shiftKey);
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      shiftPitch(-1, e.shiftKey);
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      moveSelection(-1);
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      moveSelection(1);
    } else if (e.key >= '1' && e.key <= '5') {
      const idx = Number(e.key) - 1;
      setDuration(DUR_ORDER[idx]);
    } else if (e.key === '.') {
      dotBtn.click();
    } else if (e.key.toLowerCase() === 'r') {
      restToggleBtn.click();
    } else if (e.key === 'Delete' || e.key === 'Backspace') {
      if (selection) {
        e.preventDefault();
        delBtn.click();
      }
    }
  });

  syncActionButtons();

  return {
    setActive(active: boolean) {
      isActive = active;
      if (!active && player.isPlaying()) {
        player.pause();
        playBtn.textContent = 'Play';
      }
      if (active) {
        void ensureBridge();
      }
    },
    stopAudio() {
      if (player.isPlaying()) {
        player.pause();
        playBtn.textContent = 'Play';
      }
    },
  };
}
