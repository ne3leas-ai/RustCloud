use std::io::{Read, Write};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_DISCORD_APP_ID: &str = "1323632419753844838";

#[derive(Clone, Debug, PartialEq)]
pub struct PresenceState {
    pub title: String,
    pub artist: String,
    pub position_secs: f32,
    pub duration_secs: f32,
    pub is_playing: bool,
    pub cover_url: Option<String>,
}

pub struct DiscordRpc {
    #[cfg(target_os = "windows")]
    pipe: Option<std::fs::File>,
    #[cfg(unix)]
    pipe: Option<std::os::unix::net::UnixStream>,
    app_id: String,
    last_sent: Option<PresenceState>,
    last_connect_attempt: f64,
    nonce: u64,
}

impl DiscordRpc {
    pub fn new() -> Self {
        let app_id = std::env::var("RUSTCLOUD_DISCORD_APP_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_DISCORD_APP_ID.to_string());
        Self {
            pipe: None,
            app_id,
            last_sent: None,
            last_connect_attempt: -100.0,
            nonce: 0,
        }
    }

    pub fn update(&mut self, state: Option<PresenceState>, now: f64) {
        // Avoid spamming IPC every frame: only resend if meaningful fields changed.
        if let (Some(prev), Some(curr)) = (&self.last_sent, &state) {
            let pos_jump = (prev.position_secs - curr.position_secs).abs();
            if prev.title == curr.title
                && prev.artist == curr.artist
                && prev.is_playing == curr.is_playing
                && prev.duration_secs == curr.duration_secs
                && pos_jump < 3.0
            {
                return;
            }
        } else if self.last_sent.is_none() && state.is_none() {
            return;
        }

        if self.pipe.is_none() {
            if now - self.last_connect_attempt < 15.0 {
                return;
            }
            self.last_connect_attempt = now;
            if !self.connect() {
                return;
            }
        }

        let ok = match &state {
            Some(s) => self.send_activity(s),
            None => self.clear_activity(),
        };

        if ok {
            self.last_sent = state;
        } else {
            self.pipe = None;
            self.last_sent = None;
        }
    }

    fn connect(&mut self) -> bool {
        #[cfg(target_os = "windows")]
        {
            for i in 0..10 {
                let path = format!(r"\\.\pipe\discord-ipc-{i}");
                if let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open(&path) {
                    self.pipe = Some(file);
                    if self.send_handshake() {
                        return true;
                    }
                    self.pipe = None;
                }
            }
            false
        }
        #[cfg(unix)]
        {
            let dir = std::env::var("XDG_RUNTIME_DIR")
                .or_else(|_| std::env::var("TMPDIR"))
                .unwrap_or_else(|_| "/tmp".to_string());
            for i in 0..10 {
                let path = format!("{dir}/discord-ipc-{i}");
                if let Ok(stream) = std::os::unix::net::UnixStream::connect(&path) {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
                    self.pipe = Some(stream);
                    if self.send_handshake() {
                        return true;
                    }
                    self.pipe = None;
                }
            }
            false
        }
    }

    fn send_packet(&mut self, opcode: u32, payload: &serde_json::Value) -> bool {
        let Some(pipe) = self.pipe.as_mut() else {
            return false;
        };
        let bytes = match serde_json::to_vec(payload) {
            Ok(b) => b,
            Err(_) => return false,
        };
        let mut frame = Vec::with_capacity(8 + bytes.len());
        frame.extend_from_slice(&opcode.to_le_bytes());
        frame.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        frame.extend_from_slice(&bytes);

        if pipe.write_all(&frame).is_err() || pipe.flush().is_err() {
            return false;
        }
        // Best-effort read response header so pipe doesn't back up.
        let mut hdr = [0u8; 8];
        if pipe.read_exact(&mut hdr).is_ok() {
            let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
            if len > 0 && len < 65536 {
                let mut sink = vec![0u8; len];
                let _ = pipe.read_exact(&mut sink);
            }
        }
        true
    }

    fn send_handshake(&mut self) -> bool {
        let payload = serde_json::json!({
            "v": 1,
            "client_id": self.app_id,
        });
        self.send_packet(0, &payload)
    }

    fn send_activity(&mut self, s: &PresenceState) -> bool {
        self.nonce += 1;
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let mut activity = serde_json::json!({
            "details": s.title,
            "state": s.artist,
            "type": 2, // Listening
        });

        if s.is_playing && s.duration_secs > 1.0 {
            let start = now_unix - s.position_secs.max(0.0) as i64;
            let end = start + s.duration_secs.max(1.0) as i64;
            activity["timestamps"] = serde_json::json!({
                "start": start,
                "end": end,
            });
        }

        if let Some(ref cover) = s.cover_url {
            activity["assets"] = serde_json::json!({
                "large_image": cover,
                "large_text": "RustCloud",
            });
        }

        let payload = serde_json::json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity,
            },
            "nonce": self.nonce.to_string(),
        });
        self.send_packet(1, &payload)
    }

    fn clear_activity(&mut self) -> bool {
        self.nonce += 1;
        let payload = serde_json::json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
            },
            "nonce": self.nonce.to_string(),
        });
        self.send_packet(1, &payload)
    }
}
