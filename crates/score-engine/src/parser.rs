use std::collections::HashMap;
use std::io::{Cursor, Read};

use roxmltree::{Document, Node};
use zip::ZipArchive;

use crate::model::{
    BarlineType, ClefType, DurationType, Measure, NoteEvent, Part, Score, SoundNote, Staff,
    StaffEvent, TempoEvent, TieLink,
};

pub fn parse_score(bytes: &[u8]) -> Result<Score, String> {
    let xml = if bytes.len() >= 4 && &bytes[0..4] == b"PK\x03\x04" {
        extract_mscx_from_zip(bytes)?
    } else {
        std::str::from_utf8(bytes)
            .map_err(|e| format!("Invalid UTF-8 in .mscx file: {e}"))?
            .to_string()
    };
    parse_mscx_xml(&xml)
}

fn extract_mscx_from_zip(bytes: &[u8]) -> Result<String, String> {
    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor).map_err(|e| format!("Failed to open .mscz archive: {e}"))?;

    let mut target_path: Option<String> = None;

    // 1. Inspect META-INF/container.xml for <rootfile full-path="..."/>
    if let Ok(mut entry) = archive.by_name("META-INF/container.xml") {
        let mut container_xml = String::new();
        if entry.read_to_string(&mut container_xml).is_ok() {
            if let Ok(doc) = Document::parse(&container_xml) {
                for node in doc.descendants() {
                    if node.has_tag_name("rootfile") {
                        if let Some(fp) = node.attribute("full-path") {
                            target_path = Some(fp.to_string());
                            break;
                        }
                    }
                }
            }
        }
    }

    // 2. Fallback: first entry ending in .mscx
    if target_path.is_none() || archive.by_name(target_path.as_deref().unwrap_or("")).is_err() {
        let mut fallback: Option<String> = None;
        for i in 0..archive.len() {
            if let Ok(f) = archive.by_index(i) {
                let name = f.name().to_string();
                if name.to_ascii_lowercase().ends_with(".mscx") && !name.contains("__MACOSX") {
                    fallback = Some(name);
                    break;
                }
            }
        }
        target_path = fallback;
    }

    let path = target_path.ok_or_else(|| "No .mscx score found inside .mscz archive".to_string())?;
    let mut entry = archive
        .by_name(&path)
        .map_err(|e| format!("Failed to read {path} in .mscz archive: {e}"))?;
    let mut xml = String::new();
    entry
        .read_to_string(&mut xml)
        .map_err(|e| format!("Failed to decode {path} as UTF-8: {e}"))?;
    Ok(xml)
}

pub fn parse_mscx_xml(xml: &str) -> Result<Score, String> {
    let doc = Document::parse(xml).map_err(|e| format!("XML parse error: {e}"))?;
    let score_node = doc
        .descendants()
        .find(|n| n.has_tag_name("Score"))
        .ok_or_else(|| "Missing <Score> element in MuseScore XML".to_string())?;

    let division = child_text(&score_node, "Division")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&d| d > 0)
        .unwrap_or(480);

    // Metadata
    let mut title = String::new();
    let mut subtitle = String::new();
    let mut composer = String::new();

    for node in score_node.children().filter(|n| n.has_tag_name("metaTag")) {
        let name = node.attribute("name").unwrap_or("");
        let val = node.text().unwrap_or("").trim();
        if val.is_empty() {
            continue;
        }
        match name {
            "workTitle" => title = val.to_string(),
            "subtitle" => subtitle = val.to_string(),
            "composer" => composer = val.to_string(),
            _ => {}
        }
    }

    // Fallback metadata from VBox <Text> elements
    for vbox in doc.descendants().filter(|n| n.has_tag_name("VBox")) {
        for text_node in vbox.children().filter(|n| n.has_tag_name("Text")) {
            let style = child_text(&text_node, "style").unwrap_or("").to_ascii_lowercase();
            let raw = child_text(&text_node, "text").unwrap_or("").trim();
            let val = strip_simple_tags(raw);
            if val.is_empty() {
                continue;
            }
            if style.contains("title") && !style.contains("sub") && title.is_empty() {
                title = val;
            } else if style.contains("subtitle") && subtitle.is_empty() {
                subtitle = val;
            } else if style.contains("composer") && composer.is_empty() {
                composer = val;
            }
        }
    }

    if title.is_empty() {
        title = "Untitled Score".to_string();
    }

    // Parse Parts and map staff IDs -> (part_index, staff_index, initial_clef)
    let mut parts: Vec<Part> = Vec::new();
    let mut staff_id_to_part: HashMap<usize, usize> = HashMap::new();
    let mut staff_id_to_clef: HashMap<usize, ClefType> = HashMap::new();
    let mut next_auto_staff_id: usize = 1;

    for (p_idx, part_node) in score_node.children().filter(|n| n.has_tag_name("Part")).enumerate() {
        let mut part_staff_ids: Vec<usize> = Vec::new();
        let mut part_staff_clefs: Vec<ClefType> = Vec::new();

        for s_node in part_node.children().filter(|n| n.has_tag_name("Staff")) {
            let sid = s_node
                .attribute("id")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(next_auto_staff_id);
            next_auto_staff_id = next_auto_staff_id.max(sid + 1);
            let clef = child_text(&s_node, "defaultClef")
                .or_else(|| child_text(&s_node, "defaultConcertClef"))
                .map(parse_clef_type)
                .unwrap_or(ClefType::Treble);
            part_staff_ids.push(sid);
            part_staff_clefs.push(clef);
        }

        let inst_node = part_node.children().find(|n| n.has_tag_name("Instrument"));
        let inst_id = inst_node
            .and_then(|n| n.attribute("id"))
            .unwrap_or("")
            .to_string();

        let track_name = child_text(&part_node, "trackName")
            .or_else(|| inst_node.as_ref().and_then(|n| child_text(n, "trackName")))
            .unwrap_or("");
        let long_name = inst_node
            .as_ref()
            .and_then(|n| child_text(n, "longName"))
            .map(strip_simple_tags)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if !track_name.is_empty() {
                    track_name.to_string()
                } else {
                    format!("Part {}", p_idx + 1)
                }
            });
        let short_name = inst_node
            .as_ref()
            .and_then(|n| child_text(n, "shortName"))
            .map(strip_simple_tags)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| make_short_name(&long_name));

        let use_drumset = inst_node
            .as_ref()
            .and_then(|n| child_text(n, "useDrumset"))
            .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
            || inst_id.to_ascii_lowercase().contains("drum")
            || long_name.to_ascii_lowercase().contains("drum");

        let mut gm_program: Option<u8> = None;
        let mut bank_msb: u8 = 0;
        let mut bank_lsb: u8 = 0;
        let mut volume: f32 = 0.82;
        let mut pan: f32 = 0.5;

        if let Some(inst) = inst_node {
            // Check default clef on Instrument for single-staff fallback
            if let Some(ic) = child_text(&inst, "clef").or_else(|| child_text(&inst, "concertClefType")) {
                let c = parse_clef_type(ic);
                if let Some(first) = part_staff_clefs.first_mut() {
                    if *first == ClefType::Treble && c != ClefType::Treble {
                        *first = c;
                    }
                }
            }
            if let Some(ch) = inst.children().find(|n| n.has_tag_name("Channel")) {
                if let Some(prog_node) = ch.children().find(|n| n.has_tag_name("program")) {
                    if let Some(v) = prog_node.attribute("value").and_then(|s| s.parse::<u8>().ok()) {
                        gm_program = Some(v.min(127));
                    }
                }
                for ctrl in ch.children().filter(|n| n.has_tag_name("controller")) {
                    let cid = ctrl.attribute("ctrl").and_then(|s| s.parse::<u32>().ok());
                    let cval = ctrl.attribute("value").and_then(|s| s.parse::<u32>().ok());
                    if let (Some(id), Some(val)) = (cid, cval) {
                        match id {
                            0 => bank_msb = val.min(127) as u8,
                            32 => bank_lsb = val.min(127) as u8,
                            7 => volume = (val.min(127) as f32) / 127.0,
                            10 => pan = (val.min(127) as f32) / 127.0,
                            _ => {}
                        }
                    }
                }
            }
        }

        let program = if use_drumset {
            0
        } else {
            gm_program.unwrap_or_else(|| infer_gm_program(&inst_id, &long_name, track_name))
        };

        for (i, sid) in part_staff_ids.iter().enumerate() {
            staff_id_to_part.insert(*sid, p_idx);
            let clef = if use_drumset {
                ClefType::Percussion
            } else {
                part_staff_clefs[i]
            };
            staff_id_to_clef.insert(*sid, clef);
        }

        parts.push(Part {
            index: p_idx,
            name: long_name,
            short_name,
            staff_indices: Vec::new(), // populated when parsing score staves
            gm_program: program,
            bank_msb,
            bank_lsb,
            volume: volume.clamp(0.05, 1.0),
            pan: pan.clamp(0.0, 1.0),
            is_percussion: use_drumset,
            visible: true,
            muted: false,
        });
    }

    // Parse <Staff> elements directly under <Score>
    let mut staves: Vec<Staff> = Vec::new();
    let mut tempo_events: Vec<TempoEvent> = Vec::new();
    let mut total_ticks: u32 = 0;

    for (s_idx, staff_node) in score_node.children().filter(|n| n.has_tag_name("Staff")).enumerate() {
        let sid = staff_node
            .attribute("id")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(s_idx + 1);

        let part_index = *staff_id_to_part.get(&sid).unwrap_or(&0);
        if parts.is_empty() {
            parts.push(Part {
                index: 0,
                name: "Instrument".to_string(),
                short_name: "Inst.".to_string(),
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
        let clamped_part_idx = part_index.min(parts.len() - 1);
        parts[clamped_part_idx].staff_indices.push(s_idx);

        let mut initial_clef = *staff_id_to_clef.get(&sid).unwrap_or(&ClefType::Treble);
        let mut active_time_sig: (u32, u32) = (4, 4);
        let mut active_key_sig: i8 = 0;
        let mut active_velocity: u8 = 84;
        let mut measure_start_tick: u32 = 0;
        let mut saw_first_clef = false;
        let mut measures: Vec<Measure> = Vec::new();

        for (m_idx, m_node) in staff_node.children().filter(|n| n.has_tag_name("Measure")).enumerate() {
            let mut m_time_sig: Option<(u32, u32)> = None;
            let mut m_key_sig: Option<i8> = None;
            let mut clef_changes: Vec<(u32, ClefType)> = Vec::new();
            let mut events: Vec<StaffEvent> = Vec::new();
            let mut dynamics: Vec<(u32, String, u8)> = Vec::new();
            let mut has_start_repeat = false;
            let mut has_end_repeat = false;
            let mut barline_type = BarlineType::Normal;

            if m_node.children().any(|n| n.has_tag_name("startRepeat")) {
                has_start_repeat = true;
                barline_type = BarlineType::RepeatStart;
            }
            if m_node.children().any(|n| n.has_tag_name("endRepeat")) {
                has_end_repeat = true;
                barline_type = if has_start_repeat {
                    BarlineType::RepeatBoth
                } else {
                    BarlineType::RepeatEnd
                };
            }

            let voice_nodes: Vec<Node> = m_node.children().filter(|n| n.has_tag_name("voice")).collect();
            let voice_sources: Vec<(u8, Vec<Node>)> = if voice_nodes.is_empty() {
                vec![(0, m_node.children().filter(|n| n.is_element()).collect())]
            } else {
                voice_nodes
                    .iter()
                    .enumerate()
                    .map(|(vi, vn)| (vi as u8, vn.children().filter(|n| n.is_element()).collect()))
                    .collect()
            };

            let mut max_voice_cursor: u32 = 0;

            for (voice_idx, items) in voice_sources {
                let mut cursor: u32 = 0;
                // Active tuplet ratio stack: (normal_notes, actual_notes)
                let mut tuplet_stack: Vec<(u32, u32)> = Vec::new();

                for item in items {
                    let tag = item.tag_name().name();
                    match tag {
                        "TimeSig" => {
                            let n = child_text(&item, "sigN")
                                .and_then(|s| s.parse::<u32>().ok())
                                .filter(|&v| v > 0)
                                .unwrap_or(4);
                            let d = child_text(&item, "sigD")
                                .and_then(|s| s.parse::<u32>().ok())
                                .filter(|&v| v > 0)
                                .unwrap_or(4);
                            active_time_sig = (n, d);
                            m_time_sig = Some((n, d));
                        }
                        "KeySig" => {
                            let k = child_text(&item, "concertKey")
                                .or_else(|| child_text(&item, "accidental"))
                                .and_then(|s| s.parse::<i8>().ok())
                                .unwrap_or(0)
                                .clamp(-7, 7);
                            active_key_sig = k;
                            m_key_sig = Some(k);
                        }
                        "Clef" => {
                            let c_str = child_text(&item, "concertClefType")
                                .or_else(|| child_text(&item, "transposingClefType"))
                                .unwrap_or("G");
                            let ct = parse_clef_type(c_str);
                            if m_idx == 0 && cursor == 0 && !saw_first_clef {
                                initial_clef = ct;
                                saw_first_clef = true;
                            } else {
                                clef_changes.push((measure_start_tick + cursor, ct));
                            }
                        }
                        "Tempo" => {
                            // CRITICAL: MuseScore <tempo> is quarter notes per second!
                            if let Some(qps) = child_text(&item, "tempo").and_then(|s| s.parse::<f64>().ok()) {
                                let bpm = (qps * 60.0).clamp(20.0, 320.0);
                                tempo_events.push(TempoEvent {
                                    tick: measure_start_tick + cursor,
                                    bpm,
                                });
                            }
                        }
                        "Dynamic" => {
                            let subtype = child_text(&item, "subtype").unwrap_or("mf").trim();
                            let vel = dynamic_to_velocity(subtype);
                            active_velocity = vel;
                            dynamics.push((measure_start_tick + cursor, subtype.to_string(), vel));
                        }
                        "BarLine" => {
                            let sub = child_text(&item, "subtype").unwrap_or("");
                            match sub {
                                "double" => barline_type = BarlineType::Double,
                                "end" => barline_type = BarlineType::Final,
                                "start-repeat" => {
                                    has_start_repeat = true;
                                    barline_type = BarlineType::RepeatStart;
                                }
                                "end-repeat" => {
                                    has_end_repeat = true;
                                    barline_type = BarlineType::RepeatEnd;
                                }
                                "end-start-repeat" => {
                                    has_start_repeat = true;
                                    has_end_repeat = true;
                                    barline_type = BarlineType::RepeatBoth;
                                }
                                _ => {}
                            }
                        }
                        "location" => {
                            if let Some(frac) = child_text(&item, "fractions") {
                                let delta = parse_fraction_ticks(frac, division);
                                let next = (cursor as i64 + delta).max(0) as u32;
                                cursor = next;
                            }
                        }
                        "Tuplet" => {
                            let normal = child_text(&item, "normalNotes")
                                .and_then(|s| s.parse::<u32>().ok())
                                .filter(|&v| v > 0)
                                .unwrap_or(2);
                            let actual = child_text(&item, "actualNotes")
                                .and_then(|s| s.parse::<u32>().ok())
                                .filter(|&v| v > 0)
                                .unwrap_or(3);
                            tuplet_stack.push((normal, actual));
                        }
                        "endTuplet" => {
                            tuplet_stack.pop();
                        }
                        "Rest" => {
                            let dur_str = child_text(&item, "durationType").unwrap_or("quarter");
                            let is_measure_rest = dur_str == "measure";
                            let dur_type = if is_measure_rest {
                                DurationType::Whole
                            } else {
                                DurationType::from_musescore(dur_str)
                            };
                            let dots = child_text(&item, "dots")
                                .and_then(|s| s.parse::<u8>().ok())
                                .unwrap_or(0)
                                .min(3);

                            let dur_ticks = if is_measure_rest {
                                child_text(&item, "duration")
                                    .map(|f| parse_fraction_ticks(f, division).max(0) as u32)
                                    .filter(|&v| v > 0)
                                    .unwrap_or_else(|| measure_ticks_for_sig(division, active_time_sig))
                            } else {
                                let base = compute_duration_ticks(division, dur_type, dots, &tuplet_stack);
                                child_text(&item, "duration")
                                    .map(|f| parse_fraction_ticks(f, division).max(0) as u32)
                                    .filter(|&v| v > 0)
                                    .unwrap_or(base)
                            };

                            events.push(StaffEvent::Rest {
                                tick: measure_start_tick + cursor,
                                duration_ticks: dur_ticks,
                                duration_type: dur_type,
                                dots,
                                voice: voice_idx,
                                is_measure_rest,
                            });
                            cursor = cursor.saturating_add(dur_ticks);
                        }
                        "Chord" => {
                            let is_grace = item.children().any(|n| {
                                matches!(
                                    n.tag_name().name(),
                                    "grace4" | "grace8" | "grace16" | "grace32" | "acciaccatura" | "appoggiatura"
                                )
                            });
                            let dur_str = child_text(&item, "durationType").unwrap_or("quarter");
                            let dur_type = DurationType::from_musescore(dur_str);
                            let dots = child_text(&item, "dots")
                                .and_then(|s| s.parse::<u8>().ok())
                                .unwrap_or(0)
                                .min(3);
                            let dur_ticks = if is_grace {
                                0
                            } else {
                                compute_duration_ticks(division, dur_type, dots, &tuplet_stack)
                            };

                            let stem_dir = match child_text(&item, "StemDirection") {
                                Some("up") => 1,
                                Some("down") => -1,
                                _ => 0,
                            };

                            let is_perc = parts[clamped_part_idx].is_percussion;
                            let mut notes: Vec<NoteEvent> = Vec::new();
                            for n_node in item.children().filter(|n| n.has_tag_name("Note")) {
                                let midi_pitch = child_text(&n_node, "pitch")
                                    .and_then(|s| s.parse::<u8>().ok())
                                    .unwrap_or(60)
                                    .min(127);

                                let tpc = child_text(&n_node, "tpc")
                                    .and_then(|s| s.parse::<i32>().ok())
                                    .unwrap_or_else(|| derive_tpc_from_pitch(midi_pitch, active_key_sig));

                                let (mut diatonic_pos, acc_from_tpc) = if is_perc {
                                    (percussion_diatonic_pos(midi_pitch), 0)
                                } else {
                                    tpc_to_diatonic_and_acc(midi_pitch, tpc)
                                };

                                if is_perc && diatonic_pos == 0 {
                                    diatonic_pos = 34;
                                }

                                let acc_node = n_node.children().find(|n| n.has_tag_name("Accidental"));
                                let explicit_accidental = acc_node
                                    .as_ref()
                                    .and_then(|a| child_text(a, "subtype"))
                                    .and_then(parse_accidental_subtype);

                                let (tie_start, tie_stop) = detect_ties(&n_node);
                                let note_vel = child_text(&n_node, "velocity")
                                    .and_then(|s| s.parse::<u8>().ok())
                                    .filter(|&v| v > 0)
                                    .unwrap_or(active_velocity)
                                    .clamp(16, 127);

                                let head_type = child_text(&n_node, "head").unwrap_or("");
                                let is_perc_cross = is_perc
                                    && (head_type == "cross"
                                        || matches!(midi_pitch, 42 | 44 | 46 | 49 | 51 | 52 | 55 | 57 | 59));

                                notes.push(NoteEvent {
                                    midi_pitch,
                                    tpc,
                                    diatonic_pos,
                                    accidental_from_tpc: acc_from_tpc,
                                    explicit_accidental,
                                    tie_start,
                                    tie_stop,
                                    velocity: note_vel,
                                    is_percussion_cross: is_perc_cross,
                                });
                            }

                            if !notes.is_empty() {
                                notes.sort_by_key(|n| n.diatonic_pos);
                                events.push(StaffEvent::Chord {
                                    tick: measure_start_tick + cursor,
                                    duration_ticks: dur_ticks,
                                    duration_type: dur_type,
                                    dots,
                                    voice: voice_idx,
                                    is_grace,
                                    notes,
                                    stem_dir,
                                });
                            }
                            if !is_grace {
                                cursor = cursor.saturating_add(dur_ticks);
                            }
                        }
                        _ => {}
                    }
                }
                if cursor > max_voice_cursor {
                    max_voice_cursor = cursor;
                }
            }

            let expected_len = m_node
                .attribute("len")
                .map(|s| parse_fraction_ticks(s, division).max(0) as u32)
                .filter(|&v| v > 0)
                .unwrap_or_else(|| measure_ticks_for_sig(division, active_time_sig));

            let m_dur = max_voice_cursor.max(expected_len);

            // Final measure defaults to Final barline unless repeat
            measures.push(Measure {
                index: m_idx,
                start_tick: measure_start_tick,
                duration_ticks: m_dur,
                time_sig: m_time_sig,
                key_sig: m_key_sig,
                clef_changes,
                events,
                dynamics,
                has_start_repeat,
                has_end_repeat,
                barline_type,
            });

            measure_start_tick = measure_start_tick.saturating_add(m_dur);
        }

        if let Some(last) = measures.last_mut() {
            if last.barline_type == BarlineType::Normal {
                last.barline_type = BarlineType::Final;
            }
        }

        total_ticks = total_ticks.max(measure_start_tick);
        staves.push(Staff {
            id: sid,
            part_index: clamped_part_idx,
            initial_clef,
            measures,
        });
    }

    if staves.is_empty() {
        return Err("No playable staves found in MuseScore file".to_string());
    }

    // Deduplicate and sort tempo events, ensuring tick 0 has an entry
    tempo_events.sort_by_key(|t| t.tick);
    let mut dedup_tempos: Vec<TempoEvent> = Vec::new();
    for ev in tempo_events {
        if let Some(last) = dedup_tempos.last_mut() {
            if last.tick == ev.tick {
                last.bpm = ev.bpm;
                continue;
            }
        }
        dedup_tempos.push(ev);
    }
    if dedup_tempos.first().map(|t| t.tick).unwrap_or(1) > 0 {
        let initial_bpm = 120.0;
        dedup_tempos.insert(0, TempoEvent { tick: 0, bpm: initial_bpm });
    }

    let (sound_notes, ties) = resolve_sound_notes_and_ties(&staves, &parts, division, &dedup_tempos);
    let total_seconds = tick_to_sec_raw(total_ticks, division, &dedup_tempos);

    Ok(Score {
        title,
        subtitle,
        composer,
        division,
        parts,
        staves,
        tempo_events: dedup_tempos,
        total_ticks,
        total_seconds,
        sound_notes,
        ties,
    })
}

/// Convert MuseScore TPC (Tonal Pitch Class) + MIDI pitch into `(diatonic_pos, accidental)`.
/// Verified formula: C4 = 28, acc in -2..+2.
pub fn tpc_to_diatonic_and_acc(midi_pitch: u8, tpc: i32) -> (i32, i8) {
    let acc = (tpc - 13).div_euclid(7).clamp(-2, 2) as i8;
    let fifth_idx = (tpc + 1).rem_euclid(7) as usize; // F,C,G,D,A,E,B
    const STEP_FROM_FIFTH: [i32; 7] = [3, 0, 4, 1, 5, 2, 6]; // C=0, D=1, E=2, F=3, G=4, A=5, B=6
    let step = STEP_FROM_FIFTH[fifth_idx];
    let natural_pitch = (midi_pitch as i32) - (acc as i32);
    let octave = natural_pitch.div_euclid(12) - 1;
    let diatonic_pos = octave * 7 + step;
    (diatonic_pos, acc)
}

/// Derive a musically sensible TPC from MIDI pitch and key signature when `<tpc>` is absent.
fn derive_tpc_from_pitch(midi_pitch: u8, key_sig: i8) -> i32 {
    let pc = (midi_pitch % 12) as usize;
    const SHARP_TPCS: [i32; 12] = [14, 21, 16, 23, 18, 13, 20, 15, 22, 17, 24, 19];
    const FLAT_TPCS: [i32; 12] = [14, 9, 16, 11, 18, 13, 8, 15, 10, 17, 12, 19];
    if key_sig < 0 {
        FLAT_TPCS[pc]
    } else {
        SHARP_TPCS[pc]
    }
}

/// Standard GM drum map -> treble-like staff positions.
fn percussion_diatonic_pos(midi_pitch: u8) -> i32 {
    match midi_pitch {
        35 | 36 => 29, // Kick drum (bottom space F4)
        37 | 38 | 40 => 35, // Snare (C5 space)
        41 | 43 => 31, // Low floor tom
        45 | 47 => 33, // Mid tom
        48 | 50 => 36, // High tom
        42 | 44 | 46 => 39, // Hi-hat (above top line G5)
        49 | 55 | 57 => 40, // Crash
        51 | 53 | 59 => 38, // Ride (top line F5)
        _ => 34,
    }
}

fn detect_ties(note_node: &Node) -> (bool, bool) {
    let mut tie_start = false;
    let mut tie_stop = false;

    for child in note_node.children() {
        if child.has_tag_name("Spanner") && child.attribute("type") == Some("Tie") {
            if child.children().any(|n| n.has_tag_name("Tie") || n.has_tag_name("next")) {
                tie_start = true;
            }
            if child.children().any(|n| n.has_tag_name("prev")) {
                tie_stop = true;
            }
        } else if child.has_tag_name("Tie") {
            // MS3 legacy direct <Tie>
            tie_start = true;
        } else if child.has_tag_name("endSpanner") {
            tie_stop = true;
        }
    }
    (tie_start, tie_stop)
}

fn resolve_sound_notes_and_ties(
    staves: &[Staff],
    parts: &[Part],
    division: u32,
    tempo_events: &[TempoEvent],
) -> (Vec<SoundNote>, Vec<TieLink>) {
    let mut sound_notes: Vec<SoundNote> = Vec::new();
    let mut ties: Vec<TieLink> = Vec::new();

    for (s_idx, staff) in staves.iter().enumerate() {
        let is_perc = parts.get(staff.part_index).map(|p| p.is_percussion).unwrap_or(false);
        // Active open tie chains keyed by (voice, midi_pitch) -> index in sound_notes
        let mut open_ties: HashMap<(u8, u8), usize> = HashMap::new();

        for measure in &staff.measures {
            for ev in &measure.events {
                if let StaffEvent::Chord {
                    tick,
                    duration_ticks,
                    voice,
                    is_grace,
                    notes,
                    ..
                } = ev
                {
                    let note_start_tick = *tick;
                    let note_dur = if *is_grace { (division / 8).max(30) } else { *duration_ticks };
                    let note_end_tick = note_start_tick.saturating_add(note_dur);
                    let start_sec = tick_to_sec_raw(note_start_tick, division, tempo_events);
                    let end_sec = tick_to_sec_raw(note_end_tick, division, tempo_events);

                    for n in notes {
                        let key = (*voice, n.midi_pitch);
                        if !is_perc && n.tie_stop {
                            if let Some(sn_idx) = open_ties.remove(&key) {
                                let prev = &mut sound_notes[sn_idx];
                                ties.push(TieLink {
                                    staff_index: s_idx,
                                    midi_pitch: n.midi_pitch,
                                    diatonic_pos: n.diatonic_pos,
                                    start_tick: prev.end_tick.saturating_sub(division / 4).max(prev.start_tick),
                                    end_tick: note_start_tick,
                                    voice: *voice,
                                });
                                prev.end_tick = prev.end_tick.max(note_end_tick);
                                prev.end_sec = prev.end_sec.max(end_sec);
                                if n.tie_start {
                                    open_ties.insert(key, sn_idx);
                                }
                                continue;
                            }
                        }

                        let sn_idx = sound_notes.len();
                        sound_notes.push(SoundNote {
                            start_tick: note_start_tick,
                            end_tick: note_end_tick,
                            start_sec,
                            end_sec,
                            part_index: staff.part_index,
                            staff_index: s_idx,
                            midi_pitch: n.midi_pitch,
                            diatonic_pos: n.diatonic_pos,
                            velocity: n.velocity,
                            is_percussion: is_perc,
                        });
                        if !is_perc && n.tie_start {
                            open_ties.insert(key, sn_idx);
                        }
                    }
                }
            }
        }
    }

    sound_notes.sort_by(|a, b| a.start_tick.cmp(&b.start_tick).then(a.part_index.cmp(&b.part_index)));
    (sound_notes, ties)
}

pub fn tick_to_sec_raw(tick: u32, division: u32, tempos: &[TempoEvent]) -> f64 {
    if tempos.is_empty() || division == 0 {
        return (tick as f64 / 480.0) * 0.5;
    }
    let mut sec = 0.0f64;
    let mut prev_tick = 0u32;
    let mut bpm = tempos[0].bpm;
    for t in tempos {
        if t.tick >= tick {
            break;
        }
        let dt = t.tick.saturating_sub(prev_tick) as f64;
        sec += (dt / division as f64) * (60.0 / bpm);
        prev_tick = t.tick;
        bpm = t.bpm;
    }
    let dt = tick.saturating_sub(prev_tick) as f64;
    sec + (dt / division as f64) * (60.0 / bpm)
}

fn measure_ticks_for_sig(division: u32, sig: (u32, u32)) -> u32 {
    let (n, d) = (sig.0.max(1), sig.1.max(1));
    ((division as u64 * 4 * n as u64) / d as u64).max(1) as u32
}

fn compute_duration_ticks(
    division: u32,
    dur_type: DurationType,
    dots: u8,
    tuplet_stack: &[(u32, u32)],
) -> u32 {
    let mut ticks = division as f64 * dur_type.quarter_factor();
    match dots {
        1 => ticks *= 1.5,
        2 => ticks *= 1.75,
        3 => ticks *= 1.875,
        _ => {}
    }
    for &(normal, actual) in tuplet_stack {
        if actual > 0 {
            ticks *= normal as f64 / actual as f64;
        }
    }
    ticks.round().max(1.0) as u32
}

fn parse_fraction_ticks(frac: &str, division: u32) -> i64 {
    let trimmed = frac.trim();
    if let Some((num_s, den_s)) = trimmed.split_once('/') {
        let num = num_s.trim().parse::<i64>().unwrap_or(0);
        let den = den_s.trim().parse::<i64>().unwrap_or(1).max(1);
        (num * division as i64 * 4) / den
    } else {
        0
    }
}

fn parse_clef_type(s: &str) -> ClefType {
    let up = s.trim().to_ascii_uppercase();
    if up.starts_with("F") || up.contains("BASS") {
        ClefType::Bass
    } else if up == "C3" || up.contains("ALTO") {
        ClefType::Alto
    } else if up == "C4" || up.contains("TENOR") {
        ClefType::Tenor
    } else if up.starts_with("PERC") || up == "DRUM" {
        ClefType::Percussion
    } else {
        ClefType::Treble
    }
}

fn parse_accidental_subtype(s: &str) -> Option<i8> {
    match s.trim() {
        "accidentalSharp" => Some(1),
        "accidentalFlat" => Some(-1),
        "accidentalNatural" => Some(0),
        "accidentalDoubleSharp" => Some(2),
        "accidentalDoubleFlat" => Some(-2),
        _ => None,
    }
}

fn dynamic_to_velocity(sub: &str) -> u8 {
    match sub {
        "pppp" => 22,
        "ppp" => 32,
        "pp" => 44,
        "p" => 58,
        "mp" => 72,
        "mf" => 86,
        "f" => 100,
        "ff" => 112,
        "fff" => 122,
        "ffff" => 127,
        "fp" | "sf" | "sfz" | "fz" => 108,
        _ => 84,
    }
}

fn child_text<'a>(node: &'a Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(tag)).and_then(|n| n.text())
}

fn strip_simple_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .trim()
        .to_string()
}

fn make_short_name(long_name: &str) -> String {
    let trimmed = long_name.trim();
    if trimmed.chars().count() <= 5 {
        return trimmed.to_string();
    }
    let word = trimmed.split_whitespace().next().unwrap_or(trimmed);
    let prefix: String = word.chars().take(4).collect();
    format!("{prefix}.")
}

fn infer_gm_program(inst_id: &str, long_name: &str, track_name: &str) -> u8 {
    let key = format!("{} {} {}", inst_id, long_name, track_name).to_ascii_lowercase();
    if key.contains("harpsichord") {
        6
    } else if key.contains("organ") {
        19
    } else if key.contains("electric piano") || key.contains("rhodes") {
        4
    } else if key.contains("piano") || key.contains("grand") {
        0
    } else if key.contains("violin") {
        40
    } else if key.contains("viola") {
        41
    } else if key.contains("cello") || key.contains("violoncello") {
        42
    } else if key.contains("contrabass") || key.contains("double bass") || key.contains("upright bass") {
        43
    } else if key.contains("acoustic bass") || key.contains("bass guitar") || key.contains("electric bass") {
        32
    } else if key.contains("bass") {
        32
    } else if key.contains("harp") {
        46
    } else if key.contains("timpani") {
        47
    } else if key.contains("strings") || key.contains("ensemble") {
        48
    } else if key.contains("choir") || key.contains("voice") || key.contains("soprano") || key.contains("alto") && !key.contains("sax") {
        52
    } else if key.contains("piccolo") {
        72
    } else if key.contains("flute") {
        73
    } else if key.contains("oboe") {
        68
    } else if key.contains("bassoon") {
        70
    } else if key.contains("clarinet") {
        71
    } else if key.contains("soprano sax") {
        64
    } else if key.contains("alto sax") {
        65
    } else if key.contains("tenor sax") {
        66
    } else if key.contains("baritone sax") {
        67
    } else if key.contains("sax") {
        65
    } else if key.contains("trumpet") {
        56
    } else if key.contains("trombone") {
        57
    } else if key.contains("tuba") {
        58
    } else if key.contains("horn") {
        60
    } else if key.contains("guitar") {
        24
    } else if key.contains("marimba") {
        12
    } else if key.contains("vibraphone") {
        11
    } else if key.contains("xylophone") {
        13
    } else {
        0
    }
}
