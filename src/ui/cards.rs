use eframe::egui::{
    self, vec2, Color32, CornerRadius, FontId, Frame, Margin, RichText, Sense, Stroke,
};

use crate::models::{format_count, format_relative_age, Artist, Track};
use crate::ui::icons::{
    icon_button, paint_heart, paint_pause, paint_play, paint_playing_bars, paint_plus, paint_queue,
    paint_spinner, play_circle_button,
};
use crate::ui::images::{paint_artwork, ImageCache};
use crate::ui::theme::{bold_font, lerp_color, SC_WHITE};
use crate::ui::waveform::interactive_waveform;

fn ui_accent(ui: &egui::Ui) -> Color32 {
    ui.visuals().selection.stroke.color
}

fn ui_text(ui: &egui::Ui) -> Color32 {
    ui.visuals().text_color()
}

fn ui_muted(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(180, 182, 196)
    } else {
        Color32::from_rgb(78, 84, 108)
    }
}

fn ui_subtle(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(134, 136, 152)
    } else {
        Color32::from_rgb(118, 124, 146)
    }
}

fn ui_card(ui: &egui::Ui) -> Color32 {
    ui.visuals().faint_bg_color
}

fn ui_hover_fill(ui: &egui::Ui) -> Color32 {
    ui.visuals().widgets.hovered.bg_fill
}

fn ui_border(ui: &egui::Ui) -> Color32 {
    ui.visuals().widgets.noninteractive.bg_stroke.color
}

fn ui_active_row(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgba_premultiplied(50, 54, 78, 195)
    } else {
        Color32::from_rgba_premultiplied(196, 204, 224, 210)
    }
}

pub enum CardAction {
    None,
    Play(Track),
    OpenDetail(Track),
    ToggleLike(Track),
    AddToQueue(Track),
    AddToPlaylist(Track),
    Seek(Track, f32),
}

/// Frameless square SoundCloud 2026 Discover card (exact match to screenshot):
/// - Pure rounded square cover artwork (no heavy card border or box fill)
/// - Hover dark scrim + clean orange play circle
/// - Crisp bold Title + muted Artist directly underneath
pub fn discover_card(
    ui: &mut egui::Ui,
    track: &Track,
    size: f32,
    is_current: bool,
    is_playing: bool,
    is_loading: bool,
    images: &mut ImageCache,
) -> CardAction {
    let mut action = CardAction::None;

    ui.vertical(|ui| {
        ui.set_width(size);
        ui.spacing_mut().item_spacing.y = 4.0;

        let (art_rect, art_resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
        let tex = track
            .artwork_sized("t300x300")
            .and_then(|u| images.get_or_fetch(&u));
        paint_artwork(ui.painter(), art_rect, tex, track.id, CornerRadius::same(6));

        let accent = ui_accent(ui);
        let text_col_base = ui_text(ui);
        let muted = ui_muted(ui);
        let hover_t = ui
            .ctx()
            .animate_bool(ui.id().with(("dcard_h", track.id)), art_resp.hovered());

        // Smooth hover / active play overlay with animated play button scale
        if hover_t > 0.01 || is_current {
            let scrim_a = if art_resp.hovered() {
                (hover_t * 95.0) as u8
            } else {
                42
            };
            ui.painter().rect_filled(
                art_rect,
                CornerRadius::same(6),
                Color32::from_rgba_unmultiplied(0, 0, 0, scrim_a),
            );
            let center = art_rect.center();
            let radius = 20.0 + hover_t * 3.0;
            ui.painter().circle_filled(center, radius, accent);
            if is_current && is_loading {
                paint_spinner(ui.painter(), center, 9.5, SC_WHITE, ui.input(|i| i.time));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            } else if is_current && is_playing {
                paint_pause(ui.painter(), center, 15.0, SC_WHITE);
            } else {
                paint_play(ui.painter(), center + vec2(1.5, 0.0), 15.0, SC_WHITE);
            }
        }

        if art_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            action = CardAction::Play(track.clone());
        }

        // Bold 1-line title
        let title_col = if is_current { accent } else { text_col_base };
        let title_resp = ui.add(
            egui::Label::new(
                RichText::new(&track.title)
                    .font(bold_font(12.5))
                    .color(title_col),
            )
            .truncate()
            .sense(Sense::click()),
        );
        if title_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            action = CardAction::OpenDetail(track.clone());
        }

        // Muted 1-line artist
        ui.add(
            egui::Label::new(
                RichText::new(&track.artist)
                    .size(11.5)
                    .color(muted),
            )
            .truncate(),
        );
    });

    action
}

/// Compact SoundCloud right-sidebar "ARTISTS YOU SHOULD FOLLOW" row
/// with circular avatar, follower/track stats, and crisp white `Follow` button.
pub fn artist_follow_row(
    ui: &mut egui::Ui,
    artist: &Artist,
    is_following: bool,
    images: &mut ImageCache,
) -> bool {
    let mut toggled = false;
    let text_col = ui_text(ui);
    let subtle = ui_subtle(ui);
    let border = ui_border(ui);
    let is_dark = ui.visuals().dark_mode;
    ui.horizontal(|ui| {
        let (ar, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
        let tex = artist.avatar_url.as_deref().and_then(|u| images.get_or_fetch(u));
        paint_artwork(ui.painter(), ar, tex, artist.id, CornerRadius::same(21));

        ui.vertical(|ui| {
            ui.set_max_width(142.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(
                    RichText::new(&artist.username)
                        .font(bold_font(12.5))
                        .color(text_col),
                )
                .truncate(),
            );
            ui.label(
                RichText::new(format!(
                    "👤 {}   ||| {}",
                    format_count(artist.followers_count),
                    format_count(artist.track_count)
                ))
                .size(11.0)
                .color(subtle),
            );
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (label, bg, fg, stroke) = if is_following {
                ("Following", Color32::TRANSPARENT, text_col, Stroke::new(1.0_f32, border))
            } else if is_dark {
                ("Follow", SC_WHITE, Color32::from_rgb(14, 15, 22), Stroke::NONE)
            } else {
                ("Follow", Color32::from_rgb(20, 22, 32), SC_WHITE, Stroke::NONE)
            };
            let btn = egui::Button::new(
                RichText::new(label).font(bold_font(11.5)).color(fg),
            )
            .fill(bg)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(4))
            .min_size(vec2(66.0, 26.0));
            if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                toggled = true;
            }
        });
    });
    toggled
}

/// Compact SoundCloud right-sidebar "LIKES" row (46x46 cover + Artist + Title + stats).
pub fn sidebar_like_row(
    ui: &mut egui::Ui,
    track: &Track,
    is_current: bool,
    images: &mut ImageCache,
) -> CardAction {
    let mut action = CardAction::None;
    let accent = ui_accent(ui);
    let text_col = ui_text(ui);
    let muted = ui_muted(ui);
    let subtle = ui_subtle(ui);
    ui.horizontal(|ui| {
        let (ar, aresp) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::click());
        let tex = track
            .artwork_sized("t120x120")
            .and_then(|u| images.get_or_fetch(&u));
        paint_artwork(ui.painter(), ar, tex, track.id, CornerRadius::same(4));
        if aresp.hovered() {
            ui.painter().rect_filled(
                ar,
                CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(0, 0, 0, 120),
            );
            ui.painter().circle_filled(ar.center(), 13.0, accent);
            paint_play(ui.painter(), ar.center() + vec2(1.0, 0.0), 10.0, SC_WHITE);
        }
        if aresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            action = CardAction::Play(track.clone());
        }

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(RichText::new(&track.artist).size(11.0).color(muted))
                    .truncate(),
            );
            let tr = ui.add(
                egui::Label::new(
                    RichText::new(&track.title)
                        .font(bold_font(12.0))
                        .color(if is_current { accent } else { text_col }),
                )
                .truncate()
                .sense(Sense::click()),
            );
            if tr.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                action = CardAction::OpenDetail(track.clone());
            }
            ui.label(
                RichText::new(format!(
                    "▶ {}  ♥ {}  ↻ {}  💬 {}",
                    track.formatted_plays(),
                    track.formatted_likes(),
                    format_count(track.reposts_count),
                    format_count(track.comment_count),
                ))
                .size(10.0)
                .color(subtle),
            );
        });
    });
    action
}

/// SoundCloud-style wide track row with cover art, play button, metadata, and interactive waveform.
#[allow(clippy::too_many_arguments)]
pub fn track_row(
    ui: &mut egui::Ui,
    track: &Track,
    is_current: bool,
    is_playing: bool,
    is_loading: bool,
    progress: f32,
    is_liked: bool,
    images: &mut ImageCache,
) -> CardAction {
    let mut action = CardAction::None;

    let accent = ui_accent(ui);
    let text_col = ui_text(ui);
    let muted = ui_muted(ui);
    let subtle = ui_subtle(ui);
    let card_bg = ui_card(ui);
    let hover_bg = ui_hover_fill(ui);
    let border = ui_border(ui);
    let is_dark = ui.visuals().dark_mode;

    let bg = if is_current {
        if is_dark {
            Color32::from_rgba_premultiplied(36, 28, 28, 200)
        } else {
            Color32::from_rgba_premultiplied(240, 232, 228, 225)
        }
    } else {
        card_bg
    };

    Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, if is_current { accent } else { border }))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let art_size = 104.0;
                let (art_rect, art_resp) =
                    ui.allocate_exact_size(vec2(art_size, art_size), Sense::click());
                let tex = track
                    .artwork_sized("t300x300")
                    .and_then(|u| images.get_or_fetch(&u));
                paint_artwork(ui.painter(), art_rect, tex, track.id, CornerRadius::same(6));
                if art_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    action = CardAction::OpenDetail(track.clone());
                }

                ui.add_space(10.0);

                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let pb = play_circle_button(
                            ui,
                            36.0,
                            is_current && is_playing,
                            is_current && is_loading,
                        );
                        if pb.clicked() {
                            action = CardAction::Play(track.clone());
                        }
                        if is_current && is_playing {
                            let (br, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            crate::ui::icons::paint_playing_bars(
                                ui.painter(),
                                br.center(),
                                13.0,
                                accent,
                                ui.input(|i| i.time),
                                true,
                            );
                        }

                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new(&track.artist).size(12.0).color(muted),
                            );
                            let title_resp = ui.add(
                                egui::Label::new(
                                    RichText::new(&track.title)
                                        .font(bold_font(14.5))
                                        .color(if is_current { accent } else { text_col }),
                                )
                                .truncate()
                                .sense(Sense::click()),
                            );
                            if title_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                action = CardAction::OpenDetail(track.clone());
                            }
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                            let date_str = format_relative_age(&track.created_at);
                            if !date_str.is_empty() {
                                ui.label(RichText::new(date_str).size(11.0).color(subtle));
                            }
                            if !track.genre.is_empty() {
                                Frame::NONE
                                    .fill(hover_bg)
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::symmetric(8, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(format!("# {}", track.genre))
                                                .size(10.5)
                                                .color(muted),
                                        );
                                    });
                            }
                        });
                    });

                    ui.add_space(4.0);

                    let dur_secs = (track.duration_ms as f32) / 1000.0;
                    if let Some(seek_f) = interactive_waveform(
                        ui,
                        &track.waveform,
                        if is_current { progress } else { 0.0 },
                        dur_secs,
                        48.0,
                        false,
                        is_current,
                    ) {
                        action = CardAction::Seek(track.clone(), seek_f);
                    }

                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        if action_chip(ui, if is_liked { "♥ Лайк" } else { "♡ Лайк" }, is_liked)
                            .clicked()
                        {
                            action = CardAction::ToggleLike(track.clone());
                        }
                        if action_chip(ui, "+ В очередь", false).clicked() {
                            action = CardAction::AddToQueue(track.clone());
                        }
                        if action_chip(ui, "+ В плейлист", false).clicked() {
                            action = CardAction::AddToPlaylist(track.clone());
                        }
                        if track.is_snipped {
                            Frame::NONE
                                .fill(card_bg)
                                .stroke(Stroke::new(1.0_f32, accent))
                                .corner_radius(CornerRadius::same(3))
                                .inner_margin(Margin::symmetric(6, 1))
                                .show(ui, |ui| {
                                    ui.label(RichText::new("Go+ 30s").size(10.0).color(accent));
                                });
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(track.formatted_duration())
                                    .size(11.0)
                                    .color(subtle),
                            );
                            ui.label(
                                RichText::new(format!("♥ {}", track.formatted_likes()))
                                    .size(11.0)
                                    .color(subtle),
                            );
                            ui.label(
                                RichText::new(format!("▶ {}", track.formatted_plays()))
                                    .size(11.0)
                                    .color(subtle),
                            );
                        });
                    });
                });
            });
        });

    action
}

/// Clean minimalist SoundCloud Mod tracklist row (exact match to `Любимые треки` & `The Slow Rush`):
/// `# / playing bars` | `40x40 rounded cover` | `Title / Artist` | `+Queue` | `duration` | `orange heart`
#[allow(clippy::too_many_arguments)]
pub fn compact_track_row(
    ui: &mut egui::Ui,
    index: usize,
    track: &Track,
    is_current: bool,
    is_playing: bool,
    is_liked: bool,
    images: &mut ImageCache,
) -> CardAction {
    let mut action = CardAction::None;
    let h = 54.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    let anim = ui.ctx().animate_bool(ui.id().with(("crow", track.id, index)), hovered);

    let accent = ui_accent(ui);
    let text_col = ui_text(ui);
    let muted = ui_muted(ui);
    let subtle = ui_subtle(ui);
    let active_bg = ui_active_row(ui);
    let hover_bg = ui_hover_fill(ui);

    if ui.is_rect_visible(rect) {
        if is_current {
            ui.painter().rect_filled(rect, CornerRadius::same(10), active_bg);
        } else if anim > 0.01 {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(10),
                lerp_color(Color32::TRANSPARENT, hover_bg, anim * 0.72),
            );
        }
    }

    let mut row_rect = rect;
    row_rect.min.x += 12.0;
    row_rect.max.x -= 12.0;

    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(row_rect).layout(
        egui::Layout::left_to_right(egui::Align::Center),
    ));

    // Index or live animated equalizer bars
    let (num_r, _) = child.allocate_exact_size(vec2(26.0, 20.0), Sense::hover());
    if is_current && is_playing {
        paint_playing_bars(
            child.painter(),
            num_r.center(),
            13.0,
            accent,
            child.input(|i| i.time),
            true,
        );
    } else if hovered {
        paint_play(child.painter(), num_r.center() + vec2(1.0, 0.0), 11.0, text_col);
    } else {
        child.painter().text(
            num_r.center(),
            egui::Align2::CENTER_CENTER,
            (index + 1).to_string(),
            FontId::proportional(12.0),
            if is_current { accent } else { subtle },
        );
    }

    // 40x40 rounded cover (only fetch when visible to prevent scroll thrashing)
    let (art_r, _) = child.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let tex = track
            .artwork_sized("t120x120")
            .and_then(|u| images.get_or_fetch(&u));
        paint_artwork(child.painter(), art_r, tex, track.id, CornerRadius::same(7));
    }
    child.add_space(6.0);

    // Title + Artist
    let text_w = (child.available_width() - 140.0).max(80.0);
    child.vertical(|ui| {
        ui.set_max_width(text_w);
        ui.spacing_mut().item_spacing.y = 1.0;
        let t_resp = ui.add(
            egui::Label::new(
                RichText::new(&track.title)
                    .font(bold_font(13.0))
                    .color(if is_current { accent } else { text_col }),
            )
            .truncate()
            .sense(Sense::click()),
        );
        if t_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            action = CardAction::Play(track.clone());
        }
        ui.add(
            egui::Label::new(
                RichText::new(&track.artist)
                    .size(11.5)
                    .color(muted),
            )
            .truncate(),
        );
    });

    // Right actions: Heart, Duration, +Queue
    child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let like_col = if is_liked { accent } else { subtle };
        if icon_button(
            ui,
            26.0,
            if is_liked { "Убрать лайк" } else { "Лайк" },
            |p, c, col| paint_heart(p, c, 13.5, col, is_liked),
            like_col,
            accent,
        )
        .clicked()
        {
            action = CardAction::ToggleLike(track.clone());
        }

        ui.add_space(10.0);
        ui.label(
            RichText::new(track.formatted_duration())
                .size(11.5)
                .color(subtle),
        );

        if hovered {
            ui.add_space(6.0);
            if icon_button(
                ui,
                24.0,
                "Добавить в плейлист",
                |p, c, col| paint_plus(p, c, 12.5, col),
                muted,
                text_col,
            )
            .clicked()
            {
                action = CardAction::AddToPlaylist(track.clone());
            }
            ui.add_space(4.0);
            if icon_button(
                ui,
                24.0,
                "В очередь",
                |p, c, col| paint_queue(p, c, 12.0, col),
                muted,
                text_col,
            )
            .clicked()
            {
                action = CardAction::AddToQueue(track.clone());
            }
        }
    });

    if matches!(action, CardAction::None)
        && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    {
        action = CardAction::Play(track.clone());
    }

    action
}

pub fn action_chip(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let accent = ui_accent(ui);
    let text_col = ui_text(ui);
    let muted = ui_muted(ui);
    let is_dark = ui.visuals().dark_mode;
    let label_col = if active { text_col } else { muted };
    let bg = if active {
        if is_dark {
            Color32::from_rgba_unmultiplied(255, 255, 255, 34)
        } else {
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 30)
        }
    } else if is_dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 14)
    } else {
        Color32::from_rgba_unmultiplied(18, 20, 30, 14)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(11.5), label_col);
    let desired = galley.size() + vec2(20.0, 10.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = ui.rect_contains_pointer(rect);
        let h_anim = ui
            .ctx()
            .animate_bool(ui.id().with(("chip_h", label)), hovered);
        let hover_bg = if is_dark {
            Color32::from_rgba_unmultiplied(255, 255, 255, 28)
        } else {
            Color32::from_rgba_unmultiplied(18, 20, 30, 26)
        };
        let fill = if active {
            bg
        } else {
            lerp_color(bg, hover_bg, h_anim)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(14), fill);
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, if hovered { text_col } else { label_col });
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
