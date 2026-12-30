use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone)]
pub struct AudioCache {
    dir: PathBuf,
    enabled: bool,
    limit_bytes: u64,
}

impl AudioCache {
    pub fn new(dir: PathBuf, enabled: bool, limit_mb: u64) -> Self {
        let _ = fs::create_dir_all(&dir);
        Self {
            dir,
            enabled,
            limit_bytes: limit_mb.saturating_mul(1024 * 1024),
        }
    }

    pub fn set_config(&mut self, enabled: bool, limit_mb: u64) {
        self.enabled = enabled;
        self.limit_bytes = limit_mb.saturating_mul(1024 * 1024);
    }

    fn path_for(&self, track_id: u64) -> PathBuf {
        self.dir.join(format!("{track_id}.audio"))
    }

    pub fn exists(&self, track_id: u64) -> bool {
        if !self.enabled {
            return false;
        }
        let path = self.path_for(track_id);
        fs::metadata(&path).map(|m| m.len() >= 1024).unwrap_or(false)
    }

    pub fn get(&self, track_id: u64) -> Option<Vec<u8>> {
        if !self.enabled {
            return None;
        }
        let path = self.path_for(track_id);
        let bytes = fs::read(&path).ok()?;
        if bytes.len() < 1024 {
            return None;
        }
        Some(bytes)
    }

    pub fn put(&self, track_id: u64, data: &[u8]) {
        if !self.enabled || self.limit_bytes == 0 || data.len() < 1024 {
            return;
        }
        let path = self.path_for(track_id);
        let tmp = path.with_extension("tmp");
        if fs::write(&tmp, data).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
        self.evict_if_needed();
    }

    fn evict_if_needed(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<(PathBuf, u64, SystemTime)> = entries
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                if !meta.is_file() {
                    return None;
                }
                let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                Some((e.path(), meta.len(), modified))
            })
            .collect();

        let mut total: u64 = files.iter().map(|(_, len, _)| *len).sum();
        if total <= self.limit_bytes {
            return;
        }

        // Remove oldest files first
        files.sort_by_key(|(_, _, t)| *t);
        for (path, len, _) in files {
            if total <= self.limit_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
    }
}
