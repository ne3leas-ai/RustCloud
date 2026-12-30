use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind,
};

use crate::ui::theme::{lerp_color, SC_WHITE};

fn lerp_btn(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| ((x as f32) + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Paints the SoundCloud cloud + vertical waveform bars logo mark.
pub fn paint_cloud_logo(painter: &Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let ox = rect.left();
    let oy = rect.top();
    let base_y = oy + h * 0.84;

    let bars: &[(f32, f32)] = &[
        (0.04, 0.24),
        (0.12, 0.42),
        (0.20, 0.36),
        (0.28, 0.56),
        (0.36, 0.62),
    ];
    let bar_w = (w * 0.048).max(1.5);
    for &(xf, hf) in bars {
        let top = base_y - h * hf;
        let x = ox + w * xf;
        let br = Rect::from_min_max(pos2(x, top), pos2(x + bar_w, base_y));
        painter.rect_filled(br, CornerRadius::same((bar_w * 0.5).clamp(1.0, 255.0) as u8), color);
    }

    let body = Rect::from_min_max(
        pos2(ox + w * 0.43, oy + h * 0.48),
        pos2(ox + w * 0.89, base_y),
    );
    painter.rect_filled(body, CornerRadius::same((h * 0.16).clamp(1.0, 255.0) as u8), color);
    painter.circle_filled(pos2(ox + w * 0.62, oy + h * 0.40), h * 0.27, color);
    painter.circle_filled(pos2(ox + w * 0.83, oy + h * 0.65), h * 0.19, color);
    painter.circle_filled(pos2(ox + w * 0.47, oy + h * 0.55), h * 0.15, color);
}

/// Sleek circular Play/Pause button with subtle soft shadow and smooth hover lift.
pub fn play_white_circle(
    ui: &mut egui::Ui,
    size: f32,
    is_playing: bool,
    is_loading: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if ui.is_rect_visible(rect) {
        let hover_t = ui
            .ctx()
            .animate_bool(ui.id().with(("play_btn_h", rect.left() as i32)), resp.hovered());
        let bg = ui.visuals().text_color();
        let fg = if ui.visuals().dark_mode {
            Color32::from_rgb(12, 12, 16)
        } else {
            SC_WHITE
        };
        let center = rect.center();
        let radius = size * 0.5 * (1.0 + hover_t * 0.05);
        // Subtle floating shadow under main play disc
        ui.painter().circle_filled(
            center + vec2(0.0, 2.5),
            radius,
            Color32::from_rgba_unmultiplied(0, 0, 0, if ui.visuals().dark_mode { 75 } else { 32 }),
        );
        ui.painter().circle_filled(center, radius, bg);

        if is_loading {
            paint_spinner(ui.painter(), center, radius * 0.42, fg, ui.input(|i| i.time));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        } else if is_playing {
            paint_pause(ui.painter(), center, size * 0.34, fg);
        } else {
            paint_play(ui.painter(), center + vec2(size * 0.032, 0.0), size * 0.32, fg);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Accent circular Play/Pause button.
pub fn play_circle_button(
    ui: &mut egui::Ui,
    size: f32,
    is_playing: bool,
    is_loading: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if ui.is_rect_visible(rect) {
        let accent = ui.visuals().selection.stroke.color;
        let hover_t = ui
            .ctx()
            .animate_bool(ui.id().with(("play_c_h", rect.left() as i32, rect.top() as i32)), resp.hovered());
        let bg = lerp_btn(accent, SC_WHITE, hover_t * 0.14);
        let center = rect.center();
        let radius = size * 0.5 * (1.0 + hover_t * 0.04);
        ui.painter().circle_filled(center, radius, bg);

        if is_loading {
            paint_spinner(ui.painter(), center, radius * 0.46, SC_WHITE, ui.input(|i| i.time));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        } else if is_playing {
            paint_pause(ui.painter(), center, size * 0.36, SC_WHITE);
        } else {
            paint_play(ui.painter(), center + vec2(size * 0.035, 0.0), size * 0.35, SC_WHITE);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn icon_button(
    ui: &mut egui::Ui,
    size: f32,
    tooltip: &str,
    paint: impl FnOnce(&Painter, Pos2, Color32),
    normal: Color32,
    hover: Color32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if ui.is_rect_visible(rect) {
        let hov = ui.rect_contains_pointer(rect);
        let col = if hov { hover } else { normal };
        if hov {
            ui.painter().circle_filled(
                rect.center(),
                size * 0.46,
                if ui.visuals().dark_mode {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 14)
                } else {
                    Color32::from_rgba_unmultiplied(0, 0, 0, 12)
                },
            );
        }
        paint(ui.painter(), rect.center(), col);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

/// Minimalist thin hairline slider (replaces ugly default egui::Slider everywhere).
pub fn sleek_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    width: f32,
    accent: Color32,
    track_col: Color32,
    thumb_col: Color32,
    always_show_thumb: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click_and_drag());
    let mut changed = false;
    if (resp.clicked() || resp.dragged()) && max > min {
        if let Some(p) = resp.interact_pointer_pos() {
            let f = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            *value = min + f * (max - min);
            changed = true;
        }
    }
    let frac = if max > min {
        ((*value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if ui.is_rect_visible(rect) {
        let hovered = ui.rect_contains_pointer(rect) || resp.dragged();
        let h_anim = ui
            .ctx()
            .animate_bool(ui.id().with(("ss", rect.left() as i32, rect.top() as i32)), hovered);
        let cy = rect.center().y;
        let thick = 1.5 + h_anim * 0.7;
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(rect.left(), cy - thick), pos2(rect.right(), cy + thick)),
            CornerRadius::same(2),
            track_col,
        );
        let fill_x = rect.left() + frac * rect.width();
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(rect.left(), cy - thick), pos2(fill_x, cy + thick)),
            CornerRadius::same(2),
            accent,
        );
        if always_show_thumb || h_anim > 0.02 {
            let r = if always_show_thumb {
                5.0 + h_anim * 1.4
            } else {
                1.5 + h_anim * 4.0
            };
            ui.painter().circle_filled(pos2(fill_x, cy), r, thumb_col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    changed
}

/// Timeline scrubber that updates visually at 60 FPS while dragging, but ONLY commits
/// the seek on click or mouse release (`drag_stopped`) — eliminating audio stutter while scrubbing!
#[allow(clippy::too_many_arguments)]
pub fn sleek_slider_scrub(
    ui: &mut egui::Ui,
    frac: f32,
    width: f32,
    accent: Color32,
    track_col: Color32,
    thumb_col: Color32,
) -> Option<(f32, bool)> {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click_and_drag());
    let mut event: Option<(f32, bool)> = None;
    let pointer_frac = resp
        .interact_pointer_pos()
        .or_else(|| if resp.drag_stopped() { ui.input(|i| i.pointer.latest_pos()) } else { None })
        .map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0));

    let display_frac = if resp.dragged() {
        if let Some(f) = pointer_frac {
            event = Some((f, false));
            f
        } else {
            frac
        }
    } else if resp.drag_stopped() || resp.clicked() {
        if let Some(f) = pointer_frac {
            event = Some((f, true));
            f
        } else {
            frac
        }
    } else {
        frac
    }
    .clamp(0.0, 1.0);

    if ui.is_rect_visible(rect) {
        let hovered = ui.rect_contains_pointer(rect) || resp.dragged();
        let h_anim = ui
            .ctx()
            .animate_bool(ui.id().with(("sss", rect.left() as i32, rect.top() as i32)), hovered);
        let cy = rect.center().y;
        let thick = 1.5 + h_anim * 0.8;
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(rect.left(), cy - thick), pos2(rect.right(), cy + thick)),
            CornerRadius::same(2),
            track_col,
        );
        let fill_x = rect.left() + display_frac * rect.width();
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(rect.left(), cy - thick), pos2(fill_x, cy + thick)),
            CornerRadius::same(2),
            accent,
        );
        if h_anim > 0.02 {
            ui.painter().circle_filled(pos2(fill_x, cy), 1.5 + h_anim * 4.2, thumb_col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    event
}

/// Smooth animated macOS/iOS style pill toggle switch.
pub fn pill_toggle(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    on: bool,
    accent: Color32,
    off_bg: Color32,
) -> bool {
    let (tr, tresp) = ui.allocate_exact_size(vec2(38.0, 20.0), Sense::click());
    let anim = ui.ctx().animate_bool(ui.id().with(id_salt), on);
    if ui.is_rect_visible(tr) {
        ui.painter()
            .rect_filled(tr, CornerRadius::same(10), lerp_color(off_bg, accent, anim));
        let kx = (tr.left() + 10.0) + (tr.width() - 20.0) * anim;
        ui.painter().circle_filled(pos2(kx, tr.center().y + 0.6), 7.5, Color32::from_rgba_unmultiplied(0, 0, 0, 50));
        ui.painter().circle_filled(pos2(kx, tr.center().y), 7.5, SC_WHITE);
    }
    tresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Clean circular close (`×`) button for seamless custom glass modals & fullscreen views.
pub fn round_close_btn(ui: &mut egui::Ui, icon_col: Color32, hover_bg: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hov = ui.rect_contains_pointer(rect);
        if hov {
            ui.painter().circle_filled(rect.center(), 14.0, hover_bg);
        }
        paint_close(ui.painter(), rect.center(), 11.0, icon_col);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn paint_close(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.42;
    let s = Stroke::new(1.5_f32, color);
    painter.line_segment([center + vec2(-r, -r), center + vec2(r, r)], s);
    painter.line_segment([center + vec2(r, -r), center + vec2(-r, r)], s);
}

pub fn paint_plus(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.44;
    let s = Stroke::new(1.5_f32, color);
    painter.line_segment([center + vec2(-r, 0.0), center + vec2(r, 0.0)], s);
    painter.line_segment([center + vec2(0.0, -r), center + vec2(0.0, r)], s);
}

pub fn paint_edit(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.40;
    let s = Stroke::new(1.4_f32, color);
    // Crisp angled pencil outline
    let tip = center + vec2(-r, r);
    let head = center + vec2(r * 0.65, -r * 0.95);
    let a = center + vec2(-r * 0.52, r * 0.92);
    let b = center + vec2(r * 0.98, -r * 0.56);
    let c = center + vec2(-r * 0.95, r * 0.52);
    painter.add(egui::Shape::line(vec![tip, a, b, head, c, tip], s));
    painter.line_segment(
        [center + vec2(r * 0.25, -r * 0.58), center + vec2(r * 0.60, -r * 0.22)],
        s,
    );
}

pub fn paint_refresh(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.36;
    let s = Stroke::new(1.4_f32, color);
    let n = 14;
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let a = -0.35 + (i as f32 / (n - 1) as f32) * std::f32::consts::PI * 1.65;
        pts.push(pos2(center.x + a.cos() * r, center.y + a.sin() * r));
    }
    painter.add(egui::Shape::line(pts, s));
    let tip = pos2(center.x + (-0.35_f32).cos() * r, center.y + (-0.35_f32).sin() * r);
    painter.line_segment([tip + vec2(-3.2, -1.6), tip], s);
    painter.line_segment([tip + vec2(0.8, -3.4), tip], s);
}

pub fn paint_play(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.5;
    let pts = vec![
        center + vec2(-r * 0.62, -r * 0.88),
        center + vec2(r * 0.90, 0.0),
        center + vec2(-r * 0.62, r * 0.88),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

pub fn paint_pause(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let bw = (size * 0.24).max(2.3);
    let bh = size * 0.88;
    let offset = size * 0.22;
    let left = Rect::from_center_size(center + vec2(-offset, 0.0), vec2(bw, bh));
    let right = Rect::from_center_size(center + vec2(offset, 0.0), vec2(bw, bh));
    painter.rect_filled(left, CornerRadius::same(1), color);
    painter.rect_filled(right, CornerRadius::same(1), color);
}

pub fn paint_prev(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let h = size * 0.40;
    let bar = Rect::from_center_size(center + vec2(-size * 0.34, 0.0), vec2(1.7, h * 2.0));
    painter.rect_filled(bar, CornerRadius::same(1), color);
    let pts = vec![
        center + vec2(size * 0.35, -h),
        center + vec2(-size * 0.22, 0.0),
        center + vec2(size * 0.35, h),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

pub fn paint_next(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let h = size * 0.40;
    let bar = Rect::from_center_size(center + vec2(size * 0.34, 0.0), vec2(1.7, h * 2.0));
    painter.rect_filled(bar, CornerRadius::same(1), color);
    let pts = vec![
        center + vec2(-size * 0.35, -h),
        center + vec2(size * 0.22, 0.0),
        center + vec2(-size * 0.35, h),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

pub fn paint_heart(painter: &Painter, center: Pos2, size: f32, color: Color32, filled: bool) {
    let r = size * 0.27;
    let c1 = center + vec2(-r * 0.80, -r * 0.32);
    let c2 = center + vec2(r * 0.80, -r * 0.32);
    let tip = center + vec2(0.0, r * 1.55);
    if filled {
        painter.circle_filled(c1, r, color);
        painter.circle_filled(c2, r, color);
        let tri = vec![
            center + vec2(-r * 1.62, -r * 0.02),
            center + vec2(r * 1.62, -r * 0.02),
            tip,
        ];
        painter.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
    } else {
        // Clean smooth open-heart outline (bezier-like segments)
        let s = Stroke::new(1.35_f32, color);
        let mut pts = Vec::with_capacity(20);
        for i in 0..=8 {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 8.0);
            pts.push(c1 + vec2(a.cos() * r, a.sin() * r));
        }
        for i in 0..=8 {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 8.0);
            pts.push(c2 + vec2(a.cos() * r, a.sin() * r));
        }
        pts.push(tip);
        pts.push(pts[0]);
        painter.add(egui::Shape::line(pts, s));
    }
}

/// Crisp Lucide-style Shuffle icon (smooth curved crossing lanes + delicate arrowheads).
pub fn paint_shuffle(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let hw = size * 0.46;
    let hh = size * 0.28;
    let s = Stroke::new(1.35_f32, color);

    let lane = |sign: f32| -> Vec<Pos2> {
        let mut pts = Vec::with_capacity(13);
        for i in 0..=12 {
            let t = i as f32 / 12.0;
            let x = -hw + t * hw * 2.0;
            let ease = t * t * (3.0 - 2.0 * t);
            let y = sign * hh * (1.0 - 2.0 * ease);
            pts.push(center + vec2(x, y));
        }
        pts
    };

    painter.add(egui::Shape::line(lane(-1.0), s));
    painter.add(egui::Shape::line(lane(1.0), s));

    let ah = 2.2_f32;
    for y in [-hh, hh] {
        painter.line_segment([center + vec2(hw - ah, y - ah), center + vec2(hw, y)], s);
        painter.line_segment([center + vec2(hw - ah, y + ah), center + vec2(hw, y)], s);
    }
}

/// Crisp Lucide-style Repeat icon (two open parallel arcs with tiny corner arrows + optional "1").
pub fn paint_repeat(painter: &Painter, center: Pos2, size: f32, color: Color32, one: bool) {
    let hw = size * 0.45;
    let hh = size * 0.26;
    let s = Stroke::new(1.35_f32, color);
    let ah = 2.1_f32;

    // Top-right lane
    painter.add(egui::Shape::line(
        vec![
            center + vec2(-hw, 0.0),
            center + vec2(-hw, -hh * 0.72),
            center + vec2(-hw * 0.68, -hh),
            center + vec2(hw, -hh),
        ],
        s,
    ));
    painter.line_segment([center + vec2(hw - ah, -hh - ah), center + vec2(hw, -hh)], s);
    painter.line_segment([center + vec2(hw - ah, -hh + ah), center + vec2(hw, -hh)], s);

    // Bottom-left lane
    painter.add(egui::Shape::line(
        vec![
            center + vec2(hw, 0.0),
            center + vec2(hw, hh * 0.72),
            center + vec2(hw * 0.68, hh),
            center + vec2(-hw, hh),
        ],
        s,
    ));
    painter.line_segment([center + vec2(-hw + ah, hh - ah), center + vec2(-hw, hh)], s);
    painter.line_segment([center + vec2(-hw + ah, hh + ah), center + vec2(-hw, hh)], s);

    if one {
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            "1",
            egui::FontId::proportional(size * 0.44),
            color,
        );
    }
}

pub fn paint_volume(painter: &Painter, center: Pos2, size: f32, color: Color32, muted: bool) {
    let hw = size * 0.44;
    let body = Rect::from_center_size(center + vec2(-hw * 0.56, 0.0), vec2(size * 0.20, size * 0.30));
    painter.rect_filled(body, CornerRadius::same(1), color);
    let cone = vec![
        center + vec2(-hw * 0.38, -size * 0.14),
        center + vec2(hw * 0.04, -size * 0.38),
        center + vec2(hw * 0.04, size * 0.38),
        center + vec2(-hw * 0.38, size * 0.14),
    ];
    painter.add(egui::Shape::convex_polygon(cone, color, Stroke::NONE));

    let s = Stroke::new(1.35_f32, color);
    if muted {
        painter.line_segment([center + vec2(hw * 0.28, -3.5), center + vec2(hw * 0.85, 3.5)], s);
        painter.line_segment([center + vec2(hw * 0.85, -3.5), center + vec2(hw * 0.28, 3.5)], s);
    } else {
        painter.line_segment([center + vec2(hw * 0.34, -3.0), center + vec2(hw * 0.34, 3.0)], s);
        painter.line_segment([center + vec2(hw * 0.68, -5.2), center + vec2(hw * 0.68, 5.2)], s);
    }
}

pub fn paint_queue(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let hw = size * 0.40;
    let s = Stroke::new(1.4_f32, color);
    for dy in [-4.0_f32, 0.0, 4.0] {
        painter.line_segment([center + vec2(-hw, dy), center + vec2(hw, dy)], s);
    }
}

pub fn paint_search(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.4_f32, color);
    let r = size * 0.28;
    let c = center + vec2(-1.4, -1.4);
    painter.circle_stroke(c, r, s);
    painter.line_segment([c + vec2(r * 0.72, r * 0.72), center + vec2(size * 0.38, size * 0.38)], s);
}

pub fn paint_chevron_right(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.6_f32, color);
    let d = size * 0.28;
    painter.line_segment([center + vec2(-d * 0.5, -d), center + vec2(d * 0.55, 0.0)], s);
    painter.line_segment([center + vec2(d * 0.55, 0.0), center + vec2(-d * 0.5, d)], s);
}

pub fn paint_chevron_left(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.6_f32, color);
    let d = size * 0.28;
    painter.line_segment([center + vec2(d * 0.5, -d), center + vec2(-d * 0.55, 0.0)], s);
    painter.line_segment([center + vec2(-d * 0.55, 0.0), center + vec2(d * 0.5, d)], s);
}

pub fn paint_gear(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.4_f32, color);
    painter.circle_stroke(center, size * 0.25, s);
    for i in 0..8 {
        let a = (i as f32) * std::f32::consts::FRAC_PI_4;
        let p1 = center + vec2(a.cos(), a.sin()) * (size * 0.29);
        let p2 = center + vec2(a.cos(), a.sin()) * (size * 0.42);
        painter.line_segment([p1, p2], s);
    }
}

pub fn paint_eq(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.35_f32, color);
    let h = size * 0.40;
    let offsets = [(-0.34_f32, -0.16_f32), (0.0, 0.20), (0.34, -0.06)];
    for (xf, yf) in offsets {
        let x = center.x + size * xf;
        painter.line_segment([pos2(x, center.y - h), pos2(x, center.y + h)], s);
        painter.circle_filled(pos2(x, center.y + size * yf), 2.1, color);
    }
}

pub fn paint_mic(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.35_f32, color);
    let cap = Rect::from_center_size(center + vec2(0.0, -size * 0.12), vec2(size * 0.30, size * 0.44));
    painter.rect_stroke(cap, CornerRadius::same(4), s, StrokeKind::Inside);
    painter.line_segment(
        [center + vec2(-size * 0.28, size * 0.08), center + vec2(0.0, size * 0.28)],
        s,
    );
    painter.line_segment(
        [center + vec2(size * 0.28, size * 0.08), center + vec2(0.0, size * 0.28)],
        s,
    );
    painter.line_segment(
        [center + vec2(0.0, size * 0.28), center + vec2(0.0, size * 0.42)],
        s,
    );
}

pub fn paint_wave_bars(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let bars = [0.34_f32, 0.72, 1.0, 0.62, 0.30];
    let w = (size * 0.095).max(1.4);
    let gap = w * 0.95;
    let total = bars.len() as f32 * w + (bars.len() - 1) as f32 * gap;
    for (i, hf) in bars.iter().enumerate() {
        let x = center.x - total * 0.5 + i as f32 * (w + gap);
        let r = Rect::from_center_size(pos2(x + w * 0.5, center.y), vec2(w, size * 0.82 * hf));
        painter.rect_filled(r, CornerRadius::same(1), color);
    }
}

pub fn paint_compass(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.35_f32, color);
    painter.circle_stroke(center, size * 0.40, s);
    let pts = vec![
        center + vec2(size * 0.16, -size * 0.16),
        center + vec2(size * 0.04, size * 0.07),
        center + vec2(-size * 0.16, size * 0.16),
        center + vec2(-size * 0.04, -size * 0.07),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

pub fn paint_clock(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.35_f32, color);
    painter.circle_stroke(center, size * 0.39, s);
    painter.line_segment([center, center + vec2(0.0, -size * 0.21)], s);
    painter.line_segment([center, center + vec2(size * 0.16, size * 0.07)], s);
}

pub fn paint_playing_bars(painter: &Painter, center: Pos2, size: f32, color: Color32, time: f64, playing: bool) {
    let w = (size * 0.16).max(2.0);
    let gap = w * 0.8;
    let total = 3.0 * w + 2.0 * gap;
    for i in 0..3 {
        let phase = time as f32 * (5.2 + i as f32 * 1.1) + i as f32 * 1.8;
        let amp = if playing {
            0.28 + 0.72 * ((phase.sin() * 0.5 + 0.5) * 0.85 + 0.15)
        } else {
            0.28
        };
        let bh = size * amp;
        let x = center.x - total * 0.5 + i as f32 * (w + gap);
        let bottom = center.y + size * 0.45;
        let r = Rect::from_min_max(pos2(x, bottom - bh), pos2(x + w, bottom));
        painter.rect_filled(r, CornerRadius::same(1), color);
    }
}

pub fn paint_spinner(painter: &Painter, center: Pos2, radius: f32, color: Color32, time: f64) {
    let n = 10;
    let angle_offset = (time * 6.0) as f32;
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let a = angle_offset + (i as f32 / n as f32) * std::f32::consts::PI * 1.45;
        pts.push(pos2(center.x + a.cos() * radius, center.y + a.sin() * radius));
    }
    painter.add(egui::Shape::line(pts, Stroke::new(2.0_f32, color)));
}
