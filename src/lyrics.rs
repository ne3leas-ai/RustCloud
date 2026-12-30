use anyhow::Result;
use regex::Regex;
use reqwest::Client;
use serde::Deserialize;

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub time_secs: Option<f32>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct LyricsData {
    pub track_id: u64,
    pub lines: Vec<LyricLine>,
    pub synced: bool,
    pub source: String,
}

#[derive(Deserialize)]
struct LrcEntry {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

#[derive(Deserialize)]
struct LyricsPlusResponse {
    #[serde(default)]
    lyrics: Vec<LyricsPlusLine>,
}

#[derive(Deserialize)]
struct LyricsPlusLine {
    #[serde(default)]
    time: Option<f64>,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct LyricsOvhResponse {
    lyrics: Option<String>,
}

/// Multi-source smart lyrics lookup tailored for messy SoundCloud uploads:
/// 1. Splits `"Artist - Title"` inside SoundCloud titles & strips `(prod. ...)`, `[HQ]`, `(slowed)`, etc.
/// 2. Queries Lyrics+ (`lyricsplus.binimum.org`), LRCLib (`lrclib.net`), and Lyrics.ovh (`api.lyrics.ovh`).
pub async fn fetch_lyrics(
    http: &Client,
    track_id: u64,
    raw_title: &str,
    raw_artist: &str,
) -> Result<LyricsData> {
    let (smart_artist, smart_title) = extract_artist_title(raw_title, raw_artist);

    // 1. Try Lyrics+ (great Russian + international synced coverage!)
    if let Some(lp) = try_lyricsplus(http, track_id, &smart_title, &smart_artist).await {
        return Ok(lp);
    }

    // 2. Try LRCLib exact/search with smart artist + title
    if let Some(lrc) = try_lrclib_pair(http, track_id, &smart_title, &smart_artist).await {
        return Ok(lrc);
    }

    // 3. Try LRCLib combined free-text search (title only — handles reupload channels like `@user`)
    if let Some(lrc) = try_lrclib_query(http, track_id, &smart_title).await {
        return Ok(lrc);
    }

    // 4. Try LRCLib with "artist title" combined query
    if !smart_artist.is_empty() {
        let combined = format!("{smart_artist} {smart_title}");
        if let Some(lrc) = try_lrclib_query(http, track_id, &combined).await {
            return Ok(lrc);
        }
    }

    // 5. Fallback: api.lyrics.ovh (plain lyrics)
    if !smart_artist.is_empty() {
        if let Some(ovh) = try_lyrics_ovh(http, track_id, &smart_title, &smart_artist).await {
            return Ok(ovh);
        }
    }

    // 6. Fallback: strip ALL parenthetical/bracketed substrings (handles "(DONT DO XANAX)", "(FULL!)", etc.)
    let no_brackets = strip_all_brackets(&smart_title);
    if !no_brackets.is_empty() && no_brackets != smart_title {
        if !smart_artist.is_empty() {
            if let Some(lp) = try_lyricsplus(http, track_id, &no_brackets, &smart_artist).await {
                return Ok(lp);
            }
            if let Some(lrc) = try_lrclib_pair(http, track_id, &no_brackets, &smart_artist).await {
                return Ok(lrc);
            }
        }
        if let Some(lrc) = try_lrclib_query(http, track_id, &no_brackets).await {
            return Ok(lrc);
        }
    }

    // 7. Final attempt: try original raw title without any brackets or uploader tags
    let stripped_raw = strip_all_brackets(&strip_noise_tags(raw_title));
    if stripped_raw != smart_title && stripped_raw != no_brackets && !stripped_raw.is_empty() {
        if let Some(lrc) = try_lrclib_query(http, track_id, &stripped_raw).await {
            return Ok(lrc);
        }
    }

    Ok(LyricsData {
        track_id,
        lines: Vec::new(),
        synced: false,
        source: String::new(),
    })
}

async fn try_lyricsplus(
    http: &Client,
    track_id: u64,
    title: &str,
    artist: &str,
) -> Option<LyricsData> {
    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let url = format!(
        "https://lyricsplus.binimum.org/v2/lyrics/get?title={}&artist={}",
        urlencoding::encode(title),
        urlencoding::encode(artist),
    );
    let resp = http
        .get(&url)
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let data: LyricsPlusResponse = resp.json().await.ok()?;
    let lines: Vec<LyricLine> = data
        .lyrics
        .into_iter()
        .filter_map(|l| {
            let txt = l.text.trim().to_string();
            if txt.is_empty() {
                None
            } else {
                Some(LyricLine {
                    time_secs: l.time.map(|ms| (ms / 1000.0) as f32),
                    text: txt,
                })
            }
        })
        .collect();
    if lines.is_empty() {
        return None;
    }
    let synced = lines.iter().any(|l| l.time_secs.is_some());
    Some(LyricsData {
        track_id,
        lines,
        synced,
        source: "Lyrics+".to_string(),
    })
}

async fn try_lrclib_pair(
    http: &Client,
    track_id: u64,
    title: &str,
    artist: &str,
) -> Option<LyricsData> {
    if title.is_empty() {
        return None;
    }
    let url = format!(
        "https://lrclib.net/api/search?track_name={}&artist_name={}",
        urlencoding::encode(title),
        urlencoding::encode(artist),
    );
    let entries: Vec<LrcEntry> = http
        .get(&url)
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    pick_best_lrc(track_id, entries)
}

async fn try_lrclib_query(http: &Client, track_id: u64, q: &str) -> Option<LyricsData> {
    if q.trim().len() < 2 {
        return None;
    }
    let url = format!("https://lrclib.net/api/search?q={}", urlencoding::encode(q.trim()));
    let entries: Vec<LrcEntry> = http
        .get(&url)
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    pick_best_lrc(track_id, entries)
}

async fn try_lyrics_ovh(
    http: &Client,
    track_id: u64,
    title: &str,
    artist: &str,
) -> Option<LyricsData> {
    let url = format!(
        "https://api.lyrics.ovh/v1/{}/{}",
        urlencoding::encode(artist),
        urlencoding::encode(title),
    );
    let resp = http
        .get(&url)
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let data: LyricsOvhResponse = resp.json().await.ok()?;
    let raw = data.lyrics?;
    let lines: Vec<LyricLine> = raw
        .lines()
        .map(|l| LyricLine {
            time_secs: None,
            text: l.trim().to_string(),
        })
        .filter(|l| !l.text.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }
    Some(LyricsData {
        track_id,
        lines,
        synced: false,
        source: "Lyrics.ovh".to_string(),
    })
}

fn pick_best_lrc(track_id: u64, entries: Vec<LrcEntry>) -> Option<LyricsData> {
    if let Some(best) = entries.iter().find(|e| e.synced_lyrics.is_some()) {
        let lines = parse_lrc(best.synced_lyrics.as_deref().unwrap_or(""));
        if !lines.is_empty() {
            return Some(LyricsData {
                track_id,
                lines,
                synced: true,
                source: "LRCLib".to_string(),
            });
        }
    }
    if let Some(best) = entries.iter().find(|e| e.plain_lyrics.is_some()) {
        let lines: Vec<LyricLine> = best
            .plain_lyrics
            .as_deref()
            .unwrap_or("")
            .lines()
            .map(|l| LyricLine {
                time_secs: None,
                text: l.trim().to_string(),
            })
            .filter(|l| !l.text.is_empty())
            .collect();
        if !lines.is_empty() {
            return Some(LyricsData {
                track_id,
                lines,
                synced: false,
                source: "LRCLib".to_string(),
            });
        }
    }
    None
}

/// Smartly extracts `(artist, title)` from SoundCloud's often messy `"Artist - Track (prod. X) [FULL]"`.
fn extract_artist_title(raw_title: &str, raw_artist: &str) -> (String, String) {
    let cleaned = strip_noise_tags(raw_title);
    for sep in [" - ", " — ", " – ", " | "] {
        if let Some((left, right)) = cleaned.split_once(sep) {
            let a = left.trim().trim_matches(|c: char| c == '@' || c == '?');
            let t = right.trim();
            if !a.is_empty() && !t.is_empty() && a.len() <= 48 {
                return (a.to_string(), t.to_string());
            }
        }
    }
    let clean_artist = raw_artist
        .trim()
        .trim_start_matches('@')
        .trim_start_matches("tm:")
        .trim()
        .to_string();
    (clean_artist, cleaned)
}

fn strip_noise_tags(title: &str) -> String {
    let mut s = title.to_string();
    // Remove bracketed/parenthesized tags like (prod. ...), [HQ], (sped up), (FULL), (official audio)
    if let Ok(re) = Regex::new(
        r"(?i)\s*[\(\[]\s*(prod\.?|official|audio|video|lyrics?|full|hq|hd|vhs|slowed|reverb|sped\s*up|speed\s*up|nightcore|feat\.?|ft\.?|remix|bass\s*boosted)[^\)\]]*[\)\]]",
    ) {
        s = re.replace_all(&s, "").to_string();
    }
    // Strip trailing `by Someone` or `#2016`
    if let Ok(re2) = Regex::new(r"(?i)\s+(#\d{4}|by\s+[\w\s]+)$") {
        s = re2.replace(&s, "").to_string();
    }
    // Trim stray leading/trailing punctuation or whitespace
    s.trim()
        .trim_matches(|c: char| matches!(c, '?' | '!' | '*' | '•' | '.'))
        .trim()
        .to_string()
}

fn strip_all_brackets(s: &str) -> String {
    let mut out = s.to_string();
    if let Ok(re) = Regex::new(r"\s*[\(\[][^\)\]]*[\)\]]") {
        out = re.replace_all(&out, "").to_string();
    }
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| matches!(c, '?' | '!' | '*' | '•' | '.' | '-'))
        .trim()
        .to_string()
}

fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('[') {
            if let Some((stamp, text)) = rest.split_once(']') {
                if let Some((m, s)) = stamp.split_once(':') {
                    if let (Ok(mins), Ok(secs)) = (m.parse::<f32>(), s.parse::<f32>()) {
                        let clean = text.trim();
                        if !clean.is_empty() {
                            out.push(LyricLine {
                                time_secs: Some(mins * 60.0 + secs),
                                text: clean.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }
    out
}
