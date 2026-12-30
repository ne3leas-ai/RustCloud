use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: u64,
    pub username: String,
    pub permalink_url: String,
    pub avatar_url: Option<String>,
    pub followers_count: u64,
    pub followings_count: u64,
    pub likes_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artist {
    pub id: u64,
    pub username: String,
    pub permalink_url: String,
    pub avatar_url: Option<String>,
    pub followers_count: u64,
    #[serde(default)]
    pub track_count: u64,
    pub verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscodingFormat {
    pub protocol: String,
    pub mime_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transcoding {
    pub url: String,
    pub preset: Option<String>,
    pub duration: Option<u64>,
    pub snipped: bool,
    pub format: TranscodingFormat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub title: String,
    pub artist: String,
    pub artist_id: u64,
    pub artist_avatar: Option<String>,
    pub artwork_url: Option<String>,
    pub permalink_url: String,
    pub duration_ms: u64,
    pub genre: String,
    pub playback_count: u64,
    pub likes_count: u64,
    #[serde(default)]
    pub reposts_count: u64,
    #[serde(default)]
    pub comment_count: u64,
    pub created_at: String,
    pub waveform_url: Option<String>,
    pub track_authorization: Option<String>,
    pub transcodings: Vec<Transcoding>,
    pub is_snipped: bool,
    #[serde(default)]
    pub waveform: Vec<f32>,
}

impl Track {
    pub fn artwork_sized(&self, size: &str) -> Option<String> {
        let url = self.artwork_url.as_ref().or(self.artist_avatar.as_ref())?;
        Some(
            url.replace("-large.", &format!("-{size}."))
                .replace("-t500x500.", &format!("-{size}."))
                .replace("-t300x300.", &format!("-{size}."))
                .replace("-t120x120.", &format!("-{size}.")),
        )
    }

    pub fn formatted_duration(&self) -> String {
        format_ms(self.duration_ms)
    }

    pub fn formatted_plays(&self) -> String {
        format_count(self.playback_count)
    }

    pub fn formatted_likes(&self) -> String {
        format_count(self.likes_count)
    }

    pub fn ensure_waveform_fallback(&mut self) {
        if !self.waveform.is_empty() {
            return;
        }
        let bars = 120usize;
        let mut out = Vec::with_capacity(bars);
        let mut state = self
            .id
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        for i in 0..bars {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let noise = ((state >> 33) as f32) / (u32::MAX as f32 / 2.0);
            let t = i as f32 / bars as f32;
            let env = (t * 4.5).min(1.0) * ((1.0 - t) * 5.0).min(1.0);
            let groove = 0.55 + 0.3 * (t * 14.0).sin().abs() + 0.15 * (t * 37.0).cos().abs();
            let amp = (0.22 + 0.78 * noise) * env * groove;
            out.push(amp.clamp(0.08, 1.0));
        }
        self.waveform = out;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPlaylist {
    pub id: u64,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub creator: String,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub track_count: usize,
    #[serde(default)]
    pub is_cloud: bool,
    #[serde(default)]
    pub is_liked: bool,
    #[serde(default)]
    pub local_added_ids: Vec<u64>,
    #[serde(default)]
    pub local_removed_ids: Vec<u64>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AudioQuality {
    #[default]
    Auto,
    HighAac160,
    LowAac96,
    ProgressiveMp3,
}

impl AudioQuality {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            AudioQuality::Auto => "Авто (лучшее доступное)",
            AudioQuality::HighAac160 => "Высокое (AAC 160 kbps HLS)",
            AudioQuality::LowAac96 => "Экономия трафика (AAC 96 kbps HLS)",
            AudioQuality::ProgressiveMp3 => "Progressive MP3 (если доступно)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlaylistSort {
    #[default]
    AddedNewest,
    AddedOldest,
    TitleAsc,
    DurationDesc,
}

impl PlaylistSort {
    pub fn label(self) -> &'static str {
        match self {
            PlaylistSort::AddedNewest => "Новые",
            PlaylistSort::AddedOldest => "Старые",
            PlaylistSort::TitleAsc => "А–Я",
            PlaylistSort::DurationDesc => "Длина",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppView {
    Wave,
    Home,
    Feed,
    Playlists,
    PlaylistDetail(u64),
    Library,
    Search,
    TrackDetail,
    Lyrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryTab {
    Likes,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    Custom,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::Dark => "Тёмная",
            ThemeMode::Light => "Светлая",
            ThemeMode::Custom => "Кастомная",
        }
    }
}

pub fn default_accent() -> [u8; 3] {
    [255, 85, 0]
}

pub fn default_bg_tint() -> [u8; 3] {
    [20, 22, 34]
}

pub fn default_glass_opacity() -> f32 {
    0.72
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub oauth_token: String,
    #[serde(default)]
    pub official_app_client_id: String,
    #[serde(default)]
    pub official_app_client_secret: String,
    pub manual_client_id: String,
    pub cached_client_id: Option<String>,
    pub quality: AudioQuality,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub cache_enabled: bool,
    pub cache_limit_mb: u64,
    #[serde(default)]
    pub playlist_sort: PlaylistSort,
    #[serde(default)]
    pub theme_mode: ThemeMode,
    #[serde(default = "default_accent")]
    pub accent_rgb: [u8; 3],
    #[serde(default = "default_bg_tint")]
    pub bg_tint_rgb: [u8; 3],
    #[serde(default = "default_glass_opacity")]
    pub glass_opacity: f32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            oauth_token: String::new(),
            official_app_client_id: String::new(),
            official_app_client_secret: String::new(),
            manual_client_id: String::new(),
            cached_client_id: None,
            quality: AudioQuality::Auto,
            volume: 0.75,
            muted: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            cache_enabled: true,
            cache_limit_mb: 512,
            playlist_sort: PlaylistSort::AddedNewest,
            theme_mode: ThemeMode::Dark,
            accent_rgb: default_accent(),
            bg_tint_rgb: default_bg_tint(),
            glass_opacity: default_glass_opacity(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedData {
    pub settings: AppSettings,
    #[serde(default)]
    pub profile: Option<UserProfile>,
    #[serde(default)]
    pub followed_ids: Vec<u64>,
    pub likes: Vec<Track>,
    pub playlists: Vec<UserPlaylist>,
    pub history: Vec<Track>,
    pub next_playlist_id: u64,
    #[serde(default)]
    pub last_track: Option<Track>,
    #[serde(default)]
    pub last_position_secs: f32,
}

pub fn format_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub fn format_secs(secs: f32) -> String {
    let s = secs.max(0.0) as u64;
    format_ms(s * 1000)
}

pub fn format_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub fn format_relative_age(created_at: &str) -> String {
    if created_at.len() >= 10 {
        created_at[..10].to_string()
    } else {
        created_at.to_string()
    }
}
