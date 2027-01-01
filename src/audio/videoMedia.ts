import {
  ALL_FORMATS,
  AudioBufferSink,
  AudioBufferSource,
  BlobSource,
  BufferTarget,
  EncodedAudioPacketSource,
  EncodedPacketSink,
  EncodedVideoPacketSource,
  Input,
  MovOutputFormat,
  Mp4OutputFormat,
  Output,
  Quality,
  WebMOutputFormat,
  canEncodeAudio,
  type AudioCodec,
  type InputAudioTrack,
  type VideoCodec,
} from 'mediabunny';

import { encodeWav16Bit, findBufferPeak } from './mixerTypes';

export type MixExportFormat = 'mov' | 'mp4' | 'webm' | 'wav';
export type MixAudioCodecPref = 'auto' | 'pcm-s16' | 'pcm-s24' | 'aac' | 'opus';

export interface VideoAudioTrackInfo {
  index: number;
  id: number;
  codec: string | null;
  sampleRate: number;
  numberOfChannels: number;
  languageCode: string;
}

export interface ImportedVideoInfo {
  file: File;
  formatName: string;
  extension: string;
  durationSec: number;
  width: number;
  height: number;
  displayWidth: number;
  displayHeight: number;
  rotation: number;
  videoCodec: string | null;
  audioTracks: VideoAudioTrackInfo[];
  selectedAudioTrackIndex: number;
  audioBuffer: AudioBuffer;
  hasOriginalAudio: boolean;
  audioDecodeWarning: string | null;
}

export function detectContainerExt(filename: string, mimeType: string): 'mov' | 'mp4' | 'webm' {
  const lower = filename.toLowerCase();
  if (lower.endsWith('.mov') || lower.endsWith('.qt') || mimeType.includes('quicktime')) return 'mov';
  if (lower.endsWith('.webm') || mimeType.includes('webm')) return 'webm';
  return 'mp4';
}

function concatAudioBuffers(chunks: AudioBuffer[], sampleRate: number, maxChannels: number): AudioBuffer {
  let totalFrames = 0;
  for (const b of chunks) totalFrames += b.length;
  const out = new AudioBuffer({
    length: Math.max(1, totalFrames),
    numberOfChannels: Math.max(1, Math.min(2, maxChannels)),
    sampleRate: sampleRate || 48000,
  });

  let offset = 0;
  for (const chunk of chunks) {
    const len = chunk.length;
    if (out.numberOfChannels === 1) {
      out.getChannelData(0).set(chunk.getChannelData(0), offset);
    } else if (chunk.numberOfChannels === 1) {
      const src = chunk.getChannelData(0);
      out.getChannelData(0).set(src, offset);
      out.getChannelData(1).set(src, offset);
    } else {
      out.getChannelData(0).set(chunk.getChannelData(0), offset);
      out.getChannelData(1).set(chunk.getChannelData(1), offset);
    }
    offset += len;
  }
  return out;
}

async function decodeTrackWithMediabunny(
  track: InputAudioTrack,
  totalDurationSec: number,
  onProgress?: (pct: number, label: string) => void
): Promise<AudioBuffer> {
  const sink = new AudioBufferSink(track);
  const chunks: AudioBuffer[] = [];
  let sr = track.sampleRate || 48000;
  let ch = Math.max(1, Math.min(2, track.numberOfChannels || 2));

  let lastPct = -1;
  for await (const wrapped of sink.buffers()) {
    const buf = wrapped.buffer;
    if (!buf || buf.length === 0) continue;
    sr = buf.sampleRate || sr;
    ch = Math.max(ch, Math.min(2, buf.numberOfChannels));
    chunks.push(buf);

    if (onProgress && totalDurationSec > 0) {
      const pct = Math.min(98, Math.round(((wrapped.timestamp + wrapped.duration) / totalDurationSec) * 100));
      if (pct >= lastPct + 3) {
        lastPct = pct;
        onProgress(pct, `Decoding audio ${pct}%`);
      }
    }
  }

  if (chunks.length === 0) {
    throw new Error('No decodable audio samples found in track');
  }
  return concatAudioBuffers(chunks, sr, ch);
}

async function decodeFallbackWithWebAudio(file: File): Promise<AudioBuffer> {
  const ctx = new AudioContext();
  try {
    const ab = await file.arrayBuffer();
    return await ctx.decodeAudioData(ab);
  } finally {
    void ctx.close();
  }
}

export async function importVideoFile(
  file: File,
  audioTrackIndex = 0,
  onProgress?: (pct: number, label: string) => void
): Promise<ImportedVideoInfo> {
  onProgress?.(5, 'Reading video…');
  const input = new Input({
    source: new BlobSource(file),
    formats: ALL_FORMATS,
  });

  try {
    const format = await input.getFormat();
    const videoTrack = await input.getPrimaryVideoTrack();
    if (!videoTrack) {
      throw new Error('No video track found in file');
    }

    const durationSec = await input.computeDuration();
    const rotation = await videoTrack.getRotation();
    const width = videoTrack.codedWidth;
    const height = videoTrack.codedHeight;
    const displayWidth = videoTrack.displayWidth;
    const displayHeight = videoTrack.displayHeight;
    const videoCodec = videoTrack.codec;

    const rawAudioTracks = await input.getAudioTracks();
    const audioTracks: VideoAudioTrackInfo[] = rawAudioTracks.map((t, i) => ({
      index: i,
      id: t.id,
      codec: t.codec,
      sampleRate: t.sampleRate,
      numberOfChannels: t.numberOfChannels,
      languageCode: t.languageCode || '',
    }));

    const selectedIdx = audioTracks.length > 0 ? Math.max(0, Math.min(audioTracks.length - 1, audioTrackIndex)) : 0;
    let audioBuffer: AudioBuffer;
    let hasOriginalAudio = false;
    let audioDecodeWarning: string | null = null;

    if (rawAudioTracks.length > 0) {
      const targetTrack = rawAudioTracks[selectedIdx];
      try {
        audioBuffer = await decodeTrackWithMediabunny(targetTrack, durationSec, onProgress);
        if (findBufferPeak(audioBuffer) < 1e-5) {
          try {
            const fb = await decodeFallbackWithWebAudio(file);
            if (findBufferPeak(fb) >= 1e-5) {
              audioBuffer = fb;
            }
          } catch {
            // keep original decoded buffer
          }
        }
        hasOriginalAudio = true;
      } catch (err) {
        onProgress?.(50, 'Trying fallback decoder…');
        try {
          audioBuffer = await decodeFallbackWithWebAudio(file);
          hasOriginalAudio = true;
        } catch (fallbackErr) {
          audioDecodeWarning = `Audio codec (${targetTrack.codec ?? 'unknown'}) unsupported — playing video audio directly`;
          console.warn('Audio decode failed:', err, fallbackErr);
          const sr = targetTrack.sampleRate || 48000;
          audioBuffer = new AudioBuffer({
            length: Math.max(1, Math.round(Math.max(0.1, durationSec) * sr)),
            numberOfChannels: 2,
            sampleRate: sr,
          });
        }
      }
    } else {
      audioBuffer = new AudioBuffer({
        length: Math.max(1, Math.round(Math.max(0.1, durationSec) * 48000)),
        numberOfChannels: 2,
        sampleRate: 48000,
      });
    }

    onProgress?.(100, 'Ready');
    return {
      file,
      formatName: format.name,
      extension: detectContainerExt(file.name, file.type),
      durationSec: Math.max(durationSec, audioBuffer.duration),
      width,
      height,
      displayWidth,
      displayHeight,
      rotation,
      videoCodec,
      audioTracks,
      selectedAudioTrackIndex: selectedIdx,
      audioBuffer,
      hasOriginalAudio,
      audioDecodeWarning,
    };
  } finally {
    input.dispose();
  }
}

export async function decodeExternalAudioFile(file: File): Promise<AudioBuffer> {
  // Try mediabunny first (supports WAV, MP3, FLAC, OGG, M4A, MOV audio, etc.), fallback to Web Audio
  try {
    const input = new Input({
      source: new BlobSource(file),
      formats: ALL_FORMATS,
    });
    try {
      const track = await input.getPrimaryAudioTrack();
      if (track) {
        const dur = await input.computeDuration();
        return await decodeTrackWithMediabunny(track, dur);
      }
    } finally {
      input.dispose();
    }
  } catch {
    // Fallback below
  }
  return await decodeFallbackWithWebAudio(file);
}

export async function chooseOutputAudioCodec(
  format: Exclude<MixExportFormat, 'wav'>,
  pref: MixAudioCodecPref,
  sampleRate: number,
  numberOfChannels: number
): Promise<{ codec: AudioCodec; label: string; isPcm: boolean }> {
  const candidates: AudioCodec[] = [];

  if (pref !== 'auto') {
    candidates.push(pref);
  }

  if (format === 'webm') {
    candidates.push('opus');
  } else if (format === 'mp4') {
    // MP4: prefer AAC, then Opus (ipcm PCM in MP4 fails/stalls in Chrome, Safari, iOS Photos, and QuickTime)
    candidates.push('aac', 'opus', 'pcm-s16');
  } else {
    // MOV: prefer AAC when WebCodecs can encode it, otherwise universal QuickTime PCM (sowt)
    candidates.push('aac', 'pcm-s16', 'opus');
  }

  const seen = new Set<AudioCodec>();
  for (const codec of candidates) {
    if (seen.has(codec)) continue;
    seen.add(codec);
    if (format === 'webm' && codec !== 'opus') continue;

    if (codec === 'pcm-s16' || codec === 'pcm-s24') {
      return {
        codec,
        label: codec === 'pcm-s24' ? 'PCM 24-bit' : 'PCM 16-bit',
        isPcm: true,
      };
    }

    try {
      const ok = await canEncodeAudio(codec, {
        sampleRate,
        numberOfChannels,
      });
      if (ok) {
        const label = codec === 'aac' ? 'AAC' : codec === 'opus' ? 'Opus' : codec.toUpperCase();
        return { codec, label, isPcm: false };
      }
    } catch {
      // try next
    }
  }

  // Guaranteed fallback for MOV/MP4
  if (format === 'webm') {
    throw new Error('Browser cannot encode Opus audio for WebM export — choose MOV or MP4');
  }
  return { codec: 'pcm-s16', label: 'PCM 16-bit', isPcm: true };
}

function sliceAudioBuffer(buffer: AudioBuffer, startFrame: number, endFrame: number): AudioBuffer {
  const len = Math.max(1, endFrame - startFrame);
  const out = new AudioBuffer({
    length: len,
    numberOfChannels: buffer.numberOfChannels,
    sampleRate: buffer.sampleRate,
  });
  for (let c = 0; c < buffer.numberOfChannels; c++) {
    out.getChannelData(c).set(buffer.getChannelData(c).subarray(startFrame, endFrame), 0);
  }
  return out;
}

export interface ExportVideoAudioResult {
  blob: Blob;
  filename: string;
  mimeType: string;
  codecSummary: string;
  sizeBytes: number;
}

export async function exportVideoWithMixedAudio(opts: {
  sourceFile: File;
  mixedBuffer: AudioBuffer;
  format: MixExportFormat;
  audioCodecPref: MixAudioCodecPref;
  copyOriginalAudioTrackIndex?: number;
  onProgress?: (pct: number, stage: string) => void;
  signal?: AbortSignal;
}): Promise<ExportVideoAudioResult> {
  const { sourceFile, mixedBuffer, format, audioCodecPref, copyOriginalAudioTrackIndex, onProgress, signal } = opts;
  const baseName = sourceFile.name.replace(/\.[^.]+$/, '') || 'mixed-video';

  if (format === 'wav') {
    onProgress?.(60, 'Encoding WAV…');
    const blob = encodeWav16Bit(mixedBuffer);
    onProgress?.(100, 'Done');
    return {
      blob,
      filename: `${baseName}-mix.wav`,
      mimeType: 'audio/wav',
      codecSummary: 'WAV (PCM 16-bit)',
      sizeBytes: blob.size,
    };
  }

  signal?.throwIfAborted();
  onProgress?.(12, 'Inspecting video stream…');

  const input = new Input({
    source: new BlobSource(sourceFile),
    formats: ALL_FORMATS,
  });

  try {
    const videoTrack = await input.getPrimaryVideoTrack();
    if (!videoTrack || !videoTrack.codec) {
      throw new Error('Could not read video stream for muxing');
    }

    const durationSec = await input.computeDuration();
    const outFormat =
      format === 'mov'
        ? new MovOutputFormat({ fastStart: 'in-memory' })
        : format === 'webm'
          ? new WebMOutputFormat()
          : new Mp4OutputFormat({ fastStart: 'in-memory' });

    const supportedVideo = outFormat.getSupportedVideoCodecs();
    if (!supportedVideo.includes(videoTrack.codec as VideoCodec)) {
      throw new Error(
        `Video codec "${videoTrack.codec}" cannot be copied into .${format} — switch Format to MOV`
      );
    }

    const audioTracks = await input.getAudioTracks();
    const rawCopyTrack =
      copyOriginalAudioTrackIndex !== undefined && audioTracks[copyOriginalAudioTrackIndex]
        ? audioTracks[copyOriginalAudioTrackIndex]
        : null;
    const supportedAudio = outFormat.getSupportedAudioCodecs();
    const copyAudioTrack =
      rawCopyTrack && rawCopyTrack.codec && supportedAudio.includes(rawCopyTrack.codec as AudioCodec)
        ? rawCopyTrack
        : null;
    if (copyOriginalAudioTrackIndex !== undefined && rawCopyTrack && !copyAudioTrack) {
      throw new Error(
        `Original audio codec "${rawCopyTrack.codec ?? 'unknown'}" cannot be copied into .${format} — switch Format to MOV`
      );
    }

    const chosenAudio = copyAudioTrack
      ? {
          codec: copyAudioTrack.codec as AudioCodec,
          label: `${(copyAudioTrack.codec ?? 'audio').toUpperCase()} copy`,
          isPcm: false,
        }
      : await chooseOutputAudioCodec(
          format,
          audioCodecPref,
          mixedBuffer.sampleRate,
          mixedBuffer.numberOfChannels
        );

    const target = new BufferTarget();
    const output = new Output({
      format: outFormat,
      target,
    });

    const videoSource = new EncodedVideoPacketSource(videoTrack.codec as VideoCodec);
    const transformationMatrix = await videoTrack.getTransformationMatrix();
    const rotation = await videoTrack.getRotation();
    const hasFlip = await videoTrack.getFlip();

    output.addVideoTrack(videoSource, {
      rotation,
      flip: hasFlip,
      ...(transformationMatrix && outFormat.supportsVideoTransformationMetadata
        ? { transformationMatrix }
        : {}),
    });

    const copyAudioSource = copyAudioTrack
      ? new EncodedAudioPacketSource(copyAudioTrack.codec as AudioCodec)
      : null;
    const encodedAudioSource = copyAudioTrack
      ? null
      : new AudioBufferSource(
          chosenAudio.isPcm
            ? { codec: chosenAudio.codec }
            : {
                codec: chosenAudio.codec,
                quality: new Quality('high'),
              }
        );
    output.addAudioTrack((copyAudioSource ?? encodedAudioSource)!, {
      languageCode: copyAudioTrack?.languageCode || 'und',
    });

    await output.start();

    // 1. Copy encoded video packets verbatim (zero re-encoding, preserves exact quality!)
    onProgress?.(20, 'Copying video…');
    const decoderConfig = await videoTrack.getDecoderConfig();
    const packetSink = new EncodedPacketSink(videoTrack);
    let isFirst = true;
    let lastPct = 20;
    for await (const packet of packetSink.packets()) {
      signal?.throwIfAborted();
      if (isFirst) {
        await videoSource.add(packet, decoderConfig ? { decoderConfig } : undefined);
        isFirst = false;
      } else {
        await videoSource.add(packet);
      }
      if (durationSec > 0) {
        const pct = 20 + Math.min(48, Math.round((packet.timestamp / durationSec) * 48));
        if (pct >= lastPct + 3) {
          lastPct = pct;
          onProgress?.(pct, 'Copying video…');
        }
      }
    }
    videoSource.close();

    // 2. Copy original encoded audio packets OR encode & mux the mixed AudioBuffer
    if (copyAudioTrack && copyAudioSource) {
      onProgress?.(70, `Copying ${chosenAudio.label}…`);
      const audioDecCfg = await copyAudioTrack.getDecoderConfig();
      const audioPacketSink = new EncodedPacketSink(copyAudioTrack);
      let isFirstAudio = true;
      for await (const packet of audioPacketSink.packets()) {
        signal?.throwIfAborted();
        if (isFirstAudio) {
          await copyAudioSource.add(packet, audioDecCfg ? { decoderConfig: audioDecCfg } : undefined);
          isFirstAudio = false;
        } else {
          await copyAudioSource.add(packet);
        }
      }
      copyAudioSource.close();
      onProgress?.(95, `Copying ${chosenAudio.label}…`);
    } else if (encodedAudioSource) {
      onProgress?.(70, `Encoding ${chosenAudio.label}…`);
      const chunkFrames = mixedBuffer.sampleRate * 2;
      const totalFrames = mixedBuffer.length;
      for (let pos = 0; pos < totalFrames; pos += chunkFrames) {
        signal?.throwIfAborted();
        const end = Math.min(totalFrames, pos + chunkFrames);
        const slice = pos === 0 && end === totalFrames ? mixedBuffer : sliceAudioBuffer(mixedBuffer, pos, end);
        await encodedAudioSource.add(slice);
        const pct = 70 + Math.min(25, Math.round((end / totalFrames) * 25));
        onProgress?.(pct, `Encoding ${chosenAudio.label}…`);
      }
      encodedAudioSource.close();
    }

    onProgress?.(97, 'Finalizing…');
    await output.finalize();

    if (!target.buffer) {
      throw new Error('Export produced an empty buffer');
    }

    const mimeType = outFormat.mimeType;
    const ext = outFormat.fileExtension;
    const blob = new Blob([target.buffer], { type: mimeType });
    onProgress?.(100, 'Done');

    return {
      blob,
      filename: `${baseName}-mix${ext}`,
      mimeType,
      codecSummary: `${ext.slice(1).toUpperCase()} (${videoTrack.codec.toUpperCase()} copy + ${chosenAudio.label})`,
      sizeBytes: blob.size,
    };
  } finally {
    input.dispose();
  }
}
