//! Data model: tasks, scopes, levels and growth settings.

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone};
use egui::Color32;
use serde::{Deserialize, Serialize};

use crate::i18n::{t, Lang};

/// Offset of the app's clock from the real clock, in seconds. Only the demo
/// recording moves it (to show a time-lapse); normally it is 0.
static CLOCK_OFFSET: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// The app's current time (the real time, unless a demo moved the clock).
pub fn now() -> chrono::DateTime<Local> {
    Local::now() + chrono::Duration::seconds(CLOCK_OFFSET.load(std::sync::atomic::Ordering::Relaxed))
}

/// Let the app's clock show `target` from now on.
pub fn set_clock(target: chrono::DateTime<Local>) {
    let off = (target - Local::now()).num_seconds();
    CLOCK_OFFSET.store(off, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Daily,
    Weekly,
    Monthly,
    Someday,
}

impl Scope {
    pub const ALL: [Scope; 4] = [Scope::Daily, Scope::Weekly, Scope::Monthly, Scope::Someday];

    pub fn label(self) -> &'static str {
        match self {
            Scope::Daily => t("Täglich", "Daily"),
            Scope::Weekly => t("Wöchentlich", "Weekly"),
            Scope::Monthly => t("Monatlich", "Monthly"),
            Scope::Someday => t("Irgendwann", "Anytime"),
        }
    }

    pub fn to_i64(self) -> i64 {
        match self {
            Scope::Daily => 0,
            Scope::Weekly => 1,
            Scope::Monthly => 2,
            Scope::Someday => 3,
        }
    }

    pub fn from_i64(v: i64) -> Scope {
        match v {
            1 => Scope::Weekly,
            2 => Scope::Monthly,
            3 => Scope::Someday,
            _ => Scope::Daily,
        }
    }

    /// Inner and outer edge of this zone, as a fraction of the outermost radius.
    pub fn bounds(self) -> (f32, f32) {
        match self {
            Scope::Daily => (0.0, 0.37),
            Scope::Weekly => (0.37, 0.61),
            Scope::Monthly => (0.61, 0.82),
            Scope::Someday => (0.82, 1.0),
        }
    }

    pub fn from_distance(d: f32) -> Scope {
        if d < Scope::Daily.bounds().1 {
            Scope::Daily
        } else if d < Scope::Weekly.bounds().1 {
            Scope::Weekly
        } else if d < Scope::Monthly.bounds().1 {
            Scope::Monthly
        } else {
            Scope::Someday
        }
    }
}

/// Importance A/B/C: 0 = A (very important, biggest) .. 2 = C (small).
pub fn importance_labels() -> [&'static str; 3] {
    [
        t("A – sehr wichtig", "A – very important"),
        t("B – wichtig", "B – important"),
        t("C – weniger wichtig", "C – less important"),
    ]
}
/// Urgency A/B/C/D: 0 = A (red, most urgent) .. 3 = D (green).
pub fn urgency_labels() -> [&'static str; 4] {
    [
        t("A – sofort (rot)", "A – now (red)"),
        t("B – bald (gelb)", "B – soon (yellow)"),
        t("C – demnächst (blau)", "C – later (blue)"),
        t("D – hat Zeit (grün)", "D – no rush (green)"),
    ]
}

pub fn urgency_color(u: u8) -> Color32 {
    match u {
        0 => Color32::from_rgb(232, 72, 72),   // red
        1 => Color32::from_rgb(244, 196, 48),  // yellow
        2 => Color32::from_rgb(66, 146, 232),  // blue
        _ => Color32::from_rgb(64, 196, 120),  // green
    }
}

pub fn urgency_text_color(u: u8) -> Color32 {
    if u == 1 {
        Color32::from_rgb(40, 32, 8)
    } else {
        Color32::WHITE
    }
}

/// Base radius in pixels (for an outer ring radius of 400 px).
pub fn importance_base_radius(i: u8) -> f32 {
    match i {
        0 => 34.0,
        1 => 25.0,
        _ => 17.0,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: i64,
    pub title: String,
    #[serde(rename = "abstract")]
    pub summary: String,
    pub detail: String,
    pub scope: Scope,
    pub importance: u8,
    pub urgency: u8,
    /// Unix seconds when the task was created ("Einstellungstag").
    pub created: i64,
    /// Unix seconds since the task is in its current scope (growth starts here).
    pub scope_since: i64,
    pub done: bool,
    #[serde(default)]
    pub done_at: Option<i64>,
    /// Optional due time (unix seconds). Daily: a full hour today; weekly/monthly:
    /// the end of work time on the chosen day. After it the task turns red.
    #[serde(default)]
    pub due: Option<i64>,
    /// Colour of the small circle inside the bubble (None = plain light highlight).
    #[serde(default)]
    pub mark: Option<[u8; 3]>,
    /// How much is done, in eighths (0 = nothing, 8 = all).
    #[serde(default)]
    pub progress: u8,
    /// T-shirt size: 0 = S, 1 = M, 2 = L, 3 = XL, 4 = XXL (allowed range depends on the scope).
    #[serde(default)]
    pub size: u8,
    /// Pinned in the zone's main-task slot at 12 o'clock (one per daily/weekly/monthly zone).
    #[serde(default)]
    pub pinned: bool,
    /// Shown as the main task of another zone's slot (e.g. a monthly task worked on
    /// today): the task stays in its own ring, an arrow points to that slot.
    /// Does not count in that zone's planning.
    #[serde(default)]
    pub link: Option<Scope>,
    /// Files, folders, web links and saved e-mails dragged onto the task.
    #[serde(default)]
    pub resources: Vec<Resource>,
    /// For a subtask: its main task. Subtasks show the main task's links and colour tag.
    #[serde(default)]
    pub parent: Option<i64>,
    /// Note written when the task is finished (required before "Erledigt").
    #[serde(default)]
    pub done_note: String,
    /// E-mails dropped onto the completion note (kept as copies, like links).
    #[serde(default)]
    pub done_mails: Vec<Resource>,
    /// Level ("Ebene", e.g. work or private) the task belongs to: index into `Settings::levels`.
    #[serde(default)]
    pub level: u8,
}

/// What a dragged-in link points to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResKind {
    File,
    Folder,
    Url,
    Mail,
    /// An appointment (e.g. dragged out of the Outlook calendar), kept as data.
    Event,
}

/// An appointment, kept as data (read-only view).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventCopy {
    pub title: String,
    /// Unix seconds.
    pub start: i64,
    pub end: Option<i64>,
    pub all_day: bool,
    pub location: String,
    pub organizer: String,
    pub attendees: Vec<String>,
    pub description: String,
    /// For a series: how it repeats (this copy is the one occurrence that was dropped).
    pub series: Option<String>,
}

/// A copy of an e-mail, kept as text (attachments left out, only their names kept).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailCopy {
    pub subject: String,
    pub from: String,
    pub to: String,
    pub cc: String,
    pub date: String,
    pub body: String,
    pub attachments: Vec<String>,
}

/// One link of a task: a file or folder path, a web address, or a saved e-mail.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resource {
    pub kind: ResKind,
    /// Path (file, folder, local copy of the e-mail) or web address.
    pub target: String,
    /// Shown name.
    pub title: String,
    /// Unix seconds when it was added.
    #[serde(default)]
    pub added: i64,
    #[serde(default)]
    pub mail: Option<MailCopy>,
    #[serde(default)]
    pub event: Option<EventCopy>,
}

impl Task {
    pub fn new(scope: Scope) -> Task {
        let now = now().timestamp();
        Task {
            id: 0,
            title: String::new(),
            summary: String::new(),
            detail: String::new(),
            scope,
            importance: 1,
            urgency: 2,
            created: now,
            scope_since: now,
            done: false,
            done_at: None,
            due: None,
            mark: None,
            progress: 0,
            size: 0,
            pinned: false,
            link: None,
            resources: Vec::new(),
            parent: None,
            done_note: String::new(),
            done_mails: Vec::new(),
            level: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub daily_pct_per_hour: f32,
    pub work_start_hour: u32,
    pub work_end_hour: u32,
    pub weekly_pct_per_day: f32,
    pub monthly_pct_per_week: f32,
    pub someday_pct_per_month: f32,
    pub max_factor: f32,
    pub motion: f32,
    pub language: Lang,
    /// Main view: circles or burn-down chart.
    pub view: View,
    /// Bar size of the burn-down chart.
    pub period: Period,
    /// View extras (all on by default): main-task slots, time progress on the
    /// day/week/month rings, progress cut + due ring on task bubbles, capacity fill.
    pub show_main_slot: bool,
    pub show_ring_progress: bool,
    pub show_task_progress: bool,
    pub show_load: bool,
    /// Legend texts for the small-circle colours, keyed by "#rrggbb" (max 32 characters).
    pub mark_labels: std::collections::BTreeMap<String, String>,
    /// How much fits into a day / week / month, counted in S tasks.
    pub capacity: [f32; 3],
    /// Per day / week / month: factor of each size step, [M = x·S, L = x·M, XL = x·L, XXL = x·XL].
    pub size_factors: [[f32; 4]; 3],
    /// Names of the levels ("Ebenen"), 1 to 3, each at most 16 characters.
    pub levels: Vec<String>,
    /// The level shown (index into `levels`).
    pub current_level: u8,
}

/// At most this many levels.
pub const MAX_LEVELS: usize = 3;
/// Longest level name, in characters.
pub const LEVEL_NAME_MAX: usize = 16;

pub fn default_levels() -> Vec<String> {
    vec!["Beruflich".into(), "Privat".into()]
}

impl Settings {
    /// Keeps the levels valid: 1 to 3 names of at most 16 characters, a valid current level.
    pub fn fix_levels(&mut self) {
        if self.levels.is_empty() {
            self.levels = default_levels();
        }
        self.levels.truncate(MAX_LEVELS);
        for l in self.levels.iter_mut() {
            if l.chars().count() > LEVEL_NAME_MAX {
                *l = l.chars().take(LEVEL_NAME_MAX).collect();
            }
        }
        if self.current_level as usize >= self.levels.len() {
            self.current_level = 0;
        }
    }

    /// Shown name of a level (a placeholder when it was left empty).
    pub fn level_name(&self, i: usize) -> String {
        match self.levels.get(i).map(|s| s.trim()) {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => crate::tf!("Ebene {}", "Level {}", i + 1),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum View {
    #[default]
    Circles,
    Burndown,
    History,
    Tracking,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Period {
    Day,
    #[default]
    Week,
    Month,
    Year,
}

impl Period {
    pub const ALL: [Period; 4] = [Period::Day, Period::Week, Period::Month, Period::Year];
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            daily_pct_per_hour: 5.0,
            work_start_hour: 8,
            work_end_hour: 18,
            weekly_pct_per_day: 5.0,
            monthly_pct_per_week: 5.0,
            someday_pct_per_month: 5.0,
            max_factor: 3.0,
            motion: 1.0,
            language: Lang::De,
            view: View::Circles,
            period: Period::Week,
            show_main_slot: true,
            show_ring_progress: true,
            show_task_progress: true,
            show_load: true,
            mark_labels: Default::default(),
            capacity: [10.0, 25.0, 60.0],
            size_factors: [[3.0; 4]; 3],
            levels: default_levels(),
            current_level: 0,
        }
    }
}

/// Monday to Friday count as work days ("Werktage").
pub fn is_workday(d: NaiveDate) -> bool {
    d.weekday().number_from_monday() <= 5
}

/// Work days (Mon-Fri) in the half-open range `from..to`.
fn workdays_between(from: NaiveDate, to: NaiveDate) -> i64 {
    let days = (to - from).num_days();
    if days <= 0 {
        return 0;
    }
    let mut count = (days / 7) * 5;
    let mut d = from + chrono::Duration::days((days / 7) * 7);
    while d < to {
        if is_workday(d) {
            count += 1;
        }
        d = d.succ_opt().unwrap_or(to);
    }
    count
}

/// Work hours (Mon-Fri, `start_h`:00 .. `end_h`:00) between two local times.
pub fn work_hours_local(a: NaiveDateTime, b: NaiveDateTime, start_h: u32, end_h: u32) -> f32 {
    if b <= a || end_h <= start_h {
        return 0.0;
    }
    let window = |day: NaiveDate| {
        let s = day.and_hms_opt(start_h.min(23), 0, 0).unwrap();
        let e = if end_h >= 24 {
            day.succ_opt().unwrap_or(day).and_hms_opt(0, 0, 0).unwrap()
        } else {
            day.and_hms_opt(end_h, 0, 0).unwrap()
        };
        (s, e)
    };
    let overlap = |from: NaiveDateTime, to: NaiveDateTime, day: NaiveDate| {
        if !is_workday(day) {
            return 0.0;
        }
        let (s, e) = window(day);
        let lo = from.max(s);
        let hi = to.min(e);
        ((hi - lo).num_seconds().max(0)) as f32
    };
    let (da, db) = (a.date(), b.date());
    let secs = if da == db {
        overlap(a, b, da)
    } else {
        let first = overlap(a, da.and_hms_opt(23, 59, 59).unwrap(), da);
        let last = overlap(db.and_hms_opt(0, 0, 0).unwrap(), b, db);
        let middle = da.succ_opt().map(|d| workdays_between(d, db)).unwrap_or(0) as f32;
        first + last + middle * ((end_h.min(24) - start_h) as f32 * 3600.0)
    };
    secs / 3600.0
}

/// Hours between `since` and `now` that fall inside work time (Mon-Fri,
/// `start_h`:00 .. `end_h`:00). Only these hours make a task grow.
pub fn work_hours(since: i64, now: i64, start_h: u32, end_h: u32) -> f32 {
    let to_local = |ts: i64| Local.timestamp_opt(ts, 0).single().map(|d| d.naive_local());
    match (to_local(since), to_local(now)) {
        (Some(a), Some(b)) => work_hours_local(a, b, start_h, end_h),
        _ => 0.0,
    }
}

/// How far a period's work time has gone: (fraction 0..1, work hours left).
pub struct Progress {
    pub frac: f32,
    pub hours_left: f32,
}

fn progress(start: NaiveDate, end_excl: NaiveDate, now: NaiveDateTime, s: &Settings) -> Progress {
    let a = start.and_hms_opt(0, 0, 0).unwrap();
    let b = end_excl.and_hms_opt(0, 0, 0).unwrap();
    let total = work_hours_local(a, b, s.work_start_hour, s.work_end_hour);
    let done = work_hours_local(a, now.min(b), s.work_start_hour, s.work_end_hour);
    Progress {
        frac: if total > 0.0 { (done / total).clamp(0.0, 1.0) } else { 0.0 },
        hours_left: (total - done).max(0.0),
    }
}

pub fn day_progress(now: NaiveDateTime, s: &Settings) -> Progress {
    let d = now.date();
    progress(d, d.succ_opt().unwrap_or(d), now, s)
}

/// Work week Monday..Friday.
pub fn week_progress(now: NaiveDateTime, s: &Settings) -> Progress {
    let d = now.date();
    let monday = d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64);
    progress(monday, monday + chrono::Duration::days(7), now, s)
}

/// Work days of the current calendar month.
pub fn month_progress(now: NaiveDateTime, s: &Settings) -> Progress {
    let d = now.date();
    let first = d.with_day(1).unwrap();
    let next = if d.month() == 12 {
        NaiveDate::from_ymd_opt(d.year() + 1, 1, 1).unwrap()
    } else {
        NaiveDate::from_ymd_opt(d.year(), d.month() + 1, 1).unwrap()
    };
    progress(first, next, now, s)
}

/// Work days (Mon-Fri) in an average month, used for the "per month" growth rate.
pub const WORKDAYS_PER_MONTH: f32 = 21.7;

/// Growth factor (1.0 = standard size) for a task at time `now`.
/// The task's age is counted in work hours (Mon-Fri); weekly/monthly/someday rates are
/// converted with one work day = (work end - work start) hours, a week = 5 work days.
pub fn growth_factor(t: &Task, s: &Settings, now: i64) -> f32 {
    // With a due time the task grows towards it (every work hour) and stops there.
    let end = match t.due {
        Some(d) if t.scope != Scope::Someday => now.min(d),
        _ => now,
    };
    let h = work_hours(t.scope_since, end, s.work_start_hour, s.work_end_hour);
    let day_len = (s.work_end_hour.saturating_sub(s.work_start_hour)).max(1) as f32;
    let work_days = h / day_len;
    let pct = match t.scope {
        Scope::Daily => s.daily_pct_per_hour * h,
        Scope::Weekly => s.weekly_pct_per_day * work_days,
        Scope::Monthly => s.monthly_pct_per_week * (work_days / 5.0),
        Scope::Someday => s.someday_pct_per_month * (work_days / WORKDAYS_PER_MONTH),
    };
    (1.0 + pct / 100.0).clamp(1.0, s.max_factor.max(1.0))
}

pub fn is_overdue(t: &Task, now: i64) -> bool {
    t.scope != Scope::Someday && t.due.map(|d| now >= d).unwrap_or(false)
}

/// Urgency used for the colour: red (A) once the due time has passed.
pub fn effective_urgency(t: &Task, now: i64) -> u8 {
    if is_overdue(t, now) {
        0
    } else {
        t.urgency
    }
}

pub fn weekdays_short() -> [&'static str; 7] {
    if crate::i18n::en() {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    } else {
        ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"]
    }
}

pub fn month_names() -> [&'static str; 12] {
    if crate::i18n::en() {
        [
            "January", "February", "March", "April", "May", "June", "July", "August",
            "September", "October", "November", "December",
        ]
    } else {
        [
            "Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September",
            "Oktober", "November", "Dezember",
        ]
    }
}

/// Unix seconds of a local date and hour.
pub fn local_ts(day: NaiveDate, hour: u32) -> Option<i64> {
    let dt = if hour >= 24 {
        day.succ_opt()?.and_hms_opt(0, 0, 0)?
    } else {
        day.and_hms_opt(hour, 0, 0)?
    };
    Local.from_local_datetime(&dt).earliest().map(|d| d.timestamp())
}

pub fn local_date(ts: i64) -> Option<NaiveDate> {
    Local.timestamp_opt(ts, 0).single().map(|d| d.date_naive())
}

/// "Do 26.11., 18:00"
pub fn format_due(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| {
            format!(
                "{} {}",
                weekdays_short()[d.weekday().num_days_from_monday() as usize],
                d.format("%d.%m., %H:%M")
            )
        })
        .unwrap_or_default()
}

/// Short label inside a bubble: "14:00" today, otherwise "Do 26.".
pub fn short_due(ts: i64) -> String {
    let today = now().date_naive();
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| {
            if d.date_naive() == today {
                d.format("%H:%M").to_string()
            } else {
                format!(
                    "{} {}.",
                    weekdays_short()[d.weekday().num_days_from_monday() as usize],
                    d.day()
                )
            }
        })
        .unwrap_or_default()
}

pub fn format_ts(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%d.%m.%Y %H:%M").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(d: u32, h: u32, m: u32) -> i64 {
        let dt = chrono::NaiveDate::from_ymd_opt(2026, 11, d).unwrap().and_hms_opt(h, m, 0).unwrap();
        Local.from_local_datetime(&dt).single().unwrap().timestamp()
    }

    #[test]
    fn growth_only_in_work_time() {
        // Same day, 7:00 -> 10:00 counts 2 hours (8-10).
        assert!((work_hours(ts(2, 7, 0), ts(2, 10, 0), 8, 18) - 2.0).abs() < 0.01);
        // Evening doesn't count.
        assert!(work_hours(ts(2, 18, 30), ts(2, 23, 0), 8, 18).abs() < 0.01);
        // 16:00 day 2 -> 9:00 day 4: 2 + 10 + 1 = 13 hours.
        assert!((work_hours(ts(2, 16, 0), ts(4, 9, 0), 8, 18) - 13.0).abs() < 0.01);
        let mut t = Task::new(Scope::Daily);
        t.scope_since = ts(2, 8, 0);
        let s = Settings::default();
        // 4 work hours at 5 % = +20 %.
        assert!((growth_factor(&t, &s, ts(2, 12, 0)) - 1.20).abs() < 0.001);
    }

    #[test]
    fn weekends_dont_count() {
        // Fri 6.11. 16:00 -> Mon 9.11. 10:00: 2 h Friday + 2 h Monday.
        assert!((work_hours(ts(6, 16, 0), ts(9, 10, 0), 8, 18) - 4.0).abs() < 0.01);
        // Two full weeks Mon 2.11. 0:00 -> Mon 16.11. 0:00 = 10 work days.
        assert!((work_hours(ts(2, 0, 0), ts(16, 0, 0), 8, 18) - 100.0).abs() < 0.01);
        let s = Settings::default();
        let at = |d: u32, h: u32| {
            chrono::NaiveDate::from_ymd_opt(2026, 11, d).unwrap().and_hms_opt(h, 0, 0).unwrap()
        };
        // Wednesday 13:00 = half of the work week.
        assert!((week_progress(at(4, 13), &s).frac - 0.5).abs() < 0.001);
        // Saturday: the week is over.
        assert!((week_progress(at(7, 12), &s).frac - 1.0).abs() < 0.001);
        // November 2026 has 21 work days; 30.11. 18:00 ends it.
        let m = month_progress(at(2, 8), &s);
        assert!((m.hours_left - 210.0).abs() < 0.01);
        assert!((month_progress(at(30, 18), &s).frac - 1.0).abs() < 0.001);
    }
}

pub fn mark_to_i64(m: Option<[u8; 3]>) -> Option<i64> {
    m.map(|[r, g, b]| ((r as i64) << 16) | ((g as i64) << 8) | b as i64)
}

pub fn mark_from_i64(v: Option<i64>) -> Option<[u8; 3]> {
    v.map(|v| [((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8])
}

/// Ready-made colours for the small circle.
pub const MARK_COLORS: [[u8; 3]; 10] = [
    [255, 255, 255],
    [150, 90, 220],
    [236, 92, 170],
    [255, 140, 40],
    [40, 200, 220],
    [160, 220, 60],
    [140, 96, 60],
    [130, 136, 150],
    [20, 24, 32],
    [255, 214, 0],
];

pub const MARK_LABEL_MAX: usize = 32;

pub fn mark_key(m: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", m[0], m[1], m[2])
}

pub const SIZE_NAMES: [&str; 5] = ["S", "M", "L", "XL", "XXL"];

/// How many T-shirt sizes a scope offers: daily S–M, weekly S–L, monthly S–XL, anytime S–XXL.
pub fn sizes_for(scope: Scope) -> u8 {
    match scope {
        Scope::Daily => 2,
        Scope::Weekly => 3,
        Scope::Monthly => 4,
        Scope::Someday => 5,
    }
}

/// Weight of a task in S units (S = 1, M = x, L = x², …) for its scope.
pub fn size_weight(t: &Task, s: &Settings) -> f32 {
    let i = match t.scope {
        Scope::Daily => 0,
        Scope::Weekly => 1,
        Scope::Monthly => 2,
        Scope::Someday => return 0.0,
    };
    let size = t.size.min(sizes_for(t.scope) - 1) as i32;
    s.size_factors[i].iter().take(size as usize).map(|f| f.max(1.0)).product()
}

/// Planned load of a scope as a fraction of its capacity (1.0 = full).
/// Open tasks count with their size; finished eighths (progress) are taken off.
pub fn scope_load(tasks: &[Task], scope: Scope, s: &Settings) -> Option<f32> {
    let i = match scope {
        Scope::Daily => 0,
        Scope::Weekly => 1,
        Scope::Monthly => 2,
        Scope::Someday => return None,
    };
    let units: f32 = tasks
        .iter()
        .filter(|t| !t.done && t.scope == scope)
        .map(|t| size_weight(t, s) * (1.0 - t.progress.min(8) as f32 / 8.0))
        .sum();
    Some(units / s.capacity[i].max(0.1))
}

/// The main-task slot of a zone: centre (relative to the rings) and radius.
/// Sits at 12 o'clock just below the zone's label. Anytime has none.
pub fn slot_of(scope: Scope) -> Option<(egui::Vec2, f32)> {
    let (a, b) = scope.bounds();
    let (centre, radius) = match scope {
        Scope::Daily => (b * 0.55, b * 0.24),
        Scope::Weekly | Scope::Monthly => (a + (b - a) * 0.40, (b - a) * 0.33),
        Scope::Someday => return None,
    };
    Some((egui::Vec2::new(0.0, -centre), radius))
}

/// The subtask circle of today's ring: at 6 o'clock, opposite the main-task slot.
/// Dropping a weekly, monthly or anytime task on it makes a subtask for today.
pub fn sub_slot() -> (egui::Vec2, f32) {
    let (_, b) = Scope::Daily.bounds();
    (egui::Vec2::new(0.0, b * 0.55), b * 0.24)
}

pub fn at_sub_slot(p: egui::Vec2) -> bool {
    let (c, r) = sub_slot();
    (p - c).length() <= r * 1.1
}

/// The zone whose slot contains `p` (relative position), if any.
pub fn slot_at(p: egui::Vec2) -> Option<Scope> {
    [Scope::Daily, Scope::Weekly, Scope::Monthly]
        .into_iter()
        .find(|s| slot_of(*s).map(|(c, r)| (p - c).length() <= r * 1.1).unwrap_or(false))
}
