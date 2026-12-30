use std::sync::Arc;

use eframe::egui::{
    self, pos2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Painter, Rect,
    Shadow, Stroke, StrokeKind, Visuals,
};

use crate::models::{AppSettings, ThemeMode};

// Base constants used across UI modules
pub const SC_CARD_HOVER: Color32 = Color32::from_rgba_premultiplied(28, 30, 44, 190);
pub const SC_ORANGE: Color32 = Color32::from_rgb(255, 85, 0);
pub const SC_WHITE: Color32 = Color32::from_rgb(255, 255, 255);
pub const SC_TEXT: Color32 = Color32::from_rgb(245, 246, 250);

pub const SC_WAVE_UNPLAYED: Color32 = Color32::from_rgb(220, 220, 228);
pub const SC_WAVE_UNPLAYED_ROW: Color32 = Color32::from_rgb(138, 138, 150);
pub const SC_WAVE_REFLECT: Color32 = Color32::from_rgb(78, 78, 90);

pub const SC_ERROR: Color32 = Color32::from_rgb(255, 104, 104);
pub const SC_GREEN: Color32 = Color32::from_rgb(78, 206, 120);

/// Ready-made custom theme presets: (name, accent_rgb, bg_tint_rgb, glass_opacity)
pub const THEME_PRESETS: &[(&str, [u8; 3], [u8; 3], f32)] = &[
    ("SoundCloud", [255, 85, 0], [16, 16, 22], 0.80),
    ("Фиолетовый", [170, 106, 255], [20, 13, 34], 0.78),
    ("Изумруд", [46, 214, 150], [10, 24, 22], 0.78),
    ("Сакура", [255, 110, 170], [28, 14, 26], 0.78),
    ("Лёд", [88, 186, 255], [12, 20, 32], 0.76),
    ("Янтарь", [255, 178, 52], [26, 18, 11], 0.80),
    ("Моно", [228, 232, 242], [14, 15, 20], 0.82),
];

/// Dynamic runtime palette computed from the active theme mode (Dark / Light / Custom).
/// Designed with subtle translucent depth and hairline specular sheen (no heavy boxy borders).
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub is_light: bool,
    pub accent: Color32,
    pub bg_base: Color32,
    pub sidebar_bg: Color32,
    pub glass_bg: Color32,
    pub glass_soft: Color32,
    pub glass_active: Color32,
    pub glass_border: Color32,
    pub card_bg: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub text_subtle: Color32,
    pub cta_bg: Color32,
    pub cta_fg: Color32,
    pub sheen_alpha: u8,
}

impl Palette {
    pub fn from_settings(s: &AppSettings) -> Self {
        let alpha = (s.glass_opacity.clamp(0.42, 0.96) * 255.0) as u8;
        let premul = |r: u8, g: u8, b: u8, a: u8| {
            let af = a as f32 / 255.0;
            Color32::from_rgba_premultiplied(
                (r as f32 * af) as u8,
                (g as f32 * af) as u8,
                (b as f32 * af) as u8,
                a,
            )
        };

        match s.theme_mode {
            ThemeMode::Light => Self {
                is_light: true,
                accent: SC_ORANGE,
                bg_base: Color32::from_rgb(242, 244, 249),
                sidebar_bg: premul(255, 255, 255, alpha.saturating_sub(90).max(95)),
                glass_bg: premul(252, 253, 255, alpha.max(216)),
                glass_soft: premul(20, 24, 38, 16),
                glass_active: premul(20, 24, 38, 28),
                glass_border: premul(20, 24, 38, 22),
                card_bg: premul(255, 255, 255, 195),
                text: Color32::from_rgb(18, 20, 28),
                text_muted: Color32::from_rgb(84, 90, 110),
                text_subtle: Color32::from_rgb(126, 132, 152),
                cta_bg: Color32::from_rgb(18, 20, 28),
                cta_fg: Color32::WHITE,
                sheen_alpha: 135,
            },
            ThemeMode::Dark => Self {
                is_light: false,
                accent: SC_ORANGE,
                bg_base: Color32::from_rgb(11, 11, 15),
                // Soft seamless darkened wash (matches soundcloud_mod home.webp!)
                sidebar_bg: premul(0, 0, 0, 62),
                // Rich deep smoked-glass player / modal surface
                glass_bg: premul(14, 15, 20, alpha.max(198)),
                glass_soft: premul(255, 255, 255, 16),
                glass_active: premul(255, 255, 255, 34),
                glass_border: premul(255, 255, 255, 22),
                card_bg: premul(255, 255, 255, 14),
                text: SC_TEXT,
                text_muted: Color32::from_rgba_unmultiplied(245, 246, 250, 168),
                text_subtle: Color32::from_rgba_unmultiplied(245, 246, 250, 110),
                cta_bg: SC_WHITE,
                cta_fg: Color32::from_rgb(14, 15, 20),
                sheen_alpha: 30,
            },
            ThemeMode::Custom => {
                let [br, bg, bb] = s.bg_tint_rgb;
                let lum = 0.299 * br as f32 + 0.587 * bg as f32 + 0.114 * bb as f32;
                let is_light = lum > 165.0;
                let lift = |v: u8, d: i16| (v as i16 + d).clamp(0, 255) as u8;
                Self {
                    is_light,
                    accent: Color32::from_rgb(s.accent_rgb[0], s.accent_rgb[1], s.accent_rgb[2]),
                    bg_base: Color32::from_rgb(br, bg, bb),
                    sidebar_bg: if is_light {
                        premul(255, 255, 255, 100)
                    } else {
                        premul(0, 0, 0, 68)
                    },
                    glass_bg: premul(lift(br, 6), lift(bg, 6), lift(bb, 8), alpha.max(192)),
                    glass_soft: if is_light {
                        premul(18, 20, 30, 18)
                    } else {
                        premul(255, 255, 255, 18)
                    },
                    glass_active: if is_light {
                        premul(18, 20, 30, 32)
                    } else {
                        premul(255, 255, 255, 36)
                    },
                    glass_border: if is_light {
                        premul(18, 20, 30, 24)
                    } else {
                        premul(255, 255, 255, 24)
                    },
                    card_bg: if is_light {
                        premul(255, 255, 255, 185)
                    } else {
                        premul(255, 255, 255, 15)
                    },
                    text: if is_light {
                        Color32::from_rgb(18, 20, 28)
                    } else {
                        SC_TEXT
                    },
                    text_muted: if is_light {
                        Color32::from_rgb(76, 82, 104)
                    } else {
                        Color32::from_rgba_unmultiplied(245, 246, 250, 168)
                    },
                    text_subtle: if is_light {
                        Color32::from_rgb(116, 122, 142)
                    } else {
                        Color32::from_rgba_unmultiplied(245, 246, 250, 110)
                    },
                    cta_bg: if is_light {
                        Color32::from_rgb(18, 20, 28)
                    } else {
                        SC_WHITE
                    },
                    cta_fg: if is_light {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(14, 15, 20)
                    },
                    sheen_alpha: if is_light { 130 } else { 34 },
                }
            }
        }
    }
}

/// Deep realistic drop shadow for floating glass bars, modals, and hero covers.
pub fn glass_shadow(is_light: bool, strong: bool) -> Shadow {
    let alpha = if is_light {
        if strong { 38 } else { 22 }
    } else if strong {
        135
    } else {
        80
    };
    Shadow {
        offset: [0, if strong { 14 } else { 8 }],
        blur: if strong { 34 } else { 22 },
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, alpha),
    }
}

/// Paints a crisp 1px specular glass top-edge reflection highlight on floating panels.
pub fn paint_glass_sheen(painter: &Painter, rect: Rect, inset: f32, alpha: u8) {
    let col = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);
    let y = rect.top() + 0.75;
    painter.line_segment(
        [pos2(rect.left() + inset, y), pos2(rect.right() - inset, y)],
        Stroke::new(1.0_f32, col),
    );
}

/// Paints a refined borderless-feel layered glass surface with subtle top specular rim.
pub fn paint_glass_panel(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    bg: Color32,
    border: Color32,
    sheen_alpha: u8,
) {
    painter.rect(
        rect,
        CornerRadius::same(radius),
        bg,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    paint_glass_sheen(painter, rect, (radius as f32).max(10.0), sheen_alpha);
}

/// Safe linear RGBA interpolation (always keeps RGB <= A, never produces white flashes).
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix =
        |x: u8, y: u8| ((x as f32) + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_premultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

// Genuine static Manrope weights with full Cyrillic coverage (exact match to soundcloud_mod!)
const MANROPE_500: &[u8] = include_bytes!("../../assets/fonts/Manrope-500.ttf");
const MANROPE_600: &[u8] = include_bytes!("../../assets/fonts/Manrope-600.ttf");
const MANROPE_700: &[u8] = include_bytes!("../../assets/fonts/Manrope-700.ttf");
const MANROPE_800: &[u8] = include_bytes!("../../assets/fonts/Manrope-800.ttf");

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "manrope_500".to_owned(),
        Arc::new(FontData::from_static(MANROPE_500)),
    );
    fonts.font_data.insert(
        "manrope_600".to_owned(),
        Arc::new(FontData::from_static(MANROPE_600)),
    );
    fonts.font_data.insert(
        "manrope_700".to_owned(),
        Arc::new(FontData::from_static(MANROPE_700)),
    );
    fonts.font_data.insert(
        "manrope_800".to_owned(),
        Arc::new(FontData::from_static(MANROPE_800)),
    );

    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "manrope_500".to_owned());
    fonts
        .families
        .entry(FontFamily::Name("semibold".into()))
        .or_default()
        .push("manrope_600".to_owned());
    fonts
        .families
        .entry(FontFamily::Name("bold".into()))
        .or_default()
        .push("manrope_700".to_owned());
    fonts
        .families
        .entry(FontFamily::Name("display".into()))
        .or_default()
        .push("manrope_800".to_owned());

    // Keep fallback glyphs from default proportional font
    if let Some(prop) = fonts.families.get(&FontFamily::Proportional).cloned() {
        for fam in ["semibold", "bold", "display"] {
            let entry = fonts.families.entry(FontFamily::Name(fam.into())).or_default();
            for f in &prop {
                if !entry.contains(f) {
                    entry.push(f.clone());
                }
            }
        }
    }

    ctx.set_fonts(fonts);
}

pub fn semibold_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn bold_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn display_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name("display".into()))
}

pub fn apply_theme(ctx: &egui::Context) {
    install_fonts(ctx);
    apply_palette(ctx, Palette::from_settings(&AppSettings::default()));
}

pub fn apply_palette(ctx: &egui::Context, p: Palette) {
    let mut visuals = if p.is_light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = p.glass_bg;
    visuals.extreme_bg_color = p.glass_soft;
    visuals.faint_bg_color = p.card_bg;
    visuals.override_text_color = Some(p.text);

    visuals.selection.bg_fill =
        Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 110);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);

    visuals.window_corner_radius = CornerRadius::same(20);
    visuals.window_stroke = Stroke::new(1.0_f32, p.glass_border);
    visuals.window_shadow = glass_shadow(p.is_light, true);
    visuals.popup_shadow = glass_shadow(p.is_light, false);

    visuals.widgets.noninteractive.bg_fill = p.card_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    visuals.widgets.inactive.bg_fill = p.glass_soft;
    visuals.widgets.inactive.weak_bg_fill = p.glass_soft;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);

    visuals.widgets.hovered.bg_fill = p.glass_active;
    visuals.widgets.hovered.weak_bg_fill = p.glass_active;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);

    visuals.widgets.active.bg_fill = p.accent;
    visuals.widgets.active.weak_bg_fill = p.accent;
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, SC_WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);

    let mut style = (*ctx.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.scroll.bar_width = 4.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.handle_min_length = 32.0;
    style.animation_time = 0.16;
    ctx.set_style(style);
}
