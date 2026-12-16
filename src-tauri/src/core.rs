//! Data model and every change (add, complete, snooze, move...), shared by the
//! app and the Claude (MCP) server. No window or Tauri code in here, so all of
//! it can be unit-tested.
//!
//! Reminders and settings are kept as the JSON objects read from disk, with
//! typed accessors on top. Fields this version doesn't know about are written
//! back untouched, so older and newer versions can share one `reminders.json`.

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::{env, fs, io};

pub const APP_DIR_NAME: &str = "Sticky Reminders";
/// yellow, green, orange, pink (urgent = red, Claude = blue)
pub const COLOURS: i64 = 4;
/// Colours that can be picked by hand: the four above, then blue.
pub const PALETTE: i64 = 5;
pub const REPEATS: [&str; 4] = ["daily", "weekdays", "weekly", "monthly"];
/// Completed reminders are cleared this long after they were ticked (unless `prefs.autoClear` is false).
pub const CLEAR_DONE_AFTER_MS: i64 = 7 * 86_400_000;

pub type Res<T> = Result<T, String>;

/* ---------- where things live ---------- */

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn home_dir() -> PathBuf {
    env_path(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(|| PathBuf::from("."))
}

/// `%APPDATA%\Sticky Reminders`, the same folder every earlier version used.
pub fn data_dir() -> PathBuf {
    if let Some(d) = env_path("STICKY_REMINDERS_DIR") {
        return d;
    }
    let base = env_path("APPDATA").unwrap_or_else(|| {
        if cfg!(windows) {
            home_dir().join("AppData").join("Roaming")
        } else if cfg!(target_os = "macos") {
            home_dir().join("Library").join("Application Support")
        } else {
            env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home_dir().join(".config"))
        }
    });
    base.join(APP_DIR_NAME)
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub dir: PathBuf,
    pub file: PathBuf,
    pub inbox: PathBuf,
}

pub fn paths(dir: PathBuf) -> Paths {
    Paths { file: dir.join("reminders.json"), inbox: dir.join("inbox"), dir }
}

pub fn new_id() -> String {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/* ---------- JSON helpers (JavaScript-style leniency for hand-edited files) ---------- */

pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn as_ms(v: Option<&Value>) -> Option<i64> {
    let n = v?.as_f64()?;
    (n.is_finite() && n != 0.0).then_some(n as i64)
}

fn as_int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Text of a value the way a title or id is expected: strings as they are, numbers printed.
pub fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// Shorten to `max` UTF-16 units (how the 1.x versions counted), never splitting a character.
fn clip(s: &str, max: usize) -> String {
    let mut used = 0;
    s.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= max
        })
        .collect()
}

/* ---------- a reminder ---------- */

#[derive(Clone, Debug, PartialEq)]
pub struct Task(pub Map<String, Value>);

impl Task {
    fn s(&self, k: &str) -> &str {
        self.0.get(k).and_then(Value::as_str).unwrap_or("")
    }
    pub fn id(&self) -> &str {
        self.s("id")
    }
    pub fn title(&self) -> &str {
        self.s("title")
    }
    pub fn note(&self) -> &str {
        self.s("note")
    }
    pub fn source(&self) -> &str {
        self.s("source")
    }
    pub fn urgent(&self) -> bool {
        truthy(self.0.get("urgent"))
    }
    pub fn done(&self) -> bool {
        truthy(self.0.get("done"))
    }
    pub fn snooze_until(&self) -> Option<i64> {
        as_ms(self.0.get("snoozeUntil"))
    }
    pub fn due(&self) -> Option<i64> {
        as_ms(self.0.get("due"))
    }
    /// "daily", "weekdays", "weekly" or "monthly".
    pub fn repeat(&self) -> Option<&str> {
        self.0.get("repeat").and_then(Value::as_str).filter(|r| REPEATS.contains(r))
    }
    /// The day it is filed under in the Days layout. None (or a day gone by) means today.
    pub fn day(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.s("day"), "%Y-%m-%d").ok()
    }
    /// Days from today to the day it shows under: 0 for today (no day, a past day, or overdue).
    pub fn days_ahead(&self, now: i64) -> i64 {
        if self.overdue(now) {
            return 0;
        }
        self.day().map_or(0, |d| (d - local(now).date()).num_days().max(0))
    }
    /// The id of its section in the Sections layout ("" = the first section).
    pub fn section(&self) -> &str {
        self.s("section")
    }
    pub fn overdue(&self, now: i64) -> bool {
        !self.done() && self.due().is_some_and(|d| d <= now)
    }
    /// Open and not snoozed: what shows in the main list.
    pub fn is_active(&self) -> bool {
        !self.done() && self.snooze_until().is_none()
    }
    pub fn set(&mut self, k: &str, v: Value) {
        self.0.insert(k.to_string(), v);
    }
    fn set_snooze(&mut self, until: Option<i64>) {
        self.set("snoozeUntil", until.map_or(Value::Null, Value::from));
    }

    /// Accept a task read from disk. Anything that isn't an object is dropped;
    /// odd-but-recoverable fields are tidied so the rest of the code can rely on them.
    fn from_disk(v: Value) -> Option<Task> {
        let Value::Object(mut m) = v else { return None };
        if !matches!(m.get("id"), Some(Value::String(s)) if !s.is_empty()) {
            let id = text(m.get("id"));
            m.insert("id".into(), Value::from(if id.is_empty() { new_id() } else { id }));
        }
        if !matches!(m.get("title"), Some(Value::String(_))) {
            let t = text(m.get("title"));
            m.insert("title".into(), Value::from(t));
        }
        for k in ["snoozeUntil", "due"] {
            if let Some(Value::String(s)) = m.get(k) {
                let ms = parse_iso(s.trim(), 8);
                m.insert(k.into(), ms.map_or(Value::Null, Value::from));
            }
        }
        Some(Task(m))
    }
}

/* ---------- settings ---------- */

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Interval {
    Minutes(i64),
    Daily,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs(pub Map<String, Value>);

impl Prefs {
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.0.get(k)
    }
    pub fn on(&self, k: &str) -> bool {
        truthy(self.0.get(k))
    }
    pub fn mode(&self) -> &str {
        self.0.get("mode").and_then(Value::as_str).unwrap_or("corner")
    }
    pub fn nudges(&self) -> bool {
        self.on("nudges")
    }
    pub fn weekends(&self) -> bool {
        self.on("weekends")
    }
    pub fn sound(&self) -> bool {
        self.on("sound")
    }
    pub fn on_top(&self) -> bool {
        self.on("onTop")
    }
    pub fn snap(&self) -> bool {
        self.on("snap")
    }
    /// On unless switched off: the corner window grows with the list, up to half the screen.
    pub fn auto_grow(&self) -> bool {
        self.0.get("autoGrow") != Some(&Value::Bool(false))
    }
    /// Off unless switched on: by default the app lives in the tray only, with no taskbar button.
    pub fn taskbar(&self) -> bool {
        self.on("taskbar")
    }
    /// On unless it has been switched off.
    pub fn autostart(&self) -> bool {
        self.0.get("autostart") != Some(&Value::Bool(false))
    }
    pub fn start_hour(&self) -> i64 {
        as_int(self.0.get("startHour")).unwrap_or(8)
    }
    pub fn end_hour(&self) -> i64 {
        as_int(self.0.get("endHour")).unwrap_or(17)
    }
    pub fn daily_time(&self) -> &str {
        self.0.get("dailyTime").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("09:00")
    }
    /// Pop-ups are paused until this time.
    pub fn paused_until(&self) -> Option<i64> {
        as_ms(self.0.get("pausedUntil"))
    }
    pub fn paused(&self, now: i64) -> bool {
        self.paused_until().is_some_and(|p| p > now)
    }
    /// On unless it has been switched off.
    pub fn auto_clear(&self) -> bool {
        self.0.get("autoClear") != Some(&Value::Bool(false))
    }
    /// "list" (one list), "days" (a section per day) or "custom" (the user's own sections).
    pub fn layout(&self) -> &str {
        match self.0.get("layout").and_then(Value::as_str) {
            Some("days") => "days",
            Some("custom") => "custom",
            _ => "list",
        }
    }
    /// The user's sections, in order.
    pub fn sections(&self) -> Vec<Section> {
        let list = self.0.get("sections").and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .filter_map(|v| {
                let id = v.get("id")?.as_str().filter(|s| !s.is_empty())?;
                Some(Section { id: id.to_string(), name: text(v.get("name")), collapsed: truthy(v.get("collapsed")) })
            })
            .collect()
    }
    pub fn interval(&self) -> Interval {
        match self.0.get("interval") {
            Some(Value::String(s)) if s == "daily" => Interval::Daily,
            Some(Value::Number(n)) => match n.as_f64() {
                Some(m) if [30.0, 60.0, 120.0, 240.0].contains(&m) => Interval::Minutes(m as i64),
                _ => Interval::Minutes(60),
            },
            _ => Interval::Minutes(60),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
}

pub const FIRST_SECTION: &str = "To do";
/// Days shown by name in the Days layout (today, tomorrow and five more); anything further is "Later".
pub const DAYS_SHOWN: i64 = 7;

/* ---------- the whole file ---------- */

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub tasks: Vec<Task>,
    pub prefs: Prefs,
    /// `version` and any other top-level keys, kept as found.
    pub rest: Map<String, Value>,
}

pub fn default_prefs() -> Map<String, Value> {
    let Value::Object(m) = json!({
        "mode": "corner", "nudges": true, "interval": 60, "dailyTime": "09:00", "weekends": false,
        "startHour": 8, "endHour": 17, "sound": true, "onTop": false, "snap": true
    }) else { unreachable!() };
    m
}

impl Default for State {
    fn default() -> Self {
        let mut rest = Map::new();
        rest.insert("version".into(), json!(1));
        State { tasks: vec![], prefs: Prefs(default_prefs()), rest }
    }
}

impl State {
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("version".into(), self.rest.get("version").cloned().unwrap_or(json!(1)));
        m.insert("tasks".into(), Value::Array(self.tasks.iter().map(|t| Value::Object(t.0.clone())).collect()));
        m.insert("prefs".into(), Value::Object(self.prefs.0.clone()));
        for (k, v) in &self.rest {
            if k != "version" {
                m.insert(k.clone(), v.clone());
            }
        }
        Value::Object(m)
    }

    /// `None` if the text isn't a reminders file (not JSON, or not an object).
    pub fn parse(raw: &str) -> Option<State> {
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let Value::Object(mut m) = serde_json::from_str(raw).ok()? else { return None };
        let tasks = match m.remove("tasks") {
            Some(Value::Array(a)) => a.into_iter().filter_map(Task::from_disk).collect(),
            _ => vec![],
        };
        let mut prefs = default_prefs();
        if let Some(Value::Object(p)) = m.remove("prefs") {
            for (k, v) in p {
                prefs.insert(k, v);
            }
        }
        if !m.contains_key("version") {
            m.insert("version".into(), json!(1));
        }
        Some(State { tasks, prefs: Prefs(prefs), rest: m })
    }

    pub fn active(&self) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(|t| t.is_active())
    }
    pub fn active_count(&self) -> usize {
        self.active().count()
    }
    /// The number to show on the tray and in pop-ups: every open reminder, or in the Days
    /// layout the ones for today (the rest have been put off to another day).
    pub fn open_count(&self, now: i64) -> usize {
        if self.prefs.layout() == "days" {
            self.active().filter(|t| t.days_ahead(now) == 0).count()
        } else {
            self.active_count()
        }
    }
    /// Index of the section a reminder shows in: its own, or the first.
    pub fn section_index(&self, t: &Task, sections: &[Section]) -> usize {
        sections.iter().position(|s| s.id == t.section()).unwrap_or(0)
    }

    fn set_sections(&mut self, list: &[Section]) {
        // Keep whatever else is stored on a section (fields from a newer version).
        let old: Vec<Value> = self.prefs.0.get("sections").and_then(Value::as_array).cloned().unwrap_or_default();
        let out: Vec<Value> = list
            .iter()
            .map(|s| {
                let mut m = old.iter().find(|v| v.get("id").and_then(Value::as_str) == Some(&s.id)).and_then(Value::as_object).cloned().unwrap_or_default();
                m.insert("id".into(), Value::from(s.id.clone()));
                m.insert("name".into(), Value::from(s.name.clone()));
                if s.collapsed {
                    m.insert("collapsed".into(), Value::from(true));
                } else {
                    m.remove("collapsed");
                }
                Value::Object(m)
            })
            .collect();
        self.prefs.0.insert("sections".into(), Value::Array(out));
    }

    /// The Sections layout always has at least one section.
    fn ensure_sections(&mut self) -> Vec<Section> {
        let mut list = self.prefs.sections();
        if list.is_empty() {
            list.push(Section { id: new_id(), name: FIRST_SECTION.into(), collapsed: false });
            self.set_sections(&list);
        }
        list
    }

    /// A section by id or name (case ignored). Returns its index.
    pub fn find_section(&self, reference: &str) -> Option<usize> {
        let r = reference.trim();
        let list = self.prefs.sections();
        list.iter().position(|s| s.id == r).or_else(|| list.iter().position(|s| s.name.to_lowercase() == r.to_lowercase()))
    }

    /// The id of the section with this id or name; a new name makes the section.
    fn section_id(&mut self, reference: &str) -> Res<String> {
        let mut list = self.ensure_sections();
        if let Some(i) = self.find_section(reference) {
            return Ok(list[i].id.clone());
        }
        let name = section_name(reference)?;
        let id = new_id();
        list.push(Section { id: id.clone(), name, collapsed: false });
        self.set_sections(&list);
        Ok(id)
    }
}

/// Read the reminders file. A missing file gives the defaults; an unreadable
/// one is copied aside (`.corrupt-<time>`) for recovery rather than lost.
pub fn load(file: &Path) -> State {
    let mut raw = None;
    for attempt in 0..5 {
        match fs::read(file) {
            Ok(b) => {
                raw = Some(b);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return State::default(),
            // Briefly locked by a sync tool or virus scanner: try again before giving up.
            Err(_) if attempt < 4 => std::thread::sleep(std::time::Duration::from_millis(120)),
            Err(_) => {}
        }
    }
    if let Some(s) = raw.as_deref().and_then(|b| std::str::from_utf8(b).ok()).and_then(State::parse) {
        return s;
    }
    let mut copy = file.as_os_str().to_owned();
    copy.push(format!(".corrupt-{}", now_ms()));
    let _ = fs::copy(file, PathBuf::from(copy));
    State::default()
}

pub fn write_atomic(file: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.{}.tmp", std::process::id(), new_id()));
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)?;
    fs::rename(&tmp, file).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

pub fn save(file: &Path, state: &State) -> io::Result<()> {
    write_atomic(file, &serde_json::to_string_pretty(&state.to_value()).unwrap_or_default())
}

/* ---------- time ---------- */

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Wall-clock time on this computer for a timestamp.
pub fn local(ms: i64) -> NaiveDateTime {
    Local.timestamp_millis_opt(ms).single().map(|d| d.naive_local()).unwrap_or_default()
}

/// Timestamp for a wall-clock time on this computer (clock changes handled:
/// a time that happens twice gives the first, one that never happens moves on an hour).
pub fn to_ms(t: NaiveDateTime) -> i64 {
    match Local.from_local_datetime(&t) {
        chrono::LocalResult::Single(d) => d.timestamp_millis(),
        chrono::LocalResult::Ambiguous(a, b) => a.timestamp_millis().min(b.timestamp_millis()),
        chrono::LocalResult::None => Local
            .from_local_datetime(&(t + Duration::hours(1)))
            .earliest()
            .map(|d| d.timestamp_millis())
            .unwrap_or_else(|| t.and_utc().timestamp_millis()),
    }
}

fn hh_mm(s: &str, seps: &[char]) -> Option<(u32, u32)> {
    let (h, m) = s.split_once(seps)?;
    let ok = |x: &str, min: usize| x.len() >= min && x.len() <= 2 && x.bytes().all(|b| b.is_ascii_digit());
    (ok(h, 1) && ok(m, 2)).then(|| (h.parse().unwrap(), m.parse().unwrap()))
}

/// ISO 8601: `2026-12-20T15:30`, with optional seconds, and optional `Z` or
/// `+01:00` (no zone = this computer's time). A date alone means that day at `start_hour`.
fn parse_iso(s: &str, start_hour: i64) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 10 || !s.is_ascii() {
        return None;
    }
    let date = NaiveDate::parse_from_str(&s[..10], "%Y-%m-%d").ok()?;
    if b.len() == 10 {
        return Some(to_ms(date.and_hms_opt(start_hour.clamp(0, 23) as u32, 0, 0)?));
    }
    if !matches!(b[10], b'T' | b't' | b' ') {
        return None;
    }
    let rest = &s[11..];
    let zone_at = rest.find(['Z', 'z', '+']).or_else(|| rest.rfind('-'));
    let (clock, zone) = match zone_at {
        Some(i) => (&rest[..i], Some(&rest[i..])),
        None => (rest, None),
    };
    let time = ["%H:%M:%S%.f", "%H:%M:%S", "%H:%M"].iter().find_map(|f| NaiveTime::parse_from_str(clock, f).ok())?;
    let t = date.and_time(time);
    match zone {
        None => Some(to_ms(t)),
        Some(z) if z.eq_ignore_ascii_case("z") => Some(t.and_utc().timestamp_millis()),
        Some(z) => {
            let sign = if z.starts_with('-') { -1 } else { 1 };
            let d: String = z[1..].chars().filter(|c| *c != ':').collect();
            if !(d.len() == 2 || d.len() == 4) || !d.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let h: i64 = d[..2].parse().ok()?;
            let m: i64 = if d.len() == 4 { d[2..].parse().ok()? } else { 0 };
            Some(t.and_utc().timestamp_millis() - sign * (h * 60 + m) * 60_000)
        }
    }
}

fn section_name(v: &str) -> Res<String> {
    let name = clip(v.split_whitespace().collect::<Vec<_>>().join(" ").as_str(), 40);
    if name.is_empty() {
        return Err("A section needs a name".into());
    }
    Ok(name)
}

/// The day to file a reminder under: "today", "tomorrow", "thursday", "later", "2026-12-20",
/// or anything else that reads as a time (its date is used). `None` for "none", "" or null.
pub fn resolve_day(spec: &Value, prefs: &Prefs, now: i64) -> Res<Option<NaiveDate>> {
    let shown = text(Some(spec));
    let s = shown.trim().to_lowercase();
    if !truthy(Some(spec)) || matches!(s.as_str(), "none" | "off" | "clear") {
        return Ok(None);
    }
    let today = local(now).date();
    if s == "later" {
        return Ok(Some(today + Duration::days(DAYS_SHOWN)));
    }
    if let Ok(d) = NaiveDate::parse_from_str(&s, "%Y-%m-%d") {
        return Ok(Some(d));
    }
    if let Some(d) = crate::natural::parse_day(&s, now) {
        return Ok(Some(d));
    }
    resolve_when(spec, prefs, now)
        .map(|ms| Some(local(ms).date()))
        .map_err(|_| format!("Couldn't understand the day \"{shown}\". Use today, tomorrow, a day name such as thursday, or a date such as 2026-12-20."))
}

fn day_value(d: Option<NaiveDate>) -> Value {
    d.map_or(Value::Null, |d| Value::from(d.format("%Y-%m-%d").to_string()))
}

/// Set or clear the day and section named in a change (`day`, `section`), if they are there.
fn file_under(state: &mut State, i: usize, op: &Map<String, Value>, now: i64) -> Res<()> {
    if let Some(v) = op.get("day") {
        match resolve_day(v, &state.prefs, now)? {
            Some(d) => state.tasks[i].set("day", day_value(Some(d))),
            None => {
                state.tasks[i].0.remove("day");
            }
        }
    }
    if let Some(v) = op.get("section") {
        if truthy(Some(v)) && !matches!(text(Some(v)).trim().to_lowercase().as_str(), "none") {
            let id = state.section_id(&text(Some(v)))?;
            state.tasks[i].set("section", Value::from(id));
        } else {
            state.tasks[i].0.remove("section");
        }
    }
    Ok(())
}

/// Turn "1h", "tomorrow", "week", "15:30", an ISO date or a number into a timestamp.
pub fn resolve_when(spec: &Value, prefs: &Prefs, now: i64) -> Res<i64> {
    if let Value::Number(n) = spec {
        if let Some(f) = n.as_f64().filter(|f| f.is_finite()) {
            return Ok(f as i64);
        }
    }
    let shown = text(Some(spec));
    let s = shown.trim().to_lowercase();
    let start = prefs.start_hour().clamp(0, 23) as u32;
    let at = |days: i64| to_ms((local(now).date() + Duration::days(days)).and_hms_opt(start, 0, 0).unwrap_or_default());
    match s.as_str() {
        "1h" | "hour" | "in 1 hour" => return Ok(now + 3_600_000),
        "tomorrow" | "day" | "1d" => return Ok(at(1)),
        "week" | "next week" | "1w" => return Ok(at(7)),
        _ => {}
    }
    if let Some((h, m)) = hh_mm(&s, &[':', '.']) {
        if h > 23 || m > 59 {
            return Err(format!("\"{shown}\" is not a valid time"));
        }
        let today = local(now).date();
        let t = to_ms(today.and_hms_opt(h, m, 0).unwrap_or_default());
        return Ok(if t <= now { to_ms((today + Duration::days(1)).and_hms_opt(h, m, 0).unwrap_or_default()) } else { t });
    }
    parse_iso(shown.trim(), start as i64).or_else(|| crate::natural::parse_when(&s, prefs, now)).ok_or_else(|| {
        format!("Couldn't understand the time \"{shown}\". Use 1h, tomorrow, week, HH:MM, \"friday 3pm\", \"in 2 hours\" or an ISO date-time.")
    })
}

/* ---------- changes ---------- */

/// Find by id, id prefix, or a unique piece of the title. Returns the index.
pub fn find(state: &State, reference: Option<&Value>) -> Res<usize> {
    let shown = text(reference);
    let r = shown.trim().to_lowercase();
    if r.is_empty() {
        return Err("No reminder given".into());
    }
    let t = &state.tasks;
    if let Some(i) = t.iter().position(|t| t.id() == r) {
        return Ok(i);
    }
    let by_prefix: Vec<usize> = (0..t.len()).filter(|&i| t[i].id().starts_with(&r)).collect();
    if by_prefix.len() == 1 {
        return Ok(by_prefix[0]);
    }
    let m: Vec<usize> = (0..t.len()).filter(|&i| t[i].title().to_lowercase().contains(&r)).collect();
    let open: Vec<usize> = m.iter().copied().filter(|&i| !t[i].done()).collect();
    match (open.len(), m.len()) {
        (1, _) => Ok(open[0]),
        (_, 1) => Ok(m[0]),
        (_, 0) => Err(format!("No reminder matches \"{shown}\"")),
        (_, n) => Err(format!("\"{shown}\" matches {n} reminders; use the id instead")),
    }
}

/// The paper colour for a new note: whichever is least used among the open notes that show
/// their own colour (not urgent or overdue red, not Claude's blue). On a tie, the next colour
/// round from the newest such note's, so a new note doesn't match the one before it.
pub fn pick_colour(tasks: &[Task], now: i64) -> i64 {
    let shown: Vec<&Task> = tasks.iter()
        .filter(|t| !t.done() && !t.urgent() && !t.overdue(now) && (t.source() != "claude" || truthy(t.0.get("colorSet"))))
        .collect();
    let colour = |t: &Task| t.0.get("color").and_then(Value::as_i64).unwrap_or(0);
    let mut count = [0usize; COLOURS as usize];
    for t in &shown {
        if let Some(c) = count.get_mut(colour(t) as usize) {
            *c += 1;
        }
    }
    let newest = shown.iter().max_by_key(|t| t.0.get("created").and_then(Value::as_i64).unwrap_or(0));
    let start = newest.map_or(0, |t| (colour(t) + 1).rem_euclid(COLOURS));
    let fewest = *count.iter().min().unwrap_or(&0);
    (0..COLOURS).map(|k| (start + k) % COLOURS).find(|c| count[*c as usize] == fewest).unwrap_or(0)
}

fn make_task(t: &Map<String, Value>, prefs: &Prefs, now: i64, tasks: &[Task]) -> Res<Task> {
    let title = text(t.get("title")).trim().to_string();
    if title.is_empty() {
        return Err("A reminder needs a title".into());
    }
    let id = text(t.get("id"));
    let colour = match t.get("color").and_then(Value::as_f64) {
        Some(c) if c.fract() == 0.0 => c as i64,
        _ => pick_colour(tasks, now),
    };
    let snooze = match t.get("snoozeUntil") {
        Some(v) if truthy(Some(v)) => Some(resolve_when(v, prefs, now)?),
        _ => None,
    };
    let due = match t.get("due") {
        Some(v) if truthy(Some(v)) => Some(resolve_when(v, prefs, now)?),
        _ => None,
    };
    let repeat = repeat_value(t.get("repeat"))?;
    let mut m = Map::new();
    m.insert("id".into(), Value::from(if id.is_empty() { new_id() } else { id }));
    m.insert("title".into(), Value::from(clip(&title, 300)));
    m.insert("note".into(), Value::from(clip(&text(t.get("note")), 200)));
    m.insert("urgent".into(), Value::from(truthy(t.get("urgent"))));
    m.insert("source".into(), Value::from(if t.get("source").and_then(Value::as_str) == Some("claude") { "claude" } else { "me" }));
    m.insert("color".into(), Value::from(colour));
    m.insert("created".into(), Value::from(now));
    m.insert("done".into(), Value::from(false));
    m.insert("snoozeUntil".into(), snooze.map_or(Value::Null, Value::from));
    if let Some(d) = due {
        m.insert("due".into(), Value::from(d));
    }
    let mut task = Task(m);
    if repeat.is_some() {
        set_repeat(&mut task, repeat, prefs, now);
    }
    Ok(task)
}

/// `null`, "", "none", "off" or false mean no repeat.
fn repeat_value(v: Option<&Value>) -> Res<Option<&'static str>> {
    let r = text(v).trim().to_lowercase();
    if !truthy(v) || matches!(r.as_str(), "" | "none" | "off" | "never" | "false") {
        return Ok(None);
    }
    let r = match r.as_str() {
        "day" | "every day" => "daily",
        "weekday" | "every weekday" => "weekdays",
        "week" | "every week" => "weekly",
        "month" | "every month" => "monthly",
        x => x,
    };
    REPEATS.iter().find(|x| **x == r).map(|x| Some(*x)).ok_or_else(|| format!("Unknown repeat \"{r}\". Use daily, weekdays, weekly or monthly."))
}

/// Start (or stop) repeating. `repeatFrom` is the first occurrence: its weekday, day of
/// the month and time of day set the later ones.
fn set_repeat(t: &mut Task, repeat: Option<&str>, prefs: &Prefs, now: i64) {
    match repeat {
        None => {
            t.0.remove("repeat");
            t.0.remove("repeatFrom");
        }
        Some(r) => {
            let from = t.due().or(t.snooze_until()).unwrap_or_else(|| {
                let start = prefs.start_hour().clamp(0, 23) as u32;
                to_ms(local(now).date().and_hms_opt(start, 0, 0).unwrap_or_default())
            });
            t.set("repeat", Value::from(r));
            t.set("repeatFrom", Value::from(from));
        }
    }
}

/// The next time a repeating reminder comes round, on a day after today.
pub fn next_occurrence(repeat: &str, from: i64, now: i64) -> i64 {
    let anchor = local(from);
    let today = local(now).date();
    let mut d = today + Duration::days(1);
    let fits = |d: NaiveDate| match repeat {
        "weekdays" => d.weekday().num_days_from_monday() < 5,
        "weekly" => d.weekday() == anchor.weekday(),
        "monthly" => {
            // the same day of the month, or the month's last day if it is shorter
            let last = (28..=31).rev().find(|n| d.with_day(*n).is_some()).unwrap_or(28);
            d.day() == anchor.day().min(last)
        }
        _ => true,
    };
    for _ in 0..400 {
        if fits(d) {
            break;
        }
        d += Duration::days(1);
    }
    to_ms(d.and_time(anchor.time()))
}

/// Apply one change. Returns the affected reminder, if there is one.
pub fn apply_op(state: &mut State, op: &Value, now: i64) -> Res<Option<Task>> {
    let kind = op.get("op").and_then(Value::as_str).unwrap_or("");
    let id = op.get("id");
    // A field counts as given only if it is there and not null.
    let given = |k: &str| op.get(k).filter(|v| !v.is_null());
    match kind {
        "add" => {
            let mut spec = op.get("task").and_then(Value::as_object).cloned().unwrap_or_default();
            if truthy(op.get("parse")) {
                // Typed in the app: "call the bank at 3pm" and the like.
                let p = crate::natural::parse(&text(spec.get("title")), &state.prefs, now);
                spec.insert("title".into(), Value::from(p.title));
                if let Some(at) = p.at {
                    spec.insert("snoozeUntil".into(), Value::from(at));
                }
                if let Some(d) = p.due {
                    spec.insert("due".into(), Value::from(d));
                }
                if let Some(r) = p.repeat {
                    spec.insert("repeat".into(), Value::from(r));
                }
                if let Some(d) = p.day {
                    // "ring Sam thursday" in the Days layout: filed under Thursday.
                    spec.insert("day".into(), Value::from(d));
                }
            }
            let task = make_task(&spec, &state.prefs, now, &state.tasks)?;
            if let Some(old) = state.tasks.iter().find(|t| t.id() == task.id()) {
                return Ok(Some(old.clone())); // replayed op
            }
            let t = &mut state.tasks;
            let at = if op.get("position").and_then(Value::as_str) == Some("top") {
                t.iter().position(Task::is_active).unwrap_or(0)
            } else {
                t.iter().rposition(Task::is_active).map_or(0, |i| i + 1)
            };
            t.insert(at, task);
            if let Err(e) = file_under(state, at, &spec, now) {
                // A day or section that makes no sense: nothing is added.
                state.tasks.remove(at);
                return Err(e);
            }
            Ok(Some(state.tasks[at].clone()))
        }
        "complete" => {
            let i = find(state, id)?;
            let start = state.prefs.start_hour().clamp(0, 23) as u32;
            let t = &mut state.tasks[i];
            let done = op.get("done") != Some(&Value::Bool(false));
            if let (true, Some(r)) = (done && !t.done(), t.repeat().map(str::to_string)) {
                // Not finished for good: it comes back next time round.
                let from = as_ms(t.0.get("repeatFrom")).or(t.due()).unwrap_or(now);
                let next = next_occurrence(&r, from, now);
                if t.due().is_some() {
                    // Due at its time, shown from the start of that day.
                    t.set("due", Value::from(next));
                    t.0.remove("overdueAt");
                    let day_start = to_ms(local(next).date().and_hms_opt(start, 0, 0).unwrap_or_default());
                    t.set_snooze(Some(day_start.min(next)));
                } else {
                    t.set_snooze(Some(next));
                }
                t.set("lastDone", Value::from(now));
                t.0.remove("returned");
                return Ok(Some(t.clone()));
            }
            t.set("done", Value::from(done));
            t.set("doneAt", if done { Value::from(now) } else { Value::Null });
            if done {
                t.set_snooze(None);
            }
            Ok(Some(t.clone()))
        }
        "snooze" => {
            let i = find(state, id)?;
            let until = resolve_when(op.get("until").unwrap_or(&Value::Null), &state.prefs, now)?;
            let t = &mut state.tasks[i];
            t.set_snooze(Some(until));
            t.set("done", Value::from(false));
            Ok(Some(t.clone()))
        }
        "unsnooze" => {
            let i = find(state, id)?;
            let t = &mut state.tasks[i];
            t.set_snooze(None);
            t.set("done", Value::from(false));
            Ok(Some(t.clone()))
        }
        "update" => {
            let i = find(state, id)?;
            let prefs = state.prefs.clone();
            let t = &mut state.tasks[i];
            if let Some(v) = given("title") {
                let v = text(Some(v)).trim().to_string();
                if v.is_empty() {
                    return Err("Title cannot be empty".into());
                }
                t.set("title", Value::from(clip(&v, 300)));
            }
            if let Some(v) = given("note") {
                t.set("note", Value::from(clip(&text(Some(v)), 200)));
            }
            if let Some(v) = given("urgent") {
                t.set("urgent", Value::from(truthy(Some(v))));
            }
            if let Some(c) = given("color").and_then(Value::as_i64) {
                // Chosen by hand: the four paper colours or blue, and it then wins over Claude's blue.
                t.set("color", Value::from(c.clamp(0, PALETTE - 1)));
                t.set("colorSet", Value::from(true));
            }
            // These two can be cleared, with null (or "").
            if let Some(v) = op.get("due") {
                let due = if truthy(Some(v)) { Some(resolve_when(v, &prefs, now)?) } else { None };
                let t = &mut state.tasks[i];
                t.set("due", due.map_or(Value::Null, Value::from));
                t.0.remove("overdueAt");
            }
            if let Some(v) = op.get("repeat") {
                let r = repeat_value(Some(v))?;
                set_repeat(&mut state.tasks[i], r, &prefs, now);
            }
            // The day and the section: null (or "none") clears them.
            if let Some(m) = op.as_object() {
                file_under(state, i, m, now)?;
            }
            Ok(Some(state.tasks[i].clone()))
        }
        "place" => {
            // Dropped into a section: file it there (`day` or `section`, if given) and put it
            // just before or after another reminder. Nothing else moves.
            let i = find(state, id)?;
            let me = state.tasks[i].id().to_string();
            let beside = |k: &str| op.get(k).filter(|v| !v.is_null()).map(|v| text(Some(v))).filter(|r| *r != me);
            let (before, after) = (beside("before"), beside("after"));
            if let Some(m) = op.as_object() {
                file_under(state, i, m, now)?;
            }
            // Before one reminder, or else after another; with neither, it stays where it is.
            let beside = before.as_deref().map(|b| (b, 0)).or(after.as_deref().map(|a| (a, 1)));
            let t = &mut state.tasks;
            if let Some((other, offset)) = beside.filter(|(o, _)| t.iter().any(|x| x.id() == *o)) {
                let task = t.remove(i);
                let j = t.iter().position(|x| x.id() == other).unwrap_or(0) + offset;
                t.insert(j, task.clone());
                return Ok(Some(task));
            }
            Ok(Some(t[i].clone()))
        }
        "section" => {
            let mut list = state.ensure_sections();
            let given_name = || section_name(&text(op.get("name")));
            let taken = |list: &[Section], name: &str, but: Option<usize>| {
                list.iter().enumerate().any(|(i, s)| Some(i) != but && s.name.to_lowercase() == name.to_lowercase())
            };
            let at = |state: &State| state.find_section(&text(id)).ok_or_else(|| format!("No section matches \"{}\"", text(id)));
            match op.get("action").and_then(Value::as_str).unwrap_or("") {
                "add" => {
                    let name = given_name()?;
                    if taken(&list, &name, None) {
                        return Err(format!("There is already a section called \"{name}\""));
                    }
                    let new = text(id);
                    if list.iter().any(|s| s.id == new) {
                        return Ok(None); // replayed
                    }
                    let after = op.get("after").and_then(|v| state.find_section(&text(Some(v))));
                    list.insert(after.map_or(list.len(), |i| i + 1), Section { id: if new.is_empty() { new_id() } else { new }, name, collapsed: false });
                }
                "rename" => {
                    let i = at(state)?;
                    let name = given_name()?;
                    if taken(&list, &name, Some(i)) {
                        return Err(format!("There is already a section called \"{name}\""));
                    }
                    list[i].name = name;
                }
                "delete" => {
                    let i = at(state)?;
                    if list.len() < 2 {
                        return Err("The last section can't be deleted".into());
                    }
                    // Its reminders fall to the first section.
                    let gone = list.remove(i);
                    for t in state.tasks.iter_mut().filter(|t| t.section() == gone.id) {
                        t.0.remove("section");
                    }
                }
                "move" => {
                    let i = at(state)? as i64;
                    let last = list.len() as i64 - 1;
                    let to = text(op.get("to"));
                    let j = match to.trim() {
                        "up" => i - 1,
                        "down" => i + 1,
                        "top" => 0,
                        "bottom" => last,
                        n => n.parse::<f64>().ok().filter(|f| f.is_finite()).ok_or("Unknown position")? as i64 - 1,
                    }
                    .clamp(0, last);
                    // Reminders with no section of their own belong to the first one: give them
                    // its id before the order changes, so they travel with it.
                    let first = list[0].id.clone();
                    let known: Vec<String> = list.iter().map(|s| s.id.clone()).collect();
                    for t in state.tasks.iter_mut().filter(|t| !known.iter().any(|k| k == t.section())) {
                        t.set("section", Value::from(first.clone()));
                    }
                    let s = list.remove(i as usize);
                    list.insert(j as usize, s);
                }
                "collapse" => {
                    let i = at(state)?;
                    list[i].collapsed = truthy(op.get("collapsed"));
                }
                other => return Err(format!("Unknown section change {other}")),
            }
            state.set_sections(&list);
            Ok(None)
        }
        "delete" => {
            let i = find(state, id)?;
            Ok(Some(state.tasks.remove(i)))
        }
        "reorder" => {
            let mut rest = std::mem::take(&mut state.tasks);
            let mut moved = vec![];
            for id in op.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if let Some(i) = rest.iter().position(|t| t.id() == id) {
                    moved.push(rest.remove(i));
                }
            }
            moved.append(&mut rest);
            state.tasks = moved;
            Ok(None)
        }
        "move" => {
            let target = find(state, id)?;
            let moving = state.tasks[target].id().to_string();
            let (mut act, rest): (Vec<Task>, Vec<Task>) = state.tasks.iter().cloned().partition(Task::is_active);
            let i = act.iter().position(|t| t.id() == moving).ok_or("Only open reminders can be moved")? as i64;
            let last = act.len() as i64 - 1;
            let to = text(op.get("to"));
            let j = match to.trim() {
                "top" => 0,
                "bottom" => last,
                "up" => i - 1,
                "down" => i + 1,
                n => n.parse::<f64>().ok().filter(|f| f.is_finite()).ok_or("Unknown position")? as i64 - 1,
            }
            .clamp(0, last);
            let t = act.remove(i as usize);
            act.insert(j as usize, t.clone());
            act.extend(rest);
            state.tasks = act;
            Ok(Some(t))
        }
        "pause" => {
            // Pop-ups pause until a time ("1h", "tomorrow"...); null resumes them.
            let until = match op.get("until") {
                Some(v) if truthy(Some(v)) => Value::from(resolve_when(v, &state.prefs, now)?),
                _ => Value::Null,
            };
            state.prefs.0.insert("pausedUntil".into(), until);
            Ok(None)
        }
        "clearDone" => {
            state.tasks.retain(|t| !t.done());
            Ok(None)
        }
        "prefs" => {
            if let Some(p) = op.get("prefs").and_then(Value::as_object) {
                for (k, v) in p {
                    state.prefs.0.insert(k.clone(), v.clone());
                }
            }
            if state.prefs.layout() == "custom" {
                state.ensure_sections();
            }
            Ok(None)
        }
        other => Err(format!("Unknown operation {other}")),
    }
}

/// Bring back snoozed reminders whose time has come. They go to the top of the list.
pub fn wake_due(state: &mut State, now: i64) -> Vec<Task> {
    let due = |t: &Task| !t.done() && t.snooze_until().is_some_and(|u| u <= now);
    if !state.tasks.iter().any(due) {
        return vec![];
    }
    let (mut woke, rest): (Vec<Task>, Vec<Task>) = std::mem::take(&mut state.tasks).into_iter().partition(due);
    for t in &mut woke {
        t.set_snooze(None);
        // Back from snooze means back in today's section, whatever day it was filed under.
        t.0.remove("day");
        t.set("returned", Value::from(now));
    }
    state.tasks = woke.iter().cloned().chain(rest).collect();
    woke
}

/// Reminders whose due time has just passed turn urgent-red (in the page) and move to
/// the top, once: after that they can be dragged like any other.
pub fn escalate_overdue(state: &mut State, now: i64) -> Vec<Task> {
    let newly = |t: &Task| t.is_active() && t.overdue(now) && !truthy(t.0.get("overdueAt"));
    if !state.tasks.iter().any(newly) {
        return vec![];
    }
    let (mut late, rest): (Vec<Task>, Vec<Task>) = std::mem::take(&mut state.tasks).into_iter().partition(newly);
    for t in &mut late {
        t.set("overdueAt", Value::from(now));
    }
    state.tasks = late.iter().cloned().chain(rest).collect();
    late
}

/// Clear completed reminders ticked off more than a week ago. Returns how many went.
pub fn clear_old_done(state: &mut State, now: i64) -> usize {
    if !state.prefs.auto_clear() {
        return 0;
    }
    let before = state.tasks.len();
    state.tasks.retain(|t| !(t.done() && as_ms(t.0.get("doneAt")).is_some_and(|d| d < now - CLEAR_DONE_AFTER_MS)));
    before - state.tasks.len()
}

/* ---------- pop-up schedule ---------- */
// interval: 30, 60, 120 or 240 minutes, counted from startHour (so 30 = on the
// hour and half past, 60 = on the hour) up to endHour:00, or "daily" at
// dailyTime ("HH:MM"). Weekends are skipped unless prefs.weekends.

pub fn is_nudge_time(prefs: &Prefs, d: NaiveDateTime) -> bool {
    if !prefs.nudges() || prefs.paused_until().is_some_and(|p| to_ms(d) < p) {
        return false;
    }
    let day = d.weekday().num_days_from_sunday();
    if !prefs.weekends() && (day == 0 || day == 6) {
        return false;
    }
    let mins = (d.hour() * 60 + d.minute()) as i64;
    match prefs.interval() {
        Interval::Daily => hh_mm(prefs.daily_time(), &[':']).is_some_and(|(h, m)| mins == (h * 60 + m) as i64),
        Interval::Minutes(iv) => {
            let (start, end) = (prefs.start_hour() * 60, prefs.end_hour() * 60);
            mins >= start && mins <= end && (mins - start) % iv == 0
        }
    }
}

fn to_minute(d: NaiveDateTime) -> NaiveDateTime {
    d.with_second(0).and_then(|d| d.with_nanosecond(0)).unwrap_or(d)
}

/// The pop-up time that is due now: one that passed less than `grace_min` minutes ago.
pub fn due_nudge(prefs: &Prefs, now: NaiveDateTime, grace_min: i64) -> Option<NaiveDateTime> {
    let d = to_minute(now);
    (0..grace_min).map(|i| d - Duration::minutes(i)).find(|d| is_nudge_time(prefs, *d))
}

pub fn next_nudge(prefs: &Prefs, now: NaiveDateTime) -> Option<NaiveDateTime> {
    if !prefs.nudges() {
        return None;
    }
    let d = to_minute(now);
    (1..=60 * 24 * 9).map(|i| d + Duration::minutes(i)).find(|d| is_nudge_time(prefs, *d))
}

/* ---------- inbox ---------- */
// Other programs (the Claude server) drop one JSON file per change here. The app
// and Claude never write the same file, and changes queue up while the app is closed.

pub fn queue_op(inbox: &Path, op: &Value) -> io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    // Files are applied in name order: the time, then a counter so that two changes made in
    // the same millisecond (add, then update) keep their order.
    static SEQ: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(inbox)?;
    let name = format!("{}-{:06}-{}", now_ms(), SEQ.fetch_add(1, Ordering::Relaxed) % 1_000_000, new_id());
    let tmp = inbox.join(format!("{name}.tmp"));
    fs::write(&tmp, op.to_string())?;
    fs::rename(&tmp, inbox.join(format!("{name}.json")))
}

/// Waiting changes, oldest first. `None` marks a file that couldn't be read.
pub fn pending_ops(inbox: &Path) -> Vec<(PathBuf, Option<Value>)> {
    let Ok(dir) = fs::read_dir(inbox) else { return vec![] };
    let mut files: Vec<PathBuf> = dir
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let op = fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok());
            (p, op)
        })
        .collect()
}

#[cfg(test)]
#[path = "core_tests.rs"]
mod tests;
