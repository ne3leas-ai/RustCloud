use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use symphonia::core::io::MediaSource;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const HLS_CONCURRENCY: usize = 8;

/// Progressive thread-safe in-memory byte buffer fed by parallel HLS segment downloads.
/// Lets playback start as soon as the init + first segment arrive (~0.25-0.4s) while the
/// remaining segments stream in the background!
pub struct StreamingBuffer {
    inner: Mutex<StreamInner>,
    cvar: Condvar,
}

struct StreamInner {
    data: Vec<u8>,
    finished: bool,
    cancelled: bool,
    error: Option<String>,
}

impl StreamingBuffer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(StreamInner {
                data: Vec::with_capacity(512 * 1024),
                finished: false,
                cancelled: false,
                error: None,
            }),
            cvar: Condvar::new(),
        })
    }

    pub fn push(&self, chunk: &[u8]) {
        let mut g = self.inner.lock().unwrap();
        if !g.cancelled {
            g.data.extend_from_slice(chunk);
            self.cvar.notify_all();
        }
    }

    pub fn finish(&self) {
        let mut g = self.inner.lock().unwrap();
        g.finished = true;
        self.cvar.notify_all();
    }

    pub fn fail(&self, msg: String) {
        let mut g = self.inner.lock().unwrap();
        g.error = Some(msg);
        g.finished = true;
        self.cvar.notify_all();
    }

    pub fn cancel(&self) {
        let mut g = self.inner.lock().unwrap();
        g.cancelled = true;
        self.cvar.notify_all();
    }

    pub fn is_finished(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.finished && !g.cancelled && g.error.is_none()
    }

    pub fn snapshot_full(&self) -> Option<Arc<[u8]>> {
        let g = self.inner.lock().unwrap();
        if g.finished && !g.cancelled && g.error.is_none() && g.data.len() >= 1024 {
            Some(Arc::from(g.data.as_slice()))
        } else {
            None
        }
    }

    pub fn reader(self: &Arc<Self>) -> StreamingReader {
        StreamingReader {
            buf: Arc::clone(self),
            pos: 0,
        }
    }
}

pub struct StreamingReader {
    buf: Arc<StreamingBuffer>,
    pos: u64,
}

impl Read for StreamingReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let mut g = self.buf.inner.lock().unwrap();
        loop {
            if g.cancelled {
                return Ok(0);
            }
            let pos = self.pos as usize;
            if pos < g.data.len() {
                let avail = g.data.len() - pos;
                let n = avail.min(out.len());
                out[..n].copy_from_slice(&g.data[pos..pos + n]);
                self.pos += n as u64;
                return Ok(n);
            }
            if g.finished {
                if let Some(ref e) = g.error {
                    return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, e.clone()));
                }
                return Ok(0);
            }
            g = self.buf.cvar.wait(g).unwrap();
        }
    }
}

impl Seek for StreamingReader {
    fn seek(&mut self, style: SeekFrom) -> std::io::Result<u64> {
        let mut g = self.buf.inner.lock().unwrap();
        let target: i64 = match style {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::Current(d) => self.pos as i64 + d,
            SeekFrom::End(d) => {
                while !g.finished && !g.cancelled {
                    g = self.buf.cvar.wait(g).unwrap();
                }
                g.data.len() as i64 + d
            }
        };
        if target < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "negative seek",
            ));
        }
        let target_u = target as u64;
        // Wait briefly only if seeking past currently downloaded bytes while streaming
        while target_u as usize > g.data.len() && !g.finished && !g.cancelled {
            g = self.buf.cvar.wait(g).unwrap();
        }
        self.pos = target_u.min(g.data.len() as u64);
        Ok(self.pos)
    }
}

impl MediaSource for StreamingReader {
    fn is_seekable(&self) -> bool {
        self.buf.is_finished()
    }

    fn byte_len(&self) -> Option<u64> {
        let g = self.buf.inner.lock().unwrap();
        if g.finished && g.error.is_none() {
            Some(g.data.len() as u64)
        } else {
            None
        }
    }
}

/// Streams an HLS `.m3u8` playlist progressively into a `StreamingBuffer`.
/// Calls `on_ready()` right after `init + first segment` arrive so audio starts in ~0.25-0.4s!
pub async fn stream_hls_progressive(
    http: &Client,
    playlist_url: &str,
    cancel: &Arc<AtomicBool>,
    buffer: &Arc<StreamingBuffer>,
    mut on_ready: impl FnMut(),
    on_progress: impl Fn(f32),
) -> Result<()> {
    let text = http
        .get(playlist_url)
        .send()
        .await
        .context("Failed to fetch HLS playlist")?
        .error_for_status()?
        .text()
        .await?;

    if cancel.load(Ordering::Relaxed) {
        buffer.cancel();
        return Err(anyhow!("Cancelled"));
    }

    if text.contains("#EXT-X-STREAM-INF") {
        if let Some(variant) = pick_best_variant(&text, playlist_url) {
            return Box::pin(stream_hls_progressive(
                http,
                &variant,
                cancel,
                buffer,
                on_ready,
                on_progress,
            ))
            .await;
        }
    }

    let mut init_url: Option<String> = None;
    let mut segment_urls: Vec<String> = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = extract_quoted_attr(rest, "URI") {
                init_url = Some(resolve_url(playlist_url, &uri));
            }
        } else if !line.starts_with('#') {
            segment_urls.push(resolve_url(playlist_url, line));
        }
    }

    if segment_urls.is_empty() {
        let err = "HLS плейлист не содержит аудиосегментов".to_string();
        buffer.fail(err.clone());
        return Err(anyhow!(err));
    }

    let is_fmp4 = init_url.is_some();
    let total = segment_urls.len() + usize::from(is_fmp4);
    let mut done = 0usize;

    // Fetch init + segments in parallel, flushing in strict sequential order into StreamingBuffer
    let sem = Arc::new(Semaphore::new(HLS_CONCURRENCY));
    let mut set: JoinSet<Result<(Option<usize>, Vec<u8>)>> = JoinSet::new();

    if let Some(map_url) = init_url {
        let client = http.clone();
        let cflag = Arc::clone(cancel);
        let psem = Arc::clone(&sem);
        set.spawn(async move {
            let _permit = psem.acquire_owned().await.map_err(|_| anyhow!("Cancelled"))?;
            if cflag.load(Ordering::Relaxed) {
                return Err(anyhow!("Cancelled"));
            }
            let bytes = client
                .get(&map_url)
                .send()
                .await
                .context("Failed to fetch HLS init segment")?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec();
            Ok((None, bytes))
        });
    }

    // Prioritise early segments by spawning them first
    for (idx, seg_url) in segment_urls.into_iter().enumerate() {
        let client = http.clone();
        let cflag = Arc::clone(cancel);
        let psem = Arc::clone(&sem);
        set.spawn(async move {
            let _permit = psem.acquire_owned().await.map_err(|_| anyhow!("Cancelled"))?;
            if cflag.load(Ordering::Relaxed) {
                return Err(anyhow!("Cancelled"));
            }
            let bytes = client
                .get(&seg_url)
                .send()
                .await
                .context("Failed to download HLS segment")?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec();
            Ok((Some(idx), bytes))
        });
    }

    let mut init_pushed = !is_fmp4;
    let mut pending: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    let mut next_idx = 0usize;
    let mut ready_fired = false;

    let flush_ordered = |init_pushed: bool,
                         next_idx: &mut usize,
                         pending: &mut BTreeMap<usize, Vec<u8>>,
                         buffer: &Arc<StreamingBuffer>,
                         ready_fired: &mut bool,
                         on_ready: &mut dyn FnMut()| {
        if !init_pushed {
            return;
        }
        while let Some(seg) = pending.remove(next_idx) {
            if is_fmp4 {
                buffer.push(&seg);
            } else if looks_like_mpeg_ts(&seg) {
                let mut demuxed = Vec::with_capacity(seg.len());
                demux_mpeg_ts_audio(&seg, &mut demuxed);
                if !demuxed.is_empty() {
                    buffer.push(&demuxed);
                }
            } else {
                buffer.push(&seg);
            }
            *next_idx += 1;
            // Fire playback as soon as init + first segment are in memory!
            if !*ready_fired && *next_idx >= 1 {
                *ready_fired = true;
                on_ready();
            }
        }
    };

    while let Some(joined) = set.join_next().await {
        if cancel.load(Ordering::Relaxed) {
            set.abort_all();
            buffer.cancel();
            return Err(anyhow!("Cancelled"));
        }
        let res = match joined {
            Ok(Ok(pair)) => pair,
            Ok(Err(e)) => {
                set.abort_all();
                buffer.fail(e.to_string());
                return Err(e);
            }
            Err(e) => {
                set.abort_all();
                let msg = format!("HLS task failed: {e}");
                buffer.fail(msg.clone());
                return Err(anyhow!(msg));
            }
        };

        match res.0 {
            None => {
                buffer.push(&res.1);
                init_pushed = true;
            }
            Some(i) => {
                pending.insert(i, res.1);
            }
        }

        flush_ordered(
            init_pushed,
            &mut next_idx,
            &mut pending,
            buffer,
            &mut ready_fired,
            &mut on_ready,
        );

        done += 1;
        on_progress(done as f32 / total as f32);
    }

    buffer.finish();
    if !ready_fired {
        on_ready();
    }
    Ok(())
}

/// Downloads an HLS `.m3u8` stream into a single decodable byte buffer using parallel segment
/// fetching (up to 8 concurrent requests) — used for background prefetching of next/prev tracks.
pub async fn download_hls_stream(
    http: &Client,
    playlist_url: &str,
    cancel: &Arc<AtomicBool>,
    on_progress: impl Fn(f32),
) -> Result<Vec<u8>> {
    let text = http
        .get(playlist_url)
        .send()
        .await
        .context("Failed to fetch HLS playlist")?
        .error_for_status()?
        .text()
        .await?;

    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("Cancelled"));
    }

    if text.contains("#EXT-X-STREAM-INF") {
        if let Some(variant) = pick_best_variant(&text, playlist_url) {
            return Box::pin(download_hls_stream(http, &variant, cancel, on_progress)).await;
        }
    }

    let mut init_url: Option<String> = None;
    let mut segment_urls: Vec<String> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = extract_quoted_attr(rest, "URI") {
                init_url = Some(resolve_url(playlist_url, &uri));
            }
        } else if !line.starts_with('#') {
            segment_urls.push(resolve_url(playlist_url, line));
        }
    }

    if segment_urls.is_empty() {
        return Err(anyhow!("HLS плейлист не содержит аудиосегментов"));
    }

    let total = segment_urls.len() + usize::from(init_url.is_some());
    let mut done = 0usize;
    let is_fmp4 = init_url.is_some();

    let sem = Arc::new(Semaphore::new(HLS_CONCURRENCY));
    let mut set: JoinSet<Result<(Option<usize>, Vec<u8>)>> = JoinSet::new();

    if let Some(map_url) = init_url {
        let client = http.clone();
        let cflag = Arc::clone(cancel);
        let permit_sem = Arc::clone(&sem);
        set.spawn(async move {
            let _permit = permit_sem.acquire_owned().await.map_err(|_| anyhow!("Cancelled"))?;
            if cflag.load(Ordering::Relaxed) {
                return Err(anyhow!("Cancelled"));
            }
            let bytes = client
                .get(&map_url)
                .send()
                .await
                .context("Failed to fetch HLS init segment")?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec();
            Ok((None, bytes))
        });
    }

    for (idx, seg_url) in segment_urls.into_iter().enumerate() {
        let client = http.clone();
        let cflag = Arc::clone(cancel);
        let permit_sem = Arc::clone(&sem);
        set.spawn(async move {
            let _permit = permit_sem.acquire_owned().await.map_err(|_| anyhow!("Cancelled"))?;
            if cflag.load(Ordering::Relaxed) {
                return Err(anyhow!("Cancelled"));
            }
            let bytes = client
                .get(&seg_url)
                .send()
                .await
                .context("Failed to download HLS segment")?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec();
            Ok((Some(idx), bytes))
        });
    }

    let mut init_bytes: Option<Vec<u8>> = None;
    let seg_count = total - usize::from(is_fmp4);
    let mut ordered_segments: Vec<Option<Vec<u8>>> = vec![None; seg_count];

    while let Some(joined) = set.join_next().await {
        if cancel.load(Ordering::Relaxed) {
            set.abort_all();
            return Err(anyhow!("Cancelled"));
        }
        let (slot, bytes) = joined.map_err(|e| anyhow!("HLS task failed: {e}"))??;
        match slot {
            None => init_bytes = Some(bytes),
            Some(i) => ordered_segments[i] = Some(bytes),
        }
        done += 1;
        on_progress(done as f32 / total as f32);
    }

    let mut approx_size = init_bytes.as_ref().map(|b| b.len()).unwrap_or(0);
    for seg in ordered_segments.iter().flatten() {
        approx_size += seg.len();
    }
    let mut out = Vec::with_capacity(approx_size);

    if let Some(init) = init_bytes {
        out.extend_from_slice(&init);
    }

    for seg_opt in ordered_segments {
        if let Some(bytes) = seg_opt {
            if is_fmp4 {
                out.extend_from_slice(&bytes);
            } else if looks_like_mpeg_ts(&bytes) {
                demux_mpeg_ts_audio(&bytes, &mut out);
            } else {
                out.extend_from_slice(&bytes);
            }
        }
    }

    if out.is_empty() {
        return Err(anyhow!("Загруженный HLS поток пуст"));
    }
    Ok(out)
}

fn pick_best_variant(master: &str, base: &str) -> Option<String> {
    let mut best_bw = 0u64;
    let mut best_url: Option<String> = None;
    let mut pending_bw: Option<u64> = None;

    for raw in master.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bw = rest
                .split(',')
                .find_map(|part| part.trim().strip_prefix("BANDWIDTH="))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            pending_bw = Some(bw);
        } else if !line.is_empty() && !line.starts_with('#') {
            let bw = pending_bw.take().unwrap_or(0);
            if best_url.is_none() || bw >= best_bw {
                best_bw = bw;
                best_url = Some(resolve_url(base, line));
            }
        }
    }
    best_url
}

fn extract_quoted_attr(attrs: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = attrs.find(&needle)? + needle.len();
    let end = attrs[start..].find('"')?;
    Some(attrs[start..start + end].to_string())
}

fn resolve_url(base: &str, relative: &str) -> String {
    if relative.starts_with("http://") || relative.starts_with("https://") {
        return relative.to_string();
    }
    if relative.starts_with('/') {
        if let Some(scheme_end) = base.find("://") {
            let after_scheme = &base[scheme_end + 3..];
            if let Some(slash) = after_scheme.find('/') {
                let origin = &base[..scheme_end + 3 + slash];
                return format!("{origin}{relative}");
            }
        }
        return relative.to_string();
    }
    let clean_base = base.split('?').next().unwrap_or(base);
    if let Some(last_slash) = clean_base.rfind('/') {
        format!("{}/{relative}", &clean_base[..last_slash])
    } else {
        relative.to_string()
    }
}

/// Checks if a buffer begins with MPEG-TS 188-byte packets (`0x47` sync byte).
fn looks_like_mpeg_ts(data: &[u8]) -> bool {
    data.len() >= 376 && data[0] == 0x47 && data[188] == 0x47
}

/// Pure-Rust MPEG-TS demuxer that extracts elementary audio (ADTS AAC / MP3)
/// from PES packets without needing external `ffmpeg`.
fn demux_mpeg_ts_audio(data: &[u8], out: &mut Vec<u8>) {
    let mut audio_pid: Option<u16> = None;
    let mut i = 0usize;

    while i + 188 <= data.len() {
        // Re-sync if needed
        if data[i] != 0x47 {
            i += 1;
            continue;
        }
        let pkt = &data[i..i + 188];
        i += 188;

        let payload_unit_start = (pkt[1] & 0x40) != 0;
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | (pkt[2] as u16);
        let adaptation_field_control = (pkt[3] >> 4) & 0x03;
        let has_adaptation = (adaptation_field_control & 0x02) != 0;
        let has_payload = (adaptation_field_control & 0x01) != 0;

        if !has_payload {
            continue;
        }

        let mut offset = 4usize;
        if has_adaptation {
            if offset >= pkt.len() {
                continue;
            }
            let af_len = pkt[offset] as usize;
            offset += 1 + af_len;
        }
        if offset >= pkt.len() {
            continue;
        }

        // Skip PAT/PMT/null tables (we identify audio via PES stream_id 0xC0..=0xDF)
        if pid == 0 || pid == 0x1FFF {
            continue;
        }

        let payload = &pkt[offset..];

        if payload_unit_start && payload.len() >= 9 {
            // PES start code prefix: 0x00 0x00 0x01
            if payload[0] == 0x00 && payload[1] == 0x00 && payload[2] == 0x01 {
                let stream_id = payload[3];
                // Audio PES stream IDs are 0xC0..=0xDF
                if (0xC0..=0xDF).contains(&stream_id) {
                    if audio_pid.is_none() {
                        audio_pid = Some(pid);
                    }
                    if audio_pid == Some(pid) {
                        let pes_header_len = payload[8] as usize;
                        let audio_start = 9 + pes_header_len;
                        if audio_start < payload.len() {
                            out.extend_from_slice(&payload[audio_start..]);
                        }
                    }
                }
                continue;
            }
        }

        if audio_pid == Some(pid) {
            out.extend_from_slice(payload);
        }
    }
}
