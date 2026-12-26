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

export type DurationType =
  | 'Long'
  | 'Breve'
  | 'Whole'
  | 'Half'
  | 'Quarter'
  | 'Eighth'
  | 'Sixteenth'
  | 'ThirtySecond'
  | 'SixtyFourth'
  | 'OneTwentyEighth';

export type ClefType = 'Treble' | 'Bass' | 'Alto' | 'Tenor' | 'Percussion';

export interface EditableNote {
  midi_pitch: number;
  explicit_accidental?: number | null;
  tie_start?: boolean;
  tie_stop?: boolean;
}

export interface EditableEvent {
  is_rest: boolean;
  duration_type: DurationType;
  dots: number;
  is_measure_rest?: boolean;
  notes: EditableNote[];
}

export interface EditableMeasure {
  events: EditableEvent[];
}

export interface EditableStaff {
  part_index: number;
  clef: ClefType;
  measures: EditableMeasure[];
}

export interface EditablePart {
  name: string;
  short_name: string;
  gm_program: number;
  is_percussion?: boolean;
}

export interface EditableScore {
  title: string;
  subtitle: string;
  composer: string;
  bpm: number;
  key_sig: number;
  time_sig_num: number;
  time_sig_den: number;
  parts: EditablePart[];
  staves: EditableStaff[];
}

export interface OmrOverlayBox {
  x: number;
  y: number;
  w: number;
  h: number;
  kind: 'staff' | 'barline' | 'note' | 'rest' | 'accidental';
  label?: string;
}

export interface OmrStats {
  staves_detected: number;
  systems_detected: number;
  measures_detected: number;
  notes_detected: number;
  rests_detected: number;
  deskew_deg: number;
}

export interface OmrResult {
  score: EditableScore;
  overlays: OmrOverlayBox[];
  stats: OmrStats;
}

export interface EditorLayoutEvent {
  staff_index: number;
  measure_index: number;
  event_index: number;
  note_index: number;
  x: number;
  y: number;
  is_rest: boolean;
  midi_pitch: number;
}

export interface EditorLayoutMap {
  width: number;
  height: number;
  staff_space: number;
  page_index: number;
  page_count: number;
  start_measure: number;
  end_measure: number;
  staves: Array<{
    staff_index: number;
    part_index: number;
    top_y: number;
    bottom_y: number;
    mid_diatonic: number;
    clef: ClefType;
  }>;
  measures: Array<{
    measure_index: number;
    x: number;
    w: number;
  }>;
  events: EditorLayoutEvent[];
}
