use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

/// Direct Symphonia decoder implementing `rodio::Source<Item = f32>`.
/// Supports both full byte buffers (`Arc<[u8]>`) and progressive `StreamingReader`!
pub struct SymphoniaSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    sample_buf: Option<SampleBuffer<f32>>,
    buf_pos: usize,
    buf_len: usize,
    channels: u16,
    sample_rate: u32,
    duration: Option<Duration>,
    fade_pos: usize,
    fade_len: usize,
}

impl SymphoniaSource {
    pub fn new(bytes: Arc<[u8]>) -> Result<Self, String> {
        let ext = sniff_extension(&bytes);
        Self::from_media_source(Box::new(Cursor::new(bytes)), ext, None)
    }

    /// Opens a full byte buffer pre-seeked cleanly to `start_pos` with AAC priming discard
    /// and a smooth 12 ms fade-in so seeking never glitches or pops inside `cpal` callbacks!
    pub fn new_at(bytes: Arc<[u8]>, start_pos: Duration) -> Result<Self, String> {
        let ext = sniff_extension(&bytes);
        let seek_opt = if start_pos > Duration::from_millis(50) {
            Some(start_pos)
        } else {
            None
        };
        Self::from_media_source(Box::new(Cursor::new(bytes)), ext, seek_opt)
    }

    /// Opens a live progressive HLS stream (defaults to `mp4` hint for SoundCloud fMP4 AAC).
    pub fn from_stream(source: Box<dyn MediaSource>, ext_hint: Option<&'static str>) -> Result<Self, String> {
        Self::from_media_source(source, ext_hint, None)
    }

    fn from_media_source(
        source: Box<dyn MediaSource>,
        ext_hint: Option<&'static str>,
        initial_seek: Option<Duration>,
    ) -> Result<Self, String> {
        let mut hint = Hint::new();
        if let Some(ext) = ext_hint {
            hint.with_extension(ext);
        }

        let mss = MediaSourceStream::new(source, Default::default());
        let format_opts = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let metadata_opts = MetadataOptions::default();

        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &format_opts, &metadata_opts)
            .map_err(|e| format!("Ошибка контейнера аудио: {e}"))?;

        let mut format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .or_else(|| format.default_track())
            .ok_or_else(|| "В аудиопотоке нет поддерживаемых дорожек".to_string())?;

        let track_id = track.id;
        let codec_params = track.codec_params.clone();

        let mut sample_rate = codec_params.sample_rate.unwrap_or(44_100);
        let mut channels = codec_params
            .channels
            .map(|c| c.count() as u16)
            .unwrap_or(2)
            .max(1);

        let duration = match (codec_params.n_frames, codec_params.time_base) {
            (Some(frames), Some(tb)) if frames > 0 => {
                let t = tb.calc_time(frames);
                Some(Duration::from_secs(t.seconds) + Duration::from_secs_f64(t.frac))
            }
            _ => None,
        };

        let mut decoder = symphonia::default::get_codecs()
            .make(&codec_params, &DecoderOptions::default())
            .map_err(|e| format!("Ошибка кодека: {e}"))?;

        let mut did_seek = false;
        if let Some(pos) = initial_seek {
            let time = Time::new(pos.as_secs(), pos.subsec_nanos() as f64 / 1_000_000_000.0);
            let res = format
                .seek(
                    SeekMode::Accurate,
                    SeekTo::Time {
                        time,
                        track_id: Some(track_id),
                    },
                )
                .or_else(|_| {
                    format.seek(
                        SeekMode::Coarse,
                        SeekTo::Time {
                            time,
                            track_id: Some(track_id),
                        },
                    )
                });
            if res.is_ok() {
                decoder.reset();
                did_seek = true;
            }
        }

        // Prime AAC MDCT overlap-add window cleanly after seek (discard 2 priming frames)
        // so seeking never produces distorted/chewed audio artifacts!
        let mut skip_after_seek = if did_seek { 2usize } else { 0usize };
        let mut first_buf: Option<SampleBuffer<f32>> = None;
        let mut buf_len = 0usize;
        for _ in 0..24 {
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(_) => break,
            };
            if packet.track_id() != track_id {
                continue;
            }
            match decoder.decode(&packet) {
                Ok(decoded) => {
                    if skip_after_seek > 0 {
                        skip_after_seek -= 1;
                        continue;
                    }
                    let spec = *decoded.spec();
                    sample_rate = spec.rate.max(8_000);
                    channels = (spec.channels.count() as u16).max(1);
                    let mut sb = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                    sb.copy_interleaved_ref(decoded);
                    buf_len = sb.len();
                    if buf_len > 0 {
                        first_buf = Some(sb);
                        break;
                    }
                }
                Err(SymphError::DecodeError(_)) => continue,
                Err(_) => break,
            }
        }

        // 12 ms micro fade-in on start/seek eliminates all clicks & transient pops!
        let fade_ms = if did_seek { 12 } else { 6 };
        let fade_len = ((sample_rate as usize * fade_ms) / 1000) * channels as usize;

        Ok(Self {
            format,
            decoder,
            track_id,
            sample_buf: first_buf,
            buf_pos: 0,
            buf_len,
            channels,
            sample_rate,
            duration,
            fade_pos: 0,
            fade_len: fade_len.max(128),
        })
    }

    fn decode_next_packet(&mut self) -> bool {
        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(_) => return false,
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = *decoded.spec();
                    let need_new = self
                        .sample_buf
                        .as_ref()
                        .map(|b| b.capacity() < decoded.capacity())
                        .unwrap_or(true);
                    if need_new {
                        self.sample_buf =
                            Some(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
                    }
                    if let Some(ref mut sb) = self.sample_buf {
                        sb.copy_interleaved_ref(decoded);
                        self.buf_pos = 0;
                        self.buf_len = sb.len();
                        if self.buf_len > 0 {
                            return true;
                        }
                    }
                }
                Err(SymphError::DecodeError(_)) => continue,
                Err(SymphError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(_) => return false,
            }
        }
    }
}

impl Iterator for SymphoniaSource {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        loop {
            if self.buf_pos < self.buf_len {
                if let Some(ref sb) = self.sample_buf {
                    let mut sample = sb.samples()[self.buf_pos];
                    self.buf_pos += 1;
                    if !sample.is_finite() {
                        sample = 0.0;
                    }
                    if self.fade_pos < self.fade_len {
                        let t = self.fade_pos as f32 / self.fade_len as f32;
                        // Smooth raised-cosine ramp (softer than linear!)
                        let g = 0.5 - 0.5 * (t * std::f32::consts::PI).cos();
                        sample *= g;
                        self.fade_pos += 1;
                    }
                    let a = sample.abs();
                    if a > 0.96 {
                        sample = sample.signum() * (0.96 + 0.04 * ((a - 0.96) * 20.0).tanh());
                    }
                    return Some(sample);
                }
            }
            if !self.decode_next_packet() {
                return None;
            }
        }
    }
}

impl Source for SymphoniaSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.duration
    }

    fn try_seek(&mut self, _pos: Duration) -> Result<(), SeekError> {
        // Seeking is always handled cleanly outside the cpal audio callback via `new_at()`!
        Err(SeekError::NotSupported {
            underlying_source: "symphonia",
        })
    }
}

fn sniff_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return Some("mp4");
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"OggS" {
        return Some("ogg");
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"fLaC" {
        return Some("flac");
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"RIFF" {
        return Some("wav");
    }
    if bytes.len() >= 3 && &bytes[0..3] == b"ID3" {
        return Some("mp3");
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xF0) == 0xF0 {
        return Some("aac");
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0 {
        return Some("mp3");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_cached_soundcloud_fmp4_without_panic() {
        let dir = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap())
            .join("rustcloud\\RustCloud\\cache\\audio");
        if !dir.exists() {
            return;
        }
        let mut count = 0;
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("audio") {
                continue;
            }
            let bytes: Arc<[u8]> = std::fs::read(&p).unwrap().into();
            let mut src = SymphoniaSource::new(Arc::clone(&bytes))
                .expect("SymphoniaSource should decode fMP4");
            let first_chunk: usize = (&mut src).take(4096).count();
            assert!(first_chunk > 0, "expected decoded PCM samples from {:?}", p);

            let mut seeked = SymphoniaSource::new_at(bytes, Duration::from_secs(15))
                .expect("new_at should seek cleanly");
            let seek_chunk: usize = (&mut seeked).take(4096).count();
            assert!(seek_chunk > 0, "expected PCM after seek from {:?}", p);
            count += 1;
        }
        assert!(count > 0);
    }
}
