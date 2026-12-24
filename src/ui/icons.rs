use crate::icon_engine::BgraImage;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiIcon {
    Plus,
    Close,
    Search,
    Play,
    Pin,
    Trash,
    Grid2,
    Grid3,
    Folder,
    Preview,
    Check,
    Sun,
    Moon,
}

/// Renders a crisp, anti-aliased SDF vector glyph (Fluent System / Phosphor 1.5px stroke style)
/// at `size`x`size` pixels in straight-alpha BGRA with the given color.
pub fn render_ui_icon(icon: UiIcon, color: D2D1_COLOR_F, size: u32) -> BgraImage {
    let mut img = BgraImage::blank(size, size);
    let r = (color.r * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (color.g * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (color.b * 255.0).round().clamp(0.0, 255.0) as u8;
    let base_a = color.a.clamp(0.0, 1.0);

    // Work in a normalized 16x16 logical viewBox so stroke widths stay uniform across every icon
    let scale = 16.0 / size as f32;
    let aa = scale * 0.85;

    for py in 0..size {
        let y = (py as f32 + 0.5) * scale;
        for px in 0..size {
            let x = (px as f32 + 0.5) * scale;
            let dist = eval_icon_sdf(icon, x, y);
            let cov = (0.5 - dist / aa).clamp(0.0, 1.0);
            if cov > 0.002 {
                let idx = ((py * size + px) * 4) as usize;
                img.data[idx] = b;
                img.data[idx + 1] = g;
                img.data[idx + 2] = r;
                img.data[idx + 3] = (cov * base_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    img
}

/// Returns signed distance (negative = inside stroke/shape) in a 16x16 logical coordinate space.
fn eval_icon_sdf(icon: UiIcon, x: f32, y: f32) -> f32 {
    let sw = 0.68; // ~1.36px stroke in 16px viewBox (clean Fluent regular weight)
    match icon {
        UiIcon::Plus => {
            let h = sd_segment(x, y, 3.2, 8.0, 12.8, 8.0) - sw;
            let v = sd_segment(x, y, 8.0, 3.2, 8.0, 12.8) - sw;
            h.min(v)
        }
        UiIcon::Close => {
            let d1 = sd_segment(x, y, 4.2, 4.2, 11.8, 11.8) - sw;
            let d2 = sd_segment(x, y, 11.8, 4.2, 4.2, 11.8) - sw;
            d1.min(d2)
        }
        UiIcon::Search => {
            let ring = (sd_circle(x, y, 6.8, 6.8, 4.2)).abs() - sw;
            let handle = sd_segment(x, y, 10.0, 10.0, 13.4, 13.4) - (sw * 1.08);
            ring.min(handle)
        }
        UiIcon::Play => {
            // Crisp rounded right-pointing play triangle
            sd_triangle(x, y, (4.8, 3.3), (12.6, 8.0), (4.8, 12.7)) - 0.55
        }
        UiIcon::Pin => {
            // Minimal geometric pushpin (angled 45 deg, Fluent style)
            let head = sd_segment(x, y, 8.8, 2.8, 13.2, 7.2) - sw;
            let body1 = sd_segment(x, y, 9.6, 3.6, 6.4, 6.8) - sw;
            let body2 = sd_segment(x, y, 12.4, 6.4, 9.2, 9.6) - sw;
            let guard = sd_segment(x, y, 5.2, 6.0, 10.0, 10.8) - sw;
            let needle = sd_segment(x, y, 7.2, 8.8, 3.0, 13.0) - (sw * 0.92);
            head.min(body1).min(body2).min(guard).min(needle)
        }
        UiIcon::Trash => {
            let top_bar = sd_segment(x, y, 3.0, 4.5, 13.0, 4.5) - sw;
            let handle = sd_segment(x, y, 6.3, 2.8, 9.7, 2.8) - sw;
            let h_l = sd_segment(x, y, 6.3, 2.8, 6.0, 4.5) - (sw * 0.85);
            let h_r = sd_segment(x, y, 9.7, 2.8, 10.0, 4.5) - (sw * 0.85);
            let body = (sd_rounded_box(x, y, 8.0, 9.0, 3.7, 4.2, 1.1)).abs() - (sw * 0.9);
            let slat1 = sd_segment(x, y, 6.7, 7.1, 6.7, 11.1) - (sw * 0.78);
            let slat2 = sd_segment(x, y, 9.3, 7.1, 9.3, 11.1) - (sw * 0.78);
            // Clip top edge of body where it meets top_bar cleanly
            let clean_body = body.max(4.5 - y);
            top_bar
                .min(handle)
                .min(h_l)
                .min(h_r)
                .min(clean_body)
                .min(slat1)
                .min(slat2)
        }
        UiIcon::Grid2 => {
            let mut d = 1e9f32;
            for r in 0..2 {
                for c in 0..2 {
                    let cx = 5.2 + c as f32 * 5.6;
                    let cy = 5.2 + r as f32 * 5.6;
                    let sq = (sd_rounded_box(x, y, cx, cy, 2.1, 2.1, 0.7)).abs() - (sw * 0.85);
                    d = d.min(sq);
                }
            }
            d
        }
        UiIcon::Grid3 => {
            let mut d = 1e9f32;
            for r in 0..3 {
                for c in 0..3 {
                    let cx = 3.8 + c as f32 * 4.2;
                    let cy = 3.8 + r as f32 * 4.2;
                    let sq = sd_rounded_box(x, y, cx, cy, 1.15, 1.15, 0.4);
                    d = d.min(sq);
                }
            }
            d
        }
        UiIcon::Folder => {
            // Minimal Fluent folder outline
            let body = (sd_rounded_box(x, y, 8.0, 9.1, 5.4, 3.7, 1.2)).abs() - (sw * 0.9);
            let tab = sd_segment(x, y, 3.2, 5.2, 6.3, 5.2) - sw;
            let tab_l = sd_segment(x, y, 2.6, 6.3, 3.2, 5.2) - sw;
            let tab_r = sd_segment(x, y, 6.3, 5.2, 7.5, 6.0) - sw;
            body.min(tab).min(tab_l).min(tab_r)
        }
        UiIcon::Preview => {
            // Mini popup flyout floating over taskbar line
            let win = (sd_rounded_box(x, y, 8.0, 6.8, 4.6, 3.6, 1.1)).abs() - (sw * 0.9);
            let bar = sd_segment(x, y, 3.2, 13.0, 12.8, 13.0) - sw;
            let dot1 = sd_circle(x, y, 6.2, 6.8, 0.85);
            let dot2 = sd_circle(x, y, 9.8, 6.8, 0.85);
            win.min(bar).min(dot1).min(dot2)
        }
        UiIcon::Check => {
            let a = sd_segment(x, y, 3.5, 8.4, 6.7, 11.6) - sw;
            let b = sd_segment(x, y, 6.7, 11.6, 12.7, 4.8) - sw;
            a.min(b)
        }
        UiIcon::Sun => {
            let ring = (sd_circle(x, y, 8.0, 8.0, 2.7)).abs() - sw;
            let mut d = ring;
            for k in 0..8 {
                let angle = (k as f32) * std::f32::consts::FRAC_PI_4;
                let ca = angle.cos();
                let sa = angle.sin();
                let ray = sd_segment(
                    x,
                    y,
                    8.0 + 4.7 * ca,
                    8.0 + 4.7 * sa,
                    8.0 + 6.4 * ca,
                    8.0 + 6.4 * sa,
                ) - (sw * 0.9);
                d = d.min(ray);
            }
            d
        }
        UiIcon::Moon => {
            let outer = sd_circle(x, y, 8.2, 8.2, 4.9);
            let cutout = sd_circle(x, y, 10.6, 5.8, 4.0);
            let crescent = outer.max(-cutout);
            crescent.abs() - sw
        }
    }
}

#[inline]
fn sd_circle(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> f32 {
    (x - cx).hypot(y - cy) - r
}

#[inline]
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 1e-6 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (pax - bax * h).hypot(pay - bay * h)
}

#[inline]
fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let dx = (px - cx).abs() - (hw - r);
    let dy = (py - cy).abs() - (hh - r);
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
}

fn sd_triangle(px: f32, py: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    let d1 = sd_segment(px, py, a.0, a.1, b.0, b.1);
    let d2 = sd_segment(px, py, b.0, b.1, c.0, c.1);
    let d3 = sd_segment(px, py, c.0, c.1, a.0, a.1);
    let d = d1.min(d2).min(d3);

    let s1 = (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0);
    let s2 = (c.0 - b.0) * (py - b.1) - (c.1 - b.1) * (px - b.1);
    let s3 = (a.0 - c.0) * (py - c.1) - (a.1 - c.1) * (px - c.1);
    let inside = (s1 >= 0.0 && s2 >= 0.0 && s3 >= 0.0) || (s1 <= 0.0 && s2 <= 0.0 && s3 <= 0.0);
    if inside {
        -d
    } else {
        d
    }
}
