use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke};

use crate::models::format_secs;
use crate::ui::theme::{SC_WAVE_REFLECT, SC_WAVE_UNPLAYED, SC_WAVE_UNPLAYED_ROW};

/// Draws the signature interactive SoundCloud waveform with:
/// - upper vertical bars + dimmer lower reflection
/// - orange played fill, subtle unplayed bars
/// - hover preview highlight, vertical cursor line, and timestamp badge
/// - click or drag anywhere to seek!
///
/// Returns `Some(fraction 0.0..=1.0)` when the user clicks or drags to seek.
pub fn interactive_waveform(
    ui: &mut egui::Ui,
    samples: &[f32],
    progress: f32,
    duration_secs: f32,
    height: f32,
    bright_unplayed: bool,
    is_active: bool,
) -> Option<f32> {
    let avail_w = ui.available_width().max(80.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(avail_w, height), Sense::click_and_drag());

    let hover_frac = resp
        .hover_pos()
        .or_else(|| if resp.dragged() { resp.interact_pointer_pos() } else { None })
        .map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0));

    // Only commit seek on click or drag release so dragging across the waveform never spams seek!
    let seek_frac = if resp.clicked() || resp.drag_stopped() {
        resp.interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
            .map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0))
    } else {
        None
    };

    if ui.is_rect_visible(rect) {
        let is_dark = ui.visuals().dark_mode;
        let accent = ui.visuals().selection.stroke.color;
        let accent_reflect = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 145);
        let accent_preview = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 195);
        let painter = ui.painter_at(rect);
        let bar_w = 2.0_f32;
        let gap = 1.5_f32;
        let step = bar_w + gap;
        let bar_count = ((rect.width() / step).floor() as usize).max(1);

        let split_y = rect.top() + rect.height() * 0.68;
        let upper_max = (split_y - rect.top() - 2.0).max(4.0);
        let lower_max = (rect.bottom() - split_y - 2.0).max(2.0);
        let progress_clamped = progress.clamp(0.0, 1.0);

        let (unplayed_top, unplayed_dn) = if is_dark {
            (
                if bright_unplayed {
                    SC_WAVE_UNPLAYED
                } else {
                    SC_WAVE_UNPLAYED_ROW
                },
                SC_WAVE_REFLECT,
            )
        } else {
            (
                if bright_unplayed {
                    Color32::from_rgb(76, 82, 106)
                } else {
                    Color32::from_rgb(122, 128, 152)
                },
                Color32::from_rgb(180, 186, 206),
            )
        };

        for i in 0..bar_count {
            let frac = i as f32 / bar_count as f32;
            let amp = if samples.is_empty() {
                0.35
            } else {
                let idx = ((frac * samples.len() as f32) as usize).min(samples.len() - 1);
                samples[idx].clamp(0.08, 1.0)
            };

            let x = rect.left() + i as f32 * step;
            let h_up = (amp * upper_max).max(2.0);
            let h_dn = (amp * lower_max).max(1.5);

            let (col_up, col_dn) = if is_active && frac <= progress_clamped {
                (accent, accent_reflect)
            } else if let Some(hf) = hover_frac {
                let in_preview = if is_active {
                    let lo = progress_clamped.min(hf);
                    let hi = progress_clamped.max(hf);
                    frac >= lo && frac <= hi
                } else {
                    frac <= hf
                };
                if in_preview {
                    (accent_preview, accent_reflect)
                } else {
                    (unplayed_top, unplayed_dn)
                }
            } else {
                (unplayed_top, unplayed_dn)
            };

            let r_up = Rect::from_min_max(pos2(x, split_y - h_up), pos2(x + bar_w, split_y));
            let r_dn = Rect::from_min_max(pos2(x, split_y + 1.0), pos2(x + bar_w, split_y + 1.0 + h_dn));
            painter.rect_filled(r_up, CornerRadius::same(1), col_up);
            painter.rect_filled(r_dn, CornerRadius::same(1), col_dn);
        }

        // Subtle horizontal reflection divider line
        painter.line_segment(
            [pos2(rect.left(), split_y + 0.5), pos2(rect.right(), split_y + 0.5)],
            Stroke::new(
                1.0_f32,
                if is_dark {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 16)
                } else {
                    Color32::from_rgba_unmultiplied(0, 0, 0, 22)
                },
            ),
        );

        // Hover vertical cursor line + timestamp pill
        if let Some(hf) = hover_frac {
            let hx = rect.left() + hf * rect.width();
            painter.line_segment(
                [pos2(hx, rect.top()), pos2(hx, rect.bottom())],
                Stroke::new(1.0_f32, accent),
            );
            if duration_secs > 0.0 {
                let label = format_secs(hf * duration_secs);
                let pill_w = 38.0;
                let pill_h = 16.0;
                let px = (hx - pill_w * 0.5).clamp(rect.left(), (rect.right() - pill_w).max(rect.left()));
                let pill = Rect::from_min_size(pos2(px, rect.top() + 1.0), vec2(pill_w, pill_h));
                painter.rect_filled(pill, CornerRadius::same(3), ui.visuals().window_fill);
                painter.text(
                    pill.center(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(10.0),
                    ui.visuals().text_color(),
                );
            }
        }
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    seek_frac
}
