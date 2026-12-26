//! Time tracking: while a task is the main task of today (pinned in the daily
//! slot, or linked to it from another ring) its time is counted in 5-minute
//! steps. The Tracking view shows the totals per day, week and month.

use chrono::{Datelike, NaiveDate};
use egui::{Color32, RichText};

use super::{dot, App, BG, LABEL};
use crate::db::TrackRow;
use crate::i18n;
use crate::model::{mark_key, month_names, urgency_color, weekdays_short, Scope};
use crate::tf;

/// Seconds that make one counted step.
const STEP_SECS: f64 = 300.0;

pub fn day_key(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn monday_of(d: NaiveDate) -> NaiveDate {
    d - chrono::Duration::days(d.weekday().num_days_from_monday() as i64)
}

fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap()
}

fn add_months(d: NaiveDate, n: i32) -> NaiveDate {
    let m0 = d.year() * 12 + d.month0() as i32 + n;
    NaiveDate::from_ymd_opt(m0.div_euclid(12), m0.rem_euclid(12) as u32 + 1, 1).unwrap()
}

fn last_of_month(d: NaiveDate) -> NaiveDate {
    add_months(d, 1) - chrono::Duration::days(1)
}

/// "1,5 h" / "1.5 h" (one decimal) and "90 min".
fn fmt_hours(min: i64) -> String {
    let s = format!("{:.1} h", min as f64 / 60.0);
    if i18n::en() {
        s
    } else {
        s.replace('.', ",")
    }
}

impl App {
    /// The task counted right now: today's main task (pinned daily task or a task linked to the daily slot).
    pub(super) fn today_main_task(&self) -> Option<i64> {
        self.tasks
            .iter()
            .find(|t| !t.done && ((t.pinned && t.scope == Scope::Daily) || t.link == Some(Scope::Daily)))
            .map(|t| t.id)
    }

    /// Count time for today's main task. `now_s` is the app's running time
    /// (it does not advance while the computer sleeps).
    pub(super) fn tick_tracking(&mut self, now_s: f64) {
        let dt = self.track_last.map(|t| now_s - t).unwrap_or(0.0).clamp(0.0, 12.0 * 3600.0);
        self.track_last = Some(now_s);
        let Some(id) = self.today_main_task() else { return };
        let acc = self.track_residual.entry(id).or_insert(0.0);
        *acc += dt;
        if *acc < STEP_SECS {
            return;
        }
        let steps = (*acc / STEP_SECS).floor();
        *acc -= steps * STEP_SECS;
        let minutes = steps as i64 * 5;
        let day = day_key(crate::model::now().date_naive());
        self.db.add_track(id, &day, minutes);
        match self.track.iter_mut().find(|r| r.task_id == id && r.day == day) {
            Some(r) => r.minutes += minutes,
            None => self.track.push(TrackRow { task_id: id, day, minutes }),
        }
    }

    /// Minutes per task between `from` and `to` (both inclusive), largest first.
    fn track_sum(&self, from: NaiveDate, to: NaiveDate) -> Vec<(i64, i64)> {
        let (a, b) = (day_key(from), day_key(to));
        let mut sums: Vec<(i64, i64)> = Vec::new();
        // Only the shown level: time of tasks in other levels isn't listed here.
        for r in self
            .track
            .iter()
            .filter(|r| r.day >= a && r.day <= b)
            .filter(|r| !self.others.iter().any(|t| t.id == r.task_id))
        {
            match sums.iter_mut().find(|(id, _)| *id == r.task_id) {
                Some((_, m)) => *m += r.minutes,
                None => sums.push((r.task_id, r.minutes)),
            }
        }
        sums.sort_by(|x, y| y.1.cmp(&x.1));
        sums
    }

    fn track_rows(&self, ui: &mut egui::Ui, rows: &[(i64, i64)], id_salt: &str) {
        if rows.is_empty() {
            ui.label(RichText::new(i18n::t("Keine Haupttask-Zeit erfasst.", "No main-task time recorded.")).weak());
            return;
        }
        let total: i64 = rows.iter().map(|r| r.1).sum();
        egui::Grid::new(id_salt).num_columns(4).spacing([12.0, 6.0]).min_col_width(10.0).show(ui, |ui| {
            for (id, min) in rows {
                let task = self.tasks.iter().find(|t| t.id == *id);
                ui.horizontal(|ui| {
                    dot(ui, task.map(|t| urgency_color(t.urgency)).unwrap_or(Color32::GRAY));
                    if let Some([r, g, b]) = task.and_then(|t| t.mark) {
                        dot(ui, Color32::from_rgb(r, g, b));
                    }
                });
                let title = match task {
                    Some(t) => {
                        let mut s = Self::short_title(t);
                        if t.done {
                            s.push_str(i18n::t("  ✔", "  ✔"));
                        }
                        s
                    }
                    None => i18n::t("(gelöschte Aufgabe)", "(deleted task)").to_string(),
                };
                ui.allocate_ui_with_layout(egui::vec2(420.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(420.0);
                    ui.add(egui::Label::new(RichText::new(title).size(14.0)).truncate());
                });
                ui.label(RichText::new(fmt_hours(*min)).strong().monospace());
                ui.label(RichText::new(format!("{min} min")).weak().monospace());
                ui.end_row();
            }
            ui.label("");
            ui.label(RichText::new(i18n::t("Summe", "Total")).strong());
            ui.label(RichText::new(fmt_hours(total)).strong().monospace().color(Color32::from_rgb(255, 200, 140)));
            ui.label(RichText::new(format!("{total} min")).weak().monospace());
            ui.end_row();

            // ---- Sums per tag (the coloured small circle with its legend name) ----
            let tags = self.tag_sums(rows);
            if !tags.is_empty() {
                ui.label("");
                ui.label(RichText::new(i18n::t("Nach Tag", "By tag")).color(LABEL).small());
                ui.label("");
                ui.label("");
                ui.end_row();
                for (mark, min) in &tags {
                    ui.horizontal(|ui| {
                        // Empty space where tasks show their urgency colour, so the tag dot lines up.
                        ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                        if let Some([r, g, b]) = mark {
                            dot(ui, Color32::from_rgb(*r, *g, *b));
                        }
                    });
                    let name = match mark {
                        Some(m) => {
                            let text = self.settings.mark_labels.get(&mark_key(*m)).cloned().unwrap_or_default();
                            if text.is_empty() {
                                RichText::new(i18n::t("Tag (ohne Namen)", "Tag (no name)")).italics()
                            } else {
                                RichText::new(tf!("Tag „{}“", "Tag “{}”", text)).strong()
                            }
                        }
                        None => RichText::new(i18n::t("ohne Tag", "no tag")).weak().italics(),
                    };
                    ui.label(name.size(14.0));
                    ui.label(RichText::new(fmt_hours(*min)).strong().monospace());
                    ui.label(RichText::new(format!("{min} min")).weak().monospace());
                    ui.end_row();
                }
            }
        });
    }

    /// Minutes per tag for the given task rows, largest first; `None` collects untagged
    /// tasks and is listed last. Empty when no counted task has a tag.
    fn tag_sums(&self, rows: &[(i64, i64)]) -> Vec<(Option<[u8; 3]>, i64)> {
        let mut sums: Vec<(Option<[u8; 3]>, i64)> = Vec::new();
        for (id, min) in rows {
            let mark = self.tasks.iter().find(|t| t.id == *id).and_then(|t| t.mark);
            match sums.iter_mut().find(|(m, _)| *m == mark) {
                Some((_, s)) => *s += min,
                None => sums.push((mark, *min)),
            }
        }
        if sums.iter().all(|(m, _)| m.is_none()) {
            return Vec::new();
        }
        sums.sort_by(|x, y| x.0.is_none().cmp(&y.0.is_none()).then(y.1.cmp(&x.1)));
        sums
    }

    fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
        egui::Frame::new()
            .fill(Color32::from_rgb(28, 34, 50))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(title).color(LABEL).strong());
                ui.add_space(4.0);
                add(ui);
            });
        ui.add_space(10.0);
    }

    pub(super) fn tracking_view(&mut self, ui: &mut egui::Ui) {
        let today = crate::model::now().date_naive();
        let sel = self.track_sel.unwrap_or(today).min(today);
        let mut new_sel = sel;

        let width = ui.available_width().min(780.0);
        let pad = ((ui.available_width() - width) * 0.5).max(0.0);
        ui.add_space(14.0);
        let column = egui::Rect::from_min_size(
            egui::Pos2::new(ui.max_rect().left() + pad, ui.cursor().top()),
            egui::vec2(width, ui.available_height()),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
            ui.set_width(width);
            ui.label(RichText::new(i18n::t("Zeiterfassung", "Time tracking")).size(18.0).strong());
            let running = self.today_main_task().and_then(|id| self.tasks.iter().find(|t| t.id == id));
            let info = match running {
                Some(t) => tf!(
                    "Läuft: „{}“ ist Haupttask von Heute – zählt in 5-Minuten-Schritten.",
                    "Running: “{}” is today's main task – counted in 5-minute steps.",
                    Self::short_title(t)
                ),
                None => i18n::t(
                    "Keine Haupttask für Heute – es wird keine Zeit gezählt. Zieh eine Aufgabe in den Haupttask-Kreis des Tageskreises.",
                    "No main task for today – no time is counted. Drag a task into the main-task circle of the daily ring.",
                )
                .to_string(),
            };
            ui.label(RichText::new(info).small().color(if running.is_some() {
                Color32::from_rgb(120, 200, 140)
            } else {
                Color32::from_rgb(170, 176, 196)
            }));
            ui.add_space(10.0);

            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // ---- Day: Monday .. Sunday of the selected week ----
                let monday = monday_of(sel);
                let day_title = format!(
                    "{} {}",
                    weekdays_short()[sel.weekday().num_days_from_monday() as usize],
                    sel.format("%d.%m.%Y")
                );
                Self::section(ui, &tf!("Tag · {}", "Day · {}", day_title), |ui| {
                    ui.horizontal(|ui| {
                        for k in 0..7 {
                            let d = monday + chrono::Duration::days(k);
                            let mins: i64 = self.track_sum(d, d).iter().map(|r| r.1).sum();
                            let mut text = RichText::new(format!(
                                "{} {}\n{}",
                                weekdays_short()[k as usize],
                                d.format("%d.%m."),
                                if mins > 0 { fmt_hours(mins) } else { "–".into() }
                            ));
                            if d == today {
                                text = text.strong().color(Color32::from_rgb(255, 200, 140));
                            }
                            let b = egui::Button::new(text).selected(d == sel).min_size(egui::vec2(96.0, 38.0));
                            if ui.add_enabled(d <= today, b).clicked() {
                                new_sel = d;
                            }
                        }
                    });
                    ui.add_space(6.0);
                    let rows = self.track_sum(sel, sel);
                    self.track_rows(ui, &rows, "track_day");
                });

                // ---- Week ----
                let iso = sel.iso_week();
                Self::section(ui, i18n::t("Woche", "Week"), |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("‹").on_hover_text(i18n::t("Woche davor", "Previous week")).clicked() {
                            new_sel = sel - chrono::Duration::days(7);
                        }
                        let label = tf!("KW {} / {}", "Week {} / {}", iso.week(), iso.year());
                        ui.label(RichText::new(label).strong().size(15.0));
                        let next = sel + chrono::Duration::days(7);
                        let can_next = monday_of(next) <= today;
                        if ui.add_enabled(can_next, egui::Button::new("›")).on_hover_text(i18n::t("Woche danach", "Next week")).clicked() {
                            new_sel = next.min(today);
                        }
                        if monday_of(sel) != monday_of(today) && ui.button(i18n::t("aktuelle Woche", "this week")).clicked() {
                            new_sel = today;
                        }
                    });
                    ui.add_space(6.0);
                    let rows = self.track_sum(monday, monday + chrono::Duration::days(6));
                    self.track_rows(ui, &rows, "track_week");
                });

                // ---- Month: this month and the three before as buttons, arrows step ----
                let month = first_of_month(sel);
                let this_month = first_of_month(today);
                let pick_month = |m: NaiveDate| -> NaiveDate { if m == this_month { today } else { last_of_month(m) } };
                Self::section(
                    ui,
                    &tf!(
                        "Monat · {} {}",
                        "Month · {} {}",
                        month_names()[month.month0() as usize],
                        month.year()
                    ),
                    |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("‹").on_hover_text(i18n::t("Monat davor", "Previous month")).clicked() {
                                new_sel = pick_month(add_months(month, -1));
                            }
                            for k in (0..4).rev() {
                                let m = add_months(this_month, -k);
                                let name: String = month_names()[m.month0() as usize].chars().take(3).collect();
                                let label = if m.year() != today.year() { format!("{name} {}", m.year()) } else { name };
                                if ui.selectable_label(m == month, label).clicked() {
                                    new_sel = pick_month(m);
                                }
                            }
                            if month < add_months(this_month, -3) {
                                ui.label(
                                    RichText::new(format!("{} {}", month_names()[month.month0() as usize], month.year()))
                                        .strong()
                                        .color(Color32::from_rgb(255, 200, 140)),
                                );
                            }
                            let can_next = month < this_month;
                            if ui.add_enabled(can_next, egui::Button::new("›")).on_hover_text(i18n::t("Monat danach", "Next month")).clicked() {
                                new_sel = pick_month(add_months(month, 1));
                            }
                        });
                        ui.add_space(6.0);
                        let rows = self.track_sum(month, last_of_month(month));
                        self.track_rows(ui, &rows, "track_month");
                    },
                );
            });
        });
        let _ = BG;
        self.track_sel = Some(new_sel.min(today));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_steps() {
        let d = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        assert_eq!(add_months(d, -1), NaiveDate::from_ymd_opt(2025, 12, 1).unwrap());
        assert_eq!(last_of_month(NaiveDate::from_ymd_opt(2026, 2, 3).unwrap()), NaiveDate::from_ymd_opt(2026, 2, 28).unwrap());
        assert_eq!(monday_of(NaiveDate::from_ymd_opt(2026, 11, 29).unwrap()), NaiveDate::from_ymd_opt(2026, 11, 23).unwrap());
    }
}
