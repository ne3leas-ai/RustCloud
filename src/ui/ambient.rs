use eframe::egui::{self, pos2, Color32, ColorImage, Pos2, Rect, Stroke, TextureHandle, TextureOptions};

/// Ambient cover lighting extracted in OKLCH (adapted from soundcloud_mod's cover-light.ts, GPL-3.0).
#[derive(Debug, Clone, Copy)]
pub struct CoverLight {
    pub ink: [f32; 3],
    pub deep: [f32; 3],
    pub light: [f32; 3],
    pub glow: [f32; 3],
    pub side: [f32; 3],
}

impl CoverLight {
    /// Deep night blue when nothing plays.
    pub const NIGHT: Self = Self {
        ink: [0.031, 0.031, 0.043],   // #08080b
        deep: [0.071, 0.102, 0.290],  // #121a4a
        light: [0.208, 0.318, 0.788], // #3551c9
        glow: [0.663, 0.733, 1.000],  // #a9bbff
        side: [0.478, 0.216, 0.769],  // #7a37c4
    };

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let l = |a: [f32; 3], b: [f32; 3]| [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ];
        Self {
            ink: l(self.ink, other.ink),
            deep: l(self.deep, other.deep),
            light: l(self.light, other.light),
            glow: l(self.glow, other.glow),
            side: l(self.side, other.side),
        }
    }

    pub fn approx_eq(self, other: Self) -> bool {
        let d = |a: [f32; 3], b: [f32; 3]| {
            (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs()
        };
        d(self.ink, other.ink) + d(self.deep, other.deep) + d(self.light, other.light) + d(self.side, other.side) < 0.008
    }

    pub fn glow_color32(self, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(
            (self.glow[0] * 255.0) as u8,
            (self.glow[1] * 255.0) as u8,
            (self.glow[2] * 255.0) as u8,
            alpha,
        )
    }

    pub fn light_color32(self, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(
            (self.light[0] * 255.0) as u8,
            (self.light[1] * 255.0) as u8,
            (self.light[2] * 255.0) as u8,
            alpha,
        )
    }
}

/// Extracts dominant/secondary/vivid colors from an egui `ColorImage` and computes a rich `CoverLight`.
pub fn extract_cover_light(img: &ColorImage) -> CoverLight {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return CoverLight::NIGHT;
    }

    // 12-hue-bucket weighted histogram for crisp dominant + secondary hue selection
    let mut bins = [(0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32); 12]; // (weight, r, g, b)
    let mut dark_sum = [0.0_f32; 3];
    let mut dark_w = 0.0_f32;
    let step_x = (w / 24).max(1);
    let step_y = (h / 24).max(1);

    for y in (0..h).step_by(step_y) {
        for x in (0..w).step_by(step_x) {
            let p = img.pixels[y * w + x];
            if p.a() < 120 {
                continue;
            }
            let rgb = [p.r() as f32 / 255.0, p.g() as f32 / 255.0, p.b() as f32 / 255.0];
            let lch = rgb_to_oklch(rgb);
            if lch[1] > 0.035 {
                let bin = ((lch[2] / 30.0) as usize) % 12;
                let weight = lch[1] * (0.35 + (1.0 - (lch[0] - 0.55).abs()).max(0.0));
                bins[bin].0 += weight;
                bins[bin].1 += rgb[0] * weight;
                bins[bin].2 += rgb[1] * weight;
                bins[bin].3 += rgb[2] * weight;
            }
            if lch[0] < 0.45 {
                let dw = 1.0 - lch[0];
                dark_sum[0] += rgb[0] * dw;
                dark_sum[1] += rgb[1] * dw;
                dark_sum[2] += rgb[2] * dw;
                dark_w += dw;
            }
        }
    }

    let mut ranked: Vec<(f32, [f32; 3])> = bins
        .iter()
        .filter(|b| b.0 > 0.05)
        .map(|b| (b.0, [b.1 / b.0, b.2 / b.0, b.3 / b.0]))
        .collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    if ranked.is_empty() {
        // Monochrome cover -> refined cool silver glow
        return CoverLight {
            ink: oklch_to_rgb(0.12, 0.004, 270.0),
            deep: oklch_to_rgb(0.24, 0.010, 270.0),
            light: oklch_to_rgb(0.50, 0.015, 265.0),
            glow: oklch_to_rgb(0.88, 0.010, 260.0),
            side: oklch_to_rgb(0.38, 0.025, 255.0),
        };
    }

    let main_lch = rgb_to_oklch(ranked[0].1);
    let shade_lch = if dark_w > 0.1 {
        rgb_to_oklch([dark_sum[0] / dark_w, dark_sum[1] / dark_w, dark_sum[2] / dark_w])
    } else {
        main_lch
    };
    let main_hue = deep_hue(main_lch[2]);
    let other_lch = ranked
        .iter()
        .skip(1)
        .map(|(_, rgb)| rgb_to_oklch(*rgb))
        .find(|lch| hue_gap(deep_hue(lch[2]), main_hue) > 34.0);

    let tone = |l: f32, c: f32, h: f32, from_c: f32| {
        oklch_to_rgb(l, c.min((c * 0.72).max(from_c * 1.2)), h)
    };

    let side_h = other_lch.map(|x| deep_hue(x[2])).unwrap_or((main_hue + 318.0) % 360.0);
    let side_c = other_lch.map(|x| x[1]).unwrap_or(main_lch[1]);

    CoverLight {
        ink: oklch_to_rgb(0.115, 0.008, deep_hue(shade_lch[2])),
        deep: tone(0.29, 0.15, deep_hue(shade_lch[2]), shade_lch[1]),
        light: tone(0.58, 0.22, main_lch[2] + wrap_deg(main_hue - main_lch[2]) * 0.45, main_lch[1]),
        glow: tone(0.84, 0.12, main_lch[2], main_lch[1]),
        side: tone(0.46, 0.20, side_h, side_c),
    }
}

/// Manages smooth cross-faded ambient glow texture + subtle wave ribbons.
/// Caches the 96x54 GPU gradient texture and only regenerates while transitioning.
pub struct AmbientRenderer {
    current: CoverLight,
    target: CoverLight,
    tex: Option<TextureHandle>,
    last_rendered: Option<(CoverLight, Color32, bool)>,
}

impl Default for AmbientRenderer {
    fn default() -> Self {
        Self {
            current: CoverLight::NIGHT,
            target: CoverLight::NIGHT,
            tex: None,
            last_rendered: None,
        }
    }
}

impl AmbientRenderer {
    pub fn set_target(&mut self, light: CoverLight) {
        self.target = light;
    }

    pub fn current(&self) -> CoverLight {
        self.current
    }

    pub fn is_transitioning(&self) -> bool {
        !self.current.approx_eq(self.target)
    }

    /// Updates transition and paints the full-window ambient light behind all UI panels.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
        dt: f32,
        show_ribbons: bool,
        time: f64,
        playing: bool,
        bg_base: Color32,
        is_light: bool,
    ) {
        if self.is_transitioning() {
            let speed = (dt * 2.4).clamp(0.02, 0.25);
            self.current = self.current.lerp(self.target, speed);
            if self.current.approx_eq(self.target) {
                self.current = self.target;
            }
        }

        let need_rebuild = match self.last_rendered {
            None => true,
            Some((prev, prev_bg, prev_light)) => {
                !prev.approx_eq(self.current) || prev_bg != bg_base || prev_light != is_light
            }
        };

        if need_rebuild {
            let img = build_glow_image(self.current, bg_base, is_light);
            if let Some(ref mut tex) = self.tex {
                tex.set(img, TextureOptions::LINEAR);
            } else {
                self.tex = Some(ctx.load_texture("ambient_glow", img, TextureOptions::LINEAR));
            }
            self.last_rendered = Some((self.current, bg_base, is_light));
        }

        let painter = ctx.layer_painter(egui::LayerId::background());
        if let Some(ref tex) = self.tex {
            painter.image(
                tex.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        // Delicate flowing harmonic ribbons (just like soundcloud_mod's My Wave hero!)
        if show_ribbons {
            let phase = if playing { time * 0.7 } else { 0.4 };
            let lines = 10usize;
            let samples = 28usize;
            let w = rect.width();
            let h = rect.height();
            for i in 0..lines {
                let fi = i as f32 / lines as f32;
                let alpha = ((if is_light { 0.06 } else { 0.03 }
                    + (if is_light { 0.11 } else { 0.08 })
                        * (1.0 - (fi - 0.5).abs() * 2.0))
                    * 255.0) as u8;
                let col = if is_light {
                    self.current.light_color32(alpha)
                } else {
                    self.current.glow_color32(alpha)
                };
                let mut pts = Vec::with_capacity(samples);
                let y_base = rect.top() + h * (0.24 + fi * 0.26);
                let amp = 22.0 + fi * 38.0;
                for s in 0..samples {
                    let t = s as f32 / (samples - 1) as f32;
                    let x = rect.left() + t * w;
                    let wave = (t * 5.2 + fi * 0.9 + phase as f32).sin() * amp
                        + (t * 2.7 - fi * 1.3 + (phase * 0.6) as f32).cos() * (amp * 0.45);
                    let arch = ((t - 0.5) * 2.2).powi(2) * 55.0;
                    pts.push(pos2(x, y_base + wave - arch));
                }
                painter.add(egui::Shape::line(pts, Stroke::new(1.0_f32, col)));
            }
        }
    }
}

fn build_glow_image(c: CoverLight, bg_base: Color32, is_light: bool) -> ColorImage {
    let w = 64usize;
    let h = 36usize;
    let mut pixels = Vec::with_capacity(w * h);
    let base = [
        bg_base.r() as f32 / 255.0,
        bg_base.g() as f32 / 255.0,
        bg_base.b() as f32 / 255.0,
    ];

    for y in 0..h {
        let v = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let u = x as f32 / (w - 1) as f32;

            // Main hero glow centered behind top-center-left
            let d1 = ((u - 0.48) * 1.15).powi(2) + ((v - 0.28) * 1.25).powi(2);
            let w1 = (-d1 * 2.6).exp() * 0.85;

            // Deep side ambient wash (top-left)
            let d2 = ((u - 0.08) * 1.0).powi(2) + ((v - 0.16) * 1.1).powi(2);
            let w2 = (-d2 * 2.1).exp() * 0.68;

            // Complementary secondary light (right)
            let d3 = ((u - 0.88) * 1.1).powi(2) + ((v - 0.40) * 1.2).powi(2);
            let w3 = (-d3 * 2.4).exp() * 0.46;

            let rgb = if is_light {
                // Airy pastel pearl wash for Light & bright Custom themes
                let glow_strength = 0.28 * (1.0 - (v - 0.55).max(0.0) * 1.2).clamp(0.25, 1.0);
                [
                    (base[0] * (1.0 - w1 * glow_strength - w3 * glow_strength * 0.5)
                        + c.glow[0] * w1 * glow_strength
                        + c.side[0] * w3 * glow_strength * 0.5)
                        .clamp(0.0, 1.0),
                    (base[1] * (1.0 - w1 * glow_strength - w3 * glow_strength * 0.5)
                        + c.glow[1] * w1 * glow_strength
                        + c.side[1] * w3 * glow_strength * 0.5)
                        .clamp(0.0, 1.0),
                    (base[2] * (1.0 - w1 * glow_strength - w3 * glow_strength * 0.5)
                        + c.glow[2] * w1 * glow_strength
                        + c.side[2] * w3 * glow_strength * 0.5)
                        .clamp(0.0, 1.0),
                ]
            } else {
                // Velvety rich ambient glow like soundcloud_mod: vivid top-left/center fading into obsidian
                let bottom_fade = (1.0 - (v - 0.44).max(0.0) * 1.45).clamp(0.14, 1.0);
                [
                    ((c.ink[0] * 0.5 + base[0] * 0.55)
                        + c.light[0] * w1 * 0.72
                        + c.deep[0] * w2 * 0.85
                        + c.side[0] * w3 * 0.62)
                        * bottom_fade,
                    ((c.ink[1] * 0.5 + base[1] * 0.55)
                        + c.light[1] * w1 * 0.72
                        + c.deep[1] * w2 * 0.85
                        + c.side[1] * w3 * 0.62)
                        * bottom_fade,
                    ((c.ink[2] * 0.5 + base[2] * 0.55)
                        + c.light[2] * w1 * 0.72
                        + c.deep[2] * w2 * 0.85
                        + c.side[2] * w3 * 0.62)
                        * bottom_fade,
                ]
            };

            pixels.push(Color32::from_rgb(
                (rgb[0].clamp(0.0, 1.0) * 255.0) as u8,
                (rgb[1].clamp(0.0, 1.0) * 255.0) as u8,
                (rgb[2].clamp(0.0, 1.0) * 255.0) as u8,
            ));
        }
    }

    ColorImage {
        size: [w, h],
        pixels,
    }
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn to_gamma(v: f32) -> f32 {
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn rgb_to_oklch(rgb: [f32; 3]) -> [f32; 3] {
    let r = to_linear(rgb[0]);
    let g = to_linear(rgb[1]);
    let b = to_linear(rgb[2]);
    let l = (0.41222147 * r + 0.53633254 * g + 0.05144599 * b).cbrt();
    let m = (0.21190350 * r + 0.68069955 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171884 * g + 0.62997870 * b).cbrt();
    let a = 1.9779985 * l - 2.4285922 * m + 0.4505937 * s;
    let bb = 0.0259040 * l + 0.7827718 * m - 0.8086758 * s;
    let h = (bb.atan2(a).to_degrees() + 360.0) % 360.0;
    [
        0.21045426 * l + 0.79361779 * m - 0.00407205 * s,
        (a * a + bb * bb).sqrt(),
        h,
    ]
}

fn oklch_to_rgb(l: f32, c: f32, h: f32) -> [f32; 3] {
    let rad = h.to_radians();
    let mut chroma = c;
    loop {
        let a = chroma * rad.cos();
        let b = chroma * rad.sin();
        let l_ = (l + 0.39633778 * a + 0.21580376 * b).powi(3);
        let m_ = (l - 0.10556135 * a - 0.06385417 * b).powi(3);
        let s_ = (l - 0.08948418 * a - 1.29148555 * b).powi(3);
        let rgb = [
            4.07674166 * l_ - 3.30771159 * m_ + 0.23096993 * s_,
            -1.26843800 * l_ + 2.60975740 * m_ - 0.34131940 * s_,
            -0.00419609 * l_ - 0.70341861 * m_ + 1.70761470 * s_,
        ];
        if chroma < 0.002 || rgb.iter().all(|&v| (-0.001..=1.001).contains(&v)) {
            return [
                to_gamma(rgb[0].clamp(0.0, 1.0)).clamp(0.0, 1.0),
                to_gamma(rgb[1].clamp(0.0, 1.0)).clamp(0.0, 1.0),
                to_gamma(rgb[2].clamp(0.0, 1.0)).clamp(0.0, 1.0),
            ];
        }
        chroma *= 0.94;
    }
}

fn deep_hue(h: f32) -> f32 {
    if (30.0..=100.0).contains(&h) {
        14.0 + ((h - 30.0) / 70.0) * 14.0
    } else if (100.0..135.0).contains(&h) {
        135.0 + (h - 100.0) * 0.4
    } else {
        h
    }
}

fn wrap_deg(d: f32) -> f32 {
    ((d + 540.0) % 360.0) - 180.0
}

fn hue_gap(a: f32, b: f32) -> f32 {
    wrap_deg(a - b).abs()
}
