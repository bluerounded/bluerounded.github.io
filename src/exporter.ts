import { Muxer as Mp4Muxer, ArrayBufferTarget as Mp4Target } from 'mp4-muxer';
import { Muxer as WebmMuxer, ArrayBufferTarget as WebmTarget } from 'webm-muxer';
import type { EngineBridge } from './engine';
import type { ExportProgress, ExportResult, QualityId, RenderConfig, VideoExportSettings } from './types/models';

export interface DetectedCodecPlan {
  mode: 'mp4' | 'webm' | 'mediarecorder';
  label: string;
  extension: string;
  mimeType: string;
  videoCodec?: string;
  muxerVideoCodec?: 'avc' | 'V_VP9' | 'V_VP8';
  audioCodec?: string;
  muxerAudioCodec?: 'aac' | 'opus' | 'A_OPUS';
}

function makeEven(n: number): number {
  const clamped = Math.max(320, Math.min(3840, Math.round(n)));
  return clamped & ~1;
}

function targetBitrate(width: number, height: number, fps: number, quality: QualityId): number {
  const pixels = width * height;
  const baseFactor = quality === 'standard' ? 0.08 : quality === 'high' ? 0.14 : 0.22;
  const bps = pixels * fps * baseFactor;
  return Math.round(Math.max(1_200_000, Math.min(28_000_000, bps)));
}

export async function detectCodecPlan(settings: VideoExportSettings): Promise<DetectedCodecPlan> {
  const w = makeEven(settings.width);
  const h = makeEven(settings.height);
  const bitrate = targetBitrate(w, h, settings.fps, settings.quality);

  const hasWebCodecs =
    typeof window !== 'undefined' &&
    typeof VideoEncoder !== 'undefined' &&
    typeof AudioEncoder !== 'undefined' &&
    typeof VideoFrame !== 'undefined' &&
    typeof AudioData !== 'undefined';

  if (hasWebCodecs) {
    // 1. Try H.264 MP4
    const h264Candidates = ['avc1.640033', 'avc1.640028', 'avc1.4d002a', 'avc1.42001f'];
    let chosenH264: string | null = null;
    for (const codec of h264Candidates) {
      try {
        const res = await VideoEncoder.isConfigSupported({
          codec,
          width: w,
          height: h,
          bitrate,
          framerate: settings.fps,
        });
        if (res.supported) {
          chosenH264 = codec;
          break;
        }
      } catch {
        // try next
      }
    }

    if (chosenH264) {
      // Check AAC first, then Opus inside MP4
      for (const [audioCodec, muxAudio, audioLabel] of [
        ['mp4a.40.2', 'aac', 'AAC'],
        ['opus', 'opus', 'Opus'],
      ] as const) {
        try {
          const aRes = await AudioEncoder.isConfigSupported({
            codec: audioCodec,
            sampleRate: 48_000,
            numberOfChannels: 2,
            bitrate: 160_000,
          });
          if (aRes.supported) {
            return {
              mode: 'mp4',
              label: `MP4 (H.264 + ${audioLabel})`,
              extension: 'mp4',
              mimeType: 'video/mp4',
              videoCodec: chosenH264,
              muxerVideoCodec: 'avc',
              audioCodec,
              muxerAudioCodec: muxAudio,
            };
          }
        } catch {
          // try next
        }
      }
    }

    // 2. Fallback: WebM (VP9 or VP8 + Opus)
    for (const [vCodec, muxV, vLabel] of [
      ['vp09.00.10.08', 'V_VP9', 'VP9'],
      ['vp8', 'V_VP8', 'VP8'],
    ] as const) {
      try {
        const vRes = await VideoEncoder.isConfigSupported({
          codec: vCodec,
          width: w,
          height: h,
          bitrate,
          framerate: settings.fps,
        });
        if (!vRes.supported) continue;
        const aRes = await AudioEncoder.isConfigSupported({
          codec: 'opus',
          sampleRate: 48_000,
          numberOfChannels: 2,
          bitrate: 160_000,
        });
        if (aRes.supported) {
          return {
            mode: 'webm',
            label: `WebM (${vLabel} + Opus)`,
            extension: 'webm',
            mimeType: 'video/webm',
            videoCodec: vCodec,
            muxerVideoCodec: muxV,
            audioCodec: 'opus',
            muxerAudioCodec: 'A_OPUS',
          };
        }
      } catch {
        // try next
      }
    }
  }

  // 3. Last-resort MediaRecorder real-time capture (including MP4 for Safari/iOS)
  const candidates: ReadonlyArray<{ mime: string; ext: string; label: string }> = [
    { mime: 'video/mp4;codecs=avc1,mp4a.40.2', ext: 'mp4', label: 'MP4 (Real-time fallback)' },
    { mime: 'video/mp4', ext: 'mp4', label: 'MP4 (Real-time fallback)' },
    { mime: 'video/webm;codecs=vp9,opus', ext: 'webm', label: 'WebM (Real-time fallback)' },
    { mime: 'video/webm;codecs=vp8,opus', ext: 'webm', label: 'WebM (Real-time fallback)' },
    { mime: 'video/webm', ext: 'webm', label: 'WebM (Real-time fallback)' },
  ];

  if (typeof MediaRecorder !== 'undefined' && typeof MediaRecorder.isTypeSupported === 'function') {
    for (const c of candidates) {
      if (MediaRecorder.isTypeSupported(c.mime)) {
        return {
          mode: 'mediarecorder',
          label: c.label,
          extension: c.ext,
          mimeType: c.mime,
        };
      }
    }
  }

  return {
    mode: 'mediarecorder',
    label: 'WebM (Real-time fallback)',
    extension: 'webm',
    mimeType: '',
  };
}

async function pickFastVideoConfig(
  codec: string,
  width: number,
  height: number,
  bitrate: number,
  framerate: number
): Promise<VideoEncoderConfig> {
  const candidates: VideoEncoderConfig[] = [
    { codec, width, height, bitrate, framerate, hardwareAcceleration: 'prefer-hardware', latencyMode: 'realtime' },
    { codec, width, height, bitrate, framerate, hardwareAcceleration: 'prefer-hardware', latencyMode: 'quality' },
    { codec, width, height, bitrate, framerate, hardwareAcceleration: 'no-preference', latencyMode: 'realtime' },
    { codec, width, height, bitrate, framerate, latencyMode: 'quality' },
  ];
  for (const cfg of candidates) {
    try {
      const res = await VideoEncoder.isConfigSupported(cfg);
      if (res.supported) return cfg;
    } catch {
      // try next
    }
  }
  return { codec, width, height, bitrate, framerate };
}

function waitForEncoderDequeue(encoder: VideoEncoder | AudioEncoder): Promise<void> {
  return new Promise<void>((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      encoder.ondequeue = null;
      resolve();
    };
    const timer = setTimeout(finish, 25);
    encoder.ondequeue = finish;
  });
}

function yieldToUi(): Promise<void> {
  return new Promise<void>((resolve) => setTimeout(resolve, 0));
}

function sanitizeFilename(title: string, ext: string): string {
  const base = title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 48);
  return `${base || 'score'}.${ext}`;
}

export async function exportScoreVideo(
  bridge: EngineBridge,
  config: RenderConfig,
  settings: VideoExportSettings,
  title: string,
  onProgress: (p: ExportProgress) => void,
  signal: AbortSignal
): Promise<ExportResult> {
  const startedAt = performance.now();
  const width = makeEven(settings.width);
  const height = makeEven(settings.height);
  const fps = settings.fps;
  const bitrate = targetBitrate(width, height, fps, settings.quality);
  const plan = await detectCodecPlan({ ...settings, width, height });

  // Apply exact even export dimensions to WASM engine
  const prevConfig = { ...config };
  const exportConfig: RenderConfig = { ...config, width, height };
  bridge.setConfig(exportConfig);

  const scoreDuration = Math.max(0.5, bridge.getDurationSeconds());
  const tailSeconds = 1.25;
  const totalDuration = scoreDuration + tailSeconds;
  const totalFrames = Math.ceil(totalDuration * fps);
  const sampleRate = 48_000;

  try {
    if (plan.mode === 'mediarecorder') {
      return await exportWithMediaRecorder(
        bridge,
        width,
        height,
        fps,
        totalDuration,
        sampleRate,
        plan,
        title,
        startedAt,
        onProgress,
        signal
      );
    }

    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext('2d', { willReadFrequently: false });
    if (!ctx) throw new Error('Could not create 2D canvas context for export.');

    const mp4Target = plan.mode === 'mp4' ? new Mp4Target() : null;
    const webmTarget = plan.mode === 'webm' ? new WebmTarget() : null;

    const mp4Muxer =
      plan.mode === 'mp4' && mp4Target
        ? new Mp4Muxer({
            target: mp4Target,
            video: { codec: 'avc', width, height },
            audio: {
              codec: plan.muxerAudioCodec as 'aac' | 'opus',
              numberOfChannels: 2,
              sampleRate,
            },
            fastStart: 'in-memory',
            firstTimestampBehavior: 'offset',
          })
        : null;

    const webmMuxer =
      plan.mode === 'webm' && webmTarget
        ? new WebmMuxer({
            target: webmTarget,
            video: {
              codec: plan.muxerVideoCodec as 'V_VP9' | 'V_VP8',
              width,
              height,
              frameRate: fps,
            },
            audio: {
              codec: 'A_OPUS',
              numberOfChannels: 2,
              sampleRate,
            },
            firstTimestampBehavior: 'offset',
          })
        : null;

    let encodeError: Error | null = null;

    const videoEncoder = new VideoEncoder({
      output: (chunk, meta) => {
        mp4Muxer?.addVideoChunk(chunk, meta);
        webmMuxer?.addVideoChunk(chunk, meta);
      },
      error: (err) => {
        encodeError = err instanceof Error ? err : new Error(String(err));
      },
    });

    const videoConfig = await pickFastVideoConfig(plan.videoCodec!, width, height, bitrate, fps);
    videoEncoder.configure(videoConfig);

    const audioEncoder = new AudioEncoder({
      output: (chunk, meta) => {
        mp4Muxer?.addAudioChunk(chunk, meta);
        webmMuxer?.addAudioChunk(chunk, meta);
      },
      error: (err) => {
        encodeError = err instanceof Error ? err : new Error(String(err));
      },
    });

    audioEncoder.configure({
      codec: plan.audioCodec!,
      sampleRate,
      numberOfChannels: 2,
      bitrate: 160_000,
    });

    // STAGE 1: Synthesize & encode audio in 4-second planar stereo chunks with time-based yielding
    const totalAudioFrames = Math.ceil(totalDuration * sampleRate);
    bridge.resetAudioRender(sampleRate);
    let audioCursor = 0;
    const audioChunkFrames = sampleRate * 4;
    let lastYieldMs = performance.now();

    while (audioCursor < totalAudioFrames) {
      if (signal.aborted) throw new Error('Export cancelled');
      if (encodeError) throw encodeError;

      const frames = Math.min(audioChunkFrames, totalAudioFrames - audioCursor);
      const planar = bridge.renderAudioChunk(frames);
      const audioBuffer = new Float32Array(planar);

      const audioData = new AudioData({
        format: 'f32-planar',
        sampleRate,
        numberOfFrames: frames,
        numberOfChannels: 2,
        timestamp: Math.round((audioCursor / sampleRate) * 1_000_000),
        data: audioBuffer,
      });
      audioEncoder.encode(audioData);
      audioData.close();

      if (audioEncoder.encodeQueueSize > 12) {
        await waitForEncoderDequeue(audioEncoder);
      }

      audioCursor += frames;
      const now = performance.now();
      if (now - lastYieldMs >= 60 || audioCursor >= totalAudioFrames) {
        const pct = (audioCursor / totalAudioFrames) * 0.18;
        onProgress({
          stage: 'audio',
          label: 'Audio…',
          progress: pct,
          currentFrame: 0,
          totalFrames,
          renderFps: 0,
          etaSeconds: 0,
        });
        await yieldToUi();
        lastYieldMs = performance.now();
      }
    }

    await audioEncoder.flush();
    audioEncoder.close();

    // STAGE 2: Fast direct RGBA VideoFrame encoding (bypassing 2D canvas readback when supported)
    const videoStart = performance.now();
    lastYieldMs = videoStart;
    const frameDurUs = Math.round(1_000_000 / fps);
    const keyframeInterval = Math.max(24, fps * 2);
    let useDirectRgba = true;

    for (let i = 0; i < totalFrames; i++) {
      if (signal.aborted) throw new Error('Export cancelled');
      if (encodeError) throw encodeError;

      const tSec = Math.min(i / fps, scoreDuration);
      const timestamp = Math.round((i * 1_000_000) / fps);
      let frame: VideoFrame;

      if (useDirectRgba) {
        const rgba = bridge.renderFrameRgbaView(tSec);
        try {
          frame = new VideoFrame(rgba.data as BufferSource, {
            format: 'RGBA',
            codedWidth: rgba.width,
            codedHeight: rgba.height,
            timestamp,
            duration: frameDurUs,
          });
        } catch {
          useDirectRgba = false;
          bridge.renderFrameToCanvas(ctx, tSec);
          frame = new VideoFrame(canvas, { timestamp, duration: frameDurUs });
        }
      } else {
        bridge.renderFrameToCanvas(ctx, tSec);
        frame = new VideoFrame(canvas, { timestamp, duration: frameDurUs });
      }

      videoEncoder.encode(frame, { keyFrame: i % keyframeInterval === 0 });
      frame.close();

      // Event-driven backpressure guard (no blind 10ms sleeps)
      if (videoEncoder.encodeQueueSize > 24) {
        await waitForEncoderDequeue(videoEncoder);
      }

      const now = performance.now();
      if (now - lastYieldMs >= 80 || i === totalFrames - 1) {
        const elapsed = (now - videoStart) / 1000;
        const renderFps = elapsed > 0.05 ? (i + 1) / elapsed : 0;
        const remaining = renderFps > 0 ? (totalFrames - i - 1) / renderFps : 0;
        const pct = 0.18 + ((i + 1) / totalFrames) * 0.78;
        onProgress({
          stage: 'video',
          label: `Rendering (${plan.label})…`,
          progress: pct,
          currentFrame: i + 1,
          totalFrames,
          renderFps,
          etaSeconds: remaining,
        });
        await yieldToUi();
        lastYieldMs = performance.now();
      }
    }

    onProgress({
      stage: 'muxing',
      label: 'Finalizing…',
      progress: 0.98,
      currentFrame: totalFrames,
      totalFrames,
      renderFps: 0,
      etaSeconds: 0,
    });

    await videoEncoder.flush();
    videoEncoder.close();

    let buffer: ArrayBuffer;
    if (mp4Muxer && mp4Target) {
      mp4Muxer.finalize();
      buffer = mp4Target.buffer;
    } else if (webmMuxer && webmTarget) {
      webmMuxer.finalize();
      buffer = webmTarget.buffer;
    } else {
      throw new Error('Muxer failed to initialize');
    }

    const blob = new Blob([buffer], { type: plan.mimeType });
    return {
      blob,
      mimeType: plan.mimeType,
      extension: plan.extension,
      codecLabel: plan.label,
      durationMs: performance.now() - startedAt,
      fileSizeBytes: blob.size,
      filename: sanitizeFilename(title, plan.extension),
    };
  } finally {
    // Restore original preview dimensions
    bridge.setConfig(prevConfig);
  }
}

async function exportWithMediaRecorder(
  bridge: EngineBridge,
  width: number,
  height: number,
  fps: number,
  totalDuration: number,
  sampleRate: number,
  plan: DetectedCodecPlan,
  title: string,
  startedAt: number,
  onProgress: (p: ExportProgress) => void,
  signal: AbortSignal
): Promise<ExportResult> {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d')!;

  const audioCtx = new AudioContext({ sampleRate });
  const totalFrames = Math.ceil(totalDuration * sampleRate);
  bridge.resetAudioRender(sampleRate);
  const buffer = audioCtx.createBuffer(2, totalFrames, sampleRate);
  const planar = bridge.renderAudioChunk(totalFrames);
  buffer.getChannelData(0).set(planar.subarray(0, totalFrames));
  buffer.getChannelData(1).set(planar.subarray(totalFrames, totalFrames * 2));

  const dest = audioCtx.createMediaStreamDestination();
  const src = audioCtx.createBufferSource();
  src.buffer = buffer;
  src.connect(dest);

  const canvasStream = canvas.captureStream(fps);
  const combined = new MediaStream([
    ...canvasStream.getVideoTracks(),
    ...dest.stream.getAudioTracks(),
  ]);

  const blobType = plan.mimeType || 'video/webm';
  const recorder = new MediaRecorder(
    combined,
    plan.mimeType ? { mimeType: plan.mimeType } : undefined
  );
  const chunks: BlobPart[] = [];
  recorder.ondataavailable = (ev) => {
    if (ev.data.size > 0) chunks.push(ev.data);
  };

  const donePromise = new Promise<Blob>((resolve, reject) => {
    recorder.onstop = () => resolve(new Blob(chunks, { type: blobType }));
    recorder.onerror = (e) => reject(new Error(`MediaRecorder error: ${String(e)}`));
  });

  await audioCtx.resume();
  recorder.start(250);
  src.start();
  const t0 = performance.now();
  const totalVideoFrames = Math.ceil(totalDuration * fps);

  while ((performance.now() - t0) / 1000 < totalDuration) {
    if (signal.aborted) {
      recorder.stop();
      src.stop();
      await audioCtx.close();
      throw new Error('Export cancelled');
    }
    const elapsed = (performance.now() - t0) / 1000;
    bridge.renderFrameToCanvas(ctx, elapsed);
    onProgress({
      stage: 'video',
      label: `Recording real-time ${plan.extension.toUpperCase()} fallback…`,
      progress: Math.min(0.99, elapsed / totalDuration),
      currentFrame: Math.round(elapsed * fps),
      totalFrames: totalVideoFrames,
      renderFps: fps,
      etaSeconds: Math.max(0, totalDuration - elapsed),
    });
    await new Promise<void>((r) => requestAnimationFrame(() => r()));
  }

  recorder.stop();
  src.stop();
  const blob = await donePromise;
  await audioCtx.close();

  return {
    blob,
    mimeType: blobType,
    extension: plan.extension,
    codecLabel: plan.label,
    durationMs: performance.now() - startedAt,
    fileSizeBytes: blob.size,
    filename: sanitizeFilename(title, plan.extension),
  };
}
