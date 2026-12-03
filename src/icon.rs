//! The app icon, drawn in code: three rings (day, week, month) with progress arcs.

/// `fracs` = progress of day, week and month (0..1).
/// `template`: black-only picture for the macOS menu bar (the system tints it);
/// otherwise a coloured picture on a dark round tile (window / Dock icon).
pub fn render(size: u32, fracs: [f32; 3], template: bool) -> Vec<u8> {
    let s = size as f32;
    let c = s / 2.0;
    let mut px = vec![0u8; (size * size * 4) as usize];
    // Radii relative to half the size.
    let (rings, thick, dot) = if template {
        ([0.40, 0.66, 0.92], 0.13, 0.17)
    } else {
        ([0.30, 0.48, 0.66], 0.075, 0.12)
    };
    let tile = Rgba(28, 34, 54, 255);
    let faint = Rgba(110, 128, 180, 255);
    let arc = Rgba(255, 160, 72, 255);
    let center = Rgba(232, 72, 72, 255);

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            let d = (dx * dx + dy * dy).sqrt() / c;
            // Angle from the top, clockwise, 0..1.
            let mut a = dx.atan2(-dy) / std::f32::consts::TAU;
            if a < 0.0 {
                a += 1.0;
            }
            let aa = 1.5 / s; // anti-aliasing width in relative units
            let mut out = Rgba(0, 0, 0, 0);
            if !template {
                let cov = ((0.98 - d) / aa).clamp(0.0, 1.0);
                out = blend(out, tile, cov);
            }
            for (i, r) in rings.iter().enumerate() {
                let cov = ((thick / 2.0 - (d - r).abs()) / aa + 0.5).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let on_arc = a <= fracs[i];
                let col = if template {
                    Rgba(0, 0, 0, if on_arc { 255 } else { 90 })
                } else if on_arc {
                    arc
                } else {
                    faint
                };
                let alpha = if template { 1.0 } else if on_arc { 1.0 } else { 0.45 };
                out = blend(out, col, cov * alpha);
            }
            let cov = ((dot - d) / aa + 0.5).clamp(0.0, 1.0);
            if cov > 0.0 {
                let col = if template { Rgba(0, 0, 0, 255) } else { center };
                out = blend(out, col, cov);
            }
            let i = ((y * size + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[out.0, out.1, out.2, out.3]);
        }
    }
    px
}

#[derive(Clone, Copy)]
struct Rgba(u8, u8, u8, u8);

/// Paint `top` over `under` with extra coverage `k`.
fn blend(under: Rgba, top: Rgba, k: f32) -> Rgba {
    let ta = top.3 as f32 / 255.0 * k;
    let ua = under.3 as f32 / 255.0;
    let oa = ta + ua * (1.0 - ta);
    if oa <= 0.0 {
        return Rgba(0, 0, 0, 0);
    }
    let mix = |t: u8, u: u8| ((t as f32 * ta + u as f32 * ua * (1.0 - ta)) / oa).round() as u8;
    Rgba(
        mix(top.0, under.0),
        mix(top.1, under.1),
        mix(top.2, under.2),
        (oa * 255.0).round() as u8,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn renders_icons() {
        let a = super::render(44, [0.2, 0.5, 0.8], true);
        let b = super::render(256, [0.2, 0.5, 0.8], false);
        assert_eq!(a.len(), 44 * 44 * 4);
        assert!(a.chunks(4).any(|p| p[3] > 200));
        // Optional: save for a visual check.
        if let Ok(dir) = std::env::var("CIRCLE_TODO_ICON_OUT") {
            image::RgbaImage::from_raw(44, 44, a).unwrap().save(format!("{dir}/tray.png")).unwrap();
            image::RgbaImage::from_raw(256, 256, b).unwrap().save(format!("{dir}/app.png")).unwrap();
        }
    }
}
