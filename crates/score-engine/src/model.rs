use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClefType {
    Treble,
    Bass,
    Alto,
    Tenor,
    Percussion,
}

impl ClefType {
    /// Diatonic pitch (C4 = 28) sitting on the middle staff line (line 2, 0-indexed bottom to top).
    pub fn middle_line_diatonic(self) -> i32 {
        match self {
            ClefType::Treble => 34,     // B4 (4*7 + 6)
            ClefType::Bass => 22,       // D3 (3*7 + 1)
            ClefType::Alto => 28,       // C4 (4*7 + 0)
            ClefType::Tenor => 26,      // A3 (3*7 + 5)
            ClefType::Percussion => 34, // Same visual spacing as treble
        }
    }

    /// Standard key-signature accidental positions in staff steps from bottom line (line 0 = 0, top line = 8).
    /// Returns step offsets (in half-spaces, where 2 = one staff line).
    pub fn key_sig_sharp_steps(self) -> [i32; 7] {
        // F#, C#, G#, D#, A#, E#, B#
        match self {
            ClefType::Treble | ClefType::Percussion => [8, 5, 9, 6, 3, 7, 4],
            ClefType::Bass => [6, 3, 7, 4, 1, 5, 2],
            ClefType::Alto => [7, 4, 8, 5, 2, 6, 3],
            ClefType::Tenor => [2, 6, 3, 7, 4, 8, 5],
        }
    }

    pub fn key_sig_flat_steps(self) -> [i32; 7] {
        // Bb, Eb, Ab, Db, Gb, Cb, Fb
        match self {
            ClefType::Treble | ClefType::Percussion => [4, 7, 3, 6, 2, 5, 1],
            ClefType::Bass => [2, 5, 1, 4, 0, 3, -1],
            ClefType::Alto => [3, 6, 2, 5, 1, 4, 0],
            ClefType::Tenor => [5, 8, 4, 7, 3, 6, 2],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DurationType {
    Long,
    Breve,
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
    SixtyFourth,
    OneTwentyEighth,
}

impl DurationType {
    pub fn from_musescore(s: &str) -> Self {
        match s.trim() {
            "long" => Self::Long,
            "breve" => Self::Breve,
            "whole" => Self::Whole,
            "half" => Self::Half,
            "quarter" => Self::Quarter,
            "eighth" => Self::Eighth,
            "16th" => Self::Sixteenth,
            "32nd" => Self::ThirtySecond,
            "64th" => Self::SixtyFourth,
            "128th" => Self::OneTwentyEighth,
            _ => Self::Quarter,
        }
    }

    /// Length relative to a quarter note.
    pub fn quarter_factor(self) -> f64 {
        match self {
            Self::Long => 16.0,
            Self::Breve => 8.0,
            Self::Whole => 4.0,
            Self::Half => 2.0,
            Self::Quarter => 1.0,
            Self::Eighth => 0.5,
            Self::Sixteenth => 0.25,
            Self::ThirtySecond => 0.125,
            Self::SixtyFourth => 0.0625,
            Self::OneTwentyEighth => 0.03125,
        }
    }

    pub fn beam_count(self) -> u8 {
        match self {
            Self::Eighth => 1,
            Self::Sixteenth => 2,
            Self::ThirtySecond => 3,
            Self::SixtyFourth | Self::OneTwentyEighth => 4,
            _ => 0,
        }
    }

    pub fn is_filled_head(self) -> bool {
        !matches!(self, Self::Long | Self::Breve | Self::Whole | Self::Half)
    }

    pub fn has_stem(self) -> bool {
        !matches!(self, Self::Long | Self::Breve | Self::Whole)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BarlineType {
    Normal,
    Double,
    Final,
    RepeatStart,
    RepeatEnd,
    RepeatBoth,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteArticulation {
    pub staccato: bool,
    pub staccatissimo: bool,
    pub tenuto: bool,
    pub accent: bool,
    pub marcato: bool,
    pub slur_start: bool,
    pub slur_in: bool,
    pub slur_end: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteEvent {
    pub midi_pitch: u8,
    pub tpc: i32,
    pub diatonic_pos: i32,
    pub accidental_from_tpc: i8,
    pub explicit_accidental: Option<i8>,
    pub tie_start: bool,
    pub tie_stop: bool,
    pub velocity: u8,
    pub is_percussion_cross: bool,
    #[serde(default)]
    pub articulation: NoteArticulation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum StaffEvent {
    Chord {
        tick: u32,
        duration_ticks: u32,
        duration_type: DurationType,
        dots: u8,
        voice: u8,
        is_grace: bool,
        notes: Vec<NoteEvent>,
        stem_dir: i8, // 0 = auto, 1 = up, -1 = down
    },
    Rest {
        tick: u32,
        duration_ticks: u32,
        duration_type: DurationType,
        dots: u8,
        voice: u8,
        is_measure_rest: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Measure {
    pub index: usize,
    pub start_tick: u32,
    pub duration_ticks: u32,
    pub time_sig: Option<(u32, u32)>,
    pub key_sig: Option<i8>,
    pub clef_changes: Vec<(u32, ClefType)>,
    pub events: Vec<StaffEvent>,
    pub dynamics: Vec<(u32, String, u8)>,
    pub has_start_repeat: bool,
    pub has_end_repeat: bool,
    pub barline_type: BarlineType,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Staff {
    pub id: usize,
    pub part_index: usize,
    pub initial_clef: ClefType,
    pub measures: Vec<Measure>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Part {
    pub index: usize,
    pub name: String,
    pub short_name: String,
    pub staff_indices: Vec<usize>,
    pub gm_program: u8,
    pub bank_msb: u8,
    pub bank_lsb: u8,
    pub volume: f32,
    pub pan: f32,
    pub is_percussion: bool,
    pub visible: bool,
    pub muted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempoEvent {
    pub tick: u32,
    pub bpm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hairpin {
    pub part_index: usize,
    pub staff_index: usize,
    pub start_tick: u32,
    pub end_tick: u32,
    pub is_crescendo: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DynamicPoint {
    pub part_index: usize,
    pub staff_index: usize,
    pub tick: u32,
    pub level: f32,
    pub is_fp: bool,
    pub is_sfz: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PedalSpan {
    pub part_index: usize,
    pub start_tick: u32,
    pub end_tick: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoundNote {
    pub start_tick: u32,
    pub end_tick: u32,
    pub start_sec: f64,
    pub end_sec: f64,
    pub part_index: usize,
    pub staff_index: usize,
    pub midi_pitch: u8,
    pub diatonic_pos: i32,
    pub velocity: u8,
    pub is_percussion: bool,
    #[serde(default)]
    pub articulation: NoteArticulation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TieLink {
    pub staff_index: usize,
    pub midi_pitch: u8,
    pub diatonic_pos: i32,
    pub start_tick: u32,
    pub end_tick: u32,
    pub voice: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Score {
    pub title: String,
    pub subtitle: String,
    pub composer: String,
    pub division: u32,
    pub parts: Vec<Part>,
    pub staves: Vec<Staff>,
    pub tempo_events: Vec<TempoEvent>,
    pub total_ticks: u32,
    pub total_seconds: f64,
    pub sound_notes: Vec<SoundNote>,
    pub ties: Vec<TieLink>,
    #[serde(default)]
    pub hairpins: Vec<Hairpin>,
    #[serde(default)]
    pub dynamic_points: Vec<DynamicPoint>,
    #[serde(default)]
    pub pedal_spans: Vec<PedalSpan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeId {
    ConcertIvory,
    StudioCrisp,
    MidnightScore,
    ClassicSepia,
}

impl Default for ThemeId {
    fn default() -> Self {
        Self::ConcertIvory
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplayMode {
    Page,
    Scroll,
}

impl Default for DisplayMode {
    fn default() -> Self {
        Self::Page
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderConfig {
    pub width: u32,
    pub height: u32,
    pub theme: ThemeId,
    pub display_mode: DisplayMode,
    pub measures_per_screen: u32,
    pub staff_scale: f32,
    pub measure_spacing: f32,
    pub playhead_ratio: f32,
    pub tempo_multiplier: f32,
    pub show_header: bool,
    pub show_part_names: bool,
    pub show_measure_numbers: bool,
    pub show_active_highlight: bool,
    pub show_progress_bar: bool,
    pub show_dynamics: bool,
    pub show_clef_divider: bool,
    pub expressive_audio: bool,
    pub reverb_amount: f32,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            theme: ThemeId::ConcertIvory,
            display_mode: DisplayMode::Page,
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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartSummary {
    pub index: usize,
    pub name: String,
    pub short_name: String,
    pub gm_program: u8,
    pub is_percussion: bool,
    pub visible: bool,
    pub muted: bool,
    pub volume: f32,
    pub staff_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreMetadata {
    pub title: String,
    pub subtitle: String,
    pub composer: String,
    pub duration_seconds: f64,
    pub measure_count: usize,
    pub initial_bpm: f64,
    pub initial_time_sig: (u32, u32),
    pub initial_key_sig: i8,
    pub parts: Vec<PartSummary>,
}
