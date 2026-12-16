//! Plain-English times in a reminder: "call the bank at 3pm", "VAT return by friday",
//! "water the ferns every monday", "chase quote in 2 hours".
//!
//! Only the end of the text is read, so a time in the middle of a title ("move the
//! 3pm meeting") is left alone. What was understood is taken off the title.

use crate::core::{local, to_ms, Prefs};
use chrono::{Datelike, Duration, NaiveDate, Weekday};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub title: String,
    /// When it should appear (it is snoozed until then).
    pub at: Option<i64>,
    /// When it is due ("by friday"): it shows now and turns red then.
    pub due: Option<i64>,
    /// "daily", "weekdays", "weekly" or "monthly".
    pub repeat: Option<&'static str>,
    /// In the Days layout, a day with no time ("thursday") files the note under that day
    /// ("2026-12-17") instead of hiding it until then.
    pub day: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Day {
    Offset(i64),
    Weekday(Weekday),
}

#[derive(Default)]
struct Spec {
    day: Option<Day>,
    time: Option<(u32, u32)>,
    rel_ms: Option<i64>,
    by: bool,
    repeat: Option<&'static str>,
}

fn weekday(w: &str) -> Option<(Weekday, bool)> {
    // (day, is the full name)
    let full = [
        ("monday", Weekday::Mon),
        ("tuesday", Weekday::Tue),
        ("wednesday", Weekday::Wed),
        ("thursday", Weekday::Thu),
        ("friday", Weekday::Fri),
        ("saturday", Weekday::Sat),
        ("sunday", Weekday::Sun),
    ];
    if let Some((_, d)) = full.iter().find(|(n, _)| *n == w) {
        return Some((*d, true));
    }
    let short = [
        ("mon", Weekday::Mon),
        ("tue", Weekday::Tue),
        ("tues", Weekday::Tue),
        ("wed", Weekday::Wed),
        ("thu", Weekday::Thu),
        ("thur", Weekday::Thu),
        ("thurs", Weekday::Thu),
        ("fri", Weekday::Fri),
        ("sat", Weekday::Sat),
        ("sun", Weekday::Sun),
    ];
    short.iter().find(|(n, _)| *n == w).map(|(_, d)| (*d, false))
}

fn is_day_word(w: &str) -> bool {
    matches!(w, "today" | "tomorrow" | "tmrw" | "tmr") || weekday(w).is_some_and(|(_, full)| full)
}

/// "3", "3:30", "3.30", "15:30" → (h, m)
fn clock(s: &str) -> Option<(u32, u32)> {
    let (h, m) = match s.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h, m),
        Some(_) => return None,
        None => (s, "0"),
    };
    if h.is_empty() || h.len() > 2 || !h.bytes().all(|b| b.is_ascii_digit()) || !m.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

fn twelve_hour(num: &str, pm: bool) -> Option<(u32, u32)> {
    let (h, m) = clock(num)?;
    if !(1..=12).contains(&h) {
        return None;
    }
    Some((h % 12 + if pm { 12 } else { 0 }, m))
}

struct Words<'a> {
    w: &'a [String],
}

impl Words<'_> {
    fn at(&self, i: isize) -> &str {
        if i < 0 {
            ""
        } else {
            self.w.get(i as usize).map_or("", String::as_str)
        }
    }

    /// "in 2 hours", "in an hour", "in 30 mins", "in 2h"
    fn rel(&self, end: usize) -> Option<(usize, i64)> {
        let unit = |u: &str| -> Option<i64> {
            Some(match u {
                "min" | "mins" | "minute" | "minutes" | "m" => 60_000,
                "h" | "hr" | "hrs" | "hour" | "hours" => 3_600_000,
                "day" | "days" | "d" => 86_400_000,
                "week" | "weeks" | "w" => 7 * 86_400_000,
                _ => return None,
            })
        };
        let e = end as isize;
        // in N unit / in a(n) unit
        if end >= 3 && self.at(e - 3) == "in" {
            let n = match self.at(e - 2) {
                "a" | "an" => Some(1),
                x => x.parse::<i64>().ok().filter(|n| (1..=999).contains(n)),
            };
            if let (Some(n), Some(u)) = (n, unit(self.at(e - 1))) {
                return Some((end - 3, n * u));
            }
        }
        // in 2h / in 30m
        if end >= 2 && self.at(e - 2) == "in" {
            let w = self.at(e - 1);
            let split = w.find(|c: char| !c.is_ascii_digit()).unwrap_or(w.len());
            if split > 0 {
                if let (Ok(n), Some(u)) = (w[..split].parse::<i64>(), unit(&w[split..])) {
                    if (1..=999).contains(&n) {
                        return Some((end - 2, n * u));
                    }
                }
            }
        }
        None
    }

    /// "3pm", "3:30 pm", "at 15:30", "at 9", "noon", "this afternoon", "friday morning"
    fn time(&self, end: usize, prefs: &Prefs) -> Option<(usize, (u32, u32), bool)> {
        let e = end as isize;
        let last = self.at(e - 1);
        let mut start = end - 1;
        let t = if matches!(last, "noon" | "midday") {
            Some((12, 0))
        } else if matches!(last, "morning" | "afternoon" | "evening" | "tonight") {
            let t = match last {
                "morning" => (prefs.start_hour().clamp(0, 23) as u32, 0),
                "afternoon" => (14, 0),
                _ => (18, 0),
            };
            let before = self.at(e - 2);
            if last == "tonight" {
                Some(t)
            } else if before == "this" {
                start -= 1;
                Some(t)
            } else if before == "the" && self.at(e - 3) == "in" {
                start -= 2;
                Some(t)
            } else if is_day_word(before) {
                Some(t)
            } else {
                None
            }
        } else if let Some(num) = last.strip_suffix("am").or_else(|| last.strip_suffix("pm")) {
            let pm = last.ends_with("pm");
            if num.is_empty() {
                // "3 pm"
                let t = twelve_hour(self.at(e - 2), pm);
                if t.is_some() {
                    start -= 1;
                }
                t
            } else {
                twelve_hour(num, pm)
            }
        } else if last.contains(':') {
            clock(last)
        } else if self.at(e - 2) == "at" {
            // a bare hour needs "at": "at 9"
            clock(last)
        } else {
            None
        }?;
        let mut by = false;
        if start > 0 && matches!(self.at(start as isize - 1), "at" | "by") {
            by = self.at(start as isize - 1) == "by";
            start -= 1;
        }
        Some((start, t, by))
    }

    /// "today", "tomorrow", "friday", "on fri", "by friday", "next week"
    fn day(&self, end: usize) -> Option<(usize, Day, bool)> {
        let e = end as isize;
        let last = self.at(e - 1);
        let prefix = |w: &str| matches!(w, "on" | "by" | "next" | "this" | "for");
        let (mut start, d) = match last {
            "today" => (end - 1, Day::Offset(0)),
            "tomorrow" | "tmrw" | "tmr" => (end - 1, Day::Offset(1)),
            "week" if self.at(e - 2) == "next" => (end - 2, Day::Offset(7)),
            _ => {
                let (d, full) = weekday(last)?;
                if !full && !prefix(self.at(e - 2)) {
                    return None;
                }
                (end - 1, Day::Weekday(d))
            }
        };
        let mut by = false;
        while start > 0 && prefix(self.at(start as isize - 1)) {
            by |= self.at(start as isize - 1) == "by";
            start -= 1;
        }
        Some((start, d, by))
    }

    /// "daily", "every weekday", "every monday", "weekly", "every month"
    fn repeat(&self, end: usize) -> Option<(usize, &'static str, Option<Day>)> {
        let e = end as isize;
        let last = self.at(e - 1);
        let single = match last {
            "daily" => Some("daily"),
            "weekly" => Some("weekly"),
            "monthly" => Some("monthly"),
            "weekdays" if self.at(e - 2) != "every" => Some("weekdays"),
            _ => None,
        };
        if let Some(r) = single {
            return Some((end - 1, r, None));
        }
        if end < 2 || self.at(e - 2) != "every" {
            return None;
        }
        let r = match last {
            "day" => ("daily", None),
            "weekday" | "weekdays" => ("weekdays", None),
            "week" => ("weekly", None),
            "month" => ("monthly", None),
            w => ("weekly", Some(Day::Weekday(weekday(w)?.0))),
        };
        Some((end - 2, r.0, r.1))
    }
}

fn norm(w: &str) -> String {
    w.trim_end_matches([',', '.', ';', '!', '?']).to_lowercase()
}

fn read(text: &str, prefs: &Prefs) -> (Vec<String>, usize, Spec) {
    let orig: Vec<String> = text.split_whitespace().map(String::from).collect();
    let lw: Vec<String> = orig.iter().map(|w| norm(w)).collect();
    let words = Words { w: &lw };
    let mut spec = Spec::default();
    let mut end = lw.len();
    while end > 0 {
        if spec.rel_ms.is_none() && spec.day.is_none() && spec.time.is_none() {
            if let Some((s, ms)) = words.rel(end) {
                spec.rel_ms = Some(ms);
                end = s;
                continue;
            }
        }
        if spec.repeat.is_none() {
            if let Some((s, r, d)) = words.repeat(end) {
                spec.repeat = Some(r);
                if d.is_some() && spec.day.is_none() {
                    spec.day = d;
                }
                end = s;
                continue;
            }
        }
        if spec.time.is_none() && spec.rel_ms.is_none() {
            if let Some((s, t, by)) = words.time(end, prefs) {
                spec.time = Some(t);
                spec.by |= by;
                end = s;
                continue;
            }
        }
        if spec.day.is_none() && spec.rel_ms.is_none() {
            if let Some((s, d, by)) = words.day(end) {
                spec.day = Some(d);
                spec.by |= by;
                end = s;
                continue;
            }
        }
        break;
    }
    (orig, end, spec)
}

fn resolve(spec: &Spec, prefs: &Prefs, now: i64) -> Option<i64> {
    if let Some(ms) = spec.rel_ms {
        return Some(now + ms);
    }
    if spec.day.is_none() && spec.time.is_none() {
        return None;
    }
    let today = local(now).date();
    let default_hour = if spec.by { prefs.end_hour() } else { prefs.start_hour() }.clamp(0, 23) as u32;
    let (h, m) = spec.time.unwrap_or((default_hour, 0));
    let on = |d: NaiveDate| to_ms(d.and_hms_opt(h, m, 0).unwrap_or_default());
    Some(match spec.day {
        None => {
            let t = on(today);
            if t <= now {
                on(today + Duration::days(1))
            } else {
                t
            }
        }
        Some(Day::Offset(k)) => on(today + Duration::days(k)),
        Some(Day::Weekday(w)) => {
            let mut ahead = (w.num_days_from_monday() as i64 - today.weekday().num_days_from_monday() as i64).rem_euclid(7);
            if ahead == 0 && on(today) <= now {
                ahead = 7;
            }
            on(today + Duration::days(ahead))
        }
    })
}

/// Read a new reminder's text. Without a time in it, the title comes back unchanged.
pub fn parse(text: &str, prefs: &Prefs, now: i64) -> Parsed {
    let (orig, end, spec) = read(text, prefs);
    let title = orig[..end].join(" ");
    let title = title.trim_end_matches([',', '-', ':', '–', ' ']).trim().to_string();
    if title.is_empty() || end == orig.len() {
        return Parsed { title: text.trim().to_string(), ..Parsed::default() };
    }
    if let (Some(d), None, None, false, None, "days") = (spec.day, spec.time, spec.rel_ms, spec.by, spec.repeat, prefs.layout()) {
        let day = Some(day_date(d, now).format("%Y-%m-%d").to_string());
        return Parsed { title, day, ..Parsed::default() };
    }
    let when = resolve(&spec, prefs, now);
    let (at, due) = if spec.by { (None, when) } else { (when, None) };
    Parsed { title, at, due, repeat: spec.repeat, day: None }
}

/// The date a day word names: a weekday is the next one (today's name means a week on).
fn day_date(d: Day, now: i64) -> NaiveDate {
    let today = local(now).date();
    match d {
        Day::Offset(k) => today + Duration::days(k),
        Day::Weekday(w) => {
            let ahead = (w.num_days_from_monday() as i64 - today.weekday().num_days_from_monday() as i64).rem_euclid(7);
            today + Duration::days(if ahead == 0 { 7 } else { ahead })
        }
    }
}

/// Read a day on its own: "today", "tomorrow", "thursday", "fri", "next week".
pub fn parse_day(text: &str, now: i64) -> Option<NaiveDate> {
    let lw: Vec<String> = text.split_whitespace().map(norm).collect();
    let w = match lw.as_slice() {
        [a] => a.as_str(),
        [p, a] if matches!(p.as_str(), "on" | "next" | "this") => {
            if p == "next" && a == "week" {
                return Some(local(now).date() + Duration::days(7));
            }
            a.as_str()
        }
        _ => return None,
    };
    match w {
        "today" => Some(day_date(Day::Offset(0), now)),
        "tomorrow" | "tmrw" | "tmr" => Some(day_date(Day::Offset(1), now)),
        _ => weekday(w).map(|(d, _)| day_date(Day::Weekday(d), now)),
    }
}

/// Read a time on its own ("friday 3pm", "monday morning", "in 2 hours").
pub fn parse_when(text: &str, prefs: &Prefs, now: i64) -> Option<i64> {
    let (_, end, spec) = read(text, prefs);
    if end != 0 {
        return None;
    }
    resolve(&spec, prefs, now)
}
