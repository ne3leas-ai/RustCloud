use std::f64::consts::PI;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;

pub const EQ_BANDS: usize = 10;
pub const EQ_FREQS: [f64; EQ_BANDS] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
pub const EQ_LABELS: [&str; EQ_BANDS] = [
    "32", "64", "125", "250", "500", "1K", "2K", "4K", "8K", "16K",
];

pub const EQ_PRESETS: &[(&str, [f32; EQ_BANDS])] = &[
    ("Ровный", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Бас+", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 1.0, 1.5, 2.0]),
    ("Сабвуфер", [8.0, 7.0, 5.0, 2.0, -1.0, -1.0, 0.0, 0.0, 0.0, 0.0]),
    ("Верха+", [0.0, 0.0, 0.0, 0.0, 0.0, 1.5, 3.0, 4.5, 5.5, 6.0]),
    ("Вокал", [-2.0, -1.0, 0.0, 2.0, 4.0, 4.5, 3.5, 1.5, 0.0, -1.0]),
    ("Рок", [4.0, 3.0, 1.0, -1.0, -1.5, 0.5, 2.5, 3.5, 4.0, 4.0]),
    ("Электроника", [6.0, 5.0, 3.0, 1.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0]),
    ("Классика", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.5, -1.5, -2.0, -2.5]),
    ("V-образный", [5.0, 4.0, 2.0, -1.0, -2.5, -2.0, 1.0, 3.0, 4.5, 5.0]),
    ("Ночной", [3.0, 2.0, 0.0, -1.0, 0.0, 1.0, 1.0, 0.0, -2.0, -3.0]),
];

#[derive(Debug, Clone)]
pub struct EqParams {
    pub enabled: bool,
    pub gains: [f32; EQ_BANDS],
    pub preset_name: String,
}

impl Default for EqParams {
    fn default() -> Self {
        Self {
            enabled: false,
            gains: [0.0; EQ_BANDS],
            preset_name: "Ровный".to_string(),
        }
    }
}

/// Zero-dependency pure-Rust Robert Bristow-Johnson Direct Form I biquad filter.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Biquad {
    fn identity() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, x1: 0.0, x2: 0.0, y1: 0.0, y2: 0.0 }
    }

    fn set_coeffs(&mut self, b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) {
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    fn set_peaking(&mut self, freq: f64, sample_rate: f64, q: f64, db_gain: f64) {
        let a = 10.0_f64.powf(db_gain / 40.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let alpha = w0.sin() / (2.0 * q);
        let cos_w0 = w0.cos();
        self.set_coeffs(
            1.0 + alpha * a,
            -2.0 * cos_w0,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w0,
            1.0 - alpha / a,
        );
    }

    fn set_low_shelf(&mut self, freq: f64, sample_rate: f64, db_gain: f64) {
        let a = 10.0_f64.powf(db_gain / 40.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / 2.0 * (2.0_f64).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        self.set_coeffs(
            a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
            a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
            (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
        );
    }

    fn set_high_shelf(&mut self, freq: f64, sample_rate: f64, db_gain: f64) {
        let a = 10.0_f64.powf(db_gain / 40.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / 2.0 * (2.0_f64).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        self.set_coeffs(
            a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
            a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
            (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
            2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
            (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
        );
    }

    fn reset_state(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let mut y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1 - self.a2 * self.y2;
        if !y.is_finite() || y.abs() < 1e-18 {
            y = 0.0;
        }
        self.x2 = self.x1;
        self.x1 = if x.is_finite() && x.abs() >= 1e-18 { x } else { 0.0 };
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Real-time 10-band equalizer wrapping any `rodio::Source<Item = f32>`.
pub struct EqSource<S: Source<Item = f32>> {
    source: S,
    params: Arc<RwLock<EqParams>>,
    filters_l: [Biquad; EQ_BANDS],
    filters_r: [Biquad; EQ_BANDS],
    channels: u16,
    sample_rate: u32,
    cur_ch: u16,
    cached_gains: [f32; EQ_BANDS],
    cached_enabled: bool,
    preamp: f64,
    tick: usize,
}

impl<S: Source<Item = f32>> EqSource<S> {
    pub fn new(source: S, params: Arc<RwLock<EqParams>>) -> Self {
        let channels = source.channels();
        let sample_rate = source.sample_rate();
        Self {
            source,
            params,
            filters_l: [Biquad::identity(); EQ_BANDS],
            filters_r: [Biquad::identity(); EQ_BANDS],
            channels,
            sample_rate,
            cur_ch: 0,
            cached_gains: [0.0; EQ_BANDS],
            cached_enabled: false,
            preamp: 1.0,
            tick: 0,
        }
    }

    fn reset_filters(&mut self) {
        for f in &mut self.filters_l {
            f.reset_state();
        }
        for f in &mut self.filters_r {
            f.reset_state();
        }
        self.cur_ch = 0;
    }

    fn update_coeffs(&mut self, gains: &[f32; EQ_BANDS]) {
        let sr = f64::from(self.sample_rate);
        let nyquist = sr * 0.48;
        let mut max_boost = 0.0_f64;
        for i in 0..EQ_BANDS {
            if EQ_FREQS[i] >= nyquist {
                continue;
            }
            let g = f64::from(gains[i].clamp(-12.0, 12.0));
            if g > max_boost {
                max_boost = g;
            }
            if i == 0 {
                self.filters_l[i].set_low_shelf(EQ_FREQS[i], sr, g);
                self.filters_r[i].set_low_shelf(EQ_FREQS[i], sr, g);
            } else if i == EQ_BANDS - 1 {
                self.filters_l[i].set_high_shelf(EQ_FREQS[i], sr, g);
                self.filters_r[i].set_high_shelf(EQ_FREQS[i], sr, g);
            } else {
                self.filters_l[i].set_peaking(EQ_FREQS[i], sr, 1.414, g);
                self.filters_r[i].set_peaking(EQ_FREQS[i], sr, 1.414, g);
            }
        }
        // Automatic headroom preamp prevents digital distortion on bass/treble boosts
        self.preamp = if max_boost > 0.5 {
            10.0_f64.powf(-(max_boost * 0.65) / 20.0)
        } else {
            1.0
        };
        self.cached_gains = *gains;
    }
}

impl<S: Source<Item = f32>> Iterator for EqSource<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.source.next()?;
        let ch = self.cur_ch;
        self.cur_ch = (ch + 1) % self.channels.max(1);

        // Poll shared EQ parameters every 128 samples (~2.7ms) for minimal lock overhead
        self.tick = self.tick.wrapping_add(1);
        if self.tick % 128 == 0 {
            let snap = self.params.try_read().ok().map(|p| (p.enabled, p.gains));
            if let Some((enabled, gains)) = snap {
                if enabled != self.cached_enabled || gains != self.cached_gains {
                    if enabled {
                        self.update_coeffs(&gains);
                    } else {
                        self.reset_filters();
                    }
                    self.cached_enabled = enabled;
                }
            }
        }

        if !self.cached_enabled {
            return Some(sample);
        }

        let mut out = (sample as f64) * self.preamp;
        let filters = if ch == 0 {
            &mut self.filters_l
        } else {
            &mut self.filters_r
        };
        for f in filters.iter_mut() {
            out = f.process(out);
        }
        // Smooth soft-clipping limiter instead of harsh hard clamp
        let lim = if out.abs() > 0.92 {
            out.signum() * (0.92 + 0.08 * ((out.abs() - 0.92) * 12.0).tanh())
        } else {
            out
        };
        Some(lim as f32)
    }
}

impl<S: Source<Item = f32>> Source for EqSource<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.source.current_frame_len()
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let res = self.source.try_seek(pos);
        self.reset_filters();
        res
    }
}
