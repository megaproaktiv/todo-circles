//! Demo recording (`--record <folder>`): plays a fixed walkthrough with a
//! visible mouse pointer and captions, and saves every frame as a PNG.
//! The frames are turned into the demo video and the README pictures by
//! `packaging/make-demo-video.sh`. Uses an in-memory database, never real data.

use std::collections::HashMap;
use std::path::PathBuf;
use std::thread::JoinHandle;

use chrono::{NaiveDate, TimeZone};
use egui::{Align2, Color32, FontId, Pos2, Shape, Stroke, Vec2};

use super::{Action, App};
use crate::db::Db;
use crate::i18n;
use crate::model::{local_ts, Scope, Task};

pub const FPS: f64 = 30.0;

enum Target {
    Norm(Vec2),
    Ui(&'static str),
    Task(&'static str),
}

enum Act {
    CreateAtCursor,
    Save,
    Open(&'static str),
    Complete(&'static str),
    Importance(u8),
    Urgency(u8),
    DueHour(u32),
}

enum Field {
    Title,
    Abstract,
}

enum Step {
    Pause(u32),
    Caption(&'static str),
    Cursor(bool),
    MoveTo(Target, u32),
    Click,
    Do(Act),
    Type(Field, &'static str),
    /// Let the clock run from the current hour to `to_h` within `frames`.
    TimeLapse(f32, u32),
    /// Drag the task with this title to a point (relative to the rings).
    DragTo(&'static str, Vec2, u32),
    /// Save this frame also as a README picture.
    Still(&'static str),
    End,
}

pub struct Recorder {
    frames_dir: PathBuf,
    stills_dir: PathBuf,
    steps: Vec<Step>,
    idx: usize,
    step_frame: u32,
    frame: u64,
    day: NaiveDate,
    hour: f32,
    lapse_from: f32,
    cursor: Pos2,
    cursor_from: Pos2,
    cursor_visible: bool,
    ripples: Vec<(Pos2, u64)>,
    caption: &'static str,
    drag: Option<i64>,
    requested: u64,
    received: u64,
    stills: HashMap<u64, &'static str>,
    workers: Vec<JoinHandle<()>>,
    finished: bool,
}

fn steps() -> Vec<Step> {
    use Step::*;
    vec![
        Caption("Circle-ToDo – every task is a circle floating in its ring"),
        Pause(75),
        Caption("1 · Double-click inside the daily circle to add a task"),
        Cursor(true),
        MoveTo(Target::Norm(Vec2::new(-0.17, 0.16)), 35),
        Pause(8),
        Click,
        Pause(5),
        Click,
        Do(Act::CreateAtCursor),
        Pause(15),
        Caption("2 · Type a title and a short abstract"),
        Type(Field::Title, "Write report"),
        Pause(8),
        Type(Field::Abstract, "Q4 numbers for the team"),
        Pause(10),
        Caption("3 · Importance sets the size, urgency the colour, optional due time"),
        Do(Act::Importance(0)),
        Pause(12),
        Do(Act::Urgency(2)),
        Pause(12),
        Do(Act::DueHour(17)),
        Pause(20),
        Still("01-new-task"),
        Pause(10),
        MoveTo(Target::Ui("save"), 25),
        Click,
        Do(Act::Save),
        Pause(45),
        Cursor(false),
        Still("02-morning"),
        Caption("4 · Tasks grow during work time – 5 % per hour (time-lapse)"),
        TimeLapse(16.5, 180),
        Pause(20),
        Still("03-afternoon"),
        Caption("Past its due time a task turns red"),
        Pause(60),
        Caption("5 · Drag a daily task into the weekly ring – now it is a weekly task"),
        Cursor(true),
        MoveTo(Target::Task("Sort emails"), 35),
        Pause(10),
        DragTo("Sort emails", Vec2::new(0.36, 0.33), 60),
        Pause(50),
        Still("04-moved-to-week"),
        Pause(10),
        Caption("6 · Click a task and press “Done ✔” to finish it"),
        MoveTo(Target::Task("Call the bank"), 35),
        Click,
        Do(Act::Open("Call the bank")),
        Pause(30),
        MoveTo(Target::Ui("done"), 30),
        Pause(8),
        Still("05-finish"),
        Pause(3),
        Click,
        Do(Act::Complete("Call the bank")),
        Pause(50),
        Still("06-finished"),
        Caption("Ctrl+Z / ⌘Z brings back the last five changes"),
        Cursor(false),
        Pause(75),
        End,
    ]
}

/// Example tasks, in English, relative to the demo's Wednesday.
pub fn seed(db: &Db, day: NaiveDate) {
    let ts = |d: NaiveDate, h: u32| local_ts(d, h).unwrap_or(0);
    let monday = day - chrono::Duration::days(2);
    let first = day - chrono::Duration::days(23);
    let demo: [(&str, &str, Scope, u8, u8, i64, Option<i64>); 13] = [
        ("Send offer", "Price offer for the new client", Scope::Daily, 0, 1, ts(day, 8), Some(ts(day, 11))),
        ("Call the bank", "About the statement", Scope::Daily, 1, 1, ts(day, 8), Some(ts(day, 15))),
        ("Groceries", "Milk, bread, coffee", Scope::Daily, 2, 3, ts(day, 8), None),
        ("Sort emails", "", Scope::Daily, 2, 2, ts(day, 8), None),
        ("Presentation", "Slides for Friday", Scope::Weekly, 0, 1, ts(monday, 8), Some(ts(day + chrono::Duration::days(2), 18))),
        ("Running", "Twice this week", Scope::Weekly, 1, 3, ts(monday, 8), None),
        ("Tax receipts", "Collect and file", Scope::Weekly, 1, 2, ts(monday, 12), None),
        ("Book trip", "Train and hotel", Scope::Monthly, 0, 2, ts(first, 9), Some(ts(day + chrono::Duration::days(15), 18))),
        ("Car service", "", Scope::Monthly, 2, 1, ts(first, 9), None),
        ("Sort photos", "", Scope::Monthly, 2, 3, ts(first, 9), None),
        ("Learn Italian", "Evening class", Scope::Someday, 1, 3, ts(first, 9), None),
        ("Clear basement", "", Scope::Someday, 2, 2, ts(first, 9), None),
        ("Garden bed", "Build a raised bed", Scope::Someday, 0, 3, ts(first, 9), None),
    ];
    for (title, summary, scope, imp, urg, since, due) in demo {
        let mut t = Task::new(scope);
        t.title = title.into();
        t.summary = summary.into();
        t.importance = imp;
        t.urgency = urg;
        t.created = since;
        t.scope_since = since;
        t.due = due;
        db.insert(&t);
    }
}

/// The demo plays on a Wednesday (a full work day).
pub fn demo_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 25).unwrap()
}

impl Recorder {
    pub fn new(dir: PathBuf) -> Recorder {
        let frames_dir = dir.join("frames");
        let stills_dir = dir.join("stills");
        let _ = std::fs::create_dir_all(&frames_dir);
        let _ = std::fs::create_dir_all(&stills_dir);
        let r = Recorder {
            frames_dir,
            stills_dir,
            steps: steps(),
            idx: 0,
            step_frame: 0,
            frame: 0,
            day: demo_day(),
            hour: 9.0,
            lapse_from: 9.0,
            cursor: Pos2::new(900.0, 700.0),
            cursor_from: Pos2::new(900.0, 700.0),
            cursor_visible: false,
            ripples: Vec::new(),
            caption: "",
            drag: None,
            requested: 0,
            received: 0,
            stills: HashMap::new(),
            workers: Vec::new(),
            finished: false,
        };
        r.set_clock();
        r
    }

    /// Seconds of demo time (drives animation and messages).
    pub fn time(&self) -> f64 {
        self.frame as f64 / FPS
    }

    fn set_clock(&self) {
        let secs = (self.hour * 3600.0).round() as i64;
        let dt = self.day.and_hms_opt(0, 0, 0).unwrap() + chrono::Duration::seconds(secs);
        if let Some(t) = chrono::Local.from_local_datetime(&dt).earliest() {
            crate::model::set_clock(t);
        }
    }

    pub fn before_frame(&self) {
        self.set_clock();
    }

    fn target_pos(&self, app: &App, t: &Target) -> Pos2 {
        let (c, r) = app.last_geo;
        match t {
            Target::Norm(v) => c + *v * r,
            Target::Ui(name) => app.ui_rects.get(name).map(|r| r.center()).unwrap_or(self.cursor),
            Target::Task(title) => app
                .tasks
                .iter()
                .find(|x| x.title == *title)
                .and_then(|x| app.bodies.get(&x.id))
                .map(|b| c + b.pos * r)
                .unwrap_or(self.cursor),
        }
    }

    fn task_id(app: &App, title: &str) -> Option<i64> {
        app.tasks.iter().find(|t| t.title == title && !t.done).map(|t| t.id)
    }

    fn act(&mut self, app: &mut App, a: &Act) {
        let now_s = self.time();
        match a {
            Act::CreateAtCursor => {
                let (c, r) = app.last_geo;
                app.apply(Action::Create((self.cursor - c) / r), now_s);
                if let Some(ed) = app.editor.as_mut() {
                    ed.focus_title = false;
                }
            }
            Act::Save => app.apply(Action::SaveEditor, now_s),
            Act::Open(title) => {
                if let Some(id) = Self::task_id(app, title) {
                    app.apply(Action::Open(id), now_s);
                }
            }
            Act::Complete(title) => {
                if let Some(id) = Self::task_id(app, title) {
                    if let Some(t) = app.tasks.iter_mut().find(|t| t.id == id) {
                        if t.done_note.trim().is_empty() {
                            t.done_note = crate::i18n::t("Erledigt.", "Done.").into();
                        }
                    }
                    app.apply(Action::Complete(id), now_s);
                }
            }
            Act::Importance(i) => {
                if let Some(ed) = app.editor.as_mut() {
                    ed.task.importance = *i;
                }
            }
            Act::Urgency(u) => {
                if let Some(ed) = app.editor.as_mut() {
                    ed.task.urgency = *u;
                }
            }
            Act::DueHour(h) => {
                if let Some(ed) = app.editor.as_mut() {
                    ed.task.due = local_ts(self.day, *h);
                }
            }
        }
    }

    /// Advance the script by one frame.
    fn run_script(&mut self, app: &mut App) {
        loop {
            if self.idx >= self.steps.len() {
                self.finished = true;
                return;
            }
            // Take the step out to avoid borrowing `self` twice.
            let step = std::mem::replace(&mut self.steps[self.idx], Step::Pause(0));
            let mut done = true;
            match &step {
                Step::Pause(n) => {
                    done = self.step_frame + 1 >= *n;
                }
                Step::Caption(c) => self.caption = c,
                Step::Cursor(v) => self.cursor_visible = *v,
                Step::MoveTo(t, n) => {
                    if self.step_frame == 0 {
                        self.cursor_from = self.cursor;
                    }
                    let k = ease((self.step_frame + 1) as f32 / *n as f32);
                    let target = self.target_pos(app, t);
                    self.cursor = self.cursor_from + (target - self.cursor_from) * k;
                    done = self.step_frame + 1 >= *n;
                }
                Step::Click => self.ripples.push((self.cursor, self.frame)),
                Step::Do(a) => self.act(app, a),
                Step::Type(f, text) => {
                    let chars = text.chars().count() as u32;
                    if self.step_frame % 2 == 0 {
                        let n = (self.step_frame / 2 + 1).min(chars) as usize;
                        let part: String = text.chars().take(n).collect();
                        if let Some(ed) = app.editor.as_mut() {
                            match f {
                                Field::Title => ed.task.title = part,
                                Field::Abstract => ed.task.summary = part,
                            }
                        }
                    }
                    done = self.step_frame + 1 >= chars * 2;
                }
                Step::TimeLapse(to, n) => {
                    if self.step_frame == 0 {
                        self.lapse_from = self.hour;
                    }
                    let k = (self.step_frame + 1) as f32 / *n as f32;
                    self.hour = self.lapse_from + (to - self.lapse_from) * k;
                    done = self.step_frame + 1 >= *n;
                }
                Step::DragTo(title, target, n) => {
                    if self.step_frame == 0 {
                        self.cursor_from = self.cursor;
                        self.drag = Self::task_id(app, title);
                        app.drag = self.drag;
                    }
                    let (c, r) = app.last_geo;
                    let k = ease((self.step_frame + 1) as f32 / *n as f32);
                    let goal = c + *target * r;
                    self.cursor = self.cursor_from + (goal - self.cursor_from) * k;
                    if let Some(b) = self.drag.and_then(|id| app.bodies.get_mut(&id)) {
                        b.pos = (self.cursor - c) / r;
                    }
                    done = self.step_frame + 1 >= *n;
                    if done {
                        app.drag = None;
                        if let Some(id) = self.drag.take() {
                            let scope = Scope::from_distance(target.length());
                            app.apply(Action::SetScope(id, scope), self.time());
                        }
                    }
                }
                Step::Still(name) => {
                    self.stills.insert(self.frame, name);
                }
                Step::End => {
                    self.finished = true;
                }
            }
            self.steps[self.idx] = step;
            if done {
                self.idx += 1;
                self.step_frame = 0;
            } else {
                self.step_frame += 1;
                return;
            }
            if self.finished {
                return;
            }
            // Instant steps fall through to the next one in the same frame,
            // but a finished timed step ends this frame.
            if matches!(
                self.steps.get(self.idx - 1),
                Some(Step::Pause(_) | Step::MoveTo(..) | Step::Type(..) | Step::TimeLapse(..) | Step::DragTo(..))
            ) {
                return;
            }
        }
    }

    fn paint_overlay(&self, ctx: &egui::Context, app: &App) {
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("demo_overlay")));
        let screen = ctx.screen_rect();

        // Clock badge.
        let wd = crate::model::weekdays_short()[chrono::Datelike::weekday(&self.day).num_days_from_monday() as usize];
        let mins = (self.hour * 60.0).round() as i32;
        let clock = format!("{wd} {}  {:02}:{:02}", self.day.format("%d.%m."), mins / 60, mins % 60);
        let badge = egui::Rect::from_min_size(Pos2::new(14.0, 34.0), egui::vec2(170.0, 30.0));
        painter.rect_filled(badge, 8.0, Color32::from_black_alpha(170));
        painter.text(badge.center(), Align2::CENTER_CENTER, clock, FontId::monospace(16.0), Color32::from_rgb(255, 200, 140));

        // Caption.
        if !self.caption.is_empty() {
            let galley = painter.layout_no_wrap(self.caption.to_string(), FontId::proportional(20.0), Color32::WHITE);
            let size = galley.size() + egui::vec2(36.0, 20.0);
            let rect = egui::Rect::from_center_size(Pos2::new(screen.center().x, 58.0), size);
            painter.rect_filled(rect, 12.0, Color32::from_black_alpha(200));
            painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
        }

        // Click ripples.
        for (p, f) in &self.ripples {
            let age = (self.frame.saturating_sub(*f)) as f32;
            if age < 18.0 {
                let k = age / 18.0;
                painter.circle_stroke(*p, 6.0 + 22.0 * k, Stroke::new(3.0, Color32::from_white_alpha(((1.0 - k) * 220.0) as u8)));
            }
        }

        // Drop hint while dragging.
        if self.drag.is_some() {
            let (c, r) = app.last_geo;
            let scope = Scope::from_distance(((self.cursor - c) / r).length());
            painter.text(
                self.cursor + egui::vec2(0.0, -34.0),
                Align2::CENTER_CENTER,
                format!("» {}", scope.label()),
                FontId::proportional(15.0),
                Color32::WHITE,
            );
        }

        // Mouse pointer.
        if self.cursor_visible {
            let p = self.cursor;
            let pts = [(0.0, 0.0), (0.0, 19.0), (4.6, 14.6), (8.0, 22.0), (11.0, 20.8), (7.6, 13.6), (13.6, 13.6)]
                .map(|(x, y)| p + egui::vec2(x, y));
            painter.add(Shape::convex_polygon(pts[..].to_vec(), Color32::WHITE, Stroke::NONE));
            painter.add(Shape::closed_line(pts.to_vec(), Stroke::new(1.4, Color32::BLACK)));
        }
    }

    fn collect_frames(&mut self, ctx: &egui::Context) {
        let shots: Vec<(u64, std::sync::Arc<egui::ColorImage>)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Screenshot { image, user_data, .. } => {
                        let n = user_data.data.as_ref().and_then(|d| d.downcast_ref::<u64>()).copied()?;
                        Some((n, image.clone()))
                    }
                    _ => None,
                })
                .collect()
        });
        for (n, img) in shots {
            self.received += 1;
            let frame_path = self.frames_dir.join(format!("frame_{n:05}.png"));
            let still = self.stills.get(&n).map(|s| self.stills_dir.join(format!("{s}.png")));
            self.workers.push(std::thread::spawn(move || {
                let [w, h] = img.size;
                let mut bytes = Vec::with_capacity(w * h * 4);
                for p in &img.pixels {
                    bytes.extend_from_slice(&p.to_srgba_unmultiplied());
                }
                if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                    let _ = buf.save(&frame_path);
                    if let Some(s) = still {
                        let _ = buf.save(s);
                    }
                }
            }));
            if self.workers.len() > 24 {
                let first = self.workers.remove(0);
                let _ = first.join();
            }
        }
    }

    pub fn after_frame(&mut self, app: &mut App, ctx: &egui::Context) {
        self.collect_frames(ctx);
        if !self.finished {
            // Give the window a moment to settle before the first frame.
            if ctx.cumulative_pass_nr() > 10 {
                self.run_script(app);
                self.paint_overlay(ctx, app);
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(self.frame)));
                self.requested += 1;
                self.frame += 1;
            }
        } else if self.received >= self.requested {
            for w in self.workers.drain(..) {
                let _ = w.join();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let _ = i18n::en();
    }
}

fn ease(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}
