use std::collections::HashMap;
use fontdue::{Font, FontSettings, Metrics};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

const FONT_SERIF: &[u8] = include_bytes!("../assets/DejaVuSerif.ttf");
const FONT_SERIF_BOLD: &[u8] = include_bytes!("../assets/DejaVuSerif-Bold.ttf");
const FONT_SANS: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");
const FONT_MUSIC: &[u8] = include_bytes!("../assets/Leland.otf");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontId {
    Serif,
    SerifBold,
    Sans,
    Music,
}

pub struct GlyphCache {
    serif: Font,
    serif_bold: Font,
    sans: Font,
    music: Font,
    cache: HashMap<(FontId, char, u32), (Metrics, Vec<u8>)>,
}

impl GlyphCache {
    pub fn new() -> Self {
        Self {
            serif: Font::from_bytes(FONT_SERIF, FontSettings::default())
                .expect("failed to load DejaVuSerif"),
            serif_bold: Font::from_bytes(FONT_SERIF_BOLD, FontSettings::default())
                .expect("failed to load DejaVuSerif-Bold"),
            sans: Font::from_bytes(FONT_SANS, FontSettings::default())
                .expect("failed to load DejaVuSans"),
            music: Font::from_bytes(FONT_MUSIC, FontSettings::default())
                .expect("failed to load Leland.otf"),
            cache: HashMap::with_capacity(512),
        }
    }

    fn font(&self, id: FontId) -> &Font {
        match id {
            FontId::Serif => &self.serif,
            FontId::SerifBold => &self.serif_bold,
            FontId::Sans => &self.sans,
            FontId::Music => &self.music,
        }
    }

    #[cfg(test)]
    fn get_or_rasterize(&mut self, font_id: FontId, ch: char, size_px: f32) -> (Metrics, &[u8]) {
        let size_key = (size_px * 2.0).round().max(2.0) as u32;
        let raster_size = size_key as f32 * 0.5;
        let key = (font_id, ch, size_key);
        if !self.cache.contains_key(&key) {
            let (metrics, bitmap) = self.font(font_id).rasterize(ch, raster_size);
            if self.cache.len() > 2048 {
                self.cache.clear();
            }
            self.cache.insert(key, (metrics, bitmap));
        }
        let entry = self.cache.get(&key).unwrap();
        (entry.0, entry.1.as_slice())
    }

    #[cfg(test)]
    pub fn has_rasterized_music_glyph(&mut self, ch: char, size_px: f32) -> bool {
        let (metrics, bitmap) = self.get_or_rasterize(FontId::Music, ch, size_px);
        metrics.width > 0 && metrics.height > 0 && bitmap.iter().any(|&b| b > 0)
    }

    pub fn measure_text(&self, font_id: FontId, text: &str, size_px: f32) -> f32 {
        let font = self.font(font_id);
        let mut width = 0.0f32;
        for ch in text.chars() {
            let m = font.metrics(ch, size_px);
            width += m.advance_width;
        }
        width
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        pixmap: &mut Pixmap,
        font_id: FontId,
        text: &str,
        x: f32,
        baseline_y: f32,
        size_px: f32,
        color: Color,
    ) {
        if size_px <= 1.0 || text.is_empty() {
            return;
        }
        let size_key = (size_px * 2.0).round().max(2.0) as u32;
        let raster_size = size_key as f32 * 0.5;
        let pw = pixmap.width() as i32;
        let ph = pixmap.height() as i32;
        let cr = (color.red() * 255.0).round() as f32;
        let cg = (color.green() * 255.0).round() as f32;
        let cb = (color.blue() * 255.0).round() as f32;
        let ca = color.alpha();

        let mut cursor_x = x;
        for ch in text.chars() {
            let key = (font_id, ch, size_key);
            if !self.cache.contains_key(&key) {
                let (metrics, bitmap) = self.font(font_id).rasterize(ch, raster_size);
                if self.cache.len() > 2048 {
                    self.cache.clear();
                }
                self.cache.insert(key, (metrics, bitmap));
            }
            let (metrics, bitmap) = self.cache.get(&key).unwrap();
            let gx = cursor_x.round() as i32 + metrics.xmin;
            let gy = baseline_y.round() as i32 - metrics.height as i32 - metrics.ymin;
            blit_glyph(pixmap.data_mut(), pw, ph, gx, gy, metrics.width, metrics.height, bitmap, cr, cg, cb, ca);
            cursor_x += metrics.advance_width;
        }
    }

    /// Render a single SMuFL music glyph from `Leland.otf` at standard SMuFL scale (`1 em = 4 * sp`).
    /// `origin_y` aligns with the glyph's font Y-origin `0` (e.g. G4 line for Treble clef, F3 line for Bass clef).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_music_glyph(
        &mut self,
        pixmap: &mut Pixmap,
        ch: char,
        x: f32,
        origin_y: f32,
        sp: f32,
        center_x: bool,
        color: Color,
    ) {
        let size_px = (sp * 4.0).max(4.0);
        let size_key = (size_px * 2.0).round().max(2.0) as u32;
        let raster_size = size_key as f32 * 0.5;
        let key = (FontId::Music, ch, size_key);
        if !self.cache.contains_key(&key) {
            let (metrics, bitmap) = self.music.rasterize(ch, raster_size);
            if self.cache.len() > 2048 {
                self.cache.clear();
            }
            self.cache.insert(key, (metrics, bitmap));
        }
        let (metrics, bitmap) = self.cache.get(&key).unwrap();
        let gx = if center_x {
            (x - metrics.width as f32 * 0.5).round() as i32
        } else {
            x.round() as i32 + metrics.xmin
        };
        let gy = origin_y.round() as i32 - metrics.height as i32 - metrics.ymin;

        let pw = pixmap.width() as i32;
        let ph = pixmap.height() as i32;
        let cr = (color.red() * 255.0).round() as f32;
        let cg = (color.green() * 255.0).round() as f32;
        let cb = (color.blue() * 255.0).round() as f32;
        let ca = color.alpha();

        blit_glyph(pixmap.data_mut(), pw, ph, gx, gy, metrics.width, metrics.height, bitmap, cr, cg, cb, ca);
    }

    /// Render a centered horizontal sequence of SMuFL digits (e.g., `12` in `12/8` time signature).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_music_digits_center(
        &mut self,
        pixmap: &mut Pixmap,
        num: u32,
        center_x: f32,
        origin_y: f32,
        sp: f32,
        color: Color,
    ) {
        let size_px = (sp * 4.0).max(4.0);
        let s = num.to_string();
        let glyphs: Vec<char> = s
            .chars()
            .filter_map(|c| c.to_digit(10).and_then(|d| char::from_u32(0xE080 + d)))
            .collect();
        if glyphs.is_empty() {
            return;
        }
        let mut total_w = 0.0f32;
        for &ch in &glyphs {
            total_w += self.music.metrics(ch, size_px).advance_width;
        }
        let mut cursor_x = center_x - total_w * 0.5;
        for ch in glyphs {
            let adv = self.music.metrics(ch, size_px).advance_width;
            self.draw_music_glyph(pixmap, ch, cursor_x, origin_y, sp, false, color);
            cursor_x += adv;
        }
    }

    pub fn draw_text_right(
        &mut self,
        pixmap: &mut Pixmap,
        font_id: FontId,
        text: &str,
        right_x: f32,
        baseline_y: f32,
        size_px: f32,
        color: Color,
    ) {
        let w = self.measure_text(font_id, text, size_px);
        self.draw_text(pixmap, font_id, text, right_x - w, baseline_y, size_px, color);
    }

    pub fn draw_text_center(
        &mut self,
        pixmap: &mut Pixmap,
        font_id: FontId,
        text: &str,
        center_x: f32,
        baseline_y: f32,
        size_px: f32,
        color: Color,
    ) {
        let w = self.measure_text(font_id, text, size_px);
        self.draw_text(
            pixmap,
            font_id,
            text,
            center_x - w * 0.5,
            baseline_y,
            size_px,
            color,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_glyph(
    data: &mut [u8],
    pw: i32,
    ph: i32,
    gx: i32,
    gy: i32,
    gw: usize,
    gh: usize,
    bitmap: &[u8],
    cr: f32,
    cg: f32,
    cb: f32,
    ca: f32,
) {
    for row in 0..gh {
        let py = gy + row as i32;
        if py < 0 || py >= ph {
            continue;
        }
        let src_row = row * gw;
        let dst_row = (py as usize) * (pw as usize) * 4;
        for col in 0..gw {
            let px = gx + col as i32;
            if px < 0 || px >= pw {
                continue;
            }
            let cov = bitmap[src_row + col];
            if cov == 0 {
                continue;
            }
            let a = (cov as f32 / 255.0) * ca;
            let inv = 1.0 - a;
            let idx = dst_row + (px as usize) * 4;
            data[idx] = (cr * a + data[idx] as f32 * inv).round().min(255.0) as u8;
            data[idx + 1] = (cg * a + data[idx + 1] as f32 * inv).round().min(255.0) as u8;
            data[idx + 2] = (cb * a + data[idx + 2] as f32 * inv).round().min(255.0) as u8;
            data[idx + 3] = 255;
        }
    }
}

fn fill_paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color);
    p.anti_alias = true;
    p
}

fn stroke_style(width: f32, cap: LineCap) -> Stroke {
    Stroke {
        width: width.max(0.75),
        line_cap: cap,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

/// Draw a classic filled tilted oval notehead centered at `(cx, cy)`.
pub fn draw_notehead_filled(pixmap: &mut Pixmap, cx: f32, cy: f32, sp: f32, color: Color) {
    let rx = sp * 0.64;
    let ry = sp * 0.44;
    let mut pb = PathBuilder::new();
    let k = 0.5522848;
    pb.move_to(0.0, -ry);
    pb.cubic_to(rx * k, -ry, rx, -ry * k, rx, 0.0);
    pb.cubic_to(rx, ry * k, rx * k, ry, 0.0, ry);
    pb.cubic_to(-rx * k, ry, -rx, ry * k, -rx, 0.0);
    pb.cubic_to(-rx, -ry * k, -rx * k, -ry, 0.0, -ry);
    pb.close();
    if let Some(path) = pb.finish() {
        let tf = Transform::from_rotate(-21.0).post_translate(cx, cy);
        pixmap.fill_path(&path, &fill_paint(color), FillRule::Winding, tf, None);
    }
}

/// Draw an X notehead for hi-hat / cymbals on percussion staff.
pub fn draw_notehead_cross(pixmap: &mut Pixmap, cx: f32, cy: f32, sp: f32, color: Color) {
    let r = sp * 0.46;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - r, cy - r);
    pb.line_to(cx + r, cy + r);
    pb.move_to(cx - r, cy + r);
    pb.line_to(cx + r, cy - r);
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(
            &path,
            &fill_paint(color),
            &stroke_style(sp * 0.16, LineCap::Round),
            Transform::identity(),
            None,
        );
    }
}

/// Draw a hollow tilted oval notehead (half note) centered at `(cx, cy)`.
pub fn draw_notehead_half(pixmap: &mut Pixmap, cx: f32, cy: f32, sp: f32, color: Color) {
    let rx = sp * 0.65;
    let ry = sp * 0.45;
    let ix = sp * 0.50;
    let iy = sp * 0.22;
    let k = 0.5522848;
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, -ry);
    pb.cubic_to(rx * k, -ry, rx, -ry * k, rx, 0.0);
    pb.cubic_to(rx, ry * k, rx * k, ry, 0.0, ry);
    pb.cubic_to(-rx * k, ry, -rx, ry * k, -rx, 0.0);
    pb.cubic_to(-rx, -ry * k, -rx * k, -ry, 0.0, -ry);
    pb.close();
    pb.move_to(0.0, -iy);
    pb.cubic_to(-ix * k, -iy, -ix, -iy * k, -ix, 0.0);
    pb.cubic_to(-ix, iy * k, -ix * k, iy, 0.0, iy);
    pb.cubic_to(ix * k, iy, ix, iy * k, ix, 0.0);
    pb.cubic_to(ix, -iy * k, ix * k, -iy, 0.0, -iy);
    pb.close();
    if let Some(path) = pb.finish() {
        let tf = Transform::from_rotate(-21.0).post_translate(cx, cy);
        pixmap.fill_path(&path, &fill_paint(color), FillRule::EvenOdd, tf, None);
    }
}

/// Draw a whole notehead centered at `(cx, cy)`.
pub fn draw_notehead_whole(pixmap: &mut Pixmap, cx: f32, cy: f32, sp: f32, color: Color) {
    let rx = sp * 0.78;
    let ry = sp * 0.49;
    let ix = sp * 0.36;
    let iy = sp * 0.33;
    let k = 0.5522848;
    let angle = 28.0f32.to_radians();
    let (sa, ca) = angle.sin_cos();
    let r = |x: f32, y: f32| (cx + x * ca - y * sa, cy + x * sa + y * ca);

    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - ry);
    pb.cubic_to(cx + rx * k, cy - ry, cx + rx, cy - ry * k, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + ry * k, cx + rx * k, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - rx * k, cy + ry, cx - rx, cy + ry * k, cx - rx, cy);
    pb.cubic_to(cx - rx, cy - ry * k, cx - rx * k, cy - ry, cx, cy - ry);
    pb.close();

    let (x0, y0) = r(0.0, -iy);
    let (c1x, c1y) = r(-ix * k, -iy);
    let (c2x, c2y) = r(-ix, -iy * k);
    let (x1, y1) = r(-ix, 0.0);
    let (c3x, c3y) = r(-ix, iy * k);
    let (c4x, c4y) = r(-ix * k, iy);
    let (x2, y2) = r(0.0, iy);
    let (c5x, c5y) = r(ix * k, iy);
    let (c6x, c6y) = r(ix, iy * k);
    let (x3, y3) = r(ix, 0.0);
    let (c7x, c7y) = r(ix, -iy * k);
    let (c8x, c8y) = r(ix * k, -iy);

    pb.move_to(x0, y0);
    pb.cubic_to(c1x, c1y, c2x, c2y, x1, y1);
    pb.cubic_to(c3x, c3y, c4x, c4y, x2, y2);
    pb.cubic_to(c5x, c5y, c6x, c6y, x3, y3);
    pb.cubic_to(c7x, c7y, c8x, c8y, x0, y0);
    pb.close();

    if let Some(path) = pb.finish() {
        pixmap.fill_path(
            &path,
            &fill_paint(color),
            FillRule::EvenOdd,
            Transform::identity(),
            None,
        );
    }
}

/// Draw a glowing soft halo ring behind an active notehead.
pub fn draw_active_halo(pixmap: &mut Pixmap, cx: f32, cy: f32, sp: f32, color: Color) {
    let base_a = color.alpha();
    for (scale, mult) in [(1.85f32, 0.16f32), (1.35f32, 0.28f32)] {
        let rx = sp * 0.72 * scale;
        let ry = sp * 0.56 * scale;
        let k = 0.5522848;
        let mut pb = PathBuilder::new();
        pb.move_to(cx, cy - ry);
        pb.cubic_to(cx + rx * k, cy - ry, cx + rx, cy - ry * k, cx + rx, cy);
        pb.cubic_to(cx + rx, cy + ry * k, cx + rx * k, cy + ry, cx, cy + ry);
        pb.cubic_to(cx - rx * k, cy + ry, cx - rx, cy + ry * k, cx - rx, cy);
        pb.cubic_to(cx - rx, cy - ry * k, cx - rx * k, cy - ry, cx, cy - ry);
        pb.close();
        if let Some(path) = pb.finish() {
            let mut c = color;
            c.set_alpha(base_a * mult);
            pixmap.fill_path(&path, &fill_paint(c), FillRule::Winding, Transform::identity(), None);
        }
    }
}

/// Draw a sloped beam polygon between `(x1, y1)` and `(x2, y2)`.
pub fn draw_beam(
    pixmap: &mut Pixmap,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    thickness: f32,
    stem_up: bool,
    color: Color,
) {
    let dy = if stem_up { thickness } else { -thickness };
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    pb.line_to(x2, y2 + dy);
    pb.line_to(x1, y1 + dy);
    pb.close();
    if let Some(path) = pb.finish() {
        pixmap.fill_path(&path, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

/// Draw a grand-staff curly brace spanning `top_y..bottom_y`, pointing left at `x`.
pub fn draw_brace(pixmap: &mut Pixmap, x: f32, top_y: f32, bottom_y: f32, width: f32, color: Color) {
    let mid_y = (top_y + bottom_y) * 0.5;
    let h = (bottom_y - top_y) * 0.5;
    let mut pb = PathBuilder::new();
    pb.move_to(x + width * 0.85, top_y);
    pb.cubic_to(
        x - width * 0.20,
        top_y + h * 0.08,
        x + width * 0.72,
        mid_y - h * 0.24,
        x - width * 0.22,
        mid_y,
    );
    pb.cubic_to(
        x + width * 0.72,
        mid_y + h * 0.24,
        x - width * 0.20,
        bottom_y - h * 0.08,
        x + width * 0.85,
        bottom_y,
    );
    pb.cubic_to(
        x + width * 0.12,
        bottom_y - h * 0.10,
        x + width * 0.96,
        mid_y + h * 0.24,
        x + width * 0.06,
        mid_y,
    );
    pb.cubic_to(
        x + width * 0.96,
        mid_y - h * 0.24,
        x + width * 0.12,
        top_y + h * 0.10,
        x + width * 0.85,
        top_y,
    );
    pb.close();
    if let Some(p) = pb.finish() {
        pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

/// Draw a tapered tie arc connecting `(x1, y)` to `(x2, y)`.
pub fn draw_tie_arc(
    pixmap: &mut Pixmap,
    x1: f32,
    x2: f32,
    y: f32,
    sp: f32,
    curve_up: bool,
    color: Color,
) {
    let span = (x2 - x1).abs();
    if span < 3.0 {
        return;
    }
    let dir = if curve_up { -1.0f32 } else { 1.0f32 };
    let arch = (span * 0.14).clamp(sp * 0.55, sp * 1.55);
    let thick = sp * 0.20;
    let mx1 = x1 + span * 0.25;
    let mx2 = x2 - span * 0.25;

    let mut pb = PathBuilder::new();
    pb.move_to(x1, y);
    pb.cubic_to(mx1, y + dir * arch, mx2, y + dir * arch, x2, y);
    pb.cubic_to(
        mx2,
        y + dir * (arch - thick),
        mx1,
        y + dir * (arch - thick),
        x1,
        y,
    );
    pb.close();
    if let Some(p) = pb.finish() {
        pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}
