export type ThemeId = 'ConcertIvory' | 'StudioCrisp' | 'MidnightScore' | 'ClassicSepia';

export type DisplayMode = 'Page' | 'Scroll';

export type OrientationId = 'landscape' | 'portrait' | 'square' | 'classic' | 'custom';

export type QualityId = 'standard' | 'high' | 'studio';

export interface RenderConfig {
  width: number;
  height: number;
  theme: ThemeId;
  display_mode: DisplayMode;
  measures_per_screen: number;
  staff_scale: number;
  measure_spacing: number;
  playhead_ratio: number;
  tempo_multiplier: number;
  show_header: boolean;
  show_part_names: boolean;
  show_measure_numbers: boolean;
  show_active_highlight: boolean;
  show_progress_bar: boolean;
  show_dynamics: boolean;
  show_clef_divider: boolean;
  expressive_audio: boolean;
  reverb_amount: number;
}

export interface PartSummary {
  index: number;
  name: string;
  short_name: string;
  gm_program: number;
  is_percussion: boolean;
  visible: boolean;
  muted: boolean;
  volume: number;
  staff_count: number;
}

export interface ScoreMetadata {
  title: string;
  subtitle: string;
  composer: string;
  duration_seconds: number;
  measure_count: number;
  initial_bpm: number;
  initial_time_sig: [number, number];
  initial_key_sig: number;
  parts: PartSummary[];
}

export interface SoundFontInfo {
  name: string;
  preset_count: number;
  size_bytes: number;
  isCustom?: boolean;
}

export interface VideoExportSettings {
  width: number;
  height: number;
  fps: number;
  quality: QualityId;
}

export interface ExportProgress {
  stage: 'audio' | 'video' | 'muxing';
  label: string;
  progress: number; // 0..1
  currentFrame: number;
  totalFrames: number;
  renderFps: number;
  etaSeconds: number;
}

export interface ExportResult {
  blob: Blob;
  mimeType: string;
  extension: string;
  codecLabel: string;
  durationMs: number;
  fileSizeBytes: number;
  filename: string;
}

export const GM_INSTRUMENTS: ReadonlyArray<string> = [
  'Acoustic Grand Piano', 'Bright Acoustic Piano', 'Electric Grand Piano', 'Honky-tonk Piano',
  'Electric Piano 1', 'Electric Piano 2', 'Harpsichord', 'Clavinet',
  'Celesta', 'Glockenspiel', 'Music Box', 'Vibraphone',
  'Marimba', 'Xylophone', 'Tubular Bells', 'Dulcimer',
  'Drawbar Organ', 'Percussive Organ', 'Rock Organ', 'Church Organ',
  'Reed Organ', 'Accordion', 'Harmonica', 'Tango Accordion',
  'Acoustic Guitar (nylon)', 'Acoustic Guitar (steel)', 'Electric Guitar (jazz)', 'Electric Guitar (clean)',
  'Electric Guitar (muted)', 'Overdriven Guitar', 'Distortion Guitar', 'Guitar Harmonics',
  'Acoustic Bass', 'Electric Bass (finger)', 'Electric Bass (pick)', 'Fretless Bass',
  'Slap Bass 1', 'Slap Bass 2', 'Synth Bass 1', 'Synth Bass 2',
  'Violin', 'Viola', 'Cello', 'Contrabass',
  'Tremolo Strings', 'Pizzicato Strings', 'Orchestral Harp', 'Timpani',
  'String Ensemble 1', 'String Ensemble 2', 'Synth Strings 1', 'Synth Strings 2',
  'Choir Aahs', 'Voice Oohs', 'Synth Choir', 'Orchestra Hit',
  'Trumpet', 'Trombone', 'Tuba', 'Muted Trumpet',
  'French Horn', 'Brass Section', 'Synth Brass 1', 'Synth Brass 2',
  'Soprano Sax', 'Alto Sax', 'Tenor Sax', 'Baritone Sax',
  'Oboe', 'English Horn', 'Bassoon', 'Clarinet',
  'Piccolo', 'Flute', 'Recorder', 'Pan Flute',
  'Blown Bottle', 'Shakuhachi', 'Whistle', 'Ocarina',
  'Lead 1 (square)', 'Lead 2 (sawtooth)', 'Lead 3 (calliope)', 'Lead 4 (chiff)',
  'Lead 5 (charang)', 'Lead 6 (voice)', 'Lead 7 (fifths)', 'Lead 8 (bass + lead)',
  'Pad 1 (new age)', 'Pad 2 (warm)', 'Pad 3 (polysynth)', 'Pad 4 (choir)',
  'Pad 5 (bowed)', 'Pad 6 (metallic)', 'Pad 7 (halo)', 'Pad 8 (sweep)',
  'FX 1 (rain)', 'FX 2 (soundtrack)', 'FX 3 (crystal)', 'FX 4 (atmosphere)',
  'FX 5 (brightness)', 'FX 6 (goblins)', 'FX 7 (echoes)', 'FX 8 (sci-fi)',
  'Sitar', 'Banjo', 'Shamisen', 'Koto',
  'Kalimba', 'Bagpipe', 'Fiddle', 'Shanai',
  'Tinkle Bell', 'Agogo', 'Steel Drums', 'Woodblock',
  'Taiko Drum', 'Melodic Tom', 'Synth Drum', 'Reverse Cymbal',
  'Guitar Fret Noise', 'Breath Noise', 'Seashore', 'Bird Tweet',
  'Telephone Ring', 'Helicopter', 'Applause', 'Gunshot',
];

export const DEFAULT_CONFIG: RenderConfig = {
  width: 1280,
  height: 720,
  theme: 'ConcertIvory',
  display_mode: 'Page',
  measures_per_screen: 4,
  staff_scale: 1.0,
  measure_spacing: 1.0,
  playhead_ratio: 0.28,
  tempo_multiplier: 1.0,
  show_header: true,
  show_part_names: true,
  show_measure_numbers: true,
  show_active_highlight: true,
  show_progress_bar: true,
  show_dynamics: true,
  show_clef_divider: false,
  expressive_audio: true,
  reverb_amount: 0.35,
};
