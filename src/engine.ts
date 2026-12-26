import init, { ScoreEngine } from './wasm/score_engine.js';
import type {
  EditableScore,
  EditorLayoutMap,
  OmrResult,
  RenderConfig,
  ScoreMetadata,
  SoundFontInfo,
} from './types/models';

export class EngineBridge {
  private engine: ScoreEngine | null = null;
  private memory: WebAssembly.Memory | null = null;
  private synthJobId = 0;
  private previewImageData: ImageData | null = null;

  async init(): Promise<void> {
    if (this.engine) return;
    const wasm = await init();
    this.memory = wasm.memory;
    this.engine = new ScoreEngine();
  }

  private ensure(): ScoreEngine {
    if (!this.engine) {
      throw new Error('WASM score engine is not initialized yet.');
    }
    return this.engine;
  }

  loadScore(bytes: Uint8Array): ScoreMetadata {
    const json = this.ensure().load_score(bytes);
    return JSON.parse(json) as ScoreMetadata;
  }

  recognizeImageRgba(
    rgba: Uint8Array,
    width: number,
    height: number,
    options: { threshold?: number; deskew?: boolean; title?: string; bpm?: number } = {}
  ): OmrResult {
    const json = this.ensure().recognize_image_rgba(rgba, width, height, JSON.stringify(options));
    return JSON.parse(json) as OmrResult;
  }

  getEditableScore(): EditableScore {
    return JSON.parse(this.ensure().get_editable_score_json()) as EditableScore;
  }

  loadEditableScore(score: EditableScore): ScoreMetadata {
    const json = this.ensure().load_editable_score_json(JSON.stringify(score));
    return JSON.parse(json) as ScoreMetadata;
  }

  exportMscx(): string {
    return this.ensure().export_mscx();
  }

  exportMscz(): Uint8Array {
    return this.ensure().export_mscz();
  }

  getPageCount(): number {
    return this.ensure().get_page_count();
  }

  getEditorLayoutMap(timeSec: number): EditorLayoutMap {
    const json = this.ensure().get_editor_layout_map(timeSec);
    return JSON.parse(json) as EditorLayoutMap;
  }

  loadSoundFont(bytes: Uint8Array, isCustom = false): SoundFontInfo {
    const json = this.ensure().load_soundfont(bytes);
    const info = JSON.parse(json) as SoundFontInfo;
    info.isCustom = isCustom;
    return info;
  }

  async loadDefaultSoundFont(): Promise<SoundFontInfo> {
    const res = await fetch('./soundfonts/TimGM6mb.sf2');
    if (!res.ok) {
      throw new Error(`Failed to fetch bundled SoundFont (${res.status})`);
    }
    const buf = await res.arrayBuffer();
    return this.loadSoundFont(new Uint8Array(buf), false);
  }

  hasSoundFont(): boolean {
    return this.engine?.has_soundfont() ?? false;
  }

  setConfig(config: RenderConfig): void {
    this.ensure().set_config(JSON.stringify(config));
  }

  setPartSettings(
    partIndex: number,
    visible: boolean,
    muted: boolean,
    volume: number,
    gmProgram: number
  ): void {
    this.ensure().set_part_settings(partIndex, visible, muted, volume, gmProgram);
  }

  getMetadata(): ScoreMetadata {
    return JSON.parse(this.ensure().get_metadata()) as ScoreMetadata;
  }

  getDurationSeconds(): number {
    return this.ensure().get_duration_seconds();
  }

  getMeasureAtTime(timeSec: number): number {
    return this.ensure().get_measure_at_time(timeSec);
  }

  getMeasureStartTime(measureIndex: number): number {
    return this.ensure().get_measure_start_time(measureIndex);
  }

  getBpmAtTime(timeSec: number): number {
    return this.ensure().get_bpm_at_time(timeSec);
  }

  renderFrameRgbaView(timeSec: number): { data: Uint8Array; width: number; height: number } {
    const engine = this.ensure();
    if (!this.memory) {
      throw new Error('WASM memory not initialized');
    }
    engine.render_frame(timeSec);
    const width = engine.frame_width();
    const height = engine.frame_height();
    const ptr = engine.frame_ptr();
    const len = engine.frame_len();
    // Fresh view in case WASM linear memory grew during render_frame
    const data = new Uint8Array(this.memory.buffer, ptr, len);
    return { data, width, height };
  }

  renderFrameToCanvas(ctx: CanvasRenderingContext2D, timeSec: number): void {
    const engine = this.ensure();
    if (!this.memory) return;
    engine.render_frame(timeSec);
    const w = engine.frame_width();
    const h = engine.frame_height();
    if (ctx.canvas.width !== w || ctx.canvas.height !== h) {
      ctx.canvas.width = w;
      ctx.canvas.height = h;
    }
    if (!this.previewImageData || this.previewImageData.width !== w || this.previewImageData.height !== h) {
      this.previewImageData = ctx.createImageData(w, h);
    }
    const ptr = engine.frame_ptr();
    const len = engine.frame_len();
    const view = new Uint8ClampedArray(this.memory.buffer, ptr, len);
    this.previewImageData.data.set(view);
    ctx.putImageData(this.previewImageData, 0, 0);
  }

  resetAudioRender(sampleRate: number): void {
    this.ensure().reset_audio_render(sampleRate);
  }

  renderAudioChunk(numFrames: number): Float32Array {
    return this.ensure().render_audio_chunk(numFrames);
  }

  cancelPendingSynthesis(): void {
    this.synthJobId += 1;
  }

  /**
   * Asynchronously synthesize full score into a Web Audio AudioBuffer in chunks
   * so the UI remains responsive. Returns null if canceled by a newer job.
   */
  async synthesizeAudioBuffer(
    audioCtx: AudioContext,
    tailSeconds = 1.4,
    onProgress?: (pct: number) => void
  ): Promise<AudioBuffer | null> {
    const jobId = ++this.synthJobId;
    const sampleRate = audioCtx.sampleRate;
    const totalSeconds = Math.max(0.5, this.getDurationSeconds() + tailSeconds);
    const totalFrames = Math.ceil(totalSeconds * sampleRate);

    this.resetAudioRender(sampleRate);
    const buffer = audioCtx.createBuffer(2, totalFrames, sampleRate);
    const leftChannel = buffer.getChannelData(0);
    const rightChannel = buffer.getChannelData(1);

    const chunkFrames = Math.min(totalFrames, sampleRate * 2); // 2-second slices
    let cursor = 0;

    while (cursor < totalFrames) {
      if (jobId !== this.synthJobId) {
        return null;
      }
      const frames = Math.min(chunkFrames, totalFrames - cursor);
      const planar = this.renderAudioChunk(frames);
      leftChannel.set(planar.subarray(0, frames), cursor);
      rightChannel.set(planar.subarray(frames, frames * 2), cursor);
      cursor += frames;
      onProgress?.(cursor / totalFrames);
      // Yield to browser paint loop between chunks
      await new Promise<void>((resolve) => setTimeout(resolve, 0));
    }

    return jobId === this.synthJobId ? buffer : null;
  }
}
