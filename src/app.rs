//! The window: concentric zones with floating task bubbles, the task editor,
//! menus, settings, undo and the screenshot mode.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

use chrono::{Datelike, Local, TimeZone, Timelike};
use egui::{
    Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2,
};

use crate::db::{self, Db};
use crate::i18n::{self, Lang};
use crate::tf;
use crate::model::{
    day_progress, effective_urgency, format_due, format_ts, growth_factor, is_overdue, is_workday,
    local_date, local_ts, month_progress, short_due, week_progress, weekdays_short, month_names, importance_base_radius, urgency_color, urgency_text_color, Scope,
    mark_key, scope_load, slot_at, slot_of, size_weight, sizes_for, Period, Settings, SIZE_NAMES, Task, View, importance_labels, urgency_labels, MARK_COLORS, MARK_LABEL_MAX,
};

mod burndown;
mod tracking;
mod links;
mod demo;

const UNDO_DEPTH: usize = 5;
/// Links shown right in the right-click menu; more go into a "Links" submenu.
const LINKS_IN_MENU: usize = 5;

const BG: Color32 = Color32::from_rgb(16, 20, 31);
const ZONE_FILL: [Color32; 4] = [
    Color32::from_rgb(46, 58, 92),
    Color32::from_rgb(38, 48, 76),
    Color32::from_rgb(31, 39, 62),
    Color32::from_rgb(25, 31, 49),
];
const ZONE_LINE: Color32 = Color32::from_rgb(88, 104, 150);
const LABEL: Color32 = Color32::from_rgb(160, 174, 210);
/// Colours of the level buttons (first, second, third level).
const LEVEL_COLORS: [Color32; 3] =
    [Color32::from_rgb(64, 140, 230), Color32::from_rgb(230, 140, 60), Color32::from_rgb(150, 110, 220)];
const ACCENT: Color32 = Color32::from_rgb(255, 160, 72);

/// Small random number generator (xorshift), enough for wandering bubbles.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn f32(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Where a bubble is on screen. Positions are relative to the centre,
/// in units of the outermost ring radius, so resizing keeps the layout.
#[derive(Clone, Copy)]
struct Body {
    pos: Vec2,
    heading: f32,
    speed: f32,
}

struct Editor {
    task: Task,
    is_new: bool,
    pos: Vec2,
    focus_title: bool,
    /// Put the keyboard into the completion note (opened via "Erledigt" without a note).
    focus_note: bool,
    screen_pos: Pos2,
}

/// An entry of the right-click menu's links.
enum MenuLink {
    Res(crate::model::Resource),
    /// A subtask or a main task: id and label.
    Task(i64, String),
}

struct UndoEntry {
    label: String,
    /// All tasks of all levels before the change.
    snapshot: Vec<Task>,
    /// Time tracking before the change (only kept by changes that touch it, e.g. a new database).
    track: Option<Vec<db::TrackRow>>,
}

/// What "Verlauf löschen" removes: tasks finished today, this week, this month or all.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HistRange {
    Today,
    Week,
    Month,
    All,
}

impl HistRange {
    const ALL: [HistRange; 4] = [HistRange::Today, HistRange::Week, HistRange::Month, HistRange::All];
    fn label(self) -> &'static str {
        match self {
            HistRange::Today => i18n::t("Tag (heute)", "Day (today)"),
            HistRange::Week => i18n::t("Woche (seit Montag)", "Week (since Monday)"),
            HistRange::Month => i18n::t("Monat (seit dem 1.)", "Month (since the 1st)"),
            HistRange::All => i18n::t("Alles", "Everything"),
        }
    }
    /// Finished at or after this time (unix seconds).
    fn since(self) -> i64 {
        use chrono::Datelike;
        let today = crate::model::now().date_naive();
        let day = match self {
            HistRange::Today => today,
            HistRange::Week => today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64),
            HistRange::Month => today.with_day(1).unwrap_or(today),
            HistRange::All => return i64::MIN,
        };
        crate::model::local_ts(day, 0).unwrap_or(i64::MIN)
    }
}

/// The "Verlauf löschen" dialog: chosen range, the random code to type, what was typed.
struct PurgeDialog {
    range: Option<HistRange>,
    code: u16,
    input: String,
}

enum Action {
    Open(i64),
    Create(Vec2),
    SaveEditor,
    CancelEditor,
    Delete(i64),
    /// Mark as done. Needs a completion note: without one the task window opens
    /// with the cursor in the note field instead.
    Complete(i64),
    /// "Erledigt" in the task window: keeps the window's changes and the note, one undo step.
    CompleteEditor,
    Restore(i64),
    Purge(i64),
    SetScope(i64, Scope),
    /// Put a task into a zone's main-task slot (changes its zone if needed).
    Pin(i64, Scope),
    /// Take a task out of its slot; it floats again in the given zone.
    Unpin(i64, Scope),
    /// Show a task of another zone as main task in this zone's slot (task stays where it is).
    Link(i64, Scope),
    /// Remove that link.
    Unlink(i64),
    /// Open a link of a task (file, folder, web address, or show a saved e-mail).
    OpenResource(crate::model::Resource),
    /// Remove a task's link by its position (undoable).
    RemoveResource(i64, usize),
    /// Remove an e-mail from a task's completion by its position (undoable).
    RemoveDoneMail(i64, usize),
    /// Make a subtask of a weekly/monthly task in today's ring, at this position.
    MakeSubtask(i64, Vec2),
    /// Make an existing task (first) a subtask of another one (second), after the fact.
    AttachSubtask(i64, i64),
    /// A task was dragged out of the window: hand it to the system as an appointment
    /// (e.g. for the Outlook calendar), at this pointer position.
    DragOut(i64, Pos2),
    /// Open a task as an appointment in Outlook (or the system's calendar app).
    OpenInCalendar(i64),
    Undo,
    ExportJson,
    ExportDb,
    Import,
    ImportPath(PathBuf),
    BackupNow,
    OpenBackupDir,
    /// Show another level (work / private / …).
    SetLevel(u8),
    /// Move a task (with its subtasks) to another level (undoable).
    MoveToLevel(i64, u8),
    /// Remove a level that has no tasks; the levels after it move up.
    RemoveLevel(u8),
    /// Start with an empty database (only right after a backup; undoable).
    NewDatabase,
    /// Delete the finished tasks of the shown level in this range (undoable).
    PurgeHistory(HistRange),
}

struct Geometry {
    center: Pos2,
    radius: f32,
}

impl Geometry {
    fn to_screen(&self, p: Vec2) -> Pos2 {
        self.center + p * self.radius
    }
    fn to_norm(&self, p: Pos2) -> Vec2 {
        (p - self.center) / self.radius
    }
}

pub struct App {
    db: Db,
    tasks: Vec<Task>,
    settings: Settings,
    bodies: HashMap<i64, Body>,
    rng: Rng,
    undo: VecDeque<UndoEntry>,
    editor: Option<Editor>,
    ctx_target: Option<i64>,
    ctx_pos: Vec2,
    drag: Option<i64>,
    show_settings: bool,
    show_done: bool,
    show_help: bool,
    toast: Option<(String, f64)>,
    last_backup_check: f64,
    last_time: Option<f64>,
    screenshot: Option<PathBuf>,
    screenshot_requested: bool,
    frame: u64,
    db_error: Option<String>,
    #[cfg(target_os = "macos")]
    tray: Option<crate::tray::Tray>,
    last_icon_update: f64,
    quitting: bool,
    /// Demo recording (`--record`), if running.
    rec: Option<demo::Recorder>,
    /// Where some buttons were drawn last frame (used by the demo pointer).
    ui_rects: HashMap<&'static str, Rect>,
    /// Centre and outer radius of the rings last frame.
    last_geo: (Pos2, f32),
    /// Legend line being edited: colour key and text so far.
    legend_edit: Option<(String, String, bool)>,
    /// Colour whose legend line is under the mouse (its bubbles are highlighted).
    legend_hover: Option<[u8; 3]>,
    /// Active legend filters: only bubbles with one of these small-circle colours show.
    mark_filter: Vec<[u8; 3]>,
    /// Page of the history view (10 finished tasks per page).
    history_page: usize,
    /// Where the dragged bubble started (to put it back after linking it to a slot).
    drag_from: Vec2,
    /// A linked main task being dragged out of its slot: (task, slot).
    drag_link: Option<(i64, Scope)>,
    /// Time tracking: stored minutes, unsaved seconds per task, last tick, selected day.
    track: Vec<db::TrackRow>,
    track_residual: HashMap<i64, f64>,
    track_last: Option<f64>,
    track_sel: Option<chrono::NaiveDate>,
    /// Dragging into the window is hooked up (macOS).
    dnd_ready: bool,
    /// Something is being dragged over the window: pointer, kind, where it would land.
    drop_hover: Option<(Pos2, crate::dnd::HoverKind, Option<links::DropTarget>)>,
    /// Task under the mouse last frame: while one is, the circles hold still so its
    /// hover text can be read.
    hover_task: Option<i64>,
    /// The window's zoom (window points per egui point).
    zoom: f32,
    /// Last pointer position while dragging a circle (where a drag out of the window starts).
    last_drag_pos: Option<Pos2>,
    /// How the last drag out of the window ended (the target's drop operation, 0 = none).
    drag_out_result: Option<(usize, bool)>,
    /// The task being dragged out of the window.
    drag_out_task: Option<i64>,
    /// Saved e-mail shown read-only.
    mail_view: Option<crate::model::Resource>,
    /// Appointment shown read-only.
    event_view: Option<crate::model::Resource>,
    /// Where the task window was drawn last frame (drops onto it go to its task).
    editor_rect: Option<Rect>,
    /// The completion-note area of the open task window (e-mails dropped here belong to the completion).
    done_note_rect: Option<Rect>,
    /// Tasks of the other levels (`tasks` holds only the shown level's tasks).
    others: Vec<Task>,
    /// "Verlauf löschen" dialog, when open.
    purge: Option<PurgeDialog>,
    /// "Neue Datenbank" dialog, when open: newest backup and whether nothing changed since.
    new_db: Option<Result<Option<(String, bool)>, String>>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>, record: Option<PathBuf>) -> App {
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
        cc.egui_ctx.style_mut_of(egui::Theme::Dark, |style| {
            style.visuals.window_corner_radius = CornerRadius::same(10);
            style.visuals.panel_fill = Color32::from_rgb(22, 27, 40);
            style.visuals.window_fill = Color32::from_rgb(28, 34, 50);
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(8.0, 4.0);
        });

        let mut db_error = None;
        let rec = record.map(demo::Recorder::new);
        let db = if screenshot.is_some() || rec.is_some() {
            // Picture mode never touches the person's real data.
            Db::open_memory()
        } else {
            match Db::open_default() {
                Ok(db) => db,
                Err(e) => {
                    db_error = Some(e);
                    Db::open_memory()
                }
            }
        };
        if rec.is_some() {
            demo::seed(&db, demo::demo_day());
        } else if screenshot.is_some() {
            seed_demo(&db);
            if std::env::var("CIRCLE_TODO_VIEW").map(|v| v.starts_with("burndown") || v == "history").unwrap_or(false) {
                seed_history(&db);
            }
            if std::env::var("CIRCLE_TODO_VIEW").map(|v| v == "tracking").unwrap_or(false) {
                seed_track(&db);
            }
        }
        let tasks = db.load_tasks();
        let track_rows = db.load_track();
        let settings = db.load_settings();
        i18n::set(settings.language);
        // Picture checks can pick the language: CIRCLE_TODO_LANG=en.
        let mut settings = settings;
        settings.fix_levels();
        // Picture checks of another level: CIRCLE_TODO_SHOT_LEVEL=1.
        if screenshot.is_some() {
            if let Some(l) = std::env::var("CIRCLE_TODO_SHOT_LEVEL").ok().and_then(|v| v.parse::<u8>().ok()) {
                settings.current_level = l;
                settings.fix_levels();
            }
        }
        let (tasks, others): (Vec<Task>, Vec<Task>) = tasks.into_iter().partition(|t| t.level == settings.current_level);
        if screenshot.is_some() && std::env::var("CIRCLE_TODO_LANG").map(|v| v == "en").unwrap_or(false) {
            settings.language = Lang::En;
            i18n::set(Lang::En);
        }
        // The demo video is recorded in English.
        if rec.is_some() {
            settings.language = Lang::En;
            i18n::set(Lang::En);
        }
        // Picture checks of an over-full day: CIRCLE_TODO_SHOT_CAP=<S tasks per day>.
        if screenshot.is_some() {
            if let Some(c) = std::env::var("CIRCLE_TODO_SHOT_CAP").ok().and_then(|v| v.parse::<f32>().ok()) {
                settings.capacity[0] = c;
            }
        }
        // Picture mode: example legend texts (never saved to real data).
        if screenshot.is_some() {
            let en = i18n::en();
            for (m, de, en_t) in [
                (MARK_COLORS[1], "Projekt Phoenix", "Project Phoenix"),
                (MARK_COLORS[3], "Haus & Garten", "Home & garden"),
                (MARK_COLORS[4], "Reisen", "Travel"),
                (MARK_COLORS[0], "Konrad", "Konrad"),
            ] {
                settings.mark_labels.insert(mark_key(m), if en { en_t } else { de }.to_string());
            }
        }
        // Picture checks of the chart: CIRCLE_TODO_VIEW=burndown or burndown:month etc.
        if screenshot.is_some() {
            if let Ok(v) = std::env::var("CIRCLE_TODO_VIEW") {
                if v == "plain" {
                    settings.show_main_slot = false;
                    settings.show_ring_progress = false;
                    settings.show_task_progress = false;
                    settings.show_load = false;
                }
                if v == "tracking" {
                    settings.view = View::Tracking;
                }
                if v == "history" {
                    settings.view = View::History;
                }
                if v.starts_with("burndown") {
                    settings.view = View::Burndown;
                    settings.period = match v.split(':').nth(1) {
                        Some("day") => Period::Day,
                        Some("month") => Period::Month,
                        Some("year") => Period::Year,
                        _ => Period::Week,
                    };
                }
            }
        }
        let screenshot_mode = screenshot.is_some();
        let seed = chrono::Local::now().timestamp_nanos_opt().unwrap_or(12345) as u64 | 1;
        let mut app = App {
            db,
            tasks,
            settings,
            bodies: HashMap::new(),
            rng: Rng(seed ^ 0x9E37_79B9_7F4A_7C15),
            undo: VecDeque::new(),
            editor: None,
            ctx_target: None,
            ctx_pos: Vec2::ZERO,
            drag: None,
            show_settings: screenshot.is_some() && std::env::var("CIRCLE_TODO_SHOT_SETTINGS").is_ok(),
            show_done: false,
            show_help: false,
            toast: None,
            last_backup_check: f64::NEG_INFINITY,
            last_time: None,
            screenshot,
            screenshot_requested: false,
            frame: 0,
            db_error,
            #[cfg(target_os = "macos")]
            tray: None,
            last_icon_update: f64::NEG_INFINITY,
            quitting: false,
            rec,
            ui_rects: HashMap::new(),
            last_geo: (Pos2::ZERO, 1.0),
            legend_edit: std::env::var("CIRCLE_TODO_SHOT_LEGEND_EDIT").ok().filter(|_| screenshot_mode).map(|_| (mark_key(MARK_COLORS[5]), String::from("Steuer 2026"), true)),
            legend_hover: None,
            history_page: 0,
            drag_from: Vec2::ZERO,
            drag_link: None,
            track: track_rows,
            track_residual: HashMap::new(),
            track_last: None,
            track_sel: None,
            dnd_ready: false,
            drop_hover: None,
            mail_view: None,
            last_drag_pos: None,
            zoom: 1.0,
            drag_out_result: None,
            drag_out_task: None,
            hover_task: None,
            event_view: None,
            editor_rect: None,
            done_note_rect: None,
            others,
            purge: if screenshot_mode && std::env::var("CIRCLE_TODO_SHOT_PURGE").is_ok() {
                // CIRCLE_TODO_SHOT_PURGE=typed also fills in the number.
                let typed = std::env::var("CIRCLE_TODO_SHOT_PURGE").map(|v| v == "typed").unwrap_or(false);
                Some(PurgeDialog { range: Some(HistRange::Month), code: 4821, input: if typed { "4821".into() } else { String::new() } })
            } else {
                None
            },
            new_db: None,
            mark_filter: if screenshot_mode && std::env::var("CIRCLE_TODO_SHOT_FILTER").is_ok() {
                vec![MARK_COLORS[1], MARK_COLORS[3]]
            } else {
                Vec::new()
            },
        };
        #[cfg(target_os = "macos")]
        if app.screenshot.is_none() && app.rec.is_none() {
            app.tray = crate::tray::Tray::new(&cc.egui_ctx, progress_fracs(&app.settings));
        }
        app.sync_bodies();
        if app.screenshot.is_none() && app.rec.is_none() {
            app.convert_ics_links();
        }
        app
    }

    // ---------- bubbles ----------

    fn random_in_zone(&mut self, scope: Scope) -> Vec2 {
        let (a, b) = scope.bounds();
        let ang = self.rng.f32() * std::f32::consts::TAU;
        let r = if scope == Scope::Daily {
            b * 0.75 * self.rng.f32().sqrt()
        } else {
            a + (b - a) * (0.3 + 0.4 * self.rng.f32())
        };
        Vec2::angled(ang) * r
    }

    fn new_body(&mut self, pos: Vec2) -> Body {
        Body {
            pos,
            heading: self.rng.f32() * std::f32::consts::TAU,
            speed: 0.012 + 0.012 * self.rng.f32(),
        }
    }

    /// Make sure every open task has a bubble and no bubble is left over.
    fn sync_bodies(&mut self) {
        let ids: Vec<(i64, Scope)> = self
            .tasks
            .iter()
            .filter(|t| !t.done)
            .map(|t| (t.id, t.scope))
            .collect();
        self.bodies.retain(|id, _| ids.iter().any(|(i, _)| i == id));
        for (id, scope) in ids {
            if !self.bodies.contains_key(&id) {
                let p = self.random_in_zone(scope);
                let b = self.new_body(p);
                self.bodies.insert(id, b);
            }
        }
    }

    /// Radius of a task's bubble, in units of the outer radius.
    fn norm_radius(&self, t: &Task, geo_radius: f32, now: i64) -> f32 {
        let scale = (geo_radius / 400.0).clamp(0.55, 1.8);
        let px = importance_base_radius(t.importance) * scale * growth_factor(t, &self.settings, now);
        let (a, b) = t.scope.bounds();
        let max = if t.scope == Scope::Daily { b * 0.5 } else { (b - a) * 0.5 * 0.94 };
        (px / geo_radius).min(max)
    }

    fn step_physics(&mut self, dt: f32, geo_radius: f32, now: i64) {
        let motion = self.settings.motion;
        let list: Vec<(i64, Scope, f32)> = self
            .tasks
            .iter()
            .filter(|t| !t.done && self.visible(t))
            .map(|t| (t.id, t.scope, self.norm_radius(t, geo_radius, now)))
            .collect();
        let pinned: Vec<i64> = self
            .tasks
            .iter()
            .filter(|t| self.settings.show_main_slot && t.pinned && !t.done && slot_of(t.scope).is_some())
            .map(|t| t.id)
            .collect();
        let fixed = |id: i64| pinned.contains(&id);

        // Pinned tasks sit still in their slot.
        let pinned_tasks: Vec<(i64, Scope)> = self
            .tasks
            .iter()
            .filter(|t| fixed(t.id) && Some(t.id) != self.drag)
            .map(|t| (t.id, t.scope))
            .collect();
        for (id, scope) in pinned_tasks {
            if let (Some((c, _)), Some(b)) = (slot_of(scope), self.bodies.get_mut(&id)) {
                b.pos = c;
            }
        }

        // While something is dragged, everything else holds still, so the task it is
        // dropped on doesn't drift away.
        let dragging = self.drag.is_some() || self.drag_link.is_some();
        // Also while the mouse rests on a task, so its hover text stays readable.
        let dragging = dragging || self.hover_task.is_some();

        // Wander.
        for (id, _, _) in &list {
            if dragging || Some(*id) == self.drag || fixed(*id) {
                continue;
            }
            let turn = (self.rng.f32() - 0.5) * 3.0 * dt;
            if let Some(b) = self.bodies.get_mut(id) {
                b.heading += turn;
                b.pos += Vec2::angled(b.heading) * b.speed * motion * dt;
            }
        }

        // Keep bubbles apart.
        for i in 0..list.len() {
            for j in (i + 1)..list.len() {
                let (ia, _, ra) = list[i];
                let (ib, _, rb) = list[j];
                // The dragged bubble passes over the others without pushing them away.
                if Some(ia) == self.drag || Some(ib) == self.drag {
                    continue;
                }
                let (Some(pa), Some(pb)) = (self.bodies.get(&ia).map(|b| b.pos), self.bodies.get(&ib).map(|b| b.pos))
                else {
                    continue;
                };
                let d = pb - pa;
                let dist = d.length();
                let min = ra + rb + 0.006;
                if dist < min {
                    let n = if dist > 1e-5 { d / dist } else { Vec2::angled(self.rng.f32() * 6.28) };
                    let push = (min - dist) * 0.5 * (dt * 8.0).min(1.0);
                    let a_fixed = Some(ia) == self.drag || fixed(ia);
                    let b_fixed = Some(ib) == self.drag || fixed(ib);
                    if let Some(b) = self.bodies.get_mut(&ia) {
                        if !a_fixed {
                            b.pos -= n * push * if b_fixed { 2.0 } else { 1.0 };
                            b.heading = (-n).angle() + (b.heading - (-n).angle()) * 0.5;
                        }
                    }
                    if let Some(b) = self.bodies.get_mut(&ib) {
                        if !b_fixed {
                            b.pos += n * push * if a_fixed { 2.0 } else { 1.0 };
                            b.heading = n.angle() + (b.heading - n.angle()) * 0.5;
                        }
                    }
                }
            }
        }

        // Keep floating bubbles out of the slots (empty or filled).
        let occupants: Vec<(Scope, f32)> = [Scope::Daily, Scope::Weekly, Scope::Monthly]
            .into_iter()
            .map(|s| {
                let r = self
                    .tasks
                    .iter()
                    .find(|t| t.scope == s && fixed(t.id))
                    .map(|t| self.norm_radius(t, geo_radius, now))
                    .unwrap_or(0.0);
                (s, r)
            })
            .collect();
        for (id, _, r) in &list {
            if Some(*id) == self.drag || fixed(*id) {
                continue;
            }
            for (s, occupant) in &occupants {
                let Some((c, sr)) = slot_of(*s) else { continue };
                let keep = sr.max(*occupant) + r + 0.004;
                if let Some(b) = self.bodies.get_mut(id) {
                    let d = b.pos - c;
                    let dist = d.length();
                    if dist < keep {
                        let n = if dist > 1e-5 { d / dist } else { Vec2::new(0.0, 1.0) };
                        b.pos = c + n * keep;
                        b.heading = n.angle();
                    }
                }
            }
        }

        // Nobody sits in the subtask circle.
        {
            let (c, sr) = crate::model::sub_slot();
            for (id, _, r) in &list {
                if Some(*id) == self.drag || fixed(*id) {
                    continue;
                }
                if let Some(b) = self.bodies.get_mut(id) {
                    let d = b.pos - c;
                    let dist = d.length();
                    let keep = sr + r + 0.004;
                    if dist < keep {
                        let n = if dist > 1e-5 { d / dist } else { Vec2::new(0.0, -1.0) };
                        b.pos = c + n * keep;
                        b.heading = n.angle();
                    }
                }
            }
        }

        // Stay inside the own zone.
        for (id, scope, r) in &list {
            if Some(*id) == self.drag || fixed(*id) {
                continue;
            }
            let (a, b) = scope.bounds();
            let mut lo = if *scope == Scope::Daily { 0.0 } else { a + r };
            let mut hi = b - r;
            if lo > hi {
                let mid = (a + b) * 0.5;
                lo = mid;
                hi = mid;
            }
            let rnd = self.rng.f32();
            if let Some(body) = self.bodies.get_mut(id) {
                let d = body.pos.length();
                let dir = if d > 1e-5 { body.pos / d } else { Vec2::angled(rnd * 6.28) };
                if d > hi {
                    body.pos = dir * hi;
                    // Turn back inwards (tangential with a bit of inward).
                    body.heading = (-dir).angle() + (rnd - 0.5) * 2.4;
                } else if d < lo {
                    body.pos = dir * lo;
                    body.heading = dir.angle() + (rnd - 0.5) * 2.4;
                }
            }
        }
    }

    /// The task under `p`, leaving out one task (the one being dragged).
    fn hit_test_except(&self, geo: &Geometry, p: Pos2, now: i64, except: i64) -> Option<i64> {
        let mut best: Option<(i64, f32)> = None;
        for t in self.tasks.iter().filter(|t| !t.done && t.id != except && self.visible(t)) {
            let Some(b) = self.bodies.get(&t.id) else { continue };
            let r = self.norm_radius(t, geo.radius, now) * geo.radius;
            if (geo.to_screen(b.pos) - p).length() <= r.max(8.0) && best.map(|(_, br)| r < br).unwrap_or(true) {
                best = Some((t.id, r));
            }
        }
        best.map(|(id, _)| id)
    }

    /// The main task a dragged task would become a subtask of when dropped on `target`
    /// (a subtask's own main task), or why it can't.
    fn subtask_target(&self, dragged: i64, target: i64) -> Result<i64, String> {
        // Subtasks can have subtasks too (project › weekly part › today's step).
        let main = target;
        if self.is_above(dragged, main) {
            return Err(i18n::t(
                "Sie liegt selbst darüber – das gäbe einen Kreis.",
                "It is above that task itself – that would make a loop.",
            )
            .into());
        }
        if self.task(dragged).and_then(|t| t.parent) == Some(main) {
            return Err(i18n::t("Ist schon ihre Teilaufgabe.", "Already its subtask.").into());
        }
        Ok(main)
    }

    /// The top main task above `id` (`id` itself when it has no main task).
    fn root_of(&self, id: i64) -> i64 {
        let mut cur = id;
        for _ in 0..64 {
            match self.task(cur).and_then(|t| t.parent).filter(|p| self.task(*p).is_some()) {
                Some(p) => cur = p,
                None => break,
            }
        }
        cur
    }

    /// The main tasks above `id`, the top one first (without `id`).
    fn chain_above(&self, id: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let mut cur = id;
        for _ in 0..64 {
            match self.task(cur).and_then(|t| t.parent).filter(|p| self.task(*p).is_some()) {
                Some(p) if !out.contains(&p) => {
                    out.push(p);
                    cur = p;
                }
                _ => break,
            }
        }
        out.reverse();
        out
    }

    /// Whether `a` is `b` or one of the main tasks above `b`.
    fn is_above(&self, a: i64, b: i64) -> bool {
        b == a || self.chain_above(b).contains(&a)
    }

    /// Gives every subtask below `id` (any depth) the colour tag `mark`.
    fn propagate_mark(&mut self, id: i64, mark: Option<[u8; 3]>) {
        let mut todo = vec![id];
        let mut seen = Vec::new();
        while let Some(cur) = todo.pop() {
            if seen.contains(&cur) {
                continue;
            }
            seen.push(cur);
            let kids: Vec<i64> = self.tasks.iter().filter(|t| t.parent == Some(cur)).map(|t| t.id).collect();
            for k in kids {
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == k) {
                    if t.mark != mark {
                        t.mark = mark;
                        self.db.update(t);
                    }
                }
                todo.push(k);
            }
        }
    }

    /// A task as an appointment: title, calendar data, plain text and length in minutes
    /// (S: 15 minutes, everything else: one hour), starting at the next quarter hour.
    fn appointment(t: &Task) -> (String, String, String, i64) {
        let minutes = if t.size == 0 { 15 } else { 60 };
        let start = (crate::model::now().timestamp() + 899) / 900 * 900;
        let mut description = String::new();
        for part in [&t.summary, &t.detail] {
            if !part.trim().is_empty() {
                if !description.is_empty() {
                    description.push_str("\n\n");
                }
                description.push_str(part.trim());
            }
        }
        let title = Self::short_title(t);
        let ics = crate::ics::make_event(&format!("circle-todo-{}-{}@local", t.id, start), &title, &description, start, minutes);
        let text = if description.is_empty() { title.clone() } else { format!("{title}\n\n{description}") };
        (title, ics, text, minutes)
    }

    fn hit_test(&self, geo: &Geometry, p: Pos2, now: i64) -> Option<i64> {
        let mut best: Option<(i64, f32)> = None;
        for t in self.tasks.iter().filter(|t| !t.done && self.visible(t)) {
            let Some(b) = self.bodies.get(&t.id) else { continue };
            let r = self.norm_radius(t, geo.radius, now) * geo.radius;
            let d = (geo.to_screen(b.pos) - p).length();
            if d <= r.max(8.0) {
                // Prefer the smallest bubble under the pointer (drawn on top).
                if best.map(|(_, br)| r < br).unwrap_or(true) {
                    best = Some((t.id, r));
                }
            }
        }
        best.map(|(id, _)| id)
    }

    // ---------- changes (all undoable) ----------

    fn push_undo(&mut self, label: impl Into<String>) {
        self.push_undo_entry(label.into(), None);
    }

    fn push_undo_entry(&mut self, label: String, track: Option<Vec<db::TrackRow>>) {
        self.undo.push_back(UndoEntry { label, snapshot: self.all_tasks(), track });
        while self.undo.len() > UNDO_DEPTH {
            self.undo.pop_front();
        }
    }

    /// Every task of every level, by id.
    fn all_tasks(&self) -> Vec<Task> {
        let mut all: Vec<Task> = self.tasks.iter().chain(self.others.iter()).cloned().collect();
        all.sort_by_key(|t| t.id);
        all
    }

    /// Takes a full task list (all levels) and keeps the shown level's tasks in `tasks`.
    /// Tasks of a level that doesn't exist (e.g. from an import) get that level added.
    fn set_all(&mut self, all: Vec<Task>) {
        let need = all.iter().map(|t| t.level as usize + 1).max().unwrap_or(1).min(crate::model::MAX_LEVELS);
        if self.settings.levels.len() < need {
            while self.settings.levels.len() < need {
                let n = self.settings.levels.len() + 1;
                self.settings.levels.push(tf!("Ebene {}", "Level {}", n));
            }
            self.db.save_settings(&self.settings);
        }
        self.settings.fix_levels();
        let cur = self.settings.current_level;
        let (mine, rest): (Vec<Task>, Vec<Task>) = all.into_iter().partition(|t| t.level == cur);
        self.tasks = mine;
        self.others = rest;
    }

    /// Number of tasks (open and finished) per level.
    fn level_counts(&self) -> Vec<usize> {
        let mut c = vec![0usize; self.settings.levels.len().max(1)];
        for t in self.tasks.iter().chain(self.others.iter()) {
            if let Some(x) = c.get_mut(t.level as usize) {
                *x += 1;
            }
        }
        c
    }

    fn do_undo(&mut self, now_s: f64) {
        let Some(entry) = self.undo.pop_back() else {
            self.toast(i18n::t("Nichts mehr rückgängig zu machen.", "Nothing left to undo."), now_s);
            return;
        };
        if let Err(e) = self.db.replace_all(&entry.snapshot) {
            self.toast(tf!("Speichern fehlgeschlagen: {e}", "Saving failed: {e}"), now_s);
        }
        if let Some(rows) = entry.track {
            if self.db.replace_track(&rows).is_ok() {
                self.track = rows;
            }
        }
        self.set_all(entry.snapshot);
        if let Some(ed) = &self.editor {
            if !ed.is_new && !self.tasks.iter().any(|t| t.id == ed.task.id && !t.done) {
                self.editor = None;
            }
        }
        // Move bubbles whose zone changed back into their zone.
        let moves: Vec<(i64, Scope)> = self.tasks.iter().map(|t| (t.id, t.scope)).collect();
        for (id, scope) in moves {
            if let Some(b) = self.bodies.get(&id).copied() {
                if Scope::from_distance(b.pos.length()) != scope {
                    let p = self.random_in_zone(scope);
                    if let Some(b) = self.bodies.get_mut(&id) {
                        b.pos = p;
                    }
                }
            }
        }
        self.sync_bodies();
        self.sync_editor_resources();
        self.toast(tf!("Rückgängig: {}", "Undone: {}", entry.label), now_s);
    }

    fn toast(&mut self, msg: impl Into<String>, now_s: f64) {
        self.toast = Some((msg.into(), now_s + 4.0));
    }

    fn task(&self, id: i64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    fn short_title(t: &Task) -> String {
        if t.title.trim().is_empty() {
            i18n::t("(ohne Titel)", "(untitled)").into()
        } else {
            t.title.trim().to_string()
        }
    }

    fn place_in_zone(&mut self, id: i64, scope: Scope, preferred: Option<Vec2>) {
        let (a, b) = scope.bounds();
        let p = match preferred {
            Some(p) if Scope::from_distance(p.length()) == scope => p,
            Some(p) if p.length() > 1e-4 => p.normalized() * if scope == Scope::Daily { b * 0.5 } else { (a + b) * 0.5 },
            _ => self.random_in_zone(scope),
        };
        let body = self.new_body(p);
        self.bodies.insert(id, body);
    }

    fn apply(&mut self, action: Action, now_s: f64) {
        let now = crate::model::now().timestamp();
        match action {
            Action::Open(id) => {
                if let Some(t) = self.task(id).cloned() {
                    let pos = self.bodies.get(&id).map(|b| b.pos).unwrap_or(Vec2::ZERO);
                    self.editor = Some(Editor {
                        task: t,
                        is_new: false,
                        pos,
                        focus_title: false,
                        focus_note: false,
                        screen_pos: Pos2::ZERO,
                    });
                }
            }
            Action::Create(pos) => {
                let scope = Scope::from_distance(pos.length());
                let mut task = Task::new(scope);
                task.level = self.settings.current_level;
                self.editor = Some(Editor {
                    task,
                    is_new: true,
                    pos,
                    focus_title: true,
                    focus_note: false,
                    screen_pos: Pos2::ZERO,
                });
            }
            Action::SaveEditor => {
                let Some(ed) = self.editor.take() else { return };
                let mut t = ed.task;
                if t.title.trim().is_empty() {
                    t.title = i18n::t("Neue Aufgabe", "New task").into();
                }
                if !self.visible(&t) {
                    self.toast(
                        i18n::t(
                            "Gespeichert – durch den Filter gerade ausgeblendet",
                            "Saved – hidden by the current filter",
                        ),
                        now_s,
                    );
                }
                if ed.is_new {
                    t.created = now;
                    t.scope_since = now;
                    self.push_undo(tf!("„{}“ angelegt", "“{}” created", Self::short_title(&t)));
                    t.id = self.db.insert(&t);
                    let (id, scope) = (t.id, t.scope);
                    self.tasks.push(t);
                    self.place_in_zone(id, scope, Some(ed.pos));
                } else if let Some(old) = self.task(t.id).cloned() {
                    // Nothing changed: just close (no undo step).
                    if serde_json::to_string(&old).ok() == serde_json::to_string(&t).ok() {
                        return;
                    }
                    if old.scope != t.scope {
                        t.scope_since = now;
                    }
                    self.push_undo(tf!("„{}“ geändert", "“{}” changed", Self::short_title(&t)));
                    self.db.update(&t);
                    let (id, scope, moved) = (t.id, t.scope, old.scope != t.scope);
                    // Subtasks always carry their main task's colour tag.
                    let mark = t.mark;
                    if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == id) {
                        *slot = t;
                    }
                    self.propagate_mark(id, mark);
                    if moved {
                        let pref = self.bodies.get(&id).map(|b| b.pos);
                        self.place_in_zone(id, scope, pref);
                    }
                }
            }
            Action::CancelEditor => self.editor = None,
            Action::Delete(id) => {
                let Some(t) = self.task(id).cloned() else { return };
                self.push_undo(tf!("„{}“ gelöscht", "“{}” deleted", Self::short_title(&t)));
                self.db.delete(id);
                self.tasks.retain(|x| x.id != id);
                self.bodies.remove(&id);
                if self.editor.as_ref().map(|e| e.task.id == id && !e.is_new).unwrap_or(false) {
                    self.editor = None;
                }
                self.toast(
                    tf!("„{}“ gelöscht – Strg+Z holt die Aufgabe zurück.", "“{}” deleted – Ctrl+Z brings it back.", Self::short_title(&t)),
                    now_s,
                );
            }
            Action::Purge(id) => {
                let Some(t) = self.task(id).cloned() else { return };
                self.push_undo(tf!("„{}“ endgültig gelöscht", "“{}” deleted for good", Self::short_title(&t)));
                self.db.delete(id);
                self.tasks.retain(|x| x.id != id);
                self.toast(i18n::t("Endgültig gelöscht – Strg+Z holt sie zurück.", "Deleted for good – Ctrl+Z brings it back."), now_s);
            }
            Action::Complete(id) => {
                let Some(mut t) = self.task(id).cloned() else { return };
                if t.done_note.trim().is_empty() {
                    // No note yet: open the task with the cursor in the note field.
                    if let Some(ed) = self.editor.as_ref() {
                        if !(ed.task.id == id && !ed.is_new) {
                            self.apply(Action::SaveEditor, now_s);
                        }
                    }
                    match self.editor.as_mut() {
                        Some(ed) if ed.task.id == id && !ed.is_new => ed.focus_note = true,
                        _ => {
                            self.apply(Action::Open(id), now_s);
                            if let Some(ed) = self.editor.as_mut() {
                                ed.focus_note = true;
                            }
                        }
                    }
                    self.toast(
                        i18n::t(
                            "Erst eine Erledigungsnotiz schreiben (unten rechts), dann „Erledigt“.",
                            "Write a completion note first (bottom right), then “Done”.",
                        ),
                        now_s,
                    );
                    return;
                }
                self.push_undo(tf!("„{}“ erledigt", "“{}” done", Self::short_title(&t)));
                t.done = true;
                t.done_at = Some(now);
                self.db.update(&t);
                if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == id) {
                    *slot = t.clone();
                }
                self.bodies.remove(&id);
                if self.editor.as_ref().map(|e| e.task.id == id && !e.is_new).unwrap_or(false) {
                    self.editor = None;
                }
                self.toast(tf!("„{}“ erledigt ✔", "“{}” done ✔", Self::short_title(&t)), now_s);
            }
            Action::CompleteEditor => {
                let Some(ed) = self.editor.as_ref() else { return };
                if ed.is_new || ed.task.done_note.trim().is_empty() {
                    return;
                }
                let Some(old) = self.task(ed.task.id).cloned() else { return };
                let Some(ed) = self.editor.take() else { return };
                let mut t = ed.task;
                if t.title.trim().is_empty() {
                    t.title = i18n::t("Neue Aufgabe", "New task").into();
                }
                if old.scope != t.scope {
                    t.scope_since = now;
                }
                t.done_note = t.done_note.trim().to_string();
                self.push_undo(tf!("„{}“ erledigt", "“{}” done", Self::short_title(&t)));
                t.done = true;
                t.done_at = Some(now);
                self.db.update(&t);
                let (id, mark) = (t.id, t.mark);
                let title = Self::short_title(&t);
                if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == id) {
                    *slot = t;
                }
                self.propagate_mark(id, mark);
                self.bodies.remove(&id);
                self.toast(tf!("„{}“ erledigt ✔", "“{}” done ✔", title), now_s);
            }
            Action::Restore(id) => {
                let Some(mut t) = self.task(id).cloned() else { return };
                self.push_undo(tf!("„{}“ zurückgeholt", "“{}” restored", Self::short_title(&t)));
                t.done = false;
                t.done_at = None;
                self.db.update(&t);
                let scope = t.scope;
                if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == id) {
                    *slot = t;
                }
                self.place_in_zone(id, scope, None);
            }
            Action::Pin(id, scope) => {
                let Some(mut t) = self.task(id).cloned() else { return };
                if slot_of(scope).is_none() {
                    return;
                }
                self.push_undo(tf!("„{}“ als Haupttask", "“{}” as main task", Self::short_title(&t)));
                // Only one main task per zone: the previous one floats again,
                // a linked one from another zone is unlinked.
                let linked: Vec<Task> = self.tasks.iter().filter(|x| x.link == Some(scope)).cloned().collect();
                for mut o in linked {
                    o.link = None;
                    self.db.update(&o);
                    let oid = o.id;
                    if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == oid) {
                        *slot = o;
                    }
                }
                let others: Vec<Task> = self
                    .tasks
                    .iter()
                    .filter(|x| x.pinned && x.scope == scope && x.id != id)
                    .cloned()
                    .collect();
                for mut o in others {
                    o.pinned = false;
                    self.db.update(&o);
                    let oid = o.id;
                    if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == oid) {
                        *slot = o;
                    }
                    self.place_in_zone(oid, scope, None);
                }
                if t.scope != scope {
                    t.scope = scope;
                    t.scope_since = now;
                    t.due = None;
                    t.size = t.size.min(sizes_for(scope) - 1);
                }
                t.pinned = true;
                self.db.update(&t);
                if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == id) {
                    *slot = t.clone();
                }
                if let (Some((c, _)), Some(b)) = (slot_of(scope), self.bodies.get_mut(&id)) {
                    b.pos = c;
                }
                self.toast(
                    tf!("„{}“ ist jetzt die Haupttask ({})", "“{}” is now the main task ({})", Self::short_title(&t), scope.label()),
                    now_s,
                );
            }
            Action::Link(id, slot) => {
                let Some(mut t) = self.task(id).cloned() else { return };
                if t.scope == slot || slot_of(slot).is_none() {
                    return;
                }
                self.push_undo(tf!("„{}“ als Haupttask verknüpft", "“{}” linked as main task", Self::short_title(&t)));
                // One main task per slot: release a pinned one, unlink another linked one.
                let others: Vec<Task> = self
                    .tasks
                    .iter()
                    .filter(|x| x.id != id && (x.link == Some(slot) || (x.pinned && x.scope == slot)))
                    .cloned()
                    .collect();
                for mut o in others {
                    let was_pinned = o.pinned && o.scope == slot;
                    if o.link == Some(slot) {
                        o.link = None;
                    }
                    if was_pinned {
                        o.pinned = false;
                    }
                    self.db.update(&o);
                    let oid = o.id;
                    if let Some(x) = self.tasks.iter_mut().find(|x| x.id == oid) {
                        *x = o;
                    }
                    if was_pinned {
                        self.place_in_zone(oid, slot, None);
                    }
                }
                t.link = Some(slot);
                self.db.update(&t);
                if let Some(x) = self.tasks.iter_mut().find(|x| x.id == id) {
                    *x = t.clone();
                }
                self.toast(
                    tf!(
                        "„{}“ ist jetzt die Haupttask ({}) – zählt nicht in die Planung",
                        "“{}” is now the main task ({}) – not counted in planning",
                        Self::short_title(&t),
                        slot.label()
                    ),
                    now_s,
                );
            }
            Action::Unlink(id) => {
                let Some(mut t) = self.task(id).cloned() else { return };
                if t.link.is_none() {
                    return;
                }
                self.push_undo(tf!("Verknüpfung „{}“ gelöst", "Link “{}” removed", Self::short_title(&t)));
                t.link = None;
                self.db.update(&t);
                if let Some(x) = self.tasks.iter_mut().find(|x| x.id == id) {
                    *x = t;
                }
            }
            Action::Unpin(id, scope) => {
                let Some(mut t) = self.task(id).cloned() else { return };
                self.push_undo(tf!("„{}“ gelöst", "“{}” released", Self::short_title(&t)));
                t.pinned = false;
                if t.scope != scope {
                    t.scope = scope;
                    t.scope_since = now;
                    t.due = None;
                    t.size = t.size.min(sizes_for(scope) - 1);
                }
                self.db.update(&t);
                if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == id) {
                    *slot = t;
                }
                let pref = self.bodies.get(&id).map(|b| b.pos);
                if pref.map(|p| slot_at(p).is_some()).unwrap_or(true) {
                    self.place_in_zone(id, scope, None);
                } else {
                    self.place_in_zone(id, scope, pref);
                }
            }
            Action::SetScope(id, scope) => {
                let Some(mut t) = self.task(id).cloned() else { return };
                if t.scope == scope {
                    return;
                }
                self.push_undo(tf!("„{}“ verschoben", "“{}” moved", Self::short_title(&t)));
                t.scope = scope;
                t.scope_since = now;
                t.pinned = false;
                t.size = t.size.min(sizes_for(scope) - 1);
                if t.link == Some(scope) {
                    t.link = None;
                }
                self.db.update(&t);
                if let Some(slot) = self.tasks.iter_mut().find(|x| x.id == id) {
                    *slot = t.clone();
                }
                let pref = self.bodies.get(&id).map(|b| b.pos);
                self.place_in_zone(id, scope, pref);
                if let Some(ed) = self.editor.as_mut() {
                    if ed.task.id == id && !ed.is_new {
                        ed.task.scope = scope;
                        ed.task.scope_since = now;
                    }
                }
                self.toast(tf!("„{}“ ist jetzt {}", "“{}” is now {}", Self::short_title(&t), scope.label()), now_s);
            }
            Action::OpenResource(r) => self.open_resource(r, now_s),
            Action::RemoveResource(id, i) => self.remove_resource(id, i, now_s),
            Action::RemoveDoneMail(id, i) => self.remove_done_mail(id, i, now_s),
            Action::OpenInCalendar(id) => {
                let Some(t) = self.task(id).cloned() else { return };
                let (title, ics, _, minutes) = Self::appointment(&t);
                let r = crate::dnd::write_ics_file(&title, &ics).and_then(|f| crate::dnd::open_in_calendar(&f));
                match r {
                    Ok(()) => self.toast(
                        tf!(
                            "„{}“ ({} Min) in Outlook geöffnet – dort Zeit anpassen und speichern",
                            "“{}” ({} min) opened in Outlook – adjust the time there and save",
                            title,
                            minutes
                        ),
                        now_s,
                    ),
                    Err(e) => self.toast(tf!("Kalender ließ sich nicht öffnen: {e}", "Couldn't open the calendar: {e}"), now_s),
                }
            }
            Action::DragOut(id, at) => {
                let Some(t) = self.task(id).cloned() else { return };
                let (title, ics, text, minutes) = Self::appointment(&t);
                let zoom = self.zoom;
                self.drag_out_task = Some(id);
                match crate::dnd::drag_out(&title, &ics, &text, (at.x * zoom, at.y * zoom)) {
                    Ok(()) => self.toast(
                        tf!(
                            "„{}“ als Termin ({} Min) – in den Kalender ziehen",
                            "“{}” as an appointment ({} min) – drop it into the calendar",
                            title,
                            minutes
                        ),
                        now_s,
                    ),
                    Err(e) => self.toast(tf!("Herausziehen ging nicht: {e}", "Dragging out failed: {e}"), now_s),
                }
            }
            Action::AttachSubtask(child, onto) => {
                let main = match self.subtask_target(child, onto) {
                    Ok(m) => m,
                    Err(why) => {
                        self.toast(tf!("Keine Teilaufgabe: {}", "No subtask: {}", why), now_s);
                        return;
                    }
                };
                let (Some(c), Some(m)) = (self.task(child).cloned(), self.task(main).cloned()) else { return };
                self.push_undo(tf!(
                    "„{}“ an „{}“ gehängt",
                    "“{}” attached to “{}”",
                    Self::short_title(&c),
                    Self::short_title(&m)
                ));
                // Subtasks have no links of their own: they move to the top main task.
                let top = self.root_of(main);
                let mut moved = 0;
                if let Some(mt) = self.tasks.iter_mut().find(|t| t.id == top) {
                    for r in &c.resources {
                        if !mt.resources.iter().any(|x| links::same(x, r)) {
                            mt.resources.push(r.clone());
                            moved += 1;
                        }
                    }
                    self.db.update(mt);
                }
                if let Some(ct) = self.tasks.iter_mut().find(|t| t.id == child) {
                    ct.parent = Some(main);
                    ct.mark = m.mark;
                    ct.resources.clear();
                    self.db.update(ct);
                }
                self.propagate_mark(child, m.mark);
                self.sync_editor_resources();
                if let Some(ed) = self.editor.as_mut().filter(|e| e.task.id == child && !e.is_new) {
                    ed.task.parent = Some(main);
                    ed.task.mark = m.mark;
                }
                let extra = if moved > 0 {
                    tf!(" – {} Link(s) zum Haupttask verschoben", " – {} link(s) moved to the main task", moved)
                } else {
                    String::new()
                };
                self.toast(
                    tf!(
                        "„{}“ ist jetzt Teilaufgabe von „{}“{}",
                        "“{}” is now a subtask of “{}”{}",
                        Self::short_title(&c),
                        Self::short_title(&m),
                        extra
                    ),
                    now_s,
                );
            }
            Action::MakeSubtask(pid, pos) => {
                let Some(p) = self.task(pid).cloned() else { return };
                self.push_undo(tf!("Teilaufgabe von „{}“ angelegt", "Subtask of “{}” created", Self::short_title(&p)));
                let mut t = Task::new(Scope::Daily);
                t.level = self.settings.current_level;
                t.title = p.title.clone();
                t.mark = p.mark;
                t.importance = p.importance;
                t.urgency = p.urgency;
                t.size = 0;
                t.parent = Some(pid);
                t.id = self.db.insert(&t);
                let id = t.id;
                self.tasks.push(t);
                let _ = pos;
                let (c, r) = crate::model::sub_slot();
                let jitter = (self.rng.f32() - 0.5) * 0.12;
                self.place_in_zone(id, Scope::Daily, Some(c + Vec2::new(jitter, -(r + 0.05))));
                self.toast(
                    tf!(
                        "Teilaufgabe von „{}“ für heute angelegt – Strg+Z nimmt sie zurück",
                        "Subtask of “{}” created for today – Ctrl+Z takes it back",
                        Self::short_title(&p)
                    ),
                    now_s,
                );
                // Open it right away for its own due time and description.
                self.apply(Action::Open(id), now_s);
            }
            Action::Undo => self.do_undo(now_s),
            Action::ExportJson => {
                let name = format!("circle-todo-{}.json", crate::model::now().format("%Y-%m-%d"));
                if let Some(path) = rfd::FileDialog::new()
                    .set_title(i18n::t("Aufgaben exportieren", "Export tasks"))
                    .set_file_name(&name)
                    .add_filter("JSON", &["json"])
                    .save_file()
                {
                    match self.db.export_json(&path, &self.all_tasks(), &self.settings) {
                        Ok(()) => self.toast(tf!("Exportiert: {}", "Exported: {}", path.display()), now_s),
                        Err(e) => self.toast(tf!("Export fehlgeschlagen: {e}", "Export failed: {e}"), now_s),
                    }
                }
            }
            Action::ExportDb => {
                let name = format!("circle-todo-{}.db", crate::model::now().format("%Y-%m-%d"));
                if let Some(path) = rfd::FileDialog::new()
                    .set_title(i18n::t("Datenbank exportieren", "Export database"))
                    .set_file_name(&name)
                    .add_filter(i18n::t("Datenbank", "Database"), &["db"])
                    .save_file()
                {
                    match self.db.export_db(&path) {
                        Ok(()) => self.toast(tf!("Datenbank exportiert: {}", "Database exported: {}", path.display()), now_s),
                        Err(e) => self.toast(tf!("Export fehlgeschlagen: {e}", "Export failed: {e}"), now_s),
                    }
                }
            }
            Action::Import => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title(i18n::t("Aufgaben importieren", "Import tasks"))
                    .add_filter(i18n::t("Circle-ToDo (JSON oder Datenbank)", "Circle-ToDo (JSON or database)"), &["json", "db", "sqlite"])
                    .pick_file()
                {
                    self.apply(Action::ImportPath(path), now_s);
                }
            }
            Action::ImportPath(path) => match db::import_file(&path) {
                Ok((tasks, settings, track)) => {
                    if let Some(rows) = track {
                        if self.db.replace_track(&rows).is_ok() {
                            self.track = rows;
                        }
                    }
                    self.push_undo("Import");
                    if let Err(e) = self.db.replace_all(&tasks) {
                        self.toast(tf!("Import fehlgeschlagen: {e}", "Import failed: {e}"), now_s);
                        return;
                    }
                    if let Some(s) = settings {
                        // Files from before the levels keep this app's level names.
                        let keep_levels = (self.settings.levels.clone(), self.settings.current_level);
                        self.settings = s;
                        if self.settings.levels == crate::model::default_levels() && keep_levels.0.len() >= 2 {
                            self.settings.levels = keep_levels.0;
                        }
                        self.settings.current_level = keep_levels.1;
                        self.settings.fix_levels();
                        i18n::set(self.settings.language);
                        self.db.save_settings(&self.settings);
                    }
                    self.set_all(tasks);
                    self.bodies.clear();
                    self.sync_bodies();
                    self.editor = None;
                    let n = self.tasks.iter().filter(|t| !t.done).count();
                    self.toast(
                        tf!("{n} offene Aufgaben geladen – Strg+Z macht den Import rückgängig.", "{n} open tasks loaded – Ctrl+Z undoes the import."),
                        now_s,
                    );
                }
                Err(e) => self.toast(tf!("Import fehlgeschlagen: {e}", "Import failed: {e}"), now_s),
            },
            Action::BackupNow => {
                match self.db.daily_backup(true) {
                    Ok(Some(n)) => self.toast(tf!("Sicherung erstellt: {n}", "Backup created: {n}"), now_s),
                    Ok(None) => self.toast(i18n::t("Keine Sicherung im Bildmodus.", "No backups in picture mode."), now_s),
                    Err(e) => self.toast(tf!("Sicherung fehlgeschlagen: {e}", "Backup failed: {e}"), now_s),
                }
                // The "Neue Datenbank" dialog checks again.
                if self.new_db.is_some() {
                    self.new_db = Some(self.db.backup_state());
                }
            }
            Action::OpenBackupDir => {
                if let Some(dir) = self.db.backup_dir() {
                    let _ = std::fs::create_dir_all(dir);
                    open_folder(dir);
                }
            }
            Action::SetLevel(l) => {
                if l as usize >= self.settings.levels.len() || l == self.settings.current_level {
                    return;
                }
                // An open task window is saved first.
                if self.editor.is_some() {
                    self.apply(Action::SaveEditor, now_s);
                }
                let all = self.all_tasks();
                self.settings.current_level = l;
                self.db.save_settings(&self.settings);
                self.set_all(all);
                self.bodies.clear();
                self.ctx_target = None;
                self.drag = None;
                self.history_page = 0;
                self.purge = None;
                self.sync_bodies();
            }
            Action::MoveToLevel(id, l) => {
                if l as usize >= self.settings.levels.len() || l == self.settings.current_level {
                    return;
                }
                let Some(root) = self.task(id).cloned() else { return };
                // The task and everything below it go together.
                let mut ids = vec![id];
                let mut i = 0;
                while i < ids.len() {
                    let p = ids[i];
                    ids.extend(self.tasks.iter().filter(|t| t.parent == Some(p)).map(|t| t.id));
                    i += 1;
                }
                let level_name = self.settings.level_name(l as usize);
                self.push_undo(tf!("„{}“ → {}", "“{}” → {}", Self::short_title(&root), level_name));
                let mut moved: Vec<Task> = Vec::new();
                self.tasks.retain(|t| {
                    if ids.contains(&t.id) {
                        moved.push(t.clone());
                        false
                    } else {
                        true
                    }
                });
                for mut t in moved {
                    t.level = l;
                    // A main task that stays behind isn't its main task any more; slots belong to a level.
                    if t.id == id {
                        t.parent = None;
                    }
                    t.pinned = false;
                    t.link = None;
                    self.db.update(&t);
                    self.bodies.remove(&t.id);
                    self.others.push(t);
                }
                if self.editor.as_ref().map(|e| ids.contains(&e.task.id)).unwrap_or(false) {
                    self.editor = None;
                }
                let extra = ids.len() - 1;
                let msg = if extra > 0 {
                    tf!(
                        "„{}“ und {} Teilaufgabe(n) sind jetzt in „{}“ – Strg+Z holt sie zurück.",
                        "“{}” and {} subtask(s) are now in “{}” – Ctrl+Z brings them back.",
                        Self::short_title(&root),
                        extra,
                        level_name
                    )
                } else {
                    tf!(
                        "„{}“ ist jetzt in „{}“ – Strg+Z holt sie zurück.",
                        "“{}” is now in “{}” – Ctrl+Z brings it back.",
                        Self::short_title(&root),
                        level_name
                    )
                };
                self.toast(msg, now_s);
            }
            Action::RemoveLevel(l) => {
                let l = l as usize;
                if self.settings.levels.len() <= 1 || l >= self.settings.levels.len() {
                    return;
                }
                if self.level_counts().get(l).copied().unwrap_or(0) > 0 {
                    self.toast(
                        i18n::t(
                            "In dieser Ebene sind noch Einträge – sie kann nicht gelöscht werden.",
                            "This level still has entries – it can't be removed.",
                        ),
                        now_s,
                    );
                    return;
                }
                let name = self.settings.level_name(l);
                let mut all = self.all_tasks();
                for t in all.iter_mut().filter(|t| t.level as usize > l) {
                    t.level -= 1;
                    self.db.update(t);
                }
                self.settings.levels.remove(l);
                let cur = self.settings.current_level as usize;
                if cur > l {
                    self.settings.current_level -= 1;
                } else if cur == l {
                    self.settings.current_level = 0;
                }
                self.settings.fix_levels();
                self.db.save_settings(&self.settings);
                // Older undo steps still know the old level numbers.
                self.undo.clear();
                self.set_all(all);
                self.bodies.clear();
                self.sync_bodies();
                self.toast(tf!("Ebene „{}“ entfernt", "Level “{}” removed", name), now_s);
            }
            Action::NewDatabase => {
                // Only right after a backup, with nothing changed since.
                match self.db.backup_state() {
                    Ok(Some((_, true))) => {}
                    _ => {
                        self.toast(
                            i18n::t(
                                "Erst eine Sicherung erstellen – danach nichts mehr ändern.",
                                "Create a backup first – and change nothing after it.",
                            ),
                            now_s,
                        );
                        self.new_db = Some(self.db.backup_state());
                        return;
                    }
                }
                // An extra copy outside the rotating backups, so nothing is ever lost.
                let archive = match self.db.archive_copy() {
                    Ok(p) => p,
                    Err(e) => {
                        self.toast(tf!("Archivkopie fehlgeschlagen: {e}", "Archive copy failed: {e}"), now_s);
                        return;
                    }
                };
                let track = self.db.load_track();
                self.push_undo_entry(i18n::t("Neue Datenbank", "New database").to_string(), Some(track));
                if let Err(e) = self.db.replace_all(&[]).and_then(|_| self.db.replace_track(&[])) {
                    self.toast(tf!("Fehlgeschlagen: {e}", "Failed: {e}"), now_s);
                    return;
                }
                self.tasks.clear();
                self.others.clear();
                self.track.clear();
                self.track_residual.clear();
                self.bodies.clear();
                self.editor = None;
                self.new_db = None;
                self.toast(
                    tf!(
                        "Neue, leere Datenbank. Die bisherige liegt in {} – Strg+Z holt alles zurück.",
                        "New, empty database. The old one is in {} – Ctrl+Z brings everything back.",
                        archive.display()
                    ),
                    now_s,
                );
            }
            Action::PurgeHistory(range) => {
                let since = range.since();
                let gone: Vec<i64> =
                    self.tasks.iter().filter(|t| t.done && t.done_at.unwrap_or(t.created) >= since).map(|t| t.id).collect();
                self.purge = None;
                if gone.is_empty() {
                    return;
                }
                self.push_undo(tf!("Verlauf gelöscht ({})", "History deleted ({})", gone.len()));
                for id in &gone {
                    self.db.delete(*id);
                }
                self.tasks.retain(|t| !gone.contains(&t.id));
                self.history_page = 0;
                self.toast(
                    tf!(
                        "{} erledigte Aufgabe(n) gelöscht – Strg+Z holt sie zurück.",
                        "{} finished task(s) deleted – Ctrl+Z brings them back.",
                        gone.len()
                    ),
                    now_s,
                );
            }
        }
    }

    // ---------- drawing ----------

    /// The empty circle at 12 o'clock of the daily, weekly and monthly zone:
    /// drag a task in to make it the main task (it stops moving), drag it out to release it.
    /// The linked (other-zone) main task shown in the slot at `p`, if any.
    fn link_at(&self, p: Vec2) -> Option<(i64, Scope)> {
        let s = slot_at(p)?;
        self.tasks
            .iter()
            .find(|t| t.link == Some(s) && !t.done && self.visible(t))
            .map(|t| (t.id, s))
    }

    fn draw_slots(&self, painter: &egui::Painter, geo: &Geometry, pointer: Option<Vec2>, now: i64) {
        for s in [Scope::Daily, Scope::Weekly, Scope::Monthly] {
            let Some((c, r)) = slot_of(s) else { continue };
            let centre = geo.to_screen(c);
            let rad = r * geo.radius;
            let linked = self
                .tasks
                .iter()
                .find(|t| t.link == Some(s) && !t.done && self.visible(t))
                .filter(|t| self.drag_link.map(|(id, _)| id != t.id).unwrap_or(true));
            let occupied =
                linked.is_some() || self.tasks.iter().any(|t| t.pinned && !t.done && t.scope == s && self.visible(t));
            let over = pointer.map(|p| slot_at(p) == Some(s)).unwrap_or(false);
            let fill = if over { Color32::from_white_alpha(28) } else { Color32::from_black_alpha(45) };
            painter.circle_filled(centre, rad, fill);
            let n = 40;
            let pts: Vec<Pos2> = (0..=n)
                .map(|k| centre + Vec2::angled(std::f32::consts::TAU * k as f32 / n as f32) * rad)
                .collect();
            let col = if over { Color32::WHITE } else { Color32::from_rgb(255, 200, 120).gamma_multiply(0.7) };
            painter.extend(Shape::dashed_line(&pts, Stroke::new(1.4, col), 5.0, 4.0));
            if let Some(t) = linked {
                // Arrow from the task in its own ring to this slot, and a faint copy inside.
                if let Some(b) = self.bodies.get(&t.id) {
                    let from = geo.to_screen(b.pos);
                    let tr = self.norm_radius(t, geo.radius, now) * geo.radius;
                    let d = centre - from;
                    if d.length() > tr + rad + 6.0 {
                        let dir = d.normalized();
                        let a = from + dir * (tr + 3.0);
                        let z = centre - dir * (rad + 3.0);
                        painter.extend(Shape::dashed_line(&[a, z], Stroke::new(2.0, ACCENT), 7.0, 4.0));
                        let side = Vec2::new(-dir.y, dir.x) * 5.5;
                        painter.add(Shape::convex_polygon(
                            vec![z, z - dir * 10.0 + side, z - dir * 10.0 - side],
                            ACCENT,
                            Stroke::NONE,
                        ));
                    }
                }
                let gr = rad * 0.82;
                let col = urgency_color(effective_urgency(t, now));
                painter.circle_filled(centre, gr, col.gamma_multiply(0.55));
                painter.circle_stroke(centre, gr, Stroke::new(1.5, ACCENT));
                if let Some([mr, mg, mb]) = t.mark {
                    painter.circle_filled(centre + egui::vec2(-gr * 0.36, -gr * 0.40), gr * 0.32, Color32::from_rgb(mr, mg, mb));
                }
                let fs = (gr * 0.34).clamp(9.0, 12.0);
                let chars = ((2.0 * gr * 0.86) / (fs * 0.52)).floor().max(3.0) as usize;
                painter.text(
                    centre,
                    Align2::CENTER_CENTER,
                    ellipsize(&Self::short_title(t), chars),
                    FontId::proportional(fs),
                    Color32::WHITE,
                );
                painter.text(
                    centre + egui::vec2(0.0, gr * 0.55),
                    Align2::CENTER_CENTER,
                    t.scope.label(),
                    FontId::proportional((fs * 0.75).max(8.0)),
                    Color32::from_white_alpha(170),
                );
            }
            if !occupied {
                painter.text(
                    centre,
                    Align2::CENTER_CENTER,
                    i18n::t("Haupt-\ntask", "Main\ntask"),
                    FontId::proportional((rad * 0.32).clamp(8.5, 11.0)),
                    Color32::from_rgb(200, 180, 150).gamma_multiply(0.8),
                );
            }
        }
    }

    fn draw_zones(&self, painter: &egui::Painter, geo: &Geometry) {
        for (i, scope) in Scope::ALL.iter().enumerate().rev() {
            let (_, b) = scope.bounds();
            painter.circle_filled(geo.center, b * geo.radius, ZONE_FILL[i]);
        }
        // Planned load (T-shirt sizes vs. capacity): the zone background fills
        // clockwise from 12 o'clock; above 100 % it goes round again in light red.
        let mut loads = [None; 4];
        for (i, scope) in Scope::ALL.iter().enumerate() {
            if !self.settings.show_load {
                break;
            }
            let Some(load) = scope_load(&self.tasks, *scope, &self.settings) else { continue };
            loads[i] = Some(load);
            let (a, b) = scope.bounds();
            let (ri, ro) = (a * geo.radius, b * geo.radius);
            let base = ZONE_FILL[i];
            let lighter = Color32::from_rgb(
                base.r().saturating_add(16),
                base.g().saturating_add(18),
                base.b().saturating_add(24),
            );
            fill_ring_sector(painter, geo.center, ri, ro, 0.0, load.min(1.0), lighter);
            if load > 1.0 {
                let over = Color32::from_rgba_unmultiplied(255, 90, 90, if load > 2.0 { 70 } else { 42 });
                fill_ring_sector(painter, geo.center, ri, ro, 0.0, (load - 1.0).min(1.0), over);
            }
        }
        for scope in Scope::ALL.iter().rev() {
            let (_, b) = scope.bounds();
            painter.circle_stroke(geo.center, b * geo.radius, Stroke::new(1.5, ZONE_LINE));
        }
        // Labels at the top of each zone (with the load in %).
        for (i, scope) in Scope::ALL.iter().enumerate() {
            let (_, b) = scope.bounds();
            let y = geo.center.y - b * geo.radius + 13.0;
            let (text, col) = match loads[i] {
                Some(l) => (
                    format!("{}  ·  {:.0} %", scope.label().to_uppercase(), l * 100.0),
                    if l > 1.0 { Color32::from_rgb(255, 150, 150) } else { LABEL },
                ),
                None => (scope.label().to_uppercase(), LABEL),
            };
            painter.text(Pos2::new(geo.center.x, y), Align2::CENTER_CENTER, text, FontId::proportional(11.5), col);
        }

        // Timers: how much work time (Mon-Fri, work hours) of the day, week and
        // month has gone, drawn as an arc on the edge of each zone.
        let s = &self.settings;
        let now = crate::model::now().naive_local();
        let workday = is_workday(now.date());
        let h = now.hour() as f32 + now.minute() as f32 / 60.0;
        let (ws, we) = (s.work_start_hour as f32, s.work_end_hour as f32);
        let day = day_progress(now, s);
        let week = week_progress(now, s);
        let month = month_progress(now, s);
        let day_len = (we - ws).max(1.0);

        let day_txt = if !workday {
            i18n::t("Wochenende – keine Arbeitszeit", "Weekend – no work time").to_string()
        } else if h < ws {
            tf!("Arbeitszeit beginnt um {}:00", "Work time starts at {}:00", s.work_start_hour)
        } else if h >= we {
            i18n::t("Feierabend – Aufgaben wachsen nicht mehr", "After work – tasks stop growing").to_string()
        } else {
            let left = (day.hours_left * 60.0).round() as i32;
            tf!("noch {}:{:02} h bis {}:00", "{}:{:02} h left until {}:00", left / 60, left % 60, s.work_end_hour)
        };
        let week_txt = if week.hours_left <= 0.0 {
            i18n::t("Arbeitswoche vorbei", "Work week is over").to_string()
        } else {
            tf!("noch {} Werktage bis Freitag {}:00", "{} workdays left until Friday {}:00", fmt_days(week.hours_left / day_len), s.work_end_hour)
        };
        let months = month_names();
        let month_txt = if month.hours_left <= 0.0 {
            i18n::t("Arbeitsmonat vorbei", "Work month is over").to_string()
        } else {
            tf!(
                "noch {} Werktage im {}",
                "{} workdays left in {}",
                fmt_days(month.hours_left / day_len),
                months[now.month0() as usize]
            )
        };

        for (scope, p, txt) in [
            (Scope::Daily, &day, day_txt),
            (Scope::Weekly, &week, week_txt),
            (Scope::Monthly, &month, month_txt),
        ] {
            if !s.show_ring_progress {
                break;
            }
            let r = scope.bounds().1 * geo.radius;
            if p.frac > 0.0 {
                let n = (96.0 * p.frac).ceil() as usize + 1;
                let pts: Vec<Pos2> = (0..n)
                    .map(|k| {
                        let a = -std::f32::consts::FRAC_PI_2
                            + std::f32::consts::TAU * p.frac * k as f32 / (n - 1) as f32;
                        geo.center + Vec2::angled(a) * r
                    })
                    .collect();
                painter.add(Shape::line(pts, Stroke::new(4.0, ACCENT)));
            }
            painter.text(
                Pos2::new(geo.center.x, geo.center.y + r - 17.0),
                Align2::CENTER_CENTER,
                txt,
                FontId::proportional(11.0),
                ACCENT.gamma_multiply(0.85),
            );
        }
    }

    /// Legend to the right of the rings: every small-circle colour with an
    /// editable text (pencil icon) and the number of open tasks using it.
    /// A bubble shows when no filter is set, or when its small-circle colour is one of the filters.
    fn visible(&self, t: &Task) -> bool {
        self.mark_filter.is_empty() || t.mark.map(|m| self.mark_filter.contains(&m)).unwrap_or(false)
    }

    fn legend_panel(&mut self, ctx: &egui::Context) {
        // Preset colours, then custom colours that open tasks use.
        let mut colors: Vec<[u8; 3]> = MARK_COLORS.to_vec();
        for t in self.tasks.iter().filter(|t| !t.done) {
            if let Some(m) = t.mark {
                if !colors.contains(&m) {
                    colors.push(m);
                }
            }
        }
        let mut hover = None;
        let mut save: Option<(String, String)> = None;
        egui::SidePanel::right("legend")
            .exact_width(262.0)
            .resizable(false)
            .frame(egui::Frame::NONE.fill(BG).inner_margin(egui::Margin::symmetric(10, 12)))
            .show(ctx, |ui| {
                let rows = colors.len() as f32 * 28.0 + 60.0;
                ui.add_space(((ui.available_height() - rows) * 0.5).max(0.0));
                ui.horizontal(|ui| {
                    let active = !self.mark_filter.is_empty();
                    let r = filter_button(ui, false, true, active).on_hover_text(if active {
                        i18n::t("Alle Filter löschen", "Clear all filters")
                    } else {
                        i18n::t("Kein Filter aktiv – alle Kreise sichtbar", "No filter – all circles shown")
                    });
                    if r.clicked() {
                        self.mark_filter.clear();
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new(i18n::t("Legende", "Legend")).strong().color(LABEL));
                });
                let hint = if self.mark_filter.is_empty() {
                    i18n::t("Farben der kleinen Kreise", "Colours of the small circles").to_string()
                } else {
                    let shown = self.tasks.iter().filter(|t| !t.done && self.visible(t)).count();
                    let all = self.tasks.iter().filter(|t| !t.done).count();
                    tf!("Filter aktiv: {} von {} Kreisen", "Filter on: {} of {} circles", shown, all)
                };
                ui.label(RichText::new(hint).small().weak());
                ui.add_space(6.0);
                for m in &colors {
                    let key = mark_key(*m);
                    let count = self.tasks.iter().filter(|t| !t.done && t.mark == Some(*m)).count();
                    let row = ui.horizontal(|ui| {
                        ui.set_min_height(24.0);
                        let on = self.mark_filter.contains(m);
                        if filter_button(ui, on, false, true)
                            .on_hover_text(if on {
                                i18n::t("Filter aus", "Filter off")
                            } else {
                                i18n::t(
                                    "Nur Kreise mit dieser Farbe zeigen (mehrere = oder)",
                                    "Show only circles with this colour (several = or)",
                                )
                            })
                            .clicked()
                        {
                            if on {
                                self.mark_filter.retain(|x| x != m);
                            } else {
                                self.mark_filter.push(*m);
                            }
                        }
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::hover());
                        ui.painter().circle_filled(rect.center(), 7.5, Color32::from_rgb(m[0], m[1], m[2]));
                        ui.painter().circle_stroke(rect.center(), 7.5, Stroke::new(1.0, Color32::from_white_alpha(70)));

                        let editing = self.legend_edit.as_ref().map(|(k, _, _)| k == &key).unwrap_or(false);
                        if editing {
                            let (_, buf, focus) = self.legend_edit.as_mut().unwrap();
                            let r = ui.add(
                                egui::TextEdit::singleline(buf)
                                    .char_limit(MARK_LABEL_MAX)
                                    .desired_width(146.0)
                                    .hint_text(i18n::t("z. B. Projekt X", "e.g. Project X")),
                            );
                            if *focus {
                                r.request_focus();
                                *focus = false;
                            }
                            let esc = ui.input(|i| i.key_pressed(Key::Escape));
                            if esc {
                                save = Some((String::new(), String::from("\u{0}cancel")));
                            } else if r.lost_focus() {
                                save = Some((key.clone(), buf.trim().to_string()));
                            }
                        } else {
                            let text = self.settings.mark_labels.get(&key).cloned().unwrap_or_default();
                            let label = if text.is_empty() {
                                RichText::new(i18n::t("– ohne Text –", "– no text –")).weak().italics()
                            } else {
                                RichText::new(text).color(Color32::from_rgb(220, 226, 240))
                            };
                            ui.allocate_ui_with_layout(
                                egui::vec2(126.0, 20.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_min_width(126.0);
                                    ui.add(egui::Label::new(label).truncate());
                                },
                            );
                            if count > 0 {
                                ui.label(RichText::new(format!("{count}")).small().weak());
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if pencil_button(ui)
                                    .on_hover_text(i18n::t("Text ändern", "Edit text"))
                                    .clicked()
                                {
                                    let current = self.settings.mark_labels.get(&key).cloned().unwrap_or_default();
                                    self.legend_edit = Some((key.clone(), current, true));
                                }
                            });
                        }
                    });
                    if row.response.contains_pointer() {
                        hover = Some(*m);
                    }
                }
            });
        if let Some((key, text)) = save {
            if text == "\u{0}cancel" {
                self.legend_edit = None;
            } else {
                if text.is_empty() {
                    self.settings.mark_labels.remove(&key);
                } else {
                    self.settings.mark_labels.insert(key, text.chars().take(MARK_LABEL_MAX).collect());
                }
                self.db.save_settings(&self.settings);
                self.legend_edit = None;
            }
        }
        self.legend_hover = hover;
    }

    fn draw_bubble(
        painter: &egui::Painter,
        center: Pos2,
        r: f32,
        t: &Task,
        highlight: bool,
        ghost: bool,
        now: i64,
        show_progress: bool,
        has_subs: bool,
    ) {
        let urg = effective_urgency(t, now);
        let col = urgency_color(urg);
        let col = if ghost { col.gamma_multiply(0.6) } else { col };
        // The big circle shrinks by the done eighths (from 12 o'clock, clockwise).
        let done = if show_progress { (t.progress.min(8) as f32) / 8.0 } else { 0.0 };
        if done <= 0.0 {
            painter.circle_filled(center + egui::vec2(0.0, r * 0.12 + 1.5), r, Color32::from_black_alpha(70));
            painter.circle_filled(center, r, col);
        } else {
            painter.circle_filled(center, r, col.gamma_multiply(0.18));
            painter.circle_stroke(center, r, Stroke::new(1.0, col.gamma_multiply(0.55)));
            fill_sector(painter, center + egui::vec2(0.0, r * 0.12 + 1.5), r, done, 1.0, Color32::from_black_alpha(70));
            fill_sector(painter, center, r, done, 1.0, col);
        }
        // The small circle: the plain light highlight, or the colour chosen for this task.
        match t.mark {
            None => {
                painter.circle_filled(
                    center + egui::vec2(-r * 0.32, -r * 0.36),
                    r * 0.42,
                    Color32::from_white_alpha(38),
                );
            }
            Some([mr, mg, mb]) => {
                let c = center + egui::vec2(-r * 0.36, -r * 0.40);
                let mut mc = Color32::from_rgb(mr, mg, mb);
                if ghost {
                    mc = mc.gamma_multiply(0.6);
                }
                painter.circle_filled(c, r * 0.36, mc);
                painter.circle_stroke(c, r * 0.36, Stroke::new(1.0, Color32::from_black_alpha(80)));
            }
        }
        if highlight {
            painter.circle_stroke(center, r, Stroke::new(2.5, Color32::WHITE));
        } else if done <= 0.0 {
            painter.circle_stroke(center, r, Stroke::new(1.2, Color32::from_black_alpha(90)));
        }

        // Due time: a thin ring around the bubble fills up until the due time.
        let due = t.due.filter(|_| t.scope != Scope::Someday);
        if let (true, Some(d)) = (show_progress, due) {
            let span = (d - t.scope_since).max(1) as f32;
            let frac = ((now - t.scope_since) as f32 / span).clamp(0.0, 1.0);
            let rr = r + 4.0;
            painter.circle_stroke(center, rr, Stroke::new(1.5, Color32::from_white_alpha(35)));
            if frac > 0.0 {
                let n = (48.0 * frac).ceil() as usize + 1;
                let pts: Vec<Pos2> = (0..n)
                    .map(|k| {
                        let a = -std::f32::consts::FRAC_PI_2
                            + std::f32::consts::TAU * frac * k as f32 / (n - 1) as f32;
                        center + Vec2::angled(a) * rr
                    })
                    .collect();
                let c = if frac >= 1.0 { Color32::from_rgb(255, 120, 120) } else { Color32::from_white_alpha(190) };
                painter.add(Shape::line(pts, Stroke::new(2.0, c)));
            }
        }

        // Links: a small chain at the top right.
        if !t.resources.is_empty() && r >= 12.0 {
            let c = center + egui::vec2(r * 0.50, -r * 0.50);
            let s = (r * 0.11).clamp(2.6, 4.6);
            painter.circle_filled(c, s * 2.4, Color32::from_black_alpha(110));
            let st = Stroke::new((s * 0.42).clamp(1.1, 1.8), Color32::from_white_alpha(230));
            painter.circle_stroke(c + egui::vec2(-s * 0.62, s * 0.62), s, st);
            painter.circle_stroke(c + egui::vec2(s * 0.62, -s * 0.62), s, st);
        }

        // T-shirt size as a small letter at the bottom of the circle.
        if r >= 12.0 {
            let letter = SIZE_NAMES[t.size.min(4) as usize];
            let fs = (r * 0.24).clamp(7.5, 11.0);
            let at = center + egui::vec2(0.0, r * 0.74);
            let ink = urgency_text_color(urg).gamma_multiply(0.8);
            painter.text(at, Align2::CENTER_CENTER, letter, FontId::proportional(fs), ink);
            let half = fs * 0.32 * letter.len() as f32 + fs * 0.55;
            let st = Stroke::new((fs * 0.14).max(1.1), ink);
            // Subtask: an arrow pointing up (to its main task), left of the size.
            if t.parent.is_some() {
                let x = at.x - half;
                let (top, bottom) = (at.y - fs * 0.42, at.y + fs * 0.42);
                painter.line_segment([egui::pos2(x, bottom), egui::pos2(x, top + fs * 0.2)], st);
                painter.add(Shape::convex_polygon(
                    vec![egui::pos2(x, top), egui::pos2(x - fs * 0.28, top + fs * 0.32), egui::pos2(x + fs * 0.28, top + fs * 0.32)],
                    ink,
                    Stroke::NONE,
                ));
            }
            // Main task with open subtasks: a small circle with an arrow pointing down.
            if has_subs {
                let c = egui::pos2(at.x + half, at.y);
                let cr = fs * 0.5;
                painter.circle_stroke(c, cr, st);
                painter.line_segment([egui::pos2(c.x, c.y - cr * 0.6), egui::pos2(c.x, c.y + cr * 0.1)], st);
                painter.add(Shape::convex_polygon(
                    vec![egui::pos2(c.x, c.y + cr * 0.62), egui::pos2(c.x - cr * 0.42, c.y + cr * 0.08), egui::pos2(c.x + cr * 0.42, c.y + cr * 0.08)],
                    ink,
                    Stroke::NONE,
                ));
            }
        }

        let title = Self::short_title(t);
        if r >= 17.0 {
            let size = (r * 0.36).clamp(10.0, 15.0);
            let max_chars = ((2.0 * r * 0.86) / (size * 0.52)).floor().max(3.0) as usize;
            let text = ellipsize(&title, max_chars);
            let show_due = due.is_some() && r >= 24.0;
            let y_off = if show_due { -size * 0.45 } else { 0.0 };
            painter.text(
                center + egui::vec2(0.0, y_off),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(size),
                urgency_text_color(urg),
            );
            if let (true, Some(d)) = (show_due, due) {
                painter.text(
                    center + egui::vec2(0.0, size * 0.75),
                    Align2::CENTER_CENTER,
                    short_due(d),
                    FontId::proportional((size * 0.78).max(9.5)),
                    urgency_text_color(urg).gamma_multiply(0.85),
                );
            }
        } else {
            painter.text(
                center + egui::vec2(0.0, r + 8.0),
                Align2::CENTER_CENTER,
                ellipsize(&title, 16),
                FontId::proportional(10.5),
                Color32::from_rgb(205, 214, 235),
            );
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui, now_s: f64, actions: &mut Vec<Action>) {
        let now = crate::model::now().timestamp();
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        painter.rect_filled(rect, CornerRadius::ZERO, BG);
        let geo = Geometry {
            center: rect.center(),
            radius: (rect.width().min(rect.height()) * 0.5 - 14.0).max(80.0),
        };
        self.last_geo = (geo.center, geo.radius);

        // Animation step.
        let dt = self.last_time.map(|t| (now_s - t) as f32).unwrap_or(0.016).clamp(0.0, 0.05);
        self.last_time = Some(now_s);
        self.step_physics(dt, geo.radius, now);

        self.draw_zones(&painter, &geo);
        let show_progress = self.settings.show_task_progress;
        let show_slots = self.settings.show_main_slot;
        if show_slots {
            let dragging = self.drag.is_some() || self.drag_link.is_some();
            self.draw_slots(&painter, &geo, pointer_for_slots(ui, &geo, dragging), now);
        }
        {
            // The subtask circle at the bottom of today's ring.
            let (c, r) = crate::model::sub_slot();
            let centre = geo.to_screen(c);
            let rad = r * geo.radius;
            let can_drop = self.drag.and_then(|id| self.task(id)).map(|t| t.scope != Scope::Daily).unwrap_or(false);
            let over = can_drop && pointer_for_slots(ui, &geo, true).map(crate::model::at_sub_slot).unwrap_or(false);
            painter.circle_filled(centre, rad, if over { Color32::from_white_alpha(28) } else { Color32::from_black_alpha(45) });
            let n = 40;
            let pts: Vec<Pos2> = (0..=n).map(|k| centre + Vec2::angled(std::f32::consts::TAU * k as f32 / n as f32) * rad).collect();
            let col = if over { Color32::WHITE } else { Color32::from_rgb(150, 220, 160).gamma_multiply(if can_drop { 1.0 } else { 0.7 }) };
            painter.extend(Shape::dashed_line(&pts, Stroke::new(1.4, col), 5.0, 4.0));
            painter.text(
                centre,
                Align2::CENTER_CENTER,
                i18n::t("Teil-\naufgabe", "Sub-\ntask"),
                FontId::proportional((rad * 0.32).clamp(8.5, 11.0)),
                Color32::from_rgb(160, 210, 170).gamma_multiply(0.85),
            );
        }

        let pointer = resp.hover_pos();
        let hovered = pointer.and_then(|p| self.hit_test(&geo, p, now));
        self.hover_task = if self.editor.is_none() { hovered } else { None };
        if self.screenshot.is_some() && std::env::var("CIRCLE_TODO_SHOT_TRACE").is_ok() && self.frame % 20 == 0 {
            let pos = hovered.and_then(|id| self.bodies.get(&id)).map(|b| geo.to_screen(b.pos));
            eprintln!("frame {} hover {:?} at {:?}", self.frame, hovered, pos);
        }
        // While dragging: the task it would become a subtask of.
        let drop_onto = match (self.drag, pointer) {
            (Some(d), Some(p)) if slot_at(geo.to_norm(p)).is_none() => {
                self.hit_test_except(&geo, p, now, d).map(|o| (o, self.subtask_target(d, o)))
            }
            _ => None,
        };

        // Interaction.
        if resp.drag_started() {
            if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                self.drag = self.hit_test(&geo, origin, now);
                if let Some(b) = self.drag.and_then(|id| self.bodies.get(&id)) {
                    self.drag_from = b.pos;
                }
                if self.drag.is_none() && show_slots {
                    self.drag_link = self.link_at(geo.to_norm(origin));
                }
            }
        }
        // Dragged past the window's edge: it becomes a system drag (e.g. into a calendar).
        if let Some(id) = self.drag {
            let (latest, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
            if let Some(p) = latest {
                self.last_drag_pos = Some(p);
            }
            let screen = ui.ctx().screen_rect().shrink(3.0);
            let outside = match latest {
                Some(p) => !screen.contains(p),
                None => down,
            };
            if outside && cfg!(target_os = "macos") {
                let back = self.drag_from;
                if let Some(b) = self.bodies.get_mut(&id) {
                    b.pos = back;
                }
                self.drag = None;
                let at = self.last_drag_pos.unwrap_or(screen.center());
                actions.push(Action::DragOut(id, at));
            }
        }
        if let (Some(id), Some(p)) = (self.drag, ui.input(|i| i.pointer.interact_pos())) {
            if resp.dragged() {
                if let Some(b) = self.bodies.get_mut(&id) {
                    b.pos = geo.to_norm(p);
                }
            }
        }
        if resp.drag_stopped() {
            if let Some(id) = self.drag.take() {
                if let (Some(b), Some(t)) = (self.bodies.get(&id), self.task(id)) {
                    let target = Scope::from_distance(b.pos.length());
                    if crate::model::at_sub_slot(b.pos) {
                        // Subtask circle: a weekly, monthly or anytime task stays where it is and
                        // gets a subtask for today. Anything else just goes back.
                        let can_sub = t.scope != Scope::Daily;
                        let back = self.drag_from;
                        if let Some(b) = self.bodies.get_mut(&id) {
                            b.pos = back;
                        }
                        if can_sub {
                            actions.push(Action::MakeSubtask(id, Vec2::ZERO));
                        }
                    } else if let Some(onto) = self.hit_test_except(&geo, geo.to_screen(b.pos), now, id).filter(|_| slot_at(b.pos).is_none()) {
                        // Dropped onto another task: it becomes that task's subtask and
                        // goes back to where it was.
                        let back = self.drag_from;
                        if let Some(b) = self.bodies.get_mut(&id) {
                            b.pos = back;
                        }
                        actions.push(Action::AttachSubtask(id, onto));
                    } else if let Some(slot) = slot_at(b.pos).filter(|_| show_slots) {
                        if t.scope == slot {
                            if !t.pinned {
                                actions.push(Action::Pin(id, slot));
                            }
                        } else {
                            // A task of another ring: link it, it stays where it was.
                            let back = self.drag_from;
                            if let Some(b) = self.bodies.get_mut(&id) {
                                b.pos = back;
                            }
                            actions.push(Action::Link(id, slot));
                        }
                    } else if t.pinned && show_slots {
                        actions.push(Action::Unpin(id, target));
                    } else if target != t.scope {
                        actions.push(Action::SetScope(id, target));
                    }
                }
            }
        }
        // A linked main task dragged out of its slot.
        if resp.drag_stopped() {
            if let Some((id, from)) = self.drag_link.take() {
                if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                    let np = geo.to_norm(p);
                    match slot_at(np) {
                        Some(s) if s == from => {}
                        Some(s) => {
                            let own = self.task(id).map(|t| t.scope);
                            if own == Some(s) {
                                actions.push(Action::Pin(id, s));
                            } else {
                                actions.push(Action::Link(id, s));
                            }
                        }
                        None => actions.push(Action::Unlink(id)),
                    }
                }
            }
        }
        if resp.double_clicked() {
            if let Some(p) = pointer {
                match hovered {
                    Some(id) => actions.push(Action::Open(id)),
                    None => actions.push(Action::Create(geo.to_norm(p))),
                }
            }
        } else if resp.clicked() {
            if let Some(id) = hovered {
                actions.push(Action::Open(id));
            } else if let Some((id, _)) = pointer.filter(|_| show_slots).and_then(|p| self.link_at(geo.to_norm(p))) {
                actions.push(Action::Open(id));
            }
        }
        if resp.secondary_clicked() {
            self.ctx_target = hovered;
            if let Some(p) = pointer {
                self.ctx_pos = geo.to_norm(p);
            }
        }

        // Delete / Backspace on the bubble under the pointer.
        if let Some(id) = hovered {
            if !ui.ctx().wants_keyboard_input()
                && ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace))
            {
                actions.push(Action::Delete(id));
            }
        }

        // Bubbles: big first so small ones stay visible on top.
        let mut order: Vec<(&Task, f32)> = self
            .tasks
            .iter()
            .filter(|t| !t.done && self.visible(t))
            .map(|t| (t, self.norm_radius(t, geo.radius, now) * geo.radius))
            .collect();
        order.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let editing = self.editor.as_ref().filter(|e| !e.is_new).map(|e| e.task.id);
        let mut picture_rects: Vec<(&'static str, Rect)> = Vec::new();
        let parents_with_subs: std::collections::HashSet<i64> =
            self.tasks.iter().filter(|t| !t.done).filter_map(|t| t.parent).collect();
        for (t, r) in &order {
            if let Some(b) = self.bodies.get(&t.id) {
                let hl = hovered == Some(t.id)
                    || editing == Some(t.id)
                    || self.drag == Some(t.id)
                    || matches!(drop_onto, Some((o, Ok(_))) if o == t.id)
                    || matches!(self.drop_hover, Some((_, _, Some(links::DropTarget::Task(id)))) if id == t.id)
                    || (self.legend_hover.is_some() && t.mark == self.legend_hover);
                let has_subs = parents_with_subs.contains(&t.id);
                Self::draw_bubble(&painter, geo.to_screen(b.pos), *r, t, hl, false, now, show_progress, has_subs);
                if self.screenshot.is_some() {
                    let c = geo.to_screen(b.pos);
                    if !t.resources.is_empty() {
                        picture_rects.push(("bubble_links", Rect::from_center_size(c, egui::vec2(*r, *r))));
                    }
                    if t.scope == Scope::Weekly && !t.pinned {
                        picture_rects.push(("bubble_weekly", Rect::from_center_size(c, egui::vec2(*r, *r))));
                    }
                    if t.scope == Scope::Monthly && !t.pinned && t.link.is_none() {
                        picture_rects.push(("bubble_monthly", Rect::from_center_size(c, egui::vec2(*r, *r))));
                    }
                    if t.scope == Scope::Someday && t.resources.is_empty() {
                        picture_rects.push(("bubble_anytime", Rect::from_center_size(c, egui::vec2(*r, *r))));
                    }
                    picture_rects.push(("center", Rect::from_center_size(geo.center + egui::vec2(geo.radius * 0.14, 0.0), egui::vec2(4.0, 4.0))));
                    picture_rects.push(("sub_slot", Rect::from_center_size(geo.to_screen(crate::model::sub_slot().0), egui::vec2(4.0, 4.0))));
                }
            }
        }
        if self.screenshot.is_some() {
            // A spot in today's ring that no circle covers (for drop tests).
            let (_, b) = Scope::Daily.bounds();
            for k in 0..24 {
                let a = std::f32::consts::TAU * k as f32 / 24.0;
                let np = Vec2::angled(a) * b * 0.62;
                let p = geo.to_screen(np);
                if self.hit_test(&geo, p, now).is_none()
                    && crate::model::slot_at(np).is_none()
                    && !crate::model::at_sub_slot(np)
                    && self.tasks.iter().filter(|t| !t.done).all(|t| {
                        self.bodies.get(&t.id).map(|bd| (geo.to_screen(bd.pos) - p).length() > self.norm_radius(t, geo.radius, now) * geo.radius + 40.0).unwrap_or(true)
                    })
                {
                    picture_rects.push(("free_daily", Rect::from_center_size(p, egui::vec2(4.0, 4.0))));
                    break;
                }
            }
        }
        self.ui_rects.extend(picture_rects);
        // Subtask and main task: a thin dashed line while one of them is pointed at or open.
        if let Some(focus) = hovered.or(editing).or(self.drag) {
            let mut pairs: Vec<(i64, i64)> = Vec::new();
            if let Some(p) = self.task(focus).and_then(|t| t.parent) {
                pairs.push((focus, p));
            }
            for t in self.tasks.iter().filter(|t| !t.done && t.parent == Some(focus)) {
                pairs.push((t.id, focus));
            }
            for (a, b) in pairs {
                let (Some(ba), Some(bb)) = (self.bodies.get(&a), self.bodies.get(&b)) else { continue };
                let (pa, pb) = (geo.to_screen(ba.pos), geo.to_screen(bb.pos));
                painter.extend(Shape::dashed_line(&[pa, pb], Stroke::new(1.6, Color32::from_rgb(150, 220, 160)), 6.0, 5.0));
            }
        }
        // Preview of a task being created.
        if let Some(ed) = self.editor.as_mut() {
            if ed.is_new {
                let r = (importance_base_radius(ed.task.importance) * (geo.radius / 400.0).clamp(0.55, 1.8)).max(10.0);
                let c = geo.to_screen(ed.pos);
                Self::draw_bubble(&painter, c, r, &ed.task, true, true, now, show_progress, false);
            }
            ed.screen_pos = geo.to_screen(ed.pos);
        }

        // A linked main task being dragged out of its slot follows the pointer.
        if let (Some((id, _)), Some(p)) = (self.drag_link, pointer) {
            if let Some(t) = self.task(id) {
                let col = urgency_color(effective_urgency(t, now));
                painter.circle_filled(p, 16.0, col.gamma_multiply(0.6));
                painter.circle_stroke(p, 16.0, Stroke::new(1.5, ACCENT));
                let hint = match slot_at(geo.to_norm(p)) {
                    Some(s) => tf!("» Haupttask ({})", "» Main task ({})", s.label()),
                    None => i18n::t("» Verknüpfung lösen", "» Remove link").to_string(),
                };
                painter.text(p + egui::vec2(0.0, -30.0), Align2::CENTER_CENTER, hint, FontId::proportional(13.0), Color32::WHITE);
            }
        }

        // Drop hint while dragging.
        if let (Some(_), Some(p)) = (self.drag, pointer) {
            let np = geo.to_norm(p);
            let target = Scope::from_distance(np.length());
            let from = self.drag.and_then(|id| self.task(id)).map(|t| t.scope);
            let hint = match slot_at(np).filter(|_| show_slots) {
                None if drop_onto.is_some() => match &drop_onto {
                    Some((_, Ok(main))) => {
                        let title = self.task(*main).map(Self::short_title).unwrap_or_default();
                        tf!("» Teilaufgabe von „{}“", "» Subtask of “{}”", ellipsize(&title, 28))
                    }
                    Some((_, Err(why))) => why.clone(),
                    None => String::new(),
                },
                Some(s) => tf!("» Haupttask ({})", "» Main task ({})", s.label()),
                None if crate::model::at_sub_slot(np) && from.map(|s| s != Scope::Daily).unwrap_or(false) => {
                    i18n::t("» Teilaufgabe für heute", "» Subtask for today").to_string()
                }
                None => format!("» {}", target.label()),
            };
            painter.text(
                p + egui::vec2(0.0, -34.0),
                Align2::CENTER_CENTER,
                hint,
                FontId::proportional(13.0),
                Color32::WHITE,
            );
        }

        if self.tasks.iter().all(|t| t.done) {
            painter.text(
                geo.center,
                Align2::CENTER_CENTER,
                i18n::t("Doppelklick in einen Kreis\nlegt eine Aufgabe an", "Double-click inside a circle\nto add a task"),
                FontId::proportional(16.0),
                Color32::from_rgb(190, 200, 228),
            );
        }

        // Tooltip with title + abstract.
        let resp = if let (Some(id), None) = (hovered, self.drag) {
            if let Some(t) = self.task(id).cloned() {
                let g = growth_factor(&t, &self.settings, now);
                resp.on_hover_ui_at_pointer(|ui| {
                    ui.set_max_width(300.0);
                    ui.label(RichText::new(Self::short_title(&t)).strong().size(15.0));
                    if !t.summary.trim().is_empty() {
                        ui.label(&t.summary);
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(tf!(
                            "{} · Wichtigkeit {} · Dringlichkeit {} · Größe {}",
                            "{} · importance {} · urgency {} · size {}",
                            t.scope.label(),
                            ["A", "B", "C"][t.importance as usize],
                            ["A", "B", "C", "D"][t.urgency as usize],
                            SIZE_NAMES[t.size.min(4) as usize]
                        ))
                        .small(),
                    );
                    if let Some(d) = t.due.filter(|_| t.scope != Scope::Someday) {
                        let txt = if is_overdue(&t, now) {
                            RichText::new(tf!("Überfällig seit {}", "Overdue since {}", format_due(d))).color(Color32::from_rgb(255, 120, 120))
                        } else {
                            RichText::new(tf!("Fällig {}", "Due {}", format_due(d)))
                        };
                        ui.label(txt.small().strong());
                    }
                    ui.label(
                        RichText::new(tf!(
                            "Eingestellt {} · gewachsen +{:.0} %",
                            "Added {} · grown +{:.0} %",
                            format_ts(t.created),
                            (g - 1.0) * 100.0
                        ))
                        .small()
                        .weak(),
                    );
                    if let Some(p) = t.parent.and_then(|pid| self.task(pid)) {
                        ui.label(RichText::new(tf!("Teilaufgabe von „{}“", "Subtask of “{}”", Self::short_title(p))).small().strong());
                    }
                    let open_subs = self.tasks.iter().filter(|x| x.parent == Some(t.id) && !x.done).count();
                    if open_subs > 0 {
                        ui.label(RichText::new(tf!("{} offene Teilaufgabe(n)", "{} open subtask(s)", open_subs)).small());
                    }
                    if !t.resources.is_empty() {
                        ui.label(
                            RichText::new(tf!(
                                "{} Link(s) – Rechtsklick › Links",
                                "{} link(s) – right-click › Links",
                                t.resources.len()
                            ))
                            .small(),
                        );
                    }
                    ui.label(RichText::new(i18n::t("Klicken zum Öffnen · Ziehen zum Verschieben", "Click to open · drag to move")).small().weak());
                })
            } else {
                resp
            }
        } else {
            resp
        };

        // Right-click menu.
        let target = self.ctx_target.and_then(|id| self.task(id).cloned());
        // Links of the menu: a main task's links and open subtasks; for a subtask its main
        // task and the main task's links.
        let menu_links: Vec<MenuLink> = match &target {
            Some(t) => {
                let mut v: Vec<MenuLink> = Vec::new();
                match t.parent.and_then(|pid| self.task(pid)) {
                    Some(p) => {
                        v.push(MenuLink::Task(p.id, tf!("Haupttask · {}", "Main task · {}", ellipsize(&Self::short_title(p), 40))));
                        if let Some(top) = self.task(self.root_of(t.id)) {
                            v.extend(top.resources.iter().cloned().map(MenuLink::Res));
                        }
                    }
                    None => v.extend(t.resources.iter().cloned().map(MenuLink::Res)),
                }
                v.extend(
                    self.tasks
                        .iter()
                        .filter(|x| x.parent == Some(t.id) && !x.done)
                        .map(|x| MenuLink::Task(x.id, format!("Sub · {}", ellipsize(&Self::short_title(x), 44)))),
                );
                v
            }
            None => Vec::new(),
        };
        let ctx_pos = self.ctx_pos;
        let show_main = self.settings.show_main_slot;
        let level_names: Vec<String> = (0..self.settings.levels.len()).map(|i| self.settings.level_name(i)).collect();
        let cur_level = self.settings.current_level as usize;
        resp.context_menu(|ui| {
            if let Some(t) = &target {
                ui.label(RichText::new(Self::short_title(t)).strong());
                ui.separator();
                if ui.button(i18n::t("Öffnen", "Open")).clicked() {
                    actions.push(Action::Open(t.id));
                    ui.close();
                }
                let done_label = if t.done_note.trim().is_empty() {
                    i18n::t("Erledigt ✔ … (Notiz schreiben)", "Done ✔ … (write a note)")
                } else {
                    i18n::t("Erledigt ✔", "Done ✔")
                };
                if ui.button(done_label).clicked() {
                    actions.push(Action::Complete(t.id));
                    ui.close();
                }
                #[cfg(target_os = "macos")]
                if ui
                    .button(tf!(
                        "In den Kalender eintragen ({} Min)",
                        "Add to the calendar ({} min)",
                        if t.size == 0 { 15 } else { 60 }
                    ))
                    .on_hover_text(i18n::t(
                        "Öffnet den Termin in Outlook – dort Zeit anpassen und speichern",
                        "Opens the appointment in Outlook – adjust the time there and save",
                    ))
                    .clicked()
                {
                    actions.push(Action::OpenInCalendar(t.id));
                    ui.close();
                }
                if t.link.is_some() && show_main {
                    if ui.button(i18n::t("Haupttask-Verknüpfung lösen", "Remove main-task link")).clicked() {
                        actions.push(Action::Unlink(t.id));
                        ui.close();
                    }
                }
                if t.scope != Scope::Someday && show_main {
                    let label = if t.pinned {
                        i18n::t("Aus dem Haupttask-Platz lösen", "Release from the main-task slot")
                    } else {
                        i18n::t("Als Haupttask festlegen", "Make it the main task")
                    };
                    if ui.button(label).clicked() {
                        actions.push(if t.pinned { Action::Unpin(t.id, t.scope) } else { Action::Pin(t.id, t.scope) });
                        ui.close();
                    }
                }
                // Up to five links right in the menu, more in a "Links" submenu.
                let link_button = |ui: &mut egui::Ui, entry: &MenuLink, actions: &mut Vec<Action>| {
                    let (label, hover, action) = match entry {
                        MenuLink::Res(r) => (
                            format!("{} · {}", links::kind_label(r.kind), ellipsize(&r.title, 44)),
                            match (&r.mail, &r.event) {
                                (Some(_), _) => r.title.clone(),
                                (_, Some(e)) => links::event_when(e),
                                _ => r.target.clone(),
                            },
                            Action::OpenResource(r.clone()),
                        ),
                        MenuLink::Task(id, label) => (label.clone(), i18n::t("Öffnen", "Open").to_string(), Action::Open(*id)),
                    };
                    // A small chain in front: it's a link.
                    let resp = ui
                        .horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
                            links::paint_chain(ui.painter(), rect.center(), 3.4, Color32::from_rgb(140, 190, 255));
                            ui.button(label).on_hover_text(hover)
                        })
                        .inner;
                    if resp.clicked() {
                        actions.push(action);
                        ui.close();
                    }
                };
                if !menu_links.is_empty() && menu_links.len() <= LINKS_IN_MENU {
                    ui.separator();
                    for e in &menu_links {
                        link_button(ui, e, actions);
                    }
                    ui.separator();
                } else if menu_links.len() > LINKS_IN_MENU {
                    ui.menu_button(tf!("Links ({})", "Links ({})", menu_links.len()), |ui| {
                        for e in &menu_links {
                            link_button(ui, e, actions);
                        }
                    });
                }
                ui.menu_button(i18n::t("Verschieben nach", "Move to"), |ui| {
                    for s in Scope::ALL {
                        if ui.add_enabled(s != t.scope, egui::Button::new(s.label())).clicked() {
                            actions.push(Action::SetScope(t.id, s));
                            ui.close();
                        }
                    }
                });
                if level_names.len() > 1 {
                    ui.menu_button(i18n::t("Ebene wechseln", "Change level"), |ui| {
                        for (i, name) in level_names.iter().enumerate() {
                            let here = i == cur_level;
                            let label = if here { tf!("{} (hier)", "{} (here)", name) } else { name.clone() };
                            if ui.add_enabled(!here, egui::Button::new(label)).clicked() {
                                actions.push(Action::MoveToLevel(t.id, i as u8));
                                ui.close();
                            }
                        }
                    });
                }
                ui.separator();
                if ui.button(RichText::new(i18n::t("Löschen", "Delete")).color(Color32::from_rgb(255, 120, 120))).clicked() {
                    actions.push(Action::Delete(t.id));
                    ui.close();
                }
            } else {
                let scope = Scope::from_distance(ctx_pos.length());
                if ui.button(tf!("Neue Aufgabe ({}) hier", "New task ({}) here", scope.label())).clicked() {
                    actions.push(Action::Create(ctx_pos));
                    ui.close();
                }
            }
        });

        let _ = Rect::NOTHING;
    }

    /// The task window: a modal sized to the app window. Wide: texts | settings | links;
    /// narrower: texts and settings | links; small: one column. The middle part scrolls,
    /// the buttons stay visible at the bottom.
    fn editor_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let now = crate::model::now().timestamp();
        let settings = self.settings.clone();
        let mut rects: Vec<(&'static str, Rect)> = Vec::new();
        self.editor_rect = None;
        self.done_note_rect = None;
        let note_drop = matches!(self.drop_hover, Some((_, _, Some(links::DropTarget::DoneNote))));
        let viewer_open = self.mail_view.is_some() || self.event_view.is_some();
        // Main task (for a subtask) and open subtasks (for a main task) of the task shown.
        let rel = match self.editor.as_ref() {
            Some(ed) => EditorRel {
                parent: ed.task.parent.map(|pid| {
                    let info = self.task(pid).map(|_| {
                        let top = self.root_of(pid);
                        let chain: Vec<(i64, String)> = self
                            .chain_above(ed.task.id)
                            .into_iter()
                            .filter_map(|id| self.task(id).map(|t| (id, Self::short_title(t))))
                            .collect();
                        (chain, top, self.task(top).map(|t| t.resources.clone()).unwrap_or_default())
                    });
                    (pid, info)
                }),
                subs: if ed.is_new {
                    Vec::new()
                } else {
                    self.tasks
                        .iter()
                        .filter(|x| x.parent == Some(ed.task.id) && !x.done)
                        .map(|x| links::SubRow { id: x.id, title: Self::short_title(x) })
                        .collect()
                },
                subs_done: self.tasks.iter().filter(|x| x.parent == Some(ed.task.id) && x.done).count(),
            },
            None => return,
        };
        let Some(ed) = self.editor.as_mut() else { return };
        let title = if ed.task.parent.is_some() {
            i18n::t("Teilaufgabe", "Subtask")
        } else if ed.is_new {
            i18n::t("Neue Aufgabe", "New task")
        } else {
            i18n::t("Aufgabe", "Task")
        };

        let screen = ctx.screen_rect();
        let width = (screen.width() - 48.0).clamp(300.0, 1180.0);
        let height = (screen.height() - 48.0).max(300.0);
        let cols = if width >= 1000.0 {
            3
        } else if width >= 640.0 {
            2
        } else {
            1
        };
        let mut close = false;
        let frame = egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::same(14)).corner_radius(10);
        let shown = egui::Modal::new(egui::Id::new(("editor", ed.task.id, ed.is_new)))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(120))
            .show(ctx, |ui| {
                ui.set_width(width - 28.0);
                ui.set_max_height(height - 28.0);
                // Header.
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(18.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(RichText::new("×").size(18.0)).frame(false))
                            .on_hover_text(i18n::t("Schließen und speichern (Esc)", "Close and save (Esc)"))
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                ui.separator();
                let footer_h = 40.0;
                let body_h = (ui.available_height() - footer_h).max(120.0);
                let t = &mut ed.task;
                let gap = 18.0;
                egui::ScrollArea::vertical()
                    .id_salt("editor_body")
                    .max_height(body_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let full = ui.available_width();
                        match cols {
                            3 => {
                                let w_text = (full - 2.0 * gap) * 0.36;
                                let w_set = (full - 2.0 * gap) * 0.38;
                                let w_links = full - 2.0 * gap - w_text - w_set;
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    column(ui, w_text, body_h, |ui| {
                                        editor_texts(ui, t, &mut ed.focus_title, actions, (body_h - 190.0).max(160.0))
                                    });
                                    column(ui, w_set + gap + w_links, body_h, |ui| {
                                        ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x = gap;
                                            column(ui, w_set, 10.0, |ui| editor_settings(ui, t, &settings, now));
                                            column(ui, w_links, 10.0, |ui| {
                                                editor_links(ui, t, &rel, actions, &mut rects);
                                                ui.add_space(6.0);
                                                ui.separator();
                                                editor_extras(ui, t, ed.is_new, &settings, now);
                                            });
                                        });
                                        if !ed.is_new {
                                            ui.add_space(10.0);
                                            editor_done_note(ui, t, &mut ed.focus_note, note_drop, actions, &mut rects, 170.0);
                                        }
                                    });
                                });
                            }
                            2 => {
                                let w_main = (full - gap) * 0.64;
                                let w_links = full - gap - w_main;
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    column(ui, w_main, 4000.0, |ui| {
                                        editor_texts(ui, t, &mut ed.focus_title, actions, 220.0);
                                        ui.add_space(6.0);
                                        ui.separator();
                                        editor_settings(ui, t, &settings, now);
                                    });
                                    column(ui, w_links, 4000.0, |ui| {
                                        editor_links(ui, t, &rel, actions, &mut rects);
                                        ui.add_space(6.0);
                                        ui.separator();
                                        editor_extras(ui, t, ed.is_new, &settings, now);
                                        if !ed.is_new {
                                            ui.add_space(10.0);
                                            editor_done_note(ui, t, &mut ed.focus_note, note_drop, actions, &mut rects, 150.0);
                                        }
                                    });
                                });
                            }
                            _ => {
                                editor_texts(ui, t, &mut ed.focus_title, actions, 200.0);
                                ui.separator();
                                editor_settings(ui, t, &settings, now);
                                editor_extras(ui, t, ed.is_new, &settings, now);
                                ui.separator();
                                editor_links(ui, t, &rel, actions, &mut rects);
                                if !ed.is_new {
                                    ui.add_space(10.0);
                                    editor_done_note(ui, t, &mut ed.focus_note, note_drop, actions, &mut rects, 140.0);
                                }
                            }
                        }
                    });
                ui.separator();
                // Footer: always visible. Left: save, right: delete.
                ui.horizontal(|ui| {
                    let save = egui::Button::new(RichText::new(i18n::t("Speichern", "Save")).strong().color(Color32::WHITE))
                        .fill(Color32::from_rgb(52, 120, 220));
                    let r = ui.add(save).on_hover_text(i18n::t("Strg+Enter", "Ctrl+Enter"));
                    rects.push(("save", r.rect));
                    if r.clicked() {
                        actions.push(Action::SaveEditor);
                    }
                    if !ed.is_new {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button(RichText::new(i18n::t("Löschen", "Delete")).color(Color32::from_rgb(255, 120, 120)))
                                .on_hover_text(i18n::t("Strg+Z holt sie zurück", "Ctrl+Z brings it back"))
                                .clicked()
                            {
                                actions.push(Action::Delete(ed.task.id));
                            }
                        });
                    }
                });
            });
        self.editor_rect = Some(shown.response.rect);
        self.done_note_rect = rects.iter().find(|(k, _)| *k == "done_note_area").map(|(_, r)| *r);
        self.ui_rects.insert("editor", shown.response.rect);
        self.ui_rects.extend(rects);
        // Closing always saves; only a new task nothing was typed into is dropped.
        let untouched_new = self.editor.as_ref().map(|e| {
            e.is_new && e.task.title.trim().is_empty() && e.task.summary.trim().is_empty() && e.task.detail.trim().is_empty() && e.task.resources.is_empty()
        });
        let close_action = || if untouched_new == Some(true) { Action::CancelEditor } else { Action::SaveEditor };
        if close {
            actions.push(close_action());
            return;
        }
        // Keys belong to a mail or appointment view opened on top.
        if viewer_open {
            return;
        }
        let (enter, esc) = ctx.input(|i| {
            (
                i.key_pressed(Key::Enter) && (i.modifiers.command || i.modifiers.ctrl),
                i.key_pressed(Key::Escape),
            )
        });
        if enter {
            actions.push(Action::SaveEditor);
        } else if esc {
            actions.push(close_action());
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let mut open = self.show_settings;
        let mut changed = false;
        let location = match &self.db.path {
            Some(p) => p.display().to_string(),
            None => i18n::t("nur im Arbeitsspeicher (Bildmodus)", "in memory only (picture mode)").to_string(),
        };
        let backups = self.db.list_backups().len();
        let level_counts = self.level_counts();
        let s = &mut self.settings;
        egui::Window::new(i18n::t("Einstellungen", "Settings")).id(egui::Id::new("settings_window"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(i18n::t("Sprache", "Language")).strong());
                    for l in Lang::ALL {
                        if ui.selectable_label(s.language == l, l.name()).clicked() && s.language != l {
                            s.language = l;
                            i18n::set(l);
                            changed = true;
                        }
                    }
                });
                ui.separator();
                // Levels: 1 to 3, names up to 16 characters; a level with entries can't be removed.
                ui.label(RichText::new(i18n::t("Ebenen", "Levels")).strong());
                ui.label(
                    RichText::new(i18n::t(
                        "Jede Ebene hat eigene Kreise, Burn-down, Verlauf und Tracking. Eine Ebene mit Einträgen kann nicht gelöscht werden.",
                        "Each level has its own circles, burn-down, history and tracking. A level with entries can't be removed.",
                    ))
                    .small()
                    .weak(),
                );
                let n = s.levels.len();
                egui::Grid::new("levels").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
                    for i in 0..n {
                        let (r, g, b) = {
                            let c = LEVEL_COLORS[i % LEVEL_COLORS.len()];
                            (c.r(), c.g(), c.b())
                        };
                        dot(ui, Color32::from_rgb(r, g, b));
                        let resp = ui.add_sized(
                            [170.0, 22.0],
                            egui::TextEdit::singleline(&mut s.levels[i])
                                .char_limit(crate::model::LEVEL_NAME_MAX)
                                .hint_text(tf!("Ebene {}", "Level {}", i + 1)),
                        );
                        changed |= resp.changed();
                        let count = level_counts.get(i).copied().unwrap_or(0);
                        ui.label(RichText::new(tf!("{} Einträge", "{} entries", count)).small().weak());
                        let can = n > 1 && count == 0;
                        let x = ui.add_enabled(can, egui::Button::new(RichText::new("×").color(Color32::from_rgb(255, 120, 120))));
                        let x = if can {
                            x.on_hover_text(i18n::t("Ebene entfernen", "Remove level"))
                        } else if n <= 1 {
                            x.on_disabled_hover_text(i18n::t("Mindestens eine Ebene bleibt", "At least one level stays"))
                        } else {
                            x.on_disabled_hover_text(i18n::t(
                                "Noch Einträge in dieser Ebene – erst per Rechtsklick › Ebene wechseln verschieben oder Datei › Neue Datenbank anlegen",
                                "This level still has entries – move them (right-click › Change level) or use File › New database",
                            ))
                        };
                        if x.clicked() {
                            actions.push(Action::RemoveLevel(i as u8));
                        }
                        ui.end_row();
                    }
                });
                if n < crate::model::MAX_LEVELS
                    && ui.button(i18n::t("+ Ebene hinzufügen", "+ Add level")).clicked()
                {
                    s.levels.push(tf!("Ebene {}", "Level {}", n + 1));
                    changed = true;
                }
                ui.separator();
                ui.label(RichText::new(i18n::t("Wachstum", "Growth")).strong());
                ui.label(
                    RichText::new(i18n::t("Aufgaben starten in Standardgröße und wachsen nur während der Arbeitszeit, Montag bis Freitag.", "Tasks start at standard size and grow only during work time, Monday to Friday."))
                        .small()
                        .weak(),
                );
                egui::Grid::new("growth").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label(i18n::t("Tagesaufgaben, pro Arbeitsstunde", "Daily tasks, per work hour"));
                    changed |= ui.add(egui::DragValue::new(&mut s.daily_pct_per_hour).range(0.0..=100.0).speed(0.5).suffix(" %")).changed();
                    ui.end_row();
                    ui.label(i18n::t("Wochenaufgaben, pro Werktag", "Weekly tasks, per workday"));
                    changed |= ui.add(egui::DragValue::new(&mut s.weekly_pct_per_day).range(0.0..=100.0).speed(0.5).suffix(" %")).changed();
                    ui.end_row();
                    ui.label(i18n::t("Monatsaufgaben, pro Arbeitswoche", "Monthly tasks, per work week"));
                    changed |= ui.add(egui::DragValue::new(&mut s.monthly_pct_per_week).range(0.0..=100.0).speed(0.5).suffix(" %")).changed();
                    ui.end_row();
                    ui.label(i18n::t("Irgendwann, pro Monat", "Anytime, per month"));
                    changed |= ui.add(egui::DragValue::new(&mut s.someday_pct_per_month).range(0.0..=100.0).speed(0.5).suffix(" %")).changed();
                    ui.end_row();
                    ui.label(i18n::t("Arbeitszeit", "Work time"));
                    ui.horizontal(|ui| {
                        ui.label(i18n::t("von", "from"));
                        changed |= ui.add(egui::DragValue::new(&mut s.work_start_hour).range(0..=23).suffix(":00")).changed();
                        ui.label(i18n::t("bis", "to"));
                        changed |= ui.add(egui::DragValue::new(&mut s.work_end_hour).range(1..=24).suffix(":00")).changed();
                    });
                    ui.end_row();
                    ui.label(RichText::new(i18n::t("Kapazität", "Capacity")).strong());
                    ui.label(
                        RichText::new(i18n::t(
                            "So viele S-Aufgaben passen in den Zeitraum; nächste Größe = Faktor × vorherige",
                            "How many S tasks fit into the period; next size = factor × previous",
                        ))
                        .small()
                        .weak(),
                    );
                    ui.end_row();
                    for (i, scope) in [Scope::Daily, Scope::Weekly, Scope::Monthly].iter().enumerate() {
                        ui.label(scope.label());
                        ui.horizontal(|ui| {
                            changed |= ui
                                .add(egui::DragValue::new(&mut s.capacity[i]).range(1.0..=999.0).speed(0.2).max_decimals(1).suffix(" × S"))
                                .changed();
                            // One factor per size step of this zone: M = x·S, L = x·M, XL = x·L.
                            let steps = sizes_for(*scope) as usize - 1;
                            for k in 0..steps {
                                let (big, small) = (SIZE_NAMES[k + 1], SIZE_NAMES[k]);
                                changed |= ui
                                    .add(
                                        egui::DragValue::new(&mut s.size_factors[i][k])
                                            .range(1.0..=10.0)
                                            .speed(0.05)
                                            .max_decimals(1)
                                            .prefix(format!("{big} = "))
                                            .suffix(format!(" × {small}")),
                                    )
                                    .changed();
                            }
                        });
                        ui.end_row();
                    }
                    ui.label(i18n::t("Größte Größe", "Maximum size"));
                    changed |= ui.add(egui::DragValue::new(&mut s.max_factor).range(1.0..=6.0).speed(0.05).prefix("× ")).changed();
                    ui.end_row();
                    ui.label(i18n::t("Bewegung", "Motion"));
                    changed |= ui.add(egui::Slider::new(&mut s.motion, 0.0..=4.0).show_value(false)).changed();
                    ui.end_row();
                });
                if s.work_end_hour <= s.work_start_hour {
                    s.work_end_hour = (s.work_start_hour + 1).min(24);
                }
                ui.add_space(6.0);
                if ui.button(i18n::t("Standardwerte", "Defaults")).clicked() {
                    let keep = s.clone();
                    *s = Settings::default();
                    s.language = keep.language;
                    s.mark_labels = keep.mark_labels;
                    s.view = keep.view;
                    s.period = keep.period;
                    s.levels = keep.levels;
                    s.current_level = keep.current_level;
                    changed = true;
                }
                ui.separator();
                ui.label(RichText::new(i18n::t("Speicherort", "Storage location")).strong());
                ui.label(RichText::new(&location).small());
                ui.label(
                    RichText::new(tf!(
                        "{backups} von {} täglichen Sicherungen vorhanden",
                        "{backups} of {} daily backups present",
                        crate::db::BACKUPS_TO_KEEP
                    ))
                    .small()
                    .weak(),
                );
            });
        if changed {
            self.db.save_settings(&self.settings);
        }
        self.show_settings = open;
    }

    /// "Verlauf löschen": pick day / week / month / everything, then type the random
    /// four-digit number shown to really delete.
    fn purge_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(dlg) = self.purge.as_mut() else { return };
        let level = self.settings.level_name(self.settings.current_level as usize);
        let counts: Vec<usize> = HistRange::ALL
            .iter()
            .map(|r| {
                let since = r.since();
                self.tasks.iter().filter(|t| t.done && t.done_at.unwrap_or(t.created) >= since).count()
            })
            .collect();
        let mut close = false;
        let mut confirm = None;
        let mut rects: Vec<(&'static str, Rect)> = Vec::new();
        egui::Modal::new(egui::Id::new("purge_history")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(tf!("Verlauf löschen – {}", "Delete history – {}", level)).size(18.0).strong());
            ui.label(
                RichText::new(i18n::t(
                    "Welche erledigten Aufgaben dieser Ebene sollen gelöscht werden?",
                    "Which finished tasks of this level should be deleted?",
                ))
                .weak(),
            );
            ui.add_space(6.0);
            for (k, r) in HistRange::ALL.iter().enumerate() {
                let sel = dlg.range == Some(*r);
                let resp = ui.selectable_label(sel, tf!("{}  –  {} Aufgabe(n)", "{}  –  {} task(s)", r.label(), counts[k]));
                if k == 2 {
                    rects.push(("purge_month", resp.rect));
                }
                if resp.clicked() {
                    dlg.range = Some(*r);
                    dlg.input.clear();
                }
            }
            if let Some(r) = dlg.range {
                let k = HistRange::ALL.iter().position(|x| *x == r).unwrap_or(0);
                ui.add_space(8.0);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(i18n::t("Zum Bestätigen diese Zahl eingeben:", "To confirm, type this number:"));
                    ui.label(RichText::new(format!("{}", dlg.code)).size(22.0).strong().monospace().color(Color32::from_rgb(255, 200, 90)));
                });
                let te = ui.add(
                    egui::TextEdit::singleline(&mut dlg.input)
                        .char_limit(4)
                        .desired_width(90.0)
                        .font(egui::TextStyle::Monospace)
                        .hint_text("0000"),
                );
                rects.push(("purge_input", te.rect));
                let ok = dlg.input.trim() == dlg.code.to_string() && counts[k] > 0;
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let del = ui.add_enabled(
                        ok,
                        egui::Button::new(
                            RichText::new(tf!("{} Aufgabe(n) löschen", "Delete {} task(s)", counts[k])).strong().color(Color32::WHITE),
                        )
                        .fill(if ok { Color32::from_rgb(190, 60, 60) } else { Color32::from_gray(60) }),
                    );
                    rects.push(("purge_delete", del.rect));
                    if del.clicked() {
                        confirm = Some(r);
                    }
                    if counts[k] == 0 {
                        ui.label(RichText::new(i18n::t("Nichts zu löschen.", "Nothing to delete.")).weak());
                    } else {
                        ui.label(RichText::new(i18n::t("Strg+Z holt sie zurück.", "Ctrl+Z brings them back.")).small().weak());
                    }
                });
            }
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if ui.button(i18n::t("Abbrechen", "Cancel")).clicked() {
                    close = true;
                }
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                close = true;
            }
        });
        self.ui_rects.extend(rects);
        if let Some(r) = confirm {
            actions.push(Action::PurgeHistory(r));
        } else if close {
            self.purge = None;
        }
    }

    /// "Neue Datenbank": only possible when the newest backup holds exactly the current data.
    fn new_db_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(state) = self.new_db.clone() else { return };
        let mut close = false;
        let mut backup = false;
        egui::Modal::new(egui::Id::new("new_database")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(i18n::t("Neue Datenbank anlegen", "New database")).size(18.0).strong());
            ui.label(i18n::t(
                "Fängt mit einer leeren Datenbank neu an: alle Aufgaben aller Ebenen, der Verlauf und die Zeiterfassung werden geleert. Ebenen und Einstellungen bleiben.",
                "Starts again with an empty database: all tasks of all levels, the history and the time tracking are emptied. Levels and settings stay.",
            ));
            ui.label(
                RichText::new(i18n::t(
                    "Damit nichts verloren geht, geht das nur direkt nach einer Sicherung. Die bisherige Datenbank wird zusätzlich im Ordner „Archiv“ abgelegt.",
                    "So nothing is lost, this only works right after a backup. The old database is also kept in the “Archiv” folder.",
                ))
                .small()
                .weak(),
            );
            ui.add_space(8.0);
            let ready = matches!(state, Ok(Some((_, true))));
            let (text, col) = match &state {
                Ok(Some((name, true))) => (
                    tf!("✔ Sicherung {} – seitdem nichts geändert.", "✔ Backup {} – nothing changed since.", name),
                    Color32::from_rgb(120, 200, 140),
                ),
                Ok(Some((name, false))) => (
                    tf!(
                        "Seit der letzten Sicherung ({}) wurde etwas geändert. Erst sichern.",
                        "Something changed since the last backup ({}). Back up first.",
                        name
                    ),
                    Color32::from_rgb(255, 190, 90),
                ),
                Ok(None) => (
                    i18n::t("Noch keine Sicherung vorhanden. Erst sichern.", "No backup yet. Back up first.").to_string(),
                    Color32::from_rgb(255, 190, 90),
                ),
                Err(e) => (tf!("Sicherung nicht lesbar: {e}", "Backup not readable: {e}"), Color32::from_rgb(255, 130, 130)),
            };
            ui.label(RichText::new(text).color(col));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if !ready && ui.button(i18n::t("Jetzt sichern", "Back up now")).clicked() {
                    backup = true;
                }
                let go = ui.add_enabled(
                    ready,
                    egui::Button::new(RichText::new(i18n::t("Neue Datenbank anlegen", "Create new database")).strong().color(Color32::WHITE))
                        .fill(if ready { Color32::from_rgb(190, 60, 60) } else { Color32::from_gray(60) }),
                );
                if go.clicked() {
                    actions.push(Action::NewDatabase);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(i18n::t("Abbrechen", "Cancel")).clicked() {
                        close = true;
                    }
                });
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                close = true;
            }
        });
        if backup {
            actions.push(Action::BackupNow);
        }
        if close {
            self.new_db = None;
        }
    }

    /// History: the finished tasks, newest first, 10 per page.
    fn history_view(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        const PER_PAGE: usize = 10;
        let mut done: Vec<Task> = self.tasks.iter().filter(|t| t.done).cloned().collect();
        done.sort_by_key(|t| std::cmp::Reverse(t.done_at.unwrap_or(t.created)));
        let pages = done.len().div_ceil(PER_PAGE).max(1);
        self.history_page = self.history_page.min(pages - 1);
        let page = self.history_page;

        let width = ui.available_width().min(760.0);
        let pad = ((ui.available_width() - width) * 0.5).max(0.0);
        ui.add_space(14.0);
        let column = Rect::from_min_size(
            Pos2::new(ui.max_rect().left() + pad, ui.cursor().top()),
            egui::vec2(width, ui.available_height()),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
            {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(i18n::t("Verlauf – erledigte Aufgaben", "History – finished tasks")).size(18.0).strong());
                    let del = ui
                        .add_enabled(
                            !done.is_empty(),
                            egui::Button::new(RichText::new(i18n::t("Verlauf löschen …", "Delete history …")).color(Color32::from_rgb(255, 130, 130))),
                        )
                        .on_hover_text(i18n::t(
                            "Erledigte Aufgaben dieser Ebene löschen: Tag, Woche, Monat oder alles",
                            "Delete this level's finished tasks: day, week, month or everything",
                        ));
                    self.ui_rects.insert("history_delete", del.rect);
                    if del.clicked() {
                        let code = 1000 + ((self.rng.f32() * 9000.0) as u16).min(8999);
                        self.purge = Some(PurgeDialog { range: None, code, input: String::new() });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(page + 1 < pages, egui::Button::new("»")).on_hover_text(i18n::t("Letzte Seite", "Last page")).clicked() {
                            self.history_page = pages - 1;
                        }
                        if ui.add_enabled(page + 1 < pages, egui::Button::new("›")).on_hover_text(i18n::t("Ältere", "Older")).clicked() {
                            self.history_page = page + 1;
                        }
                        ui.label(tf!("Seite {} von {}", "Page {} of {}", page + 1, pages));
                        if ui.add_enabled(page > 0, egui::Button::new("‹")).on_hover_text(i18n::t("Neuere", "Newer")).clicked() {
                            self.history_page = page - 1;
                        }
                        if ui.add_enabled(page > 0, egui::Button::new("«")).on_hover_text(i18n::t("Neueste", "Newest")).clicked() {
                            self.history_page = 0;
                        }
                    });
                });
                ui.add_space(8.0);
                if done.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(i18n::t("Noch keine erledigten Aufgaben.", "No finished tasks yet.")).weak());
                    });
                    return;
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for t in done.iter().skip(page * PER_PAGE).take(PER_PAGE) {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(28, 34, 50))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width(width - 28.0);
                                ui.horizontal(|ui| {
                                    dot(ui, urgency_color(t.urgency));
                                    if let Some(m) = t.mark {
                                        dot(ui, Color32::from_rgb(m[0], m[1], m[2]));
                                    }
                                    ui.label(RichText::new(Self::short_title(t)).size(16.0).strong());
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.small_button(i18n::t("Löschen", "Delete")).clicked() {
                                            actions.push(Action::Purge(t.id));
                                        }
                                        if ui.small_button(i18n::t("Zurückholen", "Restore")).clicked() {
                                            actions.push(Action::Restore(t.id));
                                        }
                                        ui.label(
                                            RichText::new(tf!(
                                                "erledigt {}",
                                                "done {}",
                                                format_ts(t.done_at.unwrap_or(t.created))
                                            ))
                                            .color(Color32::from_rgb(120, 200, 140)),
                                        );
                                    });
                                });
                                let mut meta = tf!(
                                    "{} · Wichtigkeit {} · Dringlichkeit {} · Größe {} · eingestellt {}",
                                    "{} · importance {} · urgency {} · size {} · added {}",
                                    t.scope.label(),
                                    ["A", "B", "C"][t.importance.min(2) as usize],
                                    ["A", "B", "C", "D"][t.urgency.min(3) as usize],
                                    SIZE_NAMES[t.size.min(4) as usize],
                                    format_ts(t.created)
                                );
                                if let Some(d) = t.due {
                                    meta.push_str(&tf!(" · fällig {}", " · due {}", format_due(d)));
                                }
                                ui.label(RichText::new(meta).small().weak());
                                if !t.summary.trim().is_empty() {
                                    ui.label(&t.summary);
                                }
                                if !t.done_note.trim().is_empty() {
                                    egui::Frame::new()
                                        .fill(Color32::from_rgb(30, 52, 40))
                                        .corner_radius(6)
                                        .inner_margin(egui::Margin::symmetric(8, 5))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(i18n::t("Erledigungsnotiz", "Completion note"))
                                                    .small()
                                                    .color(Color32::from_rgb(120, 200, 140)),
                                            );
                                            ui.label(&t.done_note);
                                            if !t.done_mails.is_empty() {
                                                ui.add_space(4.0);
                                                links::done_mails_section(ui, &t.done_mails, t.id, true, actions);
                                            }
                                        });
                                } else if !t.done_mails.is_empty() {
                                    links::done_mails_section(ui, &t.done_mails, t.id, true, actions);
                                }
                                if !t.detail.trim().is_empty() {
                                    egui::CollapsingHeader::new(i18n::t("Detail", "Details"))
                                        .id_salt(("history_detail", t.id))
                                        .show(ui, |ui| {
                                            ui.label(&t.detail);
                                        });
                                }
                            });
                        ui.add_space(6.0);
                    }
                });
            }
        });
    }

    fn done_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let mut open = self.show_done;
        let mut done: Vec<&Task> = self.tasks.iter().filter(|t| t.done).collect();
        done.sort_by_key(|t| std::cmp::Reverse(t.done_at.unwrap_or(0)));
        egui::Window::new(i18n::t("Erledigte Aufgaben", "Completed tasks")).id(egui::Id::new("done_window"))
            .collapsible(false)
            .default_width(380.0)
            .open(&mut open)
            .show(ctx, |ui| {
                if done.is_empty() {
                    ui.label(RichText::new(i18n::t("Noch nichts erledigt.", "Nothing completed yet.")).weak());
                }
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for t in done {
                        ui.horizontal(|ui| {
                            dot(ui, urgency_color(t.urgency));
                            let r = ui.label(Self::short_title(t));
                            if !t.done_note.trim().is_empty() {
                                r.on_hover_text(tf!("Notiz: {}", "Note: {}", t.done_note));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button(i18n::t("Löschen", "Delete")).clicked() {
                                    actions.push(Action::Purge(t.id));
                                }
                                if ui.small_button(i18n::t("Zurückholen", "Restore")).clicked() {
                                    actions.push(Action::Restore(t.id));
                                }
                                ui.label(RichText::new(t.done_at.map(format_ts).unwrap_or_default()).small().weak());
                            });
                        });
                    }
                });
            });
        self.show_done = open;
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_help;
        egui::Window::new(i18n::t("So geht's", "How it works")).id(egui::Id::new("help_window"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                let lines: [&str; 8] = if i18n::en() {
                    [
                        "Double-click inside a circle to add a task there: centre = daily, then weekly, monthly, outside anytime.",
                        "Importance A/B/C sets the size, urgency the colour: red (A) » yellow » blue » green (D).",
                        "Tasks grow only during work time, Monday to Friday (default 8–18): daily tasks 5 % per hour, the others as set.",
                        "Click a circle to open the task. Drag it into another ring to change its time frame.",
                        "Right-click: done, move, delete. Delete key removes the circle under the mouse.",
                        "Ctrl+Z (⌘Z) undoes the last five changes – including deleting and importing.",
                        "Everything is saved automatically; once a day a backup is made, the last five are kept.",
                        "View › Burn-down shows done, open and overdue tasks over time; pick daily, weekly, monthly or yearly bars at the top right.",
                    ]
                } else {
                    [
                        "Doppelklick in einen Kreis legt dort eine Aufgabe an: Mitte = täglich, dann wöchentlich, monatlich, außen irgendwann.",
                        "Wichtigkeit A/B/C bestimmt die Größe, Dringlichkeit die Farbe: rot (A) » gelb » blau » grün (D).",
                        "Aufgaben wachsen nur während der Arbeitszeit, Montag bis Freitag (Standard 8–18 Uhr): Tagesaufgaben 5 % pro Stunde, die anderen nach Einstellung.",
                        "Klick auf einen Kreis öffnet die Aufgabe. Ziehen in einen anderen Ring ändert den Zeitraum.",
                        "Rechtsklick: Erledigt, Verschieben, Löschen. Entf löscht den Kreis unter der Maus.",
                        "Strg+Z (⌘Z) macht die letzten fünf Änderungen rückgängig – auch Löschen und Import.",
                        "Alles wird automatisch gespeichert; einmal am Tag entsteht eine Sicherung, die letzten fünf bleiben.",
                        "Ansicht › Burn-down zeigt erledigte, offene und überfällige Aufgaben über die Zeit; oben rechts täglich, wöchentlich, monatlich oder jährlich wählen.",
                    ]
                };
                for line in lines {
                    ui.label(format!("• {line}"));
                }
            });
        self.show_help = open;
    }

    fn top_bar(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button(i18n::t("Datei", "File"), |ui| {
                    if ui.button(i18n::t("Exportieren (JSON) …", "Export (JSON) …")).clicked() {
                        actions.push(Action::ExportJson);
                        ui.close();
                    }
                    if ui.button(i18n::t("Datenbank-Datei exportieren …", "Export database file …")).clicked() {
                        actions.push(Action::ExportDb);
                        ui.close();
                    }
                    if ui.button(i18n::t("Importieren …", "Import …")).clicked() {
                        actions.push(Action::Import);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(i18n::t("Sicherung jetzt erstellen", "Create backup now")).clicked() {
                        actions.push(Action::BackupNow);
                        ui.close();
                    }
                    let backups = self.db.list_backups();
                    ui.menu_button(i18n::t("Aus Sicherung wiederherstellen", "Restore from backup"), |ui| {
                        if backups.is_empty() {
                            ui.label(RichText::new(i18n::t("Noch keine Sicherung", "No backup yet")).weak());
                        }
                        for b in backups {
                            let name = b.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
                            if ui.button(name).clicked() {
                                actions.push(Action::ImportPath(b.clone()));
                                ui.close();
                            }
                        }
                    });
                    if ui.button(i18n::t("Sicherungsordner öffnen", "Open backup folder")).clicked() {
                        actions.push(Action::OpenBackupDir);
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(i18n::t("Neue Datenbank anlegen …", "New database …"))
                        .on_hover_text(i18n::t(
                            "Mit einer leeren Datenbank neu anfangen – nur direkt nach einer Sicherung",
                            "Start again with an empty database – only right after a backup",
                        ))
                        .clicked()
                    {
                        self.new_db = Some(self.db.backup_state());
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(i18n::t("Beenden", "Quit")).clicked() {
                        self.quitting = true;
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        ui.close();
                    }
                });
                ui.menu_button(i18n::t("Bearbeiten", "Edit"), |ui| {
                    let label = match self.undo.back() {
                        Some(e) => tf!("Rückgängig: {}", "Undo: {}", e.label),
                        None => i18n::t("Rückgängig", "Undo").to_string(),
                    };
                    if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(label).shortcut_text(i18n::t("Strg+Z", "Ctrl+Z"))).clicked() {
                        actions.push(Action::Undo);
                        ui.close();
                    }
                    if ui.button(i18n::t("Erledigte Aufgaben …", "Completed tasks …")).clicked() {
                        self.show_done = true;
                        ui.close();
                    }
                });
                ui.menu_button(i18n::t("Ansicht", "View"), |ui| {
                    for (v, label) in view_labels() {
                        if ui.selectable_label(self.settings.view == v, label).clicked() {
                            self.settings.view = v;
                            self.db.save_settings(&self.settings);
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("View").strong().color(LABEL));
                    let s = &mut self.settings;
                    let mut changed = false;
                    changed |= ui.checkbox(&mut s.show_main_slot, i18n::t("Haupttask", "Main task")).changed();
                    changed |= ui
                        .checkbox(
                            &mut s.show_ring_progress,
                            i18n::t("Fortschritt Tages-/Wochen-/Monatskreis", "Progress of day/week/month rings"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut s.show_task_progress,
                            i18n::t("Fortschritt der Aufgaben-Kreise", "Progress of the task circles"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(&mut s.show_load, i18n::t("Auslastung (T-Shirt-Größen)", "Capacity fill (T-shirt sizes)"))
                        .changed();
                    if changed {
                        self.db.save_settings(&self.settings);
                    }
                });
                if ui.button(i18n::t("Einstellungen", "Settings")).clicked() {
                    self.show_settings = !self.show_settings;
                }
                if ui.button(i18n::t("Hilfe", "Help")).clicked() {
                    self.show_help = !self.show_help;
                }
                ui.separator();
                // Levels (work / private / …): one is always selected; clicking another switches.
                for i in 0..self.settings.levels.len() {
                    let sel = self.settings.current_level as usize == i;
                    let accent = LEVEL_COLORS[i % LEVEL_COLORS.len()];
                    let btn = egui::Button::new(
                        RichText::new(self.settings.level_name(i)).size(14.0).strong().color(if sel { Color32::WHITE } else { accent }),
                    )
                    .min_size(egui::vec2(70.0, 20.0))
                    .fill(if sel { accent.gamma_multiply(0.85) } else { Color32::TRANSPARENT })
                    .stroke(egui::Stroke::new(1.5, accent))
                    .corner_radius(10);
                    let r = ui.add(btn).on_hover_text(if sel {
                        i18n::t("Diese Ebene wird gezeigt", "This level is shown")
                    } else {
                        i18n::t("Zu dieser Ebene wechseln", "Switch to this level")
                    });
                    if r.clicked() && !sel {
                        actions.push(Action::SetLevel(i as u8));
                    }
                    if i == 1 {
                        self.ui_rects.insert("level_1", r.rect);
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // View switch (rightmost; right-to-left layout, so reversed).
                    for (v, label) in view_labels().into_iter().rev() {
                        if ui.selectable_label(self.settings.view == v, RichText::new(label).strong()).clicked() {
                            self.settings.view = v;
                            self.db.save_settings(&self.settings);
                        }
                    }
                    ui.separator();
                    let btn = egui::Button::new(if ui.available_width() > 260.0 {
                        tf!("Rückgängig ({})", "Undo ({})", self.undo.len())
                    } else {
                        tf!("Zurück ({})", "Undo ({})", self.undo.len())
                    });
                    let hover = match self.undo.back() {
                        Some(e) => tf!("Strg+Z: {}", "Ctrl+Z: {}", e.label),
                        None => i18n::t("Nichts rückgängig zu machen", "Nothing to undo").into(),
                    };
                    if ui.add_enabled(!self.undo.is_empty(), btn).on_hover_text(hover).clicked() {
                        actions.push(Action::Undo);
                    }
                    ui.separator();
                    if self.settings.view == View::Burndown {
                        // Bar size of the burn-down chart (right-to-left layout: reversed).
                        for p in Period::ALL.iter().rev() {
                            if ui.selectable_label(self.settings.period == *p, burndown::period_label(*p)).clicked() {
                                self.settings.period = *p;
                                self.db.save_settings(&self.settings);
                            }
                        }
                        ui.label(RichText::new(i18n::t("Balken:", "Bars:")).color(LABEL));
                    } else {
                        // Open tasks per ring: full names, initials when the bar is narrow, or nothing.
                        let counts: Vec<(String, String, usize)> = Scope::ALL
                            .iter()
                            .map(|s| {
                                let l = s.label().to_string();
                                let short: String = l.chars().take(1).collect();
                                (l, short, self.tasks.iter().filter(|t| !t.done && t.scope == *s).count())
                            })
                            .collect();
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        let gap = ui.spacing().item_spacing.x;
                        let width_of = |long: bool| -> f32 {
                            let text: Vec<String> =
                                counts.iter().map(|(l, s, n)| format!("{} {}", if long { l } else { s }, n)).collect();
                            let w: f32 = text
                                .iter()
                                .map(|t| ui.fonts(|f| f.layout_no_wrap(t.clone(), font.clone(), LABEL).size().x))
                                .sum();
                            w + ui.fonts(|f| f.layout_no_wrap("·".into(), font.clone(), LABEL).size().x) * 3.0 + gap * 7.0 + 4.0
                        };
                        let avail = ui.available_width();
                        let long = if avail >= width_of(true) {
                            Some(true)
                        } else if avail >= width_of(false) {
                            Some(false)
                        } else {
                            None
                        };
                        if let Some(long) = long {
                            for (i, (l, s, n)) in counts.iter().enumerate().rev() {
                                ui.label(RichText::new(format!("{} {}", if long { l } else { s }, n)).color(LABEL))
                                    .on_hover_text(format!("{l}: {n}"));
                                if i > 0 {
                                    ui.label(RichText::new("·").weak());
                                }
                            }
                        }
                    }
                });
            });
        });
    }

    fn bottom_bar(&mut self, ctx: &egui::Context, now_s: f64) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(i18n::t("Dringlichkeit:", "Urgency:")).small().weak());
                for i in 0..4u8 {
                    dot(ui, urgency_color(i));
                    ui.label(RichText::new(if i18n::en() { ["A now", "B soon", "C later", "D no rush"] } else { ["A sofort", "B bald", "C demnächst", "D hat Zeit"] }[i as usize]).small());
                }
                ui.separator();
                ui.label(RichText::new(i18n::t("Größe = Wichtigkeit A/B/C", "Size = importance A/B/C")).small().weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let msg = match (&self.toast, &self.db_error) {
                        (Some((m, until)), _) if *until > now_s => Some((m.clone(), Color32::from_rgb(255, 214, 140))),
                        (_, Some(e)) => Some((
                            tf!(
                                "Die Datenbank konnte nicht geöffnet werden ({}). Änderungen werden nicht gespeichert.",
                                "The database could not be opened ({}). Changes are not saved.",
                                e
                            ),
                            Color32::from_rgb(255, 120, 120),
                        )),
                        _ => None,
                    };
                    match msg {
                        Some((m, c)) => {
                            ui.label(RichText::new(m).color(c));
                        }
                        None => {
                            ui.label(RichText::new(i18n::t("Doppelklick = neue Aufgabe · Strg+Z = rückgängig", "Double-click = new task · Ctrl+Z = undo")).small().weak());
                        }
                    }
                });
            });
        });
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frame += 1;
        // For checking the task window in a picture: CIRCLE_TODO_SHOT_EDITOR=1.
        if let (10, Ok(which)) = (self.frame, std::env::var("CIRCLE_TODO_SHOT_EDITOR")) {
            let pick = self.tasks.iter().find(|t| t.title == which).or(self.tasks.first());
            if let Some(id) = pick.map(|t| t.id) {
                self.apply(Action::Open(id), 0.0);
            }
            // The "Neue Datenbank" dialog: CIRCLE_TODO_SHOT_NEWDB=1.
            if std::env::var("CIRCLE_TODO_SHOT_NEWDB").is_ok() {
                self.new_db = Some(self.db.backup_state());
            }
            // Move a task to the second level (like right-click › Ebene wechseln): CIRCLE_TODO_SHOT_MOVE="title".
            if let Ok(title) = std::env::var("CIRCLE_TODO_SHOT_MOVE") {
                self.editor = None;
                if let Some(id) = self.tasks.iter().find(|t| t.title == title).map(|t| t.id) {
                    self.apply(Action::MoveToLevel(id, 1), 0.0);
                }
            }
            // A written completion note: CIRCLE_TODO_SHOT_NOTE="text".
            if let (Ok(note), Some(ed)) = (std::env::var("CIRCLE_TODO_SHOT_NOTE"), self.editor.as_mut()) {
                ed.task.done_note = note;
            }
        }
        // Pretend a web link was dropped on a remembered button or window:
        // CIRCLE_TODO_SHOT_DROP="40:@editor" (needs CIRCLE_TODO_DND_TEST=1).
        if let Ok(spec) = std::env::var("CIRCLE_TODO_SHOT_DROP") {
            if let Some((f, name)) = spec.split_once(":@") {
                if f.parse::<u64>().ok() == Some(self.frame) {
                    if let Some((_, r)) = self.ui_rects.iter().find(|(k, _)| **k == name) {
                        let p = r.center();
                        crate::dnd::inject(crate::dnd::DropEvent {
                            pos: (p.x, p.y),
                            items: vec![match std::env::var("CIRCLE_TODO_SHOT_DROP_FILE") {
                                Ok(f) => crate::dnd::DropItem::Path(f.into()),
                                Err(_) => crate::dnd::DropItem::Url { url: "https://example.org/test".into(), title: "Test-Link".into() },
                            }],
                            pending: 0,
                        });
                    }
                }
            }
        }
        // For checking the e-mail view in a picture: CIRCLE_TODO_SHOT_MAIL=1.
        if self.frame == 10 && std::env::var("CIRCLE_TODO_SHOT_EVENT").is_ok() {
            self.event_view = self.tasks.iter().flat_map(|t| t.resources.iter()).find(|r| r.event.is_some()).cloned();
        }
        if self.frame == 10 && std::env::var("CIRCLE_TODO_SHOT_MAIL").is_ok() {
            self.mail_view = self.tasks.iter().flat_map(|t| t.resources.iter()).find(|r| r.mail.is_some()).cloned();
        }
        if self.frame >= 120 && !self.screenshot_requested {
            self.screenshot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = image {
            let [w, h] = img.size;
            let mut bytes = Vec::with_capacity(w * h * 4);
            for p in &img.pixels {
                bytes.extend_from_slice(&p.to_srgba_unmultiplied());
            }
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                Some(buf) => {
                    if let Err(e) = buf.save(&path) {
                        eprintln!("Bild konnte nicht gespeichert werden: {e}");
                    }
                }
                None => eprintln!("Bilddaten unvollständig"),
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    /// Picture checks can click: CIRCLE_TODO_SHOT_CLICKS="40:1043,636;60:500,400" (frame:x,y).
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // A drag out of the window ended outside: the mouse button came up there.
        if let Some(op) = crate::dnd::take_drag_out_end() {
            if let Some(p) = self.last_drag_pos {
                raw.events.push(egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                });
            }
            raw.events.push(egui::Event::PointerGone);
            self.drag_out_result = Some(op);
        }
        if self.screenshot.is_none() {
            return;
        }
        let Ok(spec) = std::env::var("CIRCLE_TODO_SHOT_CLICKS") else { return };
        let rect_pos = |name: &str| self.ui_rects.iter().find(|(k, _)| **k == name).map(|(_, r)| r.center());
        // "frame:@from>@to" drags from one remembered rect to another.
        for part in spec.split(';') {
            let Some((f, rest)) = part.split_once(':') else { continue };
            let Some((a, b)) = rest.split_once('>') else { continue };
            let Ok(f) = f.trim().parse::<u64>() else { continue };
            let k = self.frame as i64 - f as i64;
            if !(0..=8).contains(&k) {
                continue;
            }
            static AIM: std::sync::Mutex<Option<Pos2>> = std::sync::Mutex::new(None);
            let Some(pa) = rect_pos(a.trim().trim_start_matches('@')) else { continue };
            // Aim where the target was when the drag started, like a person does.
            if k == 0 {
                *AIM.lock().unwrap() = rect_pos(b.trim().trim_start_matches('@'));
            }
            let Some(pb) = *AIM.lock().unwrap() else { continue };
            let btn = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            match k {
                0 => raw.events.push(egui::Event::PointerMoved(pa)),
                1 => raw.events.push(btn(pa, true)),
                2..=6 => raw.events.push(egui::Event::PointerMoved(pa + (pb - pa) * ((k - 1) as f32 / 5.0))),
                7 => raw.events.push(btn(pb, false)),
                _ => {}
            }
        }
        for part in spec.split(';') {
            if part.contains('>') {
                continue;
            }
            let Some((f, xy)) = part.split_once(':') else { continue };
            let Ok(f) = f.trim().parse::<u64>() else { continue };
            let (secondary, xy) = match xy.trim().strip_prefix('R') {
                Some(rest) => (true, rest),
                None => (false, xy),
            };
            // "M@name" only moves the mouse there (no click).
            let (move_only, xy) = match xy.trim().strip_prefix('M') {
                Some(rest) => (true, rest),
                None => (false, xy),
            };
            // "@name" clicks the middle of a button remembered in ui_rects.
            let pos = if let Some(name) = xy.trim().strip_prefix('@') {
                match self.ui_rects.iter().find(|(k, _)| **k == name) {
                    Some((_, r)) => r.center(),
                    None => continue,
                }
            } else {
                let Some((x, y)) = xy.split_once(',') else { continue };
                let (Ok(x), Ok(y)) = (x.trim().parse::<f32>(), y.trim().parse::<f32>()) else { continue };
                Pos2::new(x, y)
            };
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: if secondary { egui::PointerButton::Secondary } else { egui::PointerButton::Primary },
                pressed,
                modifiers: Default::default(),
            };
            if move_only {
                if self.frame == f {
                    raw.events.push(egui::Event::PointerMoved(pos));
                }
            } else if self.frame + 2 == f {
                raw.events.push(egui::Event::PointerMoved(pos));
            } else if self.frame + 1 == f {
                raw.events.push(button(true));
            } else if self.frame == f {
                raw.events.push(button(false));
            }
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now_s = match &self.rec {
            Some(r) => r.time(),
            None => ctx.input(|i| i.time),
        };
        if let Some(r) = &self.rec {
            r.before_frame();
        }
        let mut actions: Vec<Action> = Vec::new();

        // macOS: the window's close button hides the app; it stays in the menu bar.
        #[cfg(target_os = "macos")]
        if self.tray.is_some() && !self.quitting && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            crate::tray::hide_app();
        }

        // Menu bar icon: open tasks per zone.
        #[cfg(target_os = "macos")]
        if let Some(tray) = self.tray.as_mut() {
            let mut counts = [0usize; 4];
            for t in self.tasks.iter().filter(|t| !t.done) {
                counts[t.scope.to_i64() as usize] += 1;
            }
            tray.set_counts(counts);
        }

        // Menu bar and window icon show the day/week/month progress.
        if now_s - self.last_icon_update > 60.0 {
            self.last_icon_update = now_s;
            let fracs = progress_fracs(&self.settings);
            #[cfg(target_os = "macos")]
            if let Some(tray) = self.tray.as_mut() {
                tray.update(fracs);
            }
            if self.screenshot.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(window_icon(fracs)))));
            }
        }

        // Daily backup (checked once a minute, so it also happens if the app runs over midnight).
        if now_s - self.last_backup_check > 60.0 {
            self.last_backup_check = now_s;
            match self.db.daily_backup(false) {
                Ok(Some(name)) => self.toast(tf!("Tägliche Sicherung erstellt ({name})", "Daily backup created ({name})"), now_s),
                Ok(None) => {}
                Err(e) => self.toast(tf!("Sicherung fehlgeschlagen: {e}", "Backup failed: {e}"), now_s),
            }
        }

        // Ctrl+Z / Cmd+Z (text fields keep their own undo while typing).
        if !ctx.wants_keyboard_input() {
            let undo = ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key: Key::Z, pressed: true, modifiers, .. }
                        if (modifiers.ctrl || modifiers.command || modifiers.mac_cmd) && !modifiers.shift)
                })
            });
            if undo {
                actions.push(Action::Undo);
            }
        }

        self.zoom = ctx.zoom_factor();
        if let Some((op, outside)) = self.drag_out_result.take() {
            let task = self.drag_out_task.take();
            if op != 0 {
                self.toast(i18n::t("Termin übergeben.", "Appointment handed over."), now_s);
            } else if let (true, Some(id)) = (outside, task) {
                // Outlook doesn't take dropped appointments: open it there instead.
                crate::dnd::log("Nicht angenommen – Termin wird in Outlook geöffnet");
                self.apply(Action::OpenInCalendar(id), now_s);
            }
        }
        // Picture checks of dragging out: CIRCLE_TODO_SHOT_DRAGOUT=<frame> (needs CIRCLE_TODO_DND_TEST=1).
        if self.screenshot.is_some() && std::env::var("CIRCLE_TODO_DND_TEST").is_ok() {
            if let Some(f) = std::env::var("CIRCLE_TODO_SHOT_DRAGOUT").ok().and_then(|v| v.parse::<u64>().ok()) {
                if f == self.frame {
                    if let Some(id) = self.tasks.iter().find(|t| !t.done).map(|t| t.id) {
                        let c = self.last_geo.0;
                        self.apply(Action::DragOut(id, c), now_s);
                    }
                }
            }
        }
        self.poll_drops(ctx, now_s);
        self.top_bar(ctx, &mut actions);
        self.bottom_bar(ctx, now_s);
        if self.settings.view == View::Circles {
            self.legend_panel(ctx);
        } else {
            self.legend_hover = None;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG))
            .show(ctx, |ui| {
                match self.settings.view {
                    View::Burndown => burndown::draw(ui, &self.tasks, self.settings.period, BG),
                    View::History => self.history_view(ui, &mut actions),
                    View::Tracking => self.tracking_view(ui),
                    View::Circles => self.canvas(ui, now_s, &mut actions),
                }
            });
        self.editor_window(ctx, &mut actions);
        self.mail_window(ctx, now_s);
        self.event_window(ctx, now_s);
        self.drop_hint(ctx);
        if self.show_settings {
            self.settings_window(ctx, &mut actions);
        }
        if self.show_done {
            self.done_window(ctx, &mut actions);
        }
        if self.show_help {
            self.help_window(ctx);
        }
        self.purge_window(ctx, &mut actions);
        self.new_db_window(ctx, &mut actions);

        for a in actions {
            self.apply(a, now_s);
        }

        // Time tracking (not in picture/demo mode) and resetting the tracking view's selection.
        if self.screenshot.is_none() && self.rec.is_none() {
            self.tick_tracking(now_s);
        }
        if self.settings.view != View::Tracking {
            self.track_sel = None;
        }

        self.handle_screenshot(ctx);
        if let Some(mut rec) = self.rec.take() {
            rec.after_frame(self, ctx);
            self.rec = Some(rec);
        }
        if self.screenshot.is_some() || self.rec.is_some() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
    }
}

/// A column of the task window with a fixed width.
fn column(ui: &mut egui::Ui, width: f32, height: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(egui::vec2(width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(width);
        add(ui);
    });
}

/// The completion note under the settings: a large text field; "Erledigt" (below it,
/// on the right) only works once something is written there.
fn editor_done_note(
    ui: &mut egui::Ui,
    t: &mut Task,
    focus_note: &mut bool,
    drop_over: bool,
    actions: &mut Vec<Action>,
    rects: &mut Vec<(&'static str, Rect)>,
    height: f32,
) {
    let top = ui.cursor().min;
    let w = ui.available_width();
    if t.done {
        ui.label(
            RichText::new(tf!("Erledigt am {}", "Done on {}", t.done_at.map(format_ts).unwrap_or_default()))
                .strong()
                .color(Color32::from_rgb(120, 200, 140)),
        );
    } else {
        section_label(ui, i18n::t("Erledigungsnotiz – nötig für „Erledigt“", "Completion note – needed for “Done”"));
    }
    let row_h = ui.text_style_height(&egui::TextStyle::Body);
    let rows = ((height / row_h).floor() as usize).max(3);
    let id = egui::Id::new(("done_note", t.id));
    let nr = egui::ScrollArea::vertical()
        .id_salt(("done_note_scroll", t.id))
        .max_height(height)
        .min_scrolled_height(height)
        .show(ui, |ui| {
            ui.add_sized(
                egui::vec2(w, height),
                egui::TextEdit::multiline(&mut t.done_note)
                    .id(id)
                    .hint_text(i18n::t(
                        "Was wurde gemacht? Ergebnis, Ablage, nächste Schritte …",
                        "What was done? Result, where it is, next steps …",
                    ))
                    .desired_rows(rows)
                    .desired_width(w),
            )
        })
        .inner;
    rects.push(("done_note", nr.rect));
    if *focus_note {
        nr.request_focus();
        *focus_note = false;
    }
    // E-mails of the completion (dropped onto this area).
    ui.add_space(4.0);
    if t.done_mails.is_empty() {
        ui.label(
            RichText::new(i18n::t(
                "E-Mails zur Erledigung (z. B. die Bestätigung) hierher ziehen – sie werden mit gespeichert.",
                "Drag e-mails about the completion (e.g. the confirmation) here – they are saved with it.",
            ))
            .small()
            .weak(),
        );
    } else {
        links::done_mails_section(ui, &t.done_mails, t.id, false, actions);
    }
    let area = Rect::from_min_max(top, egui::pos2(top.x + w, ui.cursor().min.y));
    rects.push(("done_note_area", area));
    if drop_over {
        ui.painter().rect_stroke(
            area.expand(4.0),
            6.0,
            egui::Stroke::new(2.0, Color32::from_rgb(120, 200, 140)),
            egui::StrokeKind::Outside,
        );
    }
    if t.done {
        return;
    }
    let has_note = !t.done_note.trim().is_empty();
    ui.add_space(6.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        let btn = egui::Button::new(
            RichText::new(i18n::t("Erledigt ✔", "Done ✔"))
                .strong()
                .color(if has_note { Color32::WHITE } else { Color32::GRAY }),
        )
        .min_size(egui::vec2(110.0, 26.0))
        .fill(if has_note { Color32::from_rgb(46, 140, 80) } else { Color32::from_gray(60) });
        let r = ui.add_enabled(has_note, btn);
        let r = if has_note {
            r.on_hover_text(i18n::t(
                "Als erledigt markieren – Datum und Notiz werden gespeichert",
                "Mark as done – date and note are saved",
            ))
        } else {
            r.on_disabled_hover_text(i18n::t("Erst eine Erledigungsnotiz schreiben", "Write a completion note first"))
        };
        rects.push(("done", r.rect));
        if r.clicked() {
            actions.push(Action::CompleteEditor);
        }
    });
}

fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().color(LABEL));
}

/// Title, abstract and details. Long details scroll inside their own box.
fn editor_texts(ui: &mut egui::Ui, t: &mut Task, focus_title: &mut bool, actions: &mut Vec<Action>, detail_h: f32) {
    section_label(ui, i18n::t("Titel", "Title"));
    let r = ui.add(
        egui::TextEdit::singleline(&mut t.title)
            .hint_text(i18n::t("Worum geht's?", "What is it about?"))
            .desired_width(f32::INFINITY),
    );
    if *focus_title {
        r.request_focus();
        *focus_title = false;
    }
    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        actions.push(Action::SaveEditor);
    }
    section_label(ui, i18n::t("Abstract", "Abstract"));
    egui::ScrollArea::vertical().id_salt("editor_abstract").max_height(80.0).show(ui, |ui| {
        ui.add(
            egui::TextEdit::multiline(&mut t.summary)
                .hint_text(i18n::t("Kurz zusammengefasst (erscheint beim Darüberfahren)", "Short summary (shown on hover)"))
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
    });
    section_label(ui, i18n::t("Detail", "Details"));
    egui::ScrollArea::vertical().id_salt("editor_detail").max_height(detail_h).show(ui, |ui| {
        ui.add_sized(
            [ui.available_width(), detail_h.max(80.0)],
            egui::TextEdit::multiline(&mut t.detail).hint_text(i18n::t("Alles Weitere …", "Everything else …")),
        );
    });
}

/// Time frame, due, importance, urgency and size.
fn editor_settings(ui: &mut egui::Ui, t: &mut Task, settings: &Settings, now: i64) {
    section_label(ui, i18n::t("Zeitraum", "Time frame"));
    ui.horizontal_wrapped(|ui| {
        for s in Scope::ALL {
            if ui.selectable_label(t.scope == s, s.label()).clicked() && t.scope != s {
                t.scope = s;
                t.due = None;
                t.size = t.size.min(sizes_for(s) - 1);
                t.pinned = false;
            }
        }
    });

    if t.scope != Scope::Someday {
        section_label(
            ui,
            match t.scope {
                Scope::Daily => i18n::t("Fällig um", "Due at"),
                _ => i18n::t("Fällig am", "Due on"),
            },
        );
        ui.vertical(|ui| due_picker(ui, t, settings, now));
    }

    section_label(ui, i18n::t("Wichtigkeit", "Importance"));
    ui.horizontal(|ui| {
        for (i, label) in importance_labels().iter().enumerate() {
            let letter = ["A", "B", "C"][i];
            if ui
                .selectable_label(t.importance == i as u8, RichText::new(letter).strong())
                .on_hover_text(tf!("{label} – größerer Kreis = wichtiger", "{label} – bigger circle = more important"))
                .clicked()
            {
                t.importance = i as u8;
            }
        }
        ui.label(RichText::new(i18n::t("bestimmt die Größe", "sets the size")).small().weak());
    });

    section_label(ui, i18n::t("Dringlichkeit", "Urgency"));
    ui.horizontal(|ui| {
        for (i, label) in urgency_labels().iter().enumerate() {
            let sel = t.urgency == i as u8;
            let col = urgency_color(i as u8);
            let btn = egui::Button::new(RichText::new(["A", "B", "C", "D"][i]).strong().color(urgency_text_color(i as u8)))
                .fill(if sel { col } else { col.gamma_multiply(0.45) })
                .stroke(if sel { Stroke::new(2.0, Color32::WHITE) } else { Stroke::NONE })
                .min_size(egui::vec2(30.0, 24.0));
            if ui.add(btn).on_hover_text(*label).clicked() {
                t.urgency = i as u8;
            }
        }
        ui.label(RichText::new(i18n::t("bestimmt die Farbe", "sets the colour")).small().weak());
    });

    section_label(ui, i18n::t("T-Shirt-Größe", "T-shirt size"));
    ui.horizontal(|ui| {
        let n = sizes_for(t.scope);
        t.size = t.size.min(n - 1);
        for k in 0..n {
            let mut probe = t.clone();
            probe.size = k;
            let w = size_weight(&probe, settings);
            let hover = if t.scope == Scope::Someday {
                SIZE_NAMES[k as usize].to_string()
            } else {
                tf!("{} = {} × S", "{} = {} × S", SIZE_NAMES[k as usize], w)
            };
            if ui.selectable_label(t.size == k, RichText::new(SIZE_NAMES[k as usize]).strong()).on_hover_text(hover).clicked() {
                t.size = k;
            }
        }
        ui.label(RichText::new(i18n::t("Aufwand", "effort")).small().weak());
    });
}

/// Progress, small circle and dates.
fn editor_extras(ui: &mut egui::Ui, t: &mut Task, is_new: bool, settings: &Settings, now: i64) {
    section_label(ui, i18n::t("Fortschritt", "Progress"));
    ui.horizontal(|ui| {
        progress_pie(ui, t, now);
        ui.vertical(|ui| {
            ui.add_space(10.0);
            ui.label(RichText::new(tf!("{}/8 fertig", "{}/8 done", t.progress)).strong());
            ui.label(
                RichText::new(i18n::t(
                    "Klick auf ein Achtel stellt den Fortschritt ein\n(ab 12 Uhr im Uhrzeigersinn)",
                    "Click an eighth to set the progress\n(from 12 o'clock, clockwise)",
                ))
                .small()
                .weak(),
            );
        });
    });

    section_label(ui, i18n::t("Kleiner Kreis", "Small circle"));
    if t.parent.is_some() {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(19.0, 20.0), Sense::hover());
            match t.mark {
                Some([r, g, b]) => {
                    ui.painter().circle_filled(rect.center(), 7.0, Color32::from_rgb(r, g, b));
                }
                None => {
                    ui.painter().circle_stroke(rect.center(), 7.0, Stroke::new(1.0, Color32::from_white_alpha(90)));
                }
            }
            ui.label(RichText::new(i18n::t("vom Haupttask übernommen", "taken from the main task")).small().weak());
        });
    } else {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if ui
            .selectable_label(t.mark.is_none(), i18n::t("Standard", "Default"))
            .on_hover_text(i18n::t("Heller Glanzpunkt wie bisher", "Plain light highlight"))
            .clicked()
        {
            t.mark = None;
        }
        for m in MARK_COLORS {
            let col = Color32::from_rgb(m[0], m[1], m[2]);
            let sel = t.mark == Some(m);
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(19.0, 20.0), Sense::click());
            ui.painter().circle_filled(rect.center(), 7.0, col);
            ui.painter().circle_stroke(
                rect.center(),
                if sel { 8.5 } else { 7.0 },
                if sel { Stroke::new(2.0, Color32::WHITE) } else { Stroke::new(1.0, Color32::from_white_alpha(60)) },
            );
            let label = settings.mark_labels.get(&mark_key(m)).cloned().unwrap_or_default();
            if !label.is_empty() {
                resp.clone().on_hover_text(label);
            }
            if resp.clicked() {
                t.mark = Some(m);
            }
        }
        let mut custom = t.mark.unwrap_or([255, 255, 255]);
        if ui.color_edit_button_srgb(&mut custom).on_hover_text(i18n::t("Eigene Farbe", "Custom colour")).changed() {
            t.mark = Some(custom);
        }
    });
    }

    ui.add_space(8.0);
    let added = if is_new { format_ts(now) } else { format_ts(t.created) };
    let mut line = tf!("Eingestellt am {}", "Added on {}", added);
    if !is_new {
        line.push_str(&tf!(" · gewachsen +{:.0} %", " · grown +{:.0} %", (growth_factor(t, settings, now) - 1.0) * 100.0));
    }
    ui.label(RichText::new(line).small().weak());
}

/// What the task window shows besides the task itself.
struct EditorRel {
    /// For a subtask: its main task's id, and (None when it was deleted) the main tasks above
    /// it, top first, with the top one's id and links.
    #[allow(clippy::type_complexity)]
    parent: Option<(i64, Option<(Vec<(i64, String)>, i64, Vec<crate::model::Resource>)>)>,
    /// For a main task: its open subtasks.
    subs: Vec<links::SubRow>,
    subs_done: usize,
}

/// The links column. A main task: its links and open subtasks. A subtask: its main task
/// and the main task's links (they belong to the main task).
fn editor_links(ui: &mut egui::Ui, t: &Task, rel: &EditorRel, actions: &mut Vec<Action>, rects: &mut Vec<(&'static str, Rect)>) {
    if let Some((_, info)) = &rel.parent {
        section_label(ui, i18n::t("Haupttask", "Main task"));
        match info {
            Some((chain, top, res)) => {
                // Every main task above, top first: project › weekly part › ...
                ui.horizontal_wrapped(|ui| {
                    links::paint_chain(ui.painter(), ui.cursor().min + egui::vec2(8.0, 10.0), 3.4, Color32::from_rgb(140, 190, 255));
                    ui.add_space(18.0);
                    for (i, (id, title)) in chain.iter().enumerate() {
                        if i > 0 {
                            ui.label(RichText::new("›").weak());
                        }
                        let text = if i + 1 == chain.len() { RichText::new(title).strong() } else { RichText::new(title) };
                        if ui.link(text).on_hover_text(i18n::t("Öffnen", "Open")).clicked() {
                            actions.push(Action::SaveEditor);
                            actions.push(Action::Open(*id));
                        }
                    }
                });
                section_label(ui, &tf!("Links vom Haupttask ({})", "Links of the main task ({})", res.len()));
                links::links_section(ui, res, *top, true, &[], actions, rects);
                ui.label(
                    RichText::new(i18n::t(
                        "Hierher gezogene Links landen beim obersten Haupttask.",
                        "Links dropped here go to the top main task.",
                    ))
                    .small()
                    .weak(),
                );
            }
            None => {
                ui.label(RichText::new(i18n::t("(Haupttask gelöscht)", "(main task deleted)")).weak().italics());
            }
        }
        // A subtask can have subtasks of its own.
        if !rel.subs.is_empty() || rel.subs_done > 0 {
            section_label(ui, &tf!("Teilaufgaben ({})", "Subtasks ({})", rel.subs.len()));
            links::links_section(ui, &[], t.id, true, &rel.subs, actions, rects);
        }
    } else {
        section_label(ui, &tf!("Links ({})", "Links ({})", t.resources.len() + rel.subs.len()));
        links::links_section(ui, &t.resources, t.id, false, &rel.subs, actions, rects);
    }
    if rel.subs_done > 0 {
        ui.label(
            RichText::new(tf!(
                "{} erledigte Teilaufgabe(n) – im Verlauf",
                "{} finished subtask(s) – in the history",
                rel.subs_done
            ))
            .small()
            .weak(),
        );
    }
}

/// Progress of the work day, week and month (for the icons).
pub fn progress_fracs(s: &Settings) -> [f32; 3] {
    let now = crate::model::now().naive_local();
    [
        day_progress(now, s).frac,
        week_progress(now, s).frac,
        month_progress(now, s).frac,
    ]
}

pub fn window_icon(fracs: [f32; 3]) -> egui::IconData {
    let size = 256;
    egui::IconData {
        rgba: crate::icon::render(size, fracs, false),
        width: size,
        height: size,
    }
}


/// Choosing the due time: full hours (daily), a weekday (weekly) or a day of
/// this or next month (monthly). Weekly/monthly tasks are due at the end of work time.
fn due_picker(ui: &mut egui::Ui, t: &mut Task, s: &Settings, now: i64) {
    let today = crate::model::now().date_naive();
    let due_date = t.due.and_then(local_date);
    let end_h = s.work_end_hour;
    let none_btn = |ui: &mut egui::Ui, t: &mut Task, label: &str| {
        if ui.selectable_label(t.due.is_none(), label).clicked() {
            t.due = None;
        }
    };
    match t.scope {
        Scope::Daily => {
            let due_hour = t.due.and_then(|d| {
                Local.timestamp_opt(d, 0).single().map(|x| x.hour())
            });
            none_btn(ui, t, i18n::t("keine – wächst bis Arbeitsende", "none – grows until end of work"));
            egui::Grid::new("due_hours").spacing([3.0, 3.0]).show(ui, |ui| {
                let now_h = crate::model::now().hour();
                for (k, h) in (6..=22u32).enumerate() {
                    let sel = due_hour == Some(h);
                    let past = h <= now_h;
                    let mut txt = RichText::new(format!("{h}"));
                    if past && !sel {
                        txt = txt.weak();
                    }
                    let resp = ui.add_sized([30.0, 20.0], egui::Button::new(txt).selected(sel));
                    if resp.on_hover_text(tf!("heute {h}:00 Uhr", "today {h}:00")).clicked() {
                        t.due = local_ts(today, h);
                    }
                    if k % 9 == 8 {
                        ui.end_row();
                    }
                }
            });
            if let Some(d) = t.due {
                if d <= now {
                    ui.label(RichText::new(i18n::t("schon vorbei – wird rot", "already past – turns red")).small().color(Color32::from_rgb(255, 120, 120)));
                }
            }
        }
        Scope::Weekly => {
            none_btn(ui, t, i18n::t("kein Tag", "no day"));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let wd = today.weekday().num_days_from_monday() as i64;
                for (k, name) in weekdays_short().iter().enumerate() {
                    let ahead = (k as i64 - wd).rem_euclid(7);
                    let date = today + chrono::Duration::days(ahead);
                    let sel = due_date == Some(date);
                    let mut txt = RichText::new(*name);
                    if k >= 5 {
                        txt = txt.weak();
                    }
                    let resp = ui.add_sized([34.0, 22.0], egui::Button::new(txt).selected(sel));
                    if resp
                        .on_hover_text(format!("{} {}, {end_h}:00", name, date.format("%d.%m.")))
                        .clicked()
                    {
                        t.due = local_ts(date, end_h);
                    }
                }
            });
        }
        Scope::Monthly => {
            none_btn(ui, t, i18n::t("kein Tag", "no day"));
            let first_next = if today.month() == 12 {
                chrono::NaiveDate::from_ymd_opt(today.year() + 1, 1, 1)
            } else {
                chrono::NaiveDate::from_ymd_opt(today.year(), today.month() + 1, 1)
            }
            .unwrap();
            let after_next = if first_next.month() == 12 {
                chrono::NaiveDate::from_ymd_opt(first_next.year() + 1, 1, 1)
            } else {
                chrono::NaiveDate::from_ymd_opt(first_next.year(), first_next.month() + 1, 1)
            }
            .unwrap();
            // Header with weekdays.
            egui::Grid::new("cal_head").spacing([3.0, 2.0]).show(ui, |ui| {
                for (k, name) in weekdays_short().iter().enumerate() {
                    let txt = RichText::new(*name).small();
                    ui.add_sized([28.0, 14.0], egui::Label::new(if k >= 5 { txt.weak() } else { txt }));
                }
            });
            let mut month_grid = |ui: &mut egui::Ui, from: chrono::NaiveDate, to: chrono::NaiveDate, id: &str| {
                egui::Grid::new(id).spacing([3.0, 3.0]).show(ui, |ui| {
                    let offset = from.weekday().num_days_from_monday();
                    for _ in 0..offset {
                        ui.allocate_space(egui::vec2(28.0, 20.0));
                    }
                    let mut d = from;
                    while d < to {
                        let sel = due_date == Some(d);
                        let weekend = d.weekday().num_days_from_monday() >= 5;
                        let mut txt = RichText::new(format!("{}", d.day()));
                        if weekend && !sel {
                            txt = txt.weak();
                        }
                        let resp = ui.add_sized([28.0, 20.0], egui::Button::new(txt).selected(sel));
                        let wd_name = weekdays_short()[d.weekday().num_days_from_monday() as usize];
                        if resp
                            .on_hover_text(format!("{} {}, {end_h}:00", wd_name, d.format("%d.%m.%Y")))
                            .clicked()
                        {
                            t.due = local_ts(d, end_h);
                        }
                        if d.weekday().num_days_from_monday() == 6 {
                            ui.end_row();
                        }
                        d = d.succ_opt().unwrap();
                    }
                });
            };
            ui.label(RichText::new(tf!("Rest {}", "Rest of {}", month_names()[today.month0() as usize])).small().weak());
            month_grid(ui, today, first_next, "cal_this");
            ui.separator();
            ui.label(RichText::new(month_names()[first_next.month0() as usize]).small().weak());
            month_grid(ui, first_next, after_next, "cal_next");
        }
        Scope::Someday => {}
    }
}

/// "3,5" style number of days (German decimal comma).
fn fmt_days(d: f32) -> String {
    let r = (d * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 0.05 {
        format!("{}", r.round() as i64)
    } else {
        let s = format!("{:.1}", r);
        if i18n::en() {
            s
        } else {
            s.replace('.', ",")
        }
    }
}

/// A small coloured circle (the default font has no "●" glyph).
fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.5, color);
}

fn ellipsize(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn open_folder(dir: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(dir).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(dir).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
}

/// Example tasks for the picture mode (never written to the person's database).
fn seed_demo(db: &Db) {
    let now = crate::model::now().timestamp();
    let h = 3600;
    let demo: [(&str, &str, Scope, u8, u8, i64); 13] = [
        ("Angebot schicken", "Angebot für Kunde fertig machen", Scope::Daily, 0, 0, 6 * h),
        ("Rückruf Bank", "Wegen Kontoauszug", Scope::Daily, 1, 1, 3 * h),
        ("Einkaufen", "Milch, Brot, Kaffee", Scope::Daily, 2, 3, 1 * h),
        ("Mails sortieren", "", Scope::Daily, 2, 2, 2 * h),
        ("Präsentation", "Folien für Freitag", Scope::Weekly, 0, 1, 3 * 24 * h),
        ("Sport", "Zweimal laufen", Scope::Weekly, 1, 3, 24 * h),
        ("Steuer-Belege", "Sammeln und abheften", Scope::Weekly, 1, 2, 0),
        ("Reise buchen", "Zug und Hotel", Scope::Monthly, 0, 2, 9 * 24 * h),
        ("Auto-Service", "", Scope::Monthly, 2, 1, 2 * 24 * h),
        ("Fotos ordnen", "", Scope::Monthly, 2, 3, 0),
        ("Sprachkurs", "Italienisch lernen", Scope::Someday, 1, 3, 40 * 24 * h),
        ("Keller", "Entrümpeln", Scope::Someday, 2, 2, 0),
        ("Garten", "Hochbeet bauen", Scope::Someday, 0, 3, 0),
    ];
    for (title, summary, scope, imp, urg, age) in demo {
        let mut t = Task::new(scope);
        t.title = title.into();
        t.summary = summary.into();
        t.importance = imp;
        t.urgency = urg;
        t.created = now - age;
        t.scope_since = now - age;
        let today = crate::model::now().date_naive();
        let wd = today.weekday().num_days_from_monday() as i64;
        t.pinned = matches!(title, "Präsentation");
        t.link = if title == "Reise buchen" { Some(Scope::Daily) } else { None };
        t.size = match title {
            "Angebot schicken" | "Rückruf Bank" | "Sport" | "Steuer-Belege" | "Fotos ordnen" => 1,
            "Präsentation" => 2,
            "Reise buchen" => 3,
            "Garten" => 4,
            _ => 0,
        };
        t.progress = match title {
            "Präsentation" => 4,
            "Reise buchen" => 1,
            "Garten" => 6,
            "Angebot schicken" => 3,
            _ => 0,
        };
        t.mark = match title {
            "Angebot schicken" | "Präsentation" => Some(MARK_COLORS[1]),
            "Einkaufen" | "Garten" => Some(MARK_COLORS[3]),
            "Reise buchen" => Some(MARK_COLORS[4]),
            "Rückruf Bank" | "Steuer-Belege" => Some(MARK_COLORS[0]),
            _ => None,
        };
        if title == "Angebot schicken" || (title == "Reise buchen" && std::env::var("CIRCLE_TODO_SHOT_LONG").is_ok()) {
            t.resources = demo_resources(now);
        }
        // Picture check of a very long detail text: CIRCLE_TODO_SHOT_LONG=1.
        if title == "Reise buchen" && std::env::var("CIRCLE_TODO_SHOT_LONG").is_ok() {
            t.detail = (1..=60).map(|i| format!("Zeile {i}: Hotel, Zug, Mietwagen und Termine vor Ort abstimmen.")).collect::<Vec<_>>().join("\n");
        }
        t.due = match title {
            "Angebot schicken" => local_ts(today, 9).map(|d| d.min(now - 60)),
            "Rückruf Bank" => local_ts(today, 16).map(|d| d.max(now + 3 * h)),
            "Präsentation" => local_ts(today + chrono::Duration::days((4 - wd).max(0)), 18).map(|d| d.max(now + 4 * h)),
            "Reise buchen" => local_ts(today + chrono::Duration::days(12), 18),
            _ => None,
        };
        db.insert(&t);
    }
    // Example subtasks of the weekly "Präsentation": one open, one done.
    if let Some(p) = db.load_tasks().into_iter().find(|t| t.title == "Präsentation") {
        let mut main = p.clone();
        main.resources = demo_resources(now).into_iter().skip(3).collect();
        db.update(&main);
        for (title, done) in [("Präsentation: Folien 1–5", false), ("Präsentation: Zahlen holen", true)] {
            let mut t = Task::new(Scope::Daily);
            t.title = title.into();
            t.mark = p.mark;
            t.importance = p.importance;
            t.urgency = if done { 2 } else { 1 };
            t.parent = Some(p.id);
            t.done = done;
            t.done_at = done.then_some(now - 3600);
            if done {
                t.done_note = i18n::t("Zahlen aus dem Controlling geholt, liegen im Projektordner.", "Got the figures from controlling, saved in the project folder.").into();
                t.done_mails = demo_resources(now).into_iter().filter(|r| r.kind == crate::model::ResKind::Mail).take(1).collect();
            }
            db.insert(&t);
        }
    }
    // A few tasks of the second level (private).
    for (title, scope, imp, urg) in [
        ("Geschenk für Oma", Scope::Daily, 0u8, 0u8),
        ("Fahrrad reparieren", Scope::Weekly, 1, 2),
        ("Urlaub planen", Scope::Monthly, 0, 3),
        ("Keller entrümpeln", Scope::Someday, 2, 3),
    ] {
        let mut t = Task::new(scope);
        t.title = title.into();
        t.importance = imp;
        t.urgency = urg;
        t.level = 1;
        db.insert(&t);
    }
}

/// Example history for picture checks of the burn-down: tasks created and
/// finished over the last months (never written to real data).
fn seed_history(db: &Db) {
    let now = crate::model::now().timestamp();
    let day = 86_400i64;
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    let mut rnd = |m: i64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % m.max(1) as u64) as i64
    };
    for k in 0..140i64 {
        let created = now - (170 - k) * day + rnd(day);
        let mut t = Task::new(Scope::ALL[rnd(3) as usize]);
        t.title = format!("Task {k}");
        t.created = created;
        t.scope_since = created;
        if rnd(10) < 8 {
            let done_at = (created + (1 + rnd(20)) * day).min(now - 3600);
            t.done = true;
            t.done_at = Some(done_at);
            t.done_note = format!("Notiz {k}");
        } else if rnd(2) == 0 {
            t.due = Some(created + (2 + rnd(10)) * day);
        }
        db.insert(&t);
    }
}

/// A small pencil icon button (drawn, the default font has no pencil glyph).
fn pencil_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
    let col = if resp.hovered() { Color32::WHITE } else { Color32::from_rgb(150, 160, 190) };
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, Color32::from_white_alpha(20));
    }
    let c = rect.center();
    let dir = egui::vec2(1.0, -1.0).normalized();
    let tip = c - dir * 6.5;
    let back = c + dir * 6.0;
    let side = egui::vec2(dir.y, -dir.x) * 2.2;
    // Body, tip and eraser end.
    ui.painter().add(Shape::convex_polygon(
        vec![tip + dir * 3.0 + side, back + side, back - side, tip + dir * 3.0 - side],
        col,
        Stroke::NONE,
    ));
    ui.painter().add(Shape::convex_polygon(
        vec![tip, tip + dir * 3.0 - side, tip + dir * 3.0 + side],
        col,
        Stroke::NONE,
    ));
    ui.painter().line_segment([back - dir * 2.0 + side, back - dir * 2.0 - side], Stroke::new(1.2, BG));
    resp
}

/// Fill the part of a circle from `from` to `to` (fractions of a full turn,
/// 0 = 12 o'clock, clockwise). Split into convex pieces of at most an eighth.
fn fill_sector(painter: &egui::Painter, c: Pos2, r: f32, from: f32, to: f32, col: Color32) {
    if to <= from {
        return;
    }
    let at = |f: f32| c + Vec2::angled(-std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * f) * r;
    let pieces = ((to - from) * 8.0).ceil().max(1.0) as usize;
    let step = (to - from) / pieces as f32;
    let mut mesh = egui::Mesh::default();
    for k in 0..pieces {
        let a = from + step * k as f32;
        let mut pts = vec![c];
        let n = 10;
        for j in 0..=n {
            pts.push(at(a + step * j as f32 / n as f32));
        }
        // Fan triangles without anti-aliasing seams between the pieces.
        let base = mesh.vertices.len() as u32;
        for p in &pts {
            mesh.colored_vertex(*p, col);
        }
        for j in 1..pts.len() as u32 - 1 {
            mesh.add_triangle(base, base + j, base + j + 1);
        }
    }
    painter.add(Shape::mesh(mesh));
    // Soft outer edge.
    let n = (64.0 * (to - from)).ceil().max(2.0) as usize;
    let arc: Vec<Pos2> = (0..=n).map(|j| at(from + (to - from) * j as f32 / n as f32)).collect();
    painter.add(Shape::line(arc, Stroke::new(1.0, col)));
}

/// The progress pie in the task window: eight slices like a clock face.
/// Clicking slice k sets k+1 eighths done; clicking the last done slice again takes it back.
fn progress_pie(ui: &mut egui::Ui, t: &mut Task, now: i64) {
    let size = 70.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size + 6.0), Sense::click());
    let rect = Rect::from_center_size(rect.center(), egui::vec2(size, size));
    let c = rect.center();
    let r = size * 0.5 - 3.0;
    let col = urgency_color(effective_urgency(t, now));
    let painter = ui.painter();
    let slice_at = |p: Pos2| -> Option<u8> {
        let d = p - c;
        if d.length() > r + 2.0 {
            return None;
        }
        let mut a = d.x.atan2(-d.y) / std::f32::consts::TAU;
        if a < 0.0 {
            a += 1.0;
        }
        Some(((a * 8.0).floor() as u8).min(7))
    };
    let done = t.progress.min(8);
    // Remaining part in the task colour, done part dark (like the bubble).
    painter.circle_filled(c, r, Color32::from_rgb(30, 36, 54));
    fill_sector(painter, c, r, done as f32 / 8.0, 1.0, col);
    if let Some(k) = resp.hover_pos().and_then(slice_at) {
        fill_sector(painter, c, r, k as f32 / 8.0, (k + 1) as f32 / 8.0, Color32::from_white_alpha(50));
    }
    for k in 0..8 {
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * k as f32 / 8.0;
        painter.line_segment([c, c + Vec2::angled(a) * r], Stroke::new(1.0, Color32::from_black_alpha(140)));
    }
    painter.circle_stroke(c, r, Stroke::new(1.2, Color32::from_white_alpha(90)));
    // Hand pointing at the current progress, like a clock.
    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * done as f32 / 8.0;
    painter.line_segment([c, c + Vec2::angled(a) * (r - 4.0)], Stroke::new(2.5, Color32::WHITE));
    painter.circle_filled(c, 3.0, Color32::WHITE);
    if resp.clicked() {
        if let Some(k) = resp.interact_pointer_pos().and_then(slice_at) {
            t.progress = if t.progress == k + 1 { k } else { k + 1 };
        }
    }
}

/// Funnel icon button for the legend filters. `on`: this filter is active (filled).
/// `crossed`: the "clear all filters" button (struck through); `enabled` dims it when off.
fn filter_button(ui: &mut egui::Ui, on: bool, crossed: bool, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
    let hovered = resp.hovered() && enabled;
    let col = if on {
        ACCENT
    } else if !enabled {
        Color32::from_rgb(80, 88, 110)
    } else if hovered {
        Color32::WHITE
    } else {
        Color32::from_rgb(150, 160, 190)
    };
    let p = ui.painter();
    if hovered {
        p.rect_filled(rect, 4.0, Color32::from_white_alpha(20));
    }
    let c = rect.center();
    // Funnel: wide top, narrowing to a short stem.
    let pts = vec![
        c + egui::vec2(-6.5, -5.5),
        c + egui::vec2(6.5, -5.5),
        c + egui::vec2(1.6, 0.8),
        c + egui::vec2(1.6, 6.0),
        c + egui::vec2(-1.6, 4.2),
        c + egui::vec2(-1.6, 0.8),
    ];
    if on {
        // Convex parts: the cone and the stem.
        p.add(Shape::convex_polygon(pts[..3].iter().copied().chain([pts[5]]).collect(), col, Stroke::NONE));
        p.add(Shape::convex_polygon(pts[2..].to_vec(), col, Stroke::NONE));
    } else {
        p.add(Shape::closed_line(pts, Stroke::new(1.3, col)));
    }
    if crossed {
        let red = if enabled { Color32::from_rgb(255, 120, 120) } else { col };
        p.line_segment([c + egui::vec2(-7.0, -7.0), c + egui::vec2(7.0, 7.0)], Stroke::new(1.6, red));
    }
    if enabled {
        resp
    } else {
        resp.on_hover_cursor(egui::CursorIcon::Default)
    }
}

/// Fill part of a ring (between radii `r_in` and `r_out`) from `from` to `to`
/// (fractions of a turn, 0 = 12 o'clock, clockwise). `r_in` = 0 gives a pie.
fn fill_ring_sector(painter: &egui::Painter, c: Pos2, r_in: f32, r_out: f32, from: f32, to: f32, col: Color32) {
    if to <= from {
        return;
    }
    let n = ((to - from) * 160.0).ceil().max(2.0) as u32;
    let mut mesh = egui::Mesh::default();
    for j in 0..=n {
        let f = from + (to - from) * j as f32 / n as f32;
        let d = Vec2::angled(-std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * f);
        mesh.colored_vertex(c + d * r_in, col);
        mesh.colored_vertex(c + d * r_out, col);
    }
    for j in 0..n {
        let k = j * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    painter.add(Shape::mesh(mesh));
}

/// Pointer position (relative to the rings) while something is being dragged.
fn pointer_for_slots(ui: &egui::Ui, geo: &Geometry, dragging: bool) -> Option<Vec2> {
    if !dragging {
        return None;
    }
    ui.input(|i| i.pointer.interact_pos()).map(|p| geo.to_norm(p))
}

/// The three main views, for the menu and the switch at the top right.
fn view_labels() -> [(View, &'static str); 4] {
    [
        (View::Circles, i18n::t("Kreise", "Circles")),
        (View::Burndown, i18n::t("Burn-down", "Burn-down")),
        (View::History, i18n::t("Verlauf", "History")),
        (View::Tracking, i18n::t("Tracking", "Tracking")),
    ]
}

/// Example tracking data for picture checks of the Tracking view (never real data).
fn seed_track(db: &Db) {
    let today = crate::model::now().date_naive();
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut rnd = |m: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % m.max(1)
    };
    let ids: Vec<i64> = db.load_tasks().iter().filter(|t| t.scope != Scope::Someday).map(|t| t.id).collect();
    for back in 0..100i64 {
        let d = today - chrono::Duration::days(back);
        if d.weekday().num_days_from_monday() >= 5 {
            continue;
        }
        for _ in 0..(1 + rnd(3)) {
            let id = ids[rnd(ids.len() as u64) as usize];
            db.add_track(id, &tracking::day_key(d), 5 * (3 + rnd(24) as i64));
        }
    }
}

/// Example links for picture checks (never real data).
fn demo_resources(now: i64) -> Vec<crate::model::Resource> {
    use crate::model::{ResKind, Resource};
    let eml = b"From: Kunde Beispiel <kunde@example.com>\r\nTo: ich@example.com\r\nSubject: Anfrage Angebot Fenster\r\nDate: Mon, 30 Nov 2026 09:12:00 +0100\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nHallo,\r\n\r\nk=C3=B6nnen Sie uns bis Freitag ein Angebot f=C3=BCr die drei Fenster schicken?\r\nDie Ma=C3=9Fe stehen im Anhang.\r\n\r\nViele Gr=C3=BC=C3=9Fe\r\nKunde Beispiel\r\n--b1\r\nContent-Type: application/pdf; name=\"masse.pdf\"\r\nContent-Disposition: attachment; filename=\"masse.pdf\"\r\n\r\nAAAA\r\n--b1--\r\n";
    let mail = crate::mail::parse_eml(eml);
    let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,TH\r\nSUMMARY:Abstimmung Angebot\r\nDTSTART:20261123T090000Z\r\nDTEND:20261123T093000Z\r\nLOCATION:Besprechungsraum 2\r\nORGANIZER;CN=Kunde Beispiel:mailto:kunde@example.com\r\nATTENDEE;CN=Ich:mailto:ich@example.com\r\nATTENDEE;CN=Team Vertrieb:mailto:vertrieb@example.com\r\nDESCRIPTION:Kurz die offenen Punkte zum Angebot klären.\\n- Preise\\n- Lieferzeit\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let today = crate::model::now().date_naive();
    let event = crate::ics::parse(ics, None, today);
    vec![
        Resource {
            kind: ResKind::Event,
            target: String::new(),
            title: "Abstimmung Angebot".into(),
            added: now,
            mail: None,
            event,
        },
        Resource { kind: ResKind::Mail, target: String::new(), title: mail.subject.clone(), added: now, mail: Some(mail), event: None },
        Resource {
            kind: ResKind::File,
            target: "/Users/Shared/Angebot-Entwurf.pdf".into(),
            title: "Angebot-Entwurf.pdf".into(),
            added: now,
            mail: None,
            event: None,
        },
        Resource { kind: ResKind::Folder, target: "/Users/Shared".into(), title: "Shared".into(), added: now, mail: None, event: None },
        Resource { kind: ResKind::Url, target: "https://example.com/preise".into(), title: "example.com".into(), added: now, mail: None, event: None },
    ]
}
