use super::*;
use serde_json::json;

fn at(d: u32, h: u32, m: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, d).unwrap().and_hms_opt(h, m, 0).unwrap()
}
fn titles(s: &State) -> Vec<&str> {
    s.active().map(|t| t.title()).collect()
}
fn add(s: &mut State, title: &str, extra: Value, now: i64) -> Res<Task> {
    let mut task = json!({ "title": title });
    for (k, v) in extra.as_object().into_iter().flatten() {
        task[k] = v.clone();
    }
    apply_op(s, &json!({ "op": "add", "task": task }), now).map(|t| t.unwrap())
}
fn with(p: &Prefs, extra: Value) -> Prefs {
    let mut p = p.clone();
    for (k, v) in extra.as_object().unwrap() {
        p.0.insert(k.clone(), v.clone());
    }
    p
}

#[test]
fn changes() {
    let mut s = State::default();
    let now = to_ms(at(14, 10, 58)); // Mon 14 Dec 2026 10:58
    let a = add(&mut s, "One", json!({}), now).unwrap();
    let b = add(&mut s, "Two", json!({}), now).unwrap();
    let c = add(&mut s, "Three", json!({ "urgent": true }), now).unwrap();
    assert_eq!(titles(&s), ["One", "Two", "Three"]);
    assert!(c.urgent() && !a.urgent() && a.source() == "me" && (0..COLOURS).contains(&a.0["color"].as_i64().unwrap()));
    apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Top", "source": "claude" }, "position": "top" }), now).unwrap();
    assert_eq!(titles(&s)[0], "Top");
    apply_op(&mut s, &json!({ "op": "reorder", "ids": [c.id(), a.id(), b.id()] }), now).unwrap();
    assert_eq!(titles(&s), ["Three", "One", "Two", "Top"]);
    apply_op(&mut s, &json!({ "op": "move", "id": "top", "to": "top" }), now).unwrap();
    assert_eq!(titles(&s)[0], "Top");
    apply_op(&mut s, &json!({ "op": "move", "id": a.id(), "to": "down" }), now).unwrap();
    assert_eq!(titles(&s), ["Top", "Three", "Two", "One"]);
    apply_op(&mut s, &json!({ "op": "move", "id": a.id(), "to": "2" }), now).unwrap();
    assert_eq!(titles(&s), ["Top", "One", "Three", "Two"]);
    apply_op(&mut s, &json!({ "op": "move", "id": a.id(), "to": 99 }), now).unwrap();
    assert_eq!(titles(&s), ["Top", "Three", "Two", "One"]);
    assert!(apply_op(&mut s, &json!({ "op": "move", "id": a.id(), "to": "sideways" }), now).is_err());

    // snooze
    let p = s.prefs.clone();
    let when = |spec: &str| resolve_when(&json!(spec), &p, now).map(local);
    assert_eq!(resolve_when(&json!("1h"), &p, now), Ok(now + 3_600_000));
    assert_eq!(resolve_when(&json!(12345), &p, now), Ok(12345));
    assert_eq!(when("tomorrow"), Ok(at(15, 8, 0)));
    assert_eq!(when("week"), Ok(at(21, 8, 0)));
    assert_eq!(when("15:30"), Ok(at(14, 15, 30)));
    assert_eq!(when("09:00"), Ok(at(15, 9, 0)));
    assert_eq!(when("9.05"), Ok(at(15, 9, 5)));
    assert_eq!(when("2026-12-20T15:30"), Ok(at(20, 15, 30)));
    assert_eq!(when("2026-12-20T15:30:10"), Ok(at(20, 15, 30) + Duration::seconds(10)));
    assert_eq!(when("2026-12-20 15:30"), Ok(at(20, 15, 30)));
    assert_eq!(when("2026-12-20"), Ok(at(20, 8, 0)));
    assert_eq!(resolve_when(&json!("2026-12-20T15:30:00Z"), &p, now), Ok(1_797_780_600_000));
    assert_eq!(resolve_when(&json!("2026-12-20T16:30:00.000+01:00"), &p, now), Ok(1_797_780_600_000));
    assert_eq!(resolve_when(&json!("2026-12-20T10:30-0500"), &p, now), Ok(1_797_780_600_000));
    assert!(when("whenever").unwrap_err().contains("Couldn't understand"));
    assert!(when("25:00").unwrap_err().contains("not a valid time"));
    assert!(when("").is_err() && when("2026-13-40").is_err() && when("2026-12-20T15:30+1").is_err());
    apply_op(&mut s, &json!({ "op": "snooze", "id": "Two", "until": "1h" }), now).unwrap();
    assert!(!titles(&s).contains(&"Two"));
    assert_eq!(wake_due(&mut s, now + 1000).len(), 0);
    assert_eq!(wake_due(&mut s, now + 3_600_000).len(), 1);
    assert_eq!(titles(&s)[0], "Two"); // comes back on top
    assert_eq!(s.tasks[0].0["returned"], json!(now + 3_600_000));

    // complete / update / find / delete
    apply_op(&mut s, &json!({ "op": "complete", "id": "one" }), now).unwrap();
    let one = s.tasks.iter().find(|t| t.title() == "One").unwrap();
    assert!(one.done() && one.0["doneAt"] == json!(now));
    apply_op(&mut s, &json!({ "op": "complete", "id": "one", "done": false }), now).unwrap();
    assert!(titles(&s).contains(&"One"));
    apply_op(&mut s, &json!({ "op": "complete", "id": "one" }), now).unwrap();
    apply_op(&mut s, &json!({ "op": "update", "id": c.id(), "title": "Three!", "urgent": false }), now).unwrap();
    let i = find(&s, Some(&json!(c.id()))).unwrap();
    assert!(s.tasks[i].title() == "Three!" && !s.tasks[i].urgent());
    apply_op(&mut s, &json!({ "op": "update", "id": c.id(), "note": "Fri", "title": null }), now).unwrap();
    assert!(s.tasks[i].title() == "Three!" && s.tasks[i].note() == "Fri");
    assert!(apply_op(&mut s, &json!({ "op": "update", "id": c.id(), "title": "  " }), now).unwrap_err().contains("empty"));
    assert_eq!(find(&s, Some(&json!(&c.id()[..5]))), Ok(i)); // id prefix
    assert!(find(&s, Some(&json!("zzz"))).unwrap_err().contains("No reminder"));
    assert!(find(&s, None).unwrap_err().contains("No reminder given"));
    add(&mut s, "Call bank", json!({}), now).unwrap();
    add(&mut s, "Call bank manager", json!({}), now).unwrap();
    assert!(find(&s, Some(&json!("call bank"))).unwrap_err().contains("matches 2"));
    apply_op(&mut s, &json!({ "op": "delete", "id": "manager" }), now).unwrap();
    assert!(!s.tasks.iter().any(|t| t.title() == "Call bank manager"));
    apply_op(&mut s, &json!({ "op": "clearDone" }), now).unwrap();
    assert!(!s.tasks.iter().any(|t| t.done()));
    assert!(add(&mut s, "   ", json!({}), now).unwrap_err().contains("needs a title"));
    assert!(apply_op(&mut s, &json!({ "op": "nope" }), now).unwrap_err().contains("Unknown operation"));

    // a replayed add (same id) changes nothing; "bottom" goes after the last open one
    let n = s.tasks.len();
    apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Again", "id": c.id() } }), now).unwrap();
    assert_eq!(s.tasks.len(), n);
    let later = add(&mut s, "Later", json!({ "snoozeUntil": "tomorrow" }), now).unwrap();
    assert_eq!(later.snooze_until(), Some(to_ms(at(15, 8, 0))));
    apply_op(&mut s, &json!({ "op": "unsnooze", "id": later.id() }), now).unwrap();
    assert_eq!(*titles(&s).last().unwrap(), "Later");

    // settings
    apply_op(&mut s, &json!({ "op": "prefs", "prefs": { "interval": "daily", "autostart": false, "somethingNew": 3 } }), now).unwrap();
    assert!(s.prefs.interval() == Interval::Daily && !s.prefs.autostart() && s.prefs.0["somethingNew"] == json!(3));
}

#[test]
fn pop_up_schedule() {
    // Mon 14 Dec 2026 is a Monday; Sat 19 Dec a Saturday
    let p = State::default().prefs;
    let t = is_nudge_time;
    assert!(t(&p, at(14, 8, 0)) && t(&p, at(14, 17, 0)) && t(&p, at(14, 12, 0)));
    assert!(!t(&p, at(14, 7, 0)) && !t(&p, at(14, 18, 0)) && !t(&p, at(14, 12, 30)));
    assert!(!t(&p, at(19, 10, 0)));
    assert!(t(&with(&p, json!({ "weekends": true })), at(19, 10, 0)));
    let p30 = with(&p, json!({ "interval": 30 }));
    assert!(t(&p30, at(14, 8, 30)) && t(&p30, at(14, 9, 0)) && t(&p30, at(14, 17, 0)) && !t(&p30, at(14, 17, 30)) && !t(&p30, at(14, 9, 15)));
    let p2 = with(&p, json!({ "interval": 120 }));
    assert_eq!([8, 9, 10, 12, 14, 16, 17].map(|h| t(&p2, at(14, h, 0))), [true, false, true, true, true, true, false]);
    let p4 = with(&p, json!({ "interval": 240 }));
    assert_eq!([8, 10, 12, 16, 17].map(|h| t(&p4, at(14, h, 0))), [true, false, true, true, false]);
    let pd = with(&p, json!({ "interval": "daily", "dailyTime": "07:45" }));
    assert!(t(&pd, at(14, 7, 45)) && !t(&pd, at(14, 8, 0)) && !t(&pd, at(19, 7, 45)));
    assert!(!t(&with(&p, json!({ "nudges": false })), at(14, 9, 0)));
    // an unknown interval falls back to hourly
    assert!(t(&with(&p, json!({ "interval": 45 })), at(14, 9, 0)) && !t(&with(&p, json!({ "interval": "30" })), at(14, 9, 30)));
    // due within 10 minutes after the time, not before
    assert_eq!(due_nudge(&p30, at(14, 9, 4), 10), Some(at(14, 9, 0)));
    assert_eq!(due_nudge(&p30, at(14, 9, 12), 10), None);
    assert_eq!(due_nudge(&p, at(14, 8, 59), 10), None);
    // next pop-up
    assert_eq!(next_nudge(&p, at(18, 17, 30)), Some(at(21, 8, 0))); // Fri evening -> Mon 8:00
    assert_eq!(next_nudge(&p30, at(14, 10, 5)), Some(at(14, 10, 30)));
    assert_eq!(next_nudge(&pd, at(14, 9, 0)), Some(at(15, 7, 45)));
    assert_eq!(next_nudge(&with(&p, json!({ "nudges": false })), at(14, 9, 0)), None);
}

fn temp_dir(name: &str) -> PathBuf {
    let d = env::temp_dir().join(format!("sr-{name}-{}", new_id()));
    fs::create_dir_all(&d).unwrap();
    d
}

/// A file written by version 1.0.2 is read as it is and written back with nothing lost.
#[test]
fn reads_a_version_1_file_and_keeps_everything() {
    let v1 = r#"{
  "version": 1,
  "tasks": [
    {
      "id": "3fa9c1d2",
      "title": "Call the bank",
      "note": "Today 3pm",
      "urgent": true,
      "source": "claude",
      "color": 2,
      "created": 1797246000000,
      "done": false,
      "snoozeUntil": null
    },
    {
      "id": "aa11bb22",
      "title": "Book MOT — “quotes” & émoji 🚗",
      "note": "",
      "urgent": false,
      "source": "me",
      "color": 0,
      "created": 1797246000001,
      "done": true,
      "snoozeUntil": null,
      "doneAt": 1797249600000
    },
    {
      "id": "cc33dd44",
      "title": "Back later",
      "note": "",
      "urgent": false,
      "source": "me",
      "color": 3,
      "created": 1797246000002,
      "done": false,
      "snoozeUntil": 1897246000000,
      "returned": 1797246000003,
      "futureField": "kept"
    }
  ],
  "prefs": {
    "mode": "tall",
    "nudges": true,
    "interval": "daily",
    "dailyTime": "07:45",
    "weekends": true,
    "startHour": 9,
    "endHour": 18,
    "sound": false,
    "onTop": true,
    "snap": false,
    "welcomed": true,
    "autostart": false
  }
}"#;
    let dir = temp_dir("v1");
    let p = paths(dir.clone());
    fs::write(&p.file, v1).unwrap();
    let s = load(&p.file);
    assert_eq!(s.tasks.len(), 3);
    assert!(s.tasks[0].urgent() && s.tasks[0].source() == "claude" && s.tasks[0].is_active());
    assert!(s.tasks[1].done() && !s.tasks[2].is_active());
    assert_eq!(s.tasks[2].snooze_until(), Some(1_897_246_000_000));
    let pr = &s.prefs;
    assert!(pr.mode() == "tall" && pr.interval() == Interval::Daily && pr.daily_time() == "07:45" && pr.weekends());
    assert!(pr.start_hour() == 9 && pr.end_hour() == 18 && !pr.sound() && pr.on_top() && !pr.snap() && !pr.autostart());
    save(&p.file, &s).unwrap();
    // Same bytes back: same keys, same order, same formatting.
    assert_eq!(fs::read_to_string(&p.file).unwrap(), v1);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temporary files left behind");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn loading_is_forgiving() {
    let dir = temp_dir("load");
    let f = dir.join("reminders.json");
    assert_eq!(load(&f), State::default()); // no file yet
    // Missing settings are filled in; odd entries are tidied or dropped rather than breaking the app.
    fs::write(&f, "\u{feff}{\"tasks\":[{\"id\":7,\"title\":\"Seven\",\"done\":0},42,{\"title\":\"No id\",\"snoozeUntil\":\"2030-01-01T09:00:00Z\"}],\"prefs\":{\"interval\":30},\"extra\":true}").unwrap();
    let s = load(&f);
    assert_eq!(s.tasks.len(), 2);
    assert!(s.tasks[0].id() == "7" && s.tasks[0].is_active());
    assert!(s.tasks[1].id().len() == 8 && s.tasks[1].snooze_until() == Some(1_893_488_400_000));
    assert!(s.prefs.interval() == Interval::Minutes(30) && s.prefs.nudges() && s.prefs.start_hour() == 8);
    assert_eq!(s.to_value()["extra"], json!(true));
    // A damaged file is kept aside, never silently overwritten.
    fs::write(&f, "{ not json").unwrap();
    assert_eq!(load(&f), State::default());
    fs::write(&f, "[1,2]").unwrap();
    assert_eq!(load(&f), State::default());
    let kept = fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".corrupt-")).count();
    assert!(kept >= 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn inbox_round_trip() {
    let dir = temp_dir("inbox");
    let inbox = dir.join("inbox");
    assert!(pending_ops(&inbox).is_empty());
    queue_op(&inbox, &json!({ "op": "add", "task": { "title": "From Claude", "source": "claude" }, "position": "top" })).unwrap();
    fs::write(inbox.join("0-broken.json"), "{").unwrap();
    fs::write(inbox.join("half-written.tmp"), "{}").unwrap();
    let ops = pending_ops(&inbox);
    assert_eq!(ops.len(), 2);
    assert!(ops[0].1.is_none() && ops[1].1.as_ref().unwrap()["op"] == "add");
    // Many changes in the same millisecond still come out in the order they were made.
    let fresh = dir.join("order");
    for n in 0..200 {
        queue_op(&fresh, &json!({ "op": "prefs", "n": n })).unwrap();
    }
    let order: Vec<i64> = pending_ops(&fresh).iter().map(|(_, op)| op.as_ref().unwrap()["n"].as_i64().unwrap()).collect();
    assert_eq!(order, (0..200).collect::<Vec<_>>());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn plain_english_times() {
    let p = State::default().prefs;
    let now = to_ms(at(14, 10, 58)); // Mon 14 Dec 2026 10:58
    let read = |s: &str| {
        let r = crate::natural::parse(s, &p, now);
        (r.title, r.at.map(local), r.due.map(local), r.repeat)
    };
    let at_ = |s: &str| read(s).1;
    assert_eq!(read("call the bank at 3pm"), ("call the bank".into(), Some(at(14, 15, 0)), None, None));
    assert_eq!(at_("call the bank 3pm"), Some(at(14, 15, 0)));
    assert_eq!(at_("call the bank at 3:30 pm"), Some(at(14, 15, 30)));
    assert_eq!(at_("call the bank at 9"), Some(at(15, 9, 0))); // 9:00 has passed: tomorrow
    assert_eq!(at_("call at 15:45"), Some(at(14, 15, 45)));
    assert_eq!(at_("ring Sam tomorrow"), Some(at(15, 8, 0)));
    assert_eq!(at_("ring Sam tomorrow at 2pm"), Some(at(15, 14, 0)));
    assert_eq!(at_("ring Sam 2pm tomorrow"), Some(at(15, 14, 0)));
    assert_eq!(at_("ring Sam friday"), Some(at(18, 8, 0)));
    assert_eq!(at_("ring Sam on Friday."), Some(at(18, 8, 0)));
    assert_eq!(at_("ring Sam monday 9am"), Some(at(21, 9, 0))); // today is Monday and 9am has passed
    assert_eq!(at_("ring Sam monday 4pm"), Some(at(14, 16, 0)));
    assert_eq!(at_("ring Sam monday morning"), Some(at(21, 8, 0)));
    assert_eq!(at_("ring Sam this afternoon"), Some(at(14, 14, 0)));
    assert_eq!(at_("ring Sam next week"), Some(at(21, 8, 0)));
    assert_eq!(at_("ring Sam on fri"), Some(at(18, 8, 0)));
    assert_eq!(at_("ring Sam at noon"), Some(at(14, 12, 0)));
    assert_eq!(read("chase the quote in 2 hours").1, Some(local(now + 2 * 3_600_000)));
    assert_eq!(read("chase the quote in an hour").0, "chase the quote");
    assert_eq!(read("chase the quote in 30 mins").1, Some(local(now + 30 * 60_000)));
    assert_eq!(read("chase the quote in 2h").1, Some(local(now + 2 * 3_600_000)));
    // "by" means due, not hidden until then; no time means the end of the working day
    assert_eq!(read("VAT return by friday"), ("VAT return".into(), None, Some(at(18, 17, 0)), None));
    assert_eq!(read("VAT return by 4pm").2, Some(at(14, 16, 0)));
    assert_eq!(read("VAT return by friday 12pm").2, Some(at(18, 12, 0)));
    // repeats
    assert_eq!(read("water the ferns every day"), ("water the ferns".into(), None, None, Some("daily")));
    assert_eq!(read("stock report every monday 9am"), ("stock report".into(), Some(at(21, 9, 0)), None, Some("weekly")));
    assert_eq!(read("timesheet weekdays").3, Some("weekdays"));
    assert_eq!(read("timesheet every weekday at 4pm"), ("timesheet".into(), Some(at(14, 16, 0)), None, Some("weekdays")));
    assert_eq!(read("pay rent monthly").3, Some("monthly"));
    // left alone
    for s in ["move the 3pm meeting forward", "buy 9 trays", "tomorrow", "at 3pm", "sun cream", "check the mon report", "call 0800 123456", "morning", "plant in the evening sun"] {
        assert_eq!(read(s), (s.to_string(), None, None, None), "{s}");
    }
    // a time on its own (snooze menu, Claude)
    let when = |s: &str| resolve_when(&json!(s), &p, now).map(local);
    assert_eq!(when("monday morning"), Ok(at(21, 8, 0)));
    assert_eq!(when("this afternoon"), Ok(at(14, 14, 0)));
    assert_eq!(when("friday 3pm"), Ok(at(18, 15, 0)));
    assert_eq!(when("in 2 hours"), Ok(local(now + 2 * 3_600_000)));
    assert!(resolve_when(&json!("whenever"), &p, now).is_err());
}

#[test]
fn due_repeat_pause_and_tidying() {
    let mut s = State::default();
    let now = to_ms(at(14, 10, 58)); // Mon 14 Dec 2026 10:58
    // typed with a time: snoozed, title tidied
    let t = apply_op(&mut s, &json!({ "op": "add", "task": { "title": "call the bank at 3pm" }, "parse": true }), now).unwrap().unwrap();
    assert_eq!((t.title(), t.snooze_until().map(local)), ("call the bank", Some(at(14, 15, 0))));
    // without "parse" the text is kept as it is (Claude, or the user turned it off)
    let t = add(&mut s, "call the bank at 3pm", json!({}), now).unwrap();
    assert_eq!((t.title(), t.snooze_until()), ("call the bank at 3pm", None));

    // due: shows now, goes red and to the top once it passes
    let a = add(&mut s, "First", json!({}), now).unwrap();
    let vat = apply_op(&mut s, &json!({ "op": "add", "task": { "title": "VAT by 4pm" }, "parse": true }), now).unwrap().unwrap();
    assert!(vat.is_active() && vat.due().map(local) == Some(at(14, 16, 0)) && !vat.overdue(now));
    assert!(escalate_overdue(&mut s, now).is_empty());
    let late = to_ms(at(14, 16, 1));
    assert_eq!(escalate_overdue(&mut s, late).len(), 1);
    assert_eq!(titles(&s)[0], "VAT");
    assert!(escalate_overdue(&mut s, late + 60_000).is_empty(), "only once");
    apply_op(&mut s, &json!({ "op": "move", "id": "VAT", "to": "bottom" }), late).unwrap();
    assert!(escalate_overdue(&mut s, late + 120_000).is_empty(), "stays where it was dragged");
    // changing or clearing the due time
    apply_op(&mut s, &json!({ "op": "update", "id": "VAT", "due": "friday 12pm" }), late).unwrap();
    assert_eq!(s.tasks[find(&s, Some(&json!("VAT"))).unwrap()].due().map(local), Some(at(18, 12, 0)));
    apply_op(&mut s, &json!({ "op": "update", "id": "VAT", "due": null }), late).unwrap();
    assert_eq!(s.tasks[find(&s, Some(&json!("VAT"))).unwrap()].due(), None);

    // colour
    apply_op(&mut s, &json!({ "op": "update", "id": a.id(), "color": 2 }), now).unwrap();
    assert_eq!(s.tasks[find(&s, Some(&json!(a.id()))).unwrap()].0["color"], json!(2));
    apply_op(&mut s, &json!({ "op": "update", "id": a.id(), "color": 7 }), now).unwrap();
    assert_eq!(s.tasks[find(&s, Some(&json!(a.id()))).unwrap()].0["color"], json!(4));
    assert_eq!(s.tasks[find(&s, Some(&json!(a.id()))).unwrap()].0["colorSet"], json!(true));

    // repeating: ticking it brings it back next time round instead of finishing it
    let r = apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Stock report every monday 9am" }, "parse": true }), now).unwrap().unwrap();
    assert_eq!((r.repeat(), r.snooze_until().map(local)), (Some("weekly"), Some(at(21, 9, 0))));
    let monday = to_ms(at(21, 9, 30));
    wake_due(&mut s, monday);
    let r = apply_op(&mut s, &json!({ "op": "complete", "id": "Stock report" }), monday).unwrap().unwrap();
    assert!(!r.done());
    assert_eq!(r.snooze_until().map(local), Some(at(28, 9, 0)));
    let d = add(&mut s, "Timesheet", json!({ "repeat": "weekdays" }), now).unwrap();
    let fri = to_ms(at(18, 16, 0));
    let d = apply_op(&mut s, &json!({ "op": "complete", "id": d.id() }), fri).unwrap().unwrap();
    assert_eq!(d.snooze_until().map(local), Some(at(21, 8, 0)), "skips the weekend");
    let m = add(&mut s, "Pay rent", json!({ "repeat": "monthly", "due": "2026-12-31T12:00" }), now).unwrap();
    let m = apply_op(&mut s, &json!({ "op": "complete", "id": m.id() }), to_ms(at(31, 13, 0))).unwrap().unwrap();
    let jan31 = NaiveDate::from_ymd_opt(2027, 1, 31).unwrap();
    assert_eq!(m.due().map(local), Some(jan31.and_hms_opt(12, 0, 0).unwrap()));
    assert_eq!(m.snooze_until().map(local), Some(jan31.and_hms_opt(8, 0, 0).unwrap()));
    assert_eq!(local(next_occurrence("monthly", m.due().unwrap(), m.due().unwrap())).date(), NaiveDate::from_ymd_opt(2027, 2, 28).unwrap());
    apply_op(&mut s, &json!({ "op": "update", "id": m.id(), "repeat": null }), now).unwrap();
    assert_eq!(s.tasks[find(&s, Some(&json!(m.id()))).unwrap()].repeat(), None);
    assert!(apply_op(&mut s, &json!({ "op": "update", "id": m.id(), "repeat": "hourly" }), now).is_err());

    // pause pop-ups
    let p0 = s.prefs.clone();
    assert!(is_nudge_time(&p0, at(14, 11, 0)));
    apply_op(&mut s, &json!({ "op": "pause", "until": "1h" }), now).unwrap();
    assert!(s.prefs.paused(now) && !is_nudge_time(&s.prefs, at(14, 11, 0)) && is_nudge_time(&s.prefs, at(14, 12, 0)));
    assert_eq!(next_nudge(&s.prefs, at(14, 10, 58)), Some(at(14, 12, 0)));
    apply_op(&mut s, &json!({ "op": "pause", "until": "tomorrow" }), now).unwrap();
    assert_eq!(next_nudge(&s.prefs, at(14, 10, 58)), Some(at(15, 8, 0)));
    apply_op(&mut s, &json!({ "op": "pause", "until": null }), now).unwrap();
    assert!(!s.prefs.paused(now) && is_nudge_time(&s.prefs, at(14, 11, 0)));

    // completed reminders go a week after they were ticked
    let old = add(&mut s, "Old", json!({}), now).unwrap();
    let new = add(&mut s, "New", json!({}), now).unwrap();
    apply_op(&mut s, &json!({ "op": "complete", "id": old.id() }), now - 8 * 86_400_000).unwrap();
    apply_op(&mut s, &json!({ "op": "complete", "id": new.id() }), now - 86_400_000).unwrap();
    assert_eq!(clear_old_done(&mut s, now), 1);
    assert!(find(&s, Some(&json!(old.id()))).is_err() && find(&s, Some(&json!(new.id()))).is_ok());
    s.prefs.0.insert("autoClear".into(), json!(false));
    apply_op(&mut s, &json!({ "op": "complete", "id": new.id(), "done": false }), now).unwrap();
    apply_op(&mut s, &json!({ "op": "complete", "id": new.id() }), now - 9 * 86_400_000).unwrap();
    assert_eq!(clear_old_done(&mut s, now), 0);

    // all of it survives a save and load
    let back = State::parse(&s.to_value().to_string()).unwrap();
    assert_eq!(back, s);
}

#[test]
fn new_notes_take_the_least_used_colour() {
    let now = 1_800_000_000_000;
    let mk = |id: &str, c: i64, created: i64, extra: serde_json::Value| {
        let mut m = json!({ "id": id, "title": id, "source": "me", "color": c, "created": created, "done": false, "snoozeUntil": null });
        for (k, v) in extra.as_object().unwrap() { m[k] = v.clone(); }
        Task(m.as_object().unwrap().clone())
    };
    // empty board: yellow first
    assert_eq!(pick_colour(&[], now), 0);
    // green, yellow, pink in use: orange is the one missing
    let b = vec![mk("a", 1, 1, json!({})), mk("b", 0, 2, json!({})), mk("c", 3, 3, json!({}))];
    assert_eq!(pick_colour(&b, now), 2);
    // all four used once: the colour after the newest note's (pink → yellow)
    let mut b2 = b.clone(); b2.push(mk("d", 2, 2, json!({})));
    assert_eq!(pick_colour(&b2, now), 0);
    // done, urgent and Claude's blue notes don't count
    let b3 = vec![mk("a", 0, 1, json!({ "done": true })), mk("b", 0, 2, json!({ "urgent": true })), mk("c", 0, 3, json!({ "source": "claude" })), mk("d", 1, 4, json!({}))];
    assert_eq!(pick_colour(&b3, now), 2);
    // and adding a note uses it
    let mut st = State::default();
    st.tasks = b.clone();
    let t = apply_op(&mut st, &json!({ "op": "add", "task": { "title": "New" } }), now).unwrap().unwrap();
    assert_eq!(t.0["color"], json!(2));
}

#[test]
fn day_sections() {
    let mut s = State::default();
    let now = to_ms(at(16, 10, 0)); // Wed 16 Dec 2026 10:00
    let ids: Vec<String> = ["One", "Two", "Three", "Four"].iter().map(|t| add(&mut s, t, json!({}), now).unwrap().id().to_string()).collect();
    let before = s.to_value();
    let ahead = |s: &State, title: &str, now: i64| s.tasks.iter().find(|t| t.title() == title).unwrap().days_ahead(now);

    // Switching layout changes one setting and nothing else: the order and every note are as they were.
    apply_op(&mut s, &json!({ "op": "prefs", "prefs": { "layout": "days" } }), now).unwrap();
    assert_eq!(s.prefs.layout(), "days");
    assert_eq!(s.to_value()["tasks"], before["tasks"]);
    assert!(s.tasks.iter().all(|t| t.days_ahead(now) == 0), "everything starts in Today");
    assert_eq!(s.open_count(now), 4);

    // Dropped into Friday, between nothing: filed under Friday, same place in the one order.
    apply_op(&mut s, &json!({ "op": "place", "id": ids[1], "day": "2026-12-18" }), now).unwrap();
    assert_eq!(titles(&s), ["One", "Two", "Three", "Four"]);
    assert_eq!((ahead(&s, "Two", now), s.tasks[1].0["day"].as_str()), (2, Some("2026-12-18")));
    assert_eq!(s.open_count(now), 3, "the count is today's");
    // Dropped into Friday after "Two": only the dragged note moves.
    apply_op(&mut s, &json!({ "op": "place", "id": ids[0], "day": "2026-12-18", "after": ids[1] }), now).unwrap();
    assert_eq!(titles(&s), ["Two", "One", "Three", "Four"]);
    apply_op(&mut s, &json!({ "op": "place", "id": ids[3], "day": "tomorrow", "before": ids[1] }), now).unwrap();
    assert_eq!(titles(&s), ["Four", "Two", "One", "Three"]);
    assert_eq!(ahead(&s, "Four", now), 1);
    // Reordered inside a section (no day given): the day stays.
    apply_op(&mut s, &json!({ "op": "place", "id": ids[1], "after": ids[0] }), now).unwrap();
    assert_eq!((titles(&s), ahead(&s, "Two", now)), (vec!["Four", "One", "Two", "Three"], 2));
    // Back to Today: the day is cleared, not set to today's date.
    apply_op(&mut s, &json!({ "op": "place", "id": ids[3], "day": null }), now).unwrap();
    assert!(!s.tasks[0].0.contains_key("day"));
    assert!(apply_op(&mut s, &json!({ "op": "place", "id": ids[3], "day": "someday maybe" }), now).unwrap_err().contains("Couldn't understand the day"));

    // The days roll over: Friday's notes are tomorrow's on Thursday, today's on Friday, and still today's after.
    let day = 86_400_000;
    assert_eq!((ahead(&s, "One", now + day), ahead(&s, "One", now + 2 * day), ahead(&s, "One", now + 5 * day)), (1, 0, 0));
    assert_eq!((s.open_count(now), s.open_count(now + 2 * day)), (2, 4));
    // In the other layouts the count is every open note.
    assert_eq!(State { prefs: with(&s.prefs, json!({ "layout": "list" })), ..s.clone() }.open_count(now), 4);

    // An overdue note is today's whatever its day; a deadline alone doesn't file it anywhere.
    apply_op(&mut s, &json!({ "op": "update", "id": ids[0], "due": "2026-12-16T09:00" }), now).unwrap();
    assert_eq!(ahead(&s, "One", now), 0);
    apply_op(&mut s, &json!({ "op": "update", "id": ids[0], "due": "2026-12-19T09:00" }), now).unwrap();
    assert_eq!(ahead(&s, "One", now), 2);
    apply_op(&mut s, &json!({ "op": "update", "id": ids[0], "due": null, "day": "none" }), now).unwrap();
    assert_eq!(ahead(&s, "One", now), 0);

    // Snoozing hides it as ever; it comes back to Today, at the top.
    apply_op(&mut s, &json!({ "op": "snooze", "id": ids[1], "until": "tomorrow" }), now).unwrap();
    assert_eq!(s.tasks.iter().find(|t| t.id() == ids[1]).unwrap().0["day"], "2026-12-18");
    let woke = wake_due(&mut s, now + day);
    assert_eq!((woke.len(), s.tasks[0].title(), s.tasks[0].0.contains_key("day")), (1, "Two", false));

    // Typed in the box. A day alone files it under that day, in sight; with a time it waits as before.
    let p = s.prefs.clone();
    let read = |t: &str| crate::natural::parse(t, &p, now);
    assert_eq!((read("Ring Sam thursday").day.as_deref(), read("Ring Sam thursday").at, read("Ring Sam thursday").title.as_str()), (Some("2026-12-17"), None, "Ring Sam"));
    assert_eq!(read("Order compost tomorrow").day.as_deref(), Some("2026-12-17"));
    assert_eq!(read("Stock take on fri").day.as_deref(), Some("2026-12-18"));
    assert_eq!(read("Plan the show next week").day.as_deref(), Some("2026-12-23"));
    assert_eq!(read("Bins wednesday").day.as_deref(), Some("2026-12-23"), "today's name means a week on");
    assert_eq!(read("Lunch today").day.as_deref(), Some("2026-12-16"));
    for timed in ["Ring Sam thursday 3pm", "Chase quote in 2 hours", "Call at 3pm", "Bins every thursday", "Tidy tomorrow morning"] {
        let r = read(timed);
        assert!(r.day.is_none() && r.at.is_some(), "{timed}: {r:?}");
    }
    let r = read("VAT by friday");
    assert!(r.day.is_none() && r.at.is_none() && r.due.is_some());
    // ...and in the other layouts a day alone still snoozes.
    let list = with(&p, json!({ "layout": "list" }));
    let r = crate::natural::parse("Ring Sam thursday", &list, now);
    assert_eq!((r.day, r.at), (None, Some(to_ms(at(17, 8, 0)))));
    let t = apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Ring Sam thursday" }, "parse": true }), now).unwrap().unwrap();
    assert_eq!((t.title(), t.0["day"].as_str(), t.snooze_until(), t.is_active()), ("Ring Sam", Some("2026-12-17"), None, true));
    // The box can be aimed at a day; words in the text win over it.
    let t = apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Aimed", "day": "2026-12-19" }, "parse": true }), now).unwrap().unwrap();
    assert_eq!(t.0["day"], "2026-12-19");
    let t = apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Aimed tomorrow", "day": "2026-12-19" }, "parse": true }), now).unwrap().unwrap();
    assert_eq!(t.0["day"], "2026-12-17");
    let n = s.tasks.len();
    assert!(apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Bad day", "day": "blursday" } }), now).is_err());
    assert_eq!(s.tasks.len(), n, "a bad day adds nothing");

    // Days for Claude, by name.
    let d = |v: &str| resolve_day(&json!(v), &p, now).unwrap().map(|d| d.to_string());
    assert_eq!((d("today"), d("Tomorrow"), d("thursday"), d("fri"), d("2027-01-04")), (Some("2026-12-16".into()), Some("2026-12-17".into()), Some("2026-12-17".into()), Some("2026-12-18".into()), Some("2027-01-04".into())));
    assert_eq!((d("later"), d("next week"), d("none"), d("")), (Some("2026-12-23".into()), Some("2026-12-23".into()), None, None));
    assert_eq!(d("friday 3pm"), Some("2026-12-18".into()));

    // A file with an odd day still loads; the note is today's.
    let odd = State::parse(r#"{"tasks":[{"id":"a","title":"Odd","day":"soon"},{"id":"b","title":"Past","day":"2020-01-01"},{"id":"c","title":"Num","day":7}],"prefs":{"layout":"days"}}"#).unwrap();
    assert!(odd.tasks.iter().all(|t| t.days_ahead(now) == 0));
    assert_eq!(odd.to_value()["tasks"][0]["day"], "soon", "kept as found");
}

#[test]
fn custom_sections() {
    let mut s = State::default();
    let now = to_ms(at(16, 10, 0));
    let ids: Vec<String> = ["One", "Two", "Three"].iter().map(|t| add(&mut s, t, json!({}), now).unwrap().id().to_string()).collect();
    let tasks_before = s.to_value()["tasks"].clone();
    let names = |s: &State| s.prefs.sections().iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    let in_section = |s: &State, name: &str| -> Vec<String> {
        let list = s.prefs.sections();
        s.active().filter(|t| list[s.section_index(t, &list)].name == name).map(|t| t.title().to_string()).collect()
    };
    let sec = |s: &mut State, v: Value| apply_op(s, &v, now);

    // Switched on: one section holding everything; the notes themselves are untouched.
    apply_op(&mut s, &json!({ "op": "prefs", "prefs": { "layout": "custom" } }), now).unwrap();
    assert_eq!(names(&s), ["To do"]);
    assert_eq!(s.to_value()["tasks"], tasks_before);
    assert_eq!(in_section(&s, "To do"), ["One", "Two", "Three"]);
    assert_eq!(s.open_count(now), 3);

    sec(&mut s, json!({ "op": "section", "action": "add", "id": "sec00001", "name": "  Garden   show " })).unwrap();
    sec(&mut s, json!({ "op": "section", "action": "add", "name": "Office" })).unwrap();
    assert_eq!(names(&s), ["To do", "Garden show", "Office"]);
    assert!(sec(&mut s, json!({ "op": "section", "action": "add", "name": "office" })).unwrap_err().contains("already a section"));
    assert!(sec(&mut s, json!({ "op": "section", "action": "add", "name": "  " })).unwrap_err().contains("needs a name"));
    sec(&mut s, json!({ "op": "section", "action": "add", "id": "sec00001", "name": "Again" })).unwrap();
    assert_eq!(names(&s).len(), 3, "a replayed add changes nothing");
    sec(&mut s, json!({ "op": "section", "action": "add", "name": "Home", "after": "To do" })).unwrap();
    assert_eq!(names(&s), ["To do", "Home", "Garden show", "Office"]);

    // Dropped into a section, by id; by name too (as Claude does), and a new name makes the section.
    apply_op(&mut s, &json!({ "op": "place", "id": ids[0], "section": "sec00001" }), now).unwrap();
    apply_op(&mut s, &json!({ "op": "update", "id": ids[2], "section": "garden SHOW" }), now).unwrap();
    assert_eq!(in_section(&s, "Garden show"), ["One", "Three"]);
    apply_op(&mut s, &json!({ "op": "place", "id": ids[2], "before": ids[0] }), now).unwrap();
    assert_eq!((in_section(&s, "Garden show"), titles(&s)), (vec!["Three".to_string(), "One".into()], vec!["Three", "One", "Two"]));
    let t = apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Stamps", "section": "Errands" } }), now).unwrap().unwrap();
    assert_eq!(names(&s), ["To do", "Home", "Garden show", "Office", "Errands"]);
    assert_eq!(t.section(), s.prefs.sections()[4].id);

    let n = s.tasks.len();
    assert!(apply_op(&mut s, &json!({ "op": "add", "task": { "title": "Nowhere", "section": "   " } }), now).is_err());
    assert_eq!(s.tasks.len(), n, "a section with no name adds nothing");

    // Rename, move, fold away.
    sec(&mut s, json!({ "op": "section", "action": "rename", "id": "Errands", "name": "Out and about" })).unwrap();
    assert!(sec(&mut s, json!({ "op": "section", "action": "rename", "id": "Office", "name": "HOME" })).unwrap_err().contains("already"));
    sec(&mut s, json!({ "op": "section", "action": "rename", "id": "Office", "name": "office" })).unwrap(); // its own name, recased
    sec(&mut s, json!({ "op": "section", "action": "collapse", "id": "sec00001", "collapsed": true })).unwrap();
    assert!(s.prefs.sections()[2].collapsed);
    // Moving the first section takes the notes that were in it by default along.
    sec(&mut s, json!({ "op": "section", "action": "move", "id": "To do", "to": "down" })).unwrap();
    assert_eq!(names(&s), ["Home", "To do", "Garden show", "office", "Out and about"]);
    assert_eq!((in_section(&s, "To do"), in_section(&s, "Home")), (vec!["Two".to_string()], vec![]));
    sec(&mut s, json!({ "op": "section", "action": "move", "id": "To do", "to": "top" })).unwrap();
    assert!(sec(&mut s, json!({ "op": "section", "action": "move", "id": "nope", "to": "up" })).is_err());

    // Deleting a section moves its notes to the first one; nothing is lost.
    sec(&mut s, json!({ "op": "section", "action": "delete", "id": "sec00001" })).unwrap();
    assert_eq!(names(&s), ["To do", "Home", "office", "Out and about"]);
    assert_eq!(in_section(&s, "To do"), ["Three", "One", "Two"]);
    assert_eq!(s.active_count(), 4);
    // Deleting the first: the next becomes first and takes them.
    sec(&mut s, json!({ "op": "section", "action": "delete", "id": "To do" })).unwrap();
    assert_eq!(in_section(&s, "Home"), ["Three", "One", "Two"]);
    sec(&mut s, json!({ "op": "section", "action": "delete", "id": "office" })).unwrap();
    sec(&mut s, json!({ "op": "section", "action": "delete", "id": "Out and about" })).unwrap();
    assert_eq!(in_section(&s, "Home"), ["Three", "One", "Two", "Stamps"]);
    assert!(sec(&mut s, json!({ "op": "section", "action": "delete", "id": "Home" })).unwrap_err().contains("last section"));

    // Back to one list: the order is the one order, and the sections wait for next time.
    apply_op(&mut s, &json!({ "op": "prefs", "prefs": { "layout": "list" } }), now).unwrap();
    assert_eq!((titles(&s), names(&s)), (vec!["Three", "One", "Two", "Stamps"], vec!["Home".to_string()]));

    // Sections written by a newer version keep their extra fields; a section with no id is ignored.
    let newer = r#"{"tasks":[{"id":"a","title":"A","section":"gone"}],"prefs":{"layout":"custom","sections":[{"id":"s1","name":"First","icon":"leaf"},{"name":"no id"},{"id":"s2","name":"Second"}]}}"#;
    let mut n = State::parse(newer).unwrap();
    assert_eq!(n.section_index(&n.tasks[0], &n.prefs.sections()), 0, "an unknown section means the first");
    apply_op(&mut n, &json!({ "op": "section", "action": "rename", "id": "s1", "name": "Primary" }), now).unwrap();
    assert_eq!(n.to_value()["prefs"]["sections"], json!([{ "id": "s1", "name": "Primary", "icon": "leaf" }, { "id": "s2", "name": "Second" }]));
}

#[test]
fn a_file_without_sections_is_written_back_as_it_was() {
    let raw = r#"{"version":1,"tasks":[{"id":"3fa9c1d2","title":"Call the bank","note":"Today 3pm","urgent":true,"source":"claude","color":2,"created":1,"done":false,"snoozeUntil":null,"extra":{"kept":true}}],"prefs":{"mode":"corner","nudges":true,"interval":60,"dailyTime":"09:00","weekends":false,"startHour":8,"endHour":17,"sound":true,"onTop":false,"snap":true,"future":"kept"}}"#;
    let mut s = State::parse(raw).unwrap();
    let now = to_ms(at(16, 10, 0));
    assert_eq!(s.prefs.layout(), "list");
    wake_due(&mut s, now);
    escalate_overdue(&mut s, now);
    assert_eq!(s.to_value(), serde_json::from_str::<Value>(raw).unwrap());
    // Through every layout and back: the notes are untouched; the only additions are the two settings.
    for layout in ["days", "custom", "list"] {
        apply_op(&mut s, &json!({ "op": "prefs", "prefs": { "layout": layout } }), now).unwrap();
    }
    let (mut after, before) = (s.to_value(), serde_json::from_str::<Value>(raw).unwrap());
    assert_eq!(after["tasks"], before["tasks"]);
    let p = after["prefs"].as_object_mut().unwrap();
    assert_eq!(p.remove("layout"), Some(json!("list")));
    assert_eq!(p.remove("sections").unwrap()[0]["name"], "To do");
    assert_eq!(after["prefs"], before["prefs"]);
}
