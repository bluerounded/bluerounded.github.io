use std::collections::HashMap;
use fontdue::{Font, FontSettings, Metrics};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

const FONT_SERIF: &[u8] = include_bytes!("../assets/DejaVuSerif.ttf");
const FONT_SERIF_BOLD: &[u8] = include_bytes!("../assets/DejaVuSerif-Bold.ttf");
const FONT_SANS: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontId {
    Serif,
    SerifBold,
    Sans,
}

pub struct GlyphCache {
    serif: Font,
    serif_bold: Font,
    sans: Font,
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
            cache: HashMap::with_capacity(512),
        }
    }

    fn font(&self, id: FontId) -> &Font {
        match id {
            FontId::Serif => &self.serif,
            FontId::SerifBold => &self.serif_bold,
            FontId::Sans => &self.sans,
        }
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

            let data = pixmap.data_mut();
            for row in 0..metrics.height {
                let py = gy + row as i32;
                if py < 0 || py >= ph {
                    continue;
                }
                let src_row = row * metrics.width;
                let dst_row = (py as usize) * (pw as usize) * 4;
                for col in 0..metrics.width {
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
            cursor_x += metrics.advance_width;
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
    // Outer clockwise
    pb.move_to(0.0, -ry);
    pb.cubic_to(rx * k, -ry, rx, -ry * k, rx, 0.0);
    pb.cubic_to(rx, ry * k, rx * k, ry, 0.0, ry);
    pb.cubic_to(-rx * k, ry, -rx, ry * k, -rx, 0.0);
    pb.cubic_to(-rx, -ry * k, -rx * k, -ry, 0.0, -ry);
    pb.close();
    // Inner counter-clockwise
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

/// Draw a Treble (G) clef centered horizontally at `cx` with staff top line at `top_y`.
pub fn draw_treble_clef(pixmap: &mut Pixmap, cx: f32, top_y: f32, sp: f32, color: Color) {
    let s = sp;
    let g_y = top_y + s * 3.0; // G4 line
    let mut pb = PathBuilder::new();
    // Classic continuous stylized G-clef spine and curl
    pb.move_to(cx - s * 0.10, g_y + s * 0.18);
    pb.cubic_to(
        cx - s * 0.58,
        g_y + s * 0.08,
        cx - s * 0.55,
        g_y - s * 0.65,
        cx + s * 0.08,
        g_y - s * 0.72,
    );
    pb.cubic_to(
        cx + s * 0.72,
        g_y - s * 0.78,
        cx + s * 0.85,
        g_y + s * 0.10,
        cx + s * 0.42,
        g_y + s * 0.68,
    );
    pb.cubic_to(
        cx - s * 0.05,
        g_y + s * 1.18,
        cx - s * 0.92,
        g_y + s * 0.95,
        cx - s * 0.95,
        g_y - s * 0.02,
    );
    pb.cubic_to(
        cx - s * 0.98,
        g_y - s * 1.12,
        cx + s * 0.62,
        g_y - s * 2.15,
        cx + s * 0.64,
        top_y - s * 0.55,
    );
    pb.cubic_to(
        cx + s * 0.65,
        top_y - s * 1.35,
        cx + s * 0.18,
        top_y - s * 1.48,
        cx + s * 0.04,
        top_y - s * 0.90,
    );
    pb.cubic_to(
        cx - s * 0.12,
        top_y - s * 0.12,
        cx + s * 0.25,
        top_y + s * 3.85,
        cx + s * 0.28,
        top_y + s * 4.78,
    );
    pb.cubic_to(
        cx + s * 0.30,
        top_y + s * 5.45,
        cx - s * 0.36,
        top_y + s * 5.65,
        cx - s * 0.62,
        top_y + s * 5.20,
    );
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(
            &path,
            &fill_paint(color),
            &stroke_style(s * 0.20, LineCap::Round),
            Transform::identity(),
            None,
        );
    }
    // Terminal dot at bottom curl
    let mut dot = PathBuilder::new();
    let dx = cx - s * 0.62;
    let dy = top_y + s * 5.14;
    let dr = s * 0.23;
    dot.push_circle(dx, dy, dr);
    if let Some(p) = dot.finish() {
        pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

/// Draw a Bass (F) clef centered horizontally at `cx` with staff top line at `top_y`.
pub fn draw_bass_clef(pixmap: &mut Pixmap, cx: f32, top_y: f32, sp: f32, color: Color) {
    let s = sp;
    let f_y = top_y + s * 1.0; // F3 line
    let mut pb = PathBuilder::new();
    pb.move_to(cx - s * 0.66, f_y + s * 0.06);
    pb.cubic_to(
        cx - s * 0.72,
        f_y - s * 0.92,
        cx + s * 0.62,
        f_y - s * 1.18,
        cx + s * 0.68,
        f_y + s * 0.02,
    );
    pb.cubic_to(
        cx + s * 0.74,
        f_y + s * 1.25,
        cx - s * 0.08,
        f_y + s * 2.25,
        cx - s * 0.78,
        f_y + s * 2.75,
    );
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(
            &path,
            &fill_paint(color),
            &stroke_style(s * 0.26, LineCap::Round),
            Transform::identity(),
            None,
        );
    }
    // Bulb dot on the F line + two colon dots straddling the F line
    let mut dots = PathBuilder::new();
    dots.push_circle(cx - s * 0.56, f_y + s * 0.08, s * 0.34);
    dots.push_circle(cx + s * 1.05, f_y - s * 0.45, s * 0.20);
    dots.push_circle(cx + s * 1.05, f_y + s * 0.48, s * 0.20);
    if let Some(path) = dots.finish() {
        pixmap.fill_path(&path, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

/// Draw an Alto or Tenor C-clef centered around `center_y` (middle line for Alto, 4th line for Tenor).
pub fn draw_c_clef(pixmap: &mut Pixmap, cx: f32, center_y: f32, sp: f32, color: Color) {
    let s = sp;
    // Left thick bar
    let mut rect1 = PathBuilder::new();
    rect1.push_rect(tiny_skia::Rect::from_xywh(cx - s * 0.90, center_y - s * 2.0, s * 0.34, s * 4.0).unwrap());
    if let Some(p) = rect1.finish() {
        pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
    }
    // Thin bar
    let mut rect2 = PathBuilder::new();
    rect2.push_rect(tiny_skia::Rect::from_xywh(cx - s * 0.40, center_y - s * 2.0, s * 0.14, s * 4.0).unwrap());
    if let Some(p) = rect2.finish() {
        pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
    }
    // Upper & lower curved wings
    let mut wings = PathBuilder::new();
    wings.move_to(cx - s * 0.24, center_y - s * 0.12);
    wings.cubic_to(cx + s * 0.15, center_y - s * 0.45, cx + s * 0.10, center_y - s * 1.80, cx + s * 0.56, center_y - s * 1.86);
    wings.cubic_to(cx + s * 1.00, center_y - s * 1.92, cx + s * 1.02, center_y - s * 0.65, cx + s * 0.42, center_y - s * 0.36);

    wings.move_to(cx - s * 0.24, center_y + s * 0.12);
    wings.cubic_to(cx + s * 0.15, center_y + s * 0.45, cx + s * 0.10, center_y + s * 1.80, cx + s * 0.56, center_y + s * 1.86);
    wings.cubic_to(cx + s * 1.00, center_y + s * 1.92, cx + s * 1.02, center_y + s * 0.65, cx + s * 0.42, center_y + s * 0.36);
    if let Some(p) = wings.finish() {
        pixmap.stroke_path(
            &p,
            &fill_paint(color),
            &stroke_style(s * 0.24, LineCap::Round),
            Transform::identity(),
            None,
        );
    }
}

/// Draw a neutral percussion clef (two bold vertical rectangles).
pub fn draw_percussion_clef(pixmap: &mut Pixmap, cx: f32, top_y: f32, sp: f32, color: Color) {
    let s = sp;
    let w = s * 0.36;
    let h = s * 2.0;
    let y = top_y + s;
    let mut pb = PathBuilder::new();
    if let Some(r) = tiny_skia::Rect::from_xywh(cx - s * 0.55, y, w, h) {
        pb.push_rect(r);
    }
    if let Some(r) = tiny_skia::Rect::from_xywh(cx + s * 0.18, y, w, h) {
        pb.push_rect(r);
    }
    if let Some(p) = pb.finish() {
        pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

/// Draw an accidental (`-2` = bb, `-1` = b, `0` = nat, `+1` = #, `+2` = x) centered at `(cx, cy)`.
pub fn draw_accidental(pixmap: &mut Pixmap, acc: i8, cx: f32, cy: f32, sp: f32, color: Color) {
    let s = sp;
    match acc {
        1 => {
            // Sharp
            let mut pb = PathBuilder::new();
            let dx = s * 0.21;
            let hy = s * 0.92;
            pb.move_to(cx - dx, cy - hy);
            pb.line_to(cx - dx, cy + hy * 1.05);
            pb.move_to(cx + dx, cy - hy * 1.05);
            pb.line_to(cx + dx, cy + hy);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.13, LineCap::Butt),
                    Transform::identity(),
                    None,
                );
            }
            let mut bars = PathBuilder::new();
            bars.move_to(cx - s * 0.44, cy - s * 0.22);
            bars.line_to(cx + s * 0.44, cy - s * 0.40);
            bars.move_to(cx - s * 0.44, cy + s * 0.40);
            bars.line_to(cx + s * 0.44, cy + s * 0.22);
            if let Some(p) = bars.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.26, LineCap::Butt),
                    Transform::identity(),
                    None,
                );
            }
        }
        -1 => {
            // Flat
            let mut pb = PathBuilder::new();
            let sx = cx - s * 0.24;
            pb.move_to(sx, cy - s * 1.35);
            pb.line_to(sx, cy + s * 0.45);
            pb.cubic_to(
                sx + s * 0.58,
                cy + s * 0.22,
                sx + s * 0.72,
                cy - s * 0.42,
                sx + s * 0.25,
                cy - s * 0.45,
            );
            pb.cubic_to(sx + s * 0.08, cy - s * 0.46, sx, cy - s * 0.26, sx, cy - s * 0.10);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.16, LineCap::Round),
                    Transform::identity(),
                    None,
                );
            }
        }
        -2 => {
            // Double flat
            draw_accidental(pixmap, -1, cx - s * 0.28, cy, sp, color);
            draw_accidental(pixmap, -1, cx + s * 0.28, cy, sp, color);
        }
        0 => {
            // Natural
            let mut pb = PathBuilder::new();
            let dx = s * 0.22;
            pb.move_to(cx - dx, cy - s * 1.05);
            pb.line_to(cx - dx, cy + s * 0.38);
            pb.move_to(cx + dx, cy - s * 0.38);
            pb.line_to(cx + dx, cy + s * 1.05);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.13, LineCap::Butt),
                    Transform::identity(),
                    None,
                );
            }
            let mut bars = PathBuilder::new();
            bars.move_to(cx - dx - s * 0.04, cy - s * 0.26);
            bars.line_to(cx + dx + s * 0.04, cy - s * 0.42);
            bars.move_to(cx - dx - s * 0.04, cy + s * 0.42);
            bars.line_to(cx + dx + s * 0.04, cy + s * 0.26);
            if let Some(p) = bars.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.22, LineCap::Butt),
                    Transform::identity(),
                    None,
                );
            }
        }
        2 => {
            // Double sharp (stylized x with corner dots)
            let r = s * 0.36;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - r, cy - r);
            pb.line_to(cx + r, cy + r);
            pb.move_to(cx - r, cy + r);
            pb.line_to(cx + r, cy - r);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.14, LineCap::Round),
                    Transform::identity(),
                    None,
                );
            }
            let mut sq = PathBuilder::new();
            let d = s * 0.14;
            for (ox, oy) in [(-r, -r), (r, -r), (-r, r), (r, r)] {
                if let Some(rect) = tiny_skia::Rect::from_xywh(cx + ox - d, cy + oy - d, d * 2.0, d * 2.0) {
                    sq.push_rect(rect);
                }
            }
            if let Some(p) = sq.finish() {
                pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
            }
        }
        _ => {}
    }
}

/// Draw a curved note flag attached to `(stem_x, tip_y)`.
pub fn draw_flags(
    pixmap: &mut Pixmap,
    stem_x: f32,
    tip_y: f32,
    sp: f32,
    stem_up: bool,
    count: u8,
    color: Color,
) {
    let dir = if stem_up { 1.0f32 } else { -1.0f32 };
    for i in 0..count.min(4) {
        let oy = tip_y + dir * (i as f32) * sp * 0.62;
        let mut pb = PathBuilder::new();
        pb.move_to(stem_x, oy);
        pb.cubic_to(
            stem_x + sp * 0.25,
            oy + dir * sp * 0.52,
            stem_x + sp * 1.15,
            oy + dir * sp * 0.78,
            stem_x + sp * 0.90,
            oy + dir * sp * 1.92,
        );
        pb.cubic_to(
            stem_x + sp * 0.82,
            oy + dir * sp * 1.15,
            stem_x + sp * 0.28,
            oy + dir * sp * 0.82,
            stem_x,
            oy + dir * sp * 0.42,
        );
        pb.close();
        if let Some(path) = pb.finish() {
            pixmap.fill_path(&path, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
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

/// Draw a rest centered horizontally at `cx` on a staff whose top line is `top_y`.
pub fn draw_rest(
    pixmap: &mut Pixmap,
    duration_type: crate::model::DurationType,
    cx: f32,
    top_y: f32,
    sp: f32,
    color: Color,
) {
    use crate::model::DurationType;
    let s = sp;
    match duration_type {
        DurationType::Long | DurationType::Breve | DurationType::Whole => {
            // Hangs under line 4 (top_y + s)
            if let Some(r) = tiny_skia::Rect::from_xywh(cx - s * 0.62, top_y + s, s * 1.24, s * 0.52) {
                pixmap.fill_rect(r, &fill_paint(color), Transform::identity(), None);
            }
        }
        DurationType::Half => {
            // Sits on middle line (top_y + 2*s)
            if let Some(r) = tiny_skia::Rect::from_xywh(cx - s * 0.62, top_y + s * 1.48, s * 1.24, s * 0.52) {
                pixmap.fill_rect(r, &fill_paint(color), Transform::identity(), None);
            }
        }
        DurationType::Quarter => {
            let y0 = top_y + s * 0.62;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - s * 0.25, y0);
            pb.line_to(cx + s * 0.36, y0 + s * 0.78);
            pb.line_to(cx - s * 0.24, y0 + s * 1.42);
            pb.line_to(cx + s * 0.36, y0 + s * 2.18);
            pb.cubic_to(
                cx - s * 0.28,
                y0 + s * 2.02,
                cx - s * 0.42,
                y0 + s * 2.65,
                cx + s * 0.06,
                y0 + s * 2.95,
            );
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.26, LineCap::Round),
                    Transform::identity(),
                    None,
                );
            }
        }
        DurationType::Eighth => {
            let mut pb = PathBuilder::new();
            pb.push_circle(cx - s * 0.22, top_y + s * 1.46, s * 0.28);
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
            }
            let mut stem = PathBuilder::new();
            stem.move_to(cx - s * 0.14, top_y + s * 1.66);
            stem.cubic_to(cx + s * 0.18, top_y + s * 1.82, cx + s * 0.44, top_y + s * 1.56, cx + s * 0.50, top_y + s * 1.32);
            stem.line_to(cx + s * 0.04, top_y + s * 3.12);
            if let Some(p) = stem.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.17, LineCap::Round),
                    Transform::identity(),
                    None,
                );
            }
        }
        _ => {
            // 16th / shorter rest: two stacked bulbs + angled stem
            let mut pb = PathBuilder::new();
            pb.push_circle(cx - s * 0.16, top_y + s * 1.30, s * 0.24);
            pb.push_circle(cx - s * 0.34, top_y + s * 2.22, s * 0.24);
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, &fill_paint(color), FillRule::Winding, Transform::identity(), None);
            }
            let mut stem = PathBuilder::new();
            stem.move_to(cx - s * 0.08, top_y + s * 1.46);
            stem.cubic_to(cx + s * 0.22, top_y + s * 1.58, cx + s * 0.46, top_y + s * 1.38, cx + s * 0.52, top_y + s * 1.18);
            stem.line_to(cx - s * 0.04, top_y + s * 3.35);
            stem.move_to(cx - s * 0.26, top_y + s * 2.38);
            stem.cubic_to(cx + s * 0.04, top_y + s * 2.48, cx + s * 0.26, top_y + s * 2.28, cx + s * 0.30, top_y + s * 2.08);
            if let Some(p) = stem.finish() {
                pixmap.stroke_path(
                    &p,
                    &fill_paint(color),
                    &stroke_style(s * 0.16, LineCap::Round),
                    Transform::identity(),
                    None,
                );
            }
        }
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
    // Return edge to create a tapered filled brace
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
