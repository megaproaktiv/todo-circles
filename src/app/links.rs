//! Links of a task: files, folders and web addresses dragged onto a circle open the
//! resource itself; e-mails (e.g. from Outlook) are saved as a local copy that can be
//! read (not edited) in the app. Links open from the right-click menu or the task window.

use egui::{Color32, Pos2, RichText};

use super::{Action, App, Geometry};
use crate::dnd::{self, DropItem, HoverKind};
use crate::i18n;
use crate::model::{EventCopy, MailCopy, ResKind, Resource};
use crate::tf;

/// Where a drop lands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DropTarget {
    /// The open task window (also a task that isn't saved yet).
    Editor,
    /// The completion-note area of the open task window: e-mails go to the completion.
    DoneNote,
    Task(i64),
}

pub fn kind_label(k: ResKind) -> &'static str {
    match k {
        ResKind::File => i18n::t("Datei", "File"),
        ResKind::Folder => i18n::t("Ordner", "Folder"),
        ResKind::Url => i18n::t("Web", "Web"),
        ResKind::Mail => i18n::t("E-Mail", "E-mail"),
        ResKind::Event => i18n::t("Termin", "Event"),
    }
}

fn kind_color(k: ResKind) -> Color32 {
    match k {
        ResKind::File => Color32::from_rgb(90, 140, 220),
        ResKind::Folder => Color32::from_rgb(200, 150, 60),
        ResKind::Url => Color32::from_rgb(60, 170, 150),
        ResKind::Mail => Color32::from_rgb(170, 110, 210),
        ResKind::Event => Color32::from_rgb(220, 100, 90),
    }
}

/// Small coloured chip with the kind of link.
pub fn kind_chip(ui: &mut egui::Ui, k: ResKind) {
    egui::Frame::new()
        .fill(kind_color(k).gamma_multiply(0.85))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(kind_label(k)).small().color(Color32::WHITE));
        });
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// Safe, short file name part.
fn sanitize(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' })
        .take(60)
        .collect();
    let t = t.trim().trim_matches('.').to_string();
    if t.is_empty() {
        "datei".into()
    } else {
        t
    }
}

fn copy_into(dir_name: &str, src: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let dir = crate::db::Db::data_dir().join(dir_name);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut dest = dir.join(format!("{stamp}-{}", sanitize(&file_name(src))));
    let mut n = 1;
    while dest.exists() {
        dest = dir.join(format!("{stamp}-{n}-{}", sanitize(&file_name(src))));
        n += 1;
    }
    std::fs::copy(src, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Removes the temporary folder a promised file was written to.
fn clean_drop_folder(p: &std::path::Path) {
    let root = dnd::drop_root();
    if let Some(parent) = p.parent() {
        if parent.starts_with(&root) && parent != root {
            let _ = std::fs::remove_dir_all(parent);
        }
    }
}

/// Reads an .eml file and keeps a local copy of it.
pub fn mail_resource(path: &std::path::Path) -> Result<Resource, String> {
    let raw = std::fs::read(path).map_err(|e| e.to_string())?;
    let mail = crate::mail::parse_eml(&raw);
    let copy = copy_into("mails", path)?;
    dnd::log(&format!(
        "Mail gespeichert: {} Zeichen Text, {} Anhänge weggelassen",
        mail.body.chars().count(),
        mail.attachments.len()
    ));
    let title = if mail.subject.trim().is_empty() {
        path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        mail.subject.trim().to_string()
    };
    Ok(Resource {
        kind: ResKind::Mail,
        target: copy.to_string_lossy().into_owned(),
        title,
        added: crate::model::now().timestamp(),
        mail: Some(mail),
        event: None,
    })
}

fn is_ics(p: &std::path::Path) -> bool {
    p.extension().map(|e| e.eq_ignore_ascii_case("ics") || e.eq_ignore_ascii_case("vcs")).unwrap_or(false)
}

/// Reads an appointment from calendar data; kept as data, not as a file link.
pub fn event_resource(path: &std::path::Path, hint: Option<&str>) -> Result<Resource, String> {
    let raw = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    let today = crate::model::now().date_naive();
    let ev = crate::ics::parse(&text, hint, today)
        .ok_or_else(|| i18n::t("Kein Termin in den Kalenderdaten gefunden.", "No appointment found in the calendar data.").to_string())?;
    dnd::log(&format!("Termin übernommen{}", if ev.series.is_some() { " (Serie, ein Termin)" } else { "" }));
    let title = if ev.title.is_empty() {
        path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        ev.title.clone()
    };
    Ok(Resource {
        kind: ResKind::Event,
        target: String::new(),
        title,
        added: crate::model::now().timestamp(),
        mail: None,
        event: Some(ev),
    })
}

/// "Do 03.12.2026 · 14:05–14:55" (or "ganztägig").
pub fn event_when(e: &EventCopy) -> String {
    use chrono::{Datelike, TimeZone};
    let Some(start) = chrono::Local.timestamp_opt(e.start, 0).single() else { return String::new() };
    let day = format!(
        "{} {}",
        crate::model::weekdays_short()[start.weekday().num_days_from_monday() as usize],
        start.format("%d.%m.%Y")
    );
    if e.all_day {
        return format!("{day} · {}", i18n::t("ganztägig", "all day"));
    }
    let end = e.end.and_then(|t| chrono::Local.timestamp_opt(t, 0).single());
    match end {
        Some(end) if end.date_naive() == start.date_naive() => format!("{day} · {}–{}", start.format("%H:%M"), end.format("%H:%M")),
        Some(end) => format!("{day} {} – {}", start.format("%H:%M"), end.format("%d.%m.%Y %H:%M")),
        None => format!("{day} · {}", start.format("%H:%M")),
    }
}

fn is_eml(p: &std::path::Path) -> bool {
    p.extension().map(|e| e.eq_ignore_ascii_case("eml")).unwrap_or(false)
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    rest.split(['/', '?', '#']).next().unwrap_or(rest).to_string()
}

/// Turns one dropped thing into a link.
fn make_resource(item: DropItem) -> Result<Resource, String> {
    let now = crate::model::now().timestamp();
    match item {
        DropItem::Path(p) => {
            if is_eml(&p) {
                return mail_resource(&p);
            }
            if is_ics(&p) {
                return event_resource(&p, None);
            }
            let kind = if p.is_dir() { ResKind::Folder } else { ResKind::File };
            Ok(Resource { kind, title: file_name(&p), target: p.to_string_lossy().into_owned(), added: now, mail: None, event: None })
        }
        DropItem::Url { url, title } => {
            let title = if title.trim().is_empty() { host_of(&url) } else { title.trim().to_string() };
            Ok(Resource { kind: ResKind::Url, target: url, title, added: now, mail: None, event: None })
        }
        DropItem::Promised(p) => {
            let r = if is_eml(&p) {
                mail_resource(&p)
            } else if is_ics(&p) {
                event_resource(&p, dnd::hint_for(&p).as_deref())
            } else {
                // Only a temporary file: keep a copy of our own.
                copy_into("dateien", &p).map(|copy| Resource {
                    kind: ResKind::File,
                    title: file_name(&p),
                    target: copy.to_string_lossy().into_owned(),
                    added: now,
                    mail: None,
                    event: None,
                })
            };
            clean_drop_folder(&p);
            r
        }
        DropItem::Failed(msg) => Err(msg),
    }
}

pub(super) fn same(a: &Resource, b: &Resource) -> bool {
    match (&a.mail, &b.mail, &a.event, &b.event) {
        (Some(x), Some(y), _, _) => x.subject == y.subject && x.date == y.date && x.from == y.from,
        (_, _, Some(x), Some(y)) => x.title == y.title && x.start == y.start,
        _ => a.kind == b.kind && a.target == b.target,
    }
}

/// Opens a file, folder or web address with the system's own app.
pub fn open_external(target: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(target).spawn().map(|_| ()).map_err(|e| e.to_string())
}

impl App {
    fn drop_target(&self, p: Pos2) -> Option<DropTarget> {
        if self.editor.as_ref().map(|e| !e.is_new).unwrap_or(false) && self.done_note_rect.map(|r| r.expand(6.0).contains(p)).unwrap_or(false) {
            return Some(DropTarget::DoneNote);
        }
        if self.editor.is_some() && self.editor_rect.map(|r| r.contains(p)).unwrap_or(false) {
            return Some(DropTarget::Editor);
        }
        if self.settings.view != crate::model::View::Circles {
            return None;
        }
        let geo = Geometry { center: self.last_geo.0, radius: self.last_geo.1 };
        self.hit_test(&geo, p, crate::model::now().timestamp()).map(DropTarget::Task)
    }

    /// Hooks up dragging into the window and takes what was dropped since the last frame.
    pub(super) fn poll_drops(&mut self, ctx: &egui::Context, now_s: f64) {
        // Picture checks never take drops (CIRCLE_TODO_DND_TEST=1 hooks it up anyway, for testing).
        if (self.screenshot.is_some() && std::env::var("CIRCLE_TODO_DND_TEST").is_err()) || self.rec.is_some() {
            return;
        }
        if !self.dnd_ready {
            self.dnd_ready = dnd::install(ctx);
        }
        let zoom = ctx.zoom_factor().max(0.1);
        let to_pos = |(x, y): (f32, f32)| Pos2::new(x / zoom, y / zoom);
        self.drop_hover = dnd::hover().map(|h| (to_pos(h.pos), h.kind, self.drop_target(to_pos(h.pos))));
        for ev in dnd::take() {
            let target = self.drop_target(to_pos(ev.pos));
            if ev.pending > 0 {
                self.toast(i18n::t("E-Mail wird übernommen …", "Taking over the e-mail …"), now_s);
            }
            for item in ev.items {
                let promised = matches!(item, DropItem::Promised(_));
                if target.is_none() {
                    let mail_or_event = match &item {
                        DropItem::Path(p) | DropItem::Promised(p) => is_eml(p) || is_ics(p),
                        _ => false,
                    };
                    if let (true, Some((scope, np))) = (mail_or_event, self.free_zone(to_pos(ev.pos))) {
                        match make_resource(item) {
                            Ok(res) => self.task_from_drop(res, scope, np, now_s),
                            Err(msg) => self.toast(tf!("Nicht übernommen: {}", "Not taken over: {}", msg), now_s),
                        }
                        continue;
                    }
                }
                let Some(target) = target else {
                    if let DropItem::Promised(p) = &item {
                        clean_drop_folder(p);
                    }
                    self.toast(
                        i18n::t(
                            "Zum Verknüpfen auf einen Kreis oder ins Aufgaben-Fenster ziehen.",
                            "Drop it onto a circle or into the task window to link it.",
                        ),
                        now_s,
                    );
                    continue;
                };
                match make_resource(item) {
                    Ok(res) => {
                        // An appointment shows its data right away.
                        if res.kind == ResKind::Event {
                            self.event_view = Some(res.clone());
                        }
                        // Only e-mails belong to the completion; anything else is a normal link.
                        let target = if target == DropTarget::DoneNote && res.kind != ResKind::Mail { DropTarget::Editor } else { target };
                        self.attach(target, res, now_s)
                    }
                    Err(msg) => {
                        dnd::log(&format!("Nicht übernommen: {msg}"));
                        let text = if promised {
                            tf!("E-Mail nicht übernommen: {}", "E-mail not taken over: {}", msg)
                        } else {
                            tf!("Nicht übernommen: {}", "Not taken over: {}", msg)
                        };
                        self.toast(text, now_s);
                    }
                }
            }
        }
    }

    /// Free space of today's or this week's ring (not a circle, slot or the task window).
    pub(super) fn free_zone(&self, p: Pos2) -> Option<(crate::model::Scope, egui::Vec2)> {
        use crate::model::Scope;
        if self.settings.view != crate::model::View::Circles || self.drop_target(p).is_some() {
            return None;
        }
        if self.editor.is_some() {
            return None;
        }
        let geo = Geometry { center: self.last_geo.0, radius: self.last_geo.1 };
        let np = geo.to_norm(p);
        if np.length() > 1.0 || crate::model::slot_at(np).is_some() || crate::model::at_sub_slot(np) {
            return None;
        }
        match Scope::from_distance(np.length()) {
            s @ (Scope::Daily | Scope::Weekly) => Some((s, np)),
            _ => None,
        }
    }

    /// A new task from a dropped e-mail or appointment, linked to it.
    fn task_from_drop(&mut self, res: Resource, scope: crate::model::Scope, pos: egui::Vec2, now_s: f64) {
        use chrono::{Datelike, TimeZone, Timelike};
        use crate::model::{Scope, Task};
        let mut t = Task::new(scope);
        t.level = self.settings.current_level;
        t.title = res.title.clone();
        if let Some(m) = &res.mail {
            t.summary = tf!("E-Mail von {}", "E-mail from {}", m.from);
        }
        if let Some(e) = &res.event {
            t.summary = if e.location.is_empty() { event_when(e) } else { format!("{} · {}", event_when(e), e.location) };
            // An appointment today or later this week becomes the due time.
            if let Some(start) = chrono::Local.timestamp_opt(e.start, 0).single() {
                let today = crate::model::now().date_naive();
                let day = start.date_naive();
                match scope {
                    Scope::Daily if day == today => t.due = crate::model::local_ts(day, start.hour()),
                    Scope::Weekly if day >= today && day.iso_week() == today.iso_week() => {
                        t.due = crate::model::local_ts(day, self.settings.work_end_hour)
                    }
                    _ => {}
                }
            }
        }
        t.detail = detail_from(&res);
        t.resources.push(res);
        self.push_undo(tf!("„{}“ angelegt", "“{}” created", t.title));
        t.id = self.db.insert(&t);
        let id = t.id;
        let title = t.title.clone();
        self.tasks.push(t);
        self.place_in_zone(id, scope, Some(pos));
        self.toast(tf!("Neue Aufgabe „{}“ – Strg+Z nimmt sie zurück", "New task “{}” – Ctrl+Z takes it back", title), now_s);
        self.apply(super::Action::Open(id), now_s);
    }

    fn attach(&mut self, target: DropTarget, res: Resource, now_s: f64) {
        let id = match target {
            DropTarget::DoneNote => {
                self.attach_done_mail(res, now_s);
                return;
            }
            DropTarget::Task(id) => id,
            DropTarget::Editor => match self.editor.as_mut() {
                Some(ed) if ed.is_new => {
                    let msg = if ed.task.resources.iter().any(|r| same(r, &res)) {
                        i18n::t("Schon verknüpft.", "Already linked.").to_string()
                    } else {
                        let title = res.title.clone();
                        ed.task.resources.push(res);
                        tf!("Verknüpft: {}", "Linked: {}", title)
                    };
                    self.toast(msg, now_s);
                    return;
                }
                Some(ed) => ed.task.id,
                None => return,
            },
        };
        // A subtask's links belong to the top main task above it.
        let id = self.root_of(id);
        let Some(task) = self.tasks.iter().find(|t| t.id == id) else { return };
        if task.resources.iter().any(|r| same(r, &res)) {
            self.toast(i18n::t("Schon verknüpft.", "Already linked."), now_s);
            return;
        }
        let task_title = Self::short_title(task);
        self.push_undo(i18n::t("Link hinzugefügt", "Link added"));
        let title = res.title.clone();
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            t.resources.push(res);
            self.db.update(t);
        }
        self.sync_editor_resources();
        self.toast(tf!("„{}“ verknüpft mit „{}“", "“{}” linked to “{}”", title, task_title), now_s);
    }

    /// An e-mail dropped onto the completion note of the open task: stored right away.
    fn attach_done_mail(&mut self, res: Resource, now_s: f64) {
        let Some(id) = self.editor.as_ref().filter(|e| !e.is_new).map(|e| e.task.id) else { return };
        let Some(task) = self.tasks.iter().find(|t| t.id == id) else { return };
        if task.done_mails.iter().any(|r| same(r, &res)) {
            self.toast(i18n::t("Diese E-Mail hängt schon an der Erledigung.", "This e-mail is already attached to the completion."), now_s);
            return;
        }
        self.push_undo(i18n::t("E-Mail zur Erledigung", "E-mail for the completion"));
        let title = res.title.clone();
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            t.done_mails.push(res);
            self.db.update(t);
        }
        self.sync_editor_resources();
        self.toast(tf!("E-Mail „{}“ an die Erledigung gehängt", "E-mail “{}” attached to the completion", title), now_s);
    }

    pub(super) fn remove_done_mail(&mut self, id: i64, index: usize, now_s: f64) {
        let Some(title) = self.task(id).and_then(|t| t.done_mails.get(index)).map(|r| r.title.clone()) else { return };
        self.push_undo(tf!("E-Mail „{}“ entfernt", "E-mail “{}” removed", title));
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            t.done_mails.remove(index);
            self.db.update(t);
        }
        self.sync_editor_resources();
        self.toast(
            tf!("E-Mail „{}“ entfernt – Strg+Z holt sie zurück", "E-mail “{}” removed – Ctrl+Z brings it back", title),
            now_s,
        );
    }

    /// The open task window shows the stored links of its task.
    pub(super) fn sync_editor_resources(&mut self) {
        if let Some(ed) = self.editor.as_mut().filter(|e| !e.is_new) {
            if let Some(t) = self.tasks.iter().find(|t| t.id == ed.task.id) {
                ed.task.resources = t.resources.clone();
                ed.task.done_mails = t.done_mails.clone();
            }
        }
    }

    pub(super) fn remove_resource(&mut self, id: i64, index: usize, now_s: f64) {
        if let Some(ed) = self.editor.as_mut().filter(|e| e.is_new && id == 0) {
            if index < ed.task.resources.len() {
                ed.task.resources.remove(index);
            }
            return;
        }
        let Some(title) = self.task(id).and_then(|t| t.resources.get(index)).map(|r| r.title.clone()) else { return };
        self.push_undo(tf!("Link „{}“ entfernt", "Link “{}” removed", title));
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            t.resources.remove(index);
            self.db.update(t);
        }
        self.sync_editor_resources();
        self.toast(
            tf!("Link „{}“ entfernt – Strg+Z holt ihn zurück", "Link “{}” removed – Ctrl+Z brings it back", title),
            now_s,
        );
    }

    pub(super) fn open_resource(&mut self, res: Resource, now_s: f64) {
        match res.kind {
            ResKind::Mail => self.mail_view = Some(res),
            ResKind::Event => self.event_view = Some(res),
            ResKind::File | ResKind::Folder if !std::path::Path::new(&res.target).exists() => {
                self.toast(tf!("Nicht gefunden: {}", "Not found: {}", res.target), now_s);
            }
            _ => {
                if let Err(e) = open_external(&res.target) {
                    self.toast(tf!("Öffnen fehlgeschlagen: {e}", "Opening failed: {e}"), now_s);
                }
            }
        }
    }

    /// Hint next to the pointer while something is dragged over the window.
    pub(super) fn drop_hint(&self, ctx: &egui::Context) {
        let Some((pos, kind, target)) = self.drop_hover else { return };
        let what = match kind {
            HoverKind::Mail => i18n::t("E-Mail", "E-mail"),
            HoverKind::Files => i18n::t("Datei/Ordner", "File/folder"),
            HoverKind::Link => i18n::t("Link", "Link"),
            HoverKind::Other => i18n::t("Element", "Item"),
        };
        let text = match target {
            Some(DropTarget::Editor) => tf!("{} an diese Aufgabe hängen", "Attach {} to this task", what),
            Some(DropTarget::DoneNote) => match kind {
                HoverKind::Mail | HoverKind::Other => tf!("{} an die Erledigung hängen", "Attach {} to the completion", what),
                _ => tf!("{} an diese Aufgabe hängen", "Attach {} to this task", what),
            },
            Some(DropTarget::Task(id)) => {
                let title = self.task(id).map(Self::short_title).unwrap_or_default();
                tf!("{} an „{}“ hängen", "Attach {} to “{}”", what, title)
            }
            None => match self.free_zone(pos) {
                Some((scope, _)) if matches!(kind, HoverKind::Mail | HoverKind::Other) => {
                    tf!("Neue Aufgabe ({}) aus {}", "New task ({}) from {}", scope.label(), what)
                }
                _ => i18n::t("Auf einen Kreis ziehen", "Drop onto a circle").to_string(),
            },
        };
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("drop_hint")));
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(13.0), Color32::WHITE);
        let rect = egui::Rect::from_min_size(pos + egui::vec2(16.0, 14.0), galley.size()).expand(6.0);
        let fill = if target.is_some() { Color32::from_rgb(40, 110, 70) } else { Color32::from_rgb(70, 74, 90) };
        painter.rect_filled(rect, 6.0, fill);
        painter.galley(rect.min + egui::vec2(6.0, 6.0), galley, Color32::WHITE);
    }

    /// Earlier versions linked a dropped appointment as an .ics file: turn those into appointments.
    pub(super) fn convert_ics_links(&mut self) {
        for i in 0..self.tasks.len() {
            let mut changed = false;
            for r in self.tasks[i].resources.iter_mut() {
                let p = std::path::PathBuf::from(&r.target);
                if r.kind == ResKind::File && is_ics(&p) {
                    if let Ok(mut ev) = event_resource(&p, None) {
                        ev.added = r.added;
                        *r = ev;
                        changed = true;
                    }
                }
            }
            if changed {
                self.db.update(&self.tasks[i]);
            }
        }
    }

    /// Read-only view of an appointment.
    pub(super) fn event_window(&mut self, ctx: &egui::Context, now_s: f64) {
        let Some(res) = self.event_view.clone() else { return };
        let ev = res.event.clone().unwrap_or_default();
        let title = if ev.title.is_empty() { res.title.clone() } else { ev.title.clone() };
        let mut open = true;
        let mut close = false;
        let mut copied = false;
        viewer_modal(ctx, "event_view", &title, [560.0, 520.0], &mut open, |ui| {
                ui.horizontal(|ui| {
                    kind_chip(ui, ResKind::Event);
                    ui.label(RichText::new(event_when(&ev)).size(16.0).strong());
                });
                if let Some(s) = &ev.series {
                    ui.label(
                        RichText::new(tf!(
                            "Aus einer Serie ({}) – hier als einzelner Termin",
                            "From a series ({}) – kept as a single appointment",
                            s
                        ))
                        .small()
                        .weak(),
                    );
                }
                ui.add_space(4.0);
                egui::Grid::new("event_head").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    if !ev.location.is_empty() {
                        ui.label(RichText::new(i18n::t("Ort", "Location")).weak());
                        ui.add(egui::Label::new(ev.location.as_str()).selectable(true).wrap());
                        ui.end_row();
                    }
                    if !ev.organizer.is_empty() {
                        ui.label(RichText::new(i18n::t("Organisator", "Organiser")).weak());
                        ui.add(egui::Label::new(ev.organizer.as_str()).selectable(true));
                        ui.end_row();
                    }
                    if !ev.attendees.is_empty() {
                        ui.label(RichText::new(i18n::t("Teilnehmer", "Attendees")).weak());
                        let list: String = ev.attendees.iter().map(|a| format!("  - {a}")).collect::<Vec<_>>().join("\n");
                        ui.add(egui::Label::new(list).selectable(true));
                        ui.end_row();
                    }
                });
                if !ev.description.is_empty() {
                    ui.separator();
                    let h = (ui.available_height() - 40.0).max(80.0);
                    egui::ScrollArea::vertical().max_height(h).auto_shrink([false, true]).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(&ev.description).size(13.0)).selectable(true).wrap());
                    });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(i18n::t("Text kopieren", "Copy text")).clicked() {
                        let mut t = format!("{title}\n{}", event_when(&ev));
                        if !ev.location.is_empty() {
                            t.push_str(&format!("\n{}: {}", i18n::t("Ort", "Location"), ev.location));
                        }
                        if !ev.attendees.is_empty() {
                            t.push_str(&format!("\n{}:\n", i18n::t("Teilnehmer", "Attendees")));
                            t.push_str(&ev.attendees.iter().map(|a| format!("  - {a}")).collect::<Vec<_>>().join("\n"));
                        }
                        if !ev.description.is_empty() {
                            t.push_str("\n\n");
                            t.push_str(&ev.description);
                        }
                        ctx.copy_text(t);
                        copied = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(i18n::t("Schließen", "Close")).clicked() {
                            close = true;
                        }
                        ui.label(RichText::new(i18n::t("nur lesen", "read only")).small().weak());
                    });
                });
            });
        if copied {
            self.toast(i18n::t("Text kopiert.", "Text copied."), now_s);
        }
        if !open || close {
            self.event_view = None;
        }
    }

    /// Read-only view of a saved e-mail.
    pub(super) fn mail_window(&mut self, ctx: &egui::Context, now_s: f64) {
        let Some(res) = self.mail_view.clone() else { return };
        let mail = res.mail.clone().unwrap_or_else(|| MailCopy { subject: res.title.clone(), ..Default::default() });
        let mut open = true;
        let mut close = false;
        let mut toast: Option<String> = None;
        let heading = if mail.subject.is_empty() { res.title.clone() } else { mail.subject.clone() };
        viewer_modal(ctx, "mail_view", &heading, [680.0, 640.0], &mut open, |ui| {
                egui::Grid::new("mail_head").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                    for (label, value) in [
                        (i18n::t("Von", "From"), &mail.from),
                        (i18n::t("An", "To"), &mail.to),
                        (i18n::t("Cc", "Cc"), &mail.cc),
                        (i18n::t("Datum", "Date"), &mail.date),
                    ] {
                        if value.trim().is_empty() {
                            continue;
                        }
                        ui.label(RichText::new(label).weak());
                        ui.add(egui::Label::new(value.as_str()).selectable(true).wrap());
                        ui.end_row();
                    }
                });
                if !mail.attachments.is_empty() {
                    ui.label(
                        RichText::new(tf!(
                            "Anhänge nicht gespeichert: {}",
                            "Attachments not kept: {}",
                            mail.attachments.join(", ")
                        ))
                        .small()
                        .weak(),
                    );
                }
                ui.separator();
                let h = (ui.available_height() - 40.0).max(120.0);
                egui::ScrollArea::vertical().max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                    let body = if mail.body.is_empty() { i18n::t("(kein Text)", "(no text)").to_string() } else { mail.body.clone() };
                    ui.add(egui::Label::new(RichText::new(body).size(13.5)).selectable(true).wrap());
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(i18n::t("Text kopieren", "Copy text")).clicked() {
                        ctx.copy_text(format!(
                            "{}\n{}: {}\n{}: {}\n{}: {}\n\n{}",
                            mail.subject,
                            i18n::t("Von", "From"),
                            mail.from,
                            i18n::t("An", "To"),
                            mail.to,
                            i18n::t("Datum", "Date"),
                            mail.date,
                            mail.body
                        ));
                        toast = Some(i18n::t("Text kopiert.", "Text copied.").into());
                    }
                    let has_copy = std::path::Path::new(&res.target).is_file();
                    if ui
                        .add_enabled(has_copy, egui::Button::new(i18n::t("In Mail-App öffnen", "Open in mail app")))
                        .on_hover_text(i18n::t("Öffnet die gespeicherte Kopie", "Opens the saved copy"))
                        .clicked()
                    {
                        if let Err(e) = open_external(&res.target) {
                            toast = Some(tf!("Öffnen fehlgeschlagen: {e}", "Opening failed: {e}"));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(i18n::t("Schließen", "Close")).clicked() {
                            close = true;
                        }
                        ui.label(RichText::new(i18n::t("nur lesen", "read only")).small().weak());
                    });
                });
            });
        if let Some(t) = toast {
            self.toast(t, now_s);
        }
        if !open || close {
            self.mail_view = None;
        }
    }
}

/// A small chain: the sign for "link".
pub fn paint_chain(painter: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let st = egui::Stroke::new((s * 0.42).clamp(1.1, 1.8), color);
    painter.circle_stroke(c + egui::vec2(-s * 0.62, s * 0.62), s, st);
    painter.circle_stroke(c + egui::vec2(s * 0.62, -s * 0.62), s, st);
}

/// A subtask shown in its main task's links list.
pub struct SubRow {
    pub id: i64,
    pub title: String,
}

fn sub_chip(ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(Color32::from_rgb(70, 160, 90))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(RichText::new("Sub").small().color(Color32::WHITE));
        });
}

/// The details of a task made from an e-mail or appointment: its content, like an attachment
/// you can read right in the task window.
pub fn detail_from(res: &Resource) -> String {
    let mut lines: Vec<String> = Vec::new();
    if let Some(m) = &res.mail {
        for (label, value) in [
            (i18n::t("Von", "From"), &m.from),
            (i18n::t("An", "To"), &m.to),
            (i18n::t("Cc", "Cc"), &m.cc),
            (i18n::t("Datum", "Date"), &m.date),
            (i18n::t("Betreff", "Subject"), &m.subject),
        ] {
            if !value.trim().is_empty() {
                lines.push(format!("{label}: {}", value.trim()));
            }
        }
        if !m.attachments.is_empty() {
            lines.push(tf!("Anhänge (nicht gespeichert): {}", "Attachments (not kept): {}", m.attachments.join(", ")));
        }
        if !m.body.trim().is_empty() {
            lines.push(String::new());
            lines.push(m.body.trim().to_string());
        }
    }
    if let Some(e) = &res.event {
        lines.push(format!("{}: {}", i18n::t("Termin", "Appointment"), event_when(e)));
        if let Some(sr) = &e.series {
            lines.push(format!("{}: {sr}", i18n::t("Serie", "Series")));
        }
        if !e.location.is_empty() {
            lines.push(format!("{}: {}", i18n::t("Ort", "Location"), e.location));
        }
        if !e.organizer.is_empty() {
            lines.push(format!("{}: {}", i18n::t("Organisator", "Organiser"), e.organizer));
        }
        if !e.attendees.is_empty() {
            lines.push(format!("{}:", i18n::t("Teilnehmer", "Attendees")));
            lines.extend(e.attendees.iter().map(|a| format!("  - {a}")));
        }
        if !e.description.trim().is_empty() {
            lines.push(String::new());
            lines.push(e.description.trim().to_string());
        }
    }
    lines.join("\n")
}

/// One row: chip, clickable title taking the free room, then `buttons` small buttons.
fn row_title(ui: &mut egui::Ui, title: &str, hover: String, buttons: usize) -> bool {
    let sp = ui.spacing().item_spacing.x;
    let title_w = (ui.available_width() - buttons as f32 * (26.0 + sp) - sp - 2.0).max(60.0);
    let mut clicked = false;
    ui.allocate_ui_with_layout(egui::vec2(title_w, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(title_w);
        let link_col = ui.visuals().hyperlink_color;
        let resp = ui
            .add(egui::Label::new(RichText::new(title).color(link_col)).truncate().sense(egui::Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover);
        clicked = resp.clicked();
    });
    clicked
}

fn small_icon_button(ui: &mut egui::Ui, text: &str, color: Color32, hover: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(15.0).strong().color(color)).min_size(egui::vec2(26.0, 22.0)))
        .on_hover_text(hover)
}

/// E-mails of a task's completion: subject (click to read), sender and date, and in the
/// task window a button to remove one (undoable).
pub fn done_mails_section(ui: &mut egui::Ui, mails: &[Resource], task_id: i64, readonly: bool, actions: &mut Vec<Action>) {
    ui.vertical(|ui| {
        for (i, r) in mails.iter().enumerate() {
            ui.horizontal(|ui| {
                kind_chip(ui, ResKind::Mail);
                let hover = match &r.mail {
                    Some(m) => tf!("Von {} · {} – klicken zum Lesen", "From {} · {} – click to read", m.from, m.date),
                    None => i18n::t("Klicken zum Lesen", "Click to read").to_string(),
                };
                if row_title(ui, &r.title, hover, if readonly { 0 } else { 1 }) {
                    actions.push(Action::OpenResource(r.clone()));
                }
                if !readonly
                    && small_icon_button(
                        ui,
                        "×",
                        Color32::from_rgb(255, 130, 130),
                        i18n::t("E-Mail entfernen (Strg+Z holt sie zurück)", "Remove e-mail (Ctrl+Z brings it back)"),
                    )
                    .clicked()
                {
                    actions.push(Action::RemoveDoneMail(task_id, i));
                }
            });
        }
    });
}

/// The links block of the task window: links (open, remove) and, for a main task, its open
/// subtasks (open, done, delete). `readonly` shows a main task's links inside a subtask.
#[allow(clippy::too_many_arguments)]
pub fn links_section(
    ui: &mut egui::Ui,
    resources: &[Resource],
    task_id: i64,
    readonly: bool,
    subs: &[SubRow],
    actions: &mut Vec<Action>,
    rects: &mut Vec<(&'static str, egui::Rect)>,
) {
    if resources.is_empty() && subs.is_empty() {
        let hint = if readonly {
            i18n::t("Der Haupttask hat keine Links.", "The main task has no links.")
        } else {
            i18n::t(
                "Dateien, Ordner, Web-Links oder E-Mails (z. B. aus Outlook) hierher oder auf den Kreis ziehen.",
                "Drag files, folders, web links or e-mails (e.g. from Outlook) here or onto the circle.",
            )
        };
        ui.label(RichText::new(hint).small().weak());
        return;
    }
    ui.vertical(|ui| {
        for (i, r) in resources.iter().enumerate() {
            ui.horizontal(|ui| {
                kind_chip(ui, r.kind);
                let hover = match r.kind {
                    ResKind::Mail => i18n::t("Klicken zum Lesen", "Click to read").to_string(),
                    ResKind::Event => r.event.as_ref().map(event_when).unwrap_or_default(),
                    _ => r.target.clone(),
                };
                if row_title(ui, &r.title, hover, if readonly { 0 } else { 1 }) {
                    actions.push(Action::OpenResource(r.clone()));
                }
                if !readonly {
                    let x = small_icon_button(
                        ui,
                        "×",
                        Color32::from_rgb(255, 130, 130),
                        i18n::t("Link entfernen (Strg+Z holt ihn zurück)", "Remove link (Ctrl+Z brings it back)"),
                    );
                    if i == 0 {
                        rects.push(("link_remove_0", x.rect));
                    }
                    if x.clicked() {
                        actions.push(Action::RemoveResource(task_id, i));
                    }
                }
            });
        }
        for (i, s) in subs.iter().enumerate() {
            ui.horizontal(|ui| {
                sub_chip(ui);
                let hover = i18n::t("Teilaufgabe – klicken zum Öffnen", "Subtask – click to open").to_string();
                if row_title(ui, &s.title, hover, 2) {
                    actions.push(Action::SaveEditor);
                    actions.push(Action::Open(s.id));
                }
                let done = small_icon_button(
                    ui,
                    "✔",
                    Color32::from_rgb(130, 220, 140),
                    i18n::t("Erledigt (danach nur noch im Verlauf)", "Done (then only in the history)"),
                );
                if i == 0 {
                    rects.push(("sub_done_0", done.rect));
                }
                if done.clicked() {
                    actions.push(Action::Complete(s.id));
                }
                let x = small_icon_button(
                    ui,
                    "×",
                    Color32::from_rgb(255, 130, 130),
                    i18n::t("Teilaufgabe löschen (Strg+Z holt sie zurück)", "Delete subtask (Ctrl+Z brings it back)"),
                );
                if x.clicked() {
                    actions.push(Action::Delete(s.id));
                }
            });
        }
        if !readonly {
            ui.label(RichText::new(i18n::t("Weitere hierher oder auf den Kreis ziehen.", "Drag more here or onto the circle.")).small().weak());
        }
    });
}

/// A read-only view on top of everything (also on top of the task window).
fn viewer_modal(ctx: &egui::Context, id: &str, title: &str, size: [f32; 2], open: &mut bool, add: impl FnOnce(&mut egui::Ui)) {
    let screen = ctx.screen_rect();
    let w = size[0].min(screen.width() - 48.0).max(280.0);
    let h = size[1].min(screen.height() - 48.0).max(240.0);
    let frame = egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::same(14)).corner_radius(10);
    let resp = egui::Modal::new(egui::Id::new(id)).frame(frame).show(ctx, |ui| {
        ui.set_width(w);
        ui.set_max_height(h);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(title).size(17.0).strong()).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("×").size(18.0)).frame(false)).on_hover_text("Esc").clicked() {
                    *open = false;
                }
            });
        });
        ui.separator();
        add(ui);
    });
    if resp.should_close() {
        *open = false;
    }
}
