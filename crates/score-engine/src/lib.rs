pub mod audio;
pub mod dsp;
pub mod glyphs;
pub mod layout;
pub mod model;
pub mod mscz_export;
pub mod omr;
pub mod parser;
pub mod renderer;

use wasm_bindgen::prelude::*;

use crate::audio::AudioEngine;
use crate::layout::ScoreLayout;
use crate::model::{PartSummary, RenderConfig, Score, ScoreMetadata, StaffEvent};
use crate::mscz_export::{editable_to_score, score_to_editable, score_to_mscx, score_to_mscz, EditableScore};
use crate::omr::{recognize_rgba, OmrOptions};
use crate::renderer::ScoreRenderer;

#[wasm_bindgen]
pub struct ScoreEngine {
    score: Option<Score>,
    layout: Option<ScoreLayout>,
    config: RenderConfig,
    renderer: ScoreRenderer,
    audio: AudioEngine,
    scene_version: u64,
}

impl Default for ScoreEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl ScoreEngine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> ScoreEngine {
        #[cfg(target_arch = "wasm32")]
        console_error_panic_hook::set_once();

        let config = RenderConfig::default();
        let renderer = ScoreRenderer::new(config.width, config.height);
        ScoreEngine {
            score: None,
            layout: None,
            config,
            renderer,
            audio: AudioEngine::new(),
            scene_version: 0,
        }
    }

    pub fn load_score(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
        let score = parser::parse_score(bytes).map_err(|e| JsValue::from_str(&e))?;
        let layout = ScoreLayout::build(&score, &self.config);
        self.score = Some(score);
        self.layout = Some(layout);
        self.scene_version = self.scene_version.wrapping_add(1);
        Ok(self.get_metadata())
    }

    pub fn load_soundfont(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
        let (name, presets) = self
            .audio
            .load_soundfont(bytes)
            .map_err(|e| JsValue::from_str(&e))?;
        let json = serde_json::json!({
            "name": name,
            "preset_count": presets,
            "size_bytes": bytes.len(),
        });
        Ok(json.to_string())
    }

    pub fn has_soundfont(&self) -> bool {
        self.audio.has_soundfont()
    }

    pub fn set_config(&mut self, config_json: &str) -> Result<(), JsValue> {
        let mut cfg: RenderConfig =
            serde_json::from_str(config_json).map_err(|e| JsValue::from_str(&format!("Invalid config JSON: {e}")))?;
        cfg.width = cfg.width.clamp(240, 3840);
        cfg.height = cfg.height.clamp(240, 3840);
        cfg.measures_per_screen = cfg.measures_per_screen.clamp(1, 12);
        cfg.staff_scale = cfg.staff_scale.clamp(0.6, 1.8);
        cfg.measure_spacing = cfg.measure_spacing.clamp(0.6, 2.0);
        cfg.playhead_ratio = cfg.playhead_ratio.clamp(0.14, 0.55);
        cfg.tempo_multiplier = cfg.tempo_multiplier.clamp(0.25, 3.0);
        cfg.reverb_amount = cfg.reverb_amount.clamp(0.0, 1.0);

        self.config = cfg;
        self.scene_version = self.scene_version.wrapping_add(1);
        self.renderer.ensure_size(self.config.width, self.config.height);
        if let Some(score) = &self.score {
            self.layout = Some(ScoreLayout::build(score, &self.config));
        }
        Ok(())
    }

    pub fn set_part_settings(
        &mut self,
        part_index: usize,
        visible: bool,
        muted: bool,
        volume: f32,
        gm_program: u8,
    ) -> Result<(), JsValue> {
        let Some(score) = self.score.as_mut() else {
            return Err(JsValue::from_str("No score loaded"));
        };
        let Some(part) = score.parts.get_mut(part_index) else {
            return Err(JsValue::from_str("Invalid part index"));
        };
        let visibility_changed = part.visible != visible;
        part.visible = visible;
        part.muted = muted;
        part.volume = volume.clamp(0.0, 1.5);
        if !part.is_percussion {
            part.gm_program = gm_program.min(127);
        }
        if visibility_changed {
            self.scene_version = self.scene_version.wrapping_add(1);
            self.layout = Some(ScoreLayout::build(score, &self.config));
        }
        Ok(())
    }

    pub fn get_metadata(&self) -> String {
        let Some(score) = &self.score else {
            return "{}".to_string();
        };
        let measure_count = score.staves.iter().map(|s| s.measures.len()).max().unwrap_or(0);
        let initial_bpm = score.tempo_events.first().map(|t| t.bpm).unwrap_or(120.0);
        let initial_time_sig = score
            .staves
            .first()
            .and_then(|s| s.measures.first())
            .and_then(|m| m.time_sig)
            .unwrap_or((4, 4));
        let initial_key_sig = score
            .staves
            .first()
            .and_then(|s| s.measures.first())
            .and_then(|m| m.key_sig)
            .unwrap_or(0);

        let parts = score
            .parts
            .iter()
            .map(|p| PartSummary {
                index: p.index,
                name: p.name.clone(),
                short_name: p.short_name.clone(),
                gm_program: p.gm_program,
                is_percussion: p.is_percussion,
                visible: p.visible,
                muted: p.muted,
                volume: p.volume,
                staff_count: p.staff_indices.len(),
            })
            .collect();

        let meta = ScoreMetadata {
            title: score.title.clone(),
            subtitle: score.subtitle.clone(),
            composer: score.composer.clone(),
            duration_seconds: self.get_duration_seconds(),
            measure_count,
            initial_bpm,
            initial_time_sig,
            initial_key_sig,
            parts,
        };
        serde_json::to_string(&meta).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn get_duration_seconds(&self) -> f64 {
        match &self.score {
            Some(s) => s.total_seconds / self.config.tempo_multiplier.clamp(0.25, 3.0) as f64,
            None => 0.0,
        }
    }

    pub fn get_measure_at_time(&self, time_sec: f64) -> u32 {
        match &self.layout {
            Some(layout) => {
                let tick = layout.sec_to_tick(time_sec, self.config.tempo_multiplier);
                layout.measure_at_tick(tick) as u32
            }
            None => 0,
        }
    }

    pub fn get_bpm_at_time(&self, time_sec: f64) -> f64 {
        match &self.layout {
            Some(layout) => {
                let tick = layout.sec_to_tick(time_sec, self.config.tempo_multiplier);
                layout.bpm_at_tick(tick, self.config.tempo_multiplier)
            }
            None => 120.0,
        }
    }

    pub fn get_measure_start_time(&self, measure_index: usize) -> f64 {
        match &self.layout {
            Some(layout) => {
                let tick = layout.measure_start_tick.get(measure_index).copied().unwrap_or(0);
                layout.tick_to_sec(tick, self.config.tempo_multiplier)
            }
            None => 0.0,
        }
    }

    pub fn render_frame(&mut self, time_sec: f64) {
        if let (Some(score), Some(layout)) = (&self.score, &self.layout) {
            self.renderer
                .render_frame(score, layout, &self.config, time_sec, self.scene_version);
        } else {
            self.renderer.render_empty(&self.config);
        }
    }

    pub fn frame_ptr(&self) -> *const u8 {
        self.renderer.frame_bytes().as_ptr()
    }

    pub fn frame_len(&self) -> usize {
        self.renderer.frame_bytes().len()
    }

    pub fn frame_width(&self) -> u32 {
        self.renderer.width()
    }

    pub fn frame_height(&self) -> u32 {
        self.renderer.height()
    }

    pub fn reset_audio_render(&mut self, sample_rate: u32) {
        if let Some(score) = &self.score {
            self.audio.reset_render(
                score,
                sample_rate,
                self.config.tempo_multiplier,
                self.config.expressive_audio,
                self.config.reverb_amount,
            );
        }
    }

    pub fn render_audio_chunk(&mut self, num_frames: usize) -> Vec<f32> {
        if self.score.is_none() || num_frames == 0 {
            return vec![0.0; num_frames * 2];
        }
        self.audio.render_chunk(num_frames)
    }

    pub fn recognize_image_rgba(
        &mut self,
        rgba: &[u8],
        width: u32,
        height: u32,
        options_json: &str,
    ) -> Result<String, JsValue> {
        let opts: OmrOptions = if options_json.trim().is_empty() {
            OmrOptions::default()
        } else {
            serde_json::from_str(options_json)
                .map_err(|e| JsValue::from_str(&format!("Invalid OMR options: {e}")))?
        };
        let res = recognize_rgba(rgba, width, height, &opts).map_err(|e| JsValue::from_str(&e))?;
        let score = editable_to_score(&res.score);
        let layout = ScoreLayout::build(&score, &self.config);
        self.score = Some(score);
        self.layout = Some(layout);
        self.scene_version = self.scene_version.wrapping_add(1);
        serde_json::to_string(&res).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn get_editable_score_json(&self) -> Result<String, JsValue> {
        let Some(score) = &self.score else {
            return Err(JsValue::from_str("No score loaded"));
        };
        let ed = score_to_editable(score);
        serde_json::to_string(&ed).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn load_editable_score_json(&mut self, json: &str) -> Result<String, JsValue> {
        let ed: EditableScore =
            serde_json::from_str(json).map_err(|e| JsValue::from_str(&format!("Invalid score JSON: {e}")))?;
        let score = editable_to_score(&ed);
        let layout = ScoreLayout::build(&score, &self.config);
        self.score = Some(score);
        self.layout = Some(layout);
        self.scene_version = self.scene_version.wrapping_add(1);
        Ok(self.get_metadata())
    }

    pub fn export_mscx(&self) -> Result<String, JsValue> {
        let Some(score) = &self.score else {
            return Err(JsValue::from_str("No score loaded"));
        };
        Ok(score_to_mscx(score))
    }

    pub fn export_mscz(&self) -> Result<Vec<u8>, JsValue> {
        let Some(score) = &self.score else {
            return Err(JsValue::from_str("No score loaded"));
        };
        score_to_mscz(score).map_err(|e| JsValue::from_str(&e))
    }

    pub fn get_page_count(&self) -> u32 {
        self.layout.as_ref().map(|l| l.page_count as u32).unwrap_or(1)
    }

    pub fn get_editor_layout_map(&self, time_sec: f64) -> String {
        let (Some(score), Some(layout)) = (&self.score, &self.layout) else {
            return "{}".to_string();
        };
        let sp = layout.staff_space;
        let tick = layout.sec_to_tick(time_sec, self.config.tempo_multiplier);
        let cur_m = layout.measure_at_tick(tick);
        let page_idx = layout.measure_page.get(cur_m).copied().unwrap_or(0);
        let (start_m, end_m) = layout.page_measure_range(page_idx);

        let staves_json: Vec<_> = layout
            .staff_layouts
            .iter()
            .map(|sl| {
                let st = &score.staves[sl.staff_index];
                serde_json::json!({
                    "staff_index": sl.staff_index,
                    "part_index": sl.part_index,
                    "top_y": sl.top_y,
                    "bottom_y": sl.top_y + sp * 4.0,
                    "mid_diatonic": st.initial_clef.middle_line_diatonic(),
                    "clef": format!("{:?}", st.initial_clef),
                })
            })
            .collect();

        let measures_json: Vec<_> = (start_m..end_m)
            .map(|m_idx| {
                serde_json::json!({
                    "measure_index": m_idx,
                    "x": layout.measure_x[m_idx],
                    "w": layout.measure_w[m_idx],
                })
            })
            .collect();

        let mut events_json = Vec::new();
        for sl in &layout.staff_layouts {
            let staff = &score.staves[sl.staff_index];
            for m_idx in start_m..end_m {
                let Some(measure) = staff.measures.get(m_idx) else {
                    continue;
                };
                let active_clef = layout.active_clef_at_measure(staff, m_idx);
                let mid_d = active_clef.middle_line_diatonic();
                let mut voice0_idx = 0usize;
                for ev in &measure.events {
                    let is_v0 = match ev {
                        StaffEvent::Chord { voice, is_grace, .. } => *voice == 0 && !*is_grace,
                        StaffEvent::Rest { voice, .. } => *voice == 0,
                    };
                    if !is_v0 {
                        continue;
                    }
                    match ev {
                        StaffEvent::Rest { tick, is_measure_rest, .. } => {
                            let x = if *is_measure_rest {
                                layout.measure_x[m_idx] + layout.measure_w[m_idx] * 0.5
                            } else {
                                layout.note_x_in_measure(m_idx, *tick, measure.start_tick, measure.duration_ticks)
                            };
                            events_json.push(serde_json::json!({
                                "staff_index": sl.staff_index,
                                "measure_index": m_idx,
                                "event_index": voice0_idx,
                                "note_index": 0,
                                "x": x,
                                "y": sl.top_y + sp * 2.0,
                                "is_rest": true,
                                "midi_pitch": 0,
                            }));
                        }
                        StaffEvent::Chord { tick, notes, .. } => {
                            let x = layout.note_x_in_measure(m_idx, *tick, measure.start_tick, measure.duration_ticks);
                            for (n_i, n) in notes.iter().enumerate() {
                                let y = sl.top_y + sp * 2.0 - (n.diatonic_pos - mid_d) as f32 * (sp * 0.5);
                                events_json.push(serde_json::json!({
                                    "staff_index": sl.staff_index,
                                    "measure_index": m_idx,
                                    "event_index": voice0_idx,
                                    "note_index": n_i,
                                    "x": x,
                                    "y": y,
                                    "is_rest": false,
                                    "midi_pitch": n.midi_pitch,
                                }));
                            }
                        }
                    }
                    voice0_idx += 1;
                }
            }
        }

        serde_json::json!({
            "width": self.config.width,
            "height": self.config.height,
            "staff_space": sp,
            "page_index": page_idx,
            "page_count": layout.page_count,
            "start_measure": start_m,
            "end_measure": end_m,
            "staves": staves_json,
            "measures": measures_json,
            "events": events_json,
        })
        .to_string()
    }
}

#[cfg(test)]
impl ScoreEngine {
    pub fn frame_bytes_slice(&self) -> &[u8] {
        self.renderer.frame_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_MSCX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Test Piece</metaTag>
    <metaTag name="composer">Test Composer</metaTag>
    <Part>
      <Staff id="1"><defaultClef>G</defaultClef></Staff>
      <Staff id="2"><defaultClef>F</defaultClef></Staff>
      <trackName>Piano</trackName>
      <Instrument id="piano">
        <longName>Piano</longName>
        <shortName>Pno.</shortName>
        <Channel><program value="0"/></Channel>
      </Instrument>
    </Part>
    <Part>
      <Staff id="3"><defaultClef>PERC</defaultClef></Staff>
      <trackName>Drumset</trackName>
      <Instrument id="drumset">
        <longName>Drums</longName>
        <shortName>Dr.</shortName>
        <useDrumset>1</useDrumset>
      </Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <KeySig><concertKey>1</concertKey></KeySig>
          <TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>
          <Tempo><tempo>2.0</tempo></Tempo>
          <Dynamic><subtype>mf</subtype></Dynamic>
          <Chord><durationType>quarter</durationType><Note><pitch>67</pitch><tpc>15</tpc></Note></Chord>
          <Chord><durationType>eighth</durationType><Note><pitch>69</pitch><tpc>17</tpc></Note></Chord>
          <Chord><durationType>eighth</durationType><Note><pitch>71</pitch><tpc>19</tpc></Note></Chord>
          <Chord><durationType>half</durationType><Note><Spanner type="Tie"><Tie/></Spanner><pitch>74</pitch><tpc>16</tpc></Note></Chord>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Chord><durationType>half</durationType><Note><Spanner type="Tie"><prev/></Spanner><pitch>74</pitch><tpc>16</tpc></Note></Chord>
          <Rest><durationType>half</durationType></Rest>
        </voice>
      </Measure>
    </Staff>
    <Staff id="2">
      <Measure>
        <voice>
          <KeySig><concertKey>1</concertKey></KeySig>
          <TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>whole</durationType><Note><pitch>43</pitch><tpc>15</tpc></Note></Chord>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Chord><durationType>whole</durationType><Note><pitch>43</pitch><tpc>15</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
    <Staff id="3">
      <Measure>
        <voice>
          <Chord><durationType>quarter</durationType><Note><pitch>36</pitch></Note></Chord>
          <Chord><durationType>quarter</durationType><Note><pitch>38</pitch></Note></Chord>
          <Chord><durationType>quarter</durationType><Note><pitch>42</pitch></Note></Chord>
          <Chord><durationType>quarter</durationType><Note><pitch>38</pitch></Note></Chord>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Rest><durationType>measure</durationType></Rest>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>"#;

    #[test]
    fn test_tpc_enharmonics() {
        assert_eq!(parser::tpc_to_diatonic_and_acc(60, 14), (28, 0)); // C4
        assert_eq!(parser::tpc_to_diatonic_and_acc(61, 21), (28, 1)); // C#4
        assert_eq!(parser::tpc_to_diatonic_and_acc(61, 9), (29, -1)); // Db4
        assert_eq!(parser::tpc_to_diatonic_and_acc(66, 20), (31, 1)); // F#4
        assert_eq!(parser::tpc_to_diatonic_and_acc(70, 12), (34, -1)); // Bb4
        assert_eq!(parser::tpc_to_diatonic_and_acc(64, 18), (30, 0)); // E4
    }

    #[test]
    fn test_parse_tempo_ties_and_layout() {
        let mut engine = ScoreEngine::new();
        let meta_json = engine.load_score(SAMPLE_MSCX.as_bytes()).expect("parse failed");
        let meta: ScoreMetadata = serde_json::from_str(&meta_json).unwrap();
        assert_eq!(meta.title, "Test Piece");
        assert_eq!(meta.composer, "Test Composer");
        assert_eq!(meta.measure_count, 2);
        assert!((meta.initial_bpm - 120.0).abs() < 0.01); // 2.0 QPS * 60 = 120 BPM
        assert!((meta.duration_seconds - 4.0).abs() < 0.05);
        assert_eq!(meta.parts.len(), 2);
        assert_eq!(meta.parts[0].staff_count, 2);
        assert!(meta.parts[1].is_percussion);

        // Tied D5 in measure 1 half + measure 2 half => 1 continuous SoundNote of 4 quarters = 2.0s
        let score = engine.score.as_ref().unwrap();
        let d5_notes: Vec<_> = score.sound_notes.iter().filter(|n| n.midi_pitch == 74).collect();
        assert_eq!(d5_notes.len(), 1);
        assert!((d5_notes[0].end_sec - d5_notes[0].start_sec - 2.0).abs() < 0.01);

        // Layout monotonicity
        let layout = engine.layout.as_ref().unwrap();
        assert!(layout.x_for_tick(480) > layout.x_for_tick(0));
        assert!(layout.x_for_tick(1920) > layout.x_for_tick(960));
    }

    #[test]
    fn test_render_orientations_themes_and_active_highlight() {
        let mut engine = ScoreEngine::new();
        engine.load_score(SAMPLE_MSCX.as_bytes()).unwrap();

        for (w, h, theme) in [
            (1280u32, 720u32, "ConcertIvory"),
            (720u32, 1280u32, "MidnightScore"),
            (720u32, 720u32, "StudioCrisp"),
            (960u32, 720u32, "ClassicSepia"),
        ] {
            let cfg = format!(
                r#"{{"width":{w},"height":{h},"theme":"{theme}","staff_scale":1.0,"measure_spacing":1.0,"playhead_ratio":0.28,"tempo_multiplier":1.0,"show_header":true,"show_part_names":true,"show_measure_numbers":true,"show_active_highlight":true,"show_progress_bar":true,"show_dynamics":true}}"#
            );
            engine.set_config(&cfg).unwrap();
            engine.render_frame(0.1);
            let f1 = engine.frame_bytes_slice().to_vec();
            assert_eq!(f1.len(), (w * h * 4) as usize);

            engine.render_frame(1.2);
            let f2 = engine.frame_bytes_slice();
            assert_ne!(f1.as_slice(), f2, "frame should scroll and change active highlight");
        }
    }

    #[test]
    fn test_audio_synthesis_with_soundfont_and_mute() {
        let sf_path = std::path::Path::new("../../public/soundfonts/TimGM6mb.sf2");
        if !sf_path.exists() {
            return;
        }
        let sf_bytes = std::fs::read(sf_path).unwrap();
        let mut engine = ScoreEngine::new();
        engine.load_score(SAMPLE_MSCX.as_bytes()).unwrap();
        engine.load_soundfont(&sf_bytes).unwrap();
        assert!(engine.has_soundfont());

        engine.reset_audio_render(48_000);
        let chunk = engine.render_audio_chunk(24_000);
        assert_eq!(chunk.len(), 48_000);
        let peak = chunk.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(chunk.iter().all(|s| s.is_finite()));
        assert!(peak > 0.01, "expected non-silent SoundFont audio, got peak={peak}");

        // Mute both parts => silence
        engine.set_part_settings(0, true, true, 0.8, 0).unwrap();
        engine.set_part_settings(1, true, true, 0.8, 0).unwrap();
        engine.reset_audio_render(48_000);
        let muted = engine.render_audio_chunk(12_000);
        let muted_peak = muted.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(muted_peak < 1e-4, "expected silent output when muted, got {muted_peak}");
    }

    #[test]
    fn test_parse_all_sample_mscz_files() {
        for (file, expected_parts, expected_measures) in [
            ("chamber-trio.mscz", 3, 16),
            ("nocturne-piano.mscz", 1, 12),
            ("brass-groove.mscz", 4, 12),
            ("strings-duo.mscz", 2, 16),
        ] {
            let p = std::path::Path::new("../../public/samples").join(file);
            if !p.exists() {
                continue;
            }
            let bytes = std::fs::read(&p).unwrap();
            let mut engine = ScoreEngine::new();
            let meta_json = engine.load_score(&bytes).expect(file);
            let meta: ScoreMetadata = serde_json::from_str(&meta_json).unwrap();
            assert_eq!(meta.parts.len(), expected_parts, "{file} parts");
            assert_eq!(meta.measure_count, expected_measures, "{file} measures");
            assert!(meta.duration_seconds > 10.0, "{file} duration");
        }
    }

    #[test]
    fn test_continuous_scroll_no_measure_jump() {
        for file in ["chamber-trio.mscz", "nocturne-piano.mscz"] {
            let p = std::path::Path::new("../../public/samples").join(file);
            if !p.exists() {
                continue;
            }
            let bytes = std::fs::read(&p).unwrap();
            let mut engine = ScoreEngine::new();
            let cfg = serde_json::json!({
                "width": 1280, "height": 720,
                "theme": "ConcertIvory",
                "display_mode": "Scroll",
                "measures_per_screen": 4,
                "staff_scale": 1.0,
                "measure_spacing": 1.0,
                "playhead_ratio": 0.28,
                "tempo_multiplier": 1.0,
                "show_header": true,
                "show_part_names": true,
                "show_measure_numbers": true,
                "show_active_highlight": true,
                "show_progress_bar": true,
                "show_dynamics": true
            })
            .to_string();
            engine.set_config(&cfg).unwrap();
            engine.load_score(&bytes).expect(file);
            let layout = engine.layout.as_ref().unwrap();
            let score = engine.score.as_ref().unwrap();

            // 1. Check zero discontinuity at every measure boundary m -> m+1
            for m in 1..layout.measure_start_tick.len() {
                let start = layout.measure_start_tick[m] as f64;
                let x_before = layout.x_for_tick_f64(start - 0.05);
                let x_at = layout.x_for_tick_f64(start);
                assert!(
                    (x_at - x_before).abs() < 0.5,
                    "{file} measure {m} jump: {x_before} -> {x_at}"
                );
            }

            // 2. Check strict monotonic increase across 400 time samples
            let dur = engine.get_duration_seconds();
            let mut prev_x = -1.0f32;
            for i in 0..400 {
                let t = dur * (i as f64 / 400.0);
                let tf = layout.sec_to_tick_f64(t, 1.0);
                let x = layout.x_for_tick_f64(tf);
                assert!(x > prev_x, "{file} non-monotonic scroll at t={t}: {prev_x} -> {x}");
                prev_x = x;
            }

            // 3. Check chords stay strictly left of their measure's right barline
            for staff in &score.staves {
                for (m_idx, measure) in staff.measures.iter().enumerate() {
                    let right_bar = layout.measure_x[m_idx] + layout.measure_w[m_idx];
                    for ev in &measure.events {
                        if let crate::model::StaffEvent::Chord { tick, .. } = ev {
                            let cx = layout.x_for_tick(*tick);
                            assert!(
                                cx < right_bar,
                                "{file} staff {} m{} chord tick {tick} crossed barline ({cx} >= {right_bar})",
                                staff.id,
                                m_idx
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_leland_smufl_glyphs_rasterize() {
        let mut cache = glyphs::GlyphCache::new();
        for ch in [
            '\u{E050}', // gClef
            '\u{E062}', // fClef
            '\u{E05C}', // cClef
            '\u{E069}', // unpitchedPercussionClef1
            '\u{E262}', // sharp
            '\u{E260}', // flat
            '\u{E261}', // natural
            '\u{E4E5}', // quarter rest
            '\u{E083}', // timeSig3
            '\u{E084}', // timeSig4
            '\u{E240}', // flag8thUp
            '\u{E52D}', // mf
        ] {
            assert!(
                cache.has_rasterized_music_glyph(ch, 48.0),
                "Leland.otf failed to rasterize U+{:04X}",
                ch as u32
            );
        }
    }

    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut buf = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, data) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        buf
    }

    #[test]
    fn test_ms4_mscz_with_style_first_in_container() {
        let container = br#"<?xml version="1.0" encoding="UTF-8"?>
<container>
  <rootfiles>
    <rootfile full-path="score_style.mss"/>
    <rootfile full-path="Excerpts/Violin.mscx"/>
    <rootfile full-path="MainScore.mscx"/>
  </rootfiles>
</container>"#;

        let style_mss = br#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00"><Style><pageWidth>8.5</pageWidth></Style></museScore>"#;

        let excerpt = br#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Excerpt Only</metaTag>
    <Part><Staff id="1"/><trackName>Violin</trackName></Part>
    <Staff id="1"><Measure><voice><Chord><durationType>whole</durationType><Note><pitch>67</pitch><tpc>15</tpc></Note></Chord></voice></Measure></Staff>
  </Score>
</museScore>"#;

        let main_score = br#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <VBox>
      <Text><style>title</style><text><b>MS4 Real</b> Title</text></Text>
      <Text><style>composer</style><text>Ada</text></Text>
    </VBox>
    <Part>
      <Staff id="1"><defaultClef>G</defaultClef></Staff>
      <Instrument id="piano">
        <longName><font size="11"/>Grand Piano</longName>
        <shortName><font size="10"/>Pno.</shortName>
        <Channel><program value="0"/></Channel>
      </Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>whole</durationType><Note><pitch>60</pitch><tpc>14</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>"#;

        let mscz = build_zip(&[
            ("META-INF/container.xml", container),
            ("score_style.mss", style_mss),
            ("Excerpts/Violin.mscx", excerpt),
            ("MainScore.mscx", main_score),
        ]);

        let mut engine = ScoreEngine::new();
        let meta_json = engine.load_score(&mscz).expect("should skip style_mss and excerpts");
        let meta: ScoreMetadata = serde_json::from_str(&meta_json).unwrap();
        assert_eq!(meta.title, "MS4 Real Title");
        assert_eq!(meta.composer, "Ada");
        assert_eq!(meta.parts[0].name, "Grand Piano");
        assert_eq!(meta.measure_count, 1);
    }

    #[test]
    fn test_mscx_without_score_wrapper() {
        let xml = "\u{FEFF}<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<museScore version=\"3.02\">
  <Part>
    <Staff id=\"1\"/>
    <trackName>Flute</trackName>
  </Part>
  <Staff id=\"1\">
    <Measure>
      <voice>
        <Chord><durationType>quarter</durationType><Note><pitch>72</pitch><tpc>14</tpc></Note></Chord>
        <Chord><durationType>quarter</durationType><Note><pitch>74</pitch><tpc>16</tpc></Note></Chord>
        <Rest><durationType>half</durationType></Rest>
      </voice>
    </Measure>
  </Staff>
</museScore>";

        let mut engine = ScoreEngine::new();
        let meta_json = engine.load_score(xml.as_bytes()).expect("should parse without <Score>");
        let meta: ScoreMetadata = serde_json::from_str(&meta_json).unwrap();
        assert_eq!(meta.parts.len(), 1);
        assert_eq!(meta.parts[0].name, "Flute");
        assert_eq!(meta.measure_count, 1);
    }

    #[test]
    fn test_musicxml_partwise_and_mxl() {
        let mxml = br#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0">
  <work><work-title>MusicXML Waltz</work-title></work>
  <identification><creator type="composer">Test</creator></identification>
  <part-list>
    <score-part id="P1">
      <part-name>Piano</part-name>
      <midi-instrument id="P1-I1"><midi-program>1</midi-program></midi-instrument>
    </score-part>
  </part-list>
  <part id="P1">
    <measure number="1">
      <attributes>
        <divisions>2</divisions>
        <key><fifths>1</fifths></key>
        <time><beats>3</beats><beat-type>4</beat-type></time>
        <staves>2</staves>
        <clef number="1"><sign>G</sign><line>2</line></clef>
        <clef number="2"><sign>F</sign><line>4</line></clef>
      </attributes>
      <direction><sound tempo="120"/></direction>
      <note><pitch><step>G</step><octave>4</octave></pitch><duration>2</duration><type>quarter</type><staff>1</staff></note>
      <note><chord/><pitch><step>B</step><octave>4</octave></pitch><duration>2</duration><type>quarter</type><staff>1</staff></note>
      <note><pitch><step>D</step><octave>5</octave></pitch><duration>4</duration><type>half</type><staff>1</staff></note>
      <backup><duration>6</duration></backup>
      <note><pitch><step>G</step><octave>3</octave></pitch><duration>6</duration><type>half</type><dot/><staff>2</staff></note>
    </measure>
  </part>
</score-partwise>"#;

        let mut engine = ScoreEngine::new();
        let meta_json = engine.load_score(mxml).expect("plain MusicXML failed");
        let meta: ScoreMetadata = serde_json::from_str(&meta_json).unwrap();
        assert_eq!(meta.title, "MusicXML Waltz");
        assert_eq!(meta.composer, "Test");
        assert_eq!(meta.parts.len(), 1);
        assert_eq!(meta.parts[0].staff_count, 2);
        assert!(meta.duration_seconds > 1.0);

        let container = br#"<?xml version="1.0" encoding="UTF-8"?>
<container><rootfiles><rootfile full-path="score.musicxml"/></rootfiles></container>"#;
        let mxl = build_zip(&[
            ("META-INF/container.xml", container),
            ("score.musicxml", mxml),
        ]);
        let mxl_meta_json = engine.load_score(&mxl).expect(".mxl failed");
        let mxl_meta: ScoreMetadata = serde_json::from_str(&mxl_meta_json).unwrap();
        assert_eq!(mxl_meta.title, "MusicXML Waltz");
    }

    #[test]
    fn test_page_mode_layout_and_turn() {
        let p = std::path::Path::new("../../public/samples/chamber-trio.mscz");
        if !p.exists() {
            return;
        }
        let bytes = std::fs::read(p).unwrap();
        let mut engine = ScoreEngine::new();
        engine.load_score(&bytes).expect("chamber-trio load failed");

        for n in [2u32, 4u32, 6u32] {
            let cfg = serde_json::json!({
                "width": 1280, "height": 720,
                "theme": "ConcertIvory",
                "display_mode": "Page",
                "measures_per_screen": n,
                "staff_scale": 1.0,
                "measure_spacing": 1.0,
                "playhead_ratio": 0.28,
                "tempo_multiplier": 1.0,
                "show_header": true,
                "show_part_names": true,
                "show_measure_numbers": true,
                "show_active_highlight": true,
                "show_progress_bar": true,
                "show_dynamics": true
            })
            .to_string();
            engine.set_config(&cfg).unwrap();

            let layout = engine.layout.as_ref().unwrap();
            let total_measures = layout.measure_start_tick.len();
            let expected_pages = (total_measures + n as usize - 1) / n as usize;
            assert_eq!(layout.page_count, expected_pages, "n={n} page_count");
            if n == 4 {
                assert!(
                    layout.measure_lead_pad[0] >= layout.staff_space * 3.8,
                    "m1 lead_pad {} too narrow for time signature (sp={})",
                    layout.measure_lead_pad[0],
                    layout.staff_space
                );
            }

            // Playhead X is monotonically increasing within every page
            for page in 0..layout.page_count {
                let (start_m, end_m) = layout.page_measure_range(page);
                assert!(start_m < end_m);
                let mut prev_x = -1.0f32;
                let t_start = layout.measure_start_tick[start_m];
                let t_end = if end_m < total_measures {
                    layout.measure_start_tick[end_m]
                } else {
                    layout.measure_start_tick[end_m - 1] + layout.measure_duration_tick[end_m - 1]
                };
                for step in 0..20 {
                    let tick = t_start as f64 + (t_end - t_start) as f64 * (step as f64 / 20.0);
                    let x = layout.x_for_tick_f64(tick);
                    assert!(
                        x >= prev_x,
                        "n={n} page={page} non-monotonic playhead at tick {tick}: {prev_x} -> {x}"
                    );
                    prev_x = x;
                }
            }

            // Page turn jumps back to the left edge
            let nu = n as usize;
            if total_measures > nu {
                assert!(
                    layout.measure_beat1_x[nu] < layout.measure_beat1_x[nu - 1],
                    "n={n} page turn did not reset X to left"
                );
            }

            // All chord X coordinates stay inside their measure bounds
            let score = engine.score.as_ref().unwrap();
            for staff in &score.staves {
                for (m_idx, measure) in staff.measures.iter().enumerate() {
                    let left = layout.measure_x[m_idx];
                    let right = left + layout.measure_w[m_idx];
                    for ev in &measure.events {
                        if let crate::model::StaffEvent::Chord { tick, .. } = ev {
                            let nx = layout.note_x_clamped(m_idx, *tick);
                            assert!(
                                nx >= left && nx <= right,
                                "n={n} m={m_idx} note_x_clamped {nx} out of [{left}, {right}]"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_page_mode_cache_and_render() {
        let p = std::path::Path::new("../../public/samples/chamber-trio.mscz");
        if !p.exists() {
            return;
        }
        let bytes = std::fs::read(p).unwrap();
        let mut engine = ScoreEngine::new();
        engine.load_score(&bytes).expect("chamber-trio load failed");

        let make_cfg = |measures: u32, theme: &str| {
            serde_json::json!({
                "width": 1280, "height": 720,
                "theme": theme,
                "display_mode": "Page",
                "measures_per_screen": measures,
                "staff_scale": 1.0,
                "measure_spacing": 1.0,
                "playhead_ratio": 0.28,
                "tempo_multiplier": 1.0,
                "show_header": true,
                "show_part_names": true,
                "show_measure_numbers": true,
                "show_active_highlight": true,
                "show_progress_bar": true,
                "show_dynamics": true
            })
            .to_string()
        };

        engine.set_config(&make_cfg(4, "ConcertIvory")).unwrap();
        engine.render_frame(0.1);
        let p0_a = engine.frame_bytes_slice().to_vec();

        // Moving playhead on same page (uses cached static page) produces different pixels
        engine.render_frame(1.0);
        let p0_b = engine.frame_bytes_slice().to_vec();
        assert_ne!(p0_a, p0_b, "playhead movement should update rendered frame");

        // Page turn to measure 5 produces a different page
        let t_m5 = engine.get_measure_start_time(4) + 0.1;
        engine.render_frame(t_m5);
        let p1 = engine.frame_bytes_slice().to_vec();
        assert_ne!(p0_a, p1, "page turn should render next set of measures");

        // Changing measures_per_screen invalidates cache
        engine.set_config(&make_cfg(2, "ConcertIvory")).unwrap();
        engine.render_frame(0.1);
        let p0_m2 = engine.frame_bytes_slice().to_vec();
        assert_ne!(p0_a, p0_m2, "changing measures_per_screen should update frame");

        // Changing theme invalidates cache
        engine.set_config(&make_cfg(4, "MidnightScore")).unwrap();
        engine.render_frame(0.1);
        let p0_dark = engine.frame_bytes_slice().to_vec();
        assert_ne!(p0_a, p0_dark, "changing theme should update frame");
    }

    #[test]
    fn test_clef_divider_toggle() {
        let p = std::path::Path::new("../../public/samples/nocturne-piano.mscz");
        if !p.exists() {
            return;
        }
        let bytes = std::fs::read(p).unwrap();
        let mut engine = ScoreEngine::new();
        engine.load_score(&bytes).expect("nocturne load failed");

        for mode in ["Page", "Scroll"] {
            let make_cfg = |show_divider: bool| {
                serde_json::json!({
                    "width": 1280, "height": 720,
                    "theme": "ConcertIvory",
                    "display_mode": mode,
                    "measures_per_screen": 4,
                    "staff_scale": 1.0,
                    "measure_spacing": 1.0,
                    "playhead_ratio": 0.28,
                    "tempo_multiplier": 1.0,
                    "show_header": true,
                    "show_part_names": true,
                    "show_measure_numbers": true,
                    "show_active_highlight": true,
                    "show_progress_bar": true,
                    "show_dynamics": true,
                    "show_clef_divider": show_divider
                })
                .to_string()
            };

            engine.set_config(&make_cfg(false)).unwrap();
            engine.render_frame(0.5);
            let without_bar = engine.frame_bytes_slice().to_vec();

            engine.set_config(&make_cfg(true)).unwrap();
            engine.render_frame(0.5);
            let with_bar = engine.frame_bytes_slice().to_vec();

            assert_ne!(
                without_bar, with_bar,
                "show_clef_divider toggle should change pixels in {mode} mode"
            );
        }
    }

    #[test]
    fn test_parse_expressive_markings_mscx_and_musicxml() {
        let mscx = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <Part>
      <Staff id="1"><defaultClef>F</defaultClef></Staff>
      <trackName>Violoncello</trackName>
      <Instrument id="cello"><Channel><program value="42"/></Channel></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <Dynamic><subtype>p</subtype></Dynamic>
          <Spanner type="HairPin"><HairPin><subtype>0</subtype></HairPin><next><location><measures>1</measures></location></next></Spanner>
          <Spanner type="Slur"><Slur/><next><location><fractions>1/2</fractions></location></next></Spanner>
          <Chord><durationType>quarter</durationType><Articulation><subtype>articTenutoBelow</subtype></Articulation><Note><pitch>48</pitch><tpc>14</tpc></Note></Chord>
          <Chord><durationType>quarter</durationType><Articulation><subtype>articAccentBelow</subtype></Articulation><Note><pitch>50</pitch><tpc>16</tpc></Note></Chord>
          <Spanner type="Slur"><prev><location><fractions>-1/2</fractions></location></prev></Spanner>
          <Chord><durationType>quarter</durationType><Articulation><subtype>articStaccatoBelow</subtype></Articulation><Note><pitch>52</pitch><tpc>18</tpc></Note></Chord>
          <Dynamic><subtype>sfz</subtype></Dynamic>
          <Chord><durationType>quarter</durationType><Articulation><subtype>articMarcatoBelow</subtype></Articulation><Note><pitch>55</pitch><tpc>15</tpc></Note></Chord>
          <Spanner type="HairPin"><prev><location><measures>-1</measures></location></prev></Spanner>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Spanner type="Pedal"><Pedal/><next><location><measures>1</measures></location></next></Spanner>
          <Dynamic><subtype>fp</subtype></Dynamic>
          <Chord><durationType>whole</durationType><Note><pitch>43</pitch><tpc>15</tpc></Note></Chord>
          <Spanner type="Pedal"><prev><location><measures>-1</measures></location></prev></Spanner>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>"#;

        let score = parser::parse_score(mscx.as_bytes()).expect("mscx expressive parse failed");
        assert_eq!(score.hairpins.len(), 1);
        assert!(score.hairpins[0].is_crescendo);
        assert_eq!(score.pedal_spans.len(), 1);
        assert!(score.dynamic_points.iter().any(|d| d.is_sfz));
        assert!(score.dynamic_points.iter().any(|d| d.is_fp));
        assert!(score.sound_notes[0].articulation.tenuto);
        assert!(score.sound_notes[0].articulation.slur_start);
        assert!(score.sound_notes[1].articulation.accent);
        assert!(score.sound_notes[2].articulation.staccato);
        assert!(score.sound_notes[2].articulation.slur_end);
        assert!(score.sound_notes[3].articulation.marcato);

        let mxml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0">
  <part-list><score-part id="P1"><part-name>Violin</part-name></score-part></part-list>
  <part id="P1">
    <measure number="1">
      <attributes><divisions>2</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
      <direction><direction-type><dynamics><pp/></dynamics></direction-type></direction>
      <direction><direction-type><wedge type="crescendo"/></direction-type></direction>
      <note><pitch><step>G</step><octave>4</octave></pitch><duration>2</duration><type>quarter</type><notations><slur type="start"/><articulations><tenuto/></articulations></notations></note>
      <note><pitch><step>A</step><octave>4</octave></pitch><duration>2</duration><type>quarter</type><notations><slur type="stop"/><articulations><staccato/></articulations></notations></note>
      <direction><direction-type><wedge type="stop"/></direction-type></direction>
      <direction><direction-type><dynamics><ff/></dynamics></direction-type></direction>
      <note><pitch><step>B</step><octave>4</octave></pitch><duration>4</duration><type>half</type><notations><articulations><accent/></articulations></notations></note>
    </measure>
  </part>
</score-partwise>"#;

        let mx = parser::parse_score(mxml.as_bytes()).expect("musicxml expressive parse failed");
        assert_eq!(mx.hairpins.len(), 1);
        assert!(mx.hairpins[0].is_crescendo);
        assert_eq!(mx.dynamic_points.len(), 2);
        assert!(mx.sound_notes[0].articulation.slur_start);
        assert!(mx.sound_notes[0].articulation.tenuto);
        assert!(mx.sound_notes[1].articulation.slur_end);
        assert!(mx.sound_notes[1].articulation.staccato);
        assert!(mx.sound_notes[2].articulation.accent);
    }

    #[test]
    fn test_expressive_cello_and_violin_dynamics_and_note_ending() {
        let sf_path = std::path::Path::new("../../public/soundfonts/TimGM6mb.sf2");
        if !sf_path.exists() {
            return;
        }
        let sf_bytes = std::fs::read(sf_path).unwrap();

        // Solo Cello: 4-beat sustained G3 crescendo (pp -> ff), then 4-beat sustained D3 ending phrase
        let score_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <Part>
      <Staff id="1"><defaultClef>F</defaultClef></Staff>
      <trackName>Violoncello</trackName>
      <Instrument id="cello"><longName>Cello</longName><Channel><program value="42"/></Channel></Instrument>
    </Part>
    <Part>
      <Staff id="2"><defaultClef>G</defaultClef></Staff>
      <trackName>Violin</trackName>
      <Instrument id="violin"><longName>Violin</longName><Channel><program value="40"/></Channel></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <Tempo><tempo>1.0</tempo></Tempo>
          <TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>
          <Dynamic><subtype>pp</subtype></Dynamic>
          <Spanner type="HairPin"><HairPin><subtype>0</subtype></HairPin><next><location><measures>1</measures></location></next></Spanner>
          <Chord><durationType>whole</durationType><Note><pitch>55</pitch><tpc>15</tpc></Note></Chord>
          <Spanner type="HairPin"><prev><location><measures>-1</measures></location></prev></Spanner>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Dynamic><subtype>f</subtype></Dynamic>
          <Chord><durationType>whole</durationType><Note><pitch>50</pitch><tpc>16</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
    <Staff id="2">
      <Measure>
        <voice>
          <TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>
          <Dynamic><subtype>pp</subtype></Dynamic>
          <Spanner type="HairPin"><HairPin><subtype>0</subtype></HairPin><next><location><measures>1</measures></location></next></Spanner>
          <Chord><durationType>whole</durationType><Note><pitch>67</pitch><tpc>15</tpc></Note></Chord>
          <Spanner type="HairPin"><prev><location><measures>-1</measures></location></prev></Spanner>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Dynamic><subtype>f</subtype></Dynamic>
          <Chord><durationType>whole</durationType><Note><pitch>62</pitch><tpc>16</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>"#;

        let sr = 48_000usize;
        let rms = |l: &[f32], r: &[f32]| -> f32 {
            let sum: f64 = l.iter().zip(r.iter()).map(|(a, b)| (*a as f64) * (*a as f64) + (*b as f64) * (*b as f64)).sum();
            (sum / (l.len().max(1) * 2) as f64).sqrt() as f32
        };

        let mut engine = ScoreEngine::new();
        engine.load_score(score_xml.as_bytes()).unwrap();
        engine.load_soundfont(&sf_bytes).unwrap();

        // Render expressive (8s score + 1.2s reverb tail)
        engine.reset_audio_render(sr as u32);
        let total = (9.2 * sr as f64) as usize;
        let expr_pcm = engine.render_audio_chunk(total);
        let (el, er) = expr_pcm.split_at(total);

        assert!(expr_pcm.iter().all(|s| s.is_finite()));
        let peak = expr_pcm.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.05 && peak <= 0.99, "unexpected peak={peak}");

        // 1. Genuine stereo (chamber spread + stereo hall reverb)
        let stereo_diff: f64 = el.iter().zip(er.iter()).take(sr * 4).map(|(a, b)| (*a - *b).abs() as f64).sum::<f64>() / (sr * 4) as f64;
        assert!(stereo_diff > 1e-4, "expected genuine stereo spread, got {stereo_diff}");

        // 2. Smooth Helmholtz bow attack: first 25ms RMS < 0.25s..0.55s RMS
        let attack_rms = rms(&el[0..sr / 40], &er[0..sr / 40]);
        let settled_rms = rms(&el[sr / 4..sr * 11 / 20], &er[sr / 4..sr * 11 / 20]);
        assert!(
            attack_rms < settled_rms,
            "expected smooth bow attack buildup ({attack_rms} < {settled_rms})"
        );

        // 3. Mid-note crescendo on measure 1 (0..4s): second half louder than first quarter
        let q1_rms = rms(&el[sr / 10..sr], &er[sr / 10..sr]);
        let h2_rms = rms(&el[sr * 2..sr * 38 / 10], &er[sr * 2..sr * 38 / 10]);
        assert!(
            h2_rms > q1_rms * 1.25,
            "expected mid-note crescendo swell ({h2_rms} > 1.25 * {q1_rms})"
        );

        // 4. End-of-note bow taper on final note (4..8s): final 15% quieter than mid sustain
        let m2_mid_rms = rms(&el[sr * 5..sr * 6], &er[sr * 5..sr * 6]);
        let m2_end_rms = rms(&el[sr * 74 / 10..sr * 8], &er[sr * 74 / 10..sr * 8]);
        assert!(
            m2_end_rms < m2_mid_rms * 0.65,
            "expected bowed-string end-of-note taper ({m2_end_rms} < 0.65 * {m2_mid_rms})"
        );

        // 5. Concert hall reverb tail rings smoothly past note end (8.15s..8.55s) and exceeds dry release
        let tail_rms = rms(&el[sr * 815 / 100..sr * 855 / 100], &er[sr * 815 / 100..sr * 855 / 100]);
        assert!(tail_rms > 0.00015, "expected natural hall reverb tail, got {tail_rms}");
        let dry_cfg = serde_json::json!({
            "width": 1280, "height": 720, "theme": "ConcertIvory",
            "display_mode": "Page", "measures_per_screen": 4,
            "staff_scale": 1.0, "measure_spacing": 1.0, "playhead_ratio": 0.28,
            "tempo_multiplier": 1.0, "show_header": true, "show_part_names": true,
            "show_measure_numbers": true, "show_active_highlight": true,
            "show_progress_bar": true, "show_dynamics": true, "show_clef_divider": false,
            "expressive_audio": true, "reverb_amount": 0.0
        }).to_string();
        engine.set_config(&dry_cfg).unwrap();
        engine.reset_audio_render(sr as u32);
        let dry_pcm = engine.render_audio_chunk(total);
        let (dl, dr) = dry_pcm.split_at(total);
        let dry_tail_rms = rms(&dl[sr * 815 / 100..sr * 855 / 100], &dr[sr * 815 / 100..sr * 855 / 100]);
        assert!(
            tail_rms > dry_tail_rms * 1.25,
            "expected hall reverb tail ({tail_rms}) > 1.25 * dry tail ({dry_tail_rms})"
        );

        // 6. Expressive vs Raw produces measurably different audio
        let raw_cfg = serde_json::json!({
            "width": 1280, "height": 720, "theme": "ConcertIvory",
            "display_mode": "Page", "measures_per_screen": 4,
            "staff_scale": 1.0, "measure_spacing": 1.0, "playhead_ratio": 0.28,
            "tempo_multiplier": 1.0, "show_header": true, "show_part_names": true,
            "show_measure_numbers": true, "show_active_highlight": true,
            "show_progress_bar": true, "show_dynamics": true, "show_clef_divider": false,
            "expressive_audio": false, "reverb_amount": 0.0
        }).to_string();
        engine.set_config(&raw_cfg).unwrap();
        engine.reset_audio_render(sr as u32);
        let raw_pcm = engine.render_audio_chunk(sr * 2);
        let diff: f64 = expr_pcm.iter().take(sr * 2).zip(raw_pcm.iter().take(sr * 2)).map(|(a, b)| (*a - *b).abs() as f64).sum::<f64>() / (sr * 2) as f64;
        assert!(diff > 1e-3, "expected expressive audio to differ from raw MIDI");

        // 7. Muting both parts yields silence
        engine.set_part_settings(0, true, true, 0.8, 42).unwrap();
        engine.set_part_settings(1, true, true, 0.8, 40).unwrap();
        engine.reset_audio_render(sr as u32);
        let muted = engine.render_audio_chunk(sr / 2);
        let muted_peak = muted.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(muted_peak < 1e-4, "expected silent output when muted, got {muted_peak}");
    }

    #[test]
    fn test_strings_duo_expressive_showcase() {
        let p = std::path::Path::new("../../public/samples/strings-duo.mscz");
        if !p.exists() {
            return;
        }
        let bytes = std::fs::read(p).unwrap();
        let score = parser::parse_score(&bytes).expect("strings-duo parse failed");
        assert_eq!(score.parts.len(), 2);
        assert_eq!(score.parts[0].gm_program, 40); // Violin
        assert_eq!(score.parts[1].gm_program, 42); // Cello
        assert!(score.hairpins.len() >= 4, "expected >= 4 hairpins, got {}", score.hairpins.len());
        assert!(score.dynamic_points.iter().any(|d| d.is_fp), "expected fp dynamic");
        assert!(score.dynamic_points.iter().any(|d| d.is_sfz), "expected sfz dynamic");
        assert!(score.sound_notes.iter().any(|n| n.articulation.staccato));
        assert!(score.sound_notes.iter().any(|n| n.articulation.tenuto));
        assert!(score.sound_notes.iter().any(|n| n.articulation.accent));
        assert!(score.sound_notes.iter().any(|n| n.articulation.marcato));
        assert!(score.sound_notes.iter().any(|n| n.articulation.slur_start));
        assert!(score.sound_notes.iter().any(|n| n.articulation.slur_end));

        let sf_path = std::path::Path::new("../../public/soundfonts/TimGM6mb.sf2");
        if !sf_path.exists() {
            return;
        }
        let sf_bytes = std::fs::read(sf_path).unwrap();
        let mut engine = ScoreEngine::new();
        engine.load_score(&bytes).unwrap();
        engine.load_soundfont(&sf_bytes).unwrap();

        let sr = 48_000usize;
        engine.reset_audio_render(sr as u32);
        // Render first 12s (covers m.1-2 solo Cello and m.3 Violin entry)
        let n = sr * 12;
        let pcm = engine.render_audio_chunk(n);
        let (l, r) = pcm.split_at(n);

        assert!(pcm.iter().all(|s| s.is_finite()));
        let peak = pcm.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.12 && peak <= 0.99, "unexpected peak={peak}");

        let rms = |a: usize, b: usize| -> f32 {
            let sum: f64 = l[a..b]
                .iter()
                .zip(&r[a..b])
                .map(|(x, y)| (*x as f64) * (*x as f64) + (*y as f64) * (*y as f64))
                .sum();
            (sum / ((b - a).max(1) * 2) as f64).sqrt() as f32
        };

        // Audible solo Cello opening (m.1 ~ 0.2s..2.8s)
        let m1_rms = rms(sr / 5, sr * 28 / 10);
        assert!(m1_rms > 0.015, "expected audible solo Cello opening, got {m1_rms}");

        // Audible Violin entry in m.3 (~6.5s..9.5s)
        let m3_rms = rms(sr * 65 / 10, sr * 95 / 10);
        assert!(m3_rms > 0.015, "expected audible Violin entry in m.3, got {m3_rms}");

        // Genuine stereo separation (Violin left, Cello right)
        let stereo_diff: f64 = l.iter().zip(r.iter()).map(|(a, b)| (*a - *b).abs() as f64).sum::<f64>() / n as f64;
        assert!(stereo_diff > 1e-3, "expected stereo separation, got {stereo_diff}");
    }

    #[test]
    fn test_mscz_export_and_editable_roundtrip() {
        let mut engine = ScoreEngine::new();
        let ed = serde_json::json!({
            "title": "OMR Test & Study",
            "subtitle": "",
            "composer": "Tester",
            "bpm": 96.0,
            "key_sig": 1,
            "time_sig_num": 4,
            "time_sig_den": 4,
            "parts": [{"name": "Violin", "short_name": "Vln.", "gm_program": 40, "is_percussion": false}],
            "staves": [{
                "part_index": 0,
                "clef": "Treble",
                "measures": [
                    {"events": [
                        {"is_rest": false, "duration_type": "Quarter", "dots": 0, "notes": [{"midi_pitch": 67}]},
                        {"is_rest": false, "duration_type": "Quarter", "dots": 0, "notes": [{"midi_pitch": 69}]},
                        {"is_rest": false, "duration_type": "Half", "dots": 0, "notes": [{"midi_pitch": 71}]}
                    ]},
                    {"events": [
                        {"is_rest": false, "duration_type": "Whole", "dots": 0, "notes": [{"midi_pitch": 74}]}
                    ]}
                ]
            }]
        })
        .to_string();

        let meta_json = engine.load_editable_score_json(&ed).expect("load_editable failed");
        let meta: ScoreMetadata = serde_json::from_str(&meta_json).unwrap();
        assert_eq!(meta.title, "OMR Test & Study");
        assert_eq!(meta.composer, "Tester");
        assert_eq!(meta.measure_count, 2);
        assert_eq!(meta.initial_key_sig, 1);
        assert_eq!(meta.parts[0].gm_program, 40);

        let mscx = engine.export_mscx().expect("export_mscx failed");
        let mscz = engine.export_mscz().expect("export_mscz failed");
        assert!(mscx.contains("OMR Test &amp; Study"));

        let reparsed_xml = parser::parse_score(mscx.as_bytes()).expect("reparse mscx failed");
        let reparsed_zip = parser::parse_score(&mscz).expect("reparse mscz failed");
        assert_eq!(reparsed_xml.title, "OMR Test & Study");
        assert_eq!(reparsed_zip.title, "OMR Test & Study");
        assert_eq!(reparsed_zip.sound_notes.len(), 4);
        assert_eq!(reparsed_zip.sound_notes[0].midi_pitch, 67);
        assert_eq!(reparsed_zip.sound_notes[3].midi_pitch, 74);

        // Layout hit-test map works cleanly
        let lmap: serde_json::Value = serde_json::from_str(&engine.get_editor_layout_map(0.0)).unwrap();
        assert_eq!(lmap["events"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn test_omr_scan_engraved_sheet_music_image() {
        // Render a crisp 1-staff 4-measure sheet music frame using our own Leland.otf engraver
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <Part>
      <Staff id="1"><defaultClef>G</defaultClef></Staff>
      <trackName>Flute</trackName>
      <Instrument id="flute"><Channel><program value="73"/></Channel></Instrument>
    </Part>
    <Staff id="1">
      <Measure><voice>
        <TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>
        <Chord><durationType>quarter</durationType><Note><pitch>67</pitch><tpc>15</tpc></Note></Chord>
        <Chord><durationType>quarter</durationType><Note><pitch>69</pitch><tpc>17</tpc></Note></Chord>
        <Chord><durationType>quarter</durationType><Note><pitch>71</pitch><tpc>19</tpc></Note></Chord>
        <Chord><durationType>quarter</durationType><Note><pitch>72</pitch><tpc>14</tpc></Note></Chord>
      </voice></Measure>
      <Measure><voice>
        <Chord><durationType>half</durationType><Note><pitch>74</pitch><tpc>16</tpc></Note></Chord>
        <Chord><durationType>half</durationType><Note><pitch>71</pitch><tpc>19</tpc></Note></Chord>
      </voice></Measure>
      <Measure><voice>
        <Chord><durationType>quarter</durationType><Note><pitch>69</pitch><tpc>17</tpc></Note></Chord>
        <Chord><durationType>quarter</durationType><Note><pitch>67</pitch><tpc>15</tpc></Note></Chord>
        <Chord><durationType>quarter</durationType><Note><pitch>65</pitch><tpc>13</tpc></Note></Chord>
        <Chord><durationType>quarter</durationType><Note><pitch>64</pitch><tpc>18</tpc></Note></Chord>
      </voice></Measure>
      <Measure><voice>
        <Chord><durationType>whole</durationType><Note><pitch>67</pitch><tpc>15</tpc></Note></Chord>
      </voice></Measure>
    </Staff>
  </Score>
</museScore>"#;

        let mut render_eng = ScoreEngine::new();
        let cfg = serde_json::json!({
            "width": 1400, "height": 420, "theme": "StudioCrisp",
            "display_mode": "Page", "measures_per_screen": 4,
            "staff_scale": 1.0, "measure_spacing": 1.0, "playhead_ratio": 0.28,
            "tempo_multiplier": 1.0, "show_header": false, "show_part_names": false,
            "show_measure_numbers": false, "show_active_highlight": false,
            "show_progress_bar": false, "show_dynamics": false, "show_clef_divider": false
        }).to_string();
        render_eng.set_config(&cfg).unwrap();
        render_eng.load_score(xml.as_bytes()).unwrap();
        render_eng.render_frame(0.0);
        let rgba = render_eng.frame_bytes_slice().to_vec();

        let res = recognize_rgba(
            &rgba,
            1400,
            420,
            &OmrOptions {
                threshold: 0.5,
                deskew: false,
                title: "Scan Test".to_string(),
                ..Default::default()
            },
        )
        .expect("OMR recognition failed");
        let stats = &res.stats;
        let staves_det = stats.staves_detected;
        let measures_det = stats.measures_detected;
        let notes_det = stats.notes_detected;
        eprintln!("OMR self-test stats: {:?}", stats);
        assert_eq!(staves_det, 1, "expected 1 staff, got {:?}", stats);
        assert_eq!(measures_det, 4, "expected 4 measures, got {:?}", stats);
        assert!(notes_det >= 9, "expected >=9 detected notes out of 11, got {:?}", stats);

        // Verify converted score exports to valid .mscz and re-parses
        let score = editable_to_score(&res.score);
        let mscz = score_to_mscz(&score).expect("OMR score_to_mscz failed");
        let reparsed = parser::parse_score(&mscz).expect("OMR mscz reparse failed");
        assert_eq!(reparsed.title, "Scan Test");
        assert!(!reparsed.sound_notes.is_empty());
    }

    #[test]
    fn test_omr_ignores_non_score_pages() {
        let w = 1000usize;
        let h = 420usize;
        let opts = OmrOptions {
            threshold: 0.5,
            deskew: false,
            title: "Cover".to_string(),
            ..Default::default()
        };
        let fill_rect = |buf: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize| {
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let i = (y * w + x) * 4;
                    buf[i] = 20;
                    buf[i + 1] = 20;
                    buf[i + 2] = 20;
                    buf[i + 3] = 255;
                }
            }
        };

        // 1. Blank white page
        let blank = vec![255u8; w * h * 4];
        assert!(recognize_rgba(&blank, w as u32, h as u32, &opts).is_err(), "blank page should be ignored");

        // 2. Simulated cover/TOC text page (5 evenly spaced broken rows resembling lines of text)
        let mut text_cover = vec![255u8; w * h * 4];
        for row in 0..5 {
            let y = 120 + row * 28;
            let mut x = 100usize;
            while x + 28 < 900 {
                fill_rect(&mut text_cover, x, y, x + 22, y + 3);
                x += 34; // 12px gaps between "words/letters"
            }
        }
        assert!(recognize_rgba(&text_cover, w as u32, h as u32, &opts).is_err(), "text cover page should be ignored");

        // 3. Centered decorative title rules with varying widths (misaligned endpoints)
        let mut deco_rules = vec![255u8; w * h * 4];
        for (row, half_w) in [380usize, 260, 400, 240, 360].iter().enumerate() {
            let y = 120 + row * 22;
            fill_rect(&mut deco_rules, 500 - half_w, y, 500 + half_w, y + 2);
        }
        assert!(recognize_rgba(&deco_rules, w as u32, h as u32, &opts).is_err(), "decorative rule cover should be ignored");

        // 4. Five empty continuous aligned horizontal lines with no notes/rests
        let mut empty_lines = vec![255u8; w * h * 4];
        for row in 0..5 {
            let y = 140 + row * 20;
            fill_rect(&mut empty_lines, 80, y, 920, y + 2);
        }
        assert!(recognize_rgba(&empty_lines, w as u32, h as u32, &opts).is_err(), "empty staff/ruled page should be ignored");
    }

    #[test]
    fn test_single_note_measure_placed_at_start_even_with_staff_drift() {
        use crate::model::{BarlineType, ClefType, DisplayMode, DurationType, Measure, NoteArticulation, NoteEvent, Part, RenderConfig, Score, Staff, StaffEvent};
        use crate::mscz_export::{EditableEvent, EditableMeasure, EditableNote, EditablePart, EditableScore, EditableStaff};

        // Case 1: editable_to_score aligns staff durations so measure 1's single note in staff 1
        // starts at beat 1 even when measure 0 in staff 1 overflowed (5 quarters in 4/4).
        let q = |p: u8| EditableEvent {
            is_rest: false,
            duration_type: DurationType::Quarter,
            dots: 0,
            is_measure_rest: false,
            notes: vec![EditableNote { midi_pitch: p, explicit_accidental: None, tie_start: false, tie_stop: false }],
        };
        let w = |p: u8| EditableEvent {
            is_rest: false,
            duration_type: DurationType::Whole,
            dots: 0,
            is_measure_rest: false,
            notes: vec![EditableNote { midi_pitch: p, explicit_accidental: None, tie_start: false, tie_stop: false }],
        };
        let ed = EditableScore {
            title: "Drift".to_string(),
            subtitle: String::new(),
            composer: String::new(),
            bpm: 100.0,
            key_sig: 0,
            time_sig_num: 4,
            time_sig_den: 4,
            parts: vec![EditablePart {
                name: "Piano".to_string(),
                short_name: "Pno.".to_string(),
                gm_program: 0,
                is_percussion: false,
            }],
            staves: vec![
                EditableStaff {
                    part_index: 0,
                    clef: ClefType::Treble,
                    measures: vec![
                        EditableMeasure { events: vec![q(60), q(62), q(64), q(65)] },
                        EditableMeasure { events: vec![q(67)] },
                        EditableMeasure { events: vec![w(72)] },
                    ],
                },
                EditableStaff {
                    part_index: 0,
                    clef: ClefType::Bass,
                    measures: vec![
                        EditableMeasure { events: vec![q(48), q(48), q(48), q(48), q(48)] },
                        EditableMeasure { events: vec![w(43)] },
                        EditableMeasure { events: vec![w(48)] },
                    ],
                },
            ],
        };
        let aligned = editable_to_score(&ed);
        assert_eq!(aligned.staves[0].measures[1].start_tick, aligned.staves[1].measures[1].start_tick);
        assert_eq!(aligned.staves[0].measures[2].start_tick, aligned.staves[1].measures[2].start_tick);

        // Case 2: even for an already-misaligned Score (simulating drifted .mscx / MusicXML),
        // note_x_in_measure places every measure's single note cleanly at measure_beat1_x[m_idx].
        let make_note = |p: u8| NoteEvent {
            midi_pitch: p,
            tpc: 14,
            diatonic_pos: 28,
            accidental_from_tpc: 0,
            explicit_accidental: None,
            tie_start: false,
            tie_stop: false,
            velocity: 80,
            is_percussion_cross: false,
            articulation: NoteArticulation::default(),
        };
        let make_meas = |idx: usize, start: u32, dur: u32, p: u8| Measure {
            index: idx,
            start_tick: start,
            duration_ticks: dur,
            time_sig: if idx == 0 { Some((4, 4)) } else { None },
            key_sig: if idx == 0 { Some(0) } else { None },
            clef_changes: Vec::new(),
            events: vec![StaffEvent::Chord {
                tick: start,
                duration_ticks: dur,
                duration_type: DurationType::Quarter,
                dots: 0,
                voice: 0,
                is_grace: false,
                notes: vec![make_note(p)],
                stem_dir: 0,
            }],
            dynamics: Vec::new(),
            has_start_repeat: false,
            has_end_repeat: false,
            barline_type: BarlineType::Normal,
        };
        let drifted_score = Score {
            title: "Drifted".to_string(),
            subtitle: String::new(),
            composer: String::new(),
            division: 480,
            parts: vec![Part {
                index: 0,
                name: "Piano".to_string(),
                short_name: "Pno.".to_string(),
                staff_indices: vec![0, 1],
                gm_program: 0,
                bank_msb: 0,
                bank_lsb: 0,
                volume: 0.8,
                pan: 0.5,
                is_percussion: false,
                visible: true,
                muted: false,
            }],
            staves: vec![
                Staff { id: 1, part_index: 0, initial_clef: ClefType::Treble, measures: vec![make_meas(0, 0, 1920, 60), make_meas(1, 1920, 1920, 64)] },
                // Staff 1 intentionally drifted forward by a full measure (start_tick = 3840 instead of 1920)
                Staff { id: 2, part_index: 0, initial_clef: ClefType::Bass, measures: vec![make_meas(0, 0, 3840, 48), make_meas(1, 3840, 1920, 43)] },
            ],
            tempo_events: vec![model::TempoEvent { tick: 0, bpm: 120.0 }],
            total_ticks: 5760,
            total_seconds: 6.0,
            sound_notes: Vec::new(),
            ties: Vec::new(),
            hairpins: Vec::new(),
            dynamic_points: Vec::new(),
            pedal_spans: Vec::new(),
        };

        for mode in [DisplayMode::Page, DisplayMode::Scroll] {
            let mut cfg = RenderConfig::default();
            cfg.display_mode = mode;
            cfg.measures_per_screen = 2;
            let layout = ScoreLayout::build(&drifted_score, &cfg);
            let m1 = &drifted_score.staves[1].measures[1];
            let StaffEvent::Chord { tick, .. } = &m1.events[0] else { panic!("expected chord") };
            let nx = layout.note_x_in_measure(1, *tick, m1.start_tick, m1.duration_ticks);
            assert!(
                (nx - layout.measure_beat1_x[1]).abs() < 0.01,
                "mode={mode:?}: expected single note at beat 1 ({}), got {nx}",
                layout.measure_beat1_x[1]
            );
        }
    }
}
