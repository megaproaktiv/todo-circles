//! Burn-down chart: for each day / week / month / year a stacked bar with
//! how many tasks were done, still open and overdue at the end of that period.

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use crate::i18n;
use crate::model::{month_names, Period, Scope, Task};
use crate::tf;

pub const DONE: Color32 = Color32::from_rgb(40, 104, 40);
pub const OPEN: Color32 = Color32::from_rgb(222, 178, 72);
pub const OVERDUE: Color32 = Color32::from_rgb(198, 78, 78);
const AXIS: Color32 = Color32::from_rgb(150, 160, 185);
const TEXT: Color32 = Color32::from_rgb(220, 226, 240);

pub fn period_label(p: Period) -> &'static str {
    match p {
        Period::Day => i18n::t("Täglich", "Daily"),
        Period::Week => i18n::t("Wöchentlich", "Weekly"),
        Period::Month => i18n::t("Monatlich", "Monthly"),
        Period::Year => i18n::t("Jährlich", "Yearly"),
    }
}

fn period_start(d: NaiveDate, p: Period) -> NaiveDate {
    match p {
        Period::Day => d,
        Period::Week => d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64),
        Period::Month => d.with_day(1).unwrap(),
        Period::Year => NaiveDate::from_ymd_opt(d.year(), 1, 1).unwrap(),
    }
}

fn next_start(s: NaiveDate, p: Period) -> NaiveDate {
    match p {
        Period::Day => s + chrono::Duration::days(1),
        Period::Week => s + chrono::Duration::days(7),
        Period::Month => {
            if s.month() == 12 {
                NaiveDate::from_ymd_opt(s.year() + 1, 1, 1).unwrap()
            } else {
                NaiveDate::from_ymd_opt(s.year(), s.month() + 1, 1).unwrap()
            }
        }
        Period::Year => NaiveDate::from_ymd_opt(s.year() + 1, 1, 1).unwrap(),
    }
}

fn midnight_ts(d: NaiveDate) -> i64 {
    Local
        .from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .map(|x| x.timestamp())
        .unwrap_or(0)
}

#[derive(Clone, Copy, Default)]
pub struct Bar {
    pub start: Option<NaiveDate>,
    pub done: usize,
    pub open: usize,
    pub overdue: usize,
}

impl Bar {
    fn total(&self) -> usize {
        self.done + self.open + self.overdue
    }
}

/// Counts at the end of each of the last `n` periods (the current one ends now).
pub fn bars(tasks: &[Task], p: Period, n: usize, now: chrono::DateTime<Local>) -> Vec<Bar> {
    let now_ts = now.timestamp();
    let mut starts = vec![period_start(now.date_naive(), p)];
    while starts.len() < n {
        let prev = period_start(*starts.last().unwrap() - chrono::Duration::days(1), p);
        starts.push(prev);
    }
    starts.reverse();
    starts
        .into_iter()
        .map(|s| {
            let end = midnight_ts(next_start(s, p)).min(now_ts);
            let mut b = Bar { start: Some(s), ..Bar::default() };
            for t in tasks.iter().filter(|t| t.created <= end) {
                let done_at = if t.done { Some(t.done_at.unwrap_or(t.created)) } else { None };
                if done_at.map(|d| d <= end).unwrap_or(false) {
                    b.done += 1;
                } else if t.scope != Scope::Someday && t.due.map(|d| d <= end).unwrap_or(false) {
                    b.overdue += 1;
                } else {
                    b.open += 1;
                }
            }
            b
        })
        .collect()
}

/// Upper end of the y axis: 1, 2, 2.5 or 5 times a power of ten.
fn nice_max(v: usize) -> usize {
    let v = v.max(4) as f64;
    let mag = 10f64.powf(v.log10().floor());
    for k in [1.0, 2.0, 2.5, 5.0, 10.0] {
        if k * mag >= v {
            return ((k * mag).round() as usize).max(4);
        }
    }
    (10.0 * mag) as usize
}

fn labels(start: NaiveDate, prev: Option<NaiveDate>, p: Period) -> (String, Option<String>) {
    let short_month = |d: NaiveDate| -> String { month_names()[d.month0() as usize].chars().take(3).collect() };
    match p {
        Period::Day => {
            let new_month = prev.map(|x| x.month() != start.month()).unwrap_or(true);
            (format!("{:02}", start.day()), new_month.then(|| short_month(start)))
        }
        Period::Week => {
            let w = start.iso_week();
            let new_year = prev.map(|x| x.iso_week().year() != w.year()).unwrap_or(true);
            (format!("{:02}", w.week()), new_year.then(|| w.year().to_string()))
        }
        Period::Month => {
            let new_year = prev.map(|x| x.year() != start.year()).unwrap_or(true);
            (short_month(start), new_year.then(|| start.year().to_string()))
        }
        Period::Year => (start.year().to_string(), None),
    }
}

fn dashed(painter: &egui::Painter, a: Pos2, b: Pos2) {
    painter.extend(egui::Shape::dashed_line(&[a, b], Stroke::new(1.0, AXIS), 5.0, 4.0));
}

pub fn draw(ui: &mut egui::Ui, tasks: &[Task], p: Period, bg: Color32) {
    let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::hover());
    let rect = resp.rect;
    painter.rect_filled(rect, 0.0, bg);
    let mono = |s: f32| FontId::monospace(s);

    let title = tf!("Burn-down ({})", "{} burn-down", period_label(p));
    painter.text(Pos2::new(rect.center().x, rect.top() + 18.0), Align2::CENTER_CENTER, title, mono(14.0), TEXT);

    // Plot area (room for axis labels on the left/bottom and the legend on the right).
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 56.0, rect.top() + 44.0),
        Pos2::new(rect.right() - 120.0, rect.bottom() - 58.0),
    );
    if plot.width() < 80.0 || plot.height() < 60.0 {
        return;
    }
    let slot = match p {
        Period::Day | Period::Week => 26.0,
        Period::Month => 34.0,
        Period::Year => 48.0,
    };
    let mut n = (plot.width() / slot).floor().clamp(3.0, 80.0) as usize;
    if p == Period::Year {
        // From the first task's year (at least 5 bars).
        let first = tasks.iter().map(|t| t.created).min();
        let years = first
            .and_then(|f| Local.timestamp_opt(f, 0).single())
            .map(|f| (crate::model::now().year() - f.year() + 1) as usize)
            .unwrap_or(1);
        n = n.min(years.max(5));
    }
    let data = bars(tasks, p, n, crate::model::now());
    let max = nice_max(data.iter().map(|b| b.total()).max().unwrap_or(0));
    let y_of = |v: f32| plot.bottom() - plot.height() * v / max as f32;

    // Axes and ticks: 0, half, max.
    dashed(&painter, Pos2::new(plot.left(), plot.top()), Pos2::new(plot.left(), plot.bottom()));
    dashed(&painter, Pos2::new(plot.left(), plot.bottom()), Pos2::new(plot.right(), plot.bottom()));
    for v in [0, max / 2, max] {
        let y = y_of(v as f32);
        painter.text(Pos2::new(plot.left() - 8.0, y), Align2::RIGHT_CENTER, v.to_string(), mono(11.0), TEXT);
        painter.line_segment([Pos2::new(plot.left() - 4.0, y), Pos2::new(plot.left(), y)], Stroke::new(1.0, AXIS));
    }

    // Bars, right-aligned so the current period is at the right edge.
    let used = slot * data.len() as f32;
    let x0 = plot.right() - used;
    let bar_w = (slot * 0.62).max(6.0);
    let mut hovered: Option<(Bar, String)> = None;
    let pointer = resp.hover_pos();
    for (i, b) in data.iter().enumerate() {
        let cx = x0 + slot * (i as f32 + 0.5);
        let mut y = plot.bottom();
        for (count, col) in [(b.overdue, OVERDUE), (b.open, OPEN), (b.done, DONE)] {
            if count == 0 {
                continue;
            }
            let h = plot.height() * count as f32 / max as f32;
            let r = Rect::from_min_max(Pos2::new(cx - bar_w / 2.0, y - h), Pos2::new(cx + bar_w / 2.0, y));
            painter.rect_filled(r, 0.0, col);
            y -= h;
        }
        let start = b.start.unwrap();
        let prev = if i > 0 { data[i - 1].start } else { None };
        let (top, bottom) = labels(start, prev, p);
        painter.text(Pos2::new(cx, plot.bottom() + 13.0), Align2::CENTER_CENTER, &top, mono(11.0), TEXT);
        if let Some(bl) = bottom {
            painter.text(Pos2::new(cx - slot * 0.5 + 2.0, plot.bottom() + 28.0), Align2::LEFT_CENTER, bl, mono(11.0), TEXT);
        }
        if let Some(pp) = pointer {
            if (pp.x - cx).abs() <= slot / 2.0 && pp.y >= plot.top() && pp.y <= plot.bottom() + 36.0 {
                let name = match p {
                    Period::Day => start.format("%d.%m.%Y").to_string(),
                    Period::Week => tf!("KW {} / {}", "Week {} / {}", start.iso_week().week(), start.iso_week().year()),
                    Period::Month => format!("{} {}", month_names()[start.month0() as usize], start.year()),
                    Period::Year => start.year().to_string(),
                };
                hovered = Some((*b, name));
                painter.rect_stroke(
                    Rect::from_min_max(Pos2::new(cx - slot / 2.0, plot.top()), Pos2::new(cx + slot / 2.0, plot.bottom())),
                    2.0,
                    Stroke::new(1.0, Color32::from_white_alpha(40)),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }

    // Legend.
    let lx = plot.right() + 18.0;
    let ly = plot.center().y - 24.0;
    for (k, (col, label)) in [
        (DONE, i18n::t("Erledigt", "Done")),
        (OPEN, i18n::t("Offen", "Open")),
        (OVERDUE, i18n::t("Überfällig", "Overdue")),
    ]
    .into_iter()
    .enumerate()
    {
        let y = ly + k as f32 * 18.0;
        painter.rect_filled(Rect::from_min_size(Pos2::new(lx, y - 6.0), Vec2::splat(12.0)), 0.0, col);
        painter.text(Pos2::new(lx + 18.0, y), Align2::LEFT_CENTER, label, mono(12.0), TEXT);
    }

    if tasks.is_empty() {
        painter.text(
            plot.center(),
            Align2::CENTER_CENTER,
            i18n::t("Noch keine Aufgaben", "No tasks yet"),
            FontId::proportional(16.0),
            TEXT,
        );
    }

    if let Some((b, name)) = hovered {
        resp.on_hover_ui_at_pointer(|ui| {
            ui.label(egui::RichText::new(name).strong());
            ui.label(tf!("Erledigt: {}", "Done: {}", b.done));
            ui.label(tf!("Offen: {}", "Open: {}", b.open));
            ui.label(tf!("Überfällig: {}", "Overdue: {}", b.overdue));
        });
    }
}
