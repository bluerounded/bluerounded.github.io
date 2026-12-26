use std::collections::HashMap;

use crate::model::{ClefType, DisplayMode, RenderConfig, Score, StaffEvent};

#[derive(Debug, Clone)]
pub struct TempoSegment {
    pub start_tick: u32,
    pub start_sec: f64,
    pub bpm: f64,
}

#[derive(Debug, Clone)]
pub struct StaffLayout {
    pub staff_index: usize,
    pub part_index: usize,
    pub top_y: f32,
    pub is_first_in_part: bool,
    pub is_last_in_part: bool,
    pub part_staff_count: usize,
}

#[derive(Debug, Clone)]
pub struct BeamGroup {
    pub staff_index: usize,
    pub measure_index: usize,
    pub voice: u8,
    pub event_indices: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct VisibleAccidental {
    pub staff_index: usize,
    pub measure_index: usize,
    pub event_index: usize,
    pub note_index: usize,
    pub acc: i8,
}

#[derive(Debug, Clone)]
pub struct ScoreLayout {
    pub display_mode: DisplayMode,
    pub measures_per_screen: usize,
    pub page_count: usize,
    pub page_right_x: Vec<f32>,
    pub measure_page: Vec<usize>,
    pub staff_space: f32,
    pub header_height: f32,
    pub footer_height: f32,
    pub left_margin: f32,
    pub staff_layouts: Vec<StaffLayout>,
    pub measure_x: Vec<f32>,
    pub measure_w: Vec<f32>,
    pub measure_lead_pad: Vec<f32>,
    pub measure_beat1_x: Vec<f32>,
    pub measure_start_tick: Vec<u32>,
    pub measure_duration_tick: Vec<u32>,
    pub total_width: f32,
    pub tempo_segments: Vec<TempoSegment>,
    pub division: u32,
    pub beam_groups: Vec<BeamGroup>,
    pub visible_accidentals: HashMap<(usize, usize, usize, usize), i8>,
    pub measure_key_sigs: Vec<i8>,
    pub measure_time_sigs: Vec<(u32, u32)>,
}

impl ScoreLayout {
    pub fn build(score: &Score, config: &RenderConfig) -> Self {
        let w = config.width.max(320) as f32;
        let h = config.height.max(240) as f32;

        let header_height = if config.show_header {
            (h * 0.125).clamp(52.0, 128.0)
        } else {
            (h * 0.04).clamp(16.0, 36.0)
        };
        let footer_height = if config.show_progress_bar {
            (h * 0.095).clamp(40.0, 88.0)
        } else {
            (h * 0.04).clamp(16.0, 32.0)
        };

        let usable_h = (h - header_height - footer_height).max(120.0);

        // Determine visible staves preserving part grouping order
        let mut visible_staves: Vec<(usize, usize, bool, bool, usize)> = Vec::new();
        for part in &score.parts {
            if !part.visible {
                continue;
            }
            let cnt = part.staff_indices.len();
            for (pos, &s_idx) in part.staff_indices.iter().enumerate() {
                if s_idx < score.staves.len() {
                    visible_staves.push((s_idx, part.index, pos == 0, pos == cnt - 1, cnt));
                }
            }
        }
        if visible_staves.is_empty() && !score.staves.is_empty() {
            visible_staves.push((0, score.staves[0].part_index, true, true, 1));
        }

        // Compute ideal staff_space so all visible staves fit comfortably in Portrait, Square, and Landscape
        let mut total_units = 0.0f32;
        for (i, &(_, _, is_first, _, _)) in visible_staves.iter().enumerate() {
            if i > 0 {
                // Tighter gap between grand-staff staves, wider gap between distinct parts
                total_units += if is_first { 6.2 } else { 4.2 };
            }
            total_units += 4.0; // 5 lines = 4 staff spaces
        }
        let vertical_padding_units = 6.5;
        let auto_sp = usable_h / (total_units + vertical_padding_units).max(8.0);
        let base_cap = (h.min(w) * 0.025).clamp(7.0, 26.0);
        let staff_space = (auto_sp.min(base_cap) * config.staff_scale.clamp(0.6, 1.8)).clamp(5.0, 34.0);

        let actual_total_h = total_units * staff_space;
        let mut cur_y = header_height + (usable_h - actual_total_h) * 0.5;
        // Clamp so top staff doesn't collide with header when zoomed in
        cur_y = cur_y.max(header_height + staff_space * 2.2);

        let mut staff_layouts = Vec::with_capacity(visible_staves.len());
        for (i, &(s_idx, p_idx, is_first, is_last, cnt)) in visible_staves.iter().enumerate() {
            if i > 0 {
                cur_y += if is_first { 6.2 * staff_space } else { 4.2 * staff_space };
            }
            staff_layouts.push(StaffLayout {
                staff_index: s_idx,
                part_index: p_idx,
                top_y: cur_y,
                is_first_in_part: is_first,
                is_last_in_part: is_last,
                part_staff_count: cnt,
            });
            cur_y += 4.0 * staff_space;
        }

        // Compute sticky left margin width (accommodates optional part names, clef, and initial key sig)
        let part_label_w = if config.show_part_names {
            (staff_space * 6.8).clamp(54.0, (w * 0.14).max(70.0))
        } else {
            staff_space * 1.4
        };
        let initial_key = score
            .staves
            .first()
            .and_then(|s| s.measures.first())
            .and_then(|m| m.key_sig)
            .unwrap_or(0)
            .unsigned_abs() as f32;
        let clef_and_key_w = staff_space * (4.6 + initial_key * 1.05);
        let left_margin = (part_label_w + clef_and_key_w).clamp(62.0, w * 0.30);

        // Build measure geometry from reference staff (longest measure list)
        let measure_count = score.staves.iter().map(|s| s.measures.len()).max().unwrap_or(0);
        let px_per_quarter = staff_space * 6.4 * config.measure_spacing.clamp(0.6, 2.0);
        let n_per_screen = config.measures_per_screen.clamp(1, 12) as usize;

        let mut measure_x = vec![0.0f32; measure_count];
        let mut measure_w = vec![0.0f32; measure_count];
        let mut measure_lead_pad = vec![0.0f32; measure_count];
        let mut measure_beat1_x = vec![0.0f32; measure_count];
        let mut measure_start_tick = Vec::with_capacity(measure_count);
        let mut measure_duration_tick = Vec::with_capacity(measure_count);
        let mut measure_key_sigs = Vec::with_capacity(measure_count);
        let mut measure_time_sigs = Vec::with_capacity(measure_count);
        let mut measure_page = vec![0usize; measure_count];

        let mut raw_lead_pads = Vec::with_capacity(measure_count);
        let mut raw_bodies = Vec::with_capacity(measure_count);

        let mut cur_key: i8 = 0;
        let mut cur_ts: (u32, u32) = (4, 4);

        for m_idx in 0..measure_count {
            let ref_measure = score
                .staves
                .iter()
                .find_map(|s| s.measures.get(m_idx))
                .expect("measure index exists");
            let start_tick = ref_measure.start_tick;
            let dur_ticks = score
                .staves
                .iter()
                .filter_map(|s| s.measures.get(m_idx).map(|m| m.duration_ticks))
                .max()
                .unwrap_or(ref_measure.duration_ticks)
                .max(1);
            let quarters = dur_ticks as f32 / score.division.max(1) as f32;

            let mut max_events = 0usize;
            for st in &score.staves {
                if let Some(m) = st.measures.get(m_idx) {
                    if let Some(k) = m.key_sig {
                        cur_key = k;
                    }
                    if let Some(ts) = m.time_sig {
                        cur_ts = ts;
                    }
                    let count = m
                        .events
                        .iter()
                        .filter(|e| match e {
                            StaffEvent::Chord { is_grace, .. } => !*is_grace,
                            StaffEvent::Rest { .. } => true,
                        })
                        .count();
                    max_events = max_events.max(count);
                }
            }

            let has_ts = m_idx == 0 || ref_measure.time_sig.is_some();
            let has_mid_ks = m_idx > 0 && ref_measure.key_sig.is_some();
            let ks_pad = if has_mid_ks {
                ref_measure.key_sig.unwrap_or(0).unsigned_abs() as f32 * staff_space * 1.05
            } else {
                0.0
            };
            let lead_pad = staff_space * if has_ts { 4.2 } else { 1.4 } + ks_pad;

            let base_w = quarters * px_per_quarter;
            let density_w = (max_events as f32) * staff_space * 2.6;
            let body_w = base_w.max(density_w).max(staff_space * 11.0);

            raw_lead_pads.push(lead_pad);
            raw_bodies.push(body_w);
            measure_start_tick.push(start_tick);
            measure_duration_tick.push(dur_ticks);
            measure_key_sigs.push(cur_key);
            measure_time_sigs.push(cur_ts);
        }

        let mut page_count = 1usize;
        let mut page_right_x: Vec<f32> = Vec::new();
        let total_width;

        if config.display_mode == DisplayMode::Page && measure_count > 0 {
            let right_pad = (w * 0.032).clamp(16.0, 48.0);
            let page_avail_w = (w - left_margin - right_pad).max(120.0);
            page_count = (measure_count + n_per_screen - 1) / n_per_screen;
            page_right_x = Vec::with_capacity(page_count);

            for p in 0..page_count {
                let start_m = p * n_per_screen;
                let end_m = (start_m + n_per_screen).min(measure_count);
                let count_on_page = end_m - start_m;

                let lead_sum: f32 = (start_m..end_m).map(|m| raw_lead_pads[m]).sum();
                let body_sum: f32 = (start_m..end_m)
                    .map(|m| raw_bodies[m])
                    .sum::<f32>()
                    .max(1.0);

                let target_w = if count_on_page == n_per_screen {
                    page_avail_w
                } else {
                    page_avail_w * (count_on_page as f32 / n_per_screen as f32).clamp(0.32, 1.0)
                };
                let max_lead_budget = target_w * 0.45;
                let lead_scale = if lead_sum > max_lead_budget && lead_sum > 0.0 {
                    max_lead_budget / lead_sum
                } else {
                    1.0
                };
                let body_avail = (target_w - lead_sum * lead_scale).max(1.0);
                let body_scale = body_avail / body_sum;

                let mut rx = left_margin;
                for m in start_m..end_m {
                    let lp = raw_lead_pads[m] * lead_scale;
                    let mw = lp + raw_bodies[m] * body_scale;
                    measure_x[m] = rx;
                    measure_w[m] = mw;
                    measure_lead_pad[m] = lp;
                    measure_beat1_x[m] = rx + lp;
                    measure_page[m] = p;
                    rx += mw;
                }
                page_right_x.push(rx);
            }
            total_width = w;
        } else {
            // Scroll mode: continuous horizontal strip
            let mut running_x = staff_space * 2.0;
            for m_idx in 0..measure_count {
                let lead_pad = raw_lead_pads[m_idx];
                let mw = raw_bodies[m_idx] + lead_pad;
                measure_x[m_idx] = running_x;
                measure_w[m_idx] = mw;
                measure_lead_pad[m_idx] = lead_pad;
                measure_beat1_x[m_idx] = running_x + lead_pad;
                measure_page[m_idx] = 0;
                running_x += mw;
            }
            page_right_x.push(running_x);
            total_width = running_x + staff_space * 4.0;
        }

        // Build tempo map
        let mut tempo_segments = Vec::with_capacity(score.tempo_events.len().max(1));
        let mut sec = 0.0f64;
        let mut prev_tick = 0u32;
        let mut prev_bpm = score.tempo_events.first().map(|t| t.bpm).unwrap_or(120.0);
        if score.tempo_events.is_empty() {
            tempo_segments.push(TempoSegment {
                start_tick: 0,
                start_sec: 0.0,
                bpm: 120.0,
            });
        } else {
            for (i, t) in score.tempo_events.iter().enumerate() {
                if i > 0 {
                    let dt = t.tick.saturating_sub(prev_tick) as f64;
                    sec += (dt / score.division.max(1) as f64) * (60.0 / prev_bpm);
                }
                tempo_segments.push(TempoSegment {
                    start_tick: t.tick,
                    start_sec: sec,
                    bpm: t.bpm.max(20.0),
                });
                prev_tick = t.tick;
                prev_bpm = t.bpm.max(20.0);
            }
        }

        // Precompute beam groups and visible accidentals
        let beam_groups = build_beam_groups(score, &measure_time_sigs);
        let visible_accidentals = build_visible_accidentals(score, &measure_key_sigs);

        Self {
            display_mode: config.display_mode,
            measures_per_screen: n_per_screen,
            page_count,
            page_right_x,
            measure_page,
            staff_space,
            header_height,
            footer_height,
            left_margin,
            staff_layouts,
            measure_x,
            measure_w,
            measure_lead_pad,
            measure_beat1_x,
            measure_start_tick,
            measure_duration_tick,
            total_width,
            tempo_segments,
            division: score.division.max(1),
            beam_groups,
            visible_accidentals,
            measure_key_sigs,
            measure_time_sigs,
        }
    }

    pub fn page_measure_range(&self, page: usize) -> (usize, usize) {
        let total = self.measure_x.len();
        if total == 0 {
            return (0, 0);
        }
        if self.display_mode == DisplayMode::Scroll {
            return (0, total);
        }
        let start = (page * self.measures_per_screen).min(total);
        let end = (start + self.measures_per_screen).min(total);
        (start, end)
    }

    pub fn x_for_tick(&self, tick: u32) -> f32 {
        self.x_for_tick_f64(tick as f64)
    }

    /// Notehead X position clamped cleanly inside its measure box in Page mode
    /// so narrow measures (e.g. 10-12 measures/screen on mobile) never overflow barlines.
    pub fn note_x_clamped(&self, m_idx: usize, tick: u32) -> f32 {
        let raw_x = self.x_for_tick(tick);
        if self.display_mode == DisplayMode::Page {
            if let (Some(&mx), Some(&mw)) = (self.measure_x.get(m_idx), self.measure_w.get(m_idx)) {
                let left_guard = (self.staff_space * 0.45).min(mw * 0.14);
                let right_guard = (self.staff_space * 0.55).min(mw * 0.16);
                return raw_x.clamp(mx + left_guard, (mx + mw - right_guard).max(mx + left_guard));
            }
        }
        raw_x
    }

    /// X coordinate inside measure `m_idx` computed from the event's measure-local tick offset
    /// (`event_tick - measure_start`), so cross-staff duration drift never pushes notes to the end
    /// of their measure.
    pub fn x_in_measure(&self, m_idx: usize, event_tick: u32, measure_start: u32, measure_dur: u32) -> f32 {
        let Some(&x0) = self.measure_beat1_x.get(m_idx) else {
            return self.x_for_tick(event_tick);
        };
        let eff_dur = measure_dur
            .max(self.measure_duration_tick.get(m_idx).copied().unwrap_or(1))
            .max(1);
        let rel = event_tick.saturating_sub(measure_start) as f32;
        let local_frac = (rel / eff_dur as f32).clamp(0.0, 1.0);
        let same_page_next = m_idx + 1 < self.measure_beat1_x.len()
            && (self.display_mode == DisplayMode::Scroll
                || self.measure_page[m_idx + 1] == self.measure_page[m_idx]);
        let x1 = if same_page_next {
            self.measure_beat1_x[m_idx + 1]
        } else {
            let guard = (self.staff_space * 0.55).min(self.measure_w[m_idx] * 0.12);
            self.measure_x[m_idx] + self.measure_w[m_idx] - guard
        };
        x0 + local_frac * (x1 - x0)
    }

    /// Measure-local notehead X position clamped cleanly inside its measure box in Page mode.
    pub fn note_x_in_measure(&self, m_idx: usize, event_tick: u32, measure_start: u32, measure_dur: u32) -> f32 {
        let raw_x = self.x_in_measure(m_idx, event_tick, measure_start, measure_dur);
        if self.display_mode == DisplayMode::Page {
            if let (Some(&mx), Some(&mw)) = (self.measure_x.get(m_idx), self.measure_w.get(m_idx)) {
                let left_guard = (self.staff_space * 0.45).min(mw * 0.14);
                let right_guard = (self.staff_space * 0.55).min(mw * 0.16);
                return raw_x.clamp(mx + left_guard, (mx + mw - right_guard).max(mx + left_guard));
            }
        }
        raw_x
    }

    /// Continuous piecewise-linear tick -> X mapping.
    /// - Scroll mode: continuous across all measure boundaries.
    /// - Page mode: continuous across measures on the same page, jumping cleanly to beat 1 on page turn.
    pub fn x_for_tick_f64(&self, tick: f64) -> f32 {
        if self.measure_start_tick.is_empty() {
            return 0.0;
        }
        let key = tick.floor().max(0.0) as u32;
        let idx = match self.measure_start_tick.binary_search(&key) {
            Ok(i) => i,
            Err(0) => 0,
            Err(i) => i - 1,
        };
        let start = self.measure_start_tick[idx];
        let dur = self.measure_duration_tick[idx].max(1);
        let local_frac = ((tick - start as f64) / dur as f64).clamp(0.0, 1.0) as f32;
        let x0 = self.measure_beat1_x[idx];
        let same_page_next = idx + 1 < self.measure_beat1_x.len()
            && (self.display_mode == DisplayMode::Scroll
                || self.measure_page[idx + 1] == self.measure_page[idx]);
        let x1 = if same_page_next {
            self.measure_beat1_x[idx + 1]
        } else {
            let guard = (self.staff_space * 0.55).min(self.measure_w[idx] * 0.12);
            self.measure_x[idx] + self.measure_w[idx] - guard
        };
        x0 + local_frac * (x1 - x0)
    }

    pub fn sec_to_tick_f64(&self, time_sec: f64, tempo_mult: f32) -> f64 {
        let eff_sec = time_sec.max(0.0) * (tempo_mult.clamp(0.25, 3.0) as f64);
        if self.tempo_segments.is_empty() {
            return eff_sec * 2.0 * self.division as f64;
        }
        let mut idx = 0usize;
        for (i, seg) in self.tempo_segments.iter().enumerate() {
            if seg.start_sec <= eff_sec {
                idx = i;
            } else {
                break;
            }
        }
        let seg = &self.tempo_segments[idx];
        let dt_sec = (eff_sec - seg.start_sec).max(0.0);
        let dt_ticks = dt_sec * (seg.bpm / 60.0) * (self.division as f64);
        seg.start_tick as f64 + dt_ticks
    }

    pub fn sec_to_tick(&self, time_sec: f64, tempo_mult: f32) -> u32 {
        self.sec_to_tick_f64(time_sec, tempo_mult).round() as u32
    }

    pub fn tick_to_sec(&self, tick: u32, tempo_mult: f32) -> f64 {
        let mult = tempo_mult.clamp(0.25, 3.0) as f64;
        if self.tempo_segments.is_empty() {
            return ((tick as f64 / self.division as f64) * 0.5) / mult;
        }
        let mut idx = 0usize;
        for (i, seg) in self.tempo_segments.iter().enumerate() {
            if seg.start_tick <= tick {
                idx = i;
            } else {
                break;
            }
        }
        let seg = &self.tempo_segments[idx];
        let dt = tick.saturating_sub(seg.start_tick) as f64;
        let raw_sec = seg.start_sec + (dt / self.division as f64) * (60.0 / seg.bpm);
        raw_sec / mult
    }

    pub fn bpm_at_tick(&self, tick: u32, tempo_mult: f32) -> f64 {
        let mut bpm = self.tempo_segments.first().map(|s| s.bpm).unwrap_or(120.0);
        for seg in &self.tempo_segments {
            if seg.start_tick <= tick {
                bpm = seg.bpm;
            } else {
                break;
            }
        }
        bpm * tempo_mult.clamp(0.25, 3.0) as f64
    }

    pub fn measure_at_tick(&self, tick: u32) -> usize {
        if self.measure_start_tick.is_empty() {
            return 0;
        }
        match self.measure_start_tick.binary_search(&tick) {
            Ok(i) => i,
            Err(0) => 0,
            Err(i) => i - 1,
        }
    }

    pub fn active_clef_at_measure(&self, staff: &crate::model::Staff, measure_idx: usize) -> ClefType {
        let mut clef = staff.initial_clef;
        for m in staff.measures.iter().take(measure_idx) {
            if let Some(&(_, c)) = m.clef_changes.last() {
                clef = c;
            }
        }
        clef
    }

    pub fn key_sig_at_measure(&self, measure_idx: usize) -> i8 {
        self.measure_key_sigs.get(measure_idx).copied().unwrap_or(0)
    }
}

fn build_beam_groups(score: &Score, measure_time_sigs: &[(u32, u32)]) -> Vec<BeamGroup> {
    let mut groups = Vec::new();
    let div = score.division.max(1);

    for (s_idx, staff) in score.staves.iter().enumerate() {
        for (m_idx, measure) in staff.measures.iter().enumerate() {
            let (ts_n, ts_d) = measure_time_sigs.get(m_idx).copied().unwrap_or((4, 4));
            // Beat grouping: compound meters (6/8, 9/8, 12/8) group by dotted quarter
            let beat_ticks = if ts_d == 8 && ts_n % 3 == 0 && ts_n >= 6 {
                div * 3 / 2
            } else if ts_d == 4 {
                div
            } else {
                (div * 4) / ts_d.max(1)
            };

            let mut by_voice: HashMap<u8, Vec<(usize, u32, u8)>> = HashMap::new();
            for (e_idx, ev) in measure.events.iter().enumerate() {
                if let StaffEvent::Chord {
                    tick,
                    duration_type,
                    voice,
                    is_grace,
                    ..
                } = ev
                {
                    if *is_grace {
                        continue;
                    }
                    let bc = duration_type.beam_count();
                    by_voice
                        .entry(*voice)
                        .or_default()
                        .push((e_idx, tick.saturating_sub(measure.start_tick), bc));
                }
            }

            for (voice, list) in by_voice {
                let mut current: Vec<usize> = Vec::new();
                let mut current_beat: Option<u32> = None;

                for (e_idx, rel_tick, bc) in list {
                    let beat = rel_tick / beat_ticks.max(1);
                    if bc > 0 {
                        if current_beat == Some(beat) {
                            current.push(e_idx);
                        } else {
                            if current.len() >= 2 {
                                groups.push(BeamGroup {
                                    staff_index: s_idx,
                                    measure_index: m_idx,
                                    voice,
                                    event_indices: current.clone(),
                                });
                            }
                            current.clear();
                            current.push(e_idx);
                            current_beat = Some(beat);
                        }
                    } else {
                        if current.len() >= 2 {
                            groups.push(BeamGroup {
                                staff_index: s_idx,
                                measure_index: m_idx,
                                voice,
                                event_indices: current.clone(),
                            });
                        }
                        current.clear();
                        current_beat = None;
                    }
                }
                if current.len() >= 2 {
                    groups.push(BeamGroup {
                        staff_index: s_idx,
                        measure_index: m_idx,
                        voice,
                        event_indices: current,
                    });
                }
            }
        }
    }
    groups
}

/// Key signature accidental map for diatonic steps C=0..B=6.
fn key_sig_step_acc(key_sig: i8) -> [i8; 7] {
    // Sharp order: F(3), C(0), G(4), D(1), A(5), E(2), B(6)
    const SHARP_ORDER: [usize; 7] = [3, 0, 4, 1, 5, 2, 6];
    // Flat order: B(6), E(2), A(5), D(1), G(4), C(0), F(3)
    const FLAT_ORDER: [usize; 7] = [6, 2, 5, 1, 4, 0, 3];
    let mut map = [0i8; 7];
    if key_sig > 0 {
        for &step in SHARP_ORDER.iter().take((key_sig as usize).min(7)) {
            map[step] = 1;
        }
    } else if key_sig < 0 {
        for &step in FLAT_ORDER.iter().take(((-key_sig) as usize).min(7)) {
            map[step] = -1;
        }
    }
    map
}

fn build_visible_accidentals(
    score: &Score,
    measure_key_sigs: &[i8],
) -> HashMap<(usize, usize, usize, usize), i8> {
    let mut out = HashMap::new();
    for (s_idx, staff) in score.staves.iter().enumerate() {
        let is_perc = score
            .parts
            .get(staff.part_index)
            .map(|p| p.is_percussion)
            .unwrap_or(false);
        if is_perc {
            continue;
        }
        for (m_idx, measure) in staff.measures.iter().enumerate() {
            let ks = measure_key_sigs.get(m_idx).copied().unwrap_or(0);
            let ks_map = key_sig_step_acc(ks);
            let mut active_state: HashMap<i32, i8> = HashMap::new();

            for (e_idx, ev) in measure.events.iter().enumerate() {
                if let StaffEvent::Chord { notes, .. } = ev {
                    for (n_idx, n) in notes.iter().enumerate() {
                        let step = n.diatonic_pos.rem_euclid(7) as usize;
                        let expected = *active_state.get(&n.diatonic_pos).unwrap_or(&ks_map[step]);
                        if let Some(exp) = n.explicit_accidental {
                            out.insert((s_idx, m_idx, e_idx, n_idx), exp);
                            active_state.insert(n.diatonic_pos, exp);
                        } else if n.accidental_from_tpc != expected {
                            out.insert((s_idx, m_idx, e_idx, n_idx), n.accidental_from_tpc);
                            active_state.insert(n.diatonic_pos, n.accidental_from_tpc);
                        }
                    }
                }
            }
        }
    }
    out
}
