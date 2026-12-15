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
    fs::remove_dir_all(dir).unwrap();
}
