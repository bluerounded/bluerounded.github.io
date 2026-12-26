use std::io::{Cursor, Write};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::model::{
    BarlineType, ClefType, DurationType, DynamicPoint, Measure, NoteArticulation, NoteEvent, Part,
    Score, SoundNote, Staff, StaffEvent, TempoEvent, TieLink,
};
use crate::parser::{tick_to_sec_raw, tpc_to_diatonic_and_acc};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditableNote {
    pub midi_pitch: u8,
    #[serde(default)]
    pub explicit_accidental: Option<i8>,
    #[serde(default)]
    pub tie_start: bool,
    #[serde(default)]
    pub tie_stop: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditableEvent {
    pub is_rest: bool,
    pub duration_type: DurationType,
    #[serde(default)]
    pub dots: u8,
    #[serde(default)]
    pub is_measure_rest: bool,
    #[serde(default)]
    pub notes: Vec<EditableNote>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditableMeasure {
    pub events: Vec<EditableEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditableStaff {
    pub part_index: usize,
    pub clef: ClefType,
    pub measures: Vec<EditableMeasure>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditablePart {
    pub name: String,
    pub short_name: String,
    pub gm_program: u8,
    #[serde(default)]
    pub is_percussion: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditableScore {
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub composer: String,
    pub bpm: f64,
    pub key_sig: i8,
    pub time_sig_num: u32,
    pub time_sig_den: u32,
    pub parts: Vec<EditablePart>,
    pub staves: Vec<EditableStaff>,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn duration_to_musescore(d: DurationType) -> &'static str {
    match d {
        DurationType::Long => "long",
        DurationType::Breve => "breve",
        DurationType::Whole => "whole",
        DurationType::Half => "half",
        DurationType::Quarter => "quarter",
        DurationType::Eighth => "eighth",
        DurationType::Sixteenth => "16th",
        DurationType::ThirtySecond => "32nd",
        DurationType::SixtyFourth => "64th",
        DurationType::OneTwentyEighth => "128th",
    }
}

fn clef_to_musescore(c: ClefType) -> &'static str {
    match c {
        ClefType::Treble => "G",
        ClefType::Bass => "F",
        ClefType::Alto => "C3",
        ClefType::Tenor => "C4",
        ClefType::Percussion => "PERC",
    }
}

fn accidental_to_musescore(acc: i8) -> Option<&'static str> {
    match acc {
        1 => Some("accidentalSharp"),
        -1 => Some("accidentalFlat"),
        0 => Some("accidentalNatural"),
        2 => Some("accidentalDoubleSharp"),
        -2 => Some("accidentalDoubleFlat"),
        _ => None,
    }
}

pub fn tpc_for_midi_and_key(midi_pitch: u8, key_sig: i8) -> i32 {
    let pc = (midi_pitch % 12) as usize;
    const SHARP_TPCS: [i32; 12] = [14, 21, 16, 23, 18, 13, 20, 15, 22, 17, 24, 19];
    const FLAT_TPCS: [i32; 12] = [14, 9, 16, 11, 18, 13, 8, 15, 10, 17, 12, 19];
    if key_sig < 0 {
        FLAT_TPCS[pc]
    } else {
        SHARP_TPCS[pc]
    }
}

fn diatonic_and_acc_for_note(midi_pitch: u8, explicit_acc: Option<i8>, key_sig: i8) -> (i32, i32, i8) {
    let tpc = if let Some(acc) = explicit_acc {
        // Pick TPC matching midi_pitch and desired accidental
        let natural = (midi_pitch as i32 - acc as i32).rem_euclid(12);
        let base_tpc = match natural {
            0 => 14, // C
            2 => 16, // D
            4 => 18, // E
            5 => 13, // F
            7 => 15, // G
            9 => 17, // A
            11 => 19, // B
            _ => tpc_for_midi_and_key(midi_pitch, key_sig),
        };
        if matches!(natural, 0 | 2 | 4 | 5 | 7 | 9 | 11) {
            base_tpc + acc as i32 * 7
        } else {
            tpc_for_midi_and_key(midi_pitch, key_sig)
        }
    } else {
        tpc_for_midi_and_key(midi_pitch, key_sig)
    };
    let (diatonic, acc) = tpc_to_diatonic_and_acc(midi_pitch, tpc);
    (tpc, diatonic, acc)
}

fn dur_ticks_simple(division: u32, d: DurationType, dots: u8) -> u32 {
    let mut t = division as f64 * d.quarter_factor();
    match dots {
        1 => t *= 1.5,
        2 => t *= 1.75,
        3 => t *= 1.875,
        _ => {}
    }
    t.round().max(1.0) as u32
}

fn measure_ticks(division: u32, sig_n: u32, sig_d: u32) -> u32 {
    ((division as u64 * 4 * sig_n.max(1) as u64) / sig_d.max(1) as u64).max(1) as u32
}

pub fn score_to_editable(score: &Score) -> EditableScore {
    let bpm = score.tempo_events.first().map(|t| t.bpm).unwrap_or(120.0);
    let key_sig = score
        .staves
        .first()
        .and_then(|s| s.measures.first())
        .and_then(|m| m.key_sig)
        .unwrap_or(0);
    let (time_sig_num, time_sig_den) = score
        .staves
        .first()
        .and_then(|s| s.measures.first())
        .and_then(|m| m.time_sig)
        .unwrap_or((4, 4));

    let parts = score
        .parts
        .iter()
        .map(|p| EditablePart {
            name: p.name.clone(),
            short_name: p.short_name.clone(),
            gm_program: p.gm_program,
            is_percussion: p.is_percussion,
        })
        .collect();

    let staves = score
        .staves
        .iter()
        .map(|s| {
            let measures = s
                .measures
                .iter()
                .map(|m| {
                    // Keep each measure's primary (lowest) present voice so grand-staff LH staves
                    // that use MusicXML voice 2 (index 1, e.g. from homr-web) are not dropped.
                    let primary_voice = m
                        .events
                        .iter()
                        .map(|e| match e {
                            StaffEvent::Chord { voice, .. } | StaffEvent::Rest { voice, .. } => *voice,
                        })
                        .min()
                        .unwrap_or(0);
                    let mut evs: Vec<&StaffEvent> = m
                        .events
                        .iter()
                        .filter(|e| match e {
                            StaffEvent::Chord { voice, is_grace, .. } => *voice == primary_voice && !*is_grace,
                            StaffEvent::Rest { voice, .. } => *voice == primary_voice,
                        })
                        .collect();
                    evs.sort_by_key(|e| match e {
                        StaffEvent::Chord { tick, .. } | StaffEvent::Rest { tick, .. } => *tick,
                    });
                    let events = evs
                        .into_iter()
                        .map(|e| match e {
                            StaffEvent::Rest {
                                duration_type,
                                dots,
                                is_measure_rest,
                                ..
                            } => EditableEvent {
                                is_rest: true,
                                duration_type: *duration_type,
                                dots: *dots,
                                is_measure_rest: *is_measure_rest,
                                notes: Vec::new(),
                            },
                            StaffEvent::Chord {
                                duration_type,
                                dots,
                                notes,
                                ..
                            } => EditableEvent {
                                is_rest: false,
                                duration_type: *duration_type,
                                dots: *dots,
                                is_measure_rest: false,
                                notes: notes
                                    .iter()
                                    .map(|n| EditableNote {
                                        midi_pitch: n.midi_pitch,
                                        explicit_accidental: n.explicit_accidental,
                                        tie_start: n.tie_start,
                                        tie_stop: n.tie_stop,
                                    })
                                    .collect(),
                            },
                        })
                        .collect();
                    EditableMeasure { events }
                })
                .collect();
            EditableStaff {
                part_index: s.part_index,
                clef: s.initial_clef,
                measures,
            }
        })
        .collect();

    EditableScore {
        title: score.title.clone(),
        subtitle: score.subtitle.clone(),
        composer: score.composer.clone(),
        bpm,
        key_sig,
        time_sig_num,
        time_sig_den,
        parts,
        staves,
    }
}

pub fn editable_to_score(ed: &EditableScore) -> Score {
    const DIVISION: u32 = 480;
    let bpm = ed.bpm.clamp(20.0, 320.0);
    let key_sig = ed.key_sig.clamp(-7, 7);
    let sig_n = ed.time_sig_num.clamp(1, 16);
    let sig_d = match ed.time_sig_den {
        1 | 2 | 4 | 8 | 16 => ed.time_sig_den,
        _ => 4,
    };
    let expected_m_ticks = measure_ticks(DIVISION, sig_n, sig_d);

    let mut parts: Vec<Part> = ed
        .parts
        .iter()
        .enumerate()
        .map(|(i, p)| Part {
            index: i,
            name: if p.name.trim().is_empty() {
                format!("Part {}", i + 1)
            } else {
                p.name.trim().to_string()
            },
            short_name: if p.short_name.trim().is_empty() {
                let n = p.name.trim();
                let short: String = n.chars().take(4).collect();
                if short.is_empty() {
                    format!("P{}", i + 1)
                } else {
                    format!("{short}.")
                }
            } else {
                p.short_name.trim().to_string()
            },
            staff_indices: Vec::new(),
            gm_program: p.gm_program.min(127),
            bank_msb: 0,
            bank_lsb: 0,
            volume: 0.85,
            pan: 0.5,
            is_percussion: p.is_percussion,
            visible: true,
            muted: false,
        })
        .collect();

    if parts.is_empty() {
        parts.push(Part {
            index: 0,
            name: "Piano".to_string(),
            short_name: "Pno.".to_string(),
            staff_indices: Vec::new(),
            gm_program: 0,
            bank_msb: 0,
            bank_lsb: 0,
            volume: 0.85,
            pan: 0.5,
            is_percussion: false,
            visible: true,
            muted: false,
        });
    }

    let tempo_events = vec![TempoEvent { tick: 0, bpm }];
    let mut staves: Vec<Staff> = Vec::new();
    let mut sound_notes: Vec<SoundNote> = Vec::new();
    let mut ties: Vec<TieLink> = Vec::new();
    let mut total_ticks = 0u32;

    let max_measures = ed
        .staves
        .iter()
        .map(|s| s.measures.len())
        .max()
        .unwrap_or(1)
        .max(1);

    // Synchronize measure lengths across all staves so an overflowing measure in one staff
    // never shifts subsequent measures' start_tick in another staff.
    let measure_durs: Vec<u32> = (0..max_measures)
        .map(|m_idx| {
            let mut max_dur = expected_m_ticks;
            for es in &ed.staves {
                if let Some(em) = es.measures.get(m_idx) {
                    let mut cur = 0u32;
                    for ev in &em.events {
                        let d = if ev.is_rest && ev.is_measure_rest {
                            expected_m_ticks
                        } else {
                            dur_ticks_simple(DIVISION, ev.duration_type, ev.dots)
                        };
                        cur = cur.saturating_add(d);
                    }
                    max_dur = max_dur.max(cur);
                }
            }
            max_dur.max(1)
        })
        .collect();

    for (s_idx, es) in ed.staves.iter().enumerate() {
        let p_idx = es.part_index.min(parts.len() - 1);
        parts[p_idx].staff_indices.push(s_idx);
        let is_perc = parts[p_idx].is_percussion;

        let mut measures: Vec<Measure> = Vec::with_capacity(max_measures);
        let mut open_ties: std::collections::HashMap<u8, usize> = std::collections::HashMap::new();
        let mut m_start = 0u32;

        for m_idx in 0..max_measures {
            let em_opt = es.measures.get(m_idx);
            let mut events: Vec<StaffEvent> = Vec::new();
            let mut cursor = 0u32;

            if let Some(em) = em_opt {
                for ev in &em.events {
                    let dur_ticks = if ev.is_rest && ev.is_measure_rest {
                        expected_m_ticks
                    } else {
                        dur_ticks_simple(DIVISION, ev.duration_type, ev.dots)
                    };
                    let tick = m_start + cursor;
                    if ev.is_rest || ev.notes.is_empty() {
                        events.push(StaffEvent::Rest {
                            tick,
                            duration_ticks: dur_ticks,
                            duration_type: if ev.is_measure_rest {
                                DurationType::Whole
                            } else {
                                ev.duration_type
                            },
                            dots: ev.dots.min(2),
                            voice: 0,
                            is_measure_rest: ev.is_measure_rest,
                        });
                    } else {
                        let mut notes: Vec<NoteEvent> = ev
                            .notes
                            .iter()
                            .map(|en| {
                                let pitch = en.midi_pitch.clamp(21, 108);
                                let (tpc, diatonic_pos, acc_from_tpc) =
                                    diatonic_and_acc_for_note(pitch, en.explicit_accidental, key_sig);
                                NoteEvent {
                                    midi_pitch: pitch,
                                    tpc,
                                    diatonic_pos,
                                    accidental_from_tpc: acc_from_tpc,
                                    explicit_accidental: en.explicit_accidental,
                                    tie_start: en.tie_start,
                                    tie_stop: en.tie_stop,
                                    velocity: 84,
                                    is_percussion_cross: false,
                                    articulation: NoteArticulation::default(),
                                }
                            })
                            .collect();
                        notes.sort_by_key(|n| n.diatonic_pos);

                        let start_sec = tick_to_sec_raw(tick, DIVISION, &tempo_events);
                        let end_tick = tick.saturating_add(dur_ticks);
                        let end_sec = tick_to_sec_raw(end_tick, DIVISION, &tempo_events);
                        for n in &notes {
                            if !is_perc && n.tie_stop {
                                if let Some(sn_idx) = open_ties.remove(&n.midi_pitch) {
                                    let prev = &mut sound_notes[sn_idx];
                                    ties.push(TieLink {
                                        staff_index: s_idx,
                                        midi_pitch: n.midi_pitch,
                                        diatonic_pos: n.diatonic_pos,
                                        start_tick: prev.end_tick.saturating_sub(DIVISION / 4).max(prev.start_tick),
                                        end_tick: tick,
                                        voice: 0,
                                    });
                                    prev.end_tick = prev.end_tick.max(end_tick);
                                    prev.end_sec = prev.end_sec.max(end_sec);
                                    if n.tie_start {
                                        open_ties.insert(n.midi_pitch, sn_idx);
                                    }
                                    continue;
                                }
                            }
                            let sn_idx = sound_notes.len();
                            sound_notes.push(SoundNote {
                                start_tick: tick,
                                end_tick,
                                start_sec,
                                end_sec,
                                part_index: p_idx,
                                staff_index: s_idx,
                                midi_pitch: n.midi_pitch,
                                diatonic_pos: n.diatonic_pos,
                                velocity: 84,
                                is_percussion: is_perc,
                                articulation: NoteArticulation::default(),
                            });
                            if !is_perc && n.tie_start {
                                open_ties.insert(n.midi_pitch, sn_idx);
                            }
                        }

                        events.push(StaffEvent::Chord {
                            tick,
                            duration_ticks: dur_ticks,
                            duration_type: ev.duration_type,
                            dots: ev.dots.min(2),
                            voice: 0,
                            is_grace: false,
                            notes,
                            stem_dir: 0,
                        });
                    }
                    cursor = cursor.saturating_add(dur_ticks);
                }
            }

            if events.is_empty() {
                events.push(StaffEvent::Rest {
                    tick: m_start,
                    duration_ticks: expected_m_ticks,
                    duration_type: DurationType::Whole,
                    dots: 0,
                    voice: 0,
                    is_measure_rest: true,
                });
            }

            let m_dur = measure_durs[m_idx];
            measures.push(Measure {
                index: m_idx,
                start_tick: m_start,
                duration_ticks: m_dur,
                time_sig: if m_idx == 0 { Some((sig_n, sig_d)) } else { None },
                key_sig: if m_idx == 0 { Some(key_sig) } else { None },
                clef_changes: Vec::new(),
                events,
                dynamics: Vec::new(),
                has_start_repeat: false,
                has_end_repeat: false,
                barline_type: if m_idx + 1 == max_measures {
                    BarlineType::Final
                } else {
                    BarlineType::Normal
                },
            });
            m_start = m_start.saturating_add(m_dur);
        }

        total_ticks = total_ticks.max(m_start);
        staves.push(Staff {
            id: s_idx + 1,
            part_index: p_idx,
            initial_clef: es.clef,
            measures,
        });
    }

    sound_notes.sort_by(|a, b| a.start_tick.cmp(&b.start_tick).then(a.part_index.cmp(&b.part_index)));
    let total_seconds = tick_to_sec_raw(total_ticks, DIVISION, &tempo_events);

    Score {
        title: if ed.title.trim().is_empty() {
            "Scanned Score".to_string()
        } else {
            ed.title.trim().to_string()
        },
        subtitle: ed.subtitle.trim().to_string(),
        composer: ed.composer.trim().to_string(),
        division: DIVISION,
        parts,
        staves,
        tempo_events,
        total_ticks,
        total_seconds,
        sound_notes,
        ties,
        hairpins: Vec::new(),
        dynamic_points: vec![DynamicPoint {
            part_index: 0,
            staff_index: 0,
            tick: 0,
            level: 0.72,
            is_fp: false,
            is_sfz: false,
        }],
        pedal_spans: Vec::new(),
    }
}

/// Serialize a `Score` into valid MuseScore 4 `.mscx` XML.
pub fn score_to_mscx(score: &Score) -> String {
    let mut xml = String::with_capacity(4096);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<museScore version=\"4.00\">\n");
    xml.push_str("  <Score>\n");
    xml.push_str(&format!("    <Division>{}</Division>\n", score.division.max(1)));
    xml.push_str(&format!(
        "    <metaTag name=\"workTitle\">{}</metaTag>\n",
        xml_escape(&score.title)
    ));
    if !score.subtitle.is_empty() {
        xml.push_str(&format!(
            "    <metaTag name=\"subtitle\">{}</metaTag>\n",
            xml_escape(&score.subtitle)
        ));
    }
    if !score.composer.is_empty() {
        xml.push_str(&format!(
            "    <metaTag name=\"composer\">{}</metaTag>\n",
            xml_escape(&score.composer)
        ));
    }

    // Parts
    for part in &score.parts {
        xml.push_str("    <Part>\n");
        for &s_idx in &part.staff_indices {
            let sid = score.staves.get(s_idx).map(|s| s.id).unwrap_or(s_idx + 1);
            let clef = score
                .staves
                .get(s_idx)
                .map(|s| clef_to_musescore(s.initial_clef))
                .unwrap_or("G");
            xml.push_str(&format!(
                "      <Staff id=\"{sid}\"><defaultClef>{clef}</defaultClef></Staff>\n"
            ));
        }
        xml.push_str(&format!(
            "      <trackName>{}</trackName>\n",
            xml_escape(&part.name)
        ));
        let inst_id = part
            .name
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>();
        let inst_id = if inst_id.is_empty() { "instrument".to_string() } else { inst_id };
        xml.push_str(&format!("      <Instrument id=\"{inst_id}\">\n"));
        xml.push_str(&format!(
            "        <longName>{}</longName>\n",
            xml_escape(&part.name)
        ));
        xml.push_str(&format!(
            "        <shortName>{}</shortName>\n",
            xml_escape(&part.short_name)
        ));
        if part.is_percussion {
            xml.push_str("        <useDrumset>1</useDrumset>\n");
        }
        let vol_cc = (part.volume.clamp(0.0, 1.0) * 127.0).round() as u8;
        let pan_cc = (part.pan.clamp(0.0, 1.0) * 127.0).round() as u8;
        xml.push_str("        <Channel>\n");
        xml.push_str(&format!("          <program value=\"{}\"/>\n", part.gm_program.min(127)));
        xml.push_str(&format!("          <controller ctrl=\"7\" value=\"{vol_cc}\"/>\n"));
        xml.push_str(&format!("          <controller ctrl=\"10\" value=\"{pan_cc}\"/>\n"));
        xml.push_str("        </Channel>\n");
        xml.push_str("      </Instrument>\n");
        xml.push_str("    </Part>\n");
    }

    // Staves
    let initial_bpm = score.tempo_events.first().map(|t| t.bpm).unwrap_or(120.0);
    for (s_idx, staff) in score.staves.iter().enumerate() {
        xml.push_str(&format!("    <Staff id=\"{}\">\n", staff.id));
        for (m_idx, measure) in staff.measures.iter().enumerate() {
            xml.push_str("      <Measure>\n");
            if measure.has_start_repeat {
                xml.push_str("        <startRepeat/>\n");
            }
            if measure.has_end_repeat {
                xml.push_str("        <endRepeat/>\n");
            }
            xml.push_str("        <voice>\n");

            if let Some(k) = measure.key_sig {
                xml.push_str(&format!(
                    "          <KeySig><concertKey>{k}</concertKey></KeySig>\n"
                ));
            }
            if let Some((n, d)) = measure.time_sig {
                xml.push_str(&format!(
                    "          <TimeSig><sigN>{n}</sigN><sigD>{d}</sigD></TimeSig>\n"
                ));
            }
            if s_idx == 0 && m_idx == 0 {
                let qps = (initial_bpm / 60.0).clamp(0.3, 6.0);
                xml.push_str(&format!("          <Tempo><tempo>{qps:.4}</tempo></Tempo>\n"));
            }

            // Write primary voice events in order
            let mut evs: Vec<&StaffEvent> = measure
                .events
                .iter()
                .filter(|e| match e {
                    StaffEvent::Chord { voice, .. } | StaffEvent::Rest { voice, .. } => *voice == 0,
                })
                .collect();
            evs.sort_by_key(|e| match e {
                StaffEvent::Chord { tick, .. } | StaffEvent::Rest { tick, .. } => *tick,
            });

            for ev in evs {
                match ev {
                    StaffEvent::Rest {
                        duration_type,
                        dots,
                        is_measure_rest,
                        ..
                    } => {
                        let dt = if *is_measure_rest {
                            "measure"
                        } else {
                            duration_to_musescore(*duration_type)
                        };
                        xml.push_str("          <Rest>");
                        if *dots > 0 && !*is_measure_rest {
                            xml.push_str(&format!("<dots>{dots}</dots>"));
                        }
                        xml.push_str(&format!("<durationType>{dt}</durationType></Rest>\n"));
                    }
                    StaffEvent::Chord {
                        duration_type,
                        dots,
                        notes,
                        ..
                    } => {
                        let dt = duration_to_musescore(*duration_type);
                        xml.push_str("          <Chord>");
                        if *dots > 0 {
                            xml.push_str(&format!("<dots>{dots}</dots>"));
                        }
                        xml.push_str(&format!("<durationType>{dt}</durationType>"));
                        for n in notes {
                            xml.push_str("<Note>");
                            if n.tie_stop {
                                xml.push_str("<Spanner type=\"Tie\"><prev/></Spanner>");
                            }
                            if n.tie_start {
                                xml.push_str("<Spanner type=\"Tie\"><Tie/></Spanner>");
                            }
                            if let Some(acc) = n.explicit_accidental {
                                if let Some(sub) = accidental_to_musescore(acc) {
                                    xml.push_str(&format!("<Accidental><subtype>{sub}</subtype></Accidental>"));
                                }
                            }
                            xml.push_str(&format!(
                                "<pitch>{}</pitch><tpc>{}</tpc></Note>",
                                n.midi_pitch, n.tpc
                            ));
                        }
                        xml.push_str("</Chord>\n");
                    }
                }
            }

            if matches!(measure.barline_type, BarlineType::Double) {
                xml.push_str("          <BarLine><subtype>double</subtype></BarLine>\n");
            }
            xml.push_str("        </voice>\n");
            xml.push_str("      </Measure>\n");
        }
        xml.push_str("    </Staff>\n");
    }

    xml.push_str("  </Score>\n");
    xml.push_str("</museScore>\n");
    xml
}

/// Package a `Score` into a compressed MuseScore 4 `.mscz` ZIP archive.
pub fn score_to_mscz(score: &Score) -> Result<Vec<u8>, String> {
    let mscx = score_to_mscx(score);
    let container = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container>\n  <rootfiles>\n    <rootfile full-path=\"score.mscx\"/>\n  </rootfiles>\n</container>\n";

    let mut buf = Vec::new();
    {
        let mut zip = ZipWriter::new(Cursor::new(&mut buf));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("META-INF/container.xml", opts)
            .map_err(|e| format!("ZIP error: {e}"))?;
        zip.write_all(container.as_bytes())
            .map_err(|e| format!("ZIP write error: {e}"))?;
        zip.start_file("score.mscx", opts)
            .map_err(|e| format!("ZIP error: {e}"))?;
        zip.write_all(mscx.as_bytes())
            .map_err(|e| format!("ZIP write error: {e}"))?;
        zip.finish().map_err(|e| format!("ZIP finish error: {e}"))?;
    }
    Ok(buf)
}
