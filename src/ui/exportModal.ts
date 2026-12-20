import type { ExportProgress, ExportResult } from '../types/models';

export interface ExportModalRefs {
  openReady: (specs: { res: string; fps: string; dur: string; fmt: string }) => void;
  showProgress: (p: ExportProgress) => void;
  showDone: (result: ExportResult) => void;
  showError: (msg: string) => void;
  close: () => void;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function createExportModal(handlers: {
  onStart: () => void;
  onAbort: () => void;
  onResetReady: () => void;
}): ExportModalRefs {
  const modal = document.getElementById('export-modal')!;
  const readyView = document.getElementById('export-ready-view')!;
  const progressView = document.getElementById('export-progress-view')!;
  const doneView = document.getElementById('export-done-view')!;
  const errorView = document.getElementById('export-error-view')!;

  const specRes = document.getElementById('exp-spec-res')!;
  const specFps = document.getElementById('exp-spec-fps')!;
  const specDur = document.getElementById('exp-spec-dur')!;
  const specFmt = document.getElementById('exp-spec-fmt')!;

  const stageLabel = document.getElementById('exp-stage-label')!;
  const pctLabel = document.getElementById('exp-pct-label')!;
  const progressFill = document.getElementById('exp-progress-fill') as HTMLDivElement;
  const framesStat = document.getElementById('exp-frames-stat')!;
  const speedStat = document.getElementById('exp-speed-stat')!;
  const etaStat = document.getElementById('exp-eta-stat')!;

  const resultVideo = document.getElementById('export-result-video') as HTMLVideoElement;
  const resultName = document.getElementById('exp-result-name')!;
  const resultSize = document.getElementById('exp-result-size')!;
  const resultCodec = document.getElementById('exp-result-codec')!;
  const downloadLink = document.getElementById('export-download-link') as HTMLAnchorElement;
  const errorMsg = document.getElementById('exp-error-msg')!;

  let currentObjectUrl: string | null = null;
  let rendering = false;

  const showOnly = (target: HTMLElement) => {
    for (const v of [readyView, progressView, doneView, errorView]) {
      v.hidden = v !== target;
    }
  };

  const cleanupUrl = () => {
    if (currentObjectUrl) {
      URL.revokeObjectURL(currentObjectUrl);
      currentObjectUrl = null;
    }
    resultVideo.removeAttribute('src');
    resultVideo.load();
  };

  const close = () => {
    if (rendering) {
      handlers.onAbort();
    }
    modal.hidden = true;
    cleanupUrl();
  };

  document.getElementById('export-close-btn')?.addEventListener('click', close);
  document.getElementById('export-cancel-ready-btn')?.addEventListener('click', close);
  document.getElementById('export-error-close-btn')?.addEventListener('click', close);
  document.getElementById('export-start-btn')?.addEventListener('click', () => handlers.onStart());
  document.getElementById('export-abort-btn')?.addEventListener('click', () => handlers.onAbort());
  document.getElementById('export-again-btn')?.addEventListener('click', () => {
    cleanupUrl();
    handlers.onResetReady();
  });

  return {
    openReady(specs) {
      rendering = false;
      specRes.textContent = specs.res;
      specFps.textContent = specs.fps;
      specDur.textContent = specs.dur;
      specFmt.textContent = specs.fmt;
      showOnly(readyView);
      modal.hidden = false;
    },
    showProgress(p) {
      rendering = true;
      showOnly(progressView);
      const pct = Math.max(0, Math.min(100, Math.round(p.progress * 100)));
      stageLabel.textContent = p.label;
      pctLabel.textContent = `${pct}%`;
      progressFill.style.width = `${pct}%`;
      framesStat.textContent =
        p.stage === 'audio' ? 'Preparing PCM…' : `Frame ${p.currentFrame} / ${p.totalFrames}`;
      speedStat.textContent = p.renderFps > 0 ? `${p.renderFps.toFixed(1)} fps` : '— fps';
      etaStat.textContent = p.etaSeconds > 0.2 ? `ETA ${Math.ceil(p.etaSeconds)}s` : 'ETA —';
    },
    showDone(result) {
      rendering = false;
      cleanupUrl();
      currentObjectUrl = URL.createObjectURL(result.blob);
      resultVideo.src = currentObjectUrl;
      resultName.textContent = result.filename;
      resultSize.textContent = formatBytes(result.fileSizeBytes);
      resultCodec.textContent = result.codecLabel;
      downloadLink.href = currentObjectUrl;
      downloadLink.download = result.filename;
      showOnly(doneView);
    },
    showError(msg) {
      rendering = false;
      errorMsg.textContent = msg;
      showOnly(errorView);
    },
    close,
  };
}
