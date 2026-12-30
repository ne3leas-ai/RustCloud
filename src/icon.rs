use eframe::egui::IconData;

/// Generates a crisp SoundCloud orange rounded-square icon with a white cloud + bars mark
/// in pure Rust (zero external PNG assets required, works identically on Windows & Linux).
pub fn build_app_icon() -> IconData {
    let size = 64usize;
    let rgba = render_soundcloud_icon_rgba(size);
    IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}

pub fn render_soundcloud_icon_rgba(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let s = size as f32;
    let r_corner = s * 0.22;

    let sdf_rounded_rect = |px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32| -> f32 {
        let qx = (px - cx).abs() - hw + r;
        let qy = (py - cy).abs() - hh + r;
        let ox = qx.max(0.0);
        let oy = qy.max(0.0);
        (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
    };

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let nx = px / s;
            let ny = py / s;

            let bg_d = sdf_rounded_rect(px, py, s * 0.5, s * 0.5, s * 0.48, s * 0.48, r_corner);
            let bg_a = (0.5 - bg_d).clamp(0.0, 1.0);
            if bg_a <= 0.001 {
                continue;
            }

            // Signature SoundCloud orange vertical gradient (#FF8A00 -> #FF4500 -> #E63200)
            let t = ny.clamp(0.0, 1.0);
            let mut cr = 255.0 - 22.0 * t * t;
            let mut cg = 132.0 * (1.0 - t) + 54.0 * t;
            let mut cb = 8.0 * (1.0 - t);

            // Subtle top glass sheen
            if ny < 0.35 {
                let sheen = (1.0 - ny / 0.35) * 0.14;
                cr = cr * (1.0 - sheen) + 255.0 * sheen;
                cg = cg * (1.0 - sheen) + 255.0 * sheen;
                cb = cb * (1.0 - sheen) + 255.0 * sheen;
            }

            // White SoundCloud logo mark (bars on left + cloud silhouette on right)
            let base_y = 0.675_f32;
            let mut logo_d = 10.0_f32;

            // Left sound bars
            for &(bx, bh) in &[
                (0.165_f32, 0.125_f32),
                (0.230, 0.215),
                (0.295, 0.190),
                (0.360, 0.285),
                (0.425, 0.315),
            ] {
                let d = sdf_rounded_rect(px, py, bx * s, (base_y - bh * 0.5) * s, 0.019 * s, bh * 0.5 * s, 0.017 * s);
                logo_d = logo_d.min(d);
            }

            // Right solid cloud body + 3 overlapping domes
            let body = sdf_rounded_rect(px, py, 0.665 * s, 0.575 * s, 0.185 * s, 0.100 * s, 0.075 * s);
            let c1 = ((nx - 0.585).powi(2) + (ny - 0.455).powi(2)).sqrt() * s - 0.150 * s;
            let c2 = ((nx - 0.745).powi(2) + (ny - 0.560).powi(2)).sqrt() * s - 0.115 * s;
            let c3 = ((nx - 0.500).powi(2) + (ny - 0.555).powi(2)).sqrt() * s - 0.095 * s;
            let cloud_d = body.min(c1).min(c2).min(c3);
            logo_d = logo_d.min(cloud_d);

            // Soft drop shadow behind white mark
            let sh_a = (0.5 - (logo_d - 1.2)).clamp(0.0, 1.0) * 0.18;
            cr *= 1.0 - sh_a;
            cg *= 1.0 - sh_a;
            cb *= 1.0 - sh_a;

            let logo_a = (0.5 - logo_d).clamp(0.0, 1.0);
            cr = cr * (1.0 - logo_a) + 255.0 * logo_a;
            cg = cg * (1.0 - logo_a) + 255.0 * logo_a;
            cb = cb * (1.0 - logo_a) + 255.0 * logo_a;

            let idx = (y * size + x) * 4;
            out[idx] = cr.clamp(0.0, 255.0) as u8;
            out[idx + 1] = cg.clamp(0.0, 255.0) as u8;
            out[idx + 2] = cb.clamp(0.0, 255.0) as u8;
            out[idx + 3] = (bg_a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }

    out
}
