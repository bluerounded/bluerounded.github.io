use std::f32::consts::PI;

/// Instrument acoustic family classified from GM program number and percussion flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstrumentFamily {
    BowedViolin,
    BowedViola,
    BowedCello,
    BowedBass,
    BowedEnsemble,
    Woodwind,
    Brass,
    PianoKeyboard,
    Organ,
    PluckedString,
    Percussion,
    Other,
}

impl InstrumentFamily {
    pub(crate) fn classify(gm_program: u8, is_percussion: bool) -> Self {
        if is_percussion || matches!(gm_program, 112..=119) {
            return Self::Percussion;
        }
        match gm_program {
            0..=15 => Self::PianoKeyboard,
            16..=23 => Self::Organ,
            24..=39 | 45 | 46 => Self::PluckedString,
            40 | 110 => Self::BowedViolin,
            41 => Self::BowedViola,
            42 => Self::BowedCello,
            43 => Self::BowedBass,
            44 | 48..=51 => Self::BowedEnsemble,
            56..=63 => Self::Brass,
            64..=79 => Self::Woodwind,
            _ => Self::Other,
        }
    }

    pub(crate) fn reverb_send(self) -> f32 {
        match self {
            Self::BowedViolin | Self::BowedViola | Self::BowedCello | Self::BowedBass | Self::BowedEnsemble => 1.0,
            Self::Woodwind | Self::Brass => 0.88,
            Self::PluckedString => 0.82,
            Self::PianoKeyboard | Self::Organ => 0.72,
            Self::Percussion => 0.32,
            Self::Other => 0.78,
        }
    }

    pub(crate) fn stem_gain(self) -> f32 {
        match self {
            Self::BowedViolin => 1.35,
            Self::BowedViola => 1.45,
            Self::BowedCello => 1.75,
            Self::BowedBass => 1.65,
            Self::PianoKeyboard => 1.85,
            Self::Percussion => 1.25,
            _ => 1.35,
        }
    }
}

/// Zero-allocation Direct Form II Transposed stereo biquad filter.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StereoBiquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl StereoBiquad {
    pub(crate) fn bypass() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    pub(crate) fn set_low_pass(&mut self, sr: f32, freq_hz: f32, q: f32) {
        let fc = freq_hz.clamp(40.0, sr * 0.45);
        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha;
        let inv_a0 = 1.0 / a0;
        let b1 = (1.0 - cos_w0) * inv_a0;
        self.b0 = b1 * 0.5;
        self.b1 = b1;
        self.b2 = self.b0;
        self.a1 = (-2.0 * cos_w0) * inv_a0;
        self.a2 = (1.0 - alpha) * inv_a0;
    }

    pub(crate) fn set_peaking(&mut self, sr: f32, freq_hz: f32, q: f32, gain_db: f32) {
        let fc = freq_hz.clamp(40.0, sr * 0.45);
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha / a;
        let inv_a0 = 1.0 / a0;
        self.b0 = (1.0 + alpha * a) * inv_a0;
        self.b1 = (-2.0 * cos_w0) * inv_a0;
        self.b2 = (1.0 - alpha * a) * inv_a0;
        self.a1 = self.b1;
        self.a2 = (1.0 - alpha / a) * inv_a0;
    }

    pub(crate) fn set_high_shelf(&mut self, sr: f32, freq_hz: f32, q: f32, gain_db: f32) {
        let fc = freq_hz.clamp(40.0, sr * 0.45);
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q.max(0.1));
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let inv_a0 = 1.0 / a0;
        self.b0 = (a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha)) * inv_a0;
        self.b1 = (-2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0)) * inv_a0;
        self.b2 = (a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha)) * inv_a0;
        self.a1 = (2.0 * ((a - 1.0) - (a + 1.0) * cos_w0)) * inv_a0;
        self.a2 = ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha) * inv_a0;
    }

    #[inline]
    pub(crate) fn process_sample(&mut self, l: f32, r: f32) -> (f32, f32) {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;
        if !self.z1_l.is_finite() || self.z1_l.abs() < 1e-24 {
            self.z1_l = 0.0;
        }
        if !self.z2_l.is_finite() || self.z2_l.abs() < 1e-24 {
            self.z2_l = 0.0;
        }

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;
        if !self.z1_r.is_finite() || self.z1_r.abs() < 1e-24 {
            self.z1_r = 0.0;
        }
        if !self.z2_r.is_finite() || self.z2_r.abs() < 1e-24 {
            self.z2_r = 0.0;
        }

        (out_l, out_r)
    }
}

/// Per-instrument acoustic body resonance and expression-coupled dynamic timbre shaping.
/// As bow weight/breath drops (pp or bow-lift note endings), upper harmonics naturally roll off first.
pub(crate) struct InstrumentChannelDsp {
    family: InstrumentFamily,
    sample_rate: f32,
    smoothed_brightness: f32,
    body_eq: StereoBiquad,
    formant_eq: StereoBiquad,
    high_shelf: StereoBiquad,
    dynamic_lpf: StereoBiquad,
    use_body: bool,
    use_formant: bool,
    use_shelf: bool,
    use_lpf: bool,
}

impl InstrumentChannelDsp {
    pub(crate) fn new(family: InstrumentFamily, sample_rate: u32) -> Self {
        let sr = sample_rate.max(22_050) as f32;
        let mut body_eq = StereoBiquad::bypass();
        let mut use_body = true;

        match family {
            InstrumentFamily::BowedViolin => body_eq.set_peaking(sr, 290.0, 1.3, 1.6),
            InstrumentFamily::BowedViola => body_eq.set_peaking(sr, 220.0, 1.25, 1.8),
            InstrumentFamily::BowedCello => body_eq.set_peaking(sr, 135.0, 1.2, 2.2),
            InstrumentFamily::BowedBass => body_eq.set_peaking(sr, 90.0, 1.2, 2.0),
            InstrumentFamily::BowedEnsemble => body_eq.set_peaking(sr, 200.0, 1.0, 1.2),
            InstrumentFamily::Woodwind => body_eq.set_peaking(sr, 450.0, 1.15, 1.2),
            InstrumentFamily::Brass => body_eq.set_peaking(sr, 260.0, 1.0, 1.1),
            InstrumentFamily::PianoKeyboard => body_eq.set_peaking(sr, 180.0, 1.0, 1.0),
            InstrumentFamily::PluckedString => body_eq.set_peaking(sr, 165.0, 1.1, 1.1),
            InstrumentFamily::Percussion | InstrumentFamily::Organ | InstrumentFamily::Other => {
                use_body = false;
            }
        }

        let (use_formant, use_shelf, use_lpf) = match family {
            InstrumentFamily::BowedCello | InstrumentFamily::BowedViola => (true, true, true),
            InstrumentFamily::BowedViolin
            | InstrumentFamily::BowedBass
            | InstrumentFamily::BowedEnsemble
            | InstrumentFamily::Woodwind
            | InstrumentFamily::Brass => (false, true, true),
            InstrumentFamily::PianoKeyboard | InstrumentFamily::PluckedString => (false, true, false),
            InstrumentFamily::Organ | InstrumentFamily::Percussion | InstrumentFamily::Other => {
                (false, false, false)
            }
        };

        let mut dsp = Self {
            family,
            sample_rate: sr,
            smoothed_brightness: 0.65,
            body_eq,
            formant_eq: StereoBiquad::bypass(),
            high_shelf: StereoBiquad::bypass(),
            dynamic_lpf: StereoBiquad::bypass(),
            use_body,
            use_formant,
            use_shelf,
            use_lpf,
        };
        dsp.apply_brightness_coeffs(0.65);
        dsp
    }

    pub(crate) fn update_brightness(&mut self, target_brightness: f32) {
        if !self.use_shelf && !self.use_lpf && !self.use_formant {
            return;
        }
        let target = target_brightness.clamp(0.0, 1.0);
        // Smooth exponential slew prevents any zipper noise during fast swells/tapers
        self.smoothed_brightness += (target - self.smoothed_brightness) * 0.15;
        self.apply_brightness_coeffs(self.smoothed_brightness);
    }

    fn apply_brightness_coeffs(&mut self, b: f32) {
        let sr = self.sample_rate;
        let lerp = |lo: f32, hi: f32| lo + (hi - lo) * b;

        match self.family {
            InstrumentFamily::BowedCello => {
                self.formant_eq.set_peaking(sr, 850.0, 0.95, lerp(-1.5, 3.5));
                self.high_shelf.set_high_shelf(sr, 2300.0, 0.72, lerp(-6.0, 2.5));
                self.dynamic_lpf.set_low_pass(sr, lerp(2200.0, 9500.0), 0.707);
            }
            InstrumentFamily::BowedViolin => {
                self.high_shelf.set_high_shelf(sr, 2600.0, 0.72, lerp(-7.5, 1.2));
                self.dynamic_lpf.set_low_pass(sr, lerp(2600.0, 11500.0), 0.707);
            }
            InstrumentFamily::BowedViola => {
                self.formant_eq.set_peaking(sr, 1100.0, 0.95, lerp(-1.2, 2.4));
                self.high_shelf.set_high_shelf(sr, 2100.0, 0.72, lerp(-6.5, 2.0));
                self.dynamic_lpf.set_low_pass(sr, lerp(2300.0, 10000.0), 0.707);
            }
            InstrumentFamily::BowedBass => {
                self.high_shelf.set_high_shelf(sr, 1200.0, 0.72, lerp(-5.0, 2.2));
                self.dynamic_lpf.set_low_pass(sr, lerp(1400.0, 6500.0), 0.707);
            }
            InstrumentFamily::BowedEnsemble => {
                self.high_shelf.set_high_shelf(sr, 2400.0, 0.72, lerp(-6.5, 1.5));
                self.dynamic_lpf.set_low_pass(sr, lerp(2400.0, 10500.0), 0.707);
            }
            InstrumentFamily::Woodwind => {
                self.high_shelf.set_high_shelf(sr, 2400.0, 0.72, lerp(-6.0, 1.5));
                self.dynamic_lpf.set_low_pass(sr, lerp(2200.0, 10500.0), 0.707);
            }
            InstrumentFamily::Brass => {
                self.high_shelf.set_high_shelf(sr, 2200.0, 0.72, lerp(-5.0, 2.8));
                self.dynamic_lpf.set_low_pass(sr, lerp(1500.0, 11000.0), 0.707);
            }
            InstrumentFamily::PianoKeyboard | InstrumentFamily::PluckedString => {
                self.high_shelf.set_high_shelf(sr, 3200.0, 0.72, lerp(-2.5, 1.0));
            }
            InstrumentFamily::Organ | InstrumentFamily::Percussion | InstrumentFamily::Other => {}
        }
    }

    pub(crate) fn process_block(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.family == InstrumentFamily::Percussion {
            return;
        }
        let n = left.len().min(right.len());
        for i in 0..n {
            let mut l = left[i];
            let mut r = right[i];
            if self.use_body {
                (l, r) = self.body_eq.process_sample(l, r);
            }
            if self.use_formant {
                (l, r) = self.formant_eq.process_sample(l, r);
            }
            if self.use_shelf {
                (l, r) = self.high_shelf.process_sample(l, r);
            }
            if self.use_lpf {
                (l, r) = self.dynamic_lpf.process_sample(l, r);
            }
            left[i] = l;
            right[i] = r;
        }
    }
}

struct DelayLine {
    buf: Vec<f32>,
    idx: usize,
}

impl DelayLine {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    #[inline]
    fn read(&self, offset: usize) -> f32 {
        let len = self.buf.len();
        let pos = (self.idx + len - (offset % len)) % len;
        self.buf[pos]
    }

    #[inline]
    fn write(&mut self, val: f32) {
        self.buf[self.idx] = if val.is_finite() { val } else { 0.0 };
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
    }
}

struct DampedComb {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
    feedback: f32,
    damp1: f32,
    damp2: f32,
}

impl DampedComb {
    fn new(len: usize, feedback: f32, damp: f32) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            filter_store: 0.0,
            feedback,
            damp1: damp,
            damp2: 1.0 - damp,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let output = self.buf[self.idx];
        self.filter_store = output * self.damp2 + self.filter_store * self.damp1;
        if self.filter_store.abs() < 1e-24 || !self.filter_store.is_finite() {
            self.filter_store = 0.0;
        }
        self.buf[self.idx] = input + self.filter_store * self.feedback;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }
}

struct AllpassFilter {
    buf: Vec<f32>,
    idx: usize,
    feedback: f32,
}

impl AllpassFilter {
    fn new(len: usize, feedback: f32) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            feedback,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let out = -input + buf_out;
        let next = input + buf_out * self.feedback;
        self.buf[self.idx] = if next.is_finite() && next.abs() >= 1e-24 {
            next
        } else {
            0.0
        };
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

/// Shared chamber/recital hall stereo reverb:
/// 6 stereo early reflection taps + 4 parallel damped combs + 2 series allpass diffusers + DC blocker.
pub(crate) struct ConcertHallReverb {
    er_delay_l: DelayLine,
    er_delay_r: DelayLine,
    er_taps_l: [(usize, f32); 6],
    er_taps_r: [(usize, f32); 6],
    combs_l: [DampedComb; 4],
    combs_r: [DampedComb; 4],
    allpass_l: [AllpassFilter; 2],
    allpass_r: [AllpassFilter; 2],
    dc_r: f32,
    dc_x_l: f32,
    dc_y_l: f32,
    dc_x_r: f32,
    dc_y_r: f32,
}

impl ConcertHallReverb {
    pub(crate) fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(22_050) as f32;
        let scale = sr / 44_100.0;
        let s = |samples_44k: usize| ((samples_44k as f32 * scale).round() as usize).max(1);
        let ms = |t_ms: f32| ((t_ms * 0.001 * sr).round() as usize).max(1);

        let er_taps_l = [
            (ms(9.5), 0.34),
            (ms(14.2), 0.25),
            (ms(20.1), 0.22),
            (ms(26.7), 0.17),
            (ms(31.4), 0.13),
            (ms(36.8), 0.10),
        ];
        let er_taps_r = [
            (ms(11.1), 0.33),
            (ms(16.4), 0.24),
            (ms(22.3), 0.21),
            (ms(28.0), 0.16),
            (ms(33.2), 0.12),
            (ms(37.6), 0.10),
        ];
        let max_er = ms(42.0);

        let feedback = 0.875;
        let damp = 0.28;
        let spread = s(23);

        // Classic prime-ish Schroeder/Freeverb delay lengths scaled to sample rate
        let comb_lens = [1116, 1277, 1422, 1557];
        let ap_lens = [225, 556];

        let dc_r = 1.0 - (2.0 * PI * 18.0 / sr).min(0.05);

        Self {
            er_delay_l: DelayLine::new(max_er),
            er_delay_r: DelayLine::new(max_er),
            er_taps_l,
            er_taps_r,
            combs_l: [
                DampedComb::new(s(comb_lens[0]), feedback, damp),
                DampedComb::new(s(comb_lens[1]), feedback, damp),
                DampedComb::new(s(comb_lens[2]), feedback, damp),
                DampedComb::new(s(comb_lens[3]), feedback, damp),
            ],
            combs_r: [
                DampedComb::new(s(comb_lens[0]) + spread, feedback, damp),
                DampedComb::new(s(comb_lens[1]) + spread, feedback, damp),
                DampedComb::new(s(comb_lens[2]) + spread, feedback, damp),
                DampedComb::new(s(comb_lens[3]) + spread, feedback, damp),
            ],
            allpass_l: [
                AllpassFilter::new(s(ap_lens[0]), 0.5),
                AllpassFilter::new(s(ap_lens[1]), 0.5),
            ],
            allpass_r: [
                AllpassFilter::new(s(ap_lens[0]) + spread, 0.5),
                AllpassFilter::new(s(ap_lens[1]) + spread, 0.5),
            ],
            dc_r,
            dc_x_l: 0.0,
            dc_y_l: 0.0,
            dc_x_r: 0.0,
            dc_y_r: 0.0,
        }
    }

    pub(crate) fn process_block(
        &mut self,
        dry_l: &[f32],
        dry_r: &[f32],
        send_l: &[f32],
        send_r: &[f32],
        wet_gain: f32,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let n = dry_l.len().min(dry_r.len()).min(out_l.len()).min(out_r.len());
        let wet = wet_gain.clamp(0.0, 1.5);
        for i in 0..n {
            let sl = send_l[i];
            let sr = send_r[i];

            self.er_delay_l.write(sl);
            self.er_delay_r.write(sr);

            let mut er_l = 0.0f32;
            let mut er_r = 0.0f32;
            for t in 0..6 {
                er_l += self.er_delay_l.read(self.er_taps_l[t].0) * self.er_taps_l[t].1;
                er_r += self.er_delay_r.read(self.er_taps_r[t].0) * self.er_taps_r[t].1;
            }
            // Subtle stereo cross-feed between early reflections for natural acoustic room width
            let tail_in_l = (sl + er_r * 0.22) * 0.14;
            let tail_in_r = (sr + er_l * 0.22) * 0.14;

            let mut acc_l = 0.0f32;
            let mut acc_r = 0.0f32;
            for c in 0..4 {
                acc_l += self.combs_l[c].process(tail_in_l);
                acc_r += self.combs_r[c].process(tail_in_r);
            }
            let mut diff_l = acc_l;
            let mut diff_r = acc_r;
            for a in 0..2 {
                diff_l = self.allpass_l[a].process(diff_l);
                diff_r = self.allpass_r[a].process(diff_r);
            }

            let raw_l = dry_l[i] + (er_l * 0.26 + diff_l * 0.45) * wet;
            let raw_r = dry_r[i] + (er_r * 0.26 + diff_r * 0.45) * wet;

            // Gentle 18 Hz DC blocker
            let yl = raw_l - self.dc_x_l + self.dc_r * self.dc_y_l;
            self.dc_x_l = raw_l;
            self.dc_y_l = if yl.is_finite() && yl.abs() >= 1e-24 { yl } else { 0.0 };

            let yr = raw_r - self.dc_x_r + self.dc_r * self.dc_y_r;
            self.dc_x_r = raw_r;
            self.dc_y_r = if yr.is_finite() && yr.abs() >= 1e-24 { yr } else { 0.0 };

            out_l[i] = soft_limit(yl);
            out_r[i] = soft_limit(yr);
        }
    }
}

#[inline]
pub(crate) fn soft_limit(v: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let abs = v.abs();
    if abs <= 0.90 {
        v
    } else {
        // Smooth soft-knee ceiling approaching ~0.975
        let excess = (abs - 0.90) / 0.08;
        v.signum() * (0.90 + 0.075 * excess.tanh())
    }
}
