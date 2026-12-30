use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::{
    self, pos2, vec2, Align, Align2, CentralPanel, Color32, CornerRadius, FontId, Frame, Key,
    Layout, Margin, Rect, RichText, ScrollArea, Sense, SidePanel, Stroke, StrokeKind, TextEdit,
    TopBottomPanel,
};
use rand::seq::SliceRandom;

use crate::api::auth::{clear_webview_session, run_embedded_login};
use crate::api::SoundCloudClient;
use crate::audio::eq::{EQ_BANDS, EQ_LABELS, EQ_PRESETS};
use crate::audio::hls::{download_hls_stream, stream_hls_progressive, StreamingBuffer};
use crate::audio::AudioEngine;
use crate::lyrics::{fetch_lyrics, LyricsData};
use crate::models::{
    format_secs, AppView, Artist, AudioQuality, LibraryTab, PersistedData, PlaylistSort,
    RepeatMode, ThemeMode, Track, UserPlaylist, UserProfile,
};
use crate::platform::{open_folder, open_in_system, trim_process_memory};
use crate::storage::Storage;
use crate::ui::ambient::{AmbientRenderer, CoverLight};
use crate::ui::cards::{
    action_chip, artist_follow_row, compact_track_row, discover_card, sidebar_like_row, track_row,
    CardAction,
};
use crate::ui::icons::{
    icon_button, paint_chevron_left, paint_chevron_right, paint_clock, paint_cloud_logo,
    paint_compass, paint_edit, paint_eq, paint_gear, paint_heart, paint_mic, paint_next,
    paint_pause, paint_play, paint_playing_bars, paint_plus, paint_prev, paint_queue,
    paint_refresh, paint_repeat, paint_search, paint_shuffle, paint_spinner, paint_volume,
    paint_wave_bars, pill_toggle, play_circle_button, play_white_circle, round_close_btn,
    sleek_slider, sleek_slider_scrub,
};
use crate::ui::images::{paint_artwork, ImageCache};
use crate::ui::theme::{
    apply_palette, apply_theme, bold_font, display_font, glass_shadow, lerp_color,
    paint_glass_panel, paint_glass_sheen, semibold_font, Palette, SC_ERROR, SC_GREEN, SC_WHITE,
    THEME_PRESETS,
};
use crate::ui::waveform::interactive_waveform;

const VIBES: &[(&str, &str)] = &[
    ("all-music", "Любой вайб"),
    ("ambient", "Фокус"),
    ("electronic", "Энергия"),
    ("rbsoul", "Чилл"),
    ("trap", "Ночь"),
    ("drumnbass", "Тренировка"),
];

const GENRES: &[(&str, &str)] = &[
    ("all-music", "Все"),
    ("hiphoprap", "Hip-Hop & Rap"),
    ("electronic", "Electronic"),
    ("trap", "Trap"),
    ("pop", "Pop"),
    ("rock", "Rock"),
    ("house", "House"),
    ("drumnbass", "Drum & Bass"),
    ("ambient", "Ambient"),
    ("rbsoul", "R&B & Soul"),
];

const ARTIST_QUERIES: &[&str] = &[
    "hip hop producer",
    "electronic dj",
    "soundcloud rapper",
    "indie artist",
    "phonk",
];

enum AppEvent {
    ClientIdReady(Result<String, String>),
    ProfileLoaded(Result<UserProfile, String>),
    CloudLikesLoaded(Vec<Track>),
    CloudHistoryLoaded(Vec<Track>),
    CloudPlaylistsLoaded(Vec<UserPlaylist>),
    CloudPlaylistCreated(Result<UserPlaylist, String>),
    PlaylistTrackAdded { pl_id: u64, track_id: u64, pl_name: String, result: Result<(), String> },
    PlaylistRenamed { new_name: String, result: Result<(), String> },
    PlaylistTracksLoaded { playlist_id: u64, tracks: Vec<Track> },
    ChartsLoaded { genre: String, result: Result<Vec<Track>, String> },
    MixedLoaded(Vec<Track>),
    ArtistsLoaded(Vec<Artist>),
    FeedLoaded(Result<Vec<Track>, String>),
    SearchTracksLoaded(Result<Vec<Track>, String>),
    SearchUsersLoaded(Result<Vec<Artist>, String>),
    WaveformLoaded { track_id: u64, samples: Vec<f32> },
    LyricsLoaded(LyricsData),
    RelatedTracksLoaded { tracks: Vec<Track>, play_now: bool },
    UpdateAvailable(crate::updater::UpdateInfo),
    UpdateDownloadDone(Result<std::path::PathBuf, String>),
    OAuthFlowDone(Result<String, String>),
    AudioProgress { gen: u64, track_id: u64, duration_secs: f32, progress: f32 },
    AudioStreamReady { gen: u64, track_id: u64, stream: std::sync::Arc<StreamingBuffer>, duration_secs: f32 },
    AudioBytes { gen: u64, track_id: u64, bytes: Vec<u8>, duration_secs: f32 },
    AudioError { gen: u64, track_id: u64, msg: String },
    PrefetchedBytes { track_id: u64, bytes: Vec<u8> },
    Toast(String),
}

pub struct RustCloudApp {
    rt: tokio::runtime::Runtime,
    storage: Storage,
    data: PersistedData,
    api: SoundCloudClient,
    audio: AudioEngine,
    images: ImageCache,
    ambient: AmbientRenderer,

    ev_tx: mpsc::Sender<AppEvent>,
    ev_rx: mpsc::Receiver<AppEvent>,

    // Navigation & modals
    view: AppView,
    last_view: AppView,
    view_fade: f32,
    library_tab: LibraryTab,
    show_queue: bool,
    show_eq: bool,
    show_settings: bool,
    focus_search: bool,
    search_query: String,
    active_genre: String,
    wave_discovery: bool, // false = Знакомое, true = Открытия
    wave_idx: usize,

    // Carousel offsets
    more_offset: usize,
    recent_offset: usize,
    mixed_offset: usize,
    artist_query_idx: usize,

    // Data lists
    charts_tracks: Vec<Track>,
    mixed_tracks: Vec<Track>,
    suggested_artists: Vec<Artist>,
    charts_loading: bool,
    feed_tracks: Vec<Track>,
    feed_loading: bool,
    search_tracks: Vec<Track>,
    search_users: Vec<Artist>,
    search_loading: bool,
    detail_track: Option<Track>,

    // Lyrics
    lyrics: Option<LyricsData>,
    lyrics_loading_for: Option<u64>,
    lyrics_manual_query: String,
    lyrics_manual_artist: String,
    lyrics_query_for_id: Option<u64>,
    last_lyric_idx: Option<usize>,
    show_lyrics_search: bool,
    autoplay_loading: bool,
    available_update: Option<crate::updater::UpdateInfo>,
    update_downloading: bool,
    discord_rpc: crate::discord_rpc::DiscordRpc,

    // Playback queue
    queue: Vec<Track>,
    queue_index: Option<usize>,
    current_track: Option<Track>,
    last_ended_nonce: u64,
    scrub_preview: Option<f32>,

    // Playlist modal & rename state
    new_playlist_name: String,
    new_playlist_cloud: bool,
    add_to_playlist_track: Option<Track>,
    renaming_playlist_id: Option<u64>,
    rename_playlist_input: String,

    // Playlists & Likes filter state
    playlist_loading_id: Option<u64>,
    likes_artist_filter: Option<String>,
    likes_search: String,

    // Auth state
    auth_busy: bool,
    auth_error: Option<String>,

    // Status / notifications
    status_error: Option<String>,
    toast: Option<(String, f64)>,

    // Animation, theme & memory trim state (iOS spring physics!)
    wave_slide: f32,
    wave_vel: f32,
    nav_pill_y: f32,
    nav_pill_ready: bool,
    eq_anim: f32,
    settings_anim: f32,
    pl_modal_anim: f32,
    queue_anim: f32,
    last_trimmed_at: f64,
    last_playing_state: bool,
    last_theme_sig: (ThemeMode, [u8; 3], [u8; 3], u32),
    pending_restore_seek: Option<f32>,
    pending_restore_track_id: Option<u64>,
    last_state_saved_at: f64,
}

impl RustCloudApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("Failed to create tokio runtime");

        let storage = Storage::init();
        let data = storage.load_state();
        apply_palette(&cc.egui_ctx, Palette::from_settings(&data.settings));

        let initial_cid = if !data.settings.manual_client_id.trim().is_empty() {
            Some(data.settings.manual_client_id.trim().to_string())
        } else {
            data.settings.cached_client_id.clone()
        };

        let api = SoundCloudClient::new(initial_cid, data.settings.oauth_token.clone())
            .expect("Failed to initialize SoundCloud client");

        let audio = AudioEngine::new(
            storage.audio_cache_dir.clone(),
            data.settings.cache_enabled,
            data.settings.cache_limit_mb,
        );
        audio.set_volume(if data.settings.muted {
            0.0
        } else {
            data.settings.volume
        });

        let images = ImageCache::new(
            storage.covers_dir.clone(),
            api.http().clone(),
            rt.handle().clone(),
        );

        let (ev_tx, ev_rx) = mpsc::channel();
        let has_oauth = !data.settings.oauth_token.trim().is_empty();
        let theme_sig = (
            data.settings.theme_mode,
            data.settings.accent_rgb,
            data.settings.bg_tint_rgb,
            (data.settings.glass_opacity * 100.0).round() as u32,
        );

        let mut app = Self {
            rt,
            storage,
            data,
            api,
            audio,
            images,
            ambient: AmbientRenderer::default(),
            ev_tx,
            ev_rx,
            view: AppView::Wave,
            last_view: AppView::Wave,
            view_fade: 1.0,
            library_tab: LibraryTab::Likes,
            show_queue: false,
            show_eq: false,
            show_settings: false,
            focus_search: false,
            search_query: String::new(),
            active_genre: "all-music".to_string(),
            wave_discovery: false,
            wave_idx: 0,
            more_offset: 0,
            recent_offset: 0,
            mixed_offset: 0,
            artist_query_idx: 0,
            charts_tracks: Vec::new(),
            mixed_tracks: Vec::new(),
            suggested_artists: Vec::new(),
            charts_loading: false,
            feed_tracks: Vec::new(),
            feed_loading: false,
            search_tracks: Vec::new(),
            search_users: Vec::new(),
            search_loading: false,
            detail_track: None,
            lyrics: None,
            lyrics_loading_for: None,
            lyrics_manual_query: String::new(),
            lyrics_manual_artist: String::new(),
            lyrics_query_for_id: None,
            last_lyric_idx: None,
            show_lyrics_search: false,
            autoplay_loading: false,
            available_update: None,
            update_downloading: false,
            discord_rpc: crate::discord_rpc::DiscordRpc::new(),
            queue: Vec::new(),
            queue_index: None,
            current_track: None,
            last_ended_nonce: 0,
            scrub_preview: None,
            new_playlist_name: String::new(),
            new_playlist_cloud: true,
            add_to_playlist_track: None,
            renaming_playlist_id: None,
            rename_playlist_input: String::new(),
            playlist_loading_id: None,
            likes_artist_filter: None,
            likes_search: String::new(),
            auth_busy: false,
            auth_error: None,
            status_error: None,
            toast: None,
            wave_slide: 0.0,
            wave_vel: 0.0,
            nav_pill_y: 0.0,
            nav_pill_ready: false,
            eq_anim: 0.0,
            settings_anim: 0.0,
            pl_modal_anim: 0.0,
            queue_anim: 0.0,
            last_trimmed_at: 0.0,
            last_playing_state: false,
            last_theme_sig: theme_sig,
            pending_restore_seek: None,
            pending_restore_track_id: None,
            last_state_saved_at: 0.0,
        };

        app.refresh_client_id_if_needed();
        if has_oauth {
            app.sync_account();
        } else {
            app.load_charts("all-music");
            app.load_mixed();
        }
        app.load_suggested_artists();
        if let Some(last) = app.data.last_track.clone() {
            let saved_pos = app.data.last_position_secs.max(0.0);
            app.current_track = Some(last.clone());
            app.pending_restore_track_id = Some(last.id);
            if saved_pos > 1.0 {
                app.pending_restore_seek = Some(saved_pos);
            }
        }
        {
            let http = reqwest::Client::new();
            let tx = app.ev_tx.clone();
            app.rt.spawn(async move {
                if let Ok(Some(info)) = crate::updater::check_for_update(&http).await {
                    let _ = tx.send(AppEvent::UpdateAvailable(info));
                }
            });
        }
        app
    }

    fn show_toast(&mut self, msg: impl Into<String>, now: f64) {
        self.toast = Some((msg.into(), now + 2.6));
    }

    fn save(&self) {
        self.storage.save_state(&self.data);
    }

    fn wave_tracks(&self) -> Vec<Track> {
        // When logged in, prioritize the user's real SoundCloud music (Likes / Feed / History)
        // instead of generic test/fallback search queries.
        if self.data.profile.is_some() && self.active_genre == "all-music" {
            let mut own = Vec::new();
            let src = if self.wave_discovery {
                [self.feed_tracks.as_slice(), self.mixed_tracks.as_slice()]
            } else {
                [self.data.likes.as_slice(), self.data.history.as_slice()]
            };
            for list in src {
                for t in list {
                    if !own.iter().any(|x: &Track| x.id == t.id) {
                        own.push(t.clone());
                    }
                }
            }
            if !own.is_empty() {
                return own;
            }
        }
        let mut out = if self.wave_discovery && !self.mixed_tracks.is_empty() {
            self.mixed_tracks.clone()
        } else {
            self.charts_tracks.clone()
        };
        if out.is_empty() {
            out = self.data.likes.clone();
        }
        if out.is_empty() {
            out = self.mixed_tracks.clone();
        }
        out
    }

    fn theme_sig(&self) -> (ThemeMode, [u8; 3], [u8; 3], u32) {
        (
            self.data.settings.theme_mode,
            self.data.settings.accent_rgb,
            self.data.settings.bg_tint_rgb,
            (self.data.settings.glass_opacity * 100.0).round() as u32,
        )
    }

    fn refresh_client_id_if_needed(&self) {
        let api = self.api.clone();
        let tx = self.ev_tx.clone();
        self.rt.spawn(async move {
            let res = api.ensure_client_id().await.map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::ClientIdReady(res));
        });
    }

    fn sync_account(&mut self) {
        self.auth_busy = true;
        self.auth_error = None;
        let api = self.api.clone();
        let tx = self.ev_tx.clone();
        self.rt.spawn(async move {
            match api.fetch_me().await {
                Ok(profile) => {
                    let uid = profile.id;
                    let _ = tx.send(AppEvent::ProfileLoaded(Ok(profile)));
                    if let Ok(likes) = api.fetch_user_likes(uid, 30).await {
                        let _ = tx.send(AppEvent::CloudLikesLoaded(likes));
                    }
                    if let Ok(hist) = api.fetch_play_history(15).await {
                        let _ = tx.send(AppEvent::CloudHistoryLoaded(hist));
                    }
                    if let Ok(pls) = api.fetch_library_playlists(50, Some(uid)).await {
                        let _ = tx.send(AppEvent::CloudPlaylistsLoaded(pls));
                    }
                    if let Ok(feed) = api.fetch_feed(25).await {
                        let _ = tx.send(AppEvent::FeedLoaded(Ok(feed)));
                    }
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ProfileLoaded(Err(e.to_string())));
                }
            }
        });
    }

    fn open_playlist(&mut self, pl_id: u64) {
        self.view = AppView::PlaylistDetail(pl_id);
        let is_cloud = self
            .data
            .playlists
            .iter()
            .find(|p| p.id == pl_id)
            .map(|p| p.is_cloud)
            .unwrap_or(false);
        if is_cloud {
            self.playlist_loading_id = Some(pl_id);
            let api = self.api.clone();
            let tx = self.ev_tx.clone();
            self.rt.spawn(async move {
                if let Ok(tracks) = api.fetch_playlist_tracks(pl_id).await {
                    let _ = tx.send(AppEvent::PlaylistTracksLoaded {
                        playlist_id: pl_id,
                        tracks,
                    });
                }
            });
        }
    }

    fn sign_out(&mut self, now: f64) {
        self.data.settings.oauth_token.clear();
        self.data.profile = None;
        self.api.set_oauth_token(String::new());
        clear_webview_session(&self.storage.data_dir);
        self.save();
        self.show_toast("Вы вышли из аккаунта SoundCloud", now);
    }

    fn launch_embedded_login(&mut self, signup: bool, now: f64) {
        if self.auth_busy {
            self.show_toast("Окно входа уже открыто", now);
            return;
        }
        self.auth_busy = true;
        self.auth_error = None;
        self.show_toast(
            if signup {
                "Открыто окно регистрации SoundCloud..."
            } else {
                "Открыто окно входа SoundCloud..."
            },
            now,
        );
        let tx = self.ev_tx.clone();
        std::thread::Builder::new()
            .name("rustcloud-login".into())
            .spawn(move || {
                let res = run_embedded_login(signup).map_err(|e| e.to_string());
                let _ = tx.send(AppEvent::OAuthFlowDone(res));
            })
            .ok();
    }

    fn load_charts(&mut self, genre: &str) {
        self.active_genre = genre.to_string();
        self.more_offset = 0;
        self.wave_idx = 0;
        self.charts_loading = true;
        self.status_error = None;
        let api = self.api.clone();
        let tx = self.ev_tx.clone();
        let g = genre.to_string();
        self.rt.spawn(async move {
            let result = api.fetch_charts(&g, 24).await.map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::ChartsLoaded { genre: g, result });
        });
    }

    fn load_mixed(&self) {
        let api = self.api.clone();
        let tx = self.ev_tx.clone();
        self.rt.spawn(async move {
            if let Ok(tracks) = api.fetch_discover_mixed(20).await {
                let _ = tx.send(AppEvent::MixedLoaded(tracks));
            }
        });
    }

    fn load_suggested_artists(&mut self) {
        let q = ARTIST_QUERIES[self.artist_query_idx % ARTIST_QUERIES.len()];
        self.artist_query_idx = self.artist_query_idx.wrapping_add(1);
        let api = self.api.clone();
        let tx = self.ev_tx.clone();
        self.rt.spawn(async move {
            if let Ok(artists) = api.fetch_suggested_artists(q, 5).await {
                let _ = tx.send(AppEvent::ArtistsLoaded(artists));
            }
        });
    }

    fn load_feed(&mut self) {
        self.feed_loading = true;
        self.status_error = None;
        let api = self.api.clone();
        let tx = self.ev_tx.clone();
        self.rt.spawn(async move {
            let result = api.fetch_feed(25).await.map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::FeedLoaded(result));
        });
    }

    fn run_search(&mut self) {
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.view = AppView::Search;
        self.search_loading = true;
        self.status_error = None;

        let api = self.api.clone();
        let tx = self.ev_tx.clone();
        let q1 = q.clone();
        self.rt.spawn(async move {
            let res = api.search_tracks(&q1, 25).await.map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::SearchTracksLoaded(res));
        });

        let api2 = self.api.clone();
        let tx2 = self.ev_tx.clone();
        self.rt.spawn(async move {
            let res = api2.search_users(&q, 8).await.map_err(|e| e.to_string());
            let _ = tx2.send(AppEvent::SearchUsersLoaded(res));
        });
    }

    fn ensure_lyrics_for(&mut self, track: &Track) {
        if self.lyrics_query_for_id != Some(track.id) {
            self.lyrics_manual_query = track.title.clone();
            self.lyrics_manual_artist = track.artist.clone();
            self.lyrics_query_for_id = Some(track.id);
            self.last_lyric_idx = None;
        }
        if self.lyrics.as_ref().map(|l| l.track_id) == Some(track.id)
            || self.lyrics_loading_for == Some(track.id)
        {
            return;
        }
        self.fetch_lyrics_query(track.id, track.title.clone(), track.artist.clone());
    }

    fn fetch_lyrics_query(&mut self, tid: u64, title: String, artist: String) {
        self.lyrics_loading_for = Some(tid);
        self.last_lyric_idx = None;
        let http = self.api.http().clone();
        let tx = self.ev_tx.clone();
        self.rt.spawn(async move {
            match fetch_lyrics(&http, tid, &title, &artist).await {
                Ok(data) => {
                    let _ = tx.send(AppEvent::LyricsLoaded(data));
                }
                Err(_) => {
                    let _ = tx.send(AppEvent::LyricsLoaded(LyricsData {
                        track_id: tid,
                        lines: Vec::new(),
                        synced: false,
                        source: String::new(),
                    }));
                }
            }
        });
    }

    fn fetch_waveforms_for(&self, tracks: &[Track]) {
        for t in tracks.iter().take(16) {
            if let Some(ref wf_url) = t.waveform_url {
                let api = self.api.clone();
                let tx = self.ev_tx.clone();
                let tid = t.id;
                let url = wf_url.clone();
                self.rt.spawn(async move {
                    if let Ok(samples) = api.fetch_waveform(&url, 150).await {
                        let _ = tx.send(AppEvent::WaveformLoaded {
                            track_id: tid,
                            samples,
                        });
                    }
                });
            }
        }
    }

    fn is_liked(&self, track_id: u64) -> bool {
        self.data.likes.iter().any(|t| t.id == track_id)
    }

    fn toggle_like(&mut self, track: Track, now: f64) {
        let tid = track.id;
        let now_liked = if let Some(pos) = self.data.likes.iter().position(|t| t.id == tid) {
            self.data.likes.remove(pos);
            self.show_toast("Убрано из любимых", now);
            false
        } else {
            self.data.likes.insert(0, track);
            self.show_toast("Добавлено в любимые ♥", now);
            true
        };
        self.save();

        if let Some(ref profile) = self.data.profile {
            let uid = profile.id;
            let api = self.api.clone();
            self.rt.spawn(async move {
                let _ = api.set_track_like(uid, tid, now_liked).await;
            });
        }
    }

    fn toggle_follow(&mut self, artist_id: u64, now: f64) {
        let now_following =
            if let Some(pos) = self.data.followed_ids.iter().position(|&id| id == artist_id) {
                self.data.followed_ids.remove(pos);
                self.show_toast("Подписка отменена", now);
                false
            } else {
                self.data.followed_ids.push(artist_id);
                self.show_toast("Вы подписались", now);
                true
            };
        self.save();

        if self.api.has_oauth() {
            let api = self.api.clone();
            self.rt.spawn(async move {
                let _ = api.set_follow_artist(artist_id, now_following).await;
            });
        }
    }

    fn push_history(&mut self, track: &Track) {
        self.data.history.retain(|t| t.id != track.id);
        self.data.history.insert(0, track.clone());
        if self.data.history.len() > 100 {
            self.data.history.truncate(100);
        }
        self.save();
    }

    fn start_stream_download(&mut self, track: Track) {
        let tid = track.id;
        let dur_secs = (track.duration_ms as f32) / 1000.0;
        let restore_seek = if self.pending_restore_track_id == Some(tid) {
            self.pending_restore_track_id = None;
            self.pending_restore_seek
        } else {
            self.pending_restore_track_id = None;
            self.pending_restore_seek = None;
            None
        };
        self.pending_restore_seek = restore_seek;
        self.current_track = Some(track.clone());
        self.data.last_track = Some(track.clone());
        self.push_history(&track);
        self.ensure_lyrics_for(&track);
        self.maybe_prefetch_autoplay(&track);

        let started_from_cache = self.data.settings.cache_enabled && self.audio.load_cached(tid, dur_secs);
        if started_from_cache {
            if let Some(seek_to) = self.pending_restore_seek.take() {
                self.audio.seek(seek_to);
            }
            self.prefetch_neighbors();
            return;
        }

        let (cancel, gen) = self.audio.begin_load(tid, dur_secs);
        let api = self.api.clone();
        let quality = self.data.settings.quality;
        let tx = self.ev_tx.clone();

        self.rt.spawn(async move {
            let fresh_track = if track.transcodings.is_empty() {
                match api.refresh_track(tid).await {
                    Ok(ft) => ft,
                    Err(e) => {
                        let _ = tx.send(AppEvent::AudioError {
                            gen,
                            track_id: tid,
                            msg: format!("Ошибка метаданных: {e}"),
                        });
                        return;
                    }
                }
            } else {
                track
            };

            if cancel.load(Ordering::Relaxed) {
                return;
            }

            let (stream_url, is_hls) = match api.resolve_stream_url(&fresh_track, quality).await {
                Ok(pair) => pair,
                Err(_) => match api.refresh_track(tid).await {
                    Ok(ft) => match api.resolve_stream_url(&ft, quality).await {
                        Ok(pair) => pair,
                        Err(e) => {
                            let _ = tx.send(AppEvent::AudioError {
                                gen,
                                track_id: tid,
                                msg: format!("Не удалось получить поток: {e}"),
                            });
                            return;
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(AppEvent::AudioError {
                            gen,
                            track_id: tid,
                            msg: format!("Не удалось обновить трек: {e}"),
                        });
                        return;
                    }
                },
            };

            if cancel.load(Ordering::Relaxed) {
                return;
            }

            let tx_prog = tx.clone();
            if is_hls {
                let buf = StreamingBuffer::new();
                let buf_ready = std::sync::Arc::clone(&buf);
                let tx_ready = tx.clone();
                let res = stream_hls_progressive(
                    api.http(),
                    &stream_url,
                    &cancel,
                    &buf,
                    move || {
                        let _ = tx_ready.send(AppEvent::AudioStreamReady {
                            gen,
                            track_id: tid,
                            stream: std::sync::Arc::clone(&buf_ready),
                            duration_secs: dur_secs,
                        });
                    },
                    |p| {
                        let _ = tx_prog.send(AppEvent::AudioProgress {
                            gen,
                            track_id: tid,
                            duration_secs: dur_secs,
                            progress: p,
                        });
                    },
                )
                .await;
                if let Err(e) = res {
                    if !cancel.load(Ordering::Relaxed) {
                        let msg = format!("Ошибка аудио: {e}");
                        let _ = tx.send(AppEvent::Toast(msg.clone()));
                        let _ = tx.send(AppEvent::AudioError { gen, track_id: tid, msg });
                    }
                }
            } else {
                let _ = tx.send(AppEvent::AudioProgress {
                    gen,
                    track_id: tid,
                    duration_secs: dur_secs,
                    progress: 0.35,
                });
                let bytes_res = api.fetch_bytes(&stream_url).await;
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                match bytes_res {
                    Ok(bytes) => {
                        let _ = tx.send(AppEvent::AudioBytes {
                            gen,
                            track_id: tid,
                            bytes,
                            duration_secs: dur_secs,
                        });
                    }
                    Err(e) => {
                        let msg = format!("Ошибка аудио: {e}");
                        let _ = tx.send(AppEvent::Toast(msg.clone()));
                        let _ = tx.send(AppEvent::AudioError { gen, track_id: tid, msg });
                    }
                }
            }
        });

        self.prefetch_neighbors();
    }

    /// Quietly warms disk cache for BOTH next and previous queued tracks so Next/Prev are instant.
    fn prefetch_neighbors(&self) {
        if !self.data.settings.cache_enabled || self.queue.is_empty() {
            return;
        }
        let mut indices = Vec::with_capacity(2);
        if let Some(i) = self.queue_index {
            if i + 1 < self.queue.len() {
                indices.push(i + 1);
            }
            if i > 0 {
                indices.push(i - 1);
            }
        }
        for idx in indices {
            let neighbor = self.queue[idx].clone();
            if self.audio.is_cached(neighbor.id) {
                continue;
            }
            let api = self.api.clone();
            let quality = self.data.settings.quality;
            let tx = self.ev_tx.clone();
            let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.rt.spawn(async move {
                let fresh = if neighbor.transcodings.is_empty() {
                    match api.refresh_track(neighbor.id).await {
                        Ok(t) => t,
                        Err(_) => return,
                    }
                } else {
                    neighbor
                };
                let Ok((stream_url, is_hls)) = api.resolve_stream_url(&fresh, quality).await else {
                    return;
                };
                let res = if is_hls {
                    download_hls_stream(api.http(), &stream_url, &cancel, |_| {}).await
                } else {
                    api.fetch_bytes(&stream_url).await
                };
                if let Ok(bytes) = res {
                    let _ = tx.send(AppEvent::PrefetchedBytes {
                        track_id: fresh.id,
                        bytes,
                    });
                }
            });
        }
    }

    fn maybe_prefetch_autoplay(&mut self, track: &Track) {
        if self.data.settings.repeat != RepeatMode::Off || self.autoplay_loading || self.queue.is_empty() {
            return;
        }
        let near_end = self
            .queue_index
            .map(|idx| idx + 1 >= self.queue.len())
            .unwrap_or(false);
        if near_end {
            self.request_autoplay(track.clone(), false);
        }
    }

    fn request_autoplay(&mut self, seed: Track, play_now: bool) {
        if self.autoplay_loading {
            return;
        }
        self.autoplay_loading = true;
        if play_now {
            let _ = self.ev_tx.send(AppEvent::Toast(
                "Подбираю похожие треки по вайбу...".to_string(),
            ));
        }
        let api = self.api.clone();
        let tx = self.ev_tx.clone();
        let artist_fallback = seed.artist.clone();
        self.rt.spawn(async move {
            let mut tracks = api.fetch_related_tracks(seed.id, 15).await.unwrap_or_default();
            if tracks.is_empty() && !artist_fallback.trim().is_empty() {
                tracks = api.search_tracks(&artist_fallback, 15).await.unwrap_or_default();
            }
            let _ = tx.send(AppEvent::RelatedTracksLoaded { tracks, play_now });
        });
    }

    fn play_next(&mut self, auto: bool) {
        if self.queue.is_empty() {
            let wt = self.wave_tracks();
            if !wt.is_empty() {
                self.queue = wt;
                self.queue_index = Some(0);
            } else {
                return;
            }
        }
        if auto && self.data.settings.repeat == RepeatMode::One {
            if let Some(t) = self.current_track.clone() {
                self.audio.seek(0.0);
                self.start_stream_download(t);
            }
            return;
        }

        let next_idx = if self.data.settings.shuffle && self.queue.len() > 1 {
            let mut rng = rand::thread_rng();
            let mut candidates: Vec<usize> = (0..self.queue.len())
                .filter(|&i| Some(i) != self.queue_index)
                .collect();
            candidates.shuffle(&mut rng);
            candidates.first().copied()
        } else {
            match self.queue_index {
                Some(idx) if idx + 1 < self.queue.len() => Some(idx + 1),
                _ if self.data.settings.repeat == RepeatMode::All => Some(0),
                _ => None,
            }
        };

        if let Some(idx) = next_idx {
            self.queue_index = Some(idx);
            self.wave_idx = idx;
            self.wave_slide = 1.0;
            self.wave_vel = -2.2;
            let t = self.queue[idx].clone();
            self.start_stream_download(t);
        } else if let Some(last) = self.current_track.clone() {
            self.request_autoplay(last, true);
        }
    }

    fn play_prev(&mut self) {
        let snap = self.audio.snapshot();
        if snap.position_secs > 3.0 {
            self.audio.seek(0.0);
            return;
        }
        if self.queue.is_empty() {
            return;
        }
        let prev_idx = match self.queue_index {
            Some(idx) if idx > 0 => idx - 1,
            _ => self.queue.len() - 1,
        };
        self.queue_index = Some(prev_idx);
        self.wave_idx = prev_idx;
        self.wave_slide = -1.0;
        self.wave_vel = 2.2;
        let t = self.queue[prev_idx].clone();
        self.start_stream_download(t);
    }

    fn handle_card_action(&mut self, action: CardAction, list: Option<&[Track]>, now: f64) {
        match action {
            CardAction::None => {}
            CardAction::Play(t) => {
                if self.current_track.as_ref().map(|c| c.id) == Some(t.id) {
                    let snap = self.audio.snapshot();
                    if snap.error.is_none() && (snap.is_playing || snap.position_secs > 0.0) {
                        self.audio.toggle_pause();
                        return;
                    }
                }
                if let Some(l) = list {
                    self.queue = l.to_vec();
                    self.queue_index = l.iter().position(|x| x.id == t.id);
                    if let Some(i) = self.queue_index {
                        self.wave_idx = i;
                    }
                }
                self.start_stream_download(t);
            }
            CardAction::OpenDetail(t) => {
                let mut track = t;
                track.ensure_waveform_fallback();
                self.detail_track = Some(track.clone());
                self.view = AppView::TrackDetail;
                if let Some(ref wf_url) = track.waveform_url {
                    let api = self.api.clone();
                    let tx = self.ev_tx.clone();
                    let tid = track.id;
                    let url = wf_url.clone();
                    self.rt.spawn(async move {
                        if let Ok(samples) = api.fetch_waveform(&url, 180).await {
                            let _ = tx.send(AppEvent::WaveformLoaded {
                                track_id: tid,
                                samples,
                            });
                        }
                    });
                }
            }
            CardAction::ToggleLike(t) => self.toggle_like(t, now),
            CardAction::AddToQueue(t) => {
                self.queue.push(t);
                self.show_toast("Добавлено в очередь", now);
            }
            CardAction::AddToPlaylist(t) => {
                self.add_to_playlist_track = Some(t);
            }
            CardAction::Seek(t, frac) => {
                let dur = (t.duration_ms as f32) / 1000.0;
                if self.current_track.as_ref().map(|c| c.id) == Some(t.id) {
                    self.audio.seek(frac * dur);
                } else {
                    if let Some(l) = list {
                        self.queue = l.to_vec();
                        self.queue_index = l.iter().position(|x| x.id == t.id);
                    }
                    self.start_stream_download(t);
                }
            }
        }
    }

    fn is_own_playlist(&self, pl: &UserPlaylist) -> bool {
        if !pl.is_cloud || !pl.is_liked {
            return true;
        }
        if let Some(ref p) = self.data.profile {
            if !pl.creator.is_empty() && pl.creator == p.username {
                return true;
            }
        }
        false
    }

    fn add_track_to_playlist(&mut self, pl_id: u64, track: Track, now: f64) {
        let Some(pos) = self.data.playlists.iter().position(|p| p.id == pl_id) else {
            return;
        };
        if !self.is_own_playlist(&self.data.playlists[pos]) {
            self.show_toast("Нельзя менять чужой плейлист", now);
            return;
        }
        let pl_name = self.data.playlists[pos].name.clone();
        let is_cloud = self.data.playlists[pos].is_cloud;
        let already = self.data.playlists[pos].tracks.iter().any(|t| t.id == track.id);
        if already {
            self.show_toast(format!("Уже в «{pl_name}»"), now);
            return;
        }
        let tid = track.id;
        self.data.playlists[pos].local_removed_ids.retain(|&id| id != tid);
        if !self.data.playlists[pos].local_added_ids.contains(&tid) {
            self.data.playlists[pos].local_added_ids.push(tid);
        }
        self.data.playlists[pos].tracks.push(track);
        self.data.playlists[pos].track_count = self.data.playlists[pos].tracks.len();
        self.save();

        if is_cloud && self.api.has_oauth() {
            let api = self.api.clone();
            let tx = self.ev_tx.clone();
            self.rt.spawn(async move {
                let res = api
                    .add_track_to_cloud_playlist(pl_id, tid)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(AppEvent::PlaylistTrackAdded {
                    pl_id,
                    track_id: tid,
                    pl_name,
                    result: res,
                });
            });
        } else {
            self.show_toast(format!("Добавлено в «{pl_name}»"), now);
        }
    }

    fn remove_track_from_playlist(&mut self, pl_id: u64, track_id: u64, now: f64) {
        let Some(pos) = self.data.playlists.iter().position(|p| p.id == pl_id) else {
            return;
        };
        if !self.is_own_playlist(&self.data.playlists[pos]) {
            self.show_toast("Нельзя менять чужой плейлист", now);
            return;
        }
        let pl = &mut self.data.playlists[pos];
        pl.tracks.retain(|t| t.id != track_id);
        pl.local_added_ids.retain(|&id| id != track_id);
        if pl.is_cloud && !pl.local_removed_ids.contains(&track_id) {
            pl.local_removed_ids.push(track_id);
        }
        pl.track_count = pl.tracks.len();
        let pl_name = pl.name.clone();
        self.save();
        self.show_toast(format!("Удалено из «{pl_name}»"), now);
    }

    fn rename_playlist(&mut self, pl_id: u64, new_name: String, now: f64) {
        let trimmed = new_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(pos) = self.data.playlists.iter().position(|p| p.id == pl_id) else {
            return;
        };
        if !self.is_own_playlist(&self.data.playlists[pos]) {
            self.show_toast("Нельзя переименовать чужой плейлист", now);
            return;
        }
        let is_cloud = self.data.playlists[pos].is_cloud;
        self.data.playlists[pos].name = trimmed.clone();
        self.save();

        if is_cloud && self.api.has_oauth() {
            let api = self.api.clone();
            let tx = self.ev_tx.clone();
            self.rt.spawn(async move {
                let res = api
                    .rename_cloud_playlist(pl_id, &trimmed)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(AppEvent::PlaylistRenamed {
                    new_name: trimmed,
                    result: res,
                });
            });
        } else {
            self.show_toast(format!("Переименован в «{trimmed}»"), now);
        }
    }

    fn create_playlist(&mut self, name: String, on_cloud: bool, now: f64) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if on_cloud && self.api.has_oauth() {
            let api = self.api.clone();
            let tx = self.ev_tx.clone();
            self.show_toast("Создаю плейлист в SoundCloud...", now);
            self.rt.spawn(async move {
                let res = api
                    .create_cloud_playlist(&trimmed)
                    .await
                    .map_err(|e| e.to_string());
                let _ = tx.send(AppEvent::CloudPlaylistCreated(res));
            });
        } else {
            let id = self.data.next_playlist_id;
            self.data.next_playlist_id += 1;
            self.data.playlists.push(UserPlaylist {
                id,
                name: trimmed.clone(),
                description: String::new(),
                creator: "Локальный".to_string(),
                artwork_url: None,
                track_count: 0,
                is_cloud: false,
                is_liked: false,
                local_added_ids: Vec::new(),
                local_removed_ids: Vec::new(),
                tracks: Vec::new(),
            });
            self.save();
            self.show_toast(format!("Создан плейлист «{trimmed}»"), now);
        }
    }

    fn apply_waveform_update(&mut self, track_id: u64, samples: Vec<f32>) {
        let apply = |list: &mut Vec<Track>| {
            for t in list.iter_mut() {
                if t.id == track_id {
                    t.waveform = samples.clone();
                }
            }
        };
        apply(&mut self.charts_tracks);
        apply(&mut self.mixed_tracks);
        apply(&mut self.feed_tracks);
        apply(&mut self.search_tracks);
        apply(&mut self.data.likes);
        apply(&mut self.data.history);
        apply(&mut self.queue);
        if let Some(ref mut ct) = self.current_track {
            if ct.id == track_id {
                ct.waveform = samples.clone();
            }
        }
        if let Some(ref mut dt) = self.detail_track {
            if dt.id == track_id {
                dt.waveform = samples;
            }
        }
    }

    fn drain_events(&mut self, now: f64) {
        while let Ok(ev) = self.ev_rx.try_recv() {
            match ev {
                AppEvent::ClientIdReady(res) => match res {
                    Ok(cid) => {
                        self.data.settings.cached_client_id = Some(cid);
                        self.save();
                    }
                    Err(e) => {
                        self.status_error = Some(e);
                    }
                },
                AppEvent::ProfileLoaded(res) => {
                    self.auth_busy = false;
                    match res {
                        Ok(p) => {
                            let name = p.username.clone();
                            self.data.profile = Some(p);
                            self.auth_error = None;
                            self.save();
                            self.show_toast(format!("Добро пожаловать, {name}!"), now);
                        }
                        Err(e) => {
                            self.auth_error = Some(format!("Ошибка входа: {e}"));
                        }
                    }
                }
                AppEvent::OAuthFlowDone(res) => {
                    self.auth_busy = false;
                    match res {
                        Ok(tok) => {
                            self.data.settings.oauth_token = tok.clone();
                            self.api.set_oauth_token(tok);
                            self.save();
                            self.show_toast("Вход выполнен! Загружаю профиль...", now);
                            self.sync_account();
                        }
                        Err(e) => {
                            self.auth_error = Some(e.clone());
                            self.show_toast(e, now);
                        }
                    }
                }
                AppEvent::CloudLikesLoaded(likes) => {
                    if !likes.is_empty() {
                        self.fetch_waveforms_for(&likes);
                        self.data.likes = likes;
                        self.save();
                    }
                }
                AppEvent::CloudHistoryLoaded(hist) => {
                    if !hist.is_empty() {
                        self.data.history = hist;
                        self.save();
                    }
                }
                AppEvent::CloudPlaylistsLoaded(cloud_pls) => {
                    // Merge cloud playlists while keeping any local custom playlists the user created
                    let locals: Vec<UserPlaylist> = self
                        .data
                        .playlists
                        .iter()
                        .filter(|p| !p.is_cloud)
                        .cloned()
                        .collect();
                    let prev_cloud = std::mem::take(&mut self.data.playlists);
                    let mut merged = cloud_pls;
                    for cp in &mut merged {
                        if let Some(old) = prev_cloud.iter().find(|p| p.id == cp.id) {
                            cp.local_added_ids = old.local_added_ids.clone();
                            cp.local_removed_ids = old.local_removed_ids.clone();
                            cp.tracks.retain(|t| !cp.local_removed_ids.contains(&t.id));
                            for t in &old.tracks {
                                if cp.local_added_ids.contains(&t.id)
                                    && !cp.tracks.iter().any(|x| x.id == t.id)
                                {
                                    cp.tracks.push(t.clone());
                                }
                            }
                            if !cp.tracks.is_empty() {
                                cp.track_count = cp.tracks.len();
                            }
                        }
                    }
                    for lp in locals {
                        if !merged.iter().any(|p| p.id == lp.id) {
                            merged.push(lp);
                        }
                    }
                    self.data.playlists = merged;
                    self.save();
                }
                AppEvent::CloudPlaylistCreated(res) => match res {
                    Ok(pl) => {
                        let name = pl.name.clone();
                        self.data.playlists.insert(0, pl);
                        self.save();
                        self.show_toast(format!("Создан в SoundCloud: «{name}»"), now);
                    }
                    Err(e) => {
                        self.show_toast(format!("Не удалось создать плейлист: {e}"), now);
                    }
                },
                AppEvent::PlaylistTrackAdded {
                    pl_id,
                    track_id,
                    pl_name,
                    result,
                } => match result {
                    Ok(()) => {
                        if let Some(pl) = self.data.playlists.iter_mut().find(|p| p.id == pl_id) {
                            pl.local_added_ids.retain(|&id| id != track_id);
                            self.save();
                        }
                        self.show_toast(format!("Добавлено в «{pl_name}» (SoundCloud)"), now);
                    }
                    Err(e) => {
                        if e.contains("DataDome") || e.contains("антиботом") {
                            self.show_toast(
                                format!("Сохранено локально в «{pl_name}» — SoundCloud закрыл правку антиботом"),
                                now,
                            );
                        } else {
                            self.show_toast(format!("Сохранено локально (ошибка SoundCloud: {e})"), now);
                        }
                    }
                },
                AppEvent::PlaylistRenamed {
                    new_name,
                    result,
                } => match result {
                    Ok(()) => self.show_toast(format!("Переименован в «{new_name}»"), now),
                    Err(e) => {
                        if e.contains("DataDome") || e.contains("антиботом") {
                            self.show_toast(
                                format!("Переименован локально в «{new_name}» — SoundCloud закрыл правку антиботом"),
                                now,
                            );
                        } else {
                            self.show_toast(format!("Ошибка переименования: {e}"), now);
                        }
                    }
                },
                AppEvent::PlaylistTracksLoaded { playlist_id, tracks } => {
                    if self.playlist_loading_id == Some(playlist_id) {
                        self.playlist_loading_id = None;
                    }
                    self.fetch_waveforms_for(&tracks);
                    if let Some(pl) = self.data.playlists.iter_mut().find(|p| p.id == playlist_id) {
                        let cloud_ids: std::collections::HashSet<u64> =
                            tracks.iter().map(|t| t.id).collect();
                        let mut merged: Vec<Track> = tracks
                            .into_iter()
                            .filter(|t| !pl.local_removed_ids.contains(&t.id))
                            .collect();
                        for t in &pl.tracks {
                            if pl.local_added_ids.contains(&t.id)
                                && !cloud_ids.contains(&t.id)
                                && !pl.local_removed_ids.contains(&t.id)
                            {
                                merged.push(t.clone());
                            }
                        }
                        pl.local_added_ids.retain(|id| !cloud_ids.contains(id));
                        pl.local_removed_ids.retain(|id| cloud_ids.contains(id));
                        pl.track_count = merged.len();
                        pl.tracks = merged;
                        self.save();
                    }
                }
                AppEvent::ChartsLoaded { genre, result } => {
                    if genre == self.active_genre {
                        self.charts_loading = false;
                        match result {
                            Ok(tracks) => {
                                self.fetch_waveforms_for(&tracks);
                                self.charts_tracks = tracks;
                            }
                            Err(e) => self.status_error = Some(e),
                        }
                    }
                }
                AppEvent::MixedLoaded(tracks) => {
                    self.mixed_tracks = tracks;
                }
                AppEvent::ArtistsLoaded(artists) => {
                    self.suggested_artists = artists;
                }
                AppEvent::FeedLoaded(result) => {
                    self.feed_loading = false;
                    match result {
                        Ok(tracks) => {
                            self.fetch_waveforms_for(&tracks);
                            self.feed_tracks = tracks;
                        }
                        Err(e) => self.status_error = Some(e),
                    }
                }
                AppEvent::SearchTracksLoaded(result) => {
                    self.search_loading = false;
                    match result {
                        Ok(tracks) => {
                            self.fetch_waveforms_for(&tracks);
                            self.search_tracks = tracks;
                        }
                        Err(e) => self.status_error = Some(e),
                    }
                }
                AppEvent::SearchUsersLoaded(result) => {
                    if let Ok(users) = result {
                        self.search_users = users;
                    }
                }
                AppEvent::WaveformLoaded { track_id, samples } => {
                    self.apply_waveform_update(track_id, samples);
                }
                AppEvent::LyricsLoaded(data) => {
                    if self.lyrics_loading_for == Some(data.track_id) {
                        self.lyrics_loading_for = None;
                    }
                    self.lyrics = Some(data);
                }
                AppEvent::RelatedTracksLoaded { tracks, play_now } => {
                    self.autoplay_loading = false;
                    let existing: std::collections::HashSet<u64> = self.queue.iter().map(|t| t.id).collect();
                    let fresh: Vec<Track> = tracks
                        .into_iter()
                        .filter(|t| !existing.contains(&t.id))
                        .collect();
                    if !fresh.is_empty() {
                        let next_idx = self.queue.len();
                        let first = fresh[0].clone();
                        self.fetch_waveforms_for(&fresh);
                        self.queue.extend(fresh);
                        if play_now {
                            self.queue_index = Some(next_idx);
                            self.wave_idx = next_idx;
                            self.wave_slide = 1.0;
                            self.wave_vel = -2.2;
                            self.show_toast(format!("Автоволна: {}", first.title), now);
                            self.start_stream_download(first);
                        } else {
                            self.prefetch_neighbors();
                        }
                    } else if play_now {
                        self.show_toast("Похожие треки не найдены", now);
                    }
                }
                AppEvent::UpdateAvailable(info) => {
                    self.available_update = Some(info);
                }
                AppEvent::UpdateDownloadDone(res) => {
                    self.update_downloading = false;
                    match res {
                        Ok(path) => {
                            #[cfg(target_os = "windows")]
                            {
                                let _ = path;
                                self.show_toast("Установщик запущен — перезапустите после установки", now);
                            }
                            #[cfg(not(target_os = "windows"))]
                            {
                                self.show_toast(format!("Обновление сохранено: {}", path.display()), now);
                            }
                        }
                        Err(e) => {
                            self.show_toast(format!("Ошибка обновления: {e}"), now);
                        }
                    }
                }
                AppEvent::Toast(msg) => {
                    self.show_toast(msg, now);
                }
                AppEvent::AudioProgress {
                    gen,
                    track_id,
                    duration_secs,
                    progress,
                } => {
                    self.audio.set_load_progress(gen, track_id, duration_secs, progress);
                }
                AppEvent::AudioStreamReady {
                    gen,
                    track_id,
                    stream,
                    duration_secs,
                } => {
                    self.audio.load_streaming(gen, track_id, stream, duration_secs, Some("mp4"));
                    if let Some(seek_to) = self.pending_restore_seek.take() {
                        self.audio.seek(seek_to);
                    }
                }
                AppEvent::AudioBytes {
                    gen,
                    track_id,
                    bytes,
                    duration_secs,
                } => {
                    self.audio.load_bytes(gen, track_id, bytes, duration_secs);
                    if let Some(seek_to) = self.pending_restore_seek.take() {
                        self.audio.seek(seek_to);
                    }
                }
                AppEvent::AudioError { gen, track_id, msg } => {
                    self.audio.set_error(gen, track_id, msg);
                }
                AppEvent::PrefetchedBytes { track_id, bytes } => {
                    if self.data.settings.cache_enabled {
                        self.audio.save_to_cache_bg(track_id, bytes);
                    }
                }
            }
        }
    }

    fn update_ambient_target(&mut self) {
        let hero_track = match self.view {
            AppView::TrackDetail => self.detail_track.as_ref().or(self.current_track.as_ref()),
            AppView::Wave => {
                if self.current_track.is_some() {
                    self.current_track.as_ref()
                } else {
                    self.data
                        .likes
                        .get(self.wave_idx)
                        .or_else(|| self.data.likes.first())
                        .or_else(|| self.charts_tracks.first())
                }
            }
            AppView::PlaylistDetail(pid) => self
                .current_track
                .as_ref()
                .or_else(|| {
                    self.data
                        .playlists
                        .iter()
                        .find(|p| p.id == pid)
                        .and_then(|p| p.tracks.first())
                }),
            _ => self
                .current_track
                .as_ref()
                .or_else(|| self.data.likes.first())
                .or_else(|| self.charts_tracks.first()),
        };

        let light = hero_track
            .and_then(|t| t.artwork_sized("t300x300"))
            .and_then(|u| self.images.get_light(&u))
            .unwrap_or(CoverLight::NIGHT);
        self.ambient.set_target(light);
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.memory(|m| m.focused().is_some());
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::K))
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::F))
        {
            self.focus_search = true;
        }
        if typing {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Space)) {
            if let Some(cur) = self.current_track.clone() {
                if self.audio.snapshot().track_id != Some(cur.id) {
                    self.start_stream_download(cur);
                } else {
                    self.audio.toggle_pause();
                }
            }
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
            let snap = self.audio.snapshot();
            self.audio.seek(snap.position_secs + 5.0);
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
            let snap = self.audio.snapshot();
            self.audio.seek((snap.position_secs - 5.0).max(0.0));
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
            self.data.settings.volume = (self.data.settings.volume + 0.05).min(1.0);
            self.data.settings.muted = false;
            self.audio.set_volume(self.data.settings.volume);
            self.save();
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
            self.data.settings.volume = (self.data.settings.volume - 0.05).max(0.0);
            self.audio.set_volume(self.data.settings.volume);
            self.save();
        }
        if ctx.input(|i| i.key_pressed(Key::M)) {
            self.data.settings.muted = !self.data.settings.muted;
            self.audio.set_volume(if self.data.settings.muted {
                0.0
            } else {
                self.data.settings.volume
            });
            self.save();
        }
        if ctx.input(|i| i.key_pressed(Key::Q)) {
            self.show_queue = !self.show_queue;
        }
        if ctx.input(|i| i.key_pressed(Key::L)) {
            self.view = if self.view == AppView::Lyrics {
                AppView::Wave
            } else {
                if let Some(tr) = self.current_track.clone() {
                    self.ensure_lyrics_for(&tr);
                }
                AppView::Lyrics
            };
        }
        if ctx.input(|i| i.key_pressed(Key::E)) {
            self.show_eq = !self.show_eq;
        }
        if ctx.input(|i| i.key_pressed(Key::N)) {
            self.play_next(false);
        }
        if ctx.input(|i| i.key_pressed(Key::P)) {
            self.play_prev();
        }
    }

    /// Slim borderless glass header (exact feel of soundcloud_mod!)
    fn draw_topbar(&mut self, ctx: &egui::Context, pal: Palette, now: f64) {
        TopBottomPanel::top("sc_topbar")
            .exact_height(54.0)
            .frame(Frame::NONE.fill(Color32::TRANSPARENT).inner_margin(Margin::symmetric(18, 0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // SoundCloud cloud logo + Manrope Bold wordmark
                    let (lr, lresp) = ui.allocate_exact_size(vec2(34.0, 22.0), Sense::click());
                    paint_cloud_logo(ui.painter(), lr, pal.text);
                    let title_resp = ui.add(
                        egui::Label::new(
                            RichText::new("RustCloud").font(bold_font(15.0)).color(pal.text),
                        )
                        .sense(Sense::click()),
                    );
                    if lresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                        || title_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                    {
                        self.view = AppView::Wave;
                    }

                    ui.add_space(28.0);

                    // Centered soft smoked-glass search pill (no chunky outline!)
                    let right_reserve = if self.data.profile.is_some() { 130.0 } else { 290.0 };
                    let search_w = (ui.available_width() - right_reserve).clamp(220.0, 440.0);
                    let sframe = Frame::NONE
                        .fill(pal.glass_soft)
                        .corner_radius(CornerRadius::same(18))
                        .inner_margin(Margin::symmetric(14, 7))
                        .show(ui, |ui| {
                            ui.set_width(search_w);
                            ui.horizontal(|ui| {
                                let (ic_r, ic_resp) =
                                    ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                                paint_search(ui.painter(), ic_r.center(), 13.5, pal.text_muted);
                                if ic_resp.clicked() {
                                    self.run_search();
                                }
                                let edit = ui.add(
                                    TextEdit::singleline(&mut self.search_query)
                                        .hint_text("Что хочешь послушать?")
                                        .frame(false)
                                        .desired_width(search_w - 86.0),
                                );
                                if self.focus_search {
                                    edit.request_focus();
                                    self.focus_search = false;
                                }
                                if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                    self.run_search();
                                }
                                Frame::NONE
                                    .fill(pal.glass_soft)
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(7, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new("Ctrl K")
                                                .size(10.0)
                                                .color(pal.text_subtle),
                                        );
                                    });
                            });
                        });
                    paint_glass_sheen(ui.painter(), sframe.response.rect, 16.0, pal.sheen_alpha);

                    ui.add_space(6.0);
                    if icon_button(
                        ui,
                        32.0,
                        "Каталог",
                        |p, c, col| paint_compass(p, c, 16.5, col),
                        if self.view == AppView::Home { pal.text } else { pal.text_muted },
                        pal.text,
                    )
                    .clicked()
                    {
                        self.view = AppView::Home;
                    }

                    // Right cluster
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(
                            ui,
                            32.0,
                            "Настройки",
                            |p, c, col| paint_gear(p, c, 15.5, col),
                            if self.show_settings { pal.accent } else { pal.text_muted },
                            pal.text,
                        )
                        .clicked()
                        {
                            self.show_settings = !self.show_settings;
                        }

                        if let Some(info) = self.available_update.clone() {
                            let label = if self.update_downloading {
                                "Загрузка...".to_string()
                            } else {
                                format!("Обновить {}", info.version)
                            };
                            let upd_btn = egui::Button::new(
                                RichText::new(label).font(semibold_font(11.5)).color(SC_WHITE),
                            )
                            .fill(pal.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(14))
                            .min_size(vec2(0.0, 28.0));
                            if ui.add_enabled(!self.update_downloading, upd_btn).clicked() {
                                if let (Some(url), Some(name)) = (info.download_url, info.asset_name) {
                                    self.update_downloading = true;
                                    let http = reqwest::Client::new();
                                    let tx = self.ev_tx.clone();
                                    self.show_toast("Скачиваю обновление...", now);
                                    self.rt.spawn(async move {
                                        let res = crate::updater::download_and_launch_update(&http, &url, &name)
                                            .await
                                            .map_err(|e| e.to_string());
                                        let _ = tx.send(AppEvent::UpdateDownloadDone(res));
                                    });
                                } else {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(&info.html_url));
                                }
                            }
                            ui.add_space(6.0);
                        }

                        if self.data.profile.is_none() {
                            let signup_btn = egui::Button::new(
                                RichText::new("Создать аккаунт").font(semibold_font(12.0)).color(pal.cta_fg),
                            )
                            .fill(pal.cta_bg)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(16))
                            .min_size(vec2(124.0, 30.0));
                            if ui
                                .add_enabled(!self.auth_busy, signup_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.launch_embedded_login(true, now);
                            }

                            let signin_btn = egui::Button::new(
                                RichText::new(if self.auth_busy { "Вход..." } else { "Войти" })
                                    .font(semibold_font(12.0))
                                    .color(pal.text),
                            )
                            .fill(pal.glass_soft)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(16))
                            .min_size(vec2(72.0, 30.0));
                            if ui
                                .add_enabled(!self.auth_busy, signin_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.launch_embedded_login(false, now);
                            }
                        }
                    });
                });
            });
    }

    /// Seamless borderless translucent sidebar (matches soundcloud_mod home.webp!)
    fn draw_sidebar(&mut self, ctx: &egui::Context, pal: Palette, now: f64) {
        if self.view == AppView::Lyrics {
            return;
        }
        SidePanel::left("sc_sidebar")
            .exact_width(220.0)
            .resizable(false)
            .frame(Frame::NONE.fill(pal.sidebar_bg).inner_margin(Margin::symmetric(14, 12)))
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Моя медиатека")
                        .font(bold_font(16.0))
                        .color(pal.text),
                );
                ui.add_space(12.0);

                // Clean floating nav pills with iOS-like sliding active pill indicator!
                let nav = [
                    (AppView::Wave, "Моя волна", None),
                    (AppView::Home, "Каталог", None),
                    (AppView::Feed, "Лента", None),
                    (AppView::Playlists, "Плейлисты", Some(self.data.playlists.len())),
                    (AppView::Library, "Любимые треки", Some(self.data.likes.len())),
                ];
                let mut active_pill_target: Option<f32> = None;
                let pill_w = ui.available_width();
                let nav_start_x = ui.cursor().left();
                // Pre-paint sliding pill behind nav items using previous frame's target Y
                if self.nav_pill_ready {
                    let pill_rect = Rect::from_min_size(pos2(nav_start_x, self.nav_pill_y), vec2(pill_w, 36.0));
                    ui.painter().rect_filled(pill_rect, CornerRadius::same(11), pal.glass_active);
                    paint_glass_sheen(ui.painter(), pill_rect, 11.0, pal.sheen_alpha);
                }

                for (target, label, badge) in nav {
                    let is_active = match target {
                        AppView::Library => {
                            self.view == AppView::Library && self.library_tab == LibraryTab::Likes
                        }
                        AppView::Playlists => {
                            matches!(self.view, AppView::Playlists | AppView::PlaylistDetail(_))
                        }
                        _ => self.view == target,
                    };
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                    if is_active {
                        active_pill_target = Some(r.top());
                    }
                    let hovered = ui.rect_contains_pointer(r);
                    let anim = ui.ctx().animate_bool(ui.id().with(("nav_h", label)), hovered);
                    if !is_active && anim > 0.01 {
                        ui.painter().rect_filled(
                            r,
                            CornerRadius::same(11),
                            lerp_color(Color32::TRANSPARENT, pal.glass_soft, anim),
                        );
                    }
                    let ic_center = pos2(r.left() + 18.0, r.center().y);
                    let col = if is_active { pal.text } else { pal.text_muted };
                    match target {
                        AppView::Wave => paint_wave_bars(ui.painter(), ic_center, 15.0, col),
                        AppView::Home => paint_compass(ui.painter(), ic_center, 15.0, col),
                        AppView::Feed => paint_queue(ui.painter(), ic_center, 13.0, col),
                        AppView::Playlists => paint_eq(ui.painter(), ic_center, 14.0, col),
                        _ => paint_heart(ui.painter(), ic_center, 13.0, col, false),
                    }
                    ui.painter().text(
                        pos2(r.left() + 38.0, r.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        if is_active { semibold_font(13.0) } else { FontId::proportional(13.0) },
                        col,
                    );
                    if let Some(n) = badge {
                        if n > 0 {
                            ui.painter().text(
                                pos2(r.right() - 12.0, r.center().y),
                                Align2::RIGHT_CENTER,
                                n.to_string(),
                                FontId::proportional(11.5),
                                pal.text_subtle,
                            );
                        }
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.view = target;
                        if target == AppView::Library {
                            self.library_tab = LibraryTab::Likes;
                        } else if target == AppView::Feed && self.feed_tracks.is_empty() {
                            self.load_feed();
                        }
                    }
                    ui.add_space(2.0);
                }

                // History shortcut
                let hist_active =
                    self.view == AppView::Library && self.library_tab == LibraryTab::History;
                let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                if hist_active {
                    active_pill_target = Some(hr.top());
                }
                let h_hovered = ui.rect_contains_pointer(hr);
                let h_anim = ui.ctx().animate_bool(ui.id().with("nav_h_hist"), h_hovered);
                if !hist_active && h_anim > 0.01 {
                    ui.painter().rect_filled(
                        hr,
                        CornerRadius::same(11),
                        lerp_color(Color32::TRANSPARENT, pal.glass_soft, h_anim),
                    );
                }
                let hcol = if hist_active { pal.text } else { pal.text_muted };
                paint_clock(ui.painter(), pos2(hr.left() + 18.0, hr.center().y), 14.0, hcol);
                ui.painter().text(
                    pos2(hr.left() + 38.0, hr.center().y),
                    Align2::LEFT_CENTER,
                    "История",
                    if hist_active { semibold_font(13.0) } else { FontId::proportional(13.0) },
                    hcol,
                );
                if hresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.view = AppView::Library;
                    self.library_tab = LibraryTab::History;
                }

                if let Some(target_y) = active_pill_target {
                    if !self.nav_pill_ready {
                        self.nav_pill_y = target_y;
                        self.nav_pill_ready = true;
                    } else {
                        let dt_nav = ui.input(|i| i.unstable_dt).clamp(0.004, 0.05);
                        let diff = target_y - self.nav_pill_y;
                        if diff.abs() > 0.3 {
                            self.nav_pill_y += diff * (dt_nav * 16.0).min(1.0);
                            ctx.request_repaint_after(Duration::from_millis(16));
                        } else {
                            self.nav_pill_y = target_y;
                        }
                    }
                }

                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Плейлисты").font(semibold_font(11.5)).color(pal.text_subtle));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(RichText::new("+").size(16.0).color(pal.text_muted)).frame(false))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.view = AppView::Playlists;
                        }
                    });
                });
                ui.add_space(6.0);

                let mut open_pl_id: Option<u64> = None;
                let pls = self.data.playlists.clone();
                ScrollArea::vertical()
                    .id_salt("sidebar_playlists")
                    .max_height((ui.available_height() - 62.0).max(60.0))
                    .show(ui, |ui| {
                        for pl in &pls {
                            let (pr, presp) =
                                ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
                            let active = self.view == AppView::PlaylistDetail(pl.id);
                            let phov = ui.rect_contains_pointer(pr);
                            let panim = ui.ctx().animate_bool(ui.id().with(("spl_h", pl.id)), phov);
                            if active || panim > 0.01 {
                                ui.painter().rect_filled(
                                    pr,
                                    CornerRadius::same(10),
                                    if active {
                                        pal.glass_active
                                    } else {
                                        lerp_color(Color32::TRANSPARENT, pal.glass_soft, panim)
                                    },
                                );
                            }
                            let ar = Rect::from_min_size(pos2(pr.left() + 5.0, pr.top() + 5.0), vec2(38.0, 38.0));
                            let cover_url = pl
                                .artwork_url
                                .as_deref()
                                .or_else(|| pl.tracks.first().and_then(|t| t.artwork_url.as_deref()));
                            let tex = cover_url.and_then(|u| self.images.get_or_fetch(u));
                            paint_artwork(ui.painter(), ar, tex, pl.id, CornerRadius::same(7));
                            ui.painter().text(
                                pos2(ar.right() + 10.0, pr.center().y - 7.5),
                                Align2::LEFT_CENTER,
                                &pl.name,
                                semibold_font(12.5),
                                if active { pal.text } else { pal.text },
                            );
                            let cnt = if pl.track_count > 0 { pl.track_count } else { pl.tracks.len() };
                            ui.painter().text(
                                pos2(ar.right() + 10.0, pr.center().y + 8.5),
                                Align2::LEFT_CENTER,
                                format!("{} · {} треков", if pl.is_liked { "Лайк" } else { "Плейлист" }, cnt),
                                FontId::proportional(11.0),
                                pal.text_subtle,
                            );
                            if presp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                open_pl_id = Some(pl.id);
                            }
                        }
                    });
                if let Some(pid) = open_pl_id {
                    self.open_playlist(pid);
                }

                // Bottom profile anchor
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.add_space(6.0);
                    if let Some(profile) = self.data.profile.clone() {
                        ui.horizontal(|ui| {
                            let (ar, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                            let tex = profile
                                .avatar_url
                                .as_deref()
                                .and_then(|u| self.images.get_or_fetch(u));
                            paint_artwork(ui.painter(), ar, tex, profile.id, CornerRadius::same(16));
                            ui.menu_button(
                                RichText::new(&profile.username).font(semibold_font(12.5)).color(pal.text),
                                |ui| {
                                    if ui.button("Открыть на soundcloud.com").clicked() {
                                        if !profile.permalink_url.is_empty() {
                                            open_in_system(&profile.permalink_url);
                                        }
                                        ui.close_menu();
                                    }
                                    if ui.button("Синхронизировать лайки").clicked() {
                                        self.sync_account();
                                        ui.close_menu();
                                    }
                                    if ui.button("Выйти").clicked() {
                                        self.sign_out(now);
                                        ui.close_menu();
                                    }
                                },
                            );
                        });
                    } else {
                        let btn = egui::Button::new(
                            RichText::new("Войти в SoundCloud")
                                .font(semibold_font(12.0))
                                .color(pal.text),
                        )
                        .fill(pal.glass_soft)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(12))
                        .min_size(vec2(ui.available_width(), 36.0));
                        if ui
                            .add_enabled(!self.auth_busy, btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.launch_embedded_login(false, now);
                        }
                    }
                });
            });
    }

    /// Floating deep smoked-glass player pill with shadow, specular rim & sleek sliders.
    fn draw_bottom_player(&mut self, ctx: &egui::Context, pal: Palette, now: f64) {
        let snap = self.audio.snapshot();
        let current = self.current_track.clone();
        let dur_secs = snap.duration_secs.max(
            current
                .as_ref()
                .map(|t| t.duration_ms as f32 / 1000.0)
                .unwrap_or(0.0),
        );
        let effective_pos = if self.current_track.as_ref().map(|t| t.id) == snap.track_id {
            snap.position_secs
        } else {
            self.pending_restore_seek.unwrap_or(0.0)
        };
        let progress = if dur_secs > 0.0 {
            (effective_pos / dur_secs).clamp(0.0, 1.0)
        } else {
            0.0
        };

        TopBottomPanel::bottom("sc_player")
            .exact_height(88.0)
            .frame(Frame::NONE.fill(Color32::TRANSPARENT).inner_margin(Margin::symmetric(14, 10)))
            .show(ctx, |ui| {
                let pframe = Frame::NONE
                    .fill(pal.glass_bg)
                    .shadow(glass_shadow(pal.is_light, true))
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(Margin::symmetric(18, 9))
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            // Left: Cover + Title/Artist + Add to playlist + Like
                            let left_w = 276.0;
                            ui.allocate_ui_with_layout(
                                vec2(left_w, 50.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    if let Some(ref tr) = current {
                                        let (ar, aresp) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::click());
                                        let tex = tr
                                            .artwork_sized("t120x120")
                                            .and_then(|u| self.images.get_or_fetch(&u));
                                        paint_artwork(ui.painter(), ar, tex, tr.id, CornerRadius::same(9));
                                        if aresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                            self.detail_track = Some(tr.clone());
                                            self.view = AppView::TrackDetail;
                                        }

                                        ui.add_space(4.0);
                                        ui.vertical(|ui| {
                                            ui.set_max_width(138.0);
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            let tr_resp = ui.add(
                                                egui::Label::new(
                                                    RichText::new(&tr.title).font(semibold_font(13.0)).color(pal.text),
                                                )
                                                .truncate()
                                                .sense(Sense::click()),
                                            );
                                            if tr_resp.clicked() {
                                                self.detail_track = Some(tr.clone());
                                                self.view = AppView::TrackDetail;
                                            }
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&tr.artist).size(11.5).color(pal.text_muted),
                                                )
                                                .truncate(),
                                            );
                                            if let Some(ref err) = snap.error {
                                                ui.label(RichText::new(err).size(9.5).color(SC_ERROR));
                                            }
                                        });

                                        let liked = self.is_liked(tr.id);
                                        if snap.is_playing {
                                            let (br, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                            paint_playing_bars(ui.painter(), br.center(), 12.0, pal.accent, now, true);
                                        }
                                        if icon_button(
                                            ui,
                                            26.0,
                                            "Добавить в плейлист",
                                            |p, c, col| paint_plus(p, c, 13.5, col),
                                            pal.text_muted,
                                            pal.text,
                                        )
                                        .clicked()
                                        {
                                            self.add_to_playlist_track = Some(tr.clone());
                                        }
                                        if icon_button(
                                            ui,
                                            28.0,
                                            if liked { "Убрать лайк" } else { "Лайк" },
                                            |p, c, col| paint_heart(p, c, 14.5, col, liked),
                                            if liked { pal.accent } else { pal.text_muted },
                                            pal.accent,
                                        )
                                        .clicked()
                                        {
                                            self.toggle_like(tr.clone(), now);
                                        }
                                    } else {
                                        ui.label(RichText::new("Выбери трек").size(12.5).color(pal.text_subtle));
                                    }
                                },
                            );

                            // Center: Symmetrical Lucide-style transport controls + hairline scrubber
                            let center_w = (ui.available_width() - 252.0).max(220.0);
                            ui.vertical(|ui| {
                                ui.set_width(center_w);
                                ui.spacing_mut().item_spacing.y = 1.0;

                                let row_w = 186.0;
                                ui.allocate_ui_with_layout(
                                    vec2(center_w, 36.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        ui.add_space(((center_w - row_w) * 0.5).max(0.0));

                                        let shuf_col = if self.data.settings.shuffle {
                                            pal.accent
                                        } else {
                                            pal.text_muted
                                        };
                                        if icon_button(
                                            ui,
                                            28.0,
                                            "Перемешать",
                                            |p, c, col| paint_shuffle(p, c, 15.0, col),
                                            shuf_col,
                                            pal.text,
                                        )
                                        .clicked()
                                        {
                                            self.data.settings.shuffle = !self.data.settings.shuffle;
                                            self.save();
                                        }
                                        if icon_button(
                                            ui,
                                            28.0,
                                            "Предыдущий (P)",
                                            |p, c, col| paint_prev(p, c, 15.0, col),
                                            pal.text,
                                            pal.accent,
                                        )
                                        .clicked()
                                        {
                                            self.play_prev();
                                        }
                                        if play_white_circle(ui, 36.0, snap.is_playing, snap.is_loading).clicked() {
                                            if let Some(cur) = self.current_track.clone() {
                                                if snap.track_id != Some(cur.id) {
                                                    self.start_stream_download(cur);
                                                } else {
                                                    self.audio.toggle_pause();
                                                }
                                            } else if let Some(first) = self.wave_tracks().first().cloned() {
                                                let list = self.wave_tracks();
                                                self.queue = list;
                                                self.queue_index = Some(0);
                                                self.start_stream_download(first);
                                            }
                                        }
                                        if icon_button(
                                            ui,
                                            28.0,
                                            "Следующий (N)",
                                            |p, c, col| paint_next(p, c, 15.0, col),
                                            pal.text,
                                            pal.accent,
                                        )
                                        .clicked()
                                        {
                                            self.play_next(false);
                                        }
                                        let rep_col = match self.data.settings.repeat {
                                            RepeatMode::Off => pal.text_muted,
                                            _ => pal.accent,
                                        };
                                        if icon_button(
                                            ui,
                                            28.0,
                                            "Повтор",
                                            |p, c, col| {
                                                paint_repeat(
                                                    p,
                                                    c,
                                                    15.0,
                                                    col,
                                                    self.data.settings.repeat == RepeatMode::One,
                                                )
                                            },
                                            rep_col,
                                            pal.text,
                                        )
                                        .clicked()
                                        {
                                            self.data.settings.repeat = match self.data.settings.repeat {
                                                RepeatMode::Off => RepeatMode::All,
                                                RepeatMode::All => RepeatMode::One,
                                                RepeatMode::One => RepeatMode::Off,
                                            };
                                            self.save();
                                        }
                                    },
                                );

                                // Sleek hairline progress scrubber (commits seek ONLY on click/release!)
                                ui.horizontal(|ui| {
                                    let shown_secs = self
                                        .scrub_preview
                                        .map(|f| f * dur_secs)
                                        .unwrap_or(effective_pos);
                                    ui.label(
                                        RichText::new(format_secs(shown_secs))
                                            .size(10.5)
                                            .color(pal.text_subtle),
                                    );
                                    let bw = (ui.available_width() - 42.0).max(60.0);
                                    let display_frac = self.scrub_preview.unwrap_or(progress);
                                    let track_bg = if pal.is_light {
                                        Color32::from_rgba_unmultiplied(18, 20, 30, 32)
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 36)
                                    };
                                    if let Some((f, committed)) = sleek_slider_scrub(
                                        ui,
                                        display_frac,
                                        bw,
                                        pal.accent,
                                        track_bg,
                                        pal.text,
                                    ) {
                                        if current.is_some() && dur_secs > 0.0 {
                                            if committed {
                                                self.scrub_preview = None;
                                                self.audio.seek(f * dur_secs);
                                            } else {
                                                self.scrub_preview = Some(f);
                                            }
                                        }
                                    } else if self.scrub_preview.is_some()
                                        && !ctx.input(|i| i.pointer.any_down())
                                    {
                                        self.scrub_preview = None;
                                    }
                                    ui.label(
                                        RichText::new(format_secs(dur_secs))
                                            .size(10.5)
                                            .color(pal.text_subtle),
                                    );
                                });
                            });

                            // Right: EQ, Lyrics, Queue, Volume sleek slider + %
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let vol_pct = if self.data.settings.muted {
                                    0
                                } else {
                                    (self.data.settings.volume * 100.0).round() as u32
                                };
                                ui.label(
                                    RichText::new(format!("{vol_pct}%"))
                                        .size(11.0)
                                        .color(pal.text_subtle),
                                );

                                let mut vol = if self.data.settings.muted {
                                    0.0
                                } else {
                                    self.data.settings.volume
                                };
                                let v_track = if pal.is_light {
                                    Color32::from_rgba_unmultiplied(18, 20, 30, 34)
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 34)
                                };
                                if sleek_slider(
                                    ui,
                                    &mut vol,
                                    0.0,
                                    1.0,
                                    66.0,
                                    pal.text,
                                    v_track,
                                    pal.text,
                                    false,
                                ) {
                                    self.data.settings.volume = vol;
                                    self.data.settings.muted = vol <= 0.001;
                                    self.audio.set_volume(vol);
                                    self.save();
                                }

                                let muted = self.data.settings.muted || self.data.settings.volume <= 0.001;
                                if icon_button(
                                    ui,
                                    26.0,
                                    "Звук (M)",
                                    |p, c, col| paint_volume(p, c, 14.5, col, muted),
                                    pal.text_muted,
                                    pal.text,
                                )
                                .clicked()
                                {
                                    self.data.settings.muted = !self.data.settings.muted;
                                    self.audio.set_volume(if self.data.settings.muted {
                                        0.0
                                    } else {
                                        self.data.settings.volume
                                    });
                                    self.save();
                                }

                                if icon_button(
                                    ui,
                                    26.0,
                                    "Очередь (Q)",
                                    |p, c, col| paint_queue(p, c, 14.0, col),
                                    if self.show_queue { pal.accent } else { pal.text_muted },
                                    pal.text,
                                )
                                .clicked()
                                {
                                    self.show_queue = !self.show_queue;
                                }

                                if icon_button(
                                    ui,
                                    26.0,
                                    "Текст песни (L)",
                                    |p, c, col| paint_mic(p, c, 14.0, col),
                                    if self.view == AppView::Lyrics { pal.accent } else { pal.text_muted },
                                    pal.text,
                                )
                                .clicked()
                                {
                                    self.view = if self.view == AppView::Lyrics {
                                        AppView::Wave
                                    } else {
                                        if let Some(tr) = current.clone() {
                                            self.ensure_lyrics_for(&tr);
                                        }
                                        AppView::Lyrics
                                    };
                                }

                                let eq_on = self.audio.eq.read().map(|e| e.enabled).unwrap_or(false);
                                if icon_button(
                                    ui,
                                    26.0,
                                    "Эквалайзер (E)",
                                    |p, c, col| paint_eq(p, c, 14.0, col),
                                    if self.show_eq || eq_on { pal.accent } else { pal.text_muted },
                                    pal.text,
                                )
                                .clicked()
                                {
                                    self.show_eq = !self.show_eq;
                                }
                            });
                        });
                    });
                paint_glass_sheen(ui.painter(), pframe.response.rect, 18.0, pal.sheen_alpha);
            });
    }

    /// Signature "Моя волна" Hero view matching soundcloud_mod/style-liquid.webp!
    fn draw_wave(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        let tracks = self.wave_tracks();
        let snap = self.audio.snapshot();

        // Top bar: bold Manrope heading + borderless smoked-glass vibe pills + Знакомое / Открытия
        ui.horizontal(|ui| {
            ui.label(RichText::new("Моя волна").font(display_font(25.0)).color(pal.text));
            ui.add_space(18.0);

            let vframe = Frame::NONE
                .fill(pal.glass_soft)
                .corner_radius(CornerRadius::same(18))
                .inner_margin(Margin::symmetric(4, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let mut picked: Option<&str> = None;
                        for &(slug, label) in VIBES {
                            let active = self.active_genre == slug;
                            let btn = egui::Button::new(
                                RichText::new(label)
                                    .font(if active { semibold_font(12.0) } else { FontId::proportional(12.0) })
                                    .color(if active { pal.text } else { pal.text_muted }),
                            )
                            .fill(if active { pal.glass_active } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(15))
                            .min_size(vec2(0.0, 26.0));
                            if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
                                picked = Some(slug);
                            }
                        }
                        if let Some(slug) = picked {
                            self.load_charts(slug);
                        }
                    });
                });
            paint_glass_sheen(ui.painter(), vframe.response.rect, 14.0, pal.sheen_alpha);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tframe = Frame::NONE
                    .fill(pal.glass_soft)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(3, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let disc_btn = egui::Button::new(
                                RichText::new("Открытия")
                                    .font(if self.wave_discovery { semibold_font(11.5) } else { FontId::proportional(11.5) })
                                    .color(if self.wave_discovery { pal.text } else { pal.text_muted }),
                            )
                            .fill(if self.wave_discovery { pal.glass_active } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(13));
                            if ui.add(disc_btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                self.wave_discovery = true;
                                self.wave_idx = 0;
                            }

                            let fam_btn = egui::Button::new(
                                RichText::new("Знакомое")
                                    .font(if !self.wave_discovery { semibold_font(11.5) } else { FontId::proportional(11.5) })
                                    .color(if !self.wave_discovery { pal.text } else { pal.text_muted }),
                            )
                            .fill(if !self.wave_discovery { pal.glass_active } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(13));
                            if ui.add(fam_btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                self.wave_discovery = false;
                                self.wave_idx = 0;
                            }
                        });
                    });
                paint_glass_sheen(ui.painter(), tframe.response.rect, 12.0, pal.sheen_alpha);
            });
        });

        ui.add_space(26.0);

        if tracks.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.label(
                    RichText::new(if self.charts_loading {
                        "Настраиваю волну SoundCloud..."
                    } else {
                        "Нет треков для волны"
                    })
                    .size(16.0)
                    .color(pal.text_muted),
                );
            });
            return;
        }

        if self.wave_idx >= tracks.len() {
            self.wave_idx = 0;
        }
        let center_track = self
            .current_track
            .clone()
            .filter(|ct| tracks.iter().any(|t| t.id == ct.id))
            .unwrap_or_else(|| tracks[self.wave_idx].clone());
        let center_pos = tracks
            .iter()
            .position(|t| t.id == center_track.id)
            .unwrap_or(self.wave_idx);

        // 5-Card Crisp Stacked Coverflow Stage
        let stage_h = 286.0;
        let (stage_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), stage_h), Sense::hover());
        let cx = stage_rect.center().x;
        let cy = stage_rect.center().y;
        let center_size = 258.0;

        // Smooth iOS damped spring physics for Wave CoverFlow transition
        let dt_local = ui.input(|i| i.unstable_dt).clamp(0.004, 0.04);
        if self.wave_slide.abs() > 0.001 || self.wave_vel.abs() > 0.001 {
            let stiffness = 210.0_f32;
            let damping = 22.0_f32;
            let accel = -stiffness * self.wave_slide - damping * self.wave_vel;
            self.wave_vel += accel * dt_local;
            self.wave_slide += self.wave_vel * dt_local;
            if self.wave_slide.abs() < 0.0015 && self.wave_vel.abs() < 0.005 {
                self.wave_slide = 0.0;
                self.wave_vel = 0.0;
            }
        } else {
            self.wave_slide = 0.0;
            self.wave_vel = 0.0;
        }

        let pulse = if snap.is_playing {
            1.0 + 0.05 * (now as f32 * 2.3).sin()
        } else {
            1.0
        };
        let halo_alpha = if pal.is_light {
            if snap.is_playing { 44 } else { 26 }
        } else if snap.is_playing {
            64
        } else {
            42
        };
        let halo = self.ambient.current().light_color32(halo_alpha);
        ui.painter().circle_filled(pos2(cx, cy), 160.0 * pulse, halo);

        let mut clicked_track: Option<Track> = None;

        let slots: &[(isize, f32, f32, u8)] = &[
            (-2, -252.0, 174.0, 115),
            (2, 252.0, 174.0, 115),
            (-1, -146.0, 214.0, 198),
            (1, 146.0, 214.0, 198),
            (0, 0.0, center_size, 255),
        ];

        for &(delta, dx, size, alpha) in slots {
            let idx = (center_pos as isize + delta).rem_euclid(tracks.len() as isize) as usize;
            let tr = &tracks[idx];
            let hover_key = ui.id().with(("wave_card", delta));
            let hovered = ui.rect_contains_pointer(Rect::from_center_size(pos2(cx + dx, cy), vec2(size, size)));
            let lift = ui.ctx().animate_bool(hover_key, hovered) * if delta == 0 { 6.0 } else { 9.0 };
            let r = Rect::from_center_size(
                pos2(cx + dx + self.wave_slide * 56.0, cy - lift),
                vec2(size + lift * 0.45, size + lift * 0.45),
            );
            let tex = tr
                .artwork_sized(if delta == 0 { "t500x500" } else { "t300x300" })
                .and_then(|u| self.images.get_or_fetch(&u));

            // Deep layered shadow under center & mid cards
            if delta.abs() <= 1 {
                let sh_a = if pal.is_light {
                    if delta == 0 { 42 } else { 22 }
                } else if delta == 0 {
                    125
                } else {
                    65
                };
                ui.painter().rect_filled(
                    r.translate(vec2(0.0, if delta == 0 { 14.0 } else { 8.0 })).expand(if delta == 0 { 4.0 } else { 2.0 }),
                    CornerRadius::same(if delta == 0 { 20 } else { 14 }),
                    Color32::from_rgba_unmultiplied(0, 0, 0, sh_a),
                );
            }

            paint_artwork(ui.painter(), r, tex, tr.id, CornerRadius::same(if delta == 0 { 18 } else { 14 }));

            if alpha < 255 {
                let dim_rgb = if pal.is_light { (242, 244, 249) } else { (10, 10, 14) };
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(14),
                    Color32::from_rgba_unmultiplied(dim_rgb.0, dim_rgb.1, dim_rgb.2, 255 - alpha),
                );
            }

            let resp = ui.interact(r, ui.id().with(("wave_card", delta)), Sense::click());
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked_track = Some(tr.clone());
            }
        }

        if let Some(t) = clicked_track {
            self.handle_card_action(CardAction::Play(t), Some(&tracks), now);
        }

        ui.add_space(16.0);

        // Bold Manrope-800 title + clean muted artist / duration
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(&center_track.title)
                    .font(display_font(32.0))
                    .color(pal.text),
            );
            ui.label(
                RichText::new(format!(
                    "{}   {}",
                    center_track.artist,
                    center_track.formatted_duration()
                ))
                .font(FontId::proportional(14.5))
                .color(pal.text_muted),
            );
        });

        ui.add_space(18.0);

        // Action row: Mic | Heart | Crisp Pill with real vector icon "Запустить волну" | Wave Details
        let is_cur = self.current_track.as_ref().map(|t| t.id) == Some(center_track.id);
        let is_playing = is_cur && snap.is_playing;

        let total_row_w = 374.0;
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - total_row_w) * 0.5).max(0.0));
            ui.spacing_mut().item_spacing.x = 12.0;

            if icon_button(
                ui,
                34.0,
                "Текст песни",
                |p, c, col| paint_mic(p, c, 17.0, col),
                pal.text_muted,
                pal.text,
            )
            .clicked()
            {
                self.ensure_lyrics_for(&center_track);
                self.view = AppView::Lyrics;
            }

            let liked = self.is_liked(center_track.id);
            if icon_button(
                ui,
                34.0,
                if liked { "Убрать лайк" } else { "Лайк" },
                |p, c, col| paint_heart(p, c, 18.0, col, liked),
                if liked { pal.accent } else { pal.text_muted },
                pal.accent,
            )
            .clicked()
            {
                self.toggle_like(center_track.clone(), now);
            }

            // Custom pill button with real vector icon (ZERO ASCII `|||`!)
            let (cta_r, cta_resp) = ui.allocate_exact_size(vec2(190.0, 44.0), Sense::click());
            let hov = ui.rect_contains_pointer(cta_r);
            let lift = ui.ctx().animate_bool(ui.id().with("wave_cta_h"), hov);
            ui.painter().rect_filled(
                cta_r.translate(vec2(0.0, 6.0)),
                CornerRadius::same(22),
                Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_light { 26 } else { 90 }),
            );
            ui.painter().rect_filled(
                cta_r.expand(lift * 1.6),
                CornerRadius::same(22),
                pal.cta_bg,
            );
            let label = if is_playing { "Пауза" } else { "Запустить волну" };
            let galley = ui.painter().layout_no_wrap(
                label.to_string(),
                bold_font(13.5),
                pal.cta_fg,
            );
            let content_w = 16.0 + 9.0 + galley.size().x;
            let start_x = cta_r.center().x - content_w * 0.5;
            let ic_c = pos2(start_x + 8.0, cta_r.center().y);
            if is_playing {
                paint_pause(ui.painter(), ic_c, 13.0, pal.cta_fg);
            } else {
                paint_wave_bars(ui.painter(), ic_c, 15.0, pal.cta_fg);
            }
            ui.painter().galley(
                pos2(start_x + 25.0, cta_r.center().y - galley.size().y * 0.5),
                galley,
                pal.cta_fg,
            );
            if cta_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.handle_card_action(CardAction::Play(center_track.clone()), Some(&tracks), now);
            }

            if icon_button(
                ui,
                34.0,
                "Добавить в плейлист",
                |p, c, col| paint_plus(p, c, 16.0, col),
                pal.text_muted,
                pal.text,
            )
            .clicked()
            {
                self.add_to_playlist_track = Some(center_track.clone());
            }

            if icon_button(
                ui,
                34.0,
                "Волна и детали трека",
                |p, c, col| paint_wave_bars(p, c, 16.0, col),
                pal.text_muted,
                pal.text,
            )
            .clicked()
            {
                self.handle_card_action(CardAction::OpenDetail(center_track.clone()), None, now);
            }
        });

        ui.add_space(12.0);

        // "Далее ..." hint
        let next_t = &tracks[(center_pos + 1) % tracks.len()];
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(format!("Далее   {}", next_t.title))
                    .size(12.5)
                    .color(pal.text_muted),
            );
        });

        // Subtle peek of upcoming tracks as glass mini-cards (matches home.webp bottom!)
        if tracks.len() > 2 {
            ui.add_space(28.0);
            let peek_w = ((ui.available_width() - 32.0) / 3.0).clamp(180.0, 290.0);
            let mut pick: Option<Track> = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for offset in 1..=3 {
                    let t = &tracks[(center_pos + offset) % tracks.len()];
                    let pf = Frame::NONE
                        .fill(pal.card_bg)
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(peek_w - 20.0);
                            ui.horizontal(|ui| {
                                let (ar, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                                let tex = t.artwork_sized("t120x120").and_then(|u| self.images.get_or_fetch(&u));
                                paint_artwork(ui.painter(), ar, tex, t.id, CornerRadius::same(9));
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.add(egui::Label::new(RichText::new(&t.title).font(semibold_font(12.5)).color(pal.text)).truncate());
                                    ui.add(egui::Label::new(RichText::new(&t.artist).size(11.0).color(pal.text_muted)).truncate());
                                });
                            });
                        });
                    paint_glass_sheen(ui.painter(), pf.response.rect, 14.0, pal.sheen_alpha.saturating_sub(8));
                    let resp = ui.interact(pf.response.rect, ui.id().with(("wave_peek", t.id)), Sense::click());
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        pick = Some(t.clone());
                    }
                }
            });
            if let Some(t) = pick {
                self.handle_card_action(CardAction::Play(t), Some(&tracks), now);
            }
        }
    }

    /// SoundCloud Catalog / Discover 2-column view with layered frosted glass hero
    fn draw_home(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        let total_w = ui.available_width();
        let sidebar_w = 276.0;
        let show_sidebar = total_w >= 820.0;
        let main_w = if show_sidebar {
            total_w - sidebar_w - 28.0
        } else {
            total_w
        };

        let mixed_title = match &self.data.profile {
            Some(p) => format!("Mixed for {}", p.username),
            None => "Подборки SoundCloud".to_string(),
        };

        let charts_snap = self.charts_tracks.clone();
        let mixed_snap = self.mixed_tracks.clone();
        let recent_snap = self.data.history.clone();
        let likes_snap = self.data.likes.clone();
        let artists_snap = self.suggested_artists.clone();

        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(main_w);

                // Catalog Hero with diagonal angled Cover Wall mosaic on the right
                let hero_h = 200.0;
                let (hero_r, _) = ui.allocate_exact_size(vec2(main_w, hero_h), Sense::hover());
                let hero_p = ui.painter_at(hero_r);
                hero_p.rect_filled(hero_r, CornerRadius::same(18), pal.card_bg);

                let wall_src: Vec<Track> = self
                    .data
                    .likes
                    .iter()
                    .chain(charts_snap.iter())
                    .chain(mixed_snap.iter())
                    .take(18)
                    .cloned()
                    .collect();
                if !wall_src.is_empty() {
                    let tile = 68.0_f32;
                    let gap = 8.0_f32;
                    let mut idx = 0usize;
                    for row in 0..3 {
                        for col in 0..5 {
                            let x = hero_r.right() - 375.0 + col as f32 * (tile + gap) + row as f32 * 24.0;
                            let y = hero_r.top() - 10.0 + row as f32 * (tile + gap);
                            let tr = Rect::from_min_size(pos2(x, y), vec2(tile, tile));
                            let track = &wall_src[idx % wall_src.len()];
                            idx += 1;
                            let tex = track
                                .artwork_sized("t120x120")
                                .and_then(|u| self.images.get_or_fetch(&u));
                            paint_artwork(&hero_p, tr, tex, track.id, CornerRadius::same(10));
                        }
                    }
                    // Smooth horizontal fade from opaque left into the cover mosaic
                    for step in 0..16 {
                        let t = step as f32 / 15.0;
                        let a = ((1.0 - t) * 235.0) as u8;
                        let x0 = hero_r.left() + t * (hero_r.width() * 0.72);
                        let sw = hero_r.width() * 0.06;
                        hero_p.rect_filled(
                            Rect::from_min_size(pos2(x0, hero_r.top()), vec2(sw, hero_h)),
                            CornerRadius::ZERO,
                            Color32::from_rgba_unmultiplied(pal.bg_base.r(), pal.bg_base.g(), pal.bg_base.b(), a),
                        );
                    }
                }
                hero_p.rect_stroke(
                    hero_r,
                    CornerRadius::same(18),
                    Stroke::new(1.0_f32, pal.glass_border),
                    StrokeKind::Inside,
                );
                paint_glass_sheen(&hero_p, hero_r, 18.0, pal.sheen_alpha);

                let text_rect = hero_r.shrink2(vec2(26.0, 22.0));
                let mut h_ui = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
                h_ui.label(RichText::new("Каталог").font(display_font(42.0)).color(pal.text));
                h_ui.label(
                    RichText::new(format!(
                        "Треков в медиатеке: {}  ·  Плейлистов: {}  ·  Подборка SoundCloud",
                        self.data.likes.len() + self.data.history.len(),
                        self.data.playlists.len()
                    ))
                    .size(12.5)
                    .color(pal.text_muted),
                );
                h_ui.add_space(16.0);
                // Clean floating hero buttons with real vector icons (NO ASCII `|||` / `✦`!)
                h_ui.horizontal(|ui| {
                    let (sr, sresp) = ui.allocate_exact_size(vec2(142.0, 36.0), Sense::click());
                    ui.painter().rect_filled(sr, CornerRadius::same(18), pal.cta_bg);
                    let sg = ui.painter().layout_no_wrap("Удиви меня".to_string(), semibold_font(12.5), pal.cta_fg);
                    let sx = sr.center().x - (14.0 + 7.0 + sg.size().x) * 0.5;
                    paint_play(ui.painter(), pos2(sx + 6.0, sr.center().y), 11.0, pal.cta_fg);
                    ui.painter().galley(pos2(sx + 20.0, sr.center().y - sg.size().y * 0.5), sg, pal.cta_fg);
                    if sresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        let pool = self.wave_tracks();
                        if !pool.is_empty() {
                            let mut rng = rand::thread_rng();
                            if let Some(pick) = pool.choose(&mut rng).cloned() {
                                self.queue = pool;
                                self.queue_index = self.queue.iter().position(|t| t.id == pick.id);
                                self.start_stream_download(pick);
                            }
                        }
                    }

                    let (wr, wresp) = ui.allocate_exact_size(vec2(138.0, 36.0), Sense::click());
                    ui.painter().rect_filled(wr, CornerRadius::same(18), pal.glass_active);
                    let wg = ui.painter().layout_no_wrap("Моя волна".to_string(), semibold_font(12.5), pal.text);
                    let wx = wr.center().x - (14.0 + 7.0 + wg.size().x) * 0.5;
                    paint_wave_bars(ui.painter(), pos2(wx + 7.0, wr.center().y), 13.5, pal.text);
                    ui.painter().galley(pos2(wx + 21.0, wr.center().y - wg.size().y * 0.5), wg, pal.text);
                    if wresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.view = AppView::Wave;
                    }
                });

                ui.add_space(16.0);

                ScrollArea::horizontal().id_salt("genres_scroll").show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut picked: Option<&str> = None;
                        for &(slug, label) in GENRES {
                            if action_chip(ui, label, self.active_genre == slug).clicked()
                                && self.active_genre != slug
                            {
                                picked = Some(slug);
                            }
                        }
                        if let Some(slug) = picked {
                            self.load_charts(slug);
                        }
                    });
                });
                ui.add_space(14.0);

                let mut more_off = self.more_offset;
                self.draw_carousel(ui, pal, "В центре внимания", &charts_snap, &mut more_off, now);
                self.more_offset = more_off;

                if !recent_snap.is_empty() {
                    let mut rec_off = self.recent_offset;
                    self.draw_carousel(ui, pal, "Недавние", &recent_snap, &mut rec_off, now);
                    self.recent_offset = rec_off;
                }

                if !mixed_snap.is_empty() {
                    let mut mix_off = self.mixed_offset;
                    self.draw_carousel(ui, pal, &mixed_title, &mixed_snap, &mut mix_off, now);
                    self.mixed_offset = mix_off;
                }
            });

            if show_sidebar {
                ui.add_space(24.0);
                ui.vertical(|ui| {
                    ui.set_width(sidebar_w);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("АРТИСТЫ ДЛЯ ВАС")
                                .font(bold_font(11.0))
                                .color(pal.text_muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(egui::Button::new(RichText::new("Обновить").size(11.0).color(pal.text_subtle)).frame(false))
                                .clicked()
                            {
                                self.load_suggested_artists();
                            }
                        });
                    });
                    ui.add_space(8.0);
                    let mut follow_toggle: Option<u64> = None;
                    for artist in artists_snap.iter().take(4) {
                        let is_f = self.data.followed_ids.contains(&artist.id);
                        if artist_follow_row(ui, artist, is_f, &mut self.images) {
                            follow_toggle = Some(artist.id);
                        }
                        ui.add_space(8.0);
                    }
                    if let Some(aid) = follow_toggle {
                        self.toggle_follow(aid, now);
                    }

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(format!("{} ЛАЙКОВ", likes_snap.len()))
                            .font(bold_font(11.0))
                            .color(pal.text_muted),
                    );
                    ui.add_space(8.0);
                    let cur_id = self.current_track.as_ref().map(|t| t.id);
                    let mut like_act: Option<CardAction> = None;
                    for tr in likes_snap.iter().take(4) {
                        let a = sidebar_like_row(ui, tr, cur_id == Some(tr.id), &mut self.images);
                        if !matches!(a, CardAction::None) {
                            like_act = Some(a);
                        }
                        ui.add_space(6.0);
                    }
                    if let Some(act) = like_act {
                        self.handle_card_action(act, Some(&likes_snap), now);
                    }
                });
            }
        });
    }

    fn draw_carousel(
        &mut self,
        ui: &mut egui::Ui,
        pal: Palette,
        heading: &str,
        tracks: &[Track],
        offset: &mut usize,
        now: f64,
    ) {
        if tracks.is_empty() {
            return;
        }
        let snap = self.audio.snapshot();
        let cur_id = self.current_track.as_ref().map(|t| t.id);

        ui.label(RichText::new(heading).font(bold_font(17.5)).color(pal.text));
        ui.add_space(6.0);

        let avail_w = ui.available_width();
        let gap = 14.0;
        let card_size = 148.0_f32;
        let visible = ((avail_w + gap) / (card_size + gap)).floor().max(2.0) as usize;
        let max_offset = tracks.len().saturating_sub(visible);
        if *offset > max_offset {
            *offset = max_offset;
        }
        let end = (*offset + visible).min(tracks.len());
        let slice = &tracks[*offset..end];
        let mut pending: Option<CardAction> = None;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for track in slice {
                let is_cur = cur_id == Some(track.id);
                let act = discover_card(
                    ui,
                    track,
                    card_size,
                    is_cur,
                    is_cur && snap.is_playing,
                    is_cur && snap.is_loading,
                    &mut self.images,
                );
                if !matches!(act, CardAction::None) {
                    pending = Some(act);
                }
            }
        });

        if max_offset > 0 {
            ui.horizontal(|ui| {
                if *offset > 0
                    && icon_button(
                        ui,
                        24.0,
                        "Назад",
                        |p, c, col| {
                            p.circle_filled(c, 11.0, pal.glass_active);
                            paint_chevron_left(p, c, 11.0, col);
                        },
                        pal.text,
                        pal.accent,
                    )
                    .clicked()
                {
                    *offset = offset.saturating_sub(2);
                }
                if *offset < max_offset
                    && icon_button(
                        ui,
                        24.0,
                        "Дальше",
                        |p, c, col| {
                            p.circle_filled(c, 11.0, pal.glass_active);
                            paint_chevron_right(p, c, 11.0, col);
                        },
                        pal.text,
                        pal.accent,
                    )
                    .clicked()
                {
                    *offset = (*offset + 2).min(max_offset);
                }
            });
        }

        if let Some(act) = pending {
            self.handle_card_action(act, Some(tracks), now);
        }
        ui.add_space(16.0);
    }

    /// Fullscreen Synced Lyrics View matching soundcloud_mod/lyrics.webp (minimal, ultra-clean!)
    fn draw_lyrics(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        let Some(track) = self.current_track.clone() else {
            ui.vertical_centered(|ui| {
                ui.add_space(120.0);
                ui.label(
                    RichText::new("Включи любой трек, чтобы увидеть текст")
                        .font(semibold_font(16.0))
                        .color(pal.text_muted),
                );
            });
            return;
        };
        if self.lyrics_query_for_id != Some(track.id) {
            self.lyrics_manual_query = track.title.clone();
            self.lyrics_manual_artist = track.artist.clone();
            self.lyrics_query_for_id = Some(track.id);
            self.last_lyric_idx = None;
            self.show_lyrics_search = false;
        }
        let snap = self.audio.snapshot();
        let dur_secs = snap.duration_secs.max(track.duration_ms as f32 / 1000.0);
        let effective_pos = if self.current_track.as_ref().map(|t| t.id) == snap.track_id {
            snap.position_secs
        } else {
            self.pending_restore_seek.unwrap_or(0.0)
        };
        let progress = if dur_secs > 0.0 {
            (effective_pos / dur_secs).clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Top minimal header: "Текст" pill left, Search + Close circle right
        ui.horizontal(|ui| {
            let pill = Frame::NONE
                .fill(pal.glass_active)
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::symmetric(14, 6))
                .show(ui, |ui| {
                    ui.label(RichText::new("Текст").font(semibold_font(12.5)).color(pal.text));
                });
            paint_glass_sheen(ui.painter(), pill.response.rect, 12.0, pal.sheen_alpha);

            if let Some(ref data) = self.lyrics {
                if data.track_id == track.id && !data.source.is_empty() {
                    let kind = if data.synced { "Sync" } else { "Текст" };
                    ui.label(
                        RichText::new(format!("{} · {kind}", data.source))
                            .size(11.5)
                            .color(pal.text_subtle),
                    );
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if round_close_btn(ui, pal.text_muted, pal.glass_active).clicked() {
                    self.view = AppView::Wave;
                }
                if icon_button(
                    ui,
                    30.0,
                    "Найти другой текст",
                    |p, c, col| paint_search(p, c, 14.5, col),
                    if self.show_lyrics_search { pal.accent } else { pal.text_muted },
                    pal.text,
                )
                .clicked()
                {
                    self.show_lyrics_search = !self.show_lyrics_search;
                }
            });
        });

        ui.add_space(24.0);

        ui.horizontal_top(|ui| {
            // Left pure glowing cover & minimalist transport column
            ui.vertical(|ui| {
                ui.set_width(340.0);
                ui.add_space(12.0);
                let (ar, _) = ui.allocate_exact_size(vec2(320.0, 320.0), Sense::hover());

                // Soft breathing aura ring behind cover (inspired by lyrics.webp!)
                let pulse = if snap.is_playing {
                    1.0 + 0.03 * (now as f32 * 2.1).sin()
                } else {
                    1.0
                };
                ui.painter().rect_filled(
                    ar.translate(vec2(0.0, 14.0)).expand(8.0 * pulse),
                    CornerRadius::same(28),
                    self.ambient.current().light_color32(if pal.is_light { 34 } else { 52 }),
                );
                ui.painter().rect_stroke(
                    ar.expand(6.0 * pulse),
                    CornerRadius::same(24),
                    Stroke::new(1.5_f32, self.ambient.current().glow_color32(if pal.is_light { 45 } else { 55 })),
                    StrokeKind::Outside,
                );
                let tex = track
                    .artwork_sized("t500x500")
                    .and_then(|u| self.images.get_or_fetch(&u));
                paint_artwork(ui.painter(), ar, tex, track.id, CornerRadius::same(20));

                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width(276.0);
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(RichText::new(&track.title).font(bold_font(21.0)).color(pal.text)).truncate());
                        ui.add(egui::Label::new(RichText::new(&track.artist).size(13.5).color(pal.text_muted)).truncate());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let liked = self.is_liked(track.id);
                        if icon_button(
                            ui,
                            30.0,
                            "Лайк",
                            |p, c, col| paint_heart(p, c, 17.0, col, liked),
                            if liked { pal.accent } else { pal.text_muted },
                            pal.accent,
                        )
                        .clicked()
                        {
                            self.toggle_like(track.clone(), now);
                        }
                    });
                });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let shown_secs = self
                        .scrub_preview
                        .map(|f| f * dur_secs)
                        .unwrap_or(snap.position_secs);
                    ui.label(RichText::new(format_secs(shown_secs)).size(11.0).color(pal.text_subtle));
                    let display_frac = self.scrub_preview.unwrap_or(progress);
                    let track_bg = if pal.is_light {
                        Color32::from_rgba_unmultiplied(18, 20, 30, 32)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 36)
                    };
                    if let Some((f, committed)) = sleek_slider_scrub(ui, display_frac, 238.0, pal.accent, track_bg, pal.text) {
                        if dur_secs > 0.0 {
                            if committed {
                                self.scrub_preview = None;
                                self.audio.seek(f * dur_secs);
                            } else {
                                self.scrub_preview = Some(f);
                            }
                        }
                    }
                    ui.label(RichText::new(format_secs(dur_secs)).size(11.0).color(pal.text_subtle));
                });

                ui.add_space(12.0);
                ui.allocate_ui_with_layout(
                    vec2(320.0, 50.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 18.0;
                        ui.add_space(28.0);
                        if icon_button(
                            ui,
                            28.0,
                            "Перемешать",
                            |p, c, col| paint_shuffle(p, c, 15.0, col),
                            if self.data.settings.shuffle { pal.accent } else { pal.text_muted },
                            pal.text,
                        )
                        .clicked()
                        {
                            self.data.settings.shuffle = !self.data.settings.shuffle;
                            self.save();
                        }
                        if icon_button(ui, 30.0, "Prev", |p, c, col| paint_prev(p, c, 16.5, col), pal.text, pal.accent).clicked() {
                            self.play_prev();
                        }
                        if play_white_circle(ui, 48.0, snap.is_playing, snap.is_loading).clicked() {
                            self.audio.toggle_pause();
                        }
                        if icon_button(ui, 30.0, "Next", |p, c, col| paint_next(p, c, 16.5, col), pal.text, pal.accent).clicked() {
                            self.play_next(false);
                        }
                        if icon_button(
                            ui,
                            28.0,
                            "Повтор",
                            |p, c, col| paint_repeat(p, c, 15.0, col, self.data.settings.repeat == RepeatMode::One),
                            if self.data.settings.repeat == RepeatMode::Off { pal.text_muted } else { pal.accent },
                            pal.text,
                        )
                        .clicked()
                        {
                            self.data.settings.repeat = match self.data.settings.repeat {
                                RepeatMode::Off => RepeatMode::All,
                                RepeatMode::All => RepeatMode::One,
                                RepeatMode::One => RepeatMode::Off,
                            };
                            self.save();
                        }
                    },
                );

                // Collapsible manual search (only shown when user clicks loupe OR lyrics missing!)
                let missing = self.lyrics_loading_for != Some(track.id)
                    && self.lyrics.as_ref().map(|d| d.track_id != track.id || d.lines.is_empty()).unwrap_or(true);
                if self.show_lyrics_search || missing {
                    ui.add_space(16.0);
                    let sf = Frame::NONE
                        .fill(pal.glass_soft)
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::singleline(&mut self.lyrics_manual_query)
                                    .hint_text("Название песни")
                                    .frame(false)
                                    .desired_width(292.0),
                            );
                            ui.add_space(4.0);
                            ui.add(
                                TextEdit::singleline(&mut self.lyrics_manual_artist)
                                    .hint_text("Исполнитель")
                                    .frame(false)
                                    .desired_width(292.0),
                            );
                            ui.add_space(6.0);
                            let loading = self.lyrics_loading_for == Some(track.id);
                            let btn = egui::Button::new(
                                RichText::new(if loading { "Ищу..." } else { "Найти текст" })
                                    .font(semibold_font(12.0))
                                    .color(SC_WHITE),
                            )
                            .fill(pal.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(vec2(120.0, 28.0));
                            if ui.add_enabled(!loading, btn).clicked() {
                                let qt = self.lyrics_manual_query.trim().to_string();
                                let qa = self.lyrics_manual_artist.trim().to_string();
                                if !qt.is_empty() {
                                    self.fetch_lyrics_query(track.id, qt, qa);
                                }
                            }
                        });
                    paint_glass_sheen(ui.painter(), sf.response.rect, 14.0, pal.sheen_alpha);
                }
            });

            ui.add_space(56.0);

            // Right expressive synced lyrics column (bold Manrope-800!)
            ui.vertical(|ui| {
                ScrollArea::vertical().id_salt("lyrics_scroll").show(ui, |ui| {
                    ui.add_space(40.0);
                    let loading = self.lyrics_loading_for == Some(track.id);
                    if let Some(ref data) = self.lyrics {
                        if data.track_id == track.id && !data.lines.is_empty() {
                            let active_idx = if data.synced {
                                data.lines
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, l)| l.time_secs.map(|t| t <= snap.position_secs + 0.25).unwrap_or(false))
                                    .map(|(i, _)| i)
                                    .last()
                            } else {
                                None
                            };
                            let idx_changed = active_idx != self.last_lyric_idx;

                            for (i, line) in data.lines.iter().enumerate() {
                                let is_active = active_idx == Some(i);
                                let dist = active_idx
                                    .map(|ai| (i as isize - ai as isize).unsigned_abs())
                                    .unwrap_or(0);
                                let base = pal.text;
                                let target_alpha = if is_active {
                                    1.0_f32
                                } else if !data.synced || dist == 1 {
                                    0.66
                                } else if dist == 2 {
                                    0.42
                                } else {
                                    0.23
                                };
                                let anim_id = ui.id().with(("lyric_anim", track.id, i));
                                let active_t = ui.ctx().animate_bool_with_time(anim_id, is_active, 0.24);
                                let alpha_t = ui.ctx().animate_value_with_time(
                                    anim_id.with("alpha"),
                                    target_alpha,
                                    0.26,
                                );
                                let font_sz = 24.0 + active_t * 6.5;
                                let alpha = (alpha_t * 255.0).clamp(0.0, 255.0) as u8;
                                let col = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha);
                                let resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(&line.text)
                                            .font(display_font(font_sz))
                                            .color(col),
                                    )
                                    .wrap()
                                    .sense(Sense::click()),
                                );
                                if is_active && idx_changed {
                                    resp.scroll_to_me(Some(Align::Center));
                                }
                                if let Some(ts) = line.time_secs {
                                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        self.audio.seek(ts);
                                    }
                                }
                                ui.add_space(16.0);
                            }
                            if idx_changed {
                                self.last_lyric_idx = active_idx;
                            }
                            return;
                        }
                    }

                    if loading {
                        ui.horizontal(|ui| {
                            let (sr, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                            paint_spinner(ui.painter(), sr.center(), 9.0, pal.accent, now);
                            ui.ctx().request_repaint_after(Duration::from_millis(33));
                            ui.label(
                                RichText::new("Ищу текст...")
                                    .font(semibold_font(19.0))
                                    .color(pal.text_muted),
                            );
                        });
                    } else {
                        ui.label(
                            RichText::new("Текст не найден")
                                .font(display_font(26.0))
                                .color(pal.text),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("Поправь название или артиста слева (убери «sped up», «slowed», ник перезалива) и нажми «Найти текст».")
                                .size(13.5)
                                .color(pal.text_muted),
                        );
                    }
                });
            });
        });
    }

    /// Seamless borderless floating glass 10-band Spline Equalizer modal with iOS spring reveal
    fn draw_eq_modal(&mut self, ctx: &egui::Context, pal: Palette) {
        let ease = ease_out_cubic(self.eq_anim);
        if ease <= 0.01 {
            return;
        }
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("eq_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, sresp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, ((if pal.is_light { 75.0 } else { 130.0 }) * ease) as u8),
                );
                if sresp.clicked() {
                    self.show_eq = false;
                }
            });

        let slide_y = (1.0 - ease) * 22.0;
        egui::Area::new(egui::Id::new("eq_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, slide_y))
            .show(ctx, |ui| {
                ui.set_opacity(ease);
                let mframe = Frame::NONE
                    .fill(pal.glass_bg)
                    .shadow(glass_shadow(pal.is_light, true))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(548.0);
                        let (mut enabled, mut gains, mut preset_name) = {
                            let e = self.audio.eq.read().unwrap();
                            (e.enabled, e.gains, e.preset_name.clone())
                        };

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(RichText::new("Эквалайзер").font(bold_font(18.0)).color(pal.text));
                                ui.label(RichText::new(&preset_name).size(12.0).color(pal.text_muted));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if round_close_btn(ui, pal.text_muted, pal.glass_active).clicked() {
                                    self.show_eq = false;
                                }
                                if pill_toggle(ui, "eq_sw", enabled, pal.accent, pal.glass_active) {
                                    enabled = !enabled;
                                }
                                if icon_button(
                                    ui,
                                    26.0,
                                    "Сбросить в ноль",
                                    |p, c, col| paint_refresh(p, c, 13.5, col),
                                    pal.text_muted,
                                    pal.text,
                                )
                                .clicked()
                                {
                                    gains = [0.0; EQ_BANDS];
                                    preset_name = "Ровный".to_string();
                                }
                            });
                        });

                        ui.add_space(12.0);

                        // Interactive spline canvas
                        let (rect, resp) = ui.allocate_exact_size(vec2(548.0, 184.0), Sense::click_and_drag());
                        let canvas_bg = if pal.is_light {
                            Color32::from_rgba_unmultiplied(18, 20, 30, 14)
                        } else {
                            Color32::from_rgba_unmultiplied(0, 0, 0, 95)
                        };
                        paint_glass_panel(ui.painter(), rect, 14, canvas_bg, pal.glass_border, pal.sheen_alpha.saturating_sub(10));

                        let pad_x = 28.0;
                        let pad_y = 22.0;
                        let inner_w = rect.width() - pad_x * 2.0;
                        let inner_h = rect.height() - pad_y * 2.0;
                        let mid_y = rect.top() + pad_y + inner_h * 0.5;

                        for db in [-12.0_f32, -6.0, 0.0, 6.0, 12.0] {
                            let y = mid_y - (db / 12.0) * (inner_h * 0.5);
                            let gcol = if pal.is_light {
                                Color32::from_rgba_unmultiplied(18, 20, 30, if db == 0.0 { 36 } else { 16 })
                            } else {
                                Color32::from_rgba_unmultiplied(255, 255, 255, if db == 0.0 { 26 } else { 10 })
                            };
                            ui.painter().line_segment(
                                [pos2(rect.left() + 10.0, y), pos2(rect.right() - 10.0, y)],
                                Stroke::new(1.0_f32, gcol),
                            );
                        }

                        if (resp.dragged() || resp.clicked()) && enabled {
                            if let Some(p) = resp.interact_pointer_pos() {
                                let rel_x = ((p.x - (rect.left() + pad_x)) / inner_w).clamp(0.0, 1.0);
                                let band = (rel_x * (EQ_BANDS - 1) as f32).round() as usize;
                                let db = ((mid_y - p.y) / (inner_h * 0.5) * 12.0).clamp(-12.0, 12.0);
                                gains[band] = db;
                                preset_name = "Свой".to_string();
                            }
                        }

                        let pts: Vec<egui::Pos2> = (0..EQ_BANDS)
                            .map(|i| {
                                let x = rect.left() + pad_x + (i as f32 / (EQ_BANDS - 1) as f32) * inner_w;
                                let y = mid_y - (gains[i] / 12.0) * (inner_h * 0.5);
                                pos2(x, y)
                            })
                            .collect();

                        let line_col = if enabled { pal.text } else { pal.text_subtle };
                        let smooth_pts = catmull_rom_sample(&pts, 8);
                        for p in &smooth_pts {
                            ui.painter().line_segment(
                                [pos2(p.x, p.y), pos2(p.x, rect.bottom() - 8.0)],
                                Stroke::new(
                                    3.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        pal.accent.r(),
                                        pal.accent.g(),
                                        pal.accent.b(),
                                        if enabled { 18 } else { 5 },
                                    ),
                                ),
                            );
                        }
                        ui.painter().add(egui::Shape::line(smooth_pts, Stroke::new(2.2_f32, line_col)));

                        for p in &pts {
                            ui.painter().circle_filled(*p, 5.0, line_col);
                            if enabled {
                                ui.painter().circle_stroke(*p, 8.5, Stroke::new(1.0_f32, pal.accent.linear_multiply(0.5)));
                            }
                        }

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            for lbl in EQ_LABELS {
                                ui.allocate_ui_with_layout(
                                    vec2(46.0, 16.0),
                                    Layout::centered_and_justified(egui::Direction::LeftToRight),
                                    |ui| {
                                        ui.label(RichText::new(lbl).size(10.5).color(pal.text_subtle));
                                    },
                                );
                            }
                        });

                        ui.add_space(12.0);
                        for row in EQ_PRESETS.chunks(5) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 7.0;
                                for &(name, p_gains) in row {
                                    let active = preset_name == name;
                                    let btn = egui::Button::new(
                                        RichText::new(name)
                                            .font(if active { semibold_font(11.5) } else { FontId::proportional(11.5) })
                                            .color(if active { pal.text } else { pal.text_muted }),
                                    )
                                    .fill(if active { pal.glass_active } else { pal.glass_soft })
                                    .stroke(if active { Stroke::new(1.0_f32, pal.accent) } else { Stroke::NONE })
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(vec2(104.0, 34.0));
                                    if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        gains = p_gains;
                                        preset_name = name.to_string();
                                        enabled = true;
                                    }
                                }
                            });
                            ui.add_space(6.0);
                        }

                        let mut e = self.audio.eq.write().unwrap();
                        e.enabled = enabled;
                        e.gains = gains;
                        e.preset_name = preset_name;
                    });
                paint_glass_sheen(ui.painter(), mframe.response.rect, 22.0, pal.sheen_alpha);
            });
    }

    fn draw_feed(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        let subtitle = if self.data.profile.is_some() {
            "Новые релизы ваших подписок"
        } else {
            "Войдите через soundcloud.com для личной ленты"
        };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Лента").font(bold_font(24.0)).color(pal.text));
                ui.label(RichText::new(subtitle).size(12.0).color(pal.text_muted));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_chip(ui, "↻ Обновить", false).clicked() {
                    self.load_feed();
                }
            });
        });
        ui.add_space(10.0);

        if self.feed_loading && self.feed_tracks.is_empty() {
            ui.label(RichText::new("Загрузка ленты...").color(pal.text_muted));
            return;
        }
        let tracks = self.feed_tracks.clone();
        self.draw_track_row_list(ui, &tracks, now);
    }

    fn draw_search(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        ui.label(
            RichText::new(format!("Результаты по запросу «{}»", self.search_query))
                .font(bold_font(21.0))
                .color(pal.text),
        );
        ui.add_space(8.0);
        if self.search_loading {
            ui.label(RichText::new("Поиск...").color(pal.text_muted));
            return;
        }
        if !self.search_users.is_empty() {
            ScrollArea::horizontal().id_salt("artists_scroll").show(ui, |ui| {
                ui.horizontal(|ui| {
                    for u in &self.search_users {
                        ui.vertical(|ui| {
                            ui.set_width(74.0);
                            let (ar, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                            let tex = u.avatar_url.as_deref().and_then(|url| self.images.get_or_fetch(url));
                            paint_artwork(ui.painter(), ar, tex, u.id, CornerRadius::same(28));
                            ui.add(
                                egui::Label::new(RichText::new(&u.username).font(bold_font(11.5)).color(pal.text))
                                    .truncate(),
                            );
                        });
                    }
                });
            });
            ui.add_space(12.0);
        }
        let tracks = self.search_tracks.clone();
        if tracks.is_empty() {
            ui.label(RichText::new("Ничего не найдено.").color(pal.text_subtle));
        } else {
            self.draw_track_row_list(ui, &tracks, now);
        }
    }

    fn draw_library(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        match self.library_tab {
            LibraryTab::Likes => self.draw_likes_page(ui, pal, now),
            LibraryTab::History => self.draw_history_page(ui, pal, now),
        }
    }

    /// Exact match to `liked.webp`: floating cover arc, left-aligned giant Manrope-800 title,
    /// round artist avatar chips, and ultra-clean airy tracklist rows.
    fn draw_likes_page(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        let likes_all = self.data.likes.clone();
        let total_ms: u64 = likes_all.iter().map(|t| t.duration_ms).sum();
        let total_mins = total_ms / 60_000;

        // Floating cover arc hero dissolving softly into ambient glow
        let avail_w = ui.available_width();
        let hero_h = 212.0;
        let (hero_r, _) = ui.allocate_exact_size(vec2(avail_w, hero_h), Sense::hover());
        let cx = hero_r.center().x;

        if !likes_all.is_empty() {
            let arc_count = likes_all.len().min(6);
            let tile = 132.0_f32;
            let step = (avail_w / (arc_count as f32 + 0.35)).min(156.0);
            let start_x = cx - step * (arc_count as f32 - 1.0) * 0.5;
            for i in 0..arc_count {
                let offset = i as f32 - (arc_count as f32 - 1.0) * 0.5;
                let x = start_x + i as f32 * step;
                let y = hero_r.top() + 74.0 + offset.abs() * 5.0;
                let r = Rect::from_center_size(pos2(x, y), vec2(tile, tile));
                let tr = &likes_all[i];
                let tex = tr
                    .artwork_sized("t300x300")
                    .and_then(|u| self.images.get_or_fetch(&u));
                paint_artwork(ui.painter(), r, tex, tr.id, CornerRadius::same(16));
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(16),
                    Color32::from_rgba_unmultiplied(
                        pal.bg_base.r(),
                        pal.bg_base.g(),
                        pal.bg_base.b(),
                        (45.0 + offset.abs() * 26.0) as u8,
                    ),
                );
            }
        }

        // Left-aligned giant Manrope-800 title overlapping bottom edge of cover arc
        ui.painter().text(
            pos2(hero_r.left() + 2.0, hero_r.bottom() - 48.0),
            Align2::LEFT_CENTER,
            "Любимые треки",
            display_font(44.0),
            pal.text,
        );
        ui.painter().text(
            pos2(hero_r.left() + 4.0, hero_r.bottom() - 10.0),
            Align2::LEFT_CENTER,
            format!("{} треков  ·  {total_mins} мин", likes_all.len()),
            FontId::proportional(13.0),
            pal.text_muted,
        );

        ui.add_space(10.0);

        // Controls row: Play + Shuffle + borderless smoked-glass search pill
        ui.horizontal(|ui| {
            let snap = self.audio.snapshot();
            let playing_like = self
                .current_track
                .as_ref()
                .map(|ct| likes_all.iter().any(|t| t.id == ct.id) && snap.is_playing)
                .unwrap_or(false);
            if play_white_circle(ui, 44.0, playing_like, false).clicked() {
                if playing_like {
                    self.audio.toggle_pause();
                } else if let Some(first) = likes_all.first().cloned() {
                    self.queue = likes_all.clone();
                    self.queue_index = Some(0);
                    self.start_stream_download(first);
                }
            }
            if icon_button(
                ui,
                32.0,
                "Перемешать",
                |p, c, col| paint_shuffle(p, c, 15.5, col),
                if self.data.settings.shuffle { pal.accent } else { pal.text_muted },
                pal.text,
            )
            .clicked()
            {
                self.data.settings.shuffle = !self.data.settings.shuffle;
                self.save();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let sf = Frame::NONE
                    .fill(pal.glass_soft)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(14, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (sr, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            paint_search(ui.painter(), sr.center(), 12.5, pal.text_subtle);
                            ui.add(
                                TextEdit::singleline(&mut self.likes_search)
                                    .hint_text("Искать в списке")
                                    .frame(false)
                                    .desired_width(170.0),
                            );
                        });
                    });
                paint_glass_sheen(ui.painter(), sf.response.rect, 14.0, pal.sheen_alpha.saturating_sub(6));
            });
        });

        ui.add_space(12.0);

        // Artist avatar filter pills (real mini round avatars like liked.webp!)
        let mut artists: Vec<(String, usize, Option<String>, u64)> = Vec::new();
        for t in &likes_all {
            if let Some(entry) = artists.iter_mut().find(|(a, _, _, _)| a == &t.artist) {
                entry.1 += 1;
            } else {
                let av = t.artist_avatar.clone().or_else(|| t.artwork_sized("t120x120"));
                artists.push((t.artist.clone(), 1, av, t.artist_id));
            }
        }
        artists.sort_by(|a, b| b.1.cmp(&a.1));

        ScrollArea::horizontal().id_salt("likes_artists_chips").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if action_chip(ui, "Все", self.likes_artist_filter.is_none()).clicked() {
                    self.likes_artist_filter = None;
                }
                for (name, cnt, av, aid) in artists.iter().take(10) {
                    let active = self.likes_artist_filter.as_deref() == Some(name.as_str());
                    let label = format!("{name}  {cnt}");
                    let galley = ui.painter().layout_no_wrap(label, semibold_font(11.5), if active { pal.text } else { pal.text_muted });
                    let desired = vec2(26.0 + galley.size().x + 14.0, 28.0);
                    let (cr, cresp) = ui.allocate_exact_size(desired, Sense::click());
                    let fill = if active {
                        pal.glass_active
                    } else if ui.rect_contains_pointer(cr) {
                        pal.glass_active
                    } else {
                        pal.glass_soft
                    };
                    ui.painter().rect_filled(cr, CornerRadius::same(14), fill);
                    let ar = Rect::from_min_size(pos2(cr.left() + 4.0, cr.center().y - 10.0), vec2(20.0, 20.0));
                    let tex = av.as_deref().and_then(|u| self.images.get_or_fetch(u));
                    paint_artwork(ui.painter(), ar, tex, *aid, CornerRadius::same(10));
                    ui.painter().galley(pos2(ar.right() + 7.0, cr.center().y - galley.size().y * 0.5), galley, if active { pal.text } else { pal.text_muted });
                    if cresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.likes_artist_filter = if active { None } else { Some(name.clone()) };
                    }
                }
            });
        });

        ui.add_space(12.0);

        let q = self.likes_search.trim().to_lowercase();
        let filtered: Vec<Track> = likes_all
            .into_iter()
            .filter(|t| {
                let artist_ok = self
                    .likes_artist_filter
                    .as_deref()
                    .map(|a| t.artist == a)
                    .unwrap_or(true);
                let q_ok = q.is_empty()
                    || t.title.to_lowercase().contains(&q)
                    || t.artist.to_lowercase().contains(&q);
                artist_ok && q_ok
            })
            .collect();

        if filtered.is_empty() {
            ui.label(RichText::new("Нет подходящих треков.").color(pal.text_subtle));
        } else {
            self.draw_compact_track_list(ui, &filtered, now);
        }
    }

    /// Exact match to `История` screenshot: giant title, total minutes, and album-cover skyline chart
    fn draw_history_page(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        let hist = self.data.history.clone();
        let total_mins: u64 = hist.iter().map(|t| t.duration_ms).sum::<u64>() / 60_000;

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("История").font(display_font(42.0)).color(pal.text));
                ui.label(
                    RichText::new(format!("{total_mins} минут  ·  {} треков", hist.len()))
                        .size(14.0)
                        .color(pal.text_muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !hist.is_empty() && action_chip(ui, "Очистить историю", false).clicked() {
                    self.data.history.clear();
                    self.save();
                }
            });
        });

        ui.add_space(16.0);

        if hist.is_empty() {
            ui.label(RichText::new("История прослушиваний пуста.").color(pal.text_subtle));
            return;
        }

        // Iconic album-cover skyline chart
        let chart_h = 156.0;
        let (chart_r, _) = ui.allocate_exact_size(vec2(ui.available_width(), chart_h), Sense::hover());
        let tile = 26.0_f32;
        let gap = 4.0_f32;
        let cols = ((chart_r.width() / (tile + gap)).floor() as usize).clamp(4, 24);
        let mut clicked_skyline: Option<Track> = None;

        for c in 0..cols {
            let track = &hist[c % hist.len()];
            let stack = 1 + (((track.id as usize).wrapping_mul(7) + c * 3) % 5);
            let x = chart_r.left() + c as f32 * (tile + gap) + 4.0;
            for r in 0..stack {
                let y = chart_r.bottom() - (r as f32 + 1.0) * (tile + 3.0);
                let tr = Rect::from_min_size(pos2(x, y), vec2(tile, tile));
                let cov_track = &hist[(c + r * 2) % hist.len()];
                let tex = cov_track
                    .artwork_sized("t120x120")
                    .and_then(|u| self.images.get_or_fetch(&u));
                paint_artwork(ui.painter(), tr, tex, cov_track.id, CornerRadius::same(5));
                let resp = ui.interact(tr, ui.id().with(("sky", c, r)), Sense::click());
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    clicked_skyline = Some(cov_track.clone());
                }
            }
        }
        if let Some(tr) = clicked_skyline {
            self.handle_card_action(CardAction::Play(tr), Some(&hist), now);
        }

        ui.add_space(18.0);
        self.draw_compact_track_list(ui, &hist, now);
    }

    fn draw_compact_track_list(&mut self, ui: &mut egui::Ui, tracks: &[Track], now: f64) {
        let snap = self.audio.snapshot();
        let cur_id = self.current_track.as_ref().map(|t| t.id);
        let mut pending: Option<CardAction> = None;

        for (i, track) in tracks.iter().enumerate() {
            let is_cur = cur_id == Some(track.id);
            let act = compact_track_row(
                ui,
                i,
                track,
                is_cur,
                is_cur && snap.is_playing,
                self.is_liked(track.id),
                &mut self.images,
            );
            if !matches!(act, CardAction::None) {
                pending = Some(act);
            }
            ui.add_space(2.0);
        }

        if let Some(act) = pending {
            self.handle_card_action(act, Some(tracks), now);
        }
    }

    fn draw_playlists(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Плейлисты").font(display_font(32.0)).color(pal.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.api.has_oauth() && action_chip(ui, "Синхронизировать", false).clicked() {
                    self.sync_account();
                }
            });
        });
        ui.add_space(12.0);

        let cf = Frame::NONE
            .fill(pal.glass_soft)
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let edit = ui.add(
                        TextEdit::singleline(&mut self.new_playlist_name)
                            .hint_text("Название нового плейлиста...")
                            .frame(false)
                            .desired_width(240.0),
                    );
                    if self.api.has_oauth() {
                        if action_chip(ui, "SoundCloud", self.new_playlist_cloud).clicked() {
                            self.new_playlist_cloud = true;
                        }
                        if action_chip(ui, "Локальный", !self.new_playlist_cloud).clicked() {
                            self.new_playlist_cloud = false;
                        }
                    }
                    let create_clicked = ui
                        .add(
                            egui::Button::new(RichText::new("+ Создать").font(semibold_font(12.0)).color(SC_WHITE))
                                .fill(pal.accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(10)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        || (edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                    if create_clicked && !self.new_playlist_name.trim().is_empty() {
                        let name = self.new_playlist_name.clone();
                        let on_cloud = self.new_playlist_cloud && self.api.has_oauth();
                        self.new_playlist_name.clear();
                        self.create_playlist(name, on_cloud, now);
                    }
                });
            });
        paint_glass_sheen(ui.painter(), cf.response.rect, 14.0, pal.sheen_alpha.saturating_sub(6));
        ui.add_space(18.0);

        let pls = self.data.playlists.clone();
        if pls.is_empty() {
            ui.label(
                RichText::new("Плейлистов пока нет. Войди в аккаунт SoundCloud или создай свой!")
                    .color(pal.text_muted),
            );
            return;
        }

        let avail_w = ui.available_width();
        let gap = 18.0;
        let card_size = 176.0_f32;
        let cols = ((avail_w + gap) / (card_size + gap)).floor().max(2.0) as usize;
        let mut open_id: Option<u64> = None;

        for chunk in pls.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for pl in chunk {
                    ui.vertical(|ui| {
                        ui.set_width(card_size);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        let (ar, aresp) = ui.allocate_exact_size(vec2(card_size, card_size), Sense::click());
                        let cover = pl
                            .artwork_url
                            .as_deref()
                            .map(|u| u.replace("-large.", "-t300x300."))
                            .or_else(|| pl.tracks.first().and_then(|t| t.artwork_sized("t300x300")));
                        let tex = cover.as_deref().and_then(|u| self.images.get_or_fetch(u));
                        paint_artwork(ui.painter(), ar, tex, pl.id, CornerRadius::same(12));
                        if ui.rect_contains_pointer(ar) {
                            ui.painter().rect_filled(
                                ar,
                                CornerRadius::same(12),
                                Color32::from_rgba_unmultiplied(0, 0, 0, 90),
                            );
                        }
                        if pl.is_liked {
                            let badge = Rect::from_min_size(pos2(ar.left() + 8.0, ar.top() + 8.0), vec2(50.0, 20.0));
                            ui.painter().rect_filled(badge, CornerRadius::same(6), Color32::from_rgba_unmultiplied(0, 0, 0, 185));
                            ui.painter().text(badge.center(), Align2::CENTER_CENTER, "♥ Лайк", FontId::proportional(10.5), pal.accent);
                        }
                        if aresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            open_id = Some(pl.id);
                        }
                        let tr = ui.add(
                            egui::Label::new(RichText::new(&pl.name).font(bold_font(13.0)).color(pal.text))
                                .truncate()
                                .sense(Sense::click()),
                        );
                        if tr.clicked() {
                            open_id = Some(pl.id);
                        }
                        let cnt = if pl.track_count > 0 { pl.track_count } else { pl.tracks.len() };
                        let sub = if pl.creator.is_empty() {
                            format!("{cnt} треков")
                        } else {
                            format!("{} · {cnt} треков", pl.creator)
                        };
                        ui.add(egui::Label::new(RichText::new(sub).size(11.5).color(pal.text_muted)).truncate());
                    });
                }
            });
            ui.add_space(18.0);
        }

        if let Some(pid) = open_id {
            self.open_playlist(pid);
        }
    }

    fn draw_playlist_detail(&mut self, ui: &mut egui::Ui, pal: Palette, pl_id: u64, now: f64) {
        let Some(pl) = self.data.playlists.iter().find(|p| p.id == pl_id).cloned() else {
            self.view = AppView::Playlists;
            return;
        };

        if action_chip(ui, "← Все плейлисты", false).clicked() {
            self.view = AppView::Playlists;
            return;
        }
        ui.add_space(12.0);

        // Hero header
        let cover_fallback = pl
            .artwork_url
            .clone()
            .or_else(|| pl.tracks.iter().find_map(|t| t.artwork_url.clone()));
        let sorted_tracks = {
            let mut list = pl.tracks.clone();
            match self.data.settings.playlist_sort {
                PlaylistSort::AddedNewest => list.reverse(),
                PlaylistSort::AddedOldest => {}
                PlaylistSort::TitleAsc => {
                    list.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
                }
                PlaylistSort::DurationDesc => {
                    list.sort_by(|a, b| b.duration_ms.cmp(&a.duration_ms));
                }
            }
            list
        };

        ui.horizontal_top(|ui| {
            let (ar, _) = ui.allocate_exact_size(vec2(170.0, 170.0), Sense::hover());
            let cover = cover_fallback.map(|u| u.replace("-large.", "-t300x300."));
            let tex = cover.as_deref().and_then(|u| self.images.get_or_fetch(u));
            paint_artwork(ui.painter(), ar, tex, pl.id, CornerRadius::same(14));

            ui.add_space(20.0);
            ui.vertical(|ui| {
                ui.add_space(12.0);
                let is_mine = self.is_own_playlist(&pl);
                let kind = if !is_mine {
                    "ЛАЙКНУТЫЙ ПЛЕЙЛИСТ"
                } else if pl.is_cloud {
                    "МОЙ ПЛЕЙЛИСТ SOUNDCLOUD"
                } else {
                    "ЛОКАЛЬНЫЙ ПЛЕЙЛИСТ"
                };
                ui.label(RichText::new(kind).font(bold_font(11.0)).color(pal.accent));
                let is_renaming = self.renaming_playlist_id == Some(pl_id);
                if is_renaming && is_mine {
                    ui.horizontal(|ui| {
                        let edit = ui.add(
                            TextEdit::singleline(&mut self.rename_playlist_input)
                                .hint_text("Новое название...")
                                .font(bold_font(20.0))
                                .desired_width(280.0),
                        );
                        let save_click = ui
                            .add(
                                egui::Button::new(RichText::new("Сохранить").font(semibold_font(12.0)).color(SC_WHITE))
                                    .fill(pal.accent)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(10)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                            || (edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                        if save_click {
                            let new_name = self.rename_playlist_input.clone();
                            self.renaming_playlist_id = None;
                            self.rename_playlist(pl_id, new_name, now);
                        }
                        if action_chip(ui, "Отмена", false).clicked() {
                            self.renaming_playlist_id = None;
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&pl.name).font(display_font(30.0)).color(pal.text));
                        if is_mine
                            && icon_button(
                                ui,
                                28.0,
                                "Переименовать плейлист",
                                |p, c, col| paint_edit(p, c, 14.0, col),
                                pal.text_muted,
                                pal.text,
                            )
                            .clicked()
                        {
                            self.renaming_playlist_id = Some(pl_id);
                            self.rename_playlist_input = pl.name.clone();
                        }
                    });
                }
                let cnt = if pl.track_count > 0 { pl.track_count } else { pl.tracks.len() };
                ui.label(
                    RichText::new(format!("{} · {cnt} треков", pl.creator))
                        .size(13.0)
                        .color(pal.text_muted),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if !sorted_tracks.is_empty() {
                        let play_btn = egui::Button::new(
                            RichText::new("▶  Слушать").font(bold_font(13.0)).color(pal.cta_fg),
                        )
                        .fill(pal.cta_bg)
                        .corner_radius(CornerRadius::same(20))
                        .min_size(vec2(132.0, 38.0));
                        if ui.add(play_btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            if let Some(first) = sorted_tracks.first().cloned() {
                                self.queue = sorted_tracks.clone();
                                self.queue_index = Some(0);
                                self.start_stream_download(first);
                            }
                        }
                    }
                    if !pl.is_cloud && action_chip(ui, "Удалить плейлист", false).clicked() {
                        self.data.playlists.retain(|p| p.id != pl_id);
                        self.save();
                        self.view = AppView::Playlists;
                    }
                });
            });
        });

        ui.add_space(16.0);

        // Sort bar (default: newest added first!)
        ui.horizontal(|ui| {
            ui.label(RichText::new("Сортировка:").size(12.0).color(pal.text_muted));
            for mode in [
                PlaylistSort::AddedNewest,
                PlaylistSort::AddedOldest,
                PlaylistSort::TitleAsc,
                PlaylistSort::DurationDesc,
            ] {
                if action_chip(ui, mode.label(), self.data.settings.playlist_sort == mode).clicked() {
                    self.data.settings.playlist_sort = mode;
                    self.save();
                }
            }
        });
        ui.add_space(10.0);

        if self.playlist_loading_id == Some(pl_id) && sorted_tracks.is_empty() {
            ui.label(RichText::new("Загружаю треки плейлиста...").color(pal.text_muted));
            return;
        }
        if sorted_tracks.is_empty() {
            ui.label(RichText::new("В этом плейлисте пока нет треков.").color(pal.text_subtle));
        } else {
            let is_mine = self.is_own_playlist(&pl);
            let snap = self.audio.snapshot();
            let cur_id = self.current_track.as_ref().map(|t| t.id);
            let mut pending: Option<CardAction> = None;
            let mut remove_tid: Option<u64> = None;
            let total_w = ui.available_width().max(240.0);
            let rm_w = 34.0;
            let track_w = if is_mine {
                (total_w - rm_w - 4.0).max(160.0)
            } else {
                total_w
            };

            for (i, track) in sorted_tracks.iter().enumerate() {
                let is_cur = cur_id == Some(track.id);
                if is_mine {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.set_width(total_w);
                        ui.allocate_ui_with_layout(
                            vec2(track_w, 54.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_width(track_w);
                                ui.set_max_width(track_w);
                                let act = compact_track_row(
                                    ui,
                                    i,
                                    track,
                                    is_cur,
                                    is_cur && snap.is_playing,
                                    self.is_liked(track.id),
                                    &mut self.images,
                                );
                                if !matches!(act, CardAction::None) {
                                    pending = Some(act);
                                }
                            },
                        );
                        let rm = ui
                            .add_sized(
                                vec2(rm_w, 34.0),
                                egui::Button::new(
                                    RichText::new("×").size(17.0).color(pal.text_subtle),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .on_hover_text("Удалить из плейлиста")
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if rm.clicked() {
                            remove_tid = Some(track.id);
                        }
                    });
                } else {
                    ui.allocate_ui_with_layout(
                        vec2(total_w, 54.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_width(total_w);
                            ui.set_max_width(total_w);
                            let act = compact_track_row(
                                ui,
                                i,
                                track,
                                is_cur,
                                is_cur && snap.is_playing,
                                self.is_liked(track.id),
                                &mut self.images,
                            );
                            if !matches!(act, CardAction::None) {
                                pending = Some(act);
                            }
                        },
                    );
                }
                ui.add_space(2.0);
            }

            if let Some(act) = pending {
                self.handle_card_action(act, Some(&sorted_tracks), now);
            }
            if let Some(tid) = remove_tid {
                self.remove_track_from_playlist(pl_id, tid, now);
            }
        }
    }

    fn draw_track_detail(&mut self, ui: &mut egui::Ui, pal: Palette, now: f64) {
        let Some(track) = self.detail_track.clone() else {
            self.view = AppView::Wave;
            return;
        };
        let snap = self.audio.snapshot();
        let is_cur = self.current_track.as_ref().map(|c| c.id) == Some(track.id);
        let dur_secs = (track.duration_ms as f32) / 1000.0;
        let progress = if is_cur && dur_secs > 0.0 {
            (snap.position_secs / dur_secs).clamp(0.0, 1.0)
        } else {
            0.0
        };

        if action_chip(ui, "← Назад", false).clicked() {
            self.view = AppView::Wave;
            return;
        }
        ui.add_space(10.0);

        let dframe = Frame::NONE
            .fill(pal.glass_soft)
            .stroke(Stroke::new(1.0_f32, pal.glass_border))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(Margin::same(22))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 270.0).max(240.0));
                        ui.horizontal(|ui| {
                            if play_circle_button(
                                ui,
                                54.0,
                                is_cur && snap.is_playing,
                                is_cur && snap.is_loading,
                            )
                            .clicked()
                            {
                                self.handle_card_action(CardAction::Play(track.clone()), None, now);
                            }
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&track.title).font(bold_font(22.0)).color(pal.text));
                                ui.label(RichText::new(&track.artist).size(14.0).color(pal.text_muted));
                            });
                        });
                        ui.add_space(28.0);
                        if let Some(seek_f) = interactive_waveform(
                            ui,
                            &track.waveform,
                            progress,
                            dur_secs,
                            110.0,
                            true,
                            is_cur,
                        ) {
                            self.handle_card_action(CardAction::Seek(track.clone(), seek_f), None, now);
                        }
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            let liked = self.is_liked(track.id);
                            if action_chip(ui, if liked { "♥ В любимых" } else { "♡ Лайк" }, liked).clicked() {
                                self.toggle_like(track.clone(), now);
                            }
                            if action_chip(ui, "+ В очередь", false).clicked() {
                                self.queue.push(track.clone());
                                self.show_toast("Добавлено в очередь", now);
                            }
                            if action_chip(ui, "Текст песни", false).clicked() {
                                self.current_track = Some(track.clone());
                                self.ensure_lyrics_for(&track);
                                self.view = AppView::Lyrics;
                            }
                            if !self.data.playlists.is_empty()
                                && action_chip(ui, "+ Плейлист", false).clicked()
                            {
                                self.add_to_playlist_track = Some(track.clone());
                            }
                            if !track.permalink_url.is_empty()
                                && action_chip(ui, "↗ SoundCloud", false).clicked()
                            {
                                open_in_system(&track.permalink_url);
                            }
                        });
                    });
                    ui.add_space(18.0);
                    let (art_rect, _) = ui.allocate_exact_size(vec2(236.0, 236.0), Sense::hover());
                    let tex = track
                        .artwork_sized("t500x500")
                        .and_then(|u| self.images.get_or_fetch(&u));
                    paint_artwork(ui.painter(), art_rect, tex, track.id, CornerRadius::same(14));
                });
            });
        paint_glass_sheen(ui.painter(), dframe.response.rect, 16.0, pal.sheen_alpha);
    }

    fn draw_queue_panel(&mut self, ctx: &egui::Context, pal: Palette) {
        let ease = ease_out_cubic(self.queue_anim);
        if ease <= 0.01 {
            return;
        }
        SidePanel::right("sc_queue")
            .exact_width((292.0 * ease).max(1.0))
            .resizable(false)
            .frame(
                Frame::NONE
                    .fill(pal.glass_bg)
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                ui.set_opacity(ease);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Очередь ({})", self.queue.len()))
                            .font(bold_font(14.5))
                            .color(pal.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Очистить").clicked() {
                            self.queue.clear();
                            self.queue_index = None;
                        }
                    });
                });
                ui.separator();

                let cur_id = self.current_track.as_ref().map(|t| t.id);
                let mut click_idx: Option<usize> = None;
                let mut remove_idx: Option<usize> = None;

                ScrollArea::vertical().show(ui, |ui| {
                    for (i, t) in self.queue.iter().enumerate() {
                        let is_cur = cur_id == Some(t.id) && self.queue_index == Some(i);
                        Frame::NONE
                            .fill(if is_cur { pal.glass_active } else { Color32::TRANSPARENT })
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (ar, aresp) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::click());
                                    let tex = t
                                        .artwork_sized("t120x120")
                                        .and_then(|u| self.images.get_or_fetch(&u));
                                    paint_artwork(ui.painter(), ar, tex, t.id, CornerRadius::same(6));
                                    if aresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        click_idx = Some(i);
                                    }
                                    ui.vertical(|ui| {
                                        ui.set_max_width(172.0);
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let tr = ui.add(
                                            egui::Label::new(
                                                RichText::new(&t.title)
                                                    .font(bold_font(12.0))
                                                    .color(if is_cur { pal.accent } else { pal.text }),
                                            )
                                            .truncate()
                                            .sense(Sense::click()),
                                        );
                                        if tr.clicked() {
                                            click_idx = Some(i);
                                        }
                                        ui.add(
                                            egui::Label::new(RichText::new(&t.artist).size(11.0).color(pal.text_muted))
                                                .truncate(),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.add(egui::Button::new(RichText::new("×").color(pal.text_subtle)).frame(false)).clicked() {
                                            remove_idx = Some(i);
                                        }
                                    });
                                });
                            });
                    }
                });

                if let Some(i) = click_idx {
                    if let Some(t) = self.queue.get(i).cloned() {
                        self.queue_index = Some(i);
                        self.start_stream_download(t);
                    }
                }
                if let Some(i) = remove_idx {
                    self.queue.remove(i);
                    if self.queue_index == Some(i) {
                        self.queue_index = None;
                    } else if let Some(qi) = self.queue_index {
                        if i < qi {
                            self.queue_index = Some(qi - 1);
                        }
                    }
                }
            });
    }

    fn draw_track_row_list(&mut self, ui: &mut egui::Ui, tracks: &[Track], now: f64) {
        let snap = self.audio.snapshot();
        let cur_id = self.current_track.as_ref().map(|t| t.id);
        let mut pending: Option<CardAction> = None;

        for track in tracks {
            let is_cur = cur_id == Some(track.id);
            let dur = (track.duration_ms as f32) / 1000.0;
            let progress = if is_cur && dur > 0.0 {
                (snap.position_secs / dur).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let act = track_row(
                ui,
                track,
                is_cur,
                is_cur && snap.is_playing,
                is_cur && snap.is_loading,
                progress,
                self.is_liked(track.id),
                &mut self.images,
            );
            if !matches!(act, CardAction::None) {
                pending = Some(act);
            }
            ui.add_space(8.0);
        }

        if let Some(act) = pending {
            self.handle_card_action(act, Some(tracks), now);
        }
    }

    /// Seamless custom floating glass Settings modal with iOS spring reveal
    fn draw_settings_modal(&mut self, ctx: &egui::Context, pal: Palette, now: f64) {
        let ease = ease_out_cubic(self.settings_anim);
        if ease <= 0.01 {
            return;
        }
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("settings_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, sresp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, ((if pal.is_light { 75.0 } else { 132.0 }) * ease) as u8),
                );
                if sresp.clicked() {
                    self.show_settings = false;
                }
            });

        let slide_y = (1.0 - ease) * 22.0;
        egui::Area::new(egui::Id::new("settings_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, slide_y))
            .show(ctx, |ui| {
                ui.set_opacity(ease);
                let mframe = Frame::NONE
                    .fill(pal.glass_bg)
                    .shadow(glass_shadow(pal.is_light, true))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .show(ui, |ui| {
                        ui.set_width(432.0);
                        ui.spacing_mut().item_spacing.y = 8.0;

                        // Header
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Настройки").font(bold_font(20.0)).color(pal.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if round_close_btn(ui, pal.text_muted, pal.glass_active).clicked() {
                                    self.show_settings = false;
                                }
                            });
                        });

                        ui.add_space(4.0);

                        // Account Card
                        Frame::NONE
                            .fill(pal.glass_soft)
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::symmetric(14, 12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    if let Some(ref p) = self.data.profile {
                                        let (ar, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
                                        let tex = p.avatar_url.as_deref().and_then(|u| self.images.get_or_fetch(u));
                                        paint_artwork(ui.painter(), ar, tex, p.id, CornerRadius::same(19));
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            ui.label(RichText::new(&p.username).font(semibold_font(13.5)).color(pal.text));
                                            ui.label(RichText::new(format!("{} лайков · SoundCloud", p.likes_count)).size(11.5).color(SC_GREEN));
                                        });
                                    } else {
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            ui.label(RichText::new("Аккаунт SoundCloud").font(semibold_font(13.5)).color(pal.text));
                                            ui.label(RichText::new("Режим гостя").size(11.5).color(pal.text_muted));
                                        });
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if self.data.profile.is_some() {
                                            let out_btn = egui::Button::new(RichText::new("Выйти").font(semibold_font(11.5)).color(SC_ERROR))
                                                .fill(Color32::from_rgba_unmultiplied(255, 98, 98, 22))
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(10));
                                            if ui.add(out_btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                                self.sign_out(now);
                                            }
                                        }
                                        let login_btn = egui::Button::new(
                                            RichText::new(if self.data.profile.is_some() { "Сменить" } else { "Войти" })
                                                .font(semibold_font(11.5))
                                                .color(pal.cta_fg),
                                        )
                                        .fill(pal.cta_bg)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(10));
                                        if ui.add_enabled(!self.auth_busy, login_btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                            self.show_settings = false;
                                            self.launch_embedded_login(false, now);
                                        }
                                    });
                                });
                            });

                        ui.add_space(6.0);

                        // Theme Switcher (segmented glass bar!)
                        ui.label(RichText::new("Оформление").font(semibold_font(12.5)).color(pal.text_muted));
                        let mut changed = false;
                        Frame::NONE
                            .fill(pal.glass_soft)
                            .corner_radius(CornerRadius::same(13))
                            .inner_margin(Margin::same(4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let btn_w = (432.0 - 16.0) / 3.0;
                                    for mode in [ThemeMode::Dark, ThemeMode::Light, ThemeMode::Custom] {
                                        let active = self.data.settings.theme_mode == mode;
                                        let btn = egui::Button::new(
                                            RichText::new(mode.label())
                                                .font(if active { semibold_font(12.5) } else { FontId::proportional(12.5) })
                                                .color(if active { pal.cta_fg } else { pal.text_muted }),
                                        )
                                        .fill(if active { pal.cta_bg } else { Color32::TRANSPARENT })
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(10))
                                        .min_size(vec2(btn_w, 32.0));
                                        if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
                                            self.data.settings.theme_mode = mode;
                                            changed = true;
                                        }
                                    }
                                });
                            });

                        if self.data.settings.theme_mode == ThemeMode::Custom {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(7.0, 7.0);
                                for &(name, acc, bg, op) in THEME_PRESETS {
                                    let active = self.data.settings.accent_rgb == acc
                                        && self.data.settings.bg_tint_rgb == bg;
                                    let sw_col = Color32::from_rgb(acc[0], acc[1], acc[2]);
                                    let bg_col = Color32::from_rgb(bg[0], bg[1], bg[2]);
                                    let (pr, presp) = ui.allocate_exact_size(vec2(102.0, 30.0), Sense::click());
                                    ui.painter().rect(
                                        pr,
                                        CornerRadius::same(10),
                                        if active { pal.glass_active } else { pal.glass_soft },
                                        if active { Stroke::new(1.3_f32, sw_col) } else { Stroke::NONE },
                                        StrokeKind::Inside,
                                    );
                                    // Two-tone swatch dot (bg + accent)
                                    ui.painter().circle_filled(pos2(pr.left() + 13.0, pr.center().y), 6.5, bg_col);
                                    ui.painter().circle_filled(pos2(pr.left() + 15.0, pr.center().y), 4.5, sw_col);
                                    ui.painter().text(
                                        pos2(pr.left() + 26.0, pr.center().y),
                                        Align2::LEFT_CENTER,
                                        name,
                                        if active { semibold_font(11.0) } else { FontId::proportional(11.0) },
                                        pal.text,
                                    );
                                    if presp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        self.data.settings.accent_rgb = acc;
                                        self.data.settings.bg_tint_rgb = bg;
                                        self.data.settings.glass_opacity = op;
                                        changed = true;
                                    }
                                }
                            });

                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Акцент").size(12.0).color(pal.text_muted));
                                if ui.color_edit_button_srgb(&mut self.data.settings.accent_rgb).changed() {
                                    changed = true;
                                }
                                ui.add_space(20.0);
                                ui.label(RichText::new("Фон").size(12.0).color(pal.text_muted));
                                if ui.color_edit_button_srgb(&mut self.data.settings.bg_tint_rgb).changed() {
                                    changed = true;
                                }
                            });
                        }

                        // Glass opacity sleek slider
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Плотность стекла").size(12.0).color(pal.text_muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let pct = (self.data.settings.glass_opacity * 100.0).round() as u32;
                                ui.label(RichText::new(format!("{pct}%")).size(11.5).color(pal.text_subtle));
                                let mut op = self.data.settings.glass_opacity;
                                let t_bg = if pal.is_light {
                                    Color32::from_rgba_unmultiplied(18, 20, 30, 32)
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 34)
                                };
                                if sleek_slider(ui, &mut op, 0.42, 0.96, 170.0, pal.accent, t_bg, pal.text, true) {
                                    self.data.settings.glass_opacity = op;
                                    changed = true;
                                }
                            });
                        });

                        if changed {
                            apply_palette(ctx, Palette::from_settings(&self.data.settings));
                            self.last_theme_sig = self.theme_sig();
                            self.save();
                        }

                        ui.add_space(6.0);

                        // Audio Quality segmented chips
                        ui.label(RichText::new("Качество звука").font(semibold_font(12.5)).color(pal.text_muted));
                        let mut quality = self.data.settings.quality;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            for (q, short_label) in [
                                (AudioQuality::Auto, "Авто"),
                                (AudioQuality::HighAac160, "AAC 160"),
                                (AudioQuality::LowAac96, "AAC 96"),
                                (AudioQuality::ProgressiveMp3, "MP3"),
                            ] {
                                let active = quality == q;
                                let btn = egui::Button::new(
                                    RichText::new(short_label)
                                        .font(if active { semibold_font(11.5) } else { FontId::proportional(11.5) })
                                        .color(if active { pal.text } else { pal.text_muted }),
                                )
                                .fill(if active { pal.glass_active } else { pal.glass_soft })
                                .stroke(if active { Stroke::new(1.0_f32, pal.accent) } else { Stroke::NONE })
                                .corner_radius(CornerRadius::same(10))
                                .min_size(vec2(101.0, 30.0));
                                if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
                                    quality = q;
                                    self.data.settings.quality = quality;
                                    self.save();
                                }
                            }
                        });

                        ui.add_space(6.0);

                        // Cache card with pill toggle
                        let cache_mb = self.storage.cache_size_bytes() as f64 / (1024.0 * 1024.0);
                        Frame::NONE
                            .fill(pal.glass_soft)
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.label(RichText::new("Кэшировать треки").font(semibold_font(12.5)).color(pal.text));
                                        ui.label(RichText::new(format!("Занято: {cache_mb:.1} МБ")).size(11.0).color(pal.text_subtle));
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if pill_toggle(ui, "cache_sw", self.data.settings.cache_enabled, pal.accent, pal.glass_active) {
                                            self.data.settings.cache_enabled = !self.data.settings.cache_enabled;
                                            self.audio.set_cache_config(self.data.settings.cache_enabled, self.data.settings.cache_limit_mb);
                                            self.save();
                                        }
                                        if ui
                                            .add(egui::Button::new(RichText::new("Очистить").size(11.5).color(pal.text_muted)).fill(pal.glass_active).stroke(Stroke::NONE).corner_radius(CornerRadius::same(8)))
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            self.storage.clear_cache();
                                            self.images.clear_memory();
                                            self.show_toast("Кэш очищен", now);
                                        }
                                        if ui
                                            .add(egui::Button::new(RichText::new("Папка").size(11.5).color(pal.text_muted)).fill(pal.glass_active).stroke(Stroke::NONE).corner_radius(CornerRadius::same(8)))
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            open_folder(&self.storage.data_dir);
                                        }
                                    });
                                });
                            });
                    });
                paint_glass_sheen(ui.painter(), mframe.response.rect, 22.0, pal.sheen_alpha);
            });
    }

    fn draw_add_to_playlist_modal(&mut self, ctx: &egui::Context, pal: Palette, now: f64) {
        let ease = ease_out_cubic(self.pl_modal_anim);
        if ease <= 0.01 {
            return;
        }
        let Some(track) = self.add_to_playlist_track.clone() else {
            return;
        };
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("pl_modal_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, sresp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, ((if pal.is_light { 70.0 } else { 125.0 }) * ease) as u8),
                );
                if sresp.clicked() {
                    self.add_to_playlist_track = None;
                }
            });

        let own_playlists: Vec<UserPlaylist> = self
            .data
            .playlists
            .iter()
            .filter(|p| self.is_own_playlist(p))
            .cloned()
            .collect();
        let mut chosen_pl: Option<u64> = None;
        let mut close_now = false;
        let slide_y = (1.0 - ease) * 20.0;

        egui::Area::new(egui::Id::new("pl_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, slide_y))
            .show(ctx, |ui| {
                ui.set_opacity(ease);
                let mf = Frame::NONE
                    .fill(pal.glass_bg)
                    .shadow(glass_shadow(pal.is_light, true))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(380.0);
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(RichText::new("Добавить в плейлист").font(bold_font(17.5)).color(pal.text));
                                ui.add(
                                    egui::Label::new(RichText::new(&track.title).size(12.0).color(pal.text_muted))
                                        .truncate(),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if round_close_btn(ui, pal.text_muted, pal.glass_active).clicked() {
                                    close_now = true;
                                }
                            });
                        });

                        ui.add_space(12.0);

                        if own_playlists.is_empty() {
                            ui.label(
                                RichText::new("У тебя пока нет своих плейлистов. Создай один в разделе «Плейлисты»!")
                                    .size(12.5)
                                    .color(pal.text_muted),
                            );
                        } else {
                            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                                for pl in &own_playlists {
                                    let already = pl.tracks.iter().any(|t| t.id == track.id);
                                    let (pr, presp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
                                    let hov = ui.rect_contains_pointer(pr);
                                    if hov {
                                        ui.painter().rect_filled(pr, CornerRadius::same(12), pal.glass_soft);
                                    }
                                    let ar = Rect::from_min_size(pos2(pr.left() + 6.0, pr.top() + 5.0), vec2(38.0, 38.0));
                                    let cov = pl
                                        .artwork_url
                                        .as_deref()
                                        .or_else(|| pl.tracks.first().and_then(|t| t.artwork_url.as_deref()));
                                    let tex = cov.and_then(|u| self.images.get_or_fetch(u));
                                    paint_artwork(ui.painter(), ar, tex, pl.id, CornerRadius::same(8));
                                    ui.painter().text(
                                        pos2(ar.right() + 12.0, pr.center().y - 7.5),
                                        Align2::LEFT_CENTER,
                                        &pl.name,
                                        semibold_font(13.0),
                                        pal.text,
                                    );
                                    let tag = if pl.is_cloud { "SoundCloud" } else { "Локальный" };
                                    let cnt = if pl.track_count > 0 { pl.track_count } else { pl.tracks.len() };
                                    ui.painter().text(
                                        pos2(ar.right() + 12.0, pr.center().y + 8.5),
                                        Align2::LEFT_CENTER,
                                        format!("{tag} · {cnt} треков"),
                                        FontId::proportional(11.0),
                                        pal.text_subtle,
                                    );
                                    ui.painter().text(
                                        pos2(pr.right() - 12.0, pr.center().y),
                                        Align2::RIGHT_CENTER,
                                        if already { "Есть" } else { "+" },
                                        semibold_font(if already { 11.0 } else { 18.0 }),
                                        if already { SC_GREEN } else { pal.accent },
                                    );
                                    if !already && presp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        chosen_pl = Some(pl.id);
                                    }
                                }
                            });
                        }
                    });
                paint_glass_sheen(ui.painter(), mf.response.rect, 22.0, pal.sheen_alpha);
            });

        if let Some(pid) = chosen_pl {
            self.add_track_to_playlist(pid, track, now);
            self.add_to_playlist_track = None;
        } else if close_now {
            self.add_to_playlist_track = None;
        }
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn step_anim(val: &mut f32, target: bool, dt: f32, speed: f32) -> bool {
    let dst = if target { 1.0 } else { 0.0 };
    let prev = *val;
    if target {
        *val = (*val + dt * speed).min(dst);
    } else {
        *val = (*val - dt * (speed * 1.25)).max(dst);
    }
    (*val - prev).abs() > 0.0005 || (*val - dst).abs() > 0.001
}

fn catmull_rom_sample(pts: &[egui::Pos2], segs: usize) -> Vec<egui::Pos2> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity((pts.len() - 1) * segs + 1);
    for i in 0..pts.len() - 1 {
        let p0 = pts[i.saturating_sub(1)];
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = pts[(i + 2).min(pts.len() - 1)];
        for s in 0..segs {
            let t = s as f32 / segs as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.x)
                    + (-p0.x + p2.x) * t
                    + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                    + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5
                * ((2.0 * p1.y)
                    + (-p0.y + p2.y) * t
                    + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                    + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            out.push(pos2(x, y));
        }
    }
    out.push(*pts.last().unwrap());
    out
}

impl eframe::App for RustCloudApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        let dt = ctx.input(|i| i.unstable_dt).clamp(0.004, 0.05);

        self.drain_events(now);
        let img_updated = self.images.poll(ctx);
        self.handle_shortcuts(ctx);
        self.update_ambient_target();

        let pal = Palette::from_settings(&self.data.settings);
        let sig = self.theme_sig();
        if sig != self.last_theme_sig {
            apply_palette(ctx, pal);
            self.last_theme_sig = sig;
        }

        // Smooth iOS cubic ease-out view transition + modal & panel reveal animations
        if self.view != self.last_view {
            self.last_view = self.view;
            self.view_fade = 0.0;
        }
        if self.view_fade < 0.995 {
            self.view_fade = (self.view_fade + dt * 4.4).min(1.0);
        } else {
            self.view_fade = 1.0;
        }
        let any_ui_anim = step_anim(&mut self.eq_anim, self.show_eq, dt, 6.2)
            | step_anim(&mut self.settings_anim, self.show_settings, dt, 6.2)
            | step_anim(&mut self.pl_modal_anim, self.add_to_playlist_track.is_some(), dt, 6.5)
            | step_anim(&mut self.queue_anim, self.show_queue, dt, 6.8);

        let snap = self.audio.snapshot();
        if snap.is_playing && now - self.last_state_saved_at > 10.0 {
            self.last_state_saved_at = now;
            self.data.last_track = self.current_track.clone();
            self.data.last_position_secs = snap.position_secs;
            RustCloudApp::save(self);
        }
        if snap.ended_nonce != self.last_ended_nonce {
            self.last_ended_nonce = snap.ended_nonce;
            self.play_next(true);
        }

        // Paint full-window dynamic OKLCH ambient glow + flowing harmonic ribbons
        let screen_rect = ctx.screen_rect();
        self.ambient.paint(
            ctx,
            screen_rect,
            dt,
            self.view == AppView::Wave,
            now,
            snap.is_playing,
            pal.bg_base,
            pal.is_light,
        );

        // One-time gentle working-set trim after startup only (never on pause, so audio stays hot in RAM!)
        if self.last_trimmed_at == 0.0 && now > 6.0 {
            trim_process_memory();
            self.last_trimmed_at = now;
        }
        self.last_playing_state = snap.is_playing;

        let presence = self.current_track.as_ref().map(|t| crate::discord_rpc::PresenceState {
            title: t.title.clone(),
            artist: t.artist.clone(),
            position_secs: snap.position_secs,
            duration_secs: snap.duration_secs.max(t.duration_ms as f32 / 1000.0),
            is_playing: snap.is_playing,
            cover_url: t.artwork_url.clone(),
        });
        self.discord_rpc.update(presence, now);

        if snap.is_playing
            || snap.is_loading
            || img_updated
            || self.auth_busy
            || self.ambient.is_transitioning()
            || self.wave_slide.abs() > 0.001
            || self.wave_vel.abs() > 0.001
            || self.view_fade < 0.995
            || any_ui_anim
        {
            let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
            let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
            let ms = if self.wave_slide.abs() > 0.001
                || self.ambient.is_transitioning()
                || self.view_fade < 0.995
                || any_ui_anim
            {
                16
            } else if minimized || !focused {
                500
            } else if snap.is_playing && matches!(self.view, AppView::Lyrics | AppView::Wave) {
                60
            } else if snap.is_playing {
                150
            } else {
                200
            };
            ctx.request_repaint_after(Duration::from_millis(ms));
        }

        self.draw_topbar(ctx, pal, now);
        self.draw_bottom_player(ctx, pal, now);
        self.draw_sidebar(ctx, pal, now);
        self.draw_queue_panel(ctx, pal);

        let vf = ease_out_cubic(self.view_fade);
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::TRANSPARENT).inner_margin(Margin::symmetric(28, 16)))
            .show(ctx, |ui| {
                if vf < 0.995 {
                    ui.set_opacity(vf);
                    ui.add_space((1.0 - vf) * 16.0);
                }
                ScrollArea::vertical().show(ui, |ui| match self.view {
                    AppView::Wave => self.draw_wave(ui, pal, now),
                    AppView::Home => self.draw_home(ui, pal, now),
                    AppView::Feed => self.draw_feed(ui, pal, now),
                    AppView::Playlists => self.draw_playlists(ui, pal, now),
                    AppView::PlaylistDetail(pid) => self.draw_playlist_detail(ui, pal, pid, now),
                    AppView::Search => self.draw_search(ui, pal, now),
                    AppView::Library => self.draw_library(ui, pal, now),
                    AppView::TrackDetail => self.draw_track_detail(ui, pal, now),
                    AppView::Lyrics => self.draw_lyrics(ui, pal, now),
                });
            });

        self.draw_eq_modal(ctx, pal);
        self.draw_settings_modal(ctx, pal, now);
        self.draw_add_to_playlist_modal(ctx, pal, now);

        if let Some((msg, until)) = self.toast.clone() {
            if now < until {
                let remaining = (until - now) as f32;
                let fade = (remaining * 3.0).clamp(0.0, 1.0);
                let slide = (1.0 - fade) * 14.0;
                egui::Area::new(egui::Id::new("sc_toast"))
                    .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -96.0 + slide))
                    .show(ctx, |ui| {
                        Frame::NONE
                            .fill(pal.glass_bg.linear_multiply(fade))
                            .stroke(Stroke::new(1.0_f32, pal.accent.linear_multiply(fade)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(14, 8))
                            .show(ui, |ui| {
                                ui.label(RichText::new(msg).size(12.5).color(pal.text.linear_multiply(fade)));
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(40));
            } else {
                self.toast = None;
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let snap = self.audio.snapshot();
        self.data.last_track = self.current_track.clone();
        self.data.last_position_secs = if self.current_track.as_ref().map(|t| t.id) == snap.track_id {
            snap.position_secs
        } else {
            self.pending_restore_seek.unwrap_or(self.data.last_position_secs)
        };
        RustCloudApp::save(self);
    }
}
