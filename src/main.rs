// Windows: no console window next to the app in release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod db;
mod dnd;
mod i18n;
mod icon;
mod ics;
mod mail;
mod model;
#[cfg(target_os = "macos")]
mod tray;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let screenshot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    // Demo recording: plays a scripted walkthrough and saves every frame.
    let record = args
        .iter()
        .position(|a| a == "--record")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    // Packaging helper: write the app icon as PNGs (for the macOS .icns file) and exit.
    if let Some(dir) = args
        .iter()
        .position(|a| a == "--write-icons")
        .and_then(|i| args.get(i + 1))
    {
        write_icons(std::path::Path::new(dir));
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(concat!("Circle-ToDo ", env!("CARGO_PKG_VERSION")))
        .with_inner_size([1180.0, 860.0])
        .with_min_inner_size([640.0, 520.0])
        .with_icon(std::sync::Arc::new(app::window_icon(app::progress_fracs(
            &model::Settings::default(),
        ))));
    let mut options = eframe::NativeOptions::default();

    // Picture checks at another window size: CIRCLE_TODO_SHOT_SIZE=900x640.
    if screenshot.is_some() {
        if let Some((w, h)) = std::env::var("CIRCLE_TODO_SHOT_SIZE").ok().and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
        }) {
            viewport = viewport.with_inner_size([w, h]);
        }
    }
    if screenshot.is_some() || record.is_some() {
        // Open without taking focus so a check never disturbs the person.
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
        #[cfg(target_os = "macos")]
        {
            options.event_loop_builder = Some(Box::new(|builder| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    options.viewport = viewport;

    eframe::run_native(
        "Circle-ToDo",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, screenshot, record)))),
    )
}

/// Icon set in the layout `iconutil` expects (icon_SIZExSIZE[@2x].png).
fn write_icons(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    let fracs = [0.35, 0.6, 0.8];
    for base in [16u32, 32, 128, 256, 512] {
        for scale in [1u32, 2] {
            let px = base * scale;
            let name = if scale == 1 {
                format!("icon_{base}x{base}.png")
            } else {
                format!("icon_{base}x{base}@2x.png")
            };
            let rgba = icon::render(px, fracs, false);
            if let Some(img) = image::RgbaImage::from_raw(px, px, rgba) {
                if let Err(e) = img.save(dir.join(name)) {
                    eprintln!("icon: {e}");
                }
            }
        }
    }
}
