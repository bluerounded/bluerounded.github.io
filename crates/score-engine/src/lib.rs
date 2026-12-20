pub mod audio;
pub mod glyphs;
pub mod layout;
pub mod model;
pub mod parser;
pub mod renderer;

use wasm_bindgen::prelude::*;

use crate::audio::AudioEngine;
use crate::layout::ScoreLayout;
use crate::model::{PartSummary, RenderConfig, Score, ScoreMetadata};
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
            self.audio
                .reset_render(score, sample_rate, self.config.tempo_multiplier);
        }
    }

    pub fn render_audio_chunk(&mut self, num_frames: usize) -> Vec<f32> {
        if self.score.is_none() || num_frames == 0 {
            return vec![0.0; num_frames * 2];
        }
        self.audio.render_chunk(num_frames)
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
}
