use std::f64::consts::TAU;
use std::io::Cursor;
use std::sync::Arc;

use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::dsp::{soft_limit, ConcertHallReverb, InstrumentChannelDsp, InstrumentFamily};
use crate::model::{NoteArticulation, Score, SoundNote};
use crate::parser::tick_to_sec_raw;

const BLOCK: usize = 64;
const CTRL_STEP_SEC: f64 = 0.010; // 100 Hz continuous phrasing / vibrato
const MACRO_STEP_SEC: f64 = 0.025; // 40 Hz macro dynamic curve for piano/plucked/ensemble
const PB_CENTER: i32 = 8192;
const PB_UNITS_PER_CENT: f64 = 8192.0 / 200.0; // GM default ±2 semitone pitch bend range

#[derive(Debug, Clone)]
enum PartMidiKind {
    Expression14 { value: i32 },
    PitchBend14 { value: i32 },
    Brightness { value: f32 },
    HoldPedal { down: bool },
    NoteOff { key: u8 },
    NoteOn { key: u8, velocity: u8 },
}

impl PartMidiKind {
    fn sort_order(&self) -> u8 {
        match self {
            Self::HoldPedal { down: false } => 0,
            Self::NoteOff { .. } => 1,
            Self::Expression14 { .. } | Self::PitchBend14 { .. } | Self::Brightness { .. } => 2,
            Self::HoldPedal { down: true } => 3,
            Self::NoteOn { .. } => 4,
        }
    }
}

#[derive(Debug, Clone)]
struct PartMidiEvent {
    time_sec: f64,
    kind: PartMidiKind,
}

#[derive(Debug, Clone)]
struct FallbackVoice {
    freq: f32,
    phase: f32,
    key: u8,
    velocity: f32,
    gain: f32,
    age: f32,
    releasing: bool,
    release_level: f32,
    family: InstrumentFamily,
}

struct PartRenderState {
    channel: i32,
    family: InstrumentFamily,
    is_percussion: bool,
    volume: f32,
    pan: f32,
    reverb_send: f32,
    synth: Option<Synthesizer>,
    events: Vec<PartMidiEvent>,
    cursor: usize,
    dsp: InstrumentChannelDsp,
    target_brightness: f32,
    // Fallback pure-Rust synth state when no SF2 is loaded
    fallback_voices: Vec<FallbackVoice>,
    fallback_expr: f32,
    fallback_bend_semitones: f32,
    fallback_pedal: bool,
    // Reusable block scratch buffers (zero per-block heap allocation)
    buf_l: [f32; BLOCK],
    buf_r: [f32; BLOCK],
}

#[derive(Clone)]
struct BowEvent<'a> {
    start_sec: f64,
    end_sec: f64,
    notes: Vec<&'a SoundNote>,
    articulation: NoteArticulation,
    is_chord: bool,
    gap_after: f64,
    is_final: bool,
    is_phrase_end: bool,
    is_legato: bool,
    is_fp: bool,
    is_sfz: bool,
}

struct TimedDynamic {
    time_sec: f64,
    level: f32,
    is_fp: bool,
    is_sfz: bool,
}

struct TimedHairpin {
    start_sec: f64,
    end_sec: f64,
    is_crescendo: bool,
}

struct PartExpressionCurve {
    dynamics: Vec<TimedDynamic>,
    hairpins: Vec<TimedHairpin>,
}

impl PartExpressionCurve {
    fn from_score(score: &Score, part_index: usize, mult: f64) -> Self {
        let mut dynamics: Vec<TimedDynamic> = score
            .dynamic_points
            .iter()
            .filter(|d| d.part_index == part_index)
            .map(|d| TimedDynamic {
                time_sec: (tick_to_sec_raw(d.tick, score.division, &score.tempo_events) / mult).max(0.0),
                level: d.level.clamp(0.16, 1.0),
                is_fp: d.is_fp,
                is_sfz: d.is_sfz,
            })
            .collect();
        dynamics.sort_by(|a, b| a.time_sec.partial_cmp(&b.time_sec).unwrap_or(std::cmp::Ordering::Equal));

        let mut hairpins: Vec<TimedHairpin> = score
            .hairpins
            .iter()
            .filter(|h| h.part_index == part_index)
            .map(|h| {
                let s = (tick_to_sec_raw(h.start_tick, score.division, &score.tempo_events) / mult).max(0.0);
                let e = (tick_to_sec_raw(h.end_tick, score.division, &score.tempo_events) / mult).max(s + 0.05);
                TimedHairpin {
                    start_sec: s,
                    end_sec: e,
                    is_crescendo: h.is_crescendo,
                }
            })
            .collect();
        hairpins.sort_by(|a, b| a.start_sec.partial_cmp(&b.start_sec).unwrap_or(std::cmp::Ordering::Equal));

        Self { dynamics, hairpins }
    }

    fn base_level_at(&self, t: f64) -> f32 {
        // Find most recent dynamic mark before or at t
        let mut anchor = 0.72f32;
        let mut anchor_idx: Option<usize> = None;
        for (i, d) in self.dynamics.iter().enumerate() {
            if d.time_sec <= t + 0.004 {
                anchor = if d.is_fp { 0.48 } else { d.level };
                anchor_idx = Some(i);
            } else {
                break;
            }
        }

        // Check if t is inside a hairpin
        for hp in &self.hairpins {
            if t >= hp.start_sec && t <= hp.end_sec {
                // Starting dynamic: most recent mark at or before hp.start_sec
                let mut start_lvl = 0.70f32;
                for d in &self.dynamics {
                    if d.time_sec <= hp.start_sec + 0.01 {
                        start_lvl = if d.is_fp { 0.48 } else { d.level };
                    } else {
                        break;
                    }
                }
                // Target dynamic: first mark near/after hp.end_sec, or sensible delta
                let mut target_lvl = None;
                for d in &self.dynamics {
                    if d.time_sec >= hp.end_sec - 0.12 && d.time_sec <= hp.end_sec + 0.35 {
                        target_lvl = Some(if d.is_fp { 0.50 } else { d.level });
                        break;
                    }
                }
                let end_lvl = target_lvl.unwrap_or_else(|| {
                    if hp.is_crescendo {
                        (start_lvl + 0.30).clamp(0.28, 1.0)
                    } else {
                        (start_lvl - 0.30).clamp(0.18, 0.92)
                    }
                });
                let u = ((t - hp.start_sec) / (hp.end_sec - hp.start_sec).max(0.05)).clamp(0.0, 1.0) as f32;
                // Smooth S-curve across hairpin
                let smooth = u * u * (3.0 - 2.0 * u);
                return start_lvl + (end_lvl - start_lvl) * smooth;
            }
        }

        // Smooth slew across abrupt dynamic marks so long held notes ramp naturally (~110ms)
        if let Some(idx) = anchor_idx {
            if idx > 0 {
                let cur = &self.dynamics[idx];
                let prev = &self.dynamics[idx - 1];
                let prev_lvl = if prev.is_fp { 0.48 } else { prev.level };
                let dt = (t - cur.time_sec).max(0.0) as f32;
                let slew = 0.11;
                if dt < slew && !cur.is_fp && !cur.is_sfz {
                    let u = dt / slew;
                    let smooth = u * u * (3.0 - 2.0 * u);
                    return prev_lvl + (anchor - prev_lvl) * smooth;
                }
            }
        }

        anchor
    }

    fn special_dynamic_near(&self, t: f64) -> (bool, bool) {
        let mut is_fp = false;
        let mut is_sfz = false;
        for d in &self.dynamics {
            if (d.time_sec - t).abs() <= 0.035 {
                is_fp |= d.is_fp;
                is_sfz |= d.is_sfz;
            }
        }
        (is_fp, is_sfz)
    }
}

pub struct AudioEngine {
    soundfont: Option<Arc<SoundFont>>,
    sf_name: String,
    sf_preset_count: usize,
    parts: Vec<PartRenderState>,
    reverb: ConcertHallReverb,
    expressive: bool,
    reverb_amount: f32,
    sample_rate: u32,
    samples_rendered: u64,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    pub fn new() -> Self {
        Self {
            soundfont: None,
            sf_name: String::new(),
            sf_preset_count: 0,
            parts: Vec::new(),
            reverb: ConcertHallReverb::new(48_000),
            expressive: true,
            reverb_amount: 0.35,
            sample_rate: 48_000,
            samples_rendered: 0,
        }
    }

    pub fn load_soundfont(&mut self, bytes: &[u8]) -> Result<(String, usize), String> {
        let mut cursor = Cursor::new(bytes);
        let sf = SoundFont::new(&mut cursor).map_err(|e| format!("Invalid SoundFont2 file: {e}"))?;
        let name = sf.get_info().get_bank_name().trim().to_string();
        let display_name = if name.is_empty() {
            "Custom SoundFont".to_string()
        } else {
            name
        };
        let presets = sf.get_presets().len();
        self.soundfont = Some(Arc::new(sf));
        self.sf_name = display_name.clone();
        self.sf_preset_count = presets;
        self.parts.clear();
        Ok((display_name, presets))
    }

    pub fn has_soundfont(&self) -> bool {
        self.soundfont.is_some()
    }

    pub fn reset_render(
        &mut self,
        score: &Score,
        sample_rate: u32,
        tempo_multiplier: f32,
        expressive: bool,
        reverb_amount: f32,
    ) {
        self.sample_rate = sample_rate.clamp(22_050, 96_000);
        self.samples_rendered = 0;
        self.expressive = expressive;
        self.reverb_amount = reverb_amount.clamp(0.0, 1.0);
        self.reverb = ConcertHallReverb::new(self.sample_rate);
        self.parts.clear();

        let mult = tempo_multiplier.clamp(0.25, 3.0) as f64;
        let total_dur = (score.total_seconds / mult).max(0.1);

        // Determine whether melodic parts have all-default center pan -> apply natural chamber spread
        let melodic_indices: Vec<usize> = score
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.muted && !p.is_percussion)
            .map(|(i, _)| i)
            .collect();
        let all_centered = melodic_indices.len() >= 2
            && melodic_indices
                .iter()
                .all(|&pi| (score.parts[pi].pan - 0.5).abs() < 0.02);

        for (p_idx, part) in score.parts.iter().enumerate() {
            if part.muted {
                continue;
            }
            let family = InstrumentFamily::classify(part.gm_program, part.is_percussion);
            let channel = if part.is_percussion { 9 } else { 0 };

            let pan = if expressive && all_centered && !part.is_percussion {
                let pos = melodic_indices.iter().position(|&i| i == p_idx).unwrap_or(0);
                let span = (melodic_indices.len() - 1).max(1) as f32;
                0.30 + (pos as f32 / span) * 0.40
            } else {
                part.pan.clamp(0.0, 1.0)
            };

            // Collect all SoundNotes belonging to this part
            let mut part_notes: Vec<&SoundNote> = score
                .sound_notes
                .iter()
                .filter(|sn| sn.part_index == p_idx)
                .collect();
            part_notes.sort_by(|a, b| {
                a.start_sec
                    .partial_cmp(&b.start_sec)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.midi_pitch.cmp(&b.midi_pitch))
            });

            let mut events = if expressive && !part.is_percussion {
                build_expressive_events(score, p_idx, family, part.volume, &part_notes, mult, total_dur)
            } else {
                build_raw_events(part.volume, &part_notes, mult)
            };

            events.sort_by(|a, b| {
                a.time_sec
                    .partial_cmp(&b.time_sec)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.kind.sort_order().cmp(&b.kind.sort_order()))
            });

            let synth = if let Some(sf) = &self.soundfont {
                let mut settings = SynthesizerSettings::new(self.sample_rate as i32);
                // Dry per-part stems: disable RustySynth internal reverb/chorus to save CPU
                // and let us apply per-instrument acoustic timbre DSP + shared concert hall reverb.
                settings.enable_reverb_and_chorus = false;
                settings.maximum_polyphony = 64;
                if let Ok(mut s) = Synthesizer::new(sf, &settings) {
                    if !part.is_percussion {
                        s.process_midi_message(channel, 0xB0, 0, part.bank_msb as i32);
                        s.process_midi_message(channel, 0xB0, 32, part.bank_lsb as i32);
                        s.process_midi_message(channel, 0xC0, part.gm_program.min(127) as i32, 0);
                    }
                    let vol_cc = (part.volume.clamp(0.0, 1.0) * 116.0).round() as i32;
                    let pan_cc = (pan * 127.0).round() as i32;
                    s.process_midi_message(channel, 0xB0, 7, vol_cc);
                    s.process_midi_message(channel, 0xB0, 10, pan_cc);
                    s.process_midi_message(channel, 0xB0, 11, 127);
                    s.process_midi_message(channel, 0xB0, 43, 127);
                    // Ensure pitch bend range RPN 0,0 = 2 semitones
                    s.process_midi_message(channel, 0xB0, 101, 0);
                    s.process_midi_message(channel, 0xB0, 100, 0);
                    s.process_midi_message(channel, 0xB0, 6, 2);
                    s.process_midi_message(channel, 0xB0, 38, 0);
                    s.process_midi_message(channel, 0xB0, 91, 0);
                    s.process_midi_message(channel, 0xB0, 93, 0);
                    Some(s)
                } else {
                    None
                }
            } else {
                None
            };

            let dsp = InstrumentChannelDsp::new(family, self.sample_rate);
            self.parts.push(PartRenderState {
                channel,
                family,
                is_percussion: part.is_percussion,
                volume: part.volume.clamp(0.0, 1.5),
                pan,
                reverb_send: family.reverb_send(),
                synth,
                events,
                cursor: 0,
                dsp,
                target_brightness: 0.65,
                fallback_voices: Vec::new(),
                fallback_expr: 1.0,
                fallback_bend_semitones: 0.0,
                fallback_pedal: false,
                buf_l: [0.0; BLOCK],
                buf_r: [0.0; BLOCK],
            });
        }
    }

    /// Render `num_frames` of **planar stereo** PCM (`[left_0..n, right_0..n]`).
    pub fn render_chunk(&mut self, num_frames: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; num_frames * 2];
        let (left_out, right_out) = out.split_at_mut(num_frames);

        let mut dry_l = [0.0f32; BLOCK];
        let mut dry_r = [0.0f32; BLOCK];
        let mut send_l = [0.0f32; BLOCK];
        let mut send_r = [0.0f32; BLOCK];

        let sr = self.sample_rate as f64;
        let wet_gain = self.reverb_amount * 0.95;

        let mut pos = 0usize;
        while pos < num_frames {
            let chunk = (num_frames - pos).min(BLOCK);
            let now_sec = self.samples_rendered as f64 / sr;

            dry_l[..chunk].fill(0.0);
            dry_r[..chunk].fill(0.0);
            send_l[..chunk].fill(0.0);
            send_r[..chunk].fill(0.0);

            for part in self.parts.iter_mut() {
                while part.cursor < part.events.len() && part.events[part.cursor].time_sec <= now_sec {
                    let kind = part.events[part.cursor].kind.clone();
                    let ch = part.channel;
                    if let Some(synth) = &mut part.synth {
                        match kind {
                            PartMidiKind::NoteOn { key, velocity } => {
                                synth.note_on(ch, key as i32, velocity as i32);
                            }
                            PartMidiKind::NoteOff { key } => {
                                synth.note_off(ch, key as i32);
                            }
                            PartMidiKind::Expression14 { value } => {
                                let v = value.clamp(0, 16383);
                                synth.process_midi_message(ch, 0xB0, 11, (v >> 7) & 0x7F);
                                synth.process_midi_message(ch, 0xB0, 43, v & 0x7F);
                            }
                            PartMidiKind::PitchBend14 { value } => {
                                let v = value.clamp(0, 16383);
                                synth.process_midi_message(ch, 0xE0, v & 0x7F, (v >> 7) & 0x7F);
                            }
                            PartMidiKind::HoldPedal { down } => {
                                synth.process_midi_message(ch, 0xB0, 64, if down { 127 } else { 0 });
                            }
                            PartMidiKind::Brightness { value } => {
                                part.target_brightness = value.clamp(0.0, 1.0);
                            }
                        }
                    } else {
                        dispatch_fallback(part, &kind);
                    }
                    part.cursor += 1;
                }

                if let Some(synth) = &mut part.synth {
                    synth.render(&mut part.buf_l[..chunk], &mut part.buf_r[..chunk]);
                } else {
                    render_fallback_block(part, self.sample_rate, chunk);
                }

                if self.expressive && !part.is_percussion {
                    part.dsp.update_brightness(part.target_brightness);
                    part.dsp
                        .process_block(&mut part.buf_l[..chunk], &mut part.buf_r[..chunk]);
                }

                let send = part.reverb_send;
                for i in 0..chunk {
                    let l = part.buf_l[i];
                    let r = part.buf_r[i];
                    dry_l[i] += l;
                    dry_r[i] += r;
                    send_l[i] += l * send;
                    send_r[i] += r * send;
                }
            }

            if self.reverb_amount > 0.001 {
                self.reverb.process_block(
                    &dry_l[..chunk],
                    &dry_r[..chunk],
                    &send_l[..chunk],
                    &send_r[..chunk],
                    wet_gain,
                    &mut left_out[pos..pos + chunk],
                    &mut right_out[pos..pos + chunk],
                );
            } else {
                for i in 0..chunk {
                    left_out[pos + i] = soft_limit(dry_l[i]);
                    right_out[pos + i] = soft_limit(dry_r[i]);
                }
            }

            pos += chunk;
            self.samples_rendered += chunk as u64;
        }

        out
    }
}

fn build_raw_events(part_vol: f32, notes: &[&SoundNote], mult: f64) -> Vec<PartMidiEvent> {
    let mut events = Vec::with_capacity(notes.len() * 2);
    for sn in notes {
        let t_on = (sn.start_sec / mult).max(0.0);
        let raw_off = (sn.end_sec / mult).max(t_on + 0.04);
        let t_off = if sn.is_percussion {
            t_on + 0.35
        } else {
            (raw_off - 0.015).max(t_on + 0.035)
        };
        let vel = ((sn.velocity as f32) * part_vol.clamp(0.0, 1.5))
            .round()
            .clamp(1.0, 127.0) as u8;
        events.push(PartMidiEvent {
            time_sec: t_on,
            kind: PartMidiKind::NoteOn {
                key: sn.midi_pitch.min(127),
                velocity: vel,
            },
        });
        events.push(PartMidiEvent {
            time_sec: t_off,
            kind: PartMidiKind::NoteOff {
                key: sn.midi_pitch.min(127),
            },
        });
    }
    events
}

fn build_expressive_events(
    score: &Score,
    part_index: usize,
    family: InstrumentFamily,
    part_vol: f32,
    notes: &[&SoundNote],
    mult: f64,
    total_dur: f64,
) -> Vec<PartMidiEvent> {
    if notes.is_empty() {
        return Vec::new();
    }
    let curve = PartExpressionCurve::from_score(score, part_index, mult);

    match family {
        InstrumentFamily::BowedViolin
        | InstrumentFamily::BowedViola
        | InstrumentFamily::BowedCello
        | InstrumentFamily::BowedBass
        | InstrumentFamily::Woodwind
        | InstrumentFamily::Brass => {
            build_continuous_instrument_events(family, part_vol, notes, &curve, mult)
        }
        InstrumentFamily::PianoKeyboard => {
            build_piano_events(score, part_index, part_vol, notes, &curve, mult, total_dur)
        }
        _ => build_macro_expression_events(part_vol, notes, &curve, mult, total_dur),
    }
}

fn is_bowed_solo(family: InstrumentFamily) -> bool {
    matches!(
        family,
        InstrumentFamily::BowedViolin
            | InstrumentFamily::BowedViola
            | InstrumentFamily::BowedCello
            | InstrumentFamily::BowedBass
    )
}

fn linear_gain_to_cc14(gain: f32) -> i32 {
    // RustySynth squares CC 11 expression gain -> use sqrt so linear acoustic curve matches physics.
    (gain.clamp(0.0, 1.0).sqrt() * 16383.0).round() as i32
}

fn deterministic_jitter(seed: usize) -> f64 {
    let x = ((seed as u64).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)) >> 33;
    (x as f64 / (1u64 << 31) as f64) * 2.0 - 1.0
}

fn build_continuous_instrument_events(
    family: InstrumentFamily,
    part_vol: f32,
    notes: &[&SoundNote],
    curve: &PartExpressionCurve,
    mult: f64,
) -> Vec<PartMidiEvent> {
    // Group simultaneous notes (double stops / chords) within 25ms into BowEvents
    let mut groups: Vec<BowEvent> = Vec::new();
    for &sn in notes {
        let s = (sn.start_sec / mult).max(0.0);
        let e = (sn.end_sec / mult).max(s + 0.04);
        if let Some(last) = groups.last_mut() {
            if (s - last.start_sec).abs() < 0.025 {
                last.notes.push(sn);
                last.end_sec = last.end_sec.max(e);
                last.is_chord = true;
                last.articulation.staccato |= sn.articulation.staccato;
                last.articulation.staccatissimo |= sn.articulation.staccatissimo;
                last.articulation.tenuto |= sn.articulation.tenuto;
                last.articulation.accent |= sn.articulation.accent;
                last.articulation.marcato |= sn.articulation.marcato;
                last.articulation.slur_start |= sn.articulation.slur_start;
                last.articulation.slur_in |= sn.articulation.slur_in;
                last.articulation.slur_end |= sn.articulation.slur_end;
                continue;
            }
        }
        let (is_fp, is_sfz) = curve.special_dynamic_near(s);
        groups.push(BowEvent {
            start_sec: s,
            end_sec: e,
            notes: vec![sn],
            articulation: sn.articulation,
            is_chord: false,
            gap_after: 0.0,
            is_final: false,
            is_phrase_end: false,
            is_legato: false,
            is_fp,
            is_sfz,
        });
    }

    // Annotate phrasing context (gaps, legato connections, phrase ends, final note)
    let count = groups.len();
    for i in 0..count {
        let is_final = i + 1 == count;
        let gap_after = if is_final {
            10.0
        } else {
            (groups[i + 1].start_sec - groups[i].end_sec).max(0.0)
        };
        let art = groups[i].articulation;
        let next_start_slurred = if is_final {
            false
        } else {
            groups[i + 1].articulation.slur_in && !groups[i + 1].articulation.slur_start
        };
        let is_slurred_into_next = !is_final
            && gap_after < 0.025
            && !art.staccato
            && !art.staccatissimo
            && !art.slur_end
            && (art.slur_in || next_start_slurred);
        let is_phrase_end = is_final || gap_after > 0.14 || art.slur_end;

        groups[i].gap_after = gap_after;
        groups[i].is_final = is_final;
        groups[i].is_phrase_end = is_phrase_end;
        groups[i].is_legato = is_slurred_into_next;
    }

    let mut events = Vec::with_capacity(groups.len() * 16);
    let mut vib_phase = 0.0f64;

    for (i, g) in groups.iter().enumerate() {
        let prev_was_legato = i > 0 && groups[i - 1].is_legato;
        let dur = (g.end_sec - g.start_sec).max(0.04);
        let art = g.articulation;
        let is_short = art.staccato || art.staccatissimo;

        // Subtle deterministic human onset micro-timing (±3 ms), clamped >= 0
        let jitter = if i == 0 {
            0.0
        } else {
            deterministic_jitter(i * 131 + g.notes[0].midi_pitch as usize) * 0.0025
        };
        let t_on = (g.start_sec + jitter).max(0.0);

        // Context-aware NoteOff timing
        let t_off = if art.staccatissimo {
            (t_on + (dur * 0.32).max(0.045)).min(g.end_sec)
        } else if art.staccato {
            (t_on + (dur * 0.48).max(0.055)).min(g.end_sec)
        } else if g.is_legato && i + 1 < count {
            // Overlap slightly into next note for seamless finger-change legato inside slurs
            let next_on = groups[i + 1].start_sec;
            (next_on + 0.018).max(t_on + 0.04)
        } else if g.is_final {
            // Linger slightly past written end while CC 11 tapers al niente
            g.end_sec + 0.09
        } else if g.is_phrase_end {
            let max_end = if i + 1 < count {
                (groups[i + 1].start_sec - 0.03).max(g.end_sec - 0.01)
            } else {
                g.end_sec + 0.09
            };
            (g.end_sec + 0.02).min(max_end).max(t_on + 0.04)
        } else if art.tenuto {
            (g.end_sec - 0.008).max(t_on + 0.04)
        } else {
            // Natural bow turnaround / breath gap between detached notes
            let base_breath: f64 = match family {
                InstrumentFamily::BowedCello | InstrumentFamily::BowedBass => 0.024,
                InstrumentFamily::BowedViolin | InstrumentFamily::BowedViola => 0.016,
                InstrumentFamily::Brass => 0.022,
                _ => 0.018,
            };
            let breath = base_breath.min(dur * 0.15);
            (g.end_sec - breath).max(t_on + 0.04)
        };

        let sound_dur = (t_off - t_on).max(0.035);

        // Determine dynamic base at onset (blending explicit score DynamicPoints with note velocity fallback)
        let dyn_at_onset = if !curve.dynamics.is_empty() || !curve.hairpins.is_empty() {
            curve.base_level_at(t_on)
        } else {
            (g.notes[0].velocity as f32 / 118.0).clamp(0.28, 1.0)
        };

        // Pick a rich NoteOn velocity for SF2 sample-layer tone without doubly-attenuating pp notes
        let accent_vel = if art.marcato {
            16.0
        } else if art.accent || g.is_sfz || g.is_fp {
            12.0
        } else if art.tenuto {
            5.0
        } else {
            0.0
        };
        let base_vel = ((0.68 + 0.24 * dyn_at_onset) * 108.0 + accent_vel) * part_vol.clamp(0.25, 1.25);
        let note_vel = base_vel.round().clamp(52.0, 122.0) as u8;

        // Attack duration modeled on Helmholtz bow-catch / breath initiation physics
        let lowest_pitch = g.notes.iter().map(|n| n.midi_pitch).min().unwrap_or(60);
        let attack_dur = if g.is_fp || g.is_sfz || art.accent || art.marcato {
            0.014
        } else if prev_was_legato {
            0.038
        } else if is_short {
            (sound_dur * 0.18).clamp(0.012, 0.028)
        } else {
            let base_atk: f64 = match family {
                InstrumentFamily::BowedCello | InstrumentFamily::BowedBass => {
                    let pitch_slow = if lowest_pitch < 48 { 0.012 } else { 0.0 };
                    let soft_slow = if dyn_at_onset < 0.52 { 0.014 } else { 0.0 };
                    0.072 + pitch_slow + soft_slow
                }
                InstrumentFamily::BowedViolin | InstrumentFamily::BowedViola => {
                    let soft_slow = if dyn_at_onset < 0.52 { 0.010 } else { 0.0 };
                    0.046 + soft_slow
                }
                InstrumentFamily::Brass => 0.038,
                InstrumentFamily::Woodwind => 0.042,
                _ => 0.040,
            };
            base_atk.min(sound_dur * 0.24)
        };

        // End-of-note release taper duration & floor (bow-lift / breath release)
        let (taper_dur, taper_floor) = if g.is_final {
            // Noble morendo bow-lift fade
            ((sound_dur * 0.38).clamp(0.18, 0.95), 0.14f32)
        } else if g.is_phrase_end {
            // Clean phrase-end taper
            ((sound_dur * 0.26).clamp(0.09, 0.38), 0.20f32)
        } else if is_short {
            // Spiccato / staccato quick bounce off string
            ((sound_dur * 0.50).max(0.025), 0.30f32)
        } else if g.is_legato {
            // Continuous supported bow into finger change
            ((sound_dur * 0.15).clamp(0.02, 0.035), 0.90f32)
        } else {
            // Detached bow turnaround deceleration
            ((sound_dur * 0.18).clamp(0.035, 0.13), 0.70f32)
        };
        let taper_start = (sound_dur - taper_dur).max(attack_dur * 0.6);

        // Vibrato parameters (zero on fast notes & staccato; pure pitch onset -> delayed cosine bloom -> wind down)
        let allow_vib = sound_dur >= 0.30
            && !is_short
            && matches!(
                family,
                InstrumentFamily::BowedViolin
                    | InstrumentFamily::BowedViola
                    | InstrumentFamily::BowedCello
                    | InstrumentFamily::BowedBass
                    | InstrumentFamily::Woodwind
            );
        let (vib_hz, vib_cents_base, vib_delay) = match family {
            InstrumentFamily::BowedViolin => (5.65, 13.5, 0.15),
            InstrumentFamily::BowedViola => (5.25, 12.0, 0.16),
            InstrumentFamily::BowedCello => (4.75, 15.0, 0.18),
            InstrumentFamily::BowedBass => (4.20, 6.0, 0.20),
            InstrumentFamily::Woodwind => (5.00, 7.0, 0.17),
            _ => (5.0, 0.0, 0.20),
        };
        let vib_chord_scale = if g.is_chord { 0.5 } else { 1.0 };

        // Emit continuous 100 Hz expression, brightness, and vibrato automation across this note
        let mut local_t = 0.0f64;
        let has_score_dyn = !curve.dynamics.is_empty() || !curve.hairpins.is_empty();
        let fallback_dyn = (g.notes[0].velocity as f32 / 118.0).clamp(0.28, 1.0);

        let mut last_cc14 = -1i32;
        let mut last_pb = -1i32;

        loop {
            let abs_t = t_on + local_t;
            let frac = (local_t / sound_dur).clamp(0.0, 1.0) as f32;

            // 1. Score dynamic curve (smoothly moves mid-note during hairpins!)
            let base_dyn = if has_score_dyn {
                curve.base_level_at(abs_t)
            } else {
                fallback_dyn
            };

            // 2. Bow/breath attack envelope
            let atk_env = if g.is_fp {
                if local_t < attack_dur {
                    let u = (local_t / attack_dur.max(0.001)) as f32;
                    0.85 + 0.25 * u
                } else if local_t < attack_dur + 0.095 {
                    let u = ((local_t - attack_dur) / 0.095) as f32;
                    1.10 - 0.68 * (u * u * (3.0 - 2.0 * u))
                } else {
                    let u = ((local_t - attack_dur - 0.095) / 0.35).clamp(0.0, 1.0) as f32;
                    0.42 + 0.10 * u
                }
            } else if g.is_sfz {
                if local_t < attack_dur {
                    let u = (local_t / attack_dur.max(0.001)) as f32;
                    0.82 + 0.26 * u
                } else if local_t < attack_dur + 0.11 {
                    let u = ((local_t - attack_dur) / 0.11) as f32;
                    1.08 - 0.30 * (u * u * (3.0 - 2.0 * u))
                } else {
                    0.78
                }
            } else if art.accent || art.marcato {
                if local_t < attack_dur {
                    let u = (local_t / attack_dur.max(0.001)) as f32;
                    let peak = if art.marcato { 1.12 } else { 1.08 };
                    0.75 + (peak - 0.75) * u
                } else if local_t < attack_dur + 0.10 {
                    let u = ((local_t - attack_dur) / 0.10) as f32;
                    let peak = if art.marcato { 1.12 } else { 1.08 };
                    peak - (peak - 0.96) * u
                } else {
                    0.96
                }
            } else if local_t < attack_dur {
                let u = (local_t / attack_dur.max(0.001)).clamp(0.0, 1.0) as f32;
                let eased = 1.0 - (1.0 - u).powi(3);
                let floor = if prev_was_legato {
                    0.86
                } else if matches!(family, InstrumentFamily::BowedCello | InstrumentFamily::BowedBass) {
                    0.40
                } else {
                    0.48
                };
                floor + (1.0 - floor) * eased
            } else {
                1.0
            };

            // 3. Messa di voce sustain breathing on sustained notes >= 0.32s
            let sustain_arch = if sound_dur >= 0.32 && !is_short && !g.is_fp {
                let bloom_amt = if is_bowed_solo(family) { 0.11 } else { 0.07 };
                // Gentle asymmetric sine arch peaking around 42% of the note
                let shaped = (frac.powf(0.82) * std::f32::consts::PI).sin().max(0.0);
                1.0 + bloom_amt * shaped
            } else {
                1.0
            };

            // 4. End-of-note bow-lift / breath-release taper
            let (rel_env, release_darken) = if local_t >= taper_start && taper_dur > 0.001 {
                let u = ((local_t - taper_start) / taper_dur).clamp(0.0, 1.0) as f32;
                // Cosine ease-out drop for organic, velvet bow-lift release
                let c = 0.5 + 0.5 * (u * std::f32::consts::PI).cos();
                let env = taper_floor + (1.0 - taper_floor) * c;
                let darken = if g.is_final {
                    0.58 * u
                } else if g.is_phrase_end {
                    0.44 * u
                } else if g.is_legato {
                    0.06 * u
                } else {
                    0.22 * u
                };
                (env, darken)
            } else {
                (1.0, 0.0)
            };

            // Combine physical acoustic gain
            let gain = (base_dyn * atk_env * sustain_arch * rel_env).clamp(0.06, 1.0);
            let cc14 = linear_gain_to_cc14(gain);

            // Couple timbre brightness to instantaneous energy + extra darkening on bow-lift release
            let brightness = (base_dyn * atk_env.min(1.05) * (0.65 + 0.35 * rel_env) - release_darken)
                .clamp(0.0, 1.0);

            if (cc14 - last_cc14).abs() >= 48 || local_t == 0.0 || local_t >= sound_dur {
                events.push(PartMidiEvent {
                    time_sec: abs_t,
                    kind: PartMidiKind::Expression14 { value: cc14 },
                });
                events.push(PartMidiEvent {
                    time_sec: abs_t,
                    kind: PartMidiKind::Brightness { value: brightness },
                });
                last_cc14 = cc14;
            }

            // 5. Expressive delayed vibrato (pure pitch onset -> bloom -> wind down before note end)
            let pb = if allow_vib && local_t >= vib_delay {
                let bloom = ((local_t - vib_delay) / 0.22).clamp(0.0, 1.0);
                let bloom_env = 0.5 - 0.5 * (bloom * std::f64::consts::PI).cos();
                let end_fade = if local_t >= taper_start && taper_dur > 0.01 {
                    let u = ((local_t - taper_start) / taper_dur).clamp(0.0, 1.0);
                    (1.0 - u).max(0.0)
                } else {
                    1.0
                };
                let dyn_depth = 0.72 + 0.42 * base_dyn as f64;
                let cents = vib_cents_base * vib_chord_scale * dyn_depth * bloom_env * end_fade;
                let lfo = (vib_phase + local_t * vib_hz * TAU).sin();
                (PB_CENTER as f64 + lfo * cents * PB_UNITS_PER_CENT).round() as i32
            } else {
                PB_CENTER
            };

            if pb != last_pb {
                events.push(PartMidiEvent {
                    time_sec: abs_t,
                    kind: PartMidiKind::PitchBend14 { value: pb.clamp(0, 16383) },
                });
                last_pb = pb;
            }

            if local_t >= sound_dur {
                break;
            }
            local_t = (local_t + CTRL_STEP_SEC).min(sound_dur);
        }

        // Advance vibrato phase smoothly for organic continuity across notes
        vib_phase = (vib_phase + sound_dur * vib_hz * TAU) % TAU;

        // Emit NoteOn & NoteOff for all notes in this BowEvent
        for sn in &g.notes {
            events.push(PartMidiEvent {
                time_sec: t_on,
                kind: PartMidiKind::NoteOn {
                    key: sn.midi_pitch.min(127),
                    velocity: note_vel,
                },
            });
            events.push(PartMidiEvent {
                time_sec: t_off,
                kind: PartMidiKind::NoteOff {
                    key: sn.midi_pitch.min(127),
                },
            });
        }

        // Reset pitch bend cleanly at note end
        if allow_vib {
            events.push(PartMidiEvent {
                time_sec: t_off,
                kind: PartMidiKind::PitchBend14 { value: PB_CENTER },
            });
        }
    }

    events
}

fn build_piano_events(
    score: &Score,
    part_index: usize,
    part_vol: f32,
    notes: &[&SoundNote],
    curve: &PartExpressionCurve,
    mult: f64,
    total_dur: f64,
) -> Vec<PartMidiEvent> {
    let mut events = build_macro_expression_events(part_vol, notes, curve, mult, total_dur);

    // Apply subtle piano chord micro-spread & top-voice melody weighting
    let mut i = 0;
    while i < notes.len() {
        let s0 = (notes[i].start_sec / mult).max(0.0);
        let mut j = i + 1;
        while j < notes.len() && ((notes[j].start_sec / mult) - s0).abs() < 0.015 {
            j += 1;
        }
        let chord_len = j - i;
        if chord_len >= 2 {
            // Find matching NoteOn events near s0 and apply tiny bottom-to-top arpeggiation (0..5ms)
            let max_spread = 0.005;
            for (k, ev) in events.iter_mut().enumerate() {
                if let PartMidiKind::NoteOn { key, velocity } = &mut ev.kind {
                    if (ev.time_sec - s0).abs() < 0.012 {
                        let rank = notes[i..j]
                            .iter()
                            .position(|sn| sn.midi_pitch == *key)
                            .unwrap_or(0);
                        let frac = rank as f64 / (chord_len - 1).max(1) as f64;
                        let micro = frac * max_spread * (0.7 + 0.3 * deterministic_jitter(k + i).abs());
                        ev.time_sec += micro;
                        // Top-voice singing melody projection
                        if rank + 1 == chord_len && *key >= 58 {
                            *velocity = ((*velocity as f32) * 1.07).round().clamp(1.0, 127.0) as u8;
                        }
                    }
                }
            }
        }
        i = j;
    }

    // Explicit <Pedal> spans -> CC 64 with brief 25ms re-pedal lift between touching spans
    let explicit_pedals: Vec<(f64, f64)> = score
        .pedal_spans
        .iter()
        .filter(|p| p.part_index == part_index)
        .map(|p| {
            let s = (tick_to_sec_raw(p.start_tick, score.division, &score.tempo_events) / mult).max(0.0);
            let e = (tick_to_sec_raw(p.end_tick, score.division, &score.tempo_events) / mult).max(s + 0.1);
            (s, e)
        })
        .collect();

    if !explicit_pedals.is_empty() {
        for (idx, (ps, pe)) in explicit_pedals.iter().enumerate() {
            let down_t = if idx > 0 && (*ps - explicit_pedals[idx - 1].1).abs() < 0.04 {
                *ps + 0.025
            } else {
                *ps
            };
            events.push(PartMidiEvent {
                time_sec: down_t,
                kind: PartMidiKind::HoldPedal { down: true },
            });
            events.push(PartMidiEvent {
                time_sec: (*pe - 0.015).max(down_t + 0.05),
                kind: PartMidiKind::HoldPedal { down: false },
            });
        }
    } else if let Some(staff) = score.staves.iter().find(|st| st.part_index == part_index) {
        // Smart half-pedaling per measure for piano scores without explicit pedal markings
        let mut prev_bass: Option<u8> = None;
        for m in &staff.measures {
            let ms = (tick_to_sec_raw(m.start_tick, score.division, &score.tempo_events) / mult).max(0.0);
            let me = (tick_to_sec_raw(
                m.start_tick.saturating_add(m.duration_ticks),
                score.division,
                &score.tempo_events,
            ) / mult)
                .max(ms + 0.1);

            let bass_note = notes
                .iter()
                .filter(|sn| {
                    let t = sn.start_sec / mult;
                    t >= ms - 0.02 && t < me - 0.02 && sn.midi_pitch < 58
                })
                .min_by_key(|sn| sn.midi_pitch)
                .map(|sn| sn.midi_pitch);

            if bass_note.is_some() {
                let re_pedal = if prev_bass.is_some() { ms + 0.025 } else { ms + 0.01 };
                let lift = (me - 0.030).max(re_pedal + 0.08);
                events.push(PartMidiEvent {
                    time_sec: re_pedal,
                    kind: PartMidiKind::HoldPedal { down: true },
                });
                events.push(PartMidiEvent {
                    time_sec: lift,
                    kind: PartMidiKind::HoldPedal { down: false },
                });
            }
            prev_bass = bass_note;
        }
    }

    events
}

fn build_macro_expression_events(
    part_vol: f32,
    notes: &[&SoundNote],
    curve: &PartExpressionCurve,
    mult: f64,
    total_dur: f64,
) -> Vec<PartMidiEvent> {
    let mut events = Vec::with_capacity(notes.len() * 2 + 16);

    // Emit macro dynamic CC 11 + brightness at 40 Hz only when hairpins or dynamics exist
    if !curve.dynamics.is_empty() || !curve.hairpins.is_empty() {
        let mut t = 0.0f64;
        let mut last_cc = -1i32;
        while t <= total_dur {
            let lvl = curve.base_level_at(t).clamp(0.28, 1.0);
            // Keep macro curve subtle on polyphonic percussive keyboards so held chords never pump
            let macro_gain = 0.62 + 0.38 * lvl;
            let cc = linear_gain_to_cc14(macro_gain);
            if (cc - last_cc).abs() >= 96 || t == 0.0 {
                events.push(PartMidiEvent {
                    time_sec: t,
                    kind: PartMidiKind::Expression14 { value: cc },
                });
                events.push(PartMidiEvent {
                    time_sec: t,
                    kind: PartMidiKind::Brightness { value: lvl },
                });
                last_cc = cc;
            }
            t += MACRO_STEP_SEC;
        }
    }

    for (i, sn) in notes.iter().enumerate() {
        let t_on = (sn.start_sec / mult).max(0.0);
        let raw_off = (sn.end_sec / mult).max(t_on + 0.04);
        let art = sn.articulation;
        let dur = raw_off - t_on;
        let t_off = if art.staccatissimo {
            (t_on + (dur * 0.35).max(0.045)).min(raw_off)
        } else if art.staccato {
            (t_on + (dur * 0.52).max(0.055)).min(raw_off)
        } else {
            (raw_off - 0.012).max(t_on + 0.035)
        };
        let accent = if art.marcato {
            14.0
        } else if art.accent {
            9.0
        } else {
            0.0
        };
        let human = deterministic_jitter(i * 97 + sn.midi_pitch as usize) * 2.5;
        let vel = ((sn.velocity as f32 + accent + human as f32) * part_vol.clamp(0.0, 1.5))
            .round()
            .clamp(1.0, 127.0) as u8;

        events.push(PartMidiEvent {
            time_sec: t_on,
            kind: PartMidiKind::NoteOn {
                key: sn.midi_pitch.min(127),
                velocity: vel,
            },
        });
        events.push(PartMidiEvent {
            time_sec: t_off,
            kind: PartMidiKind::NoteOff {
                key: sn.midi_pitch.min(127),
            },
        });
    }
    events
}

fn dispatch_fallback(part: &mut PartRenderState, kind: &PartMidiKind) {
    match *kind {
        PartMidiKind::NoteOn { key, velocity } => {
            if part.fallback_voices.len() > 48 {
                part.fallback_voices.remove(0);
            }
            let freq = 440.0 * 2.0f32.powf((key as f32 - 69.0) / 12.0);
            part.fallback_voices.push(FallbackVoice {
                freq,
                phase: 0.0,
                key,
                velocity: velocity as f32 / 127.0,
                gain: 0.0,
                age: 0.0,
                releasing: false,
                release_level: 0.0,
                family: part.family,
            });
        }
        PartMidiKind::NoteOff { key } => {
            for v in part.fallback_voices.iter_mut() {
                if v.key == key && !v.releasing && !part.fallback_pedal {
                    v.releasing = true;
                    v.release_level = v.gain;
                    v.age = 0.0;
                }
            }
        }
        PartMidiKind::Expression14 { value } => {
            let e = value.clamp(0, 16383) as f32 / 16383.0;
            part.fallback_expr = e * e;
        }
        PartMidiKind::PitchBend14 { value } => {
            part.fallback_bend_semitones = ((value.clamp(0, 16383) - PB_CENTER) as f32 / 8192.0) * 2.0;
        }
        PartMidiKind::HoldPedal { down } => {
            part.fallback_pedal = down;
        }
        PartMidiKind::Brightness { value } => {
            part.target_brightness = value.clamp(0.0, 1.0);
        }
    }
}

fn render_fallback_block(part: &mut PartRenderState, sample_rate: u32, chunk: usize) {
    let dt = 1.0 / sample_rate as f32;
    let pan_angle = part.pan.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    let pan_l = pan_angle.cos();
    let pan_r = pan_angle.sin();
    let vol = part.volume.clamp(0.0, 1.2) * part.fallback_expr;
    let bend_ratio = 2.0f32.powf(part.fallback_bend_semitones / 12.0);

    for i in 0..chunk {
        let mut sum = 0.0f32;
        for v in part.fallback_voices.iter_mut() {
            v.age += dt;
            if !v.releasing {
                let is_bow = matches!(
                    v.family,
                    InstrumentFamily::BowedViolin
                        | InstrumentFamily::BowedViola
                        | InstrumentFamily::BowedCello
                        | InstrumentFamily::BowedBass
                        | InstrumentFamily::BowedEnsemble
                );
                let attack_t = if is_bow { 0.055 } else { 0.012 };
                let attack = (v.age / attack_t).min(1.0);
                let decay = if is_bow {
                    1.0
                } else {
                    (-v.age * 1.4).exp() * 0.55 + 0.45
                };
                v.gain = attack * decay * v.velocity * 0.14;
            } else {
                v.gain = v.release_level * (-v.age * 8.5).exp();
            }

            let sample = if part.is_percussion {
                (v.phase * std::f32::consts::TAU).sin() * (-v.age * 24.0).exp() * v.velocity * 0.18
            } else {
                let w = v.phase * std::f32::consts::TAU;
                let bright = match v.family {
                    InstrumentFamily::Brass => 0.44,
                    InstrumentFamily::BowedViolin | InstrumentFamily::BowedCello => 0.34,
                    _ => 0.24,
                };
                (w.sin() + (w * 2.0).sin() * bright + (w * 3.0).sin() * 0.10) * v.gain
            };

            v.phase = (v.phase + v.freq * bend_ratio * dt).fract();
            sum += sample;
        }
        part.buf_l[i] = sum * vol * pan_l;
        part.buf_r[i] = sum * vol * pan_r;
    }
    part.fallback_voices.retain(|v| !(v.releasing && v.gain < 0.0005));
}
