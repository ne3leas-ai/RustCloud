pub mod auth;

use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, USER_AGENT};
use reqwest::Client;
use serde::Deserialize;

use crate::models::{
    Artist, AudioQuality, Track, Transcoding, TranscodingFormat, UserPlaylist, UserProfile,
};

const SC_API_V2: &str = "https://api-v2.soundcloud.com";
const SC_WEB: &str = "https://soundcloud.com";
const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone)]
pub struct SoundCloudClient {
    http: Client,
    client_id: Arc<RwLock<Option<String>>>,
    oauth_token: Arc<RwLock<String>>,
}

impl SoundCloudClient {
    pub fn new(initial_client_id: Option<String>, oauth_token: String) -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
        let http = Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(20))
            .build()
            .context("Failed to build HTTP client")?;

        Ok(Self {
            http,
            client_id: Arc::new(RwLock::new(initial_client_id.filter(|s| !s.is_empty()))),
            oauth_token: Arc::new(RwLock::new(oauth_token)),
        })
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    #[allow(dead_code)]
    pub fn set_credentials(&self, manual_client_id: Option<String>, oauth_token: String) {
        if let Some(cid) = manual_client_id.filter(|s| !s.trim().is_empty()) {
            *self.client_id.write().unwrap() = Some(cid.trim().to_string());
        }
        *self.oauth_token.write().unwrap() = oauth_token.trim().to_string();
    }

    pub fn set_oauth_token(&self, token: String) {
        *self.oauth_token.write().unwrap() = token.trim().to_string();
    }

    pub fn current_client_id(&self) -> Option<String> {
        self.client_id.read().unwrap().clone()
    }

    pub fn has_oauth(&self) -> bool {
        !self.oauth_token.read().unwrap().trim().is_empty()
    }

    fn auth_header_value(&self) -> Option<String> {
        let token = self.oauth_token.read().unwrap().clone();
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.starts_with("OAuth ") || trimmed.starts_with("Bearer ") {
            Some(trimmed.to_string())
        } else {
            Some(format!("OAuth {trimmed}"))
        }
    }

    pub async fn ensure_client_id(&self) -> Result<String> {
        if let Some(cid) = self.current_client_id() {
            return Ok(cid);
        }
        self.refresh_client_id().await
    }

    pub async fn refresh_client_id(&self) -> Result<String> {
        let html = self
            .http
            .get(SC_WEB)
            .send()
            .await
            .context("Не удалось открыть soundcloud.com для получения client_id")?
            .text()
            .await?;

        let script_re = Regex::new(r#"https://a-v2\.sndcdn\.com/assets/[A-Za-z0-9\-_.]+\.js"#)?;
        let cid_re = Regex::new(r#"client_id\s*[:=]\s*["']([a-zA-Z0-9]{32})["']"#)?;

        let mut scripts: Vec<String> = script_re
            .find_iter(&html)
            .map(|m| m.as_str().to_string())
            .collect();
        scripts.reverse();

        for script_url in scripts.into_iter().take(12) {
            if let Ok(resp) = self.http.get(&script_url).send().await {
                if let Ok(js) = resp.text().await {
                    if let Some(caps) = cid_re.captures(&js) {
                        let cid = caps[1].to_string();
                        log::info!("Extracted SoundCloud client_id: {}...", &cid[..6]);
                        *self.client_id.write().unwrap() = Some(cid.clone());
                        return Ok(cid);
                    }
                }
            }
        }

        Err(anyhow!(
            "Не удалось автоматически найти client_id SoundCloud. Укажи его вручную в Настройках."
        ))
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T> {
        let cid = self.ensure_client_id().await?;
        let sep = if url.contains('?') { '&' } else { '?' };
        let full_url = format!("{url}{sep}client_id={cid}");

        let mut req = self.http.get(&full_url);
        if let Some(val) = self.auth_header_value() {
            req = req.header(AUTHORIZATION, val);
        }

        let resp = req.send().await?;
        if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
            let new_cid = self.refresh_client_id().await?;
            let retry_url = format!("{url}{sep}client_id={new_cid}");
            let mut retry_req = self.http.get(&retry_url);
            if let Some(val) = self.auth_header_value() {
                retry_req = retry_req.header(AUTHORIZATION, val);
            }
            let retry_resp = retry_req.send().await?;
            if !retry_resp.status().is_success() {
                return Err(anyhow!("SoundCloud API HTTP {}", retry_resp.status()));
            }
            return Ok(retry_resp.json::<T>().await?);
        }

        if !resp.status().is_success() {
            return Err(anyhow!("SoundCloud API HTTP {}", resp.status()));
        }
        Ok(resp.json::<T>().await?)
    }

    /// Verifies the user's OAuth token against `api-v2.soundcloud.com/me`.
    pub async fn fetch_me(&self) -> Result<UserProfile> {
        if !self.has_oauth() {
            return Err(anyhow!("Не указан OAuth-токен"));
        }
        let raw: RawMe = self.get_json(&format!("{SC_API_V2}/me")).await?;
        Ok(UserProfile {
            id: raw.id,
            username: raw.username,
            permalink_url: raw.permalink_url.unwrap_or_default(),
            avatar_url: raw.avatar_url,
            followers_count: raw.followers_count.unwrap_or(0),
            followings_count: raw.followings_count.unwrap_or(0),
            likes_count: raw.likes_count.unwrap_or(0),
        })
    }

    pub async fn fetch_user_likes(&self, user_id: u64, limit: usize) -> Result<Vec<Track>> {
        let url = format!("{SC_API_V2}/users/{user_id}/likes?limit={limit}&offset=0");
        let res: LikesResponse = self.get_json(&url).await?;
        let mut tracks: Vec<Track> = res
            .collection
            .into_iter()
            .filter_map(|item| item.track.map(raw_to_track))
            .collect();
        for t in &mut tracks {
            t.ensure_waveform_fallback();
        }
        Ok(tracks)
    }

    pub async fn fetch_play_history(&self, limit: usize) -> Result<Vec<Track>> {
        if !self.has_oauth() {
            return Ok(Vec::new());
        }
        let url = format!("{SC_API_V2}/me/play-history/tracks?limit={limit}");
        let res: PlayHistoryResponse = self.get_json(&url).await?;
        let mut tracks: Vec<Track> = res
            .collection
            .into_iter()
            .filter_map(|item| item.track.map(raw_to_track))
            .collect();
        for t in &mut tracks {
            t.ensure_waveform_fallback();
        }
        Ok(tracks)
    }

    /// Fetches all of the user's own and liked SoundCloud playlists via `/me/library/all`.
    /// Marks a playlist as editable (`is_liked = false`) whenever `owner_id == my_user_id`,
    /// even if the user also liked their own playlist!
    pub async fn fetch_library_playlists(
        &self,
        limit: usize,
        my_user_id: Option<u64>,
    ) -> Result<Vec<UserPlaylist>> {
        if !self.has_oauth() {
            return Ok(Vec::new());
        }
        let url = format!("{SC_API_V2}/me/library/all?limit={limit}&offset=0");
        let res: LibraryAllResponse = self.get_json(&url).await?;
        let mut out = Vec::new();
        for item in res.collection {
            let raw_liked = item.kind == "playlist-like";
            if item.kind != "playlist" && !raw_liked {
                continue;
            }
            let Some(pl) = item.playlist else { continue };
            if out.iter().any(|x: &UserPlaylist| x.id == pl.id) {
                continue;
            }
            let owner_id = pl.user.as_ref().map(|u| u.id);
            let is_mine = !raw_liked || (my_user_id.is_some() && owner_id == my_user_id);
            let artwork_url = pl.artwork_url.or_else(|| {
                pl.tracks
                    .as_ref()
                    .and_then(|ts| ts.iter().find_map(|t| t.artwork_url.clone()))
            });
            let tracks: Vec<Track> = pl
                .tracks
                .unwrap_or_default()
                .into_iter()
                .filter_map(|t| t.title.clone().map(|_| raw_to_track(t)))
                .collect();
            out.push(UserPlaylist {
                id: pl.id,
                name: pl.title,
                description: pl.description.unwrap_or_default(),
                creator: pl.user.map(|u| u.username).unwrap_or_default(),
                artwork_url,
                track_count: pl.track_count.unwrap_or(tracks.len()),
                is_cloud: true,
                is_liked: !is_mine,
                local_added_ids: Vec::new(),
                local_removed_ids: Vec::new(),
                tracks,
            });
        }
        Ok(out)
    }

    /// Loads full track metadata for a SoundCloud playlist while preserving the exact
    /// order of addition from SoundCloud (resolving ID-only stubs via `/tracks?ids=...`).
    pub async fn fetch_playlist_tracks(&self, playlist_id: u64) -> Result<Vec<Track>> {
        let url = format!("{SC_API_V2}/playlists/{playlist_id}");
        let raw: RawPlaylistFull = self.get_json(&url).await?;
        let raw_tracks = raw.tracks.unwrap_or_default();
        let order_ids: Vec<u64> = raw_tracks.iter().map(|t| t.id).collect();
        let mut by_id = std::collections::HashMap::<u64, Track>::with_capacity(order_ids.len());
        let mut missing_ids: Vec<u64> = Vec::new();

        for rt in raw_tracks {
            if rt.title.is_some() && rt.media.is_some() {
                let mut t = raw_to_track(rt);
                t.ensure_waveform_fallback();
                by_id.insert(t.id, t);
            } else {
                missing_ids.push(rt.id);
            }
        }

        for chunk in missing_ids.chunks(40) {
            let ids = chunk
                .iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let batch_url = format!("{SC_API_V2}/tracks?ids={ids}");
            if let Ok(extra) = self.get_json::<Vec<RawTrack>>(&batch_url).await {
                for rt in extra {
                    if rt.title.is_some() {
                        let mut t = raw_to_track(rt);
                        t.ensure_waveform_fallback();
                        by_id.insert(t.id, t);
                    }
                }
            }
        }

        let ordered: Vec<Track> = order_ids
            .into_iter()
            .filter_map(|id| by_id.remove(&id))
            .collect();
        Ok(ordered)
    }

    /// Creates a new playlist on the signed-in user's SoundCloud account.
    pub async fn create_cloud_playlist(&self, title: &str) -> Result<UserPlaylist> {
        let auth = self
            .auth_header_value()
            .ok_or_else(|| anyhow!("Нужно войти в аккаунт SoundCloud"))?;
        let cid = self.ensure_client_id().await?;
        let url = format!("{SC_API_V2}/playlists?client_id={cid}");
        let body = serde_json::json!({
            "playlist": {
                "title": title,
                "sharing": "private",
                "tracks": []
            }
        });
        let raw: RawPlaylistFull = self
            .http
            .post(&url)
            .header(AUTHORIZATION, auth)
            .json(&body)
            .send()
            .await?
            .error_for_status()
            .context("SoundCloud отклонил создание плейлиста")?
            .json()
            .await?;
        Ok(UserPlaylist {
            id: raw.id,
            name: raw.title,
            description: String::new(),
            creator: "Мой плейлист".to_string(),
            artwork_url: None,
            track_count: 0,
            is_cloud: true,
            is_liked: false,
            local_added_ids: Vec::new(),
            local_removed_ids: Vec::new(),
            tracks: Vec::new(),
        })
    }

    /// Appends a track to one of the signed-in user's own SoundCloud playlists (`PUT /playlists/{id}`).
    pub async fn add_track_to_cloud_playlist(&self, playlist_id: u64, track_id: u64) -> Result<()> {
        let auth = self
            .auth_header_value()
            .ok_or_else(|| anyhow!("Нужно войти в аккаунт SoundCloud"))?;
        let cid = self.ensure_client_id().await?;
        let get_url = format!("{SC_API_V2}/playlists/{playlist_id}");
        let raw: RawPlaylistFull = self.get_json(&get_url).await?;
        let mut ids: Vec<u64> = raw
            .tracks
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.id)
            .collect();
        if ids.contains(&track_id) {
            return Ok(());
        }
        ids.push(track_id);
        let put_url = format!("{SC_API_V2}/playlists/{playlist_id}?client_id={cid}");
        let body = serde_json::json!({
            "playlist": {
                "tracks": ids
            }
        });
        let resp = self
            .http
            .put(&put_url)
            .header(AUTHORIZATION, auth)
            .json(&body)
            .send()
            .await?;
        if !resp.status().is_success() {
            if resp.status().as_u16() == 403 && resp.headers().contains_key("x-datadome") {
                return Err(anyhow!(
                    "SoundCloud закрыл правку плейлистов антиботом (DataDome)"
                ));
            }
            return Err(anyhow!(
                "SoundCloud отклонил добавление трека (HTTP {})",
                resp.status()
            ));
        }
        Ok(())
    }

    /// Renames one of the signed-in user's own SoundCloud playlists (`PUT /playlists/{id}`).
    pub async fn rename_cloud_playlist(&self, playlist_id: u64, new_title: &str) -> Result<()> {
        let auth = self
            .auth_header_value()
            .ok_or_else(|| anyhow!("Нужно войти в аккаунт SoundCloud"))?;
        let cid = self.ensure_client_id().await?;
        let put_url = format!("{SC_API_V2}/playlists/{playlist_id}?client_id={cid}");
        let body = serde_json::json!({
            "playlist": {
                "title": new_title
            }
        });
        let resp = self
            .http
            .put(&put_url)
            .header(AUTHORIZATION, auth)
            .json(&body)
            .send()
            .await?;
        if !resp.status().is_success() {
            if resp.status().as_u16() == 403 && resp.headers().contains_key("x-datadome") {
                return Err(anyhow!(
                    "SoundCloud закрыл правку плейлистов антиботом (DataDome)"
                ));
            }
            return Err(anyhow!(
                "SoundCloud отклонил переименование (HTTP {})",
                resp.status()
            ));
        }
        Ok(())
    }

    pub async fn set_track_like(&self, user_id: u64, track_id: u64, liked: bool) -> Result<()> {
        let Some(auth) = self.auth_header_value() else {
            return Ok(());
        };
        let cid = self.ensure_client_id().await?;
        let url = format!("{SC_API_V2}/users/{user_id}/track_likes/{track_id}?client_id={cid}");
        let req = if liked {
            self.http.put(&url)
        } else {
            self.http.delete(&url)
        };
        req.header(AUTHORIZATION, auth).send().await?.error_for_status()?;
        Ok(())
    }

    pub async fn set_follow_artist(&self, artist_id: u64, follow: bool) -> Result<()> {
        let Some(auth) = self.auth_header_value() else {
            return Ok(());
        };
        let cid = self.ensure_client_id().await?;
        let url = format!("{SC_API_V2}/me/followings/{artist_id}?client_id={cid}");
        let req = if follow {
            self.http.put(&url)
        } else {
            self.http.delete(&url)
        };
        req.header(AUTHORIZATION, auth).send().await?.error_for_status()?;
        Ok(())
    }

    /// Fetches curated discovery tracks from SoundCloud's `/mixed-selections` endpoint
    /// (with fallback to `/search/tracks`).
    pub async fn fetch_discover_mixed(&self, limit: usize) -> Result<Vec<Track>> {
        if let Ok(res) = self
            .get_json::<MixedSelectionsResponse>(&format!("{SC_API_V2}/mixed-selections?variant_set=v1"))
            .await
        {
            let mut out = Vec::new();
            for section in res.collection {
                for item in section.items.collection {
                    if let Some(tracks) = item.tracks {
                        for rt in tracks {
                            let mut t = raw_to_track(rt);
                            t.ensure_waveform_fallback();
                            if !out.iter().any(|x: &Track| x.id == t.id) {
                                out.push(t);
                            }
                            if out.len() >= limit {
                                return Ok(out);
                            }
                        }
                    }
                }
            }
            if !out.is_empty() {
                return Ok(out);
            }
        }
        self.fetch_charts("all-music", limit).await
    }

    pub async fn fetch_charts(&self, genre: &str, limit: usize) -> Result<Vec<Track>> {
        let query = match genre {
            "all-music" => "official audio 2025",
            "hiphoprap" => "hip hop rap type beat",
            "electronic" => "electronic house mix",
            "trap" => "trap phonk beat",
            "pop" => "pop remix",
            "rock" => "indie rock",
            "house" => "deep house set",
            "drumnbass" => "drum and bass dnb",
            "ambient" => "ambient chill lofi",
            "rbsoul" => "r&b soul",
            other => other,
        };
        let fetch_limit = (limit * 2).clamp(24, 50);
        let q = urlencoding::encode(query);
        let url = format!("{SC_API_V2}/search/tracks?q={q}&limit={fetch_limit}&offset=0");
        let res: TrackCollectionResponse = self.get_json(&url).await?;
        let mut tracks: Vec<Track> = res.collection.into_iter().map(raw_to_track).collect();
        tracks.sort_by(|a, b| {
            a.is_snipped
                .cmp(&b.is_snipped)
                .then_with(|| b.playback_count.cmp(&a.playback_count))
        });
        tracks.truncate(limit);
        for t in &mut tracks {
            t.ensure_waveform_fallback();
        }
        Ok(tracks)
    }

    pub async fn fetch_suggested_artists(&self, query: &str, limit: usize) -> Result<Vec<Artist>> {
        let artists = self.search_users(query, limit).await?;
        Ok(artists)
    }

    pub async fn search_tracks(&self, query: &str, limit: usize) -> Result<Vec<Track>> {
        let q = urlencoding::encode(query.trim());
        let url = format!("{SC_API_V2}/search/tracks?q={q}&limit={limit}&offset=0");
        let res: TrackCollectionResponse = self.get_json(&url).await?;
        let mut tracks: Vec<Track> = res.collection.into_iter().map(raw_to_track).collect();
        for t in &mut tracks {
            t.ensure_waveform_fallback();
        }
        Ok(tracks)
    }

    pub async fn search_users(&self, query: &str, limit: usize) -> Result<Vec<Artist>> {
        let q = urlencoding::encode(query.trim());
        let url = format!("{SC_API_V2}/search/users?q={q}&limit={limit}&offset=0");
        let res: UserCollectionResponse = self.get_json(&url).await?;
        Ok(res
            .collection
            .into_iter()
            .map(|u| Artist {
                id: u.id,
                username: u.username,
                permalink_url: u.permalink_url.unwrap_or_default(),
                avatar_url: u.avatar_url,
                followers_count: u.followers_count.unwrap_or(0),
                track_count: u.track_count.unwrap_or(0),
                verified: u.verified.unwrap_or(false),
            })
            .collect())
    }

    pub async fn fetch_feed(&self, limit: usize) -> Result<Vec<Track>> {
        if self.has_oauth() {
            let url = format!("{SC_API_V2}/stream?limit={limit}&offset=0");
            if let Ok(res) = self.get_json::<StreamResponse>(&url).await {
                let mut tracks: Vec<Track> = res
                    .collection
                    .into_iter()
                    .filter_map(|item| item.track.map(raw_to_track))
                    .collect();
                for t in &mut tracks {
                    t.ensure_waveform_fallback();
                }
                if !tracks.is_empty() {
                    return Ok(tracks);
                }
            }
        }
        self.fetch_charts("all-music", limit).await
    }

    pub async fn fetch_waveform(&self, waveform_url: &str, bars: usize) -> Result<Vec<f32>> {
        let json_url = waveform_url.replace(".png", ".json");
        let raw: WaveformJson = self.http.get(&json_url).send().await?.json().await?;
        if raw.samples.is_empty() {
            return Err(anyhow!("Empty waveform samples"));
        }
        let max_val = raw.samples.iter().copied().fold(1.0_f32, f32::max);
        let chunk = (raw.samples.len() as f32 / bars as f32).max(1.0);
        let mut out = Vec::with_capacity(bars);
        for i in 0..bars {
            let start = (i as f32 * chunk) as usize;
            let end = (((i + 1) as f32 * chunk) as usize).min(raw.samples.len());
            if start >= end {
                continue;
            }
            let sum: f32 = raw.samples[start..end].iter().sum();
            let avg = sum / ((end - start) as f32 * max_val);
            out.push(avg.clamp(0.06, 1.0));
        }
        Ok(out)
    }

    pub async fn resolve_stream_url(
        &self,
        track: &Track,
        quality: AudioQuality,
    ) -> Result<(String, bool)> {
        let chosen = pick_transcoding(&track.transcodings, quality)
            .ok_or_else(|| anyhow!("Для этого трека не найдено доступных аудиопотоков"))?;

        let cid = self.ensure_client_id().await?;
        let sep = if chosen.url.contains('?') { '&' } else { '?' };
        let mut url = format!("{}{sep}client_id={cid}", chosen.url);
        if let Some(auth) = &track.track_authorization {
            url.push_str(&format!("&track_authorization={}", urlencoding::encode(auth)));
        }

        let mut req = self.http.get(&url);
        if let Some(val) = self.auth_header_value() {
            req = req.header(AUTHORIZATION, val);
        }

        let resp: StreamUrlResponse = req
            .send()
            .await
            .context("Ошибка запроса URL аудиопотока")?
            .error_for_status()
            .context("SoundCloud отклонил запрос потока")?
            .json()
            .await?;

        let is_hls = chosen.format.protocol == "hls" || resp.url.contains(".m3u8");
        Ok((resp.url, is_hls))
    }

    pub async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let bytes = self
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        Ok(bytes.to_vec())
    }

    pub async fn refresh_track(&self, track_id: u64) -> Result<Track> {
        let url = format!("{SC_API_V2}/tracks/{track_id}");
        let raw: RawTrack = self.get_json(&url).await?;
        let mut t = raw_to_track(raw);
        t.ensure_waveform_fallback();
        Ok(t)
    }

    pub async fn fetch_related_tracks(&self, track_id: u64, limit: usize) -> Result<Vec<Track>> {
        let url = format!("{SC_API_V2}/tracks/{track_id}/related?limit={limit}");
        match self.get_json::<TrackCollectionResponse>(&url).await {
            Ok(page) => {
                let mut tracks: Vec<Track> = page
                    .collection
                    .into_iter()
                    .filter(|t| t.title.is_some())
                    .map(|t| {
                        let mut tr = raw_to_track(t);
                        tr.ensure_waveform_fallback();
                        tr
                    })
                    .collect();
                tracks.truncate(limit);
                Ok(tracks)
            }
            Err(e) => {
                log::warn!("fetch_related_tracks({track_id}) failed: {e}");
                Err(e)
            }
        }
    }
}

fn pick_transcoding(transcodings: &[Transcoding], quality: AudioQuality) -> Option<&Transcoding> {
    if transcodings.is_empty() {
        return None;
    }

    let score = |t: &Transcoding| -> i32 {
        let preset = t.preset.as_deref().unwrap_or("");
        let mime = t.format.mime_type.as_str();
        let proto = t.format.protocol.as_str();

        if proto.contains("encrypted") || mime.contains("encrypted") {
            return -1000;
        }
        let base = match quality {
            AudioQuality::Auto => {
                if proto == "progressive" && mime.contains("mpeg") {
                    120
                } else if preset.contains("aac_160") {
                    115
                } else if mime.contains("mp4") || mime.contains("aac") {
                    105
                } else if proto == "hls" && mime.contains("mpeg") {
                    100
                } else if preset.contains("aac_96") {
                    90
                } else if mime.contains("ogg") {
                    60
                } else {
                    10
                }
            }
            AudioQuality::HighAac160 => {
                if preset.contains("aac_160") {
                    130
                } else if mime.contains("mp4") || mime.contains("aac") {
                    110
                } else if proto == "progressive" && mime.contains("mpeg") {
                    95
                } else {
                    40
                }
            }
            AudioQuality::LowAac96 => {
                if preset.contains("aac_96") {
                    130
                } else if mime.contains("mp4") || mime.contains("aac") {
                    95
                } else if mime.contains("mpeg") {
                    85
                } else {
                    30
                }
            }
            AudioQuality::ProgressiveMp3 => {
                if proto == "progressive" && mime.contains("mpeg") {
                    140
                } else if mime.contains("mpeg") {
                    115
                } else if preset.contains("aac_160") {
                    90
                } else {
                    40
                }
            }
        };

        if t.snipped {
            base - 5
        } else {
            base
        }
    };

    transcodings
        .iter()
        .filter(|t| score(t) > -500)
        .max_by_key(|t| score(t))
}

#[derive(Deserialize)]
struct RawMe {
    id: u64,
    username: String,
    permalink_url: Option<String>,
    avatar_url: Option<String>,
    followers_count: Option<u64>,
    followings_count: Option<u64>,
    likes_count: Option<u64>,
}

#[derive(Deserialize)]
struct LikesResponse {
    collection: Vec<LikeItem>,
}

#[derive(Deserialize)]
struct LikeItem {
    track: Option<RawTrack>,
}

#[derive(Deserialize)]
struct PlayHistoryResponse {
    collection: Vec<PlayHistoryItem>,
}

#[derive(Deserialize)]
struct PlayHistoryItem {
    track: Option<RawTrack>,
}

#[derive(Deserialize)]
struct LibraryAllResponse {
    collection: Vec<LibraryAllItem>,
}

#[derive(Deserialize)]
struct LibraryAllItem {
    #[serde(rename = "type")]
    kind: String,
    playlist: Option<RawPlaylistFull>,
}

#[derive(Deserialize)]
struct RawPlaylistFull {
    id: u64,
    title: String,
    description: Option<String>,
    artwork_url: Option<String>,
    track_count: Option<usize>,
    user: Option<RawUser>,
    tracks: Option<Vec<RawTrack>>,
}

#[derive(Deserialize)]
struct MixedSelectionsResponse {
    collection: Vec<MixedSection>,
}

#[derive(Deserialize)]
struct MixedSection {
    items: MixedItems,
}

#[derive(Deserialize)]
struct MixedItems {
    collection: Vec<MixedPlaylist>,
}

#[derive(Deserialize)]
struct MixedPlaylist {
    tracks: Option<Vec<RawTrack>>,
}

#[derive(Deserialize)]
struct TrackCollectionResponse {
    collection: Vec<RawTrack>,
}

#[derive(Deserialize)]
struct UserCollectionResponse {
    collection: Vec<RawUser>,
}

#[derive(Deserialize)]
struct StreamResponse {
    collection: Vec<StreamItem>,
}

#[derive(Deserialize)]
struct StreamItem {
    track: Option<RawTrack>,
}

#[derive(Deserialize)]
struct StreamUrlResponse {
    url: String,
}

#[derive(Deserialize)]
struct WaveformJson {
    samples: Vec<f32>,
}

#[derive(Deserialize)]
struct RawUser {
    id: u64,
    username: String,
    permalink_url: Option<String>,
    avatar_url: Option<String>,
    followers_count: Option<u64>,
    track_count: Option<u64>,
    verified: Option<bool>,
}

#[derive(Deserialize)]
struct RawMedia {
    #[serde(default)]
    transcodings: Vec<RawTranscoding>,
}

#[derive(Deserialize)]
struct RawTranscoding {
    url: String,
    preset: Option<String>,
    duration: Option<u64>,
    snipped: Option<bool>,
    format: RawFormat,
}

#[derive(Deserialize)]
struct RawFormat {
    protocol: String,
    mime_type: String,
}

#[derive(Deserialize)]
struct RawTrack {
    id: u64,
    title: Option<String>,
    permalink_url: Option<String>,
    artwork_url: Option<String>,
    duration: Option<u64>,
    genre: Option<String>,
    playback_count: Option<u64>,
    likes_count: Option<u64>,
    reposts_count: Option<u64>,
    comment_count: Option<u64>,
    created_at: Option<String>,
    waveform_url: Option<String>,
    track_authorization: Option<String>,
    user: Option<RawUser>,
    media: Option<RawMedia>,
}

fn raw_to_track(r: RawTrack) -> Track {
    let transcodings: Vec<Transcoding> = r
        .media
        .map(|m| {
            m.transcodings
                .into_iter()
                .map(|t| Transcoding {
                    url: t.url,
                    preset: t.preset,
                    duration: t.duration,
                    snipped: t.snipped.unwrap_or(false),
                    format: TranscodingFormat {
                        protocol: t.format.protocol,
                        mime_type: t.format.mime_type,
                    },
                })
                .collect()
        })
        .unwrap_or_default();

    let is_snipped = !transcodings.is_empty() && transcodings.iter().all(|t| t.snipped);
    let user = r.user;

    Track {
        id: r.id,
        title: r.title.unwrap_or_else(|| "Untitled".to_string()),
        artist: user
            .as_ref()
            .map(|u| u.username.clone())
            .unwrap_or_else(|| "Unknown Artist".to_string()),
        artist_id: user.as_ref().map(|u| u.id).unwrap_or(0),
        artist_avatar: user.and_then(|u| u.avatar_url),
        artwork_url: r.artwork_url,
        permalink_url: r.permalink_url.unwrap_or_default(),
        duration_ms: r.duration.unwrap_or(0),
        genre: r.genre.unwrap_or_default(),
        playback_count: r.playback_count.unwrap_or(0),
        likes_count: r.likes_count.unwrap_or(0),
        reposts_count: r.reposts_count.unwrap_or(0),
        comment_count: r.comment_count.unwrap_or(0),
        created_at: r.created_at.unwrap_or_default(),
        waveform_url: r.waveform_url,
        track_authorization: r.track_authorization,
        transcodings,
        is_snipped,
        waveform: Vec::new(),
    }
}
