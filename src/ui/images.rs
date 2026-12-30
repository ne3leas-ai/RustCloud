use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;

use eframe::egui::{self, Color32, ColorImage, CornerRadius, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use image::imageops::FilterType;
use reqwest::Client;

use crate::ui::ambient::{extract_cover_light, CoverLight};
use crate::ui::theme::{SC_CARD_HOVER, SC_ORANGE};

const MAX_CACHED_TEXTURES: usize = 160;
const THUMB_COVER_PX: u32 = 128;
const HERO_COVER_PX: u32 = 360;

struct LoadedImage {
    url: String,
    image: ColorImage,
    light: CoverLight,
}

pub struct ImageCache {
    textures: HashMap<String, (TextureHandle, u64)>,
    lights: HashMap<String, CoverLight>,
    in_flight: HashSet<String>,
    failed: HashSet<String>,
    tick: u64,
    tx: mpsc::Sender<LoadedImage>,
    rx: mpsc::Receiver<LoadedImage>,
    covers_dir: PathBuf,
    http: Client,
    rt: tokio::runtime::Handle,
}

impl ImageCache {
    pub fn new(covers_dir: PathBuf, http: Client, rt: tokio::runtime::Handle) -> Self {
        let _ = fs::create_dir_all(&covers_dir);
        let (tx, rx) = mpsc::channel();
        Self {
            textures: HashMap::new(),
            lights: HashMap::new(),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
            tick: 0,
            tx,
            rx,
            covers_dir,
            http,
            rt,
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let mut updated = false;
        while let Ok(item) = self.rx.try_recv() {
            self.in_flight.remove(&item.url);
            self.lights.insert(item.url.clone(), item.light);
            let tex = ctx.load_texture(item.url.clone(), item.image, TextureOptions::LINEAR);
            self.tick = self.tick.wrapping_add(1);
            self.textures.insert(item.url, (tex, self.tick));
            updated = true;
        }
        self.evict_lru();
        updated
    }

    fn evict_lru(&mut self) {
        while self.textures.len() > MAX_CACHED_TEXTURES {
            if let Some(oldest_key) = self
                .textures
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| k.clone())
            {
                self.textures.remove(&oldest_key);
            } else {
                break;
            }
        }
    }

    pub fn get_light(&self, url: &str) -> Option<CoverLight> {
        self.lights.get(url).copied()
    }

    pub fn get_or_fetch(&mut self, url: &str) -> Option<&TextureHandle> {
        if self.textures.contains_key(url) {
            self.tick = self.tick.wrapping_add(1);
            if let Some(entry) = self.textures.get_mut(url) {
                entry.1 = self.tick;
                return Some(&entry.0);
            }
        }
        if !self.in_flight.contains(url) && !self.failed.contains(url) && self.in_flight.len() < 24 {
            self.in_flight.insert(url.to_string());
            let url_owned = url.to_string();
            let http = self.http.clone();
            let tx = self.tx.clone();
            let disk_path = self.covers_dir.join(format!("{:016x}.img", fnv1a_hash(url.as_bytes())));

            self.rt.spawn(async move {
                let bytes = if let Ok(cached) = fs::read(&disk_path) {
                    cached
                } else {
                    match http.get(&url_owned).send().await {
                        Ok(r) if r.status().is_success() => match r.bytes().await {
                            Ok(b) => {
                                let v = b.to_vec();
                                let _ = fs::write(&disk_path, &v);
                                v
                            }
                            Err(_) => return,
                        },
                        _ => return,
                    }
                };

                if let Ok(decoded) = image::load_from_memory(&bytes) {
                    // Smart resolution: crisp 360px for hero covers (Wave/Lyrics), lean 128px for list thumbs
                    let max_px = if url_owned.contains("t120x120") {
                        THUMB_COVER_PX
                    } else {
                        HERO_COVER_PX
                    };
                    let resized = if decoded.width() > max_px || decoded.height() > max_px {
                        decoded.resize(max_px, max_px, FilterType::Lanczos3)
                    } else {
                        decoded
                    };
                    let rgba = resized.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    let light = extract_cover_light(&color_img);
                    let _ = tx.send(LoadedImage {
                        url: url_owned,
                        image: color_img,
                        light,
                    });
                }
            });
        }
        None
    }

    pub fn clear_memory(&mut self) {
        self.textures.clear();
        self.lights.clear();
        self.failed.clear();
    }
}

pub fn paint_artwork(
    painter: &egui::Painter,
    rect: Rect,
    texture: Option<&TextureHandle>,
    seed: u64,
    rounding: CornerRadius,
) {
    if let Some(tex) = texture {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let mut shape = egui::epaint::Mesh::with_texture(tex.id());
        let n_seg = 6usize;
        let r = (rounding.nw as f32).min(rect.width() * 0.5).min(rect.height() * 0.5);
        if r <= 0.5 {
            shape.add_rect_with_uv(rect, uv, Color32::WHITE);
        } else {
            let corners = [
                (rect.right() - r, rect.bottom() - r, 0.0_f32),
                (rect.left() + r, rect.bottom() - r, std::f32::consts::FRAC_PI_2),
                (rect.left() + r, rect.top() + r, std::f32::consts::PI),
                (rect.right() - r, rect.top() + r, std::f32::consts::PI * 1.5),
            ];
            let mut ring = Vec::with_capacity((n_seg + 1) * 4);
            for (cx, cy, a0) in corners {
                for s in 0..=n_seg {
                    let a = a0 + (s as f32 / n_seg as f32) * std::f32::consts::FRAC_PI_2;
                    let px = cx + a.cos() * r;
                    let py = cy + a.sin() * r;
                    let u = ((px - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    let v = ((py - rect.top()) / rect.height()).clamp(0.0, 1.0);
                    ring.push((Pos2::new(px, py), Pos2::new(u, v)));
                }
            }
            let c_idx = shape.vertices.len() as u32;
            shape.vertices.push(egui::epaint::Vertex {
                pos: rect.center(),
                uv: Pos2::new(0.5, 0.5),
                color: Color32::WHITE,
            });
            for (pos, uv_p) in &ring {
                shape.vertices.push(egui::epaint::Vertex {
                    pos: *pos,
                    uv: *uv_p,
                    color: Color32::WHITE,
                });
            }
            let len = ring.len() as u32;
            for i in 0..len {
                let next = (i + 1) % len;
                shape.indices.extend_from_slice(&[c_idx, c_idx + 1 + i, c_idx + 1 + next]);
            }
        }
        painter.add(egui::Shape::mesh(shape));
    } else {
        let bg = match seed % 4 {
            0 => Color32::from_rgb(56, 30, 28),
            1 => Color32::from_rgb(38, 30, 56),
            2 => Color32::from_rgb(24, 44, 52),
            _ => SC_CARD_HOVER,
        };
        painter.rect_filled(rect, rounding, bg);

        let c = rect.center();
        let h = rect.height() * 0.28;
        let bar_w = (rect.width() * 0.05).max(2.0);
        let gap = bar_w * 0.9;
        let heights = [0.45_f32, 0.85, 1.0, 0.65, 0.38];
        let total_w = heights.len() as f32 * bar_w + (heights.len() - 1) as f32 * gap;
        for (i, hf) in heights.iter().enumerate() {
            let x = c.x - total_w * 0.5 + i as f32 * (bar_w + gap);
            let bh = h * hf;
            let br = Rect::from_center_size(Pos2::new(x + bar_w * 0.5, c.y), Vec2::new(bar_w, bh));
            painter.rect_filled(br, CornerRadius::same(1), SC_ORANGE.linear_multiply(0.65));
        }
    }
}

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
