use std::fs;
use std::path::PathBuf;

use directories::ProjectDirs;

use crate::models::PersistedData;

#[derive(Debug, Clone)]
pub struct Storage {
    #[allow(dead_code)]
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    #[allow(dead_code)]
    pub cache_dir: PathBuf,
    pub covers_dir: PathBuf,
    pub audio_cache_dir: PathBuf,
    pub state_file: PathBuf,
}

impl Storage {
    pub fn init() -> Self {
        let proj = ProjectDirs::from("com", "rustcloud", "RustCloud");
        let (config_dir, data_dir, cache_dir) = if let Some(dirs) = proj {
            (
                dirs.config_dir().to_path_buf(),
                dirs.data_dir().to_path_buf(),
                dirs.cache_dir().to_path_buf(),
            )
        } else {
            let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            (base.join("config"), base.join("data"), base.join("cache"))
        };

        let covers_dir = cache_dir.join("covers");
        let audio_cache_dir = cache_dir.join("audio");
        let state_file = data_dir.join("state.json");

        let _ = fs::create_dir_all(&config_dir);
        let _ = fs::create_dir_all(&data_dir);
        let _ = fs::create_dir_all(&covers_dir);
        let _ = fs::create_dir_all(&audio_cache_dir);

        Self {
            config_dir,
            data_dir,
            cache_dir,
            covers_dir,
            audio_cache_dir,
            state_file,
        }
    }

    pub fn load_state(&self) -> PersistedData {
        let Ok(raw) = fs::read_to_string(&self.state_file) else {
            return PersistedData {
                next_playlist_id: 1,
                ..Default::default()
            };
        };
        let mut data: PersistedData = serde_json::from_str(&raw).unwrap_or_default();
        if data.next_playlist_id == 0 {
            data.next_playlist_id = data.playlists.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        }
        data
    }

    pub fn save_state(&self, data: &PersistedData) {
        if let Ok(json) = serde_json::to_string_pretty(data) {
            let tmp = self.state_file.with_extension("json.tmp");
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(&tmp, &self.state_file);
            }
        }
    }

    pub fn cache_size_bytes(&self) -> u64 {
        dir_size(&self.covers_dir) + dir_size(&self.audio_cache_dir)
    }

    pub fn clear_cache(&self) {
        for dir in [&self.covers_dir, &self.audio_cache_dir] {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

fn dir_size(path: &PathBuf) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}
