use std::collections::HashMap;

use tiny_skia::{
    Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

use crate::glyphs::{
    draw_active_halo, draw_beam, draw_brace, draw_notehead_cross, draw_notehead_filled,
    draw_notehead_half, draw_notehead_whole, draw_tie_arc, FontId, GlyphCache,
};
use crate::layout::ScoreLayout;
use crate::model::{
    BarlineType, ClefType, DisplayMode, DurationType, RenderConfig, Score, StaffEvent, ThemeId,
};

#[derive(Clone, Copy)]
struct Theme {
    bg: Color,
    header_rule: Color,
    ink: Color,
    muted_ink: Color,
    staff_line: Color,
    barline: Color,
    accent: Color,
    measure_tint: Color,
    playhead_band: Color,
    progress_track: Color,
    margin_bg: Color,
}

impl Theme {
    fn from_id(id: ThemeId) -> Self {
        match id {
            ThemeId::ConcertIvory => Self {
                bg: rgb(250, 247, 240),
                header_rule: rgba(24, 26, 31, 0.12),
                ink: rgb(26, 26, 30),
                muted_ink: rgb(98, 96, 89),
                staff_line: rgba(40, 38, 34, 0.48),
                barline: rgba(32, 30, 27, 0.72),
                accent: rgb(200, 75, 49), // Studio Vermilion
                measure_tint: rgba(200, 75, 49, 0.045),
                playhead_band: rgba(200, 75, 49, 0.11),
                progress_track: rgba(24, 26, 31, 0.11),
                margin_bg: rgb(246, 242, 233),
            },
            ThemeId::StudioCrisp => Self {
                bg: rgb(255, 255, 255),
                header_rule: rgba(15, 23, 42, 0.10),
                ink: rgb(17, 24, 39),
                muted_ink: rgb(100, 116, 139),
                staff_line: rgba(30, 41, 59, 0.42),
                barline: rgba(17, 24, 39, 0.68),
                accent: rgb(13, 110, 110), // Deep Slate Teal
                measure_tint: rgba(13, 110, 110, 0.045),
                playhead_band: rgba(13, 110, 110, 0.11),
                progress_track: rgba(15, 23, 42, 0.10),
                margin_bg: rgb(248, 250, 252),
            },
            ThemeId::MidnightScore => Self {
                bg: rgb(20, 23, 29),
                header_rule: rgba(236, 239, 244, 0.12),
                ink: rgb(236, 239, 244),
                muted_ink: rgb(148, 158, 173),
                staff_line: rgba(216, 222, 233, 0.34),
                barline: rgba(216, 222, 233, 0.54),
                accent: rgb(232, 132, 92), // Warm Coral Amber
                measure_tint: rgba(232, 132, 92, 0.07),
                playhead_band: rgba(232, 132, 92, 0.14),
                progress_track: rgba(255, 255, 255, 0.12),
                margin_bg: rgb(24, 28, 36),
            },
            ThemeId::ClassicSepia => Self {
                bg: rgb(242, 232, 213),
                header_rule: rgba(68, 48, 30, 0.16),
                ink: rgb(54, 38, 24),
                muted_ink: rgb(118, 94, 70),
                staff_line: rgba(72, 52, 34, 0.48),
                barline: rgba(60, 42, 26, 0.72),
                accent: rgb(156, 62, 36), // Burnt Sienna
                measure_tint: rgba(156, 62, 36, 0.055),
                playhead_band: rgba(156, 62, 36, 0.12),
                progress_track: rgba(68, 48, 30, 0.14),
                margin_bg: rgb(236, 224, 202),
            },
        }
    }
}

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a.clamp(0.0, 1.0))
        .unwrap_or(Color::BLACK)
}

fn solid_paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color);
    p.anti_alias = true;
    p
}

pub struct ScoreRenderer {
    pixmap: Pixmap,
    glyphs: GlyphCache,
    cached_page: Option<Pixmap>,
    cached_page_key: Option<(usize, u64)>,
}

impl ScoreRenderer {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.max(16);
        let h = height.max(16);
        Self {
            pixmap: Pixmap::new(w, h).expect("failed to allocate pixmap"),
            glyphs: GlyphCache::new(),
            cached_page: None,
            cached_page_key: None,
        }
    }

    pub fn ensure_size(&mut self, width: u32, height: u32) {
        let w = width.max(16);
        let h = height.max(16);
        if self.pixmap.width() != w || self.pixmap.height() != h {
            self.pixmap = Pixmap::new(w, h).expect("failed to reallocate pixmap");
            self.cached_page = None;
            self.cached_page_key = None;
        }
    }

    pub fn frame_bytes(&self) -> &[u8] {
        self.pixmap.data()
    }

    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    pub fn render_empty(&mut self, config: &RenderConfig) {
        self.ensure_size(config.width, config.height);
        let theme = Theme::from_id(config.theme);
        self.pixmap.fill(theme.bg);
        let w = config.width as f32;
        let h = config.height as f32;
        self.glyphs.draw_text_center(
            &mut self.pixmap,
            FontId::SerifBold,
            "Load a MuseScore (.mscz / .mscx) file to preview",
            w * 0.5,
            h * 0.5,
            (h * 0.036).clamp(16.0, 38.0),
            theme.muted_ink,
        );
    }

    pub fn render_frame(
        &mut self,
        score: &Score,
        layout: &ScoreLayout,
        config: &RenderConfig,
        time_sec: f64,
        scene_version: u64,
    ) {
        self.ensure_size(config.width, config.height);
        if config.display_mode == DisplayMode::Page {
            self.render_page_frame(score, layout, config, time_sec, scene_version);
        } else {
            self.render_scroll_frame(score, layout, config, time_sec);
        }
    }

    fn render_page_frame(
        &mut self,
        score: &Score,
        layout: &ScoreLayout,
        config: &RenderConfig,
        time_sec: f64,
        scene_version: u64,
    ) {
        let w = config.width as f32;
        let h = config.height as f32;
        let theme = Theme::from_id(config.theme);
        let sp = layout.staff_space;

        let total_dur = (score.total_seconds / config.tempo_multiplier.clamp(0.25, 3.0) as f64).max(0.01);
        let clamped_time = time_sec.clamp(0.0, total_dur);
        let current_tick_f = layout.sec_to_tick_f64(clamped_time, config.tempo_multiplier);
        let current_tick = current_tick_f.round() as u32;
        let current_measure = layout.measure_at_tick(current_tick);
        let page_idx = layout.measure_page.get(current_measure).copied().unwrap_or(0);
        let (start_m, end_m) = layout.page_measure_range(page_idx);
        let measure_count = layout.measure_x.len();

        let first_staff_top = layout.staff_layouts.first().map(|s| s.top_y).unwrap_or(h * 0.3);
        let last_staff_bottom = layout
            .staff_layouts
            .last()
            .map(|s| s.top_y + sp * 4.0)
            .unwrap_or(h * 0.7);

        // Rebuild cached static page ONLY when page index or scene_version changes
        let cache_key = (page_idx, scene_version);
        if self.cached_page_key != Some(cache_key) || self.cached_page.is_none() {
            self.pixmap.fill(theme.bg);

            // Header
            self.draw_header(score, layout, config, w, theme);

            // Staff lines spanning left margin right barline through end of this page
            let line_thick = (sp * 0.085).clamp(0.85, 2.0);
            let content_left = layout.left_margin;
            let staff_right = layout.page_right_x.get(page_idx).copied().unwrap_or(w - 20.0);
            for sl in &layout.staff_layouts {
                for l in 0..5 {
                    let y = sl.top_y + l as f32 * sp;
                    draw_hline(&mut self.pixmap, content_left, staff_right, y, line_thick, theme.staff_line);
                }
            }

            // Left margin (braces, part names, active clef & key sig at start_m)
            let clef_line_left = if config.show_part_names {
                (content_left - sp * (4.6 + layout.key_sig_at_measure(start_m).unsigned_abs() as f32 * 1.05))
                    .max(sp * 1.2)
            } else {
                sp * 1.0
            };
            for sl in &layout.staff_layouts {
                for l in 0..5 {
                    let y = sl.top_y + l as f32 * sp;
                    draw_hline(&mut self.pixmap, clef_line_left, content_left, y, line_thick, theme.staff_line);
                }
                draw_vline(&mut self.pixmap, clef_line_left, sl.top_y, sl.top_y + sp * 4.0, (sp * 0.14).clamp(1.2, 2.5), theme.barline);

                let staff = &score.staves[sl.staff_index];
                let active_clef = layout.active_clef_at_measure(staff, start_m);
                let active_ks = layout.key_sig_at_measure(start_m);

                draw_clef(&mut self.pixmap, &mut self.glyphs, active_clef, clef_line_left + sp * 1.65, sl.top_y, sp, theme.ink);
                if !score.parts[sl.part_index].is_percussion && active_ks != 0 {
                    draw_key_signature(
                        &mut self.pixmap,
                        &mut self.glyphs,
                        active_clef,
                        active_ks,
                        clef_line_left + sp * 3.25,
                        sl.top_y,
                        sp,
                        theme.ink,
                    );
                }
            }
            for (i, sl) in layout.staff_layouts.iter().enumerate() {
                if sl.is_first_in_part && sl.part_staff_count >= 2 {
                    if let Some(last) = layout.staff_layouts.iter().skip(i).find(|s| s.part_index == sl.part_index && s.is_last_in_part) {
                        let b_top = sl.top_y;
                        let b_bot = last.top_y + sp * 4.0;
                        draw_brace(&mut self.pixmap, clef_line_left - sp * 0.95, b_top, b_bot, sp * 0.85, theme.ink);
                        if config.show_part_names {
                            let name = &score.parts[sl.part_index].short_name;
                            let ns = (sp * 1.25).clamp(10.0, 22.0);
                            self.glyphs.draw_text_right(
                                &mut self.pixmap,
                                FontId::SerifBold,
                                name,
                                clef_line_left - sp * 1.35,
                                (b_top + b_bot) * 0.5 + ns * 0.35,
                                ns,
                                theme.ink,
                            );
                        }
                    }
                } else if sl.is_first_in_part && config.show_part_names {
                    let name = &score.parts[sl.part_index].short_name;
                    let ns = (sp * 1.25).clamp(10.0, 22.0);
                    self.glyphs.draw_text_right(
                        &mut self.pixmap,
                        FontId::SerifBold,
                        name,
                        clef_line_left - sp * 0.65,
                        sl.top_y + sp * 2.0 + ns * 0.35,
                        ns,
                        theme.ink,
                    );
                }
            }

            // Track beamed events
            let mut beamed_events: HashMap<(usize, usize, usize), usize> = HashMap::new();
            for (bg_idx, bg) in layout.beam_groups.iter().enumerate() {
                if bg.measure_index >= start_m && bg.measure_index < end_m {
                    for &e_idx in &bg.event_indices {
                        beamed_events.insert((bg.staff_index, bg.measure_index, e_idx), bg_idx);
                    }
                }
            }
            let mut beam_stems: HashMap<usize, Vec<(f32, f32, f32, bool, u8, Color, f32)>> = HashMap::new();

            // Render static measures on this page (camera_x = 0.0, no active highlights baked into cache)
            for m_idx in start_m..end_m {
                let screen_x = layout.measure_x[m_idx];
                let mw = layout.measure_w[m_idx];
                let ref_m = score.staves.first().and_then(|s| s.measures.get(m_idx));
                let has_start_repeat = ref_m.map(|m| m.has_start_repeat).unwrap_or(false);
                let barline_type = ref_m.map(|m| m.barline_type).unwrap_or(BarlineType::Normal);

                if has_start_repeat || (m_idx == start_m && config.show_clef_divider) {
                    draw_barline(
                        &mut self.pixmap,
                        screen_x,
                        first_staff_top,
                        last_staff_bottom,
                        sp,
                        if has_start_repeat { BarlineType::RepeatStart } else { BarlineType::Normal },
                        theme.barline,
                    );
                }
                draw_barline(
                    &mut self.pixmap,
                    screen_x + mw,
                    first_staff_top,
                    last_staff_bottom,
                    sp,
                    if barline_type == BarlineType::RepeatStart { BarlineType::Normal } else { barline_type },
                    theme.barline,
                );

                if config.show_measure_numbers && m_idx > 0 {
                    let mnum = format!("{}", m_idx + 1);
                    let num_size = (sp * 1.15).clamp(10.0, 22.0);
                    self.glyphs.draw_text(
                        &mut self.pixmap,
                        FontId::Sans,
                        &mnum,
                        screen_x + sp * 0.25,
                        first_staff_top - sp * 1.25,
                        num_size,
                        theme.muted_ink,
                    );
                }

                for sl in &layout.staff_layouts {
                    let staff = &score.staves[sl.staff_index];
                    let Some(measure) = staff.measures.get(m_idx) else {
                        continue;
                    };
                    let mut active_clef = layout.active_clef_at_measure(staff, m_idx);

                    if m_idx == 0 || measure.time_sig.is_some() {
                        let (ts_n, ts_d) = measure
                            .time_sig
                            .unwrap_or_else(|| layout.measure_time_sigs.get(m_idx).copied().unwrap_or((4, 4)));
                        let ts_x = screen_x + (sp * 1.55).min(layout.measure_lead_pad[m_idx] * 0.52);
                        draw_time_signature(&mut self.pixmap, &mut self.glyphs, ts_n, ts_d, ts_x, sl.top_y, sp, theme.ink);
                    }
                    if m_idx > start_m {
                        if let Some(ks) = measure.key_sig {
                            draw_key_signature(&mut self.pixmap, &mut self.glyphs, active_clef, ks, screen_x + sp * 0.75, sl.top_y, sp, theme.ink);
                        }
                    }
                    for &(ctick, new_clef) in &measure.clef_changes {
                        let cx = (layout.note_x_in_measure(m_idx, ctick, measure.start_tick, measure.duration_ticks) - sp * 1.4).max(screen_x + sp * 0.8);
                        draw_clef(&mut self.pixmap, &mut self.glyphs, new_clef, cx, sl.top_y, sp * 0.82, theme.ink);
                        active_clef = new_clef;
                    }
                    if config.show_dynamics {
                        for &(dtick, ref label, _) in &measure.dynamics {
                            let dx = layout.note_x_in_measure(m_idx, dtick, measure.start_tick, measure.duration_ticks);
                            draw_dynamic(&mut self.pixmap, &mut self.glyphs, label, dx, sl.top_y + sp * 5.75, sp, theme.ink);
                        }
                    }

                    let mid_diatonic = active_clef.middle_line_diatonic();
                    let is_perc = score.parts[sl.part_index].is_percussion;

                    for (e_idx, ev) in measure.events.iter().enumerate() {
                        match ev {
                            StaffEvent::Rest {
                                tick,
                                duration_type,
                                dots,
                                is_measure_rest,
                                ..
                            } => {
                                let rx = if *is_measure_rest {
                                    screen_x + mw * 0.5
                                } else {
                                    layout.note_x_in_measure(m_idx, *tick, measure.start_tick, measure.duration_ticks)
                                };
                                draw_rest(&mut self.pixmap, &mut self.glyphs, *duration_type, rx, sl.top_y, sp, theme.muted_ink);
                                if *dots > 0 && !*is_measure_rest {
                                    for d in 0..*dots {
                                        draw_dot(&mut self.pixmap, rx + sp * (0.95 + d as f32 * 0.48), sl.top_y + sp * 1.5, sp * 0.21, theme.muted_ink);
                                    }
                                }
                            }
                            StaffEvent::Chord {
                                tick,
                                duration_type,
                                dots,
                                notes,
                                stem_dir,
                                is_grace,
                                ..
                            } => {
                                let ex = layout.note_x_in_measure(m_idx, *tick, measure.start_tick, measure.duration_ticks);
                                let g_scale = if *is_grace { 0.72 } else { 1.0 };
                                let n_sp = sp * g_scale;
                                let ys: Vec<f32> = notes
                                    .iter()
                                    .map(|n| sl.top_y + sp * 2.0 - (n.diatonic_pos - mid_diatonic) as f32 * (sp * 0.5))
                                    .collect();
                                let min_y = ys.iter().copied().fold(f32::INFINITY, f32::min);
                                let max_y = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);

                                let avg_diatonic = notes.iter().map(|n| n.diatonic_pos).sum::<i32>() as f32 / notes.len() as f32;
                                let stem_up = match *stem_dir {
                                    1 => true,
                                    -1 => false,
                                    _ => is_perc || avg_diatonic < mid_diatonic as f32,
                                };

                                let mut x_offsets = vec![0.0f32; notes.len()];
                                for i in 1..notes.len() {
                                    if (notes[i].diatonic_pos - notes[i - 1].diatonic_pos).abs() == 1 && x_offsets[i - 1] == 0.0 {
                                        x_offsets[i] = if stem_up { n_sp * 1.12 } else { -n_sp * 1.12 };
                                    }
                                }

                                for (i, _) in notes.iter().enumerate() {
                                    draw_ledger_lines(&mut self.pixmap, ex + x_offsets[i], ys[i], sl.top_y, sp, n_sp, theme.staff_line);
                                }

                                let mut acc_col = 0usize;
                                for (i, n) in notes.iter().enumerate() {
                                    let nx = ex + x_offsets[i];
                                    let ny = ys[i];
                                    if n.is_percussion_cross {
                                        draw_notehead_cross(&mut self.pixmap, nx, ny, n_sp, theme.ink);
                                    } else {
                                        match duration_type {
                                            DurationType::Long | DurationType::Breve | DurationType::Whole => {
                                                draw_notehead_whole(&mut self.pixmap, nx, ny, n_sp, theme.ink);
                                            }
                                            DurationType::Half => {
                                                draw_notehead_half(&mut self.pixmap, nx, ny, n_sp, theme.ink);
                                            }
                                            _ => {
                                                draw_notehead_filled(&mut self.pixmap, nx, ny, n_sp, theme.ink);
                                            }
                                        }
                                    }
                                    if let Some(&acc) = layout.visible_accidentals.get(&(sl.staff_index, m_idx, e_idx, i)) {
                                        let ax = ex - n_sp * (1.42 + acc_col as f32 * 0.95);
                                        draw_accidental(&mut self.pixmap, &mut self.glyphs, acc, ax, ny, n_sp * 0.95, theme.ink);
                                        acc_col += 1;
                                    }
                                    if *dots > 0 {
                                        let on_line = (n.diatonic_pos - mid_diatonic).rem_euclid(2) == 0;
                                        let dy = if on_line { -sp * 0.42 } else { 0.0 };
                                        for d in 0..*dots {
                                            draw_dot(&mut self.pixmap, ex + x_offsets[i].max(0.0) + n_sp * (1.05 + d as f32 * 0.50), ny + dy, n_sp * 0.20, theme.ink);
                                        }
                                    }
                                }

                                if duration_type.has_stem() && !ys.is_empty() {
                                    let stem_x = if stem_up { ex + n_sp * 0.56 } else { ex - n_sp * 0.56 };
                                    let stem_w = (n_sp * 0.125).clamp(1.0, 2.4);
                                    if let Some(&bg_idx) = beamed_events.get(&(sl.staff_index, m_idx, e_idx)) {
                                        let base_y = if stem_up { max_y } else { min_y };
                                        let tip_base = if stem_up { min_y } else { max_y };
                                        beam_stems.entry(bg_idx).or_default().push((ex, stem_x, tip_base, stem_up, duration_type.beam_count(), theme.ink, base_y));
                                    } else {
                                        let (y_start, y_end) = if stem_up {
                                            (max_y - n_sp * 0.1, (min_y - n_sp * 3.4).min(sl.top_y + sp * 2.0))
                                        } else {
                                            (min_y + n_sp * 0.1, (max_y + n_sp * 3.4).max(sl.top_y + sp * 2.0))
                                        };
                                        draw_vline(&mut self.pixmap, stem_x, y_start, y_end, stem_w, theme.ink);
                                        let flags = duration_type.beam_count();
                                        if flags > 0 {
                                            draw_flags(&mut self.pixmap, &mut self.glyphs, stem_x, y_end, n_sp, stem_up, flags, theme.ink);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Beams on this page
            draw_beam_groups(&mut self.pixmap, &mut self.glyphs, layout, &beam_stems, sp, h, theme.ink);

            // Ties on this page
            for tie in &score.ties {
                let m1 = layout.measure_at_tick(tie.start_tick);
                let m2 = layout.measure_at_tick(tie.end_tick);
                if m2 < start_m || m1 >= end_m {
                    continue;
                }
                let Some(sl) = layout.staff_layouts.iter().find(|s| s.staff_index == tie.staff_index) else {
                    continue;
                };
                let x1 = if m1 < start_m {
                    content_left + sp * 0.3
                } else {
                    layout.note_x_clamped(m1, tie.start_tick) + sp * 0.4
                };
                let x2 = if m2 >= end_m {
                    staff_right - sp * 0.3
                } else {
                    layout.note_x_clamped(m2, tie.end_tick) - sp * 0.4
                };
                if x2 > x1 + 2.0 {
                    let staff = &score.staves[sl.staff_index];
                    let mid_d = layout.active_clef_at_measure(staff, m1.max(start_m)).middle_line_diatonic();
                    let y = sl.top_y + sp * 2.0 - (tie.diatonic_pos - mid_d) as f32 * (sp * 0.5);
                    let curve_up = tie.diatonic_pos >= mid_d;
                    let tie_y = y + if curve_up { -sp * 0.52 } else { sp * 0.52 };
                    draw_tie_arc(&mut self.pixmap, x1, x2, tie_y, sp, curve_up, theme.ink);
                }
            }

            self.cached_page = Some(self.pixmap.clone());
            self.cached_page_key = Some(cache_key);
        } else if let Some(cached) = &self.cached_page {
            // Fast path: memcpy cached static page
            self.pixmap.data_mut().copy_from_slice(cached.data());
        }

        // Dynamic per-frame overlay (~0.5ms): active measure tint, moving playhead, active note highlights, footer
        if let (Some(&mx), Some(&mw)) = (layout.measure_x.get(current_measure), layout.measure_w.get(current_measure)) {
            if let Some(r) = Rect::from_xywh(
                mx,
                first_staff_top - sp * 1.4,
                mw,
                (last_staff_bottom - first_staff_top) + sp * 2.8,
            ) {
                self.pixmap.fill_rect(r, &solid_paint(theme.measure_tint), Transform::identity(), None);
            }
        }

        // Moving playhead cursor
        let playhead_x = layout.x_for_tick_f64(current_tick_f);
        let band_w = (sp * 1.35).clamp(8.0, 22.0);
        if let Some(r) = Rect::from_xywh(
            playhead_x - band_w * 0.5,
            first_staff_top - sp * 1.7,
            band_w,
            (last_staff_bottom - first_staff_top) + sp * 3.4,
        ) {
            self.pixmap.fill_rect(r, &solid_paint(theme.playhead_band), Transform::identity(), None);
        }
        draw_vline(
            &mut self.pixmap,
            playhead_x,
            first_staff_top - sp * 1.9,
            last_staff_bottom + sp * 1.9,
            (sp * 0.16).clamp(1.75, 3.2),
            theme.accent,
        );
        let dm = sp * 0.36;
        let my = first_staff_top - sp * 1.9;
        let mut pb = PathBuilder::new();
        pb.move_to(playhead_x, my - dm);
        pb.line_to(playhead_x + dm, my);
        pb.line_to(playhead_x, my + dm);
        pb.line_to(playhead_x - dm, my);
        pb.close();
        if let Some(p) = pb.finish() {
            self.pixmap.fill_path(&p, &solid_paint(theme.accent), FillRule::Winding, Transform::identity(), None);
        }

        // Active note highlights drawn ONLY for currently sounding notes on this page
        if config.show_active_highlight {
            let eff_sec = clamped_time * config.tempo_multiplier.clamp(0.25, 3.0) as f64;
            for sn in &score.sound_notes {
                if sn.start_sec > eff_sec || eff_sec >= sn.end_sec {
                    continue;
                }
                let Some(sl) = layout.staff_layouts.iter().find(|s| s.staff_index == sn.staff_index) else {
                    continue;
                };
                let staff = &score.staves[sl.staff_index];
                for m_idx in start_m..end_m {
                    let Some(measure) = staff.measures.get(m_idx) else {
                        continue;
                    };
                    if measure.start_tick + measure.duration_ticks <= sn.start_tick || measure.start_tick >= sn.end_tick {
                        continue;
                    }
                    let mid_d = layout.active_clef_at_measure(staff, m_idx).middle_line_diatonic();
                    let is_perc = score.parts[sl.part_index].is_percussion;
                    for ev in &measure.events {
                        if let StaffEvent::Chord { tick, duration_type, notes, stem_dir, is_grace, .. } = ev {
                            if *tick < sn.start_tick || *tick >= sn.end_tick {
                                continue;
                            }
                            let g_scale = if *is_grace { 0.72 } else { 1.0 };
                            let n_sp = sp * g_scale;
                            let ex = layout.note_x_in_measure(m_idx, *tick, measure.start_tick, measure.duration_ticks);
                            let avg_diatonic = notes.iter().map(|n| n.diatonic_pos).sum::<i32>() as f32 / notes.len() as f32;
                            let stem_up = match *stem_dir {
                                1 => true,
                                -1 => false,
                                _ => is_perc || avg_diatonic < mid_d as f32,
                            };
                            let mut x_offsets = vec![0.0f32; notes.len()];
                            for i in 1..notes.len() {
                                if (notes[i].diatonic_pos - notes[i - 1].diatonic_pos).abs() == 1 && x_offsets[i - 1] == 0.0 {
                                    x_offsets[i] = if stem_up { n_sp * 1.12 } else { -n_sp * 1.12 };
                                }
                            }
                            for (i, n) in notes.iter().enumerate() {
                                if n.midi_pitch == sn.midi_pitch {
                                    let nx = ex + x_offsets[i];
                                    let ny = sl.top_y + sp * 2.0 - (n.diatonic_pos - mid_d) as f32 * (sp * 0.5);
                                    draw_active_halo(&mut self.pixmap, nx, ny, n_sp, theme.accent);
                                    if n.is_percussion_cross {
                                        draw_notehead_cross(&mut self.pixmap, nx, ny, n_sp, theme.accent);
                                    } else {
                                        match duration_type {
                                            DurationType::Long | DurationType::Breve | DurationType::Whole => {
                                                draw_notehead_whole(&mut self.pixmap, nx, ny, n_sp, theme.accent);
                                            }
                                            DurationType::Half => {
                                                draw_notehead_half(&mut self.pixmap, nx, ny, n_sp, theme.accent);
                                            }
                                            _ => {
                                                draw_notehead_filled(&mut self.pixmap, nx, ny, n_sp, theme.accent);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Dynamic Footer
        self.draw_footer(layout, config, w, h, clamped_time, total_dur, current_tick, current_measure, measure_count, theme);
    }

    fn render_scroll_frame(
        &mut self,
        score: &Score,
        layout: &ScoreLayout,
        config: &RenderConfig,
        time_sec: f64,
    ) {
        let w = config.width as f32;
        let h = config.height as f32;
        let theme = Theme::from_id(config.theme);
        let sp = layout.staff_space;

        // INVARIANT: Fill entire Pixmap with opaque background so premultiplied RGBA == straight RGBA.
        self.pixmap.fill(theme.bg);

        let total_dur = (score.total_seconds / config.tempo_multiplier.clamp(0.25, 3.0) as f64).max(0.01);
        let clamped_time = time_sec.clamp(0.0, total_dur);
        let current_tick_f = layout.sec_to_tick_f64(clamped_time, config.tempo_multiplier);
        let current_tick = current_tick_f.round() as u32;
        let current_measure = layout.measure_at_tick(current_tick);

        let content_left = layout.left_margin;
        let playhead_ratio = config.playhead_ratio.clamp(0.14, 0.55);
        let playhead_x = content_left + (w - content_left) * playhead_ratio;
        let camera_x = layout.x_for_tick_f64(current_tick_f) - playhead_x;

        // Collect active sounding notes (staff_index, midi_pitch, start_tick, end_tick)
        let eff_sec = clamped_time * config.tempo_multiplier.clamp(0.25, 3.0) as f64;
        let mut active_sound_notes: Vec<(usize, u8, u32, u32)> = Vec::new();
        if config.show_active_highlight {
            for sn in &score.sound_notes {
                if sn.start_sec <= eff_sec && eff_sec < sn.end_sec {
                    active_sound_notes.push((sn.staff_index, sn.midi_pitch, sn.start_tick, sn.end_tick));
                }
            }
        }
        let is_note_active = |staff_idx: usize, pitch: u8, ev_tick: u32| -> bool {
            active_sound_notes
                .iter()
                .any(|&(s, p, st, et)| s == staff_idx && p == pitch && ev_tick >= st && ev_tick < et)
        };

        let first_staff_top = layout.staff_layouts.first().map(|s| s.top_y).unwrap_or(h * 0.3);
        let last_staff_bottom = layout
            .staff_layouts
            .last()
            .map(|s| s.top_y + sp * 4.0)
            .unwrap_or(h * 0.7);

        // 1. Active measure subtle highlight band behind staves
        if let (Some(&mx), Some(&mw)) = (
            layout.measure_x.get(current_measure),
            layout.measure_w.get(current_measure),
        ) {
            let sx = mx - camera_x;
            let x0 = sx.max(content_left);
            let x1 = (sx + mw).min(w);
            if x1 > x0 {
                if let Some(r) = Rect::from_xywh(
                    x0,
                    first_staff_top - sp * 1.4,
                    x1 - x0,
                    (last_staff_bottom - first_staff_top) + sp * 2.8,
                ) {
                    self.pixmap
                        .fill_rect(r, &solid_paint(theme.measure_tint), Transform::identity(), None);
                }
            }
        }

        // 2. Continuous 5-line staves
        let line_thick = (sp * 0.085).clamp(0.85, 2.0);
        for sl in &layout.staff_layouts {
            for l in 0..5 {
                let y = sl.top_y + l as f32 * sp;
                draw_hline(&mut self.pixmap, content_left, w, y, line_thick, theme.staff_line);
            }
        }

        // 3. Determine visible measures range
        let measure_count = layout.measure_x.len();
        let vis_left = camera_x + content_left - sp * 8.0;
        let vis_right = camera_x + w + sp * 8.0;

        // Track beamed event indices so we draw beams instead of individual flags
        let mut beamed_events: HashMap<(usize, usize, usize), usize> = HashMap::new();
        for (bg_idx, bg) in layout.beam_groups.iter().enumerate() {
            for &e_idx in &bg.event_indices {
                beamed_events.insert((bg.staff_index, bg.measure_index, e_idx), bg_idx);
            }
        }

        // Collect stem geometry per beam group: (event_x, stem_x, note_y_extreme, stem_up, beam_count, color, staff_top)
        let mut beam_stems: HashMap<usize, Vec<(f32, f32, f32, bool, u8, Color, f32)>> = HashMap::new();

        // 4. Draw measures (barlines, measure numbers, time/key/clef changes, events)
        for m_idx in 0..measure_count {
            let mx = layout.measure_x[m_idx];
            let mw = layout.measure_w[m_idx];
            if mx + mw < vis_left || mx > vis_right {
                continue;
            }
            let screen_x = mx - camera_x;

            // Left/start barline for first measure or repeat start
            let start_bar_x = screen_x;
            let ref_m = score.staves.first().and_then(|s| s.measures.get(m_idx));
            let has_start_repeat = ref_m.map(|m| m.has_start_repeat).unwrap_or(false);
            let barline_type = ref_m.map(|m| m.barline_type).unwrap_or(BarlineType::Normal);

            if has_start_repeat || (m_idx == 0 && config.show_clef_divider) {
                draw_barline(
                    &mut self.pixmap,
                    start_bar_x,
                    first_staff_top,
                    last_staff_bottom,
                    sp,
                    if has_start_repeat { BarlineType::RepeatStart } else { BarlineType::Normal },
                    theme.barline,
                );
            }

            // End barline of measure
            draw_barline(
                &mut self.pixmap,
                screen_x + mw,
                first_staff_top,
                last_staff_bottom,
                sp,
                if barline_type == BarlineType::RepeatStart {
                    BarlineType::Normal
                } else {
                    barline_type
                },
                theme.barline,
            );

            // Measure number above top staff
            if config.show_measure_numbers && m_idx > 0 {
                let mnum = format!("{}", m_idx + 1);
                let num_size = (sp * 1.15).clamp(10.0, 22.0);
                self.glyphs.draw_text(
                    &mut self.pixmap,
                    FontId::Sans,
                    &mnum,
                    screen_x + sp * 0.25,
                    first_staff_top - sp * 1.25,
                    num_size,
                    if m_idx == current_measure {
                        theme.accent
                    } else {
                        theme.muted_ink
                    },
                );
            }

            // Per-staff contents in this measure
            for sl in &layout.staff_layouts {
                let staff = &score.staves[sl.staff_index];
                let Some(measure) = staff.measures.get(m_idx) else {
                    continue;
                };
                let mut active_clef = layout.active_clef_at_measure(staff, m_idx);

                // Mid-score time signature (measure 0 or change)
                if m_idx == 0 || measure.time_sig.is_some() {
                    let (ts_n, ts_d) = measure
                        .time_sig
                        .unwrap_or_else(|| layout.measure_time_sigs.get(m_idx).copied().unwrap_or((4, 4)));
                    draw_time_signature(
                        &mut self.pixmap,
                        &mut self.glyphs,
                        ts_n,
                        ts_d,
                        screen_x + sp * 1.55,
                        sl.top_y,
                        sp,
                        theme.ink,
                    );
                }

                // Mid-score key signature change (measure 0 is shown in sticky left margin)
                if m_idx > 0 {
                    if let Some(ks) = measure.key_sig {
                        draw_key_signature(
                            &mut self.pixmap,
                            &mut self.glyphs,
                            active_clef,
                            ks,
                            screen_x + sp * 0.85,
                            sl.top_y,
                            sp,
                            theme.ink,
                        );
                    }
                }

                // Mid-measure clef changes
                for &(ctick, new_clef) in &measure.clef_changes {
                    let cx = layout.x_in_measure(m_idx, ctick, measure.start_tick, measure.duration_ticks) - camera_x - sp * 1.6;
                    draw_clef(&mut self.pixmap, &mut self.glyphs, new_clef, cx, sl.top_y, sp * 0.82, theme.ink);
                    active_clef = new_clef;
                }

                // Dynamics below staff
                if config.show_dynamics {
                    for &(dtick, ref label, _) in &measure.dynamics {
                        let dx = layout.x_in_measure(m_idx, dtick, measure.start_tick, measure.duration_ticks) - camera_x;
                        draw_dynamic(&mut self.pixmap, &mut self.glyphs, label, dx, sl.top_y + sp * 5.75, sp, theme.ink);
                    }
                }

                let mid_diatonic = active_clef.middle_line_diatonic();
                let is_perc = score.parts[sl.part_index].is_percussion;

                // Draw events (rests and chords)
                for (e_idx, ev) in measure.events.iter().enumerate() {
                    match ev {
                        StaffEvent::Rest {
                            tick,
                            duration_ticks,
                            duration_type,
                            dots,
                            is_measure_rest,
                            ..
                        } => {
                            let rx = if *is_measure_rest {
                                screen_x + mw * 0.5
                            } else {
                                layout.x_in_measure(m_idx, *tick, measure.start_tick, measure.duration_ticks) - camera_x
                            };
                            let _ = duration_ticks;
                            let r_color = theme.muted_ink;
                            draw_rest(&mut self.pixmap, &mut self.glyphs, *duration_type, rx, sl.top_y, sp, r_color);
                            if *dots > 0 && !*is_measure_rest {
                                for d in 0..*dots {
                                    let dot_x = rx + sp * (0.95 + d as f32 * 0.48);
                                    draw_dot(&mut self.pixmap, dot_x, sl.top_y + sp * 1.5, sp * 0.21, r_color);
                                }
                            }
                        }
                        StaffEvent::Chord {
                            tick,
                            duration_type,
                            dots,
                            notes,
                            stem_dir,
                            is_grace,
                            ..
                        } => {
                            let ex = layout.x_in_measure(m_idx, *tick, measure.start_tick, measure.duration_ticks) - camera_x;
                            let g_scale = if *is_grace { 0.72 } else { 1.0 };
                            let n_sp = sp * g_scale;

                            // Compute Y for each note relative to staff middle line
                            let ys: Vec<f32> = notes
                                .iter()
                                .map(|n| sl.top_y + sp * 2.0 - (n.diatonic_pos - mid_diatonic) as f32 * (sp * 0.5))
                                .collect();
                            let min_y = ys.iter().copied().fold(f32::INFINITY, f32::min);
                            let max_y = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);

                            let any_active = notes
                                .iter()
                                .any(|n| is_note_active(sl.staff_index, n.midi_pitch, *tick));

                            let chord_color = if any_active { theme.accent } else { theme.ink };

                            // Determine stem direction
                            let avg_diatonic = notes.iter().map(|n| n.diatonic_pos).sum::<i32>() as f32 / notes.len() as f32;
                            let stem_up = match *stem_dir {
                                1 => true,
                                -1 => false,
                                _ => {
                                    if is_perc {
                                        true
                                    } else {
                                        avg_diatonic < mid_diatonic as f32
                                    }
                                }
                            };

                            // Offset adjacent seconds cleanly so noteheads don't collide
                            let mut x_offsets = vec![0.0f32; notes.len()];
                            for i in 1..notes.len() {
                                if (notes[i].diatonic_pos - notes[i - 1].diatonic_pos).abs() == 1
                                    && x_offsets[i - 1] == 0.0
                                {
                                    x_offsets[i] = if stem_up { n_sp * 1.12 } else { -n_sp * 1.12 };
                                }
                            }

                            // Draw ledger lines
                            for (i, n) in notes.iter().enumerate() {
                                let ny = ys[i];
                                let nx = ex + x_offsets[i];
                                draw_ledger_lines(&mut self.pixmap, nx, ny, sl.top_y, sp, n_sp, theme.staff_line);
                                let _ = n;
                            }

                            // Draw noteheads & active halo & accidentals & dots
                            let mut acc_col = 0usize;
                            for (i, n) in notes.iter().enumerate() {
                                let nx = ex + x_offsets[i];
                                let ny = ys[i];
                                let note_active = is_note_active(sl.staff_index, n.midi_pitch, *tick);
                                let head_color = if note_active { theme.accent } else { theme.ink };

                                if note_active {
                                    draw_active_halo(&mut self.pixmap, nx, ny, n_sp, theme.accent);
                                }

                                if n.is_percussion_cross {
                                    draw_notehead_cross(&mut self.pixmap, nx, ny, n_sp, head_color);
                                } else {
                                    match duration_type {
                                        DurationType::Long | DurationType::Breve | DurationType::Whole => {
                                            draw_notehead_whole(&mut self.pixmap, nx, ny, n_sp, head_color);
                                        }
                                        DurationType::Half => {
                                            draw_notehead_half(&mut self.pixmap, nx, ny, n_sp, head_color);
                                        }
                                        _ => {
                                            draw_notehead_filled(&mut self.pixmap, nx, ny, n_sp, head_color);
                                        }
                                    }
                                }

                                // Visible accidental
                                if let Some(&acc) = layout.visible_accidentals.get(&(sl.staff_index, m_idx, e_idx, i)) {
                                    let ax = ex - n_sp * (1.42 + acc_col as f32 * 0.95);
                                    draw_accidental(&mut self.pixmap, &mut self.glyphs, acc, ax, ny, n_sp * 0.95, head_color);
                                    acc_col += 1;
                                }

                                // Augmentation dots (shift slightly off staff lines)
                                if *dots > 0 {
                                    let on_line = (n.diatonic_pos - mid_diatonic).rem_euclid(2) == 0;
                                    let dy = if on_line { -sp * 0.42 } else { 0.0 };
                                    for d in 0..*dots {
                                        let dot_x = ex + x_offsets[i].max(0.0) + n_sp * (1.05 + d as f32 * 0.50);
                                        draw_dot(&mut self.pixmap, dot_x, ny + dy, n_sp * 0.20, head_color);
                                    }
                                }
                            }

                            // Draw stem (if not whole/breve)
                            if duration_type.has_stem() && !ys.is_empty() {
                                let stem_x = if stem_up {
                                    ex + n_sp * 0.56
                                } else {
                                    ex - n_sp * 0.56
                                };
                                let stem_w = (n_sp * 0.125).clamp(1.0, 2.4);

                                if let Some(&bg_idx) = beamed_events.get(&(sl.staff_index, m_idx, e_idx)) {
                                    let base_y = if stem_up { max_y } else { min_y };
                                    let tip_base = if stem_up { min_y } else { max_y };
                                    beam_stems.entry(bg_idx).or_default().push((
                                        ex,
                                        stem_x,
                                        tip_base,
                                        stem_up,
                                        duration_type.beam_count(),
                                        chord_color,
                                        base_y,
                                    ));
                                } else {
                                    let (y_start, y_end) = if stem_up {
                                        (max_y - n_sp * 0.1, (min_y - n_sp * 3.4).min(sl.top_y + sp * 2.0))
                                    } else {
                                        (min_y + n_sp * 0.1, (max_y + n_sp * 3.4).max(sl.top_y + sp * 2.0))
                                    };
                                    draw_vline(&mut self.pixmap, stem_x, y_start, y_end, stem_w, chord_color);
                                    let flags = duration_type.beam_count();
                                    if flags > 0 {
                                        draw_flags(&mut self.pixmap, &mut self.glyphs, stem_x, y_end, n_sp, stem_up, flags, chord_color);
                                    }
                                }
                            }
                            let _ = ys.first();
                        }
                    }
                }
            }
        }

        // 5. Render beams and beamed stems
        for (&bg_idx, stems) in &beam_stems {
            if stems.len() < 2 {
                // Draw single fallback stem if clipped
                for &(_, stem_x, tip_base, stem_up, bc, color, base_y) in stems {
                    let y_end = if stem_up { tip_base - sp * 3.3 } else { tip_base + sp * 3.3 };
                    draw_vline(&mut self.pixmap, stem_x, base_y, y_end, (sp * 0.125).clamp(1.0, 2.4), color);
                    if bc > 0 {
                        draw_flags(&mut self.pixmap, &mut self.glyphs, stem_x, y_end, sp, stem_up, bc, color);
                    }
                }
                continue;
            }
            let bg = &layout.beam_groups[bg_idx];
            let sl = layout.staff_layouts.iter().find(|s| s.staff_index == bg.staff_index);
            let staff_mid_y = sl.map(|s| s.top_y + sp * 2.0).unwrap_or(h * 0.5);

            // Unified stem direction for the whole beam group
            let avg_tip: f32 = stems.iter().map(|s| s.2).sum::<f32>() / stems.len() as f32;
            let stem_up = avg_tip > staff_mid_y;
            let dir = if stem_up { -1.0f32 } else { 1.0f32 };

            let first = stems.first().unwrap();
            let last = stems.last().unwrap();
            let x1 = first.0 + if stem_up { sp * 0.56 } else { -sp * 0.56 };
            let x2 = last.0 + if stem_up { sp * 0.56 } else { -sp * 0.56 };
            let raw_slope = if (x2 - x1).abs() > 1.0 {
                ((last.2 - first.2) / (x2 - x1)).clamp(-0.22, 0.22)
            } else {
                0.0
            };

            let y1_base = first.2 + dir * sp * 3.3;
            let beam_y_at = |x: f32| y1_base + raw_slope * (x - x1);

            // Ensure every stem has at least 2.4 * sp clearance
            let mut shift = 0.0f32;
            for &(ex, _, tip_base, _, _, _, _) in stems {
                let sx = ex + if stem_up { sp * 0.56 } else { -sp * 0.56 };
                let by = beam_y_at(sx);
                let clearance = (by - tip_base) * dir;
                if clearance < sp * 2.55 {
                    shift = shift.max(sp * 2.55 - clearance);
                }
            }
            let beam_y = |x: f32| beam_y_at(x) + dir * shift;

            let stem_w = (sp * 0.125).clamp(1.0, 2.4);
            let beam_thick = (sp * 0.44).clamp(3.0, 8.5);
            let beam_gap = (sp * 0.66).clamp(4.5, 13.0);

            for &(ex, _, _, _, _, color, base_y) in stems {
                let sx = ex + if stem_up { sp * 0.56 } else { -sp * 0.56 };
                draw_vline(&mut self.pixmap, sx, base_y, beam_y(sx), stem_w, color);
            }

            // Primary beam
            let any_active_beam = stems.iter().any(|s| s.5 == theme.accent);
            let beam_color = if any_active_beam { theme.accent } else { theme.ink };
            draw_beam(&mut self.pixmap, x1, beam_y(x1), x2, beam_y(x2), beam_thick, stem_up, beam_color);

            // Secondary / tertiary beams (16th, 32nd)
            for level in 2..=3u8 {
                let offset = (level - 1) as f32 * beam_gap * (-dir);
                let mut i = 0;
                while i < stems.len() {
                    if stems[i].4 >= level {
                        let start = i;
                        while i + 1 < stems.len() && stems[i + 1].4 >= level {
                            i += 1;
                        }
                        let sx_a = stems[start].0 + if stem_up { sp * 0.56 } else { -sp * 0.56 };
                        let sx_b = stems[i].0 + if stem_up { sp * 0.56 } else { -sp * 0.56 };
                        if start == i {
                            // Short hook beam
                            let hook_len = sp * 1.15;
                            let (hx1, hx2) = if i == stems.len() - 1 {
                                (sx_a - hook_len, sx_a)
                            } else {
                                (sx_a, sx_a + hook_len)
                            };
                            draw_beam(
                                &mut self.pixmap,
                                hx1,
                                beam_y(hx1) + offset,
                                hx2,
                                beam_y(hx2) + offset,
                                beam_thick * 0.90,
                                stem_up,
                                beam_color,
                            );
                        } else {
                            draw_beam(
                                &mut self.pixmap,
                                sx_a,
                                beam_y(sx_a) + offset,
                                sx_b,
                                beam_y(sx_b) + offset,
                                beam_thick * 0.90,
                                stem_up,
                                beam_color,
                            );
                        }
                    }
                    i += 1;
                }
            }
        }

        // 6. Render ties
        for tie in &score.ties {
            let Some(sl) = layout.staff_layouts.iter().find(|s| s.staff_index == tie.staff_index) else {
                continue;
            };
            let x1 = layout.x_for_tick(tie.start_tick) - camera_x + sp * 0.4;
            let x2 = layout.x_for_tick(tie.end_tick) - camera_x - sp * 0.4;
            if x2 < content_left || x1 > w {
                continue;
            }
            let staff = &score.staves[sl.staff_index];
            let mid_d = layout.active_clef_at_measure(staff, current_measure).middle_line_diatonic();
            let y = sl.top_y + sp * 2.0 - (tie.diatonic_pos - mid_d) as f32 * (sp * 0.5);
            let curve_up = tie.diatonic_pos >= mid_d;
            let tie_y = y + if curve_up { -sp * 0.52 } else { sp * 0.52 };
            let is_active = config.show_active_highlight
                && active_sound_notes.iter().any(|&(s, p, st, et)| {
                    s == tie.staff_index
                        && p == tie.midi_pitch
                        && tie.start_tick >= st
                        && tie.end_tick <= et
                });
            draw_tie_arc(
                &mut self.pixmap,
                x1,
                x2,
                tie_y,
                sp,
                curve_up,
                if is_active { theme.accent } else { theme.ink },
            );
        }

        // 7. Playhead glow band + crisp center line
        let band_w = (sp * 1.45).clamp(10.0, 26.0);
        if let Some(r) = Rect::from_xywh(
            playhead_x - band_w * 0.5,
            first_staff_top - sp * 1.7,
            band_w,
            (last_staff_bottom - first_staff_top) + sp * 3.4,
        ) {
            self.pixmap
                .fill_rect(r, &solid_paint(theme.playhead_band), Transform::identity(), None);
        }
        draw_vline(
            &mut self.pixmap,
            playhead_x,
            first_staff_top - sp * 1.9,
            last_staff_bottom + sp * 1.9,
            (sp * 0.16).clamp(1.75, 3.2),
            theme.accent,
        );
        // Tiny top playhead diamond marker
        let dm = sp * 0.38;
        let my = first_staff_top - sp * 1.9;
        let mut pb = PathBuilder::new();
        pb.move_to(playhead_x, my - dm);
        pb.line_to(playhead_x + dm, my);
        pb.line_to(playhead_x, my + dm);
        pb.line_to(playhead_x - dm, my);
        pb.close();
        if let Some(p) = pb.finish() {
            self.pixmap.fill_path(&p, &solid_paint(theme.accent), FillRule::Winding, Transform::identity(), None);
        }

        // 8. Sticky Left Margin (opaque strip + smooth fade mask edge + braces + names + active clef + key sig)
        let margin_top = layout.header_height;
        let margin_h = h - layout.header_height - layout.footer_height;
        if let Some(r) = Rect::from_xywh(0.0, margin_top, content_left, margin_h) {
            self.pixmap
                .fill_rect(r, &solid_paint(theme.margin_bg), Transform::identity(), None);
        }
        // Soft 26px fade gradient extending right from margin edge
        let fade_w = 26usize;
        let base_r = (theme.margin_bg.red() * 255.0).round() as f32;
        let base_g = (theme.margin_bg.green() * 255.0).round() as f32;
        let base_b = (theme.margin_bg.blue() * 255.0).round() as f32;
        let pw = self.pixmap.width() as usize;
        let ph = self.pixmap.height() as usize;
        let y0 = (margin_top.max(0.0) as usize).min(ph);
        let y1 = ((margin_top + margin_h).max(0.0) as usize).min(ph);
        let x_start = content_left.round().max(0.0) as usize;
        let data = self.pixmap.data_mut();
        for dx in 0..fade_w {
            let px = x_start + dx;
            if px >= pw {
                break;
            }
            let t = 1.0 - (dx as f32 / fade_w as f32);
            let alpha = t * t * 0.92;
            let inv = 1.0 - alpha;
            for py in y0..y1 {
                let idx = (py * pw + px) * 4;
                data[idx] = (base_r * alpha + data[idx] as f32 * inv).round() as u8;
                data[idx + 1] = (base_g * alpha + data[idx + 1] as f32 * inv).round() as u8;
                data[idx + 2] = (base_b * alpha + data[idx + 2] as f32 * inv).round() as u8;
                data[idx + 3] = 255;
            }
        }
        // Subtle vertical divider at margin edge
        if config.show_clef_divider {
            draw_vline(
                &mut self.pixmap,
                content_left,
                first_staff_top - sp * 1.4,
                last_staff_bottom + sp * 1.4,
                1.0,
                theme.header_rule,
            );
        }

        // Staff lines inside sticky margin starting right before clef
        let clef_line_left = if config.show_part_names {
            (content_left - sp * (4.6 + layout.key_sig_at_measure(current_measure).unsigned_abs() as f32 * 1.05))
                .max(sp * 1.2)
        } else {
            sp * 1.0
        };
        for sl in &layout.staff_layouts {
            for l in 0..5 {
                let y = sl.top_y + l as f32 * sp;
                draw_hline(&mut self.pixmap, clef_line_left, content_left, y, line_thick, theme.staff_line);
            }
            draw_vline(&mut self.pixmap, clef_line_left, sl.top_y, sl.top_y + sp * 4.0, (sp * 0.14).clamp(1.2, 2.5), theme.barline);

            let staff = &score.staves[sl.staff_index];
            let active_clef = layout.active_clef_at_measure(staff, current_measure);
            let active_ks = layout.key_sig_at_measure(current_measure);

            draw_clef(&mut self.pixmap, &mut self.glyphs, active_clef, clef_line_left + sp * 1.65, sl.top_y, sp, theme.ink);
            if !score.parts[sl.part_index].is_percussion && active_ks != 0 {
                draw_key_signature(
                    &mut self.pixmap,
                    &mut self.glyphs,
                    active_clef,
                    active_ks,
                    clef_line_left + sp * 3.25,
                    sl.top_y,
                    sp,
                    theme.ink,
                );
            }
        }

        // Braces and Part names
        for (i, sl) in layout.staff_layouts.iter().enumerate() {
            if sl.is_first_in_part && sl.part_staff_count >= 2 {
                if let Some(last) = layout.staff_layouts.iter().skip(i).find(|s| s.part_index == sl.part_index && s.is_last_in_part) {
                    let b_top = sl.top_y;
                    let b_bot = last.top_y + sp * 4.0;
                    draw_brace(&mut self.pixmap, clef_line_left - sp * 0.95, b_top, b_bot, sp * 0.85, theme.ink);
                    if config.show_part_names {
                        let name = &score.parts[sl.part_index].short_name;
                        let ns = (sp * 1.25).clamp(10.0, 22.0);
                        self.glyphs.draw_text_right(
                            &mut self.pixmap,
                            FontId::SerifBold,
                            name,
                            clef_line_left - sp * 1.35,
                            (b_top + b_bot) * 0.5 + ns * 0.35,
                            ns,
                            theme.ink,
                        );
                    }
                }
            } else if sl.is_first_in_part && config.show_part_names {
                let name = &score.parts[sl.part_index].short_name;
                let ns = (sp * 1.25).clamp(10.0, 22.0);
                self.glyphs.draw_text_right(
                    &mut self.pixmap,
                    FontId::SerifBold,
                    name,
                    clef_line_left - sp * 0.65,
                    sl.top_y + sp * 2.0 + ns * 0.35,
                    ns,
                    theme.ink,
                );
            }
        }

        // 9. Optional Header
        self.draw_header(score, layout, config, w, theme);

        // 10. Optional Footer
        self.draw_footer(layout, config, w, h, clamped_time, total_dur, current_tick, current_measure, measure_count, theme);
    }

    fn draw_header(
        &mut self,
        score: &Score,
        layout: &ScoreLayout,
        config: &RenderConfig,
        w: f32,
        theme: Theme,
    ) {
        if !config.show_header {
            return;
        }
        let pad_x = (w * 0.04).clamp(22.0, 72.0);
        let avail_w = (w - pad_x * 2.0).max(160.0);
        let mut title_size = (layout.header_height * 0.34).clamp(18.0, 44.0);
        let mut comp_size = (title_size * 0.56).clamp(11.5, 22.0);

        let has_comp = !score.composer.is_empty();
        let title_w = self.glyphs.measure_text(FontId::SerifBold, &score.title, title_size);
        let comp_w = if has_comp {
            self.glyphs.measure_text(FontId::Serif, &score.composer, comp_size)
        } else {
            0.0
        };

        let stack_composer = has_comp && (title_w + comp_w + 28.0 > avail_w);
        if stack_composer && title_w > avail_w {
            title_size = (title_size * (avail_w / title_w)).max(15.0);
            comp_size = (comp_size * 0.92).max(11.0);
        }

        let sub_size = (title_size * 0.46).clamp(10.5, 19.0);
        let base_y = if stack_composer {
            layout.header_height * 0.44
        } else {
            layout.header_height * 0.54
        };

        self.glyphs.draw_text(
            &mut self.pixmap,
            FontId::SerifBold,
            &score.title,
            pad_x,
            base_y,
            title_size,
            theme.ink,
        );

        if stack_composer {
            self.glyphs.draw_text(
                &mut self.pixmap,
                FontId::Serif,
                &score.composer,
                pad_x,
                base_y + comp_size * 1.28,
                comp_size,
                theme.muted_ink,
            );
        } else {
            if !score.subtitle.is_empty() {
                self.glyphs.draw_text(
                    &mut self.pixmap,
                    FontId::Serif,
                    &score.subtitle,
                    pad_x,
                    base_y + sub_size * 1.32,
                    sub_size,
                    theme.muted_ink,
                );
            }
            if has_comp {
                self.glyphs.draw_text_right(
                    &mut self.pixmap,
                    FontId::Serif,
                    &score.composer,
                    w - pad_x,
                    base_y,
                    comp_size,
                    theme.muted_ink,
                );
            }
        }

        draw_hline(
            &mut self.pixmap,
            pad_x,
            w - pad_x,
            layout.header_height - 1.0,
            1.0,
            theme.header_rule,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_footer(
        &mut self,
        layout: &ScoreLayout,
        config: &RenderConfig,
        w: f32,
        h: f32,
        clamped_time: f64,
        total_dur: f64,
        current_tick: u32,
        current_measure: usize,
        measure_count: usize,
        theme: Theme,
    ) {
        if !config.show_progress_bar {
            return;
        }
        let pad_x = (w * 0.04).clamp(24.0, 72.0);
        let foot_top = h - layout.footer_height;
        let bar_y = foot_top + layout.footer_height * 0.24;
        let bar_h = (layout.footer_height * 0.07).clamp(3.0, 6.0);
        let bar_w = (w - pad_x * 2.0).max(40.0);
        let progress = (clamped_time / total_dur).clamp(0.0, 1.0) as f32;

        if let Some(r) = Rect::from_xywh(pad_x, bar_y, bar_w, bar_h) {
            self.pixmap
                .fill_rect(r, &solid_paint(theme.progress_track), Transform::identity(), None);
        }
        if progress > 0.0 {
            if let Some(r) = Rect::from_xywh(pad_x, bar_y, bar_w * progress, bar_h) {
                self.pixmap
                    .fill_rect(r, &solid_paint(theme.accent), Transform::identity(), None);
            }
        }

        let info_size = (layout.footer_height * 0.25).clamp(11.0, 18.0);
        let info_y = bar_y + bar_h + info_size * 1.45;
        let time_str = format!("{}  /  {}", format_time(clamped_time), format_time(total_dur));
        let bpm = layout.bpm_at_tick(current_tick, config.tempo_multiplier).round() as u32;
        let right_str = format!("m. {} / {}   ·   {} BPM", current_measure + 1, measure_count, bpm);

        self.glyphs.draw_text(
            &mut self.pixmap,
            FontId::Sans,
            &time_str,
            pad_x,
            info_y,
            info_size,
            theme.muted_ink,
        );
        self.glyphs.draw_text_right(
            &mut self.pixmap,
            FontId::Sans,
            &right_str,
            w - pad_x,
            info_y,
            info_size,
            theme.muted_ink,
        );
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_beam_groups(
    pixmap: &mut Pixmap,
    glyphs: &mut GlyphCache,
    layout: &ScoreLayout,
    beam_stems: &HashMap<usize, Vec<(f32, f32, f32, bool, u8, Color, f32)>>,
    sp: f32,
    h: f32,
    beam_color: Color,
) {
    for (&bg_idx, stems) in beam_stems {
        if stems.len() < 2 {
            for &(_, stem_x, tip_base, stem_up, bc, color, base_y) in stems {
                let y_end = if stem_up { tip_base - sp * 3.3 } else { tip_base + sp * 3.3 };
                draw_vline(pixmap, stem_x, base_y, y_end, (sp * 0.125).clamp(1.0, 2.4), color);
                if bc > 0 {
                    draw_flags(pixmap, glyphs, stem_x, y_end, sp, stem_up, bc, color);
                }
            }
            continue;
        }
        let bg = &layout.beam_groups[bg_idx];
        let sl = layout.staff_layouts.iter().find(|s| s.staff_index == bg.staff_index);
        let staff_mid_y = sl.map(|s| s.top_y + sp * 2.0).unwrap_or(h * 0.5);

        let avg_tip: f32 = stems.iter().map(|s| s.2).sum::<f32>() / stems.len() as f32;
        let stem_up = avg_tip > staff_mid_y;
        let dir = if stem_up { -1.0f32 } else { 1.0f32 };

        let first = stems.first().unwrap();
        let last = stems.last().unwrap();
        let x1 = first.0 + if stem_up { sp * 0.56 } else { -sp * 0.56 };
        let x2 = last.0 + if stem_up { sp * 0.56 } else { -sp * 0.56 };
        let raw_slope = if (x2 - x1).abs() > 1.0 {
            ((last.2 - first.2) / (x2 - x1)).clamp(-0.22, 0.22)
        } else {
            0.0
        };

        let y1_base = first.2 + dir * sp * 3.3;
        let beam_y_at = |x: f32| y1_base + raw_slope * (x - x1);

        let mut shift = 0.0f32;
        for &(ex, _, tip_base, _, _, _, _) in stems {
            let sx = ex + if stem_up { sp * 0.56 } else { -sp * 0.56 };
            let by = beam_y_at(sx);
            let clearance = (by - tip_base) * dir;
            if clearance < sp * 2.55 {
                shift = shift.max(sp * 2.55 - clearance);
            }
        }
        let beam_y = |x: f32| beam_y_at(x) + dir * shift;

        let stem_w = (sp * 0.125).clamp(1.0, 2.4);
        let beam_thick = (sp * 0.44).clamp(3.0, 8.5);
        let beam_gap = (sp * 0.66).clamp(4.5, 13.0);

        for &(ex, _, _, _, _, color, base_y) in stems {
            let sx = ex + if stem_up { sp * 0.56 } else { -sp * 0.56 };
            draw_vline(pixmap, sx, base_y, beam_y(sx), stem_w, color);
        }

        draw_beam(pixmap, x1, beam_y(x1), x2, beam_y(x2), beam_thick, stem_up, beam_color);

        for level in 2..=3u8 {
            let offset = (level - 1) as f32 * beam_gap * (-dir);
            let mut i = 0;
            while i < stems.len() {
                if stems[i].4 >= level {
                    let start = i;
                    while i + 1 < stems.len() && stems[i + 1].4 >= level {
                        i += 1;
                    }
                    let sx_a = stems[start].0 + if stem_up { sp * 0.56 } else { -sp * 0.56 };
                    let sx_b = stems[i].0 + if stem_up { sp * 0.56 } else { -sp * 0.56 };
                    if start == i {
                        let hook_len = sp * 1.15;
                        let (hx1, hx2) = if i == stems.len() - 1 {
                            (sx_a - hook_len, sx_a)
                        } else {
                            (sx_a, sx_a + hook_len)
                        };
                        draw_beam(pixmap, hx1, beam_y(hx1) + offset, hx2, beam_y(hx2) + offset, beam_thick * 0.90, stem_up, beam_color);
                    } else {
                        draw_beam(pixmap, sx_a, beam_y(sx_a) + offset, sx_b, beam_y(sx_b) + offset, beam_thick * 0.90, stem_up, beam_color);
                    }
                }
                i += 1;
            }
        }
    }
}

fn draw_clef(
    pixmap: &mut Pixmap,
    glyphs: &mut GlyphCache,
    clef: ClefType,
    cx: f32,
    top_y: f32,
    sp: f32,
    color: Color,
) {
    // SMuFL standard anchor origins:
    // gClef (U+E050) -> G4 line (top_y + 3*sp)
    // fClef (U+E062) -> F3 line (top_y + 1*sp)
    // cClef (U+E05C) -> C line (middle line for Alto, 4th line for Tenor)
    // unpitchedPercussionClef1 (U+E069) -> middle line (top_y + 2*sp)
    let (ch, origin_y) = match clef {
        ClefType::Treble => ('\u{E050}', top_y + sp * 3.0),
        ClefType::Bass => ('\u{E062}', top_y + sp * 1.0),
        ClefType::Alto => ('\u{E05C}', top_y + sp * 2.0),
        ClefType::Tenor => ('\u{E05C}', top_y + sp * 1.0),
        ClefType::Percussion => ('\u{E069}', top_y + sp * 2.0),
    };
    glyphs.draw_music_glyph(pixmap, ch, cx, origin_y, sp, true, color);
}

#[allow(clippy::too_many_arguments)]
fn draw_key_signature(
    pixmap: &mut Pixmap,
    glyphs: &mut GlyphCache,
    clef: ClefType,
    key_sig: i8,
    start_x: f32,
    top_y: f32,
    sp: f32,
    color: Color,
) {
    let count = key_sig.unsigned_abs().min(7) as usize;
    let steps = if key_sig > 0 {
        clef.key_sig_sharp_steps()
    } else {
        clef.key_sig_flat_steps()
    };
    let acc = if key_sig > 0 { 1i8 } else { -1i8 };
    for i in 0..count {
        // step 0 = bottom line (top_y + 4*sp), step 8 = top line (top_y)
        let y = top_y + (8 - steps[i]) as f32 * (sp * 0.5);
        let x = start_x + i as f32 * (sp * 0.96);
        draw_accidental(pixmap, glyphs, acc, x, y, sp, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_time_signature(
    pixmap: &mut Pixmap,
    glyphs: &mut GlyphCache,
    num: u32,
    den: u32,
    cx: f32,
    top_y: f32,
    sp: f32,
    color: Color,
) {
    glyphs.draw_music_digits_center(pixmap, num, cx, top_y + sp * 1.0, sp, color);
    glyphs.draw_music_digits_center(pixmap, den, cx, top_y + sp * 3.0, sp, color);
}

fn draw_accidental(
    pixmap: &mut Pixmap,
    glyphs: &mut GlyphCache,
    acc: i8,
    cx: f32,
    cy: f32,
    sp: f32,
    color: Color,
) {
    let ch = match acc {
        1 => '\u{E262}',  // accidentalSharp
        -1 => '\u{E260}', // accidentalFlat
        0 => '\u{E261}',  // accidentalNatural
        2 => '\u{E263}',  // accidentalDoubleSharp
        -2 => '\u{E264}', // accidentalDoubleFlat
        _ => return,
    };
    glyphs.draw_music_glyph(pixmap, ch, cx, cy, sp, true, color);
}

fn draw_rest(
    pixmap: &mut Pixmap,
    glyphs: &mut GlyphCache,
    duration_type: DurationType,
    cx: f32,
    top_y: f32,
    sp: f32,
    color: Color,
) {
    let (ch, origin_y) = match duration_type {
        DurationType::Long | DurationType::Breve | DurationType::Whole => ('\u{E4E3}', top_y + sp * 1.0),
        DurationType::Half => ('\u{E4E4}', top_y + sp * 2.0),
        DurationType::Quarter => ('\u{E4E5}', top_y + sp * 2.0),
        DurationType::Eighth => ('\u{E4E6}', top_y + sp * 2.0),
        DurationType::Sixteenth => ('\u{E4E7}', top_y + sp * 2.0),
        _ => ('\u{E4E8}', top_y + sp * 2.0),
    };
    glyphs.draw_music_glyph(pixmap, ch, cx, origin_y, sp, true, color);
}

#[allow(clippy::too_many_arguments)]
fn draw_flags(
    pixmap: &mut Pixmap,
    glyphs: &mut GlyphCache,
    stem_x: f32,
    tip_y: f32,
    sp: f32,
    stem_up: bool,
    count: u8,
    color: Color,
) {
    let ch = match (count, stem_up) {
        (1, true) => '\u{E240}',
        (1, false) => '\u{E241}',
        (2, true) => '\u{E242}',
        (2, false) => '\u{E243}',
        (_, true) => '\u{E244}',
        (_, false) => '\u{E245}',
    };
    glyphs.draw_music_glyph(pixmap, ch, stem_x, tip_y, sp, false, color);
}

fn draw_dynamic(
    pixmap: &mut Pixmap,
    glyphs: &mut GlyphCache,
    label: &str,
    cx: f32,
    baseline_y: f32,
    sp: f32,
    color: Color,
) {
    let smufl = match label.trim() {
        "ppp" => Some('\u{E52A}'),
        "pp" => Some('\u{E52B}'),
        "p" => Some('\u{E520}'),
        "mp" => Some('\u{E52C}'),
        "mf" => Some('\u{E52D}'),
        "f" => Some('\u{E522}'),
        "ff" => Some('\u{E52F}'),
        "fff" => Some('\u{E530}'),
        _ => None,
    };
    if let Some(ch) = smufl {
        glyphs.draw_music_glyph(pixmap, ch, cx, baseline_y, sp * 0.85, true, color);
    } else {
        let dyn_size = (sp * 1.45).clamp(11.0, 26.0);
        glyphs.draw_text_center(pixmap, FontId::SerifBold, label, cx, baseline_y, dyn_size, color);
    }
}

fn draw_ledger_lines(
    pixmap: &mut Pixmap,
    cx: f32,
    note_y: f32,
    top_y: f32,
    sp: f32,
    note_sp: f32,
    color: Color,
) {
    let half_w = note_sp * 1.05;
    let thick = (sp * 0.095).clamp(0.9, 2.0);
    // Above staff
    let mut ly = top_y - sp;
    while ly >= note_y - sp * 0.12 {
        draw_hline(pixmap, cx - half_w, cx + half_w, ly, thick, color);
        ly -= sp;
    }
    // Below staff
    let mut ly = top_y + sp * 5.0;
    while ly <= note_y + sp * 0.12 {
        draw_hline(pixmap, cx - half_w, cx + half_w, ly, thick, color);
        ly += sp;
    }
}

fn draw_barline(
    pixmap: &mut Pixmap,
    x: f32,
    top_y: f32,
    bottom_y: f32,
    sp: f32,
    btype: BarlineType,
    color: Color,
) {
    let thin = (sp * 0.11).clamp(1.0, 2.2);
    let thick = (sp * 0.36).clamp(2.8, 6.0);
    match btype {
        BarlineType::Normal => {
            draw_vline(pixmap, x, top_y, bottom_y, thin, color);
        }
        BarlineType::Double => {
            draw_vline(pixmap, x - sp * 0.38, top_y, bottom_y, thin, color);
            draw_vline(pixmap, x, top_y, bottom_y, thin, color);
        }
        BarlineType::Final => {
            draw_vline(pixmap, x - sp * 0.56, top_y, bottom_y, thin, color);
            draw_vline(pixmap, x - thick * 0.35, top_y, bottom_y, thick, color);
        }
        BarlineType::RepeatStart => {
            draw_vline(pixmap, x + thick * 0.35, top_y, bottom_y, thick, color);
            draw_vline(pixmap, x + sp * 0.60, top_y, bottom_y, thin, color);
            draw_repeat_dots(pixmap, x + sp * 1.05, top_y, sp, color);
        }
        BarlineType::RepeatEnd => {
            draw_repeat_dots(pixmap, x - sp * 1.05, top_y, sp, color);
            draw_vline(pixmap, x - sp * 0.56, top_y, bottom_y, thin, color);
            draw_vline(pixmap, x - thick * 0.35, top_y, bottom_y, thick, color);
        }
        BarlineType::RepeatBoth => {
            draw_repeat_dots(pixmap, x - sp * 1.05, top_y, sp, color);
            draw_vline(pixmap, x - sp * 0.56, top_y, bottom_y, thin, color);
            draw_vline(pixmap, x, top_y, bottom_y, thick, color);
            draw_vline(pixmap, x + sp * 0.56, top_y, bottom_y, thin, color);
            draw_repeat_dots(pixmap, x + sp * 1.05, top_y, sp, color);
        }
    }
}

fn draw_repeat_dots(pixmap: &mut Pixmap, x: f32, top_y: f32, sp: f32, color: Color) {
    draw_dot(pixmap, x, top_y + sp * 1.5, sp * 0.22, color);
    draw_dot(pixmap, x, top_y + sp * 2.5, sp * 0.22, color);
}

fn draw_dot(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r.max(1.0));
    if let Some(p) = pb.finish() {
        pixmap.fill_path(&p, &solid_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_hline(pixmap: &mut Pixmap, x1: f32, x2: f32, y: f32, thickness: f32, color: Color) {
    if x2 <= x1 {
        return;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y);
    pb.line_to(x2, y);
    if let Some(p) = pb.finish() {
        let stroke = Stroke {
            width: thickness.max(0.75),
            line_cap: LineCap::Butt,
            ..Stroke::default()
        };
        pixmap.stroke_path(&p, &solid_paint(color), &stroke, Transform::identity(), None);
    }
}

fn draw_vline(pixmap: &mut Pixmap, x: f32, y1: f32, y2: f32, thickness: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(x, y1);
    pb.line_to(x, y2);
    if let Some(p) = pb.finish() {
        let stroke = Stroke {
            width: thickness.max(0.75),
            line_cap: LineCap::Butt,
            ..Stroke::default()
        };
        pixmap.stroke_path(&p, &solid_paint(color), &stroke, Transform::identity(), None);
    }
}

fn format_time(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}
