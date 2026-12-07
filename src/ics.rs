//! Reads an appointment from calendar data (.ics, as Outlook hands over a dragged
//! appointment): title, start and end, place, organiser, attendees and notes.
//! A dragged series only carries the first date, so every occurrence counts as one
//! single appointment on the day named in the drop (or the day it was dropped).

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};

use crate::model::EventCopy;

/// Lines with their continuation lines joined (RFC 5545 folding).
fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.replace("\r\n", "\n").split('\n') {
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            out.last_mut().unwrap().push_str(&line[1..]);
        } else {
            out.push(line.to_string());
        }
    }
    out
}

/// "NAME;PARAM=x:value" → (NAME, params, value).
fn split_prop(line: &str) -> Option<(String, String, String)> {
    // The value starts after the first ':' that isn't inside quotes.
    let mut quoted = false;
    let mut idx = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                idx = Some(i);
                break;
            }
            _ => {}
        }
    }
    let i = idx?;
    let (head, value) = (&line[..i], &line[i + 1..]);
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    Some((name.to_ascii_uppercase(), params.to_string(), value.to_string()))
}

fn param(params: &str, name: &str) -> Option<String> {
    let mut quoted = false;
    let mut start = 0;
    let mut parts = Vec::new();
    for (i, c) in params.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                parts.push(&params[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&params[start..]);
    parts.iter().find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().trim_matches('"').to_string())
    })
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A date or date-time value as unix seconds; the flag says "whole day".
fn parse_time(params: &str, value: &str) -> Option<(i64, bool)> {
    let v = value.trim();
    let date_only = param(params, "VALUE").map(|x| x.eq_ignore_ascii_case("DATE")).unwrap_or(false) || (v.len() == 8 && !v.contains('T'));
    if date_only {
        let d = NaiveDate::parse_from_str(&v[..8.min(v.len())], "%Y%m%d").ok()?;
        let ts = Local.from_local_datetime(&d.and_time(NaiveTime::MIN)).earliest()?.timestamp();
        return Some((ts, true));
    }
    let utc = v.ends_with('Z') || param(params, "TZID").map(|z| z.to_ascii_lowercase().contains("utc")).unwrap_or(false);
    let naive = NaiveDateTime::parse_from_str(v.trim_end_matches('Z'), "%Y%m%dT%H%M%S").ok()?;
    let ts = if utc {
        Utc.from_utc_datetime(&naive).timestamp()
    } else {
        // Other time zones are taken as local time (the usual case for one's own calendar).
        Local.from_local_datetime(&naive).earliest()?.timestamp()
    };
    Some((ts, false))
}

/// A person from ATTENDEE/ORGANIZER: the name, otherwise the address.
fn person(params: &str, value: &str) -> String {
    match param(params, "CN") {
        Some(cn) if !cn.trim().is_empty() => cn.trim().to_string(),
        _ => value.trim().trim_start_matches("mailto:").trim_start_matches("MAILTO:").to_string(),
    }
}

#[derive(Default)]
struct RawEvent {
    summary: String,
    start: Option<(i64, bool)>,
    end: Option<(i64, bool)>,
    location: String,
    description: String,
    organizer: String,
    attendees: Vec<String>,
    rrule: Option<String>,
    recurrence: bool,
}

fn read_events(text: &str) -> Vec<RawEvent> {
    // Calendar data inside a mail is often quoted-printable.
    let text = if text.contains("=0D=0A") || text.contains("=3D") || text.contains("=\r\n") {
        String::from_utf8_lossy(&crate::mail::qp_decode(text.as_bytes())).into_owned()
    } else {
        text.to_string()
    };
    let mut events = Vec::new();
    let mut cur: Option<RawEvent> = None;
    let mut nested = 0;
    for line in unfold(&text) {
        let Some((name, params, value)) = split_prop(&line) else { continue };
        match (name.as_str(), value.trim()) {
            ("BEGIN", "VEVENT") => {
                cur = Some(RawEvent::default());
                nested = 0;
            }
            ("END", "VEVENT") => {
                if let Some(e) = cur.take() {
                    events.push(e);
                }
            }
            ("BEGIN", _) if cur.is_some() => nested += 1,
            ("END", _) if cur.is_some() => nested -= 1,
            _ => {
                let Some(e) = cur.as_mut() else { continue };
                if nested > 0 {
                    continue; // VALARM and the like
                }
                match name.as_str() {
                    "SUMMARY" => e.summary = unescape(&value),
                    "DTSTART" => e.start = parse_time(&params, &value),
                    "DTEND" => e.end = parse_time(&params, &value),
                    "LOCATION" => e.location = unescape(&value),
                    "DESCRIPTION" => e.description = unescape(&value),
                    "ORGANIZER" => e.organizer = person(&params, &value),
                    "ATTENDEE" => e.attendees.push(person(&params, &value)),
                    "RRULE" => e.rrule = Some(value.clone()),
                    "RECURRENCE-ID" => e.recurrence = true,
                    _ => {}
                }
            }
        }
    }
    events
}

/// "FREQ=WEEKLY;BYDAY=MO,TU" → "wöchentlich (Mo, Di)".
fn rule_text(rule: &str) -> String {
    let get = |k: &str| rule.split(';').find_map(|p| p.split_once('=').filter(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, b)| b.to_string()));
    let freq = match get("FREQ").unwrap_or_default().to_ascii_uppercase().as_str() {
        "DAILY" => crate::i18n::t("täglich", "daily"),
        "WEEKLY" => crate::i18n::t("wöchentlich", "weekly"),
        "MONTHLY" => crate::i18n::t("monatlich", "monthly"),
        "YEARLY" => crate::i18n::t("jährlich", "yearly"),
        _ => crate::i18n::t("wiederkehrend", "repeating"),
    }
    .to_string();
    let days = get("BYDAY").map(|d| {
        d.split(',')
            .map(|x| {
                let code = x.trim_start_matches(|c: char| c == '-' || c.is_ascii_digit());
                let i = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|c| c.eq_ignore_ascii_case(code));
                i.map(|i| crate::model::weekdays_short()[i].to_string()).unwrap_or_else(|| code.to_string())
            })
            .collect::<Vec<_>>()
            .join(", ")
    });
    match days {
        Some(d) if !d.is_empty() => format!("{freq} ({d})"),
        _ => freq,
    }
}

/// A date named in the text that came with the drop (dd.mm.yyyy, yyyy-mm-dd,
/// "December 3, 2026", "3. Dezember 2026").
pub fn find_date(text: &str) -> Option<NaiveDate> {
    const DE: [&str; 12] = ["januar", "februar", "märz", "april", "mai", "juni", "juli", "august", "september", "oktober", "november", "dezember"];
    const EN: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    for w in &words {
        let w = w.trim_matches(|c: char| !c.is_ascii_digit());
        if let Ok(d) = NaiveDate::parse_from_str(w, "%d.%m.%Y") {
            return Some(d);
        }
        if let Ok(d) = NaiveDate::parse_from_str(w, "%Y-%m-%d") {
            return Some(d);
        }
    }
    let month_of = |w: &str| {
        let w = w.trim_matches('.');
        DE.iter().position(|m| *m == w || (w.len() >= 3 && m.starts_with(w))).or_else(|| EN.iter().position(|m| *m == w || (w.len() >= 3 && m.starts_with(w))))
    };
    let num = |w: &str| w.trim_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok();
    for i in 0..words.len() {
        let Some(m) = month_of(words[i]) else { continue };
        // "December 3 2026" or "3. Dezember 2026"
        let (day, year) = match (words.get(i + 1).and_then(|w| num(w)), words.get(i + 2).and_then(|w| num(w))) {
            (Some(d), Some(y)) if d <= 31 && y > 1900 => (Some(d), Some(y)),
            _ => (
                i.checked_sub(1).and_then(|j| words.get(j)).and_then(|w| num(w)).filter(|d| *d <= 31),
                words.get(i + 1).and_then(|w| num(w)).filter(|y| *y > 1900),
            ),
        };
        if let (Some(d), Some(y)) = (day, year) {
            if let Some(date) = NaiveDate::from_ymd_opt(y as i32, m as u32 + 1, d) {
                return Some(date);
            }
        }
    }
    None
}

fn local_date(ts: i64) -> NaiveDate {
    Local.timestamp_opt(ts, 0).single().map(|d| d.date_naive()).unwrap_or_default()
}

/// Same time of day on another date.
fn move_to(ts: i64, date: NaiveDate) -> i64 {
    let t = Local.timestamp_opt(ts, 0).single().map(|d| d.time()).unwrap_or(NaiveTime::MIN);
    Local.from_local_datetime(&date.and_time(t)).earliest().map(|d| d.timestamp()).unwrap_or(ts)
}

/// The appointment in `text`. `hint` is the text that came with the drop (it may name the
/// date of the dragged occurrence); `today` is used for a series when it doesn't.
pub fn parse(text: &str, hint: Option<&str>, today: NaiveDate) -> Option<EventCopy> {
    let events = read_events(text);
    let master = events.iter().find(|e| !e.recurrence && e.start.is_some()).or_else(|| events.iter().find(|e| e.start.is_some()))?;
    let (mut start, all_day) = master.start?;
    let mut end = master.end.map(|e| e.0);
    let series = master.rrule.as_deref().map(rule_text);
    if series.is_some() {
        let day = hint.and_then(find_date).unwrap_or(today);
        // A changed single occurrence on that day wins; otherwise the series' time on that day.
        if let Some(occ) = events.iter().find(|e| e.recurrence && e.start.map(|s| local_date(s.0) == day).unwrap_or(false)) {
            start = occ.start.unwrap().0;
            end = occ.end.map(|e| e.0);
        } else {
            let len = end.map(|e| e - start);
            start = move_to(start, day);
            end = len.map(|l| start + l);
        }
    }
    let mut attendees: Vec<String> = Vec::new();
    for a in &master.attendees {
        if !attendees.contains(a) && *a != master.organizer {
            attendees.push(a.clone());
        }
    }
    Some(EventCopy {
        title: master.summary.trim().to_string(),
        start,
        end,
        all_day,
        location: master.location.trim().to_string(),
        organizer: master.organizer.clone(),
        attendees,
        description: master.description.trim().to_string(),
        series,
    })
}

fn escape_text(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace("\r\n", "\\n").replace('\n', "\\n")
}

/// Lines longer than 73 characters continue on the next line, starting with a space.
fn fold(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= 73 {
        return line.to_string();
    }
    chars.chunks(72).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("\r\n ")
}

fn utc_stamp(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0).single().map(|d| d.format("%Y%m%dT%H%M%SZ").to_string()).unwrap_or_default()
}

/// An appointment as calendar data (.ics): start time and length in minutes.
pub fn make_event(uid: &str, title: &str, description: &str, start: i64, minutes: i64) -> String {
    let now = chrono::Utc::now().timestamp();
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//Circle-ToDo//DE".to_string(),
        "METHOD:PUBLISH".to_string(),
        "BEGIN:VEVENT".to_string(),
        format!("UID:{uid}"),
        format!("DTSTAMP:{}", utc_stamp(now)),
        format!("DTSTART:{}", utc_stamp(start)),
        format!("DTEND:{}", utc_stamp(start + minutes * 60)),
        format!("SUMMARY:{}", escape_text(title)),
    ];
    if !description.trim().is_empty() {
        lines.push(format!("DESCRIPTION:{}", escape_text(description.trim())));
    }
    lines.push("END:VEVENT".into());
    lines.push("END:VCALENDAR".into());
    lines.iter().map(|l| fold(l)).collect::<Vec<_>>().join("\r\n") + "\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_event_reads_back() {
        let start = Utc.with_ymd_and_hms(2026, 12, 7, 9, 15, 0).unwrap().timestamp();
        let desc = "Zeile 1, mit Komma; und Semikolon\nZeile 2 ".repeat(3);
        let text = make_event("circle-todo-1@local", "Angebot, schicken", &desc, start, 15);
        assert!(text.lines().all(|l| l.trim_end_matches('\r').chars().count() <= 75));
        let e = parse(&text, None, NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()).unwrap();
        assert_eq!(e.title, "Angebot, schicken");
        assert_eq!(e.start, start);
        assert_eq!(e.end.unwrap() - e.start, 15 * 60);
        assert_eq!(e.description, desc.trim());
    }

    const SAMPLE: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nRRULE:FREQ=WEEKLY;UNTIL=20271021T120500Z;INTERVAL=1;BYDAY=MO,TU,WE,TH;WKST=SU\r\nSUMMARY:Projekt\r\n  Weekly\r\nDTSTART:20261118T130500Z\r\nDTEND:20261118T135500Z\r\nLOCATION:Raum 1\\, Haus B\r\nORGANIZER;CN=\"Muster, Erika\":mailto:erika@example.com\r\nATTENDEE;ROLE=REQ-PARTICIPANT;CN=Max Beispiel:mailto:max@example.com\r\nATTENDEE:mailto:anna@example.com\r\nDESCRIPTION:Zeile 1\\nZeile 2\r\nBEGIN:VALARM\r\nDESCRIPTION:Reminder\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nRECURRENCE-ID:20261203T130500Z\r\nSUMMARY:Projekt Weekly\r\nDTSTART:20261203T140000Z\r\nDTEND:20261203T143000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn series_on_the_named_day() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let e = parse(SAMPLE, None, today).unwrap();
        assert_eq!(e.title, "Projekt Weekly");
        assert_eq!(e.location, "Raum 1, Haus B");
        assert_eq!(e.organizer, "Muster, Erika");
        assert_eq!(e.attendees, vec!["Max Beispiel".to_string(), "anna@example.com".to_string()]);
        assert_eq!(e.description, "Zeile 1\nZeile 2");
        assert!(e.series.is_some());
        // Moved to "today", 50 minutes long.
        assert_eq!(local_date(e.start), today);
        assert_eq!(e.end.unwrap() - e.start, 50 * 60);
        // The changed occurrence on 3 December, named in the drop text.
        let e = parse(SAMPLE, Some("Projekt Weekly\nThursday, December 3, 2026 14:00"), today).unwrap();
        assert_eq!(e.start, Utc.with_ymd_and_hms(2026, 12, 3, 14, 0, 0).unwrap().timestamp());
        assert_eq!(e.end.unwrap() - e.start, 30 * 60);
    }

    #[test]
    fn dates_in_text() {
        assert_eq!(find_date("am 03.12.2026 um 9"), NaiveDate::from_ymd_opt(2026, 12, 3));
        assert_eq!(find_date("Donnerstag, 3. Dezember 2026"), NaiveDate::from_ymd_opt(2026, 12, 3));
        assert_eq!(find_date("Thu, Dec 3, 2026"), NaiveDate::from_ymd_opt(2026, 12, 3));
        assert_eq!(find_date("nothing here"), None);
    }
}
