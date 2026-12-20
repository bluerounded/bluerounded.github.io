use std::io::Cursor;
use std::sync::Arc;

use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::model::Score;

#[derive(Debug, Clone)]
enum MidiEventKind {
    NoteOn { key: u8, velocity: u8 },
    NoteOff { key: u8 },
}

#[derive(Debug, Clone)]
struct ScheduledEvent {
    time_sec: f64,
    channel: i32,
    kind: MidiEventKind,
}

#[derive(Debug, Clone)]
struct FallbackVoice {
    freq: f32,
    phase: f32,
    channel: i32,
    key: u8,
    velocity: f32,
    gain: f32,
    age: f32,
    releasing: bool,
    release_level: f32,
    timbre: u8,
}

pub struct AudioEngine {
    soundfont: Option<Arc<SoundFont>>,
    sf_name: String,
    sf_preset_count: usize,
    synth: Option<Synthesizer>,
    events: Vec<ScheduledEvent>,
    event_cursor: usize,
    sample_rate: u32,
    samples_rendered: u64,
    // Fallback pure-Rust synth state when no SF2 is loaded yet
    fallback_voices: Vec<FallbackVoice>,
    part_channels: Vec<i32>,
    part_programs: Vec<i32>,
}

impl AudioEngine {
    pub fn new() -> Self {
        Self {
            soundfont: None,
            sf_name: String::new(),
            sf_preset_count: 0,
            synth: None,
            events: Vec::new(),
            event_cursor: 0,
            sample_rate: 48_000,
            samples_rendered: 0,
            fallback_voices: Vec::new(),
            part_channels: Vec::new(),
            part_programs: Vec::new(),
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
        self.synth = None;
        Ok((display_name, presets))
    }

    pub fn has_soundfont(&self) -> bool {
        self.soundfont.is_some()
    }

    pub fn reset_render(&mut self, score: &Score, sample_rate: u32, tempo_multiplier: f32) {
        self.sample_rate = sample_rate.clamp(22_050, 96_000);
        self.samples_rendered = 0;
        self.event_cursor = 0;
        self.fallback_voices.clear();

        let mult = tempo_multiplier.clamp(0.25, 3.0) as f64;

        // Assign MIDI channels per part (channel 9 strictly reserved for percussion)
        let mut melodic_ch: i32 = 0;
        self.part_channels = Vec::with_capacity(score.parts.len());
        self.part_programs = Vec::with_capacity(score.parts.len());
        for part in &score.parts {
            let ch = if part.is_percussion {
                9
            } else {
                let assigned = melodic_ch;
                melodic_ch += 1;
                if melodic_ch == 9 {
                    melodic_ch = 10;
                }
                if melodic_ch > 15 {
                    melodic_ch = 0;
                }
                assigned
            };
            self.part_channels.push(ch);
            self.part_programs.push(part.gm_program.min(127) as i32);
        }

        // Build sorted NoteOn / NoteOff schedule from tied SoundNotes
        let mut events: Vec<ScheduledEvent> = Vec::with_capacity(score.sound_notes.len() * 2);
        for sn in &score.sound_notes {
            let Some(part) = score.parts.get(sn.part_index) else {
                continue;
            };
            if part.muted {
                continue;
            }
            let ch = *self.part_channels.get(sn.part_index).unwrap_or(&0);
            let t_on = (sn.start_sec / mult).max(0.0);
            let raw_off = (sn.end_sec / mult).max(t_on + 0.04);
            // Slight articulation release gap for non-percussion repeated notes
            let t_off = if sn.is_percussion {
                t_on + 0.35
            } else {
                (raw_off - 0.015).max(t_on + 0.035)
            };

            let vel = ((sn.velocity as f32) * part.volume.clamp(0.0, 1.5))
                .round()
                .clamp(1.0, 127.0) as u8;

            events.push(ScheduledEvent {
                time_sec: t_on,
                channel: ch,
                kind: MidiEventKind::NoteOn {
                    key: sn.midi_pitch.min(127),
                    velocity: vel,
                },
            });
            events.push(ScheduledEvent {
                time_sec: t_off,
                channel: ch,
                kind: MidiEventKind::NoteOff {
                    key: sn.midi_pitch.min(127),
                },
            });
        }

        // Sort chronologically; fire NoteOff before NoteOn at identical timestamps
        events.sort_by(|a, b| {
            a.time_sec
                .partial_cmp(&b.time_sec)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| match (&a.kind, &b.kind) {
                    (MidiEventKind::NoteOff { .. }, MidiEventKind::NoteOn { .. }) => {
                        std::cmp::Ordering::Less
                    }
                    (MidiEventKind::NoteOn { .. }, MidiEventKind::NoteOff { .. }) => {
                        std::cmp::Ordering::Greater
                    }
                    _ => std::cmp::Ordering::Equal,
                })
        });
        self.events = events;

        // Initialize RustySynth instance if SoundFont loaded
        if let Some(sf) = &self.soundfont {
            let mut settings = SynthesizerSettings::new(self.sample_rate as i32);
            settings.enable_reverb_and_chorus = true;
            settings.maximum_polyphony = 96;
            if let Ok(mut synth) = Synthesizer::new(sf, &settings) {
                for (p_idx, part) in score.parts.iter().enumerate() {
                    let ch = self.part_channels[p_idx];
                    if !part.is_percussion {
                        // CC 0 Bank Select MSB, CC 32 Bank Select LSB, Program Change
                        synth.process_midi_message(ch, 0xB0, 0, part.bank_msb as i32);
                        synth.process_midi_message(ch, 0xB0, 32, part.bank_lsb as i32);
                        synth.process_midi_message(ch, 0xC0, part.gm_program as i32, 0);
                    }
                    // CC 7 Channel Volume, CC 10 Pan, CC 91 Reverb send
                    let vol_cc = (part.volume.clamp(0.0, 1.0) * 115.0).round() as i32;
                    let pan_cc = (part.pan.clamp(0.0, 1.0) * 127.0).round() as i32;
                    synth.process_midi_message(ch, 0xB0, 7, vol_cc);
                    synth.process_midi_message(ch, 0xB0, 10, pan_cc);
                    synth.process_midi_message(ch, 0xB0, 91, if part.is_percussion { 24 } else { 42 });
                }
                self.synth = Some(synth);
            }
        } else {
            self.synth = None;
        }
    }

    /// Render `num_frames` of **planar stereo** PCM (`[left_0..n, right_0..n]`).
    pub fn render_chunk(&mut self, num_frames: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; num_frames * 2];
        let (left_out, right_out) = out.split_at_mut(num_frames);

        const BLOCK: usize = 64;
        let mut pos = 0usize;
        let sr = self.sample_rate as f64;

        while pos < num_frames {
            let chunk = (num_frames - pos).min(BLOCK);
            let now_sec = self.samples_rendered as f64 / sr;

            // Fire all due MIDI events up to `now_sec`
            while self.event_cursor < self.events.len() && self.events[self.event_cursor].time_sec <= now_sec {
                let channel = self.events[self.event_cursor].channel;
                let kind = self.events[self.event_cursor].kind.clone();
                if let Some(synth) = &mut self.synth {
                    match kind {
                        MidiEventKind::NoteOn { key, velocity } => {
                            synth.note_on(channel, key as i32, velocity as i32);
                        }
                        MidiEventKind::NoteOff { key } => {
                            synth.note_off(channel, key as i32);
                        }
                    }
                } else {
                    self.dispatch_fallback(channel, &kind);
                }
                self.event_cursor += 1;
            }

            if let Some(synth) = &mut self.synth {
                synth.render(&mut left_out[pos..pos + chunk], &mut right_out[pos..pos + chunk]);
            } else {
                self.render_fallback_block(&mut left_out[pos..pos + chunk], &mut right_out[pos..pos + chunk]);
            }

            pos += chunk;
            self.samples_rendered += chunk as u64;
        }

        // Gentle soft limiter to avoid digital clipping on loud chords
        for s in out.iter_mut() {
            let v = *s;
            if v.abs() > 0.92 {
                *s = v.tanh() * 0.96;
            } else if !v.is_finite() {
                *s = 0.0;
            }
        }
        out
    }

    fn dispatch_fallback(&mut self, channel: i32, kind: &MidiEventKind) {
        match *kind {
            MidiEventKind::NoteOn { key, velocity } => {
                if self.fallback_voices.len() > 48 {
                    self.fallback_voices.remove(0);
                }
                let freq = 440.0 * 2.0f32.powf((key as f32 - 69.0) / 12.0);
                let timbre = self
                    .part_channels
                    .iter()
                    .position(|&c| c == channel)
                    .and_then(|pi| self.part_programs.get(pi).copied())
                    .unwrap_or(0) as u8;
                self.fallback_voices.push(FallbackVoice {
                    freq,
                    phase: 0.0,
                    channel,
                    key,
                    velocity: velocity as f32 / 127.0,
                    gain: 0.0,
                    age: 0.0,
                    releasing: false,
                    release_level: 0.0,
                    timbre,
                });
            }
            MidiEventKind::NoteOff { key } => {
                for v in self.fallback_voices.iter_mut() {
                    if v.channel == channel && v.key == key && !v.releasing {
                        v.releasing = true;
                        v.release_level = v.gain;
                        v.age = 0.0;
                    }
                }
            }
        }
    }

    fn render_fallback_block(&mut self, left: &mut [f32], right: &mut [f32]) {
        let dt = 1.0 / self.sample_rate as f32;
        for i in 0..left.len() {
            let mut l = 0.0f32;
            let mut r = 0.0f32;
            for v in self.fallback_voices.iter_mut() {
                v.age += dt;
                if !v.releasing {
                    let attack = (v.age / 0.015).min(1.0);
                    let decay = (-v.age * 1.4).exp() * 0.5 + 0.5;
                    v.gain = attack * decay * v.velocity * 0.14;
                } else {
                    v.gain = v.release_level * (-v.age * 9.0).exp();
                }

                let sample = if v.channel == 9 {
                    // Simple percussive pulse
                    (v.phase * std::f32::consts::TAU).sin() * (-v.age * 24.0).exp() * v.velocity * 0.18
                } else {
                    let w = v.phase * std::f32::consts::TAU;
                    let bright = if v.timbre >= 56 && v.timbre <= 63 { 0.42 } else { 0.24 };
                    (w.sin() + (w * 2.0).sin() * bright + (w * 3.0).sin() * 0.08) * v.gain
                };

                v.phase = (v.phase + v.freq * dt).fract();
                l += sample;
                r += sample;
            }
            left[i] = l;
            right[i] = r;
        }
        self.fallback_voices.retain(|v| !(v.releasing && v.gain < 0.0005));
    }
}
