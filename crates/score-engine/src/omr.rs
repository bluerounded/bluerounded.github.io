use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::model::{ClefType, DurationType};
use crate::mscz_export::{EditableEvent, EditableMeasure, EditableNote, EditablePart, EditableScore, EditableStaff};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OmrOptions {
    /// 0.0 (more sensitive / picks up faint ink) .. 1.0 (stricter / dark ink only). Default 0.5.
    pub threshold: f32,
    /// Automatically detect and correct slight page tilt (-2.8° .. +2.8°).
    pub deskew: bool,
    /// Optional title hint (e.g. from filename).
    pub title: String,
    /// Optional BPM hint when not specified.
    pub bpm: f64,
}

impl Default for OmrOptions {
    fn default() -> Self {
        Self {
            threshold: 0.5,
            deskew: true,
            title: "Scanned Score".to_string(),
            bpm: 100.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlayBox {
    /// Normalized 0..1 coordinates relative to source image dimensions.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: String, // "staff" | "barline" | "note" | "rest" | "accidental"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmrStats {
    pub staves_detected: usize,
    pub systems_detected: usize,
    pub measures_detected: usize,
    pub notes_detected: usize,
    pub rests_detected: usize,
    pub deskew_deg: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmrResult {
    pub score: EditableScore,
    pub overlays: Vec<OverlayBox>,
    pub stats: OmrStats,
}

#[derive(Debug, Clone)]
struct StaffBand {
    /// 5 line Y centers from top (line 0) to bottom (line 4).
    lines: [f32; 5],
    space: f32,
    line_thick: f32,
    left_x: usize,
    right_x: usize,
    barlines: Vec<f32>,
}

impl StaffBand {
    fn top_y(&self) -> f32 {
        self.lines[0]
    }
    fn bot_y(&self) -> f32 {
        self.lines[4]
    }
    fn mid_y(&self) -> f32 {
        self.lines[2]
    }
}

#[derive(Debug, Clone)]
struct Blob {
    min_x: usize,
    max_x: usize,
    min_y: usize,
    max_y: usize,
    area: usize,
    cx: f32,
    cy: f32,
}

impl Blob {
    fn w(&self) -> usize {
        self.max_x.saturating_sub(self.min_x) + 1
    }
    fn h(&self) -> usize {
        self.max_y.saturating_sub(self.min_y) + 1
    }
    fn fill(&self) -> f32 {
        self.area as f32 / (self.w() * self.h()).max(1) as f32
    }
}

#[derive(Debug, Clone)]
struct StemInfo {
    x: f32,
    y_top: f32,
    y_bot: f32,
    beam_count: u8,
    has_flag: bool,
}

#[derive(Debug, Clone)]
struct RawNote {
    cx: f32,
    cy: f32,
    open: bool,
    stem_idx: Option<usize>,
    dotted: bool,
    accidental: Option<i8>,
    duration: DurationType,
    bx: usize,
    by: usize,
    bw: usize,
    bh: usize,
}

#[derive(Debug, Clone)]
struct RawRest {
    cx: f32,
    duration: DurationType,
    is_measure: bool,
    bx: usize,
    by: usize,
    bw: usize,
    bh: usize,
}

/// Convert raw RGBA sheet music image bytes into an `EditableScore` + visual detection overlays.
pub fn recognize_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    options: &OmrOptions,
) -> Result<OmrResult, String> {
    let w0 = width as usize;
    let h0 = height as usize;
    if w0 < 40 || h0 < 40 || rgba.len() < w0 * h0 * 4 {
        return Err("Invalid image dimensions".to_string());
    }

    // 1. Composite RGBA -> grayscale, auto-upscaling low-res scans (<1200px wide) by 2x bilinear
    //    so thin staff lines and small noteheads separate cleanly, and downscaling ultra-large scans.
    let max_dim = 2200usize;
    let scale = if w0 > max_dim {
        max_dim as f32 / w0 as f32
    } else if w0 < 1200 {
        (2.0f32).min(max_dim as f32 / w0 as f32)
    } else {
        1.0
    };
    let w = ((w0 as f32 * scale).round() as usize).max(40);
    let h = ((h0 as f32 * scale).round() as usize).max(40);

    let mut g0 = vec![255.0f32; w0 * h0];
    for i in 0..(w0 * h0) {
        let idx = i * 4;
        let a = rgba[idx + 3] as f32 / 255.0;
        let r = rgba[idx] as f32 * a + 255.0 * (1.0 - a);
        let g = rgba[idx + 1] as f32 * a + 255.0 * (1.0 - a);
        let b = rgba[idx + 2] as f32 * a + 255.0 * (1.0 - a);
        g0[i] = 0.299 * r + 0.587 * g + 0.114 * b;
    }

    let mut gray = vec![255u8; w * h];
    if w == w0 && h == h0 {
        for i in 0..gray.len() {
            gray[i] = g0[i].round().clamp(0.0, 255.0) as u8;
        }
    } else {
        let sx_scale = (w0 as f32 - 1.0) / (w as f32 - 1.0).max(1.0);
        let sy_scale = (h0 as f32 - 1.0) / (h as f32 - 1.0).max(1.0);
        for y in 0..h {
            let fy = y as f32 * sy_scale;
            let y0 = (fy.floor() as usize).min(h0 - 1);
            let y1 = (y0 + 1).min(h0 - 1);
            let wy = fy - y0 as f32;
            for x in 0..w {
                let fx = x as f32 * sx_scale;
                let x0 = (fx.floor() as usize).min(w0 - 1);
                let x1 = (x0 + 1).min(w0 - 1);
                let wx = fx - x0 as f32;
                let v00 = g0[y0 * w0 + x0];
                let v10 = g0[y0 * w0 + x1];
                let v01 = g0[y1 * w0 + x0];
                let v11 = g0[y1 * w0 + x1];
                let v = (v00 * (1.0 - wx) + v10 * wx) * (1.0 - wy)
                    + (v01 * (1.0 - wx) + v11 * wx) * wy;
                gray[y * w + x] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    // 2. Hybrid Otsu (clean print/PDF, sharp staff lines) / Sauvola (uneven lighting) binarization.
    //    If no staves are found on a bright uniform digital page (e.g. faint antialiased gray staff
    //    lines like StudioCrisp), automatically retry with a softer faint-line threshold.
    let th_opt = options.threshold.clamp(0.0, 1.0);
    let (mut bin, is_uniform_white) = binarize_hybrid(&gray, w, h, th_opt, false);

    // 3. Optional deskew angle sweep (-2.8° .. +2.8°)
    let mut deskew_deg = 0.0f32;
    if options.deskew {
        let best = estimate_skew_deg(&bin, w, h);
        if best.abs() >= 0.35 {
            bin = rotate_binary(&bin, w, h, -best);
            deskew_deg = best;
        }
    }

    // 4. Detect 5-line staves (with faint-line retry for light-gray antialiased digital renders)
    let mut staves = detect_staves(&bin, w, h);
    if staves.is_empty() && is_uniform_white {
        let (soft_bin, _) = binarize_hybrid(&gray, w, h, th_opt, true);
        let soft_staves = detect_staves(&soft_bin, w, h);
        if !soft_staves.is_empty() {
            bin = soft_bin;
            staves = soft_staves;
        }
    }
    if staves.is_empty() {
        return Err("No staff lines detected".to_string());
    }

    // 5. Group staves into systems (e.g. grand-staff piano pairs or multi-staff systems)
    let system_groups = group_staves_into_systems(&bin, &staves, w);
    let staves_per_system = estimate_staves_per_system(&system_groups);

    // 6. Detect barlines on original binary mask (before staff removal!)
    for st in &mut staves {
        st.barlines = detect_barlines(&bin, w, h, st);
    }

    // 7. Non-destructive staff line removal
    let nostaff = remove_staff_lines(&bin, w, h, &staves);

    // Prepare overlays & part/staff outputs
    let mut overlays: Vec<OverlayBox> = Vec::new();
    let inv_w = 1.0 / w as f32;
    let inv_h = 1.0 / h as f32;

    let mut staff_measures_out: Vec<Vec<EditableMeasure>> = vec![Vec::new(); staves_per_system];
    let mut staff_clefs: Vec<ClefType> = Vec::with_capacity(staves_per_system);
    let mut key_sig_votes: Vec<i8> = Vec::new();
    let mut dur_sum_votes: Vec<f32> = Vec::new();

    let mut total_notes = 0usize;
    let mut total_rests = 0usize;
    let mut total_measures = 0usize;

    // Infer clef per track index inside system (0=top, etc.)
    for track_idx in 0..staves_per_system {
        let mut vote_bass = 0i32;
        let mut vote_treble = 0i32;
        for grp in &system_groups {
            if let Some(&s_i) = grp.get(track_idx) {
                let st = &staves[s_i];
                if staves_per_system == 2 && track_idx == 1 {
                    vote_bass += 2;
                } else {
                    let c = guess_clef(&nostaff, w, h, st);
                    if c == ClefType::Bass {
                        vote_bass += 1;
                    } else {
                        vote_treble += 1;
                    }
                }
            }
        }
        staff_clefs.push(if vote_bass > vote_treble {
            ClefType::Bass
        } else {
            ClefType::Treble
        });
    }

    for grp in &system_groups {
        for (local_idx, &s_i) in grp.iter().enumerate() {
            if local_idx >= staves_per_system {
                break;
            }
            let st = &staves[s_i];
            let sp = st.space;
            let clef = staff_clefs[local_idx];

            // Record staff overlay box
            overlays.push(OverlayBox {
                x: st.left_x as f32 * inv_w,
                y: st.top_y() * inv_h,
                w: (st.right_x.saturating_sub(st.left_x)) as f32 * inv_w,
                h: (st.bot_y() - st.top_y()) * inv_h,
                kind: "staff".to_string(),
                label: None,
            });

            // Record barline overlays
            for &bx in &st.barlines {
                overlays.push(OverlayBox {
                    x: (bx - 1.0) * inv_w,
                    y: st.top_y() * inv_h,
                    w: 2.0 * inv_w,
                    h: (st.bot_y() - st.top_y()) * inv_h,
                    kind: "barline".to_string(),
                    label: None,
                });
            }

            // Build measure horizontal spans
            let spans = measure_spans_for_staff(st, w);
            for (m_pos, &(mx0, mx1)) in spans.iter().enumerate() {
                if mx1 <= mx0 + (sp * 1.4) as usize {
                    continue;
                }
                let is_first_in_system = m_pos == 0;
                // Skip clef region at start of each system's first measure
                let content_x0 = if is_first_in_system {
                    detect_header_end_x(&nostaff, w, h, st, mx0, mx1)
                } else {
                    mx0
                };

                let (raw_notes, raw_rests, ks_est) =
                    recognize_measure_symbols(&nostaff, w, h, st, content_x0, mx1, is_first_in_system, mx0);

                if let Some(ks) = ks_est {
                    key_sig_votes.push(ks);
                }

                // Group noteheads into chords by stem or X proximity
                let mut events_with_x: Vec<(f32, EditableEvent, f32)> = Vec::new();
                let mut used = vec![false; raw_notes.len()];
                let mut measure_acc: std::collections::HashMap<i32, i8> = std::collections::HashMap::new();

                for i in 0..raw_notes.len() {
                    if used[i] {
                        continue;
                    }
                    used[i] = true;
                    let mut group_idxs = vec![i];
                    for j in (i + 1)..raw_notes.len() {
                        if used[j] {
                            continue;
                        }
                        let same_stem = raw_notes[i].stem_idx.is_some()
                            && raw_notes[i].stem_idx == raw_notes[j].stem_idx;
                        let close_x = (raw_notes[j].cx - raw_notes[i].cx).abs() <= sp * 0.62;
                        if same_stem || close_x {
                            used[j] = true;
                            group_idxs.push(j);
                        }
                    }

                    // Determine chord duration (prefer shortest detected duration if mixed, or first)
                    let mut dur = raw_notes[group_idxs[0]].duration;
                    let mut dotted = raw_notes[group_idxs[0]].dotted;
                    let mut avg_x = 0.0f32;
                    let mut ed_notes: Vec<EditableNote> = Vec::new();

                    for &gi in &group_idxs {
                        let rn = &raw_notes[gi];
                        avg_x += rn.cx;
                        if rn.duration.quarter_factor() < dur.quarter_factor() {
                            dur = rn.duration;
                        }
                        dotted |= rn.dotted;

                        // Convert vertical staff position -> diatonic step -> MIDI pitch
                        let step = ((st.mid_y() - rn.cy) / (sp * 0.5)).round() as i32;
                        let diatonic = clef.middle_line_diatonic() + step;
                        let acc_eff = rn
                            .accidental
                            .or_else(|| measure_acc.get(&diatonic).copied())
                            .unwrap_or_else(|| key_sig_default_acc(diatonic, 0));
                        if let Some(a) = rn.accidental {
                            measure_acc.insert(diatonic, a);
                        }
                        let midi = diatonic_and_acc_to_midi(diatonic, acc_eff).clamp(24, 108) as u8;
                        ed_notes.push(EditableNote {
                            midi_pitch: midi,
                            explicit_accidental: rn.accidental,
                            tie_start: false,
                            tie_stop: false,
                        });

                        overlays.push(OverlayBox {
                            x: rn.bx as f32 * inv_w,
                            y: rn.by as f32 * inv_h,
                            w: rn.bw as f32 * inv_w,
                            h: rn.bh as f32 * inv_h,
                            kind: "note".to_string(),
                            label: Some(midi_to_name(midi)),
                        });
                        total_notes += 1;
                    }
                    avg_x /= group_idxs.len() as f32;
                    ed_notes.sort_by_key(|n| n.midi_pitch);
                    ed_notes.dedup_by_key(|n| n.midi_pitch);

                    let qf = (dur.quarter_factor() * if dotted { 1.5 } else { 1.0 }) as f32;
                    events_with_x.push((
                        avg_x,
                        EditableEvent {
                            is_rest: false,
                            duration_type: dur,
                            dots: if dotted { 1 } else { 0 },
                            is_measure_rest: false,
                            notes: ed_notes,
                        },
                        qf,
                    ));
                }

                for rr in &raw_rests {
                    overlays.push(OverlayBox {
                        x: rr.bx as f32 * inv_w,
                        y: rr.by as f32 * inv_h,
                        w: rr.bw as f32 * inv_w,
                        h: rr.bh as f32 * inv_h,
                        kind: "rest".to_string(),
                        label: None,
                    });
                    total_rests += 1;
                    events_with_x.push((
                        rr.cx,
                        EditableEvent {
                            is_rest: true,
                            duration_type: rr.duration,
                            dots: 0,
                            is_measure_rest: rr.is_measure,
                            notes: Vec::new(),
                        },
                        rr.duration.quarter_factor() as f32,
                    ));
                }

                events_with_x.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                let m_sum: f32 = events_with_x.iter().map(|e| e.2).sum();
                if m_sum > 0.5 && m_sum <= 8.0 {
                    dur_sum_votes.push(m_sum);
                }

                let is_empty_header_span = m_pos == 0
                    && spans.len() > 1
                    && events_with_x.is_empty()
                    && ((mx1 - mx0) as f32) < sp * 11.5;
                if is_empty_header_span {
                    continue;
                }

                let events: Vec<EditableEvent> = if events_with_x.is_empty() {
                    vec![EditableEvent {
                        is_rest: true,
                        duration_type: DurationType::Whole,
                        dots: 0,
                        is_measure_rest: true,
                        notes: Vec::new(),
                    }]
                } else {
                    events_with_x.into_iter().map(|(_, ev, _)| ev).collect()
                };

                staff_measures_out[local_idx].push(EditableMeasure { events });
                if local_idx == 0 {
                    total_measures += 1;
                }
            }
        }
    }

    // Reject non-score pages (e.g., cover graphics or blank ruled lines with no music)
    let has_barlines = staves.iter().any(|s| s.barlines.len() >= 2);
    if total_notes == 0 && total_rests < 2 {
        return Err("No score detected on page".to_string());
    }
    if staves.len() == 1 && !has_barlines && total_notes + total_rests < 2 {
        return Err("No score detected on page".to_string());
    }

    // Pad staves to equal measure count
    let max_m = staff_measures_out.iter().map(|v| v.len()).max().unwrap_or(1).max(1);
    for m_vec in &mut staff_measures_out {
        while m_vec.len() < max_m {
            m_vec.push(EditableMeasure {
                events: vec![EditableEvent {
                    is_rest: true,
                    duration_type: DurationType::Whole,
                    dots: 0,
                    is_measure_rest: true,
                    notes: Vec::new(),
                }],
            });
        }
    }

    // Choose key signature (conservative default 0 unless consistently detected)
    let key_sig = if key_sig_votes.is_empty() {
        0i8
    } else {
        key_sig_votes.sort();
        key_sig_votes[key_sig_votes.len() / 2].clamp(-7, 7)
    };

    // Infer time signature from median measure beat sum
    let (time_sig_num, time_sig_den) = infer_time_sig(&dur_sum_votes);

    // Apply inferred key signature to default un-accidental notes if key_sig != 0
    if key_sig != 0 {
        for (s_idx, m_vec) in staff_measures_out.iter_mut().enumerate() {
            let clef = staff_clefs[s_idx];
            for m in m_vec.iter_mut() {
                let mut m_acc: std::collections::HashMap<i32, i8> = std::collections::HashMap::new();
                for ev in m.events.iter_mut() {
                    if ev.is_rest {
                        continue;
                    }
                    for n in ev.notes.iter_mut() {
                        if let Some(a) = n.explicit_accidental {
                            let d = midi_to_diatonic_approx(n.midi_pitch);
                            m_acc.insert(d, a);
                        } else {
                            let d = midi_to_diatonic_approx(n.midi_pitch);
                            let default_acc = m_acc
                                .get(&d)
                                .copied()
                                .unwrap_or_else(|| key_sig_default_acc(d, key_sig));
                            let _ = clef;
                            n.midi_pitch = diatonic_and_acc_to_midi(d, default_acc).clamp(24, 108) as u8;
                        }
                    }
                }
            }
        }
    }

    // Build parts: 2 staves => single Piano grand-staff part by default
    let (parts, editable_staves) = if staves_per_system == 2 {
        (
            vec![EditablePart {
                name: "Piano".to_string(),
                short_name: "Pno.".to_string(),
                gm_program: 0,
                is_percussion: false,
            }],
            staff_measures_out
                .into_iter()
                .enumerate()
                .map(|(i, measures)| EditableStaff {
                    part_index: 0,
                    clef: staff_clefs[i],
                    measures,
                })
                .collect(),
        )
    } else {
        let mut parts = Vec::new();
        let mut editable_staves = Vec::new();
        for (i, measures) in staff_measures_out.into_iter().enumerate() {
            let clef = staff_clefs[i];
            let (name, short, prog) = if staves_per_system == 1 {
                if clef == ClefType::Bass {
                    ("Violoncello".to_string(), "Vc.".to_string(), 42)
                } else {
                    ("Piano".to_string(), "Pno.".to_string(), 0)
                }
            } else {
                (format!("Part {}", i + 1), format!("P{}", i + 1), 0)
            };
            parts.push(EditablePart {
                name,
                short_name: short,
                gm_program: prog,
                is_percussion: false,
            });
            editable_staves.push(EditableStaff {
                part_index: i,
                clef,
                measures,
            });
        }
        (parts, editable_staves)
    };

    let score = EditableScore {
        title: if options.title.trim().is_empty() {
            "Scanned Score".to_string()
        } else {
            options.title.trim().to_string()
        },
        subtitle: String::new(),
        composer: String::new(),
        bpm: options.bpm.clamp(40.0, 240.0),
        key_sig,
        time_sig_num,
        time_sig_den,
        parts,
        staves: editable_staves,
    };

    Ok(OmrResult {
        score,
        overlays,
        stats: OmrStats {
            staves_detected: staves.len(),
            systems_detected: system_groups.len(),
            measures_detected: total_measures,
            notes_detected: total_notes,
            rests_detected: total_rests,
            deskew_deg,
        },
    })
}

fn otsu_threshold(gray: &[u8]) -> u8 {
    let mut hist = [0u64; 256];
    for &g in gray {
        hist[g as usize] += 1;
    }
    let total = gray.len() as f64;
    let mut sum_all = 0.0f64;
    for (i, &c) in hist.iter().enumerate() {
        sum_all += (i as f64) * (c as f64);
    }
    let mut w_bg = 0.0f64;
    let mut sum_bg = 0.0f64;
    let mut best_var = -1.0f64;
    let mut best_t = 128u8;
    for t in 0..256 {
        w_bg += hist[t] as f64;
        if w_bg == 0.0 {
            continue;
        }
        let w_fg = total - w_bg;
        if w_fg == 0.0 {
            break;
        }
        sum_bg += (t as f64) * (hist[t] as f64);
        let m_bg = sum_bg / w_bg;
        let m_fg = (sum_all - sum_bg) / w_fg;
        let var = w_bg * w_fg * (m_bg - m_fg) * (m_bg - m_fg);
        if var > best_var {
            best_var = var;
            best_t = t as u8;
        }
    }
    best_t
}

fn binarize_sauvola(gray: &[u8], w: usize, h: usize, win_r: usize, k: f32) -> Vec<u8> {
    let iw = w + 1;
    let mut sum = vec![0u64; iw * (h + 1)];
    let mut sq = vec![0u64; iw * (h + 1)];
    for y in 0..h {
        let mut rs = 0u64;
        let mut rq = 0u64;
        for x in 0..w {
            let v = gray[y * w + x] as u64;
            rs += v;
            rq += v * v;
            sum[(y + 1) * iw + (x + 1)] = sum[y * iw + (x + 1)] + rs;
            sq[(y + 1) * iw + (x + 1)] = sq[y * iw + (x + 1)] + rq;
        }
    }
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let y0 = y.saturating_sub(win_r);
        let y1 = (y + win_r + 1).min(h);
        for x in 0..w {
            let x0 = x.saturating_sub(win_r);
            let x1 = (x + win_r + 1).min(w);
            let n = ((x1 - x0) * (y1 - y0)) as f32;
            let s = (sum[y1 * iw + x1] + sum[y0 * iw + x0] - sum[y1 * iw + x0] - sum[y0 * iw + x1]) as f32;
            let q = (sq[y1 * iw + x1] + sq[y0 * iw + x0] - sq[y1 * iw + x0] - sq[y0 * iw + x1]) as f32;
            let mean = s / n;
            let var = (q / n - mean * mean).max(0.0);
            let std = var.sqrt();
            let thresh = mean * (1.0 + k * (std / 128.0 - 1.0));
            if (gray[y * w + x] as f32) < thresh {
                out[y * w + x] = 1;
            }
        }
    }
    out
}

fn binarize_hybrid(
    gray: &[u8],
    w: usize,
    h: usize,
    threshold_opt: f32,
    faint_line_fallback: bool,
) -> (Vec<u8>, bool) {
    // Check 4x4 grid background (85th percentile) spread to distinguish uniform prints/PDFs
    // from unevenly lit camera photos.
    let mut p85s = Vec::with_capacity(16);
    let gw = (w / 4).max(1);
    let gh = (h / 4).max(1);
    for gy in 0..4 {
        for gx in 0..4 {
            let mut vals = Vec::new();
            let y0 = gy * gh;
            let y1 = ((gy + 1) * gh).min(h);
            let x0 = gx * gw;
            let x1 = ((gx + 1) * gw).min(w);
            for y in (y0..y1).step_by(4) {
                for x in (x0..x1).step_by(4) {
                    vals.push(gray[y * w + x]);
                }
            }
            if !vals.is_empty() {
                vals.sort_unstable();
                p85s.push(vals[vals.len() * 85 / 100] as f32);
            }
        }
    }
    let min_bg = p85s.iter().cloned().fold(255.0f32, f32::min);
    let max_bg = p85s.iter().cloned().fold(0.0f32, f32::max);
    let spread = max_bg - min_bg;

    if spread < 22.0 {
        let otsu = otsu_threshold(gray) as f32;
        let is_white = max_bg >= 242.0;
        let base = if faint_line_fallback {
            otsu.max(218.0)
        } else {
            // Keep sharp true Otsu on black-ink scans so staff lines don't bloat into noteheads
            otsu.clamp(128.0, 200.0)
        };
        let eff = (base + (0.5 - threshold_opt) * 44.0).clamp(110.0, 238.0) as u8;
        (gray.iter().map(|&g| if g < eff { 1 } else { 0 }).collect(), is_white)
    } else {
        let r = (w.min(h) / 36).clamp(14, 42);
        let k = (0.10 + threshold_opt * 0.22).clamp(0.08, 0.36);
        (binarize_sauvola(gray, w, h, r, k), false)
    }
}

fn estimate_skew_deg(bin: &[u8], w: usize, h: usize) -> f32 {
    let step = 3usize;
    let sw = w / step;
    let sh = h / step;
    if sw < 20 || sh < 20 {
        return 0.0;
    }
    let cx = sw as f32 * 0.5;
    let cy = sh as f32 * 0.5;

    let score_angle = |deg: f32| -> f64 {
        let rad = deg.to_radians();
        let sin_a = rad.sin();
        let cos_a = rad.cos();
        let mut row_counts = vec![0u32; sh];
        for y in 0..sh {
            let sy = y * step;
            for x in 0..sw {
                let sx = x * step;
                if bin[sy * w + sx] != 0 {
                    let ny = ((x as f32 - cx) * sin_a + (y as f32 - cy) * cos_a + cy).round() as isize;
                    if ny >= 0 && (ny as usize) < sh {
                        row_counts[ny as usize] += 1;
                    }
                }
            }
        }
        row_counts.iter().map(|&c| (c as f64) * (c as f64)).sum()
    };

    let base_score = score_angle(0.0);
    let mut best_deg = 0.0f32;
    let mut best_score = base_score;
    let mut deg = -2.8f32;
    while deg <= 2.81 {
        let s = score_angle(deg);
        if s > best_score {
            best_score = s;
            best_deg = deg;
        }
        deg += 0.35;
    }
    if best_score > base_score * 1.08 {
        best_deg
    } else {
        0.0
    }
}

fn rotate_binary(bin: &[u8], w: usize, h: usize, deg: f32) -> Vec<u8> {
    let rad = deg.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let dy = y as f32 - cy;
        for x in 0..w {
            let dx = x as f32 - cx;
            let sx = (dx * cos_a + dy * sin_a + cx).round() as isize;
            let sy = (-dx * sin_a + dy * cos_a + cy).round() as isize;
            if sx >= 0 && (sx as usize) < w && sy >= 0 && (sy as usize) < h {
                out[y * w + x] = bin[sy as usize * w + sx as usize];
            }
        }
    }
    out
}

fn compute_staff_row_scores(bin: &[u8], w: usize, h: usize) -> (Vec<f32>, Vec<usize>, Vec<usize>) {
    let min_run = (w as f32 * 0.032).round().clamp(14.0, 56.0) as usize;
    let gap_tol = (w as f32 * 0.0025).round().clamp(1.0, 3.0) as usize;
    let mut scores = vec![0.0f32; h];
    let mut lxs = vec![0usize; h];
    let mut rxs = vec![0usize; h];
    for y in 0..h {
        let row = &bin[y * w..(y + 1) * w];
        let mut long_px = 0usize;
        let mut in_run = false;
        let mut run_x0 = 0usize;
        let mut last_dark = 0usize;
        let mut dark_cnt = 0usize;
        let mut gap = 0usize;
        let mut lx = w;
        let mut rx = 0usize;
        for x in 0..w {
            if row[x] != 0 {
                if !in_run {
                    in_run = true;
                    run_x0 = x;
                    dark_cnt = 1;
                } else {
                    dark_cnt += 1;
                }
                last_dark = x;
                gap = 0;
            } else if in_run {
                gap += 1;
                if gap > gap_tol {
                    if last_dark - run_x0 + 1 >= min_run {
                        long_px += dark_cnt;
                        lx = lx.min(run_x0);
                        rx = rx.max(last_dark);
                    }
                    in_run = false;
                }
            }
        }
        if in_run && last_dark - run_x0 + 1 >= min_run {
            long_px += dark_cnt;
            lx = lx.min(run_x0);
            rx = rx.max(last_dark);
        }
        scores[y] = long_px as f32 / w as f32;
        lxs[y] = if rx > lx { lx } else { 0 };
        rxs[y] = rx;
    }
    (scores, lxs, rxs)
}

fn detect_staves(bin: &[u8], w: usize, h: usize) -> Vec<StaffBand> {
    let (scores, lxs, rxs) = compute_staff_row_scores(bin, w, h);
    let max_score = scores.iter().cloned().fold(0.0f32, f32::max);
    if max_score < 0.35 {
        return Vec::new();
    }

    let at = |y: f32| -> f32 {
        let yi = y.round() as isize;
        let mut best = 0.0f32;
        for d in -1..=1 {
            let yy = yi + d;
            if yy >= 0 && (yy as usize) < h {
                best = best.max(scores[yy as usize]);
            }
        }
        best
    };

    let min_sp = 6.0f32.max(h as f32 * 0.0045);
    let max_sp = (h as f32 * 0.08).min(64.0);
    let mut sp_steps = Vec::new();
    let mut sp_v = min_sp;
    while sp_v <= max_sp {
        sp_steps.push(sp_v);
        sp_v += 0.5;
    }

    // 5-line periodic comb matched filter over (y_top, staff_space).
    // Robust to dense beams, double-stops, thick antialiased lines, and low-res scans.
    let mut cands: Vec<(f32, f32, f32)> = Vec::new();
    for y0_i in 0..h {
        if scores[y0_i] < 0.30 {
            continue;
        }
        let y0 = y0_i as f32;
        for &sp in &sp_steps {
            if y0 + 4.0 * sp >= (h - 1) as f32 {
                break;
            }
            let l_vals = [
                at(y0),
                at(y0 + sp),
                at(y0 + 2.0 * sp),
                at(y0 + 3.0 * sp),
                at(y0 + 4.0 * sp),
            ];
            let min_line = l_vals.iter().cloned().fold(1.0f32, f32::min);
            if min_line < 0.28 {
                continue;
            }
            let line_sum: f32 = l_vals.iter().sum();
            let mid_sum: f32 = (0..4)
                .map(|k| {
                    let ym = (y0 + (k as f32 + 0.5) * sp).round() as usize;
                    scores[ym.min(h - 1)]
                })
                .sum();
            if mid_sum > line_sum * 0.52 {
                continue;
            }
            let contrast = line_sum / 5.0 - mid_sum / 4.0;
            if contrast < 0.24 {
                continue;
            }
            let comb = line_sum - mid_sum * 0.9;
            cands.push((comb, y0, sp));
        }
    }

    cands.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let max_drift = (w as f32 * 0.09).max(20.0) as usize;
    let mut staves: Vec<StaffBand> = Vec::new();

    for (_sc, y0, sp) in cands {
        let cy = y0 + 2.0 * sp;
        let overlaps = staves.iter().any(|s| {
            let pcy = (s.lines[0] + s.lines[4]) * 0.5;
            (cy - pcy).abs() < sp.max(s.space) * 4.2
        });
        if overlaps {
            continue;
        }
        let win = (sp * 0.30).round().max(2.0) as isize;
        let mut lines = [0.0f32; 5];
        let mut lx_list = [0usize; 5];
        let mut rx_list = [0usize; 5];
        let mut thick_sum = 0.0f32;
        let mut valid = true;
        for k in 0..5 {
            let approx = (y0 + k as f32 * sp).round() as isize;
            let mut wsum = 0.0f32;
            let mut wy = 0.0f32;
            let mut peak_y = approx;
            let mut peak_s = 0.0f32;
            let mut active = 0usize;
            for yy in (approx - win)..=(approx + win) {
                if yy >= 0 && (yy as usize) < h {
                    let s = scores[yy as usize];
                    if s > peak_s {
                        peak_s = s;
                        peak_y = yy;
                    }
                    if s >= 0.25 {
                        wsum += s;
                        wy += yy as f32 * s;
                        active += 1;
                    }
                }
            }
            if wsum <= 0.0 || peak_s < 0.28 {
                valid = false;
                break;
            }
            lines[k] = wy / wsum;
            lx_list[k] = lxs[peak_y as usize];
            rx_list[k] = rxs[peak_y as usize];
            thick_sum += active as f32;
        }
        if !valid {
            continue;
        }
        // Reject misaligned horizontal cover-page rules / pyramid dividers
        let min_lx = *lx_list.iter().min().unwrap();
        let max_lx = *lx_list.iter().max().unwrap();
        let min_rx = *rx_list.iter().min().unwrap();
        let max_rx = *rx_list.iter().max().unwrap();
        if max_lx.saturating_sub(min_lx) > max_drift || max_rx.saturating_sub(min_rx) > max_drift {
            continue;
        }
        let refined_sp = (lines[4] - lines[0]) * 0.25;
        let avg_thick = (thick_sum / 5.0).max(1.0);
        if refined_sp < 4.0 || avg_thick > refined_sp * 0.62 {
            continue;
        }
        lx_list.sort();
        rx_list.sort();
        staves.push(StaffBand {
            lines,
            space: refined_sp,
            line_thick: avg_thick,
            left_x: lx_list[2].saturating_sub(2),
            right_x: (rx_list[2] + 2).min(w - 1),
            barlines: Vec::new(),
        });
    }

    staves.sort_by(|a, b| a.lines[0].partial_cmp(&b.lines[0]).unwrap_or(std::cmp::Ordering::Equal));
    // Reject stray tiny footnote incipits (e.g. `*) orig.`) that don't match page staff spacing
    if staves.len() >= 3 {
        let mut sps: Vec<f32> = staves.iter().map(|s| s.space).collect();
        sps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med_sp = sps[sps.len() / 2];
        staves.retain(|s| s.space >= med_sp * 0.72 && s.space <= med_sp * 1.35);
    }
    staves
}

fn group_staves_into_systems(bin: &[u8], staves: &[StaffBand], w: usize) -> Vec<Vec<usize>> {
    if staves.is_empty() {
        return Vec::new();
    }
    let mut groups: Vec<Vec<usize>> = vec![vec![0]];
    for i in 1..staves.len() {
        let prev = &staves[i - 1];
        let cur = &staves[i];
        let sp = (prev.space + cur.space) * 0.5;
        let gap = cur.top_y() - prev.bot_y();
        let aligned_x = (cur.left_x as isize - prev.left_x as isize).abs() < (sp * 3.0) as isize;

        // Check left-edge vertical barline/brace connecting prev.bot_y()..cur.top_y()
        let x0 = prev.left_x.min(cur.left_x).saturating_sub(2);
        let x1 = (prev.left_x.max(cur.left_x) + (sp * 1.5) as usize).min(w - 1);
        let y0 = prev.bot_y().round().max(0.0) as usize;
        let y1 = cur.top_y().round().max(0.0) as usize;
        let mut connected = false;
        if y1 > y0 && x1 >= x0 {
            let span_h = (y1 - y0).max(1);
            for x in x0..=x1 {
                let dark = (y0..y1).filter(|&y| bin[y * w + x] != 0).count();
                if dark as f32 / span_h as f32 >= 0.72 {
                    connected = true;
                    break;
                }
            }
        }

        if aligned_x && (connected || (gap > sp * 0.8 && gap < sp * 8.5)) {
            groups.last_mut().unwrap().push(i);
        } else {
            groups.push(vec![i]);
        }
    }
    groups
}

fn estimate_staves_per_system(groups: &[Vec<usize>]) -> usize {
    if groups.is_empty() {
        return 1;
    }
    let mut counts: Vec<usize> = groups.iter().map(|g| g.len()).collect();
    counts.sort();
    counts[counts.len() / 2].clamp(1, 4)
}

fn remove_staff_lines(bin: &[u8], w: usize, h: usize, staves: &[StaffBand]) -> Vec<u8> {
    let mut out = bin.to_vec();
    for st in staves {
        let x0 = st.left_x.saturating_sub(2);
        let x1 = (st.right_x + 2).min(w - 1);
        // Measure the true median vertical thickness of bare staff lines (avoiding thick
        // antialiased comb windows that could overestimate line thickness and erase noteheads).
        let mut run_samples: Vec<usize> = Vec::new();
        let step_x = ((x1 - x0) / 120).max(1);
        for &ly in &st.lines {
            let yi = (ly.round() as isize).clamp(0, (h - 1) as isize) as usize;
            let mut x = x0;
            while x <= x1 {
                if bin[yi * w + x] != 0 {
                    let mut top = yi;
                    while top > 0 && bin[(top - 1) * w + x] != 0 && yi - top < 20 {
                        top -= 1;
                    }
                    let mut bot = yi;
                    while bot + 1 < h && bin[(bot + 1) * w + x] != 0 && bot - yi < 20 {
                        bot += 1;
                    }
                    let run = bot - top + 1;
                    if run <= (st.space * 0.65).ceil() as usize {
                        run_samples.push(run);
                    }
                }
                x += step_x;
            }
        }
        let true_thick = if !run_samples.is_empty() {
            run_samples.sort_unstable();
            run_samples[run_samples.len() / 2] as f32
        } else {
            st.line_thick.min(st.space * 0.30)
        };
        let max_run = (true_thick * 1.40)
            .ceil()
            .min((st.space * 0.65).floor())
            .max(2.0) as usize;

        for &ly in &st.lines {
            let cy = ly.round() as isize;
            for x in x0..=x1 {
                let yi = cy.clamp(0, (h - 1) as isize) as usize;
                // Find ink run crossing cy (within ±1px)
                let anchor = if bin[yi * w + x] != 0 {
                    Some(yi)
                } else if yi > 0 && bin[(yi - 1) * w + x] != 0 {
                    Some(yi - 1)
                } else if yi + 1 < h && bin[(yi + 1) * w + x] != 0 {
                    Some(yi + 1)
                } else {
                    None
                };
                if let Some(ay) = anchor {
                    let mut top = ay;
                    while top > 0 && bin[(top - 1) * w + x] != 0 {
                        top -= 1;
                    }
                    let mut bot = ay;
                    while bot + 1 < h && bin[(bot + 1) * w + x] != 0 {
                        bot += 1;
                    }
                    if bot - top + 1 <= max_run {
                        for yy in top..=bot {
                            out[yy * w + x] = 0;
                        }
                    }
                }
            }
        }
    }
    out
}

fn detect_barlines(bin: &[u8], w: usize, h: usize, st: &StaffBand) -> Vec<f32> {
    let y0 = st.top_y().round().max(0.0) as usize;
    let y1 = (st.bot_y().round() as usize).min(h - 1);
    if y1 <= y0 {
        return Vec::new();
    }
    let staff_h = (y1 - y0 + 1) as f32;
    let x0 = st.left_x;
    let x1 = st.right_x.min(w - 1);

    let mut is_bar = vec![false; w];
    for x in x0..=x1 {
        let mut dark = 0usize;
        let mut max_gap = 0usize;
        let mut cur_gap = 0usize;
        for y in y0..=y1 {
            if bin[y * w + x] != 0 {
                dark += 1;
                cur_gap = 0;
            } else {
                cur_gap += 1;
                max_gap = max_gap.max(cur_gap);
            }
        }
        // A real barline spans nearly the entire staff height with minimal gaps
        if dark as f32 >= staff_h * 0.90 && max_gap as f32 <= (st.space * 0.25).max(1.5) {
            is_bar[x] = true;
        }
    }

    // Collapse adjacent barline columns into centers; skip overly thick blobs or stems with attached noteheads/digits
    let mut raw_bars: Vec<f32> = Vec::new();
    let max_bar_w = (st.space * 0.65).max(3.0) as usize;
    let probe_dx = (st.space * 0.35).round().max(2.0) as usize;
    let line_margin = (st.line_thick * 0.9 + 1.0).max(1.5);
    let mut x = x0;
    while x <= x1 {
        if is_bar[x] {
            let bx0 = x;
            while x <= x1 && is_bar[x] {
                x += 1;
            }
            let bx1 = x - 1;
            if bx1 - bx0 + 1 <= max_bar_w {
                // Reject columns flanked immediately by thick ink (notehead attached to a stem, or time-sig digit)
                let mut left_nonline = 0usize;
                let mut right_nonline = 0usize;
                let lx = bx0.saturating_sub(probe_dx);
                let rx = (bx1 + probe_dx).min(w - 1);
                for y in y0..=y1 {
                    let on_line = st.lines.iter().any(|&ly| (y as f32 - ly).abs() <= line_margin);
                    if !on_line {
                        if lx < bx0 && bin[y * w + lx] != 0 {
                            left_nonline += 1;
                        }
                        if rx > bx1 && bin[y * w + rx] != 0 {
                            right_nonline += 1;
                        }
                    }
                }
                let max_flank = (st.space * 0.42).ceil() as usize;
                let is_outer_edge = bx0 <= x0 + (st.space * 0.5) as usize || bx1 + (st.space * 0.8) as usize >= x1;
                // A note stem on a ledger note continues vertically well above lines[0] or below lines[4]
                let mut stem_above = 0usize;
                let mut stem_below = 0usize;
                let ext_h = (st.space * 1.15).round().max(4.0) as usize;
                if y0 >= 3 {
                    let ay0 = y0.saturating_sub(ext_h + 2);
                    let ay1 = y0.saturating_sub(2);
                    for y in ay0..=ay1 {
                        if (bx0..=bx1).any(|xx| bin[y * w + xx] != 0) {
                            stem_above += 1;
                        }
                    }
                }
                if y1 + 3 < h {
                    let by0 = (y1 + 2).min(h - 1);
                    let by1 = (y1 + ext_h + 2).min(h - 1);
                    for y in by0..=by1 {
                        if (bx0..=bx1).any(|xx| bin[y * w + xx] != 0) {
                            stem_below += 1;
                        }
                    }
                }
                let is_passing_stem = (stem_above >= (ext_h as f32 * 0.72) as usize && stem_below < 3)
                    || (stem_below >= (ext_h as f32 * 0.72) as usize && stem_above < 3);

                if is_outer_edge || (!is_passing_stem && left_nonline <= max_flank && right_nonline <= max_flank) {
                    raw_bars.push((bx0 + bx1) as f32 * 0.5);
                }
            }
        } else {
            x += 1;
        }
    }

    // Cluster double barlines / final bars within 1.2 * sp
    let mut merged: Vec<f32> = Vec::new();
    for bx in raw_bars {
        if let Some(last) = merged.last_mut() {
            if bx - *last < st.space * 1.25 {
                *last = (*last + bx) * 0.5;
                continue;
            }
        }
        merged.push(bx);
    }
    merged
}

fn measure_spans_for_staff(st: &StaffBand, w: usize) -> Vec<(usize, usize)> {
    let mut edges: Vec<f32> = Vec::new();
    edges.push(st.left_x as f32);
    for &bx in &st.barlines {
        if bx > st.left_x as f32 + st.space * 2.5 && bx < st.right_x as f32 - st.space * 1.2 {
            edges.push(bx);
        }
    }
    edges.push(st.right_x as f32);

    let mut spans = Vec::new();
    for pair in edges.windows(2) {
        let a = pair[0].round().max(0.0) as usize;
        let b = (pair[1].round() as usize).min(w - 1);
        if b > a + (st.space * 1.8) as usize {
            spans.push((a, b));
        }
    }
    spans
}

fn detect_header_end_x(nostaff: &[u8], w: usize, h: usize, st: &StaffBand, mx0: usize, mx1: usize) -> usize {
    // Skip initial clef ink in the first ~3.0 * sp of the staff
    let skip_min = (mx0 + (st.space * 2.7).round() as usize).min(mx1);
    let y0 = (st.top_y() - st.space * 1.5).max(0.0) as usize;
    let y1 = (st.bot_y() + st.space * 1.5).min((h - 1) as f32) as usize;

    // Look for a whitespace gap after the clef glyph
    let search_end = (mx0 + (st.space * 5.2).round() as usize).min(mx1);
    let mut empty_run = 0usize;
    for x in skip_min..search_end {
        let col_ink = (y0..=y1).any(|y| nostaff[y * w + x] != 0);
        if !col_ink {
            empty_run += 1;
            if empty_run >= (st.space * 0.28).max(2.0) as usize {
                return x;
            }
        } else {
            empty_run = 0;
        }
    }
    skip_min
}

fn guess_clef(nostaff: &[u8], w: usize, h: usize, st: &StaffBand) -> ClefType {
    let sp = st.space;
    let x0 = st.left_x;
    let x1 = (st.left_x + (sp * 3.8).round() as usize).min(w - 1);
    let y_above = (st.top_y() - sp * 1.6).max(0.0) as usize;
    let y_below = (st.bot_y() + sp * 1.6).min((h - 1) as f32) as usize;
    let y_top = st.top_y().round().max(0.0) as usize;
    let y_bot = (st.bot_y().round() as usize).min(h - 1);
    let y_mid = ((y_top + y_bot) / 2).min(h - 1);

    let count = |xa: usize, xb: usize, ya: usize, yb: usize| -> usize {
        if yb < ya || xb < xa {
            return 0;
        }
        let mut c = 0usize;
        for y in ya..=yb {
            for x in xa..=xb {
                if nostaff[y * w + x] != 0 {
                    c += 1;
                }
            }
        }
        c
    };
    let above_ink = count(x0, x1, y_above, y_top.saturating_sub(1));
    let below_ink = count(x0, x1, (y_bot + 1).min(h - 1), y_below);
    let upper_half = count(x0, x1, y_top, y_mid);
    let lower_half = count(x0, x1, y_mid, y_bot);
    let total_staff = (upper_half + lower_half).max(1) as f32;
    let protrude_ratio = (above_ink + below_ink) as f32 / total_staff;

    // Treble G-clef protrudes substantially above line 0 AND below line 4.
    // Bass F-clef concentrates inside the upper lines (0..3) with minimal protrusion.
    if protrude_ratio >= 0.16 {
        ClefType::Treble
    } else if upper_half as f32 > lower_half as f32 * 1.15 {
        ClefType::Bass
    } else {
        ClefType::Treble
    }
}

fn recognize_measure_symbols(
    nostaff: &[u8],
    w: usize,
    h: usize,
    st: &StaffBand,
    x0: usize,
    x1: usize,
    is_first_in_system: bool,
    raw_mx0: usize,
) -> (Vec<RawNote>, Vec<RawRest>, Option<i8>) {
    let sp = st.space;
    let y0 = (st.top_y() - sp * 4.0).max(0.0) as usize;
    let y1 = (st.bot_y() + sp * 4.0).min((h - 1) as f32) as usize;
    if x1 <= x0 + 2 || y1 <= y0 + 2 {
        return (Vec::new(), Vec::new(), None);
    }
    let mw = x1 - x0 + 1;
    let mh = y1 - y0 + 1;

    // Copy measure sub-region
    let mut sub = vec![0u8; mw * mh];
    for sy in 0..mh {
        let src = (y0 + sy) * w + x0;
        let dst = sy * mw;
        sub[dst..dst + mw].copy_from_slice(&nostaff[src..src + mw]);
    }

    // Also clear any leftover thin barline pixels on the left/right edges (2px)
    let edge_clr = (sp * 0.25).ceil().max(2.0) as usize;
    for sy in 0..mh {
        for sx in 0..edge_clr.min(mw) {
            sub[sy * mw + sx] = 0;
            sub[sy * mw + mw - 1 - sx] = 0;
        }
    }

    // A. Detect vertical stems (runs of height >= 1.85*sp)
    let mut stems = detect_stems(&sub, mw, mh, sp);

    // B. Detect beams connecting stems and assign beam count (1=eighth, 2=16th, 3=32nd)
    detect_beams(&sub, mw, mh, sp, &mut stems);

    // C. Erase thin stems and horizontal beam bars into a clean notehead/symbol mask
    let mut sym = sub.clone();
    erase_stems_and_beams(&mut sym, mw, mh, sp, &stems);

    // D. Connected component analysis on symbol mask
    let blobs = extract_blobs(&sym, mw, mh, 4);

    let mut notes: Vec<RawNote> = Vec::new();
    let mut dots: Vec<Blob> = Vec::new();
    let mut accs: Vec<Blob> = Vec::new();
    let mut rests: Vec<RawRest> = Vec::new();
    let mut rest_or_ts_blobs: Vec<Blob> = Vec::new();

    for b in blobs {
        let bw = b.w() as f32;
        let bh = b.h() as f32;
        let fill = b.fill();
        let abs_cx = x0 as f32 + b.cx;
        let abs_cy = y0 as f32 + b.cy;

        // Check if blob is an augmentation dot
        if bw >= sp * 0.14 && bw <= sp * 0.52 && bh >= sp * 0.14 && bh <= sp * 0.52 && fill >= 0.42 {
            dots.push(b);
            continue;
        }

        // Ignore tiny noise speckles
        if bw < sp * 0.28 || bh < sp * 0.24 {
            continue;
        }

        // Whole/half rest small thick horizontal rectangle sitting inside staff
        if bw >= sp * 0.72
            && bw <= sp * 1.65
            && bh >= sp * 0.26
            && bh <= sp * 0.76
            && fill >= 0.62
            && abs_cy >= st.lines[1] - sp * 0.3
            && abs_cy <= st.lines[3] + sp * 0.3
        {
            let is_whole = abs_cy < st.lines[2] - sp * 0.12;
            rests.push(RawRest {
                cx: abs_cx,
                duration: if is_whole { DurationType::Whole } else { DurationType::Half },
                is_measure: is_whole,
                bx: x0 + b.min_x,
                by: y0 + b.min_y,
                bw: b.w(),
                bh: b.h(),
            });
            continue;
        }

        // Open/hollow notehead (half or whole)
        // Inside the staff allow stemless whole notes; outside require reasonable ledger range.
        let in_core_staff = abs_cy >= st.top_y() - sp * 1.15 && abs_cy <= st.bot_y() + sp * 1.15;
        let in_ledger_zone = abs_cy >= st.top_y() - sp * 3.6 && abs_cy <= st.bot_y() + sp * 2.8;
        let is_open_dims = bw >= sp * 0.80 && bw <= sp * 2.25 && bh >= sp * 0.64 && bh <= sp * 1.42;
        if is_open_dims && in_ledger_zone && fill >= 0.20 && fill <= 0.64 && has_bright_hole(&sym, mw, &b) {
            let stem_idx = find_attached_stem(&b, &stems, sp);
            if in_core_staff || stem_idx.is_some() {
                let dur = if stem_idx.is_some() {
                    DurationType::Half
                } else {
                    DurationType::Whole
                };
                notes.push(RawNote {
                    cx: abs_cx,
                    cy: abs_cy,
                    open: true,
                    stem_idx,
                    dotted: false,
                    accidental: None,
                    duration: dur,
                    bx: x0 + b.min_x,
                    by: y0 + b.min_y,
                    bw: b.w(),
                    bh: b.h(),
                });
                continue;
            }
        }

        // Filled notehead (quarter / eighth / sixteenth)
        // Outside the staff corridor, require an attached stem so dynamics (mp/ff/fz), hairpins,
        // tempo words (risoluto/rit.), trills, and standalone fingerings are ignored.
        let is_filled_dims = bw >= sp * 0.68 && bw <= sp * 1.85 && bh >= sp * 0.58 && bh <= sp * 1.45;
        if is_filled_dims && in_ledger_zone && fill >= 0.44 {
            let stem_idx = find_attached_stem(&b, &stems, sp);
            if in_core_staff || stem_idx.is_some() {
                notes.push(RawNote {
                    cx: abs_cx,
                    cy: abs_cy,
                    open: false,
                    stem_idx,
                    dotted: false,
                    accidental: None,
                    duration: DurationType::Quarter,
                    bx: x0 + b.min_x,
                    by: y0 + b.min_y,
                    bw: b.w(),
                    bh: b.h(),
                });
                continue;
            }
        }

        // Tall stacked filled noteheads (chord cluster touching on a stem)
        let stem_idx = find_attached_stem(&b, &stems, sp);
        if stem_idx.is_some() && bw >= sp * 0.68 && bw <= sp * 1.95 && bh > sp * 1.45 && bh <= sp * 4.5 && fill >= 0.36 {
            let count = (bh / (sp * 0.95)).round().clamp(2.0, 4.0) as usize;
            let step_h = bh / count as f32;
            for k in 0..count {
                let sub_cy = y0 as f32 + b.min_y as f32 + (k as f32 + 0.5) * step_h;
                notes.push(RawNote {
                    cx: abs_cx,
                    cy: sub_cy,
                    open: false,
                    stem_idx,
                    dotted: false,
                    accidental: None,
                    duration: DurationType::Quarter,
                    bx: x0 + b.min_x,
                    by: (sub_cy - step_h * 0.5).max(0.0) as usize,
                    bw: b.w(),
                    bh: step_h.round().max(1.0) as usize,
                });
            }
            continue;
        }

        // Accidental candidate (#, b, natural)
        if bw >= sp * 0.36 && bw <= sp * 1.25 && bh >= sp * 1.15 && bh <= sp * 3.1 && stem_idx.is_none() {
            accs.push(b);
            continue;
        }

        // Time-sig / quarter rest / eighth rest candidate
        if bw >= sp * 0.45 && bw <= sp * 1.7 && bh >= sp * 1.2 && bh <= sp * 3.7 && stem_idx.is_none() {
            rest_or_ts_blobs.push(b);
        }
    }

    // E. Determine final durations from stems, beams, and flags
    for n in &mut notes {
        if !n.open {
            if let Some(si) = n.stem_idx {
                let stem = &stems[si];
                n.duration = match stem.beam_count {
                    3..=9 => DurationType::ThirtySecond,
                    2 => DurationType::Sixteenth,
                    1 => DurationType::Eighth,
                    _ => {
                        if stem.has_flag || has_stem_flag(&sub, mw, mh, sp, stem, n.cy - y0 as f32) {
                            DurationType::Eighth
                        } else {
                            DurationType::Quarter
                        }
                    }
                };
            }
        }
    }

    // F. Attach augmentation dots to nearest notehead on their left
    for d in &dots {
        let dx = x0 as f32 + d.cx;
        let dy = y0 as f32 + d.cy;
        let mut best: Option<(usize, f32)> = None;
        for (ni, n) in notes.iter().enumerate() {
            let horiz = dx - n.cx;
            let vert = (dy - n.cy).abs();
            if horiz >= sp * 0.45 && horiz <= sp * 1.95 && vert <= sp * 0.72 {
                let dist = horiz + vert;
                if best.map(|(_, bd)| dist < bd).unwrap_or(true) {
                    best = Some((ni, dist));
                }
            }
        }
        if let Some((ni, _)) = best {
            notes[ni].dotted = true;
        }
    }

    // G. Separate key signature accidentals from note accidentals
    let first_note_x = notes
        .iter()
        .map(|n| n.cx)
        .fold(f32::INFINITY, f32::min);
    let mut ks_est: Option<i8> = None;
    let mut ks_count = 0i8;
    let mut ks_sharps = 0i32;
    let mut ks_flats = 0i32;

    for a in &accs {
        let ax = x0 as f32 + a.cx;
        let ay = y0 as f32 + a.cy;
        let kind = classify_accidental(&sym, mw, a);

        if is_first_in_system
            && first_note_x.is_finite()
            && ax > raw_mx0 as f32 + sp * 3.0
            && ax < first_note_x - sp * 1.9
            && ax < raw_mx0 as f32 + sp * 9.5
        {
            ks_count += 1;
            if kind > 0 {
                ks_sharps += 1;
            } else if kind < 0 {
                ks_flats += 1;
            }
            continue;
        }

        // Attach to nearest notehead to the right
        let mut best: Option<(usize, f32)> = None;
        for (ni, n) in notes.iter().enumerate() {
            let horiz = n.cx - ax;
            let vert = (ay - n.cy).abs();
            if horiz >= sp * 0.45 && horiz <= sp * 2.6 && vert <= sp * 1.25 {
                let dist = horiz + vert;
                if best.map(|(_, bd)| dist < bd).unwrap_or(true) {
                    best = Some((ni, dist));
                }
            }
        }
        if let Some((ni, _)) = best {
            notes[ni].accidental = Some(kind);
        }
    }
    if is_first_in_system && ks_count > 0 {
        let sign = if ks_flats > ks_sharps { -1 } else { 1 };
        ks_est = Some(sign * ks_count.min(7));
    }

    // H. Classify non-time-sig isolated rests (skip left-side time signature digits in m.1)
    for b in rest_or_ts_blobs {
        let abs_cx = x0 as f32 + b.cx;
        let abs_cy = y0 as f32 + b.cy;
        let bh = b.h() as f32;
        if is_first_in_system && abs_cx < first_note_x - sp * 0.9 && abs_cx < raw_mx0 as f32 + sp * 10.5 {
            continue; // likely time signature digit
        }
        if abs_cy >= st.top_y() - sp * 0.4 && abs_cy <= st.bot_y() + sp * 0.4 {
            let dur = if bh >= sp * 2.1 {
                DurationType::Quarter
            } else {
                DurationType::Eighth
            };
            rests.push(RawRest {
                cx: abs_cx,
                duration: dur,
                is_measure: false,
                bx: x0 + b.min_x,
                by: y0 + b.min_y,
                bw: b.w(),
                bh: b.h(),
            });
        }
    }

    // Filter stray duplicate noteheads from split artifacts (too close in both X and Y)
    let mut cleaned: Vec<RawNote> = Vec::with_capacity(notes.len());
    for n in notes {
        let dup = cleaned.iter().any(|e| {
            (e.cx - n.cx).abs() < sp * 0.42 && (e.cy - n.cy).abs() < sp * 0.42
        });
        if !dup {
            cleaned.push(n);
        }
    }

    (cleaned, rests, ks_est)
}

fn detect_stems(sub: &[u8], mw: usize, mh: usize, sp: f32) -> Vec<StemInfo> {
    let min_h = (sp * 1.95).ceil() as usize;
    let max_gap = (sp * 0.16).floor().max(1.0) as usize;
    let mut raw: Vec<(f32, usize, usize)> = Vec::new();

    for x in 1..mw.saturating_sub(1) {
        let mut y = 0usize;
        while y < mh {
            if sub[y * mw + x] != 0 {
                let y0 = y;
                let mut last_ink = y;
                let mut gap = 0usize;
                y += 1;
                while y < mh {
                    if sub[y * mw + x] != 0 {
                        last_ink = y;
                        gap = 0;
                    } else {
                        gap += 1;
                        if gap > max_gap {
                            break;
                        }
                    }
                    y += 1;
                }
                let run_h = last_ink - y0 + 1;
                if run_h >= min_h {
                    // Confirm it's genuinely thin over most of its height (not a solid square)
                    let mut narrow_rows = 0usize;
                    let max_thin_w = (sp * 0.46).max(3.0) as usize;
                    for yy in y0..=last_ink {
                        let mut lx = x;
                        while lx > 0 && sub[yy * mw + lx - 1] != 0 && x - lx < max_thin_w {
                            lx -= 1;
                        }
                        let mut rx = x;
                        while rx + 1 < mw && sub[yy * mw + rx + 1] != 0 && rx - x < max_thin_w {
                            rx += 1;
                        }
                        if rx - lx + 1 <= max_thin_w {
                            narrow_rows += 1;
                        }
                    }
                    if narrow_rows as f32 >= run_h as f32 * 0.58 {
                        raw.push((x as f32, y0, last_ink));
                    }
                }
            } else {
                y += 1;
            }
        }
    }

    // Merge adjacent columns belonging to the same stem
    raw.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut stems: Vec<StemInfo> = Vec::new();
    for (x, yt, yb) in raw {
        if let Some(last) = stems.last_mut() {
            if (x - last.x).abs() <= (sp * 0.35).max(2.5)
                && (yt as f32 - last.y_bot).min(last.y_top - yb as f32) <= sp * 0.5
            {
                let overlap = (last.y_bot.min(yb as f32)) - (last.y_top.max(yt as f32));
                if overlap > sp * 0.8 {
                    last.x = (last.x + x) * 0.5;
                    last.y_top = last.y_top.min(yt as f32);
                    last.y_bot = last.y_bot.max(yb as f32);
                    continue;
                }
            }
        }
        stems.push(StemInfo {
            x,
            y_top: yt as f32,
            y_bot: yb as f32,
            beam_count: 0,
            has_flag: false,
        });
    }
    stems
}

fn detect_beams(sub: &[u8], mw: usize, mh: usize, sp: f32, stems: &mut [StemInfo]) {
    let n = stems.len();
    for i in 0..n {
        for j in (i + 1)..n {
            let dx = stems[j].x - stems[i].x;
            if dx < sp * 0.8 || dx > sp * 10.5 {
                continue;
            }
            // Check both top-tip connection (stem up) and bottom-tip connection (stem down)
            for &(ya, yb) in &[
                (stems[i].y_top, stems[j].y_top),
                (stems[i].y_bot, stems[j].y_bot),
            ] {
                if (ya - yb).abs() > sp * 2.8 {
                    continue;
                }
                let x_a = stems[i].x.round().max(0.0) as usize;
                let x_b = (stems[j].x.round() as usize).min(mw - 1);
                let mut hit = 0usize;
                let mut total = 0usize;
                for x in (x_a + 1)..x_b {
                    total += 1;
                    let t = (x as f32 - stems[i].x) / dx;
                    let y_est = ya + t * (yb - ya);
                    let y_lo = (y_est - sp * 0.25).round().max(0.0) as usize;
                    let y_hi = (y_est + sp * 0.25).round().min((mh - 1) as f32) as usize;
                    if (y_lo..=y_hi).any(|yy| sub[yy * mw + x] != 0) {
                        hit += 1;
                    }
                }
                if total > 0 && hit as f32 / total as f32 >= 0.78 {
                    // Count stacked beam bands along midpoint column
                    let mid_x = (x_a + x_b) / 2;
                    let mid_y = (ya + yb) * 0.5;
                    let win_lo = (mid_y - sp * 1.4).max(0.0) as usize;
                    let win_hi = (mid_y + sp * 1.4).min((mh - 1) as f32) as usize;
                    let mut bands = 0u8;
                    let mut in_band = false;
                    let mut band_h = 0usize;
                    let min_bh = (sp * 0.22).max(2.0) as usize;
                    for yy in win_lo..=win_hi {
                        let d = sub[yy * mw + mid_x] != 0;
                        if d {
                            band_h += 1;
                            if !in_band && band_h >= min_bh {
                                bands += 1;
                                in_band = true;
                            }
                        } else {
                            in_band = false;
                            band_h = 0;
                        }
                    }
                    let bc = bands.clamp(1, 3);
                    stems[i].beam_count = stems[i].beam_count.max(bc);
                    stems[j].beam_count = stems[j].beam_count.max(bc);
                }
            }
        }
    }
}

fn erase_stems_and_beams(sym: &mut [u8], mw: usize, mh: usize, sp: f32, stems: &[StemInfo]) {
    let half_stem = (sp * 0.22).ceil().max(2.0) as isize;
    for stem in stems {
        let sx = stem.x.round() as isize;
        let yt = stem.y_top.round().max(0.0) as usize;
        let yb = (stem.y_bot.round() as usize).min(mh - 1);
        for y in yt..=yb {
            // Only clear narrow horizontal spans (so noteheads attached to stems remain intact!)
            let mut lx = sx.clamp(0, (mw - 1) as isize) as usize;
            while lx > 0 && sym[y * mw + lx - 1] != 0 && sx - lx as isize <= half_stem + 2 {
                lx -= 1;
            }
            let mut rx = sx.clamp(0, (mw - 1) as isize) as usize;
            while rx + 1 < mw && sym[y * mw + rx + 1] != 0 && rx as isize - sx <= half_stem + 2 {
                rx += 1;
            }
            if (rx - lx + 1) as f32 <= sp * 0.56 {
                for x in lx..=rx {
                    sym[y * mw + x] = 0;
                }
            }
        }
    }

    // Clear thick horizontal beam runs connecting stems
    let max_beam_h = (sp * 0.68).ceil().max(4.0) as usize;
    let min_beam_w = (sp * 1.4).ceil() as usize;
    for y in 0..mh {
        let mut x = 0usize;
        while x < mw {
            if sym[y * mw + x] != 0 {
                let x0 = x;
                while x < mw && sym[y * mw + x] != 0 {
                    x += 1;
                }
                let x1 = x - 1;
                if x1 - x0 + 1 >= min_beam_w {
                    for xx in x0..=x1 {
                        let mut top = y;
                        while top > 0 && sym[(top - 1) * mw + xx] != 0 {
                            top -= 1;
                        }
                        let mut bot = y;
                        while bot + 1 < mh && sym[(bot + 1) * mw + xx] != 0 {
                            bot += 1;
                        }
                        if bot - top + 1 <= max_beam_h {
                            for yy in top..=bot {
                                sym[yy * mw + xx] = 0;
                            }
                        }
                    }
                }
            } else {
                x += 1;
            }
        }
    }
}

fn has_stem_flag(sub: &[u8], mw: usize, mh: usize, sp: f32, stem: &StemInfo, note_cy: f32) -> bool {
    let tip_y = if (note_cy - stem.y_top).abs() > (note_cy - stem.y_bot).abs() {
        stem.y_top
    } else {
        stem.y_bot
    };
    let x0 = (stem.x + sp * 0.25).round().max(0.0) as usize;
    let x1 = (stem.x + sp * 1.25).round().min((mw - 1) as f32) as usize;
    let y0 = (tip_y - sp * 0.25).round().max(0.0) as usize;
    let y1 = (tip_y + sp * 1.4).round().min((mh - 1) as f32) as usize;
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let mut count = 0usize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            if sub[y * mw + x] != 0 {
                count += 1;
            }
        }
    }
    count as f32 >= sp * sp * 0.26
}

fn find_attached_stem(b: &Blob, stems: &[StemInfo], sp: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (si, st) in stems.iter().enumerate() {
        let near_left = (st.x - b.min_x as f32).abs() <= sp * 0.50;
        let near_right = (st.x - b.max_x as f32).abs() <= sp * 0.50;
        let y_overlap = st.y_bot >= b.min_y as f32 - sp * 0.45 && st.y_top <= b.max_y as f32 + sp * 0.45;
        if (near_left || near_right) && y_overlap {
            let d = (st.x - b.cx).abs();
            if best.map(|(_, bd)| d < bd).unwrap_or(true) {
                best = Some((si, d));
            }
        }
    }
    best.map(|(i, _)| i)
}

fn has_bright_hole(mask: &[u8], mw: usize, b: &Blob) -> bool {
    let bw = b.w();
    let bh = b.h();
    if bw < 5 || bh < 4 {
        return false;
    }
    let x0 = b.min_x + bw / 3;
    let x1 = b.max_x - bw / 3;
    let y0 = b.min_y + bh / 3;
    let y1 = b.max_y - bh / 3;
    let mut white = 0usize;
    let mut total = 0usize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            total += 1;
            if mask[y * mw + x] == 0 {
                white += 1;
            }
        }
    }
    total > 0 && white as f32 / total as f32 >= 0.35
}

fn classify_accidental(mask: &[u8], mw: usize, b: &Blob) -> i8 {
    let bh = b.h().max(1);
    let mid_y = b.min_y + bh / 2;
    let mut top_ink = 0usize;
    let mut bot_ink = 0usize;
    for y in b.min_y..=b.max_y {
        let mut row_ink = 0usize;
        for x in b.min_x..=b.max_x {
            if mask[y * mw + x] != 0 {
                row_ink += 1;
            }
        }
        if y < mid_y {
            top_ink += row_ink;
        } else {
            bot_ink += row_ink;
        }
    }
    // Flat has thin stem on top and rounded loop on bottom -> noticeably bottom-heavy
    if bot_ink as f32 > top_ink as f32 * 1.45 {
        -1
    } else if (top_ink as f32 - bot_ink as f32).abs() < (top_ink + bot_ink).max(1) as f32 * 0.22 {
        1
    } else {
        0
    }
}

fn extract_blobs(mask: &[u8], mw: usize, mh: usize, min_area: usize) -> Vec<Blob> {
    let mut visited = vec![false; mw * mh];
    let mut blobs = Vec::new();
    let mut q: VecDeque<(usize, usize)> = VecDeque::new();

    for y in 0..mh {
        for x in 0..mw {
            let idx = y * mw + x;
            if mask[idx] == 0 || visited[idx] {
                continue;
            }
            visited[idx] = true;
            q.push_back((x, y));
            let mut min_x = x;
            let mut max_x = x;
            let mut min_y = y;
            let mut max_y = y;
            let mut area = 0usize;
            let mut sx = 0f64;
            let mut sy = 0f64;

            while let Some((cx, cy)) = q.pop_front() {
                area += 1;
                sx += cx as f64;
                sy += cy as f64;
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);

                let ny0 = cy.saturating_sub(1);
                let ny1 = (cy + 1).min(mh - 1);
                let nx0 = cx.saturating_sub(1);
                let nx1 = (cx + 1).min(mw - 1);
                for ny in ny0..=ny1 {
                    for nx in nx0..=nx1 {
                        let ni = ny * mw + nx;
                        if mask[ni] != 0 && !visited[ni] {
                            visited[ni] = true;
                            q.push_back((nx, ny));
                        }
                    }
                }
            }

            if area >= min_area {
                blobs.push(Blob {
                    min_x,
                    max_x,
                    min_y,
                    max_y,
                    area,
                    cx: (sx / area as f64) as f32,
                    cy: (sy / area as f64) as f32,
                });
            }
        }
    }
    blobs
}

fn infer_time_sig(sums: &[f32]) -> (u32, u32) {
    if sums.is_empty() {
        return (4, 4);
    }
    let mut s = sums.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let med = s[s.len() / 2];
    if (med - 2.0).abs() <= 0.35 {
        (2, 4)
    } else if (med - 3.0).abs() <= 0.4 {
        (3, 4)
    } else if (med - 6.0).abs() <= 0.55 {
        (6, 8)
    } else {
        (4, 4)
    }
}

fn key_sig_default_acc(diatonic_pos: i32, key_sig: i8) -> i8 {
    let step = diatonic_pos.rem_euclid(7); // C=0 D=1 E=2 F=3 G=4 A=5 B=6
    const SHARP_ORDER: [i32; 7] = [3, 0, 4, 1, 5, 2, 6]; // F C G D A E B
    const FLAT_ORDER: [i32; 7] = [6, 2, 5, 1, 4, 0, 3]; // B E A D G C F
    if key_sig > 0 {
        let n = (key_sig as usize).min(7);
        if SHARP_ORDER[..n].contains(&step) {
            return 1;
        }
    } else if key_sig < 0 {
        let n = ((-key_sig) as usize).min(7);
        if FLAT_ORDER[..n].contains(&step) {
            return -1;
        }
    }
    0
}

fn diatonic_and_acc_to_midi(diatonic_pos: i32, acc: i8) -> i32 {
    let octave = diatonic_pos.div_euclid(7);
    let step = diatonic_pos.rem_euclid(7);
    const SEMI: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
    (octave + 1) * 12 + SEMI[step as usize] + acc as i32
}

fn midi_to_diatonic_approx(midi: u8) -> i32 {
    let oct = (midi as i32).div_euclid(12) - 1;
    let pc = (midi % 12) as usize;
    const STEP: [i32; 12] = [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6];
    oct * 7 + STEP[pc]
}

fn midi_to_name(midi: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let oct = (midi as i32) / 12 - 1;
    format!("{}{}", NAMES[(midi % 12) as usize], oct)
}
