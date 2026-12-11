//! Icon in the macOS menu bar: a click brings the app to the front,
//! the right-click menu offers "Öffnen" and "Beenden".

use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::i18n::{self, Lang};
use crate::icon;

const SIZE: u32 = 44; // 22 pt at 2x

pub struct Tray {
    icon: TrayIcon,
    last: [f32; 3],
    /// Info lines: open tasks today / week / month / someday.
    count_items: [MenuItem; 4],
    counts: Option<([usize; 4], Lang)>,
    open_item: MenuItem,
    quit_item: MenuItem,
}

fn count_labels() -> [&'static str; 4] {
    if i18n::en() {
        ["Today", "Week", "Month", "Anytime"]
    } else {
        ["Heute", "Woche", "Monat", "Irgendwann"]
    }
}

fn count_text(label: &str, n: usize) -> String {
    let word = match (i18n::en(), n == 1) {
        (true, true) => "task",
        (true, false) => "tasks",
        (false, true) => "Aufgabe",
        (false, false) => "Aufgaben",
    };
    format!("{label}: {n} {word}")
}

fn open_text() -> &'static str {
    i18n::t("Circle-ToDo öffnen", "Open Circle-ToDo")
}

fn quit_text() -> &'static str {
    i18n::t("Beenden", "Quit")
}

fn make_icon(fracs: [f32; 3]) -> Option<Icon> {
    Icon::from_rgba(icon::render(SIZE, fracs, true), SIZE, SIZE).ok()
}

impl Tray {
    pub fn new(ctx: &egui::Context, fracs: [f32; 3]) -> Option<Tray> {
        let open = MenuItem::new(open_text(), true, None);
        let quit = MenuItem::new(quit_text(), true, None);
        let count_items: [MenuItem; 4] =
            count_labels().map(|l| MenuItem::new(count_text(l, 0), false, None));
        let menu = Menu::new();
        for item in &count_items {
            menu.append(item).ok()?;
        }
        menu.append(&PredefinedMenuItem::separator()).ok()?;
        menu.append(&open).ok()?;
        menu.append(&PredefinedMenuItem::separator()).ok()?;
        menu.append(&quit).ok()?;

        let (open_id, quit_id) = (open.id().clone(), quit.id().clone());
        let c = ctx.clone();
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            if e.id == open_id {
                show_app();
                c.request_repaint();
            } else if e.id == quit_id {
                // Every change is already saved in the database.
                std::process::exit(0);
            }
        }));
        let c = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show_app();
                c.request_repaint();
            }
        }));

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(concat!("Circle-ToDo ", env!("CARGO_PKG_VERSION")))
            .with_icon(make_icon(fracs)?)
            .with_icon_as_template(true)
            .build()
            .ok()?;
        Some(Tray { icon, last: fracs, count_items, counts: None, open_item: open, quit_item: quit })
    }

    /// Show the number of open tasks per zone in the menu and the tooltip.
    pub fn set_counts(&mut self, counts: [usize; 4]) {
        let lang = i18n::get();
        if self.counts == Some((counts, lang)) {
            return;
        }
        self.counts = Some((counts, lang));
        self.open_item.set_text(open_text());
        self.quit_item.set_text(quit_text());
        let lines: Vec<String> = count_labels()
            .iter()
            .zip(counts.iter())
            .map(|(l, n)| count_text(l, *n))
            .collect();
        for (item, line) in self.count_items.iter().zip(lines.iter()) {
            item.set_text(line);
        }
        let _ = self.icon.set_tooltip(Some(format!("Circle-ToDo\n{}", lines.join("\n"))));
    }

    /// Redraw the progress arcs when they changed noticeably.
    pub fn update(&mut self, fracs: [f32; 3]) {
        let changed = self.last.iter().zip(fracs.iter()).any(|(a, b)| (a - b).abs() > 0.004);
        if changed {
            if let Some(i) = make_icon(fracs) {
                let _ = self.icon.set_icon_with_as_template(Some(i), true);
                self.last = fracs;
            }
        }
    }
}

/// Bring the app (and its window) to the front, also when hidden or minimised.
#[allow(deprecated, unused_unsafe)]
pub fn show_app() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    unsafe {
        app.unhide(None);
        for w in app.windows().iter() {
            if w.isMiniaturized() {
                w.deminiaturize(None);
            }
        }
        app.activateIgnoringOtherApps(true);
    }
}

/// Hide the app; it stays reachable from the menu bar icon and the Dock.
#[allow(unused_unsafe)]
pub fn hide_app() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    unsafe {
        app.hide(None);
    }
}
