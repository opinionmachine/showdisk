//! Raster pie chart and sixel output.

use anyhow::Context;
use icy_sixel::SixelImage;
use std::f32::consts::PI;
use std::io::{self, IsTerminal};
use tiny_skia::{
    Color, FillRule, Paint, PathBuilder, Pixmap, Transform,
};

const ANSI_RESET: &str = "\x1b[0m";
const ANSI_BYTES: &str = "\x1b[38;2;145;145;155m";

pub struct Slice {
    pub label: String,
    pub bytes: u64,
    pub color: [u8; 3],
}

pub fn render_chart(
    title: &str,
    total: u64,
    free: u64,
    mut slices: Vec<Slice>,
    other_used: u64,
    size: u32,
    include_free: bool,
) -> anyhow::Result<String> {
    let w = size.max(120);
    let h = size.max(120);
    let mut pixmap = Pixmap::new(w, h).context("pixmap")?;
    pixmap.fill(Color::from_rgba8(24, 24, 28, 255));

    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    let margin = w as f32 * 0.08;
    let r = (w as f32 / 2.0 - margin).max(8.0);

    if total == 0 {
        let sixel = pixmap_to_sixel(&pixmap)?;
        return Ok(format!("{}\n{}", title, sixel));
    }

    if other_used > 0 {
        slices.push(Slice {
            label: "Other".into(),
            bytes: other_used,
            color: [120, 120, 128],
        });
    }
    if include_free {
        slices.push(Slice {
            label: "Free".into(),
            bytes: free,
            color: [200, 200, 210],
        });
    }

    let sum: u128 = slices.iter().map(|s| s.bytes as u128).sum();
    let total128 = total as u128;
    if sum == 0 || total128 == 0 {
        let sixel = pixmap_to_sixel(&pixmap)?;
        return Ok(format!("{}\n{}", title, sixel));
    }

    let mut t = -PI / 2.0;
    for s in &slices {
        let frac = (s.bytes as f64 / total128 as f64).min(1.0) as f32;
        if frac <= 0.0 {
            continue;
        }
        let dt = frac * 2.0 * PI;
        let t_end = t + dt;
        let path = wedge_path(cx, cy, r, t, t_end);
        let mut paint = Paint::default();
        let [r, g, b] = s.color;
        paint.set_color_rgba8(r, g, b, 255);
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        t = t_end;
    }

    let sixel = pixmap_to_sixel(&pixmap)?;
    let color_legend = io::stdout().is_terminal();
    let mut legend = String::new();
    legend.push_str(title);
    legend.push('\n');
    for s in slices.iter().filter(|s| s.bytes > 0) {
        if color_legend {
            let fg = readable_label_rgb(s.color);
            legend.push_str(&format!(
                "  {}{:>8}{}  {}{}{}\n",
                ANSI_BYTES,
                format_bytes(s.bytes),
                ANSI_RESET,
                ansi_truecolor_fg(fg),
                s.label,
                ANSI_RESET
            ));
        } else {
            legend.push_str(&format!(
                "  {:>8}  {}\n",
                format_bytes(s.bytes),
                s.label
            ));
        }
    }
    legend.push_str(&sixel);
    Ok(legend)
}

fn ansi_truecolor_fg([r, g, b]: [u8; 3]) -> String {
    format!("\x1b[38;2;{r};{g};{b}m")
}

fn readable_label_rgb(c: [u8; 3]) -> [u8; 3] {
    let l = relative_luminance_srgb(c);
    if l < 0.22 {
        mix_rgb(c, [235, 235, 242], 0.55)
    } else if l > 0.88 {
        mix_rgb(c, [40, 40, 48], 0.22)
    } else {
        c
    }
}

fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        ((1.0 - t) * a[0] as f32 + t * b[0] as f32).round() as u8,
        ((1.0 - t) * a[1] as f32 + t * b[1] as f32).round() as u8,
        ((1.0 - t) * a[2] as f32 + t * b[2] as f32).round() as u8,
    ]
}

fn relative_luminance_srgb([r, g, b]: [u8; 3]) -> f32 {
    fn channel(u: u8) -> f32 {
        let c = u as f32 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    let r = channel(r);
    let g = channel(g);
    let b = channel(b);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn wedge_path(cx: f32, cy: f32, r: f32, start: f32, end: f32) -> tiny_skia::Path {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy);
    let steps = (((end - start).abs() * r).ceil() as usize).clamp(8, 256);
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        let t = start + (end - start) * u;
        pb.line_to(cx + r * t.cos(), cy + r * t.sin());
    }
    pb.close();
    pb.finish().unwrap()
}

fn pixmap_to_sixel(pixmap: &Pixmap) -> anyhow::Result<String> {
    let w = pixmap.width();
    let h = pixmap.height();
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let p = pixmap.pixel(x, y).unwrap();
            let c = p.demultiply();
            rgba.push(c.red());
            rgba.push(c.green());
            rgba.push(c.blue());
            rgba.push(c.alpha());
        }
    }
    let img = SixelImage::from_rgba(rgba, w as usize, h as usize);
    let s = img.encode().map_err(|e| anyhow::anyhow!("{}", e))?;
    Ok(s)
}

pub fn format_bytes(n: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    const TB: u64 = GB * 1024;
    if n >= TB {
        format!("{:.2} TiB", n as f64 / TB as f64)
    } else if n >= GB {
        format!("{:.2} GiB", n as f64 / GB as f64)
    } else if n >= MB {
        format!("{:.2} MiB", n as f64 / MB as f64)
    } else if n >= KB {
        format!("{:.2} KiB", n as f64 / KB as f64)
    } else {
        format!("{} B", n)
    }
}

pub fn hsl_slice_colors(n: usize) -> Vec<[u8; 3]> {
    (0..n)
        .map(|i| {
            let h = (i as f32 / n.max(1) as f32) * 360.0;
            hsl_to_rgb(h, 0.55, 0.55)
        })
        .collect()
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (rp, gp, bp) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [
        ((rp + m) * 255.0) as u8,
        ((gp + m) * 255.0) as u8,
        ((bp + m) * 255.0) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_label_lightens_very_dark() {
        let dark = [20u8, 22, 30];
        let adj = readable_label_rgb(dark);
        assert!(relative_luminance_srgb(adj) > relative_luminance_srgb(dark));
    }
}
