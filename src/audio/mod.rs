pub mod cache;
pub mod decoder;
pub mod eq;
pub mod hls;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use rodio::{OutputStream, Sink};

use crate::audio::cache::AudioCache;
use crate::audio::decoder::SymphoniaSource;
use crate::audio::eq::{EqParams, EqSource};
use crate::audio::hls::StreamingBuffer;

#[derive(Debug, Clone, Default)]
pub struct AudioSnapshot {
    pub track_id: Option<u64>,
    pub is_playing: bool,
    pub is_loading: bool,
    pub load_progress: f32,
    pub position_secs: f32,
    pub duration_secs: f32,
    pub error: Option<String>,
    pub ended_nonce: u64,
}

enum EngineCmd {
    LoadBytes {
        gen: u64,
        track_id: u64,
        bytes: Vec<u8>,
        duration_hint_secs: f32,
        cache_save: bool,
    },
    LoadStream {
        gen: u64,
        track_id: u64,
        stream: Arc<StreamingBuffer>,
        duration_hint_secs: f32,
        ext_hint: Option<&'static str>,
    },
    SetLoading {
        gen: u64,
        track_id: u64,
        duration_hint_secs: f32,
        progress: f32,
    },
    SetError {
        gen: u64,
        track_id: u64,
        msg: String,
    },
    TogglePause,
    Seek(f32),
    SetVolume(f32),
    SetCacheConfig {
        enabled: bool,
        limit_mb: u64,
    },
}

pub struct AudioEngine {
    tx: mpsc::Sender<EngineCmd>,
    snapshot: Arc<Mutex<AudioSnapshot>>,
    cancel_flag: Arc<Mutex<Arc<AtomicBool>>>,
    active_stream: Arc<Mutex<Option<Arc<StreamingBuffer>>>>,
    generation: Arc<AtomicU64>,
    cache: AudioCache,
    pub eq: Arc<RwLock<EqParams>>,
}

impl AudioEngine {
    pub fn new(cache_dir: PathBuf, cache_enabled: bool, cache_limit_mb: u64) -> Self {
        let (tx, rx) = mpsc::channel::<EngineCmd>();
        let snapshot = Arc::new(Mutex::new(AudioSnapshot::default()));
        let snap_clone = Arc::clone(&snapshot);
        let cache = AudioCache::new(cache_dir, cache_enabled, cache_limit_mb);
        let cache_clone = cache.clone();
        let eq = Arc::new(RwLock::new(EqParams::default()));
        let eq_clone = Arc::clone(&eq);
        let generation = Arc::new(AtomicU64::new(0));
        let gen_clone = Arc::clone(&generation);

        thread::Builder::new()
            .name("rustcloud-audio".into())
            .spawn(move || run_audio_thread(rx, snap_clone, cache_clone, eq_clone, gen_clone))
            .expect("Failed to spawn audio thread");

        Self {
            tx,
            snapshot,
            cancel_flag: Arc::new(Mutex::new(Arc::new(AtomicBool::new(false)))),
            active_stream: Arc::new(Mutex::new(None)),
            generation,
            cache,
            eq,
        }
    }

    fn cancel_active(&self) -> (Arc<AtomicBool>, u64) {
        let mut guard = self.cancel_flag.lock().unwrap();
        guard.store(true, Ordering::Relaxed);
        if let Some(old_stream) = self.active_stream.lock().unwrap().take() {
            old_stream.cancel();
        }
        let fresh = Arc::new(AtomicBool::new(false));
        *guard = Arc::clone(&fresh);
        let gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        (fresh, gen)
    }

    /// Cancels any previous in-flight download/stream and returns `(cancel_flag, generation)`.
    pub fn begin_load(&self, track_id: u64, duration_hint_secs: f32) -> (Arc<AtomicBool>, u64) {
        let (fresh, gen) = self.cancel_active();
        let _ = self.tx.send(EngineCmd::SetLoading {
            gen,
            track_id,
            duration_hint_secs,
            progress: 0.05,
        });
        (fresh, gen)
    }

    pub fn is_cached(&self, track_id: u64) -> bool {
        self.cache.exists(track_id)
    }

    pub fn save_to_cache_bg(&self, track_id: u64, bytes: Vec<u8>) {
        let cache = self.cache.clone();
        let _ = thread::Builder::new()
            .name("rustcloud-prefetch-save".into())
            .spawn(move || cache.put(track_id, &bytes));
    }

    pub fn set_load_progress(&self, gen: u64, track_id: u64, duration_hint_secs: f32, progress: f32) {
        if gen != self.generation.load(Ordering::Acquire) {
            return;
        }
        let _ = self.tx.send(EngineCmd::SetLoading {
            gen,
            track_id,
            duration_hint_secs,
            progress,
        });
    }

    /// Starts playback from a live progressive `StreamingBuffer` as soon as the first segment arrives!
    pub fn load_streaming(
        &self,
        gen: u64,
        track_id: u64,
        stream: Arc<StreamingBuffer>,
        duration_hint_secs: f32,
        ext_hint: Option<&'static str>,
    ) {
        if gen != self.generation.load(Ordering::Acquire) {
            stream.cancel();
            return;
        }
        *self.active_stream.lock().unwrap() = Some(Arc::clone(&stream));
        let _ = self.tx.send(EngineCmd::LoadStream {
            gen,
            track_id,
            stream,
            duration_hint_secs,
            ext_hint,
        });
    }

    /// Loads a cached track immediately AND cancels any stale network load/stream.
    pub fn load_cached(&self, track_id: u64, duration_hint_secs: f32) -> bool {
        let Some(bytes) = self.cache.get(track_id) else {
            return false;
        };
        let (_fresh, gen) = self.cancel_active();
        let _ = self.tx.send(EngineCmd::LoadBytes {
            gen,
            track_id,
            bytes,
            duration_hint_secs,
            cache_save: false,
        });
        true
    }

    pub fn load_bytes(&self, gen: u64, track_id: u64, bytes: Vec<u8>, duration_hint_secs: f32) {
        if gen != self.generation.load(Ordering::Acquire) {
            return;
        }
        let _ = self.tx.send(EngineCmd::LoadBytes {
            gen,
            track_id,
            bytes,
            duration_hint_secs,
            cache_save: true,
        });
    }

    pub fn set_error(&self, gen: u64, track_id: u64, msg: String) {
        if gen != self.generation.load(Ordering::Acquire) {
            return;
        }
        let _ = self.tx.send(EngineCmd::SetError { gen, track_id, msg });
    }

    pub fn toggle_pause(&self) {
        let _ = self.tx.send(EngineCmd::TogglePause);
    }

    pub fn seek(&self, secs: f32) {
        let _ = self.tx.send(EngineCmd::Seek(secs.max(0.0)));
    }

    pub fn set_volume(&self, vol: f32) {
        let _ = self.tx.send(EngineCmd::SetVolume(vol.clamp(0.0, 1.0)));
    }

    pub fn set_cache_config(&self, enabled: bool, limit_mb: u64) {
        let _ = self.tx.send(EngineCmd::SetCacheConfig { enabled, limit_mb });
    }

    pub fn snapshot(&self) -> AudioSnapshot {
        self.snapshot.lock().unwrap().clone()
    }
}

fn run_audio_thread(
    rx: mpsc::Receiver<EngineCmd>,
    snapshot: Arc<Mutex<AudioSnapshot>>,
    mut cache: AudioCache,
    eq_params: Arc<RwLock<EqParams>>,
    active_gen: Arc<AtomicU64>,
) {
    let audio_out = OutputStream::try_default();
    let (_stream, handle) = match audio_out {
        Ok(pair) => (Some(pair.0), Some(pair.1)),
        Err(e) => {
            log::error!("Audio output initialization failed: {e}");
            let mut s = snapshot.lock().unwrap();
            s.error = Some(format!("Аудиоустройство не найдено: {e}"));
            (None, None)
        }
    };

    let mut sink: Option<Sink> = None;
    let mut current_track_id: Option<u64> = None;
    let mut current_bytes: Option<Arc<[u8]>> = None;
    let mut current_stream: Option<Arc<StreamingBuffer>> = None;
    let mut current_duration: f32 = 0.0;
    let mut current_volume: f32 = 0.75;
    let mut pos_base: f32 = 0.0;
    let mut started_at: Option<Instant> = None;
    let mut is_paused = false;

    let current_pos = |pos_base: f32, started_at: Option<Instant>, dur: f32| -> f32 {
        let elapsed = started_at.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
        let p = pos_base + elapsed;
        if dur > 0.0 { p.min(dur) } else { p }
    };

    loop {
        // Promote finished streaming buffer into `current_bytes` so seeks become instant & crisp
        if current_bytes.is_none() {
            if let Some(ref st) = current_stream {
                if let Some(full) = st.snapshot_full() {
                    if let Some(tid) = current_track_id {
                        let c = cache.clone();
                        let b = Arc::clone(&full);
                        let _ = thread::Builder::new()
                            .name("rustcloud-cache-write".into())
                            .spawn(move || c.put(tid, &b));
                    }
                    current_bytes = Some(full);
                }
            }
        }

        let cmd_opt = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(cmd) => Some(cmd),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };

        if let Some(mut cmd) = cmd_opt {
            // Coalesce queued Seek commands so only the very latest seek target executes!
            if matches!(cmd, EngineCmd::Seek(_)) {
                while let Ok(next_cmd) = rx.try_recv() {
                    match next_cmd {
                        EngineCmd::Seek(t) => cmd = EngineCmd::Seek(t),
                        other => {
                            // Keep non-seek commands simple by prioritizing track change/volume immediately
                            cmd = other;
                            break;
                        }
                    }
                }
            }

            match cmd {
                EngineCmd::SetLoading {
                    gen,
                    track_id,
                    duration_hint_secs,
                    progress,
                } => {
                    if gen != active_gen.load(Ordering::Acquire) {
                        continue;
                    }
                    let mut s = snapshot.lock().unwrap();
                    if s.track_id != Some(track_id) {
                        if let Some(sk) = sink.take() {
                            sk.stop();
                        }
                        current_bytes = None;
                        current_stream = None;
                        pos_base = 0.0;
                        started_at = None;
                        is_paused = false;
                        s.position_secs = 0.0;
                        s.error = None;
                    }
                    current_track_id = Some(track_id);
                    current_duration = duration_hint_secs;
                    s.track_id = Some(track_id);
                    s.duration_secs = duration_hint_secs;
                    s.is_loading = true;
                    s.is_playing = false;
                    s.load_progress = progress.clamp(0.0, 1.0);
                }
                EngineCmd::LoadStream {
                    gen,
                    track_id,
                    stream,
                    duration_hint_secs,
                    ext_hint,
                } => {
                    if gen != active_gen.load(Ordering::Acquire) {
                        stream.cancel();
                        continue;
                    }
                    let Some(ref h) = handle else {
                        let mut s = snapshot.lock().unwrap();
                        s.is_loading = false;
                        s.error = Some("Нет доступного аудиоустройства".into());
                        continue;
                    };

                    let reader = stream.reader();
                    let decode_res = catch_unwind(AssertUnwindSafe(|| {
                        SymphoniaSource::from_stream(Box::new(reader), ext_hint)
                    }));
                    let decoded = match decode_res {
                        Ok(Ok(d)) => d,
                        Ok(Err(msg)) => {
                            if gen == active_gen.load(Ordering::Acquire) {
                                let mut s = snapshot.lock().unwrap();
                                s.is_loading = false;
                                s.is_playing = false;
                                s.error = Some(msg);
                            }
                            continue;
                        }
                        Err(_) => {
                            if gen == active_gen.load(Ordering::Acquire) {
                                let mut s = snapshot.lock().unwrap();
                                s.is_loading = false;
                                s.is_playing = false;
                                s.error = Some("Ошибка декодирования потока".into());
                            }
                            continue;
                        }
                    };

                    if gen != active_gen.load(Ordering::Acquire) {
                        stream.cancel();
                        continue;
                    }

                    match Sink::try_new(h) {
                        Ok(new_sink) => {
                            new_sink.set_volume(current_volume);
                            let eq_src = EqSource::new(decoded, Arc::clone(&eq_params));
                            new_sink.append(eq_src);
                            if let Some(old) = sink.replace(new_sink) {
                                old.stop();
                            }
                            current_track_id = Some(track_id);
                            current_bytes = None;
                            current_stream = Some(stream);
                            current_duration = duration_hint_secs;
                            pos_base = 0.0;
                            started_at = Some(Instant::now());
                            is_paused = false;

                            let mut s = snapshot.lock().unwrap();
                            s.track_id = Some(track_id);
                            s.is_loading = false;
                            s.is_playing = true;
                            s.load_progress = 1.0;
                            s.position_secs = 0.0;
                            s.duration_secs = duration_hint_secs;
                            s.error = None;
                        }
                        Err(e) => {
                            let mut s = snapshot.lock().unwrap();
                            s.is_loading = false;
                            s.is_playing = false;
                            s.error = Some(format!("Ошибка Sink: {e}"));
                        }
                    }
                }
                EngineCmd::LoadBytes {
                    gen,
                    track_id,
                    bytes,
                    duration_hint_secs,
                    cache_save,
                } => {
                    if gen != active_gen.load(Ordering::Acquire) {
                        continue;
                    }
                    let shared: Arc<[u8]> = bytes.into();

                    if cache_save {
                        let c = cache.clone();
                        let b = Arc::clone(&shared);
                        let _ = thread::Builder::new()
                            .name("rustcloud-cache-write".into())
                            .spawn(move || c.put(track_id, &b));
                    }

                    let Some(ref h) = handle else {
                        let mut s = snapshot.lock().unwrap();
                        s.is_loading = false;
                        s.error = Some("Нет доступного аудиоустройства".into());
                        continue;
                    };

                    let decode_res = catch_unwind(AssertUnwindSafe(|| {
                        SymphoniaSource::new(Arc::clone(&shared))
                    }));
                    let decoded = match decode_res {
                        Ok(Ok(d)) => d,
                        Ok(Err(msg)) => {
                            let mut s = snapshot.lock().unwrap();
                            s.is_loading = false;
                            s.is_playing = false;
                            s.error = Some(msg);
                            continue;
                        }
                        Err(_) => {
                            let mut s = snapshot.lock().unwrap();
                            s.is_loading = false;
                            s.is_playing = false;
                            s.error = Some("Ошибка декодирования аудиопотока".into());
                            continue;
                        }
                    };

                    if gen != active_gen.load(Ordering::Acquire) {
                        continue;
                    }

                    match Sink::try_new(h) {
                        Ok(new_sink) => {
                            new_sink.set_volume(current_volume);
                            let eq_src = EqSource::new(decoded, Arc::clone(&eq_params));
                            new_sink.append(eq_src);
                            if let Some(old) = sink.replace(new_sink) {
                                old.stop();
                            }
                            current_track_id = Some(track_id);
                            current_bytes = Some(shared);
                            current_stream = None;
                            current_duration = duration_hint_secs;
                            pos_base = 0.0;
                            started_at = Some(Instant::now());
                            is_paused = false;

                            let mut s = snapshot.lock().unwrap();
                            s.track_id = Some(track_id);
                            s.is_loading = false;
                            s.is_playing = true;
                            s.load_progress = 1.0;
                            s.position_secs = 0.0;
                            s.duration_secs = duration_hint_secs;
                            s.error = None;
                        }
                        Err(e) => {
                            let mut s = snapshot.lock().unwrap();
                            s.is_loading = false;
                            s.is_playing = false;
                            s.error = Some(format!("Ошибка Sink: {e}"));
                        }
                    }
                }
                EngineCmd::SetError { gen, track_id, msg } => {
                    if gen != active_gen.load(Ordering::Acquire) {
                        continue;
                    }
                    let mut s = snapshot.lock().unwrap();
                    if s.track_id == Some(track_id) || s.track_id.is_none() {
                        s.is_loading = false;
                        s.is_playing = false;
                        s.error = Some(msg);
                    }
                }
                EngineCmd::TogglePause => {
                    if let Some(ref sk) = sink {
                        if is_paused {
                            sk.play();
                            started_at = Some(Instant::now());
                            is_paused = false;
                        } else {
                            pos_base = current_pos(pos_base, started_at, current_duration);
                            started_at = None;
                            sk.pause();
                            is_paused = true;
                        }
                    }
                }
                EngineCmd::Seek(target_secs) => {
                    let clamped = if current_duration > 0.0 {
                        target_secs.clamp(0.0, current_duration)
                    } else {
                        target_secs.max(0.0)
                    };

                    // Ensure we have full seekable bytes (wait briefly if streaming just finished)
                    let full_bytes = current_bytes.clone().or_else(|| {
                        current_stream.as_ref().and_then(|st| st.snapshot_full())
                    });

                    if let (Some(ref h), Some(bytes)) = (&handle, full_bytes) {
                        current_bytes = Some(Arc::clone(&bytes));
                        let target_dur = Duration::from_secs_f32(clamped);
                        // Decode & discard AAC priming frames cleanly OUTSIDE cpal audio callback!
                        let dec = catch_unwind(AssertUnwindSafe(|| {
                            SymphoniaSource::new_at(bytes, target_dur)
                        }));
                        if let Ok(Ok(decoder)) = dec {
                            if let Ok(new_sink) = Sink::try_new(h) {
                                new_sink.set_volume(current_volume);
                                let eq_src = EqSource::new(decoder, Arc::clone(&eq_params));
                                new_sink.append(eq_src);
                                if is_paused {
                                    new_sink.pause();
                                }
                                if let Some(old) = sink.replace(new_sink) {
                                    old.stop();
                                }
                                pos_base = clamped;
                                started_at = if is_paused { None } else { Some(Instant::now()) };
                                let mut s = snapshot.lock().unwrap();
                                s.position_secs = clamped;
                            }
                        }
                    }
                }
                EngineCmd::SetVolume(vol) => {
                    current_volume = vol;
                    if let Some(ref sk) = sink {
                        sk.set_volume(vol);
                    }
                }
                EngineCmd::SetCacheConfig { enabled, limit_mb } => {
                    cache.set_config(enabled, limit_mb);
                }
            }
        }

        if let Some(ref sk) = sink {
            if sk.empty() && !is_paused {
                sink.take();
                started_at = None;
                pos_base = 0.0;
                let mut s = snapshot.lock().unwrap();
                s.is_playing = false;
                s.position_secs = s.duration_secs;
                if current_track_id.is_some() {
                    s.ended_nonce = s.ended_nonce.wrapping_add(1);
                }
            } else {
                let mut s = snapshot.lock().unwrap();
                s.is_playing = !is_paused;
                s.position_secs = current_pos(pos_base, started_at, current_duration);
            }
        }
    }
}
