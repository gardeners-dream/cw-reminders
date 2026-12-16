//! Drives the real executable in `--mcp` mode over stdin/stdout, the way Claude does.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use sticky_reminders::core;

struct Server {
    child: Child,
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
    id: i64,
}
impl Server {
    fn start(dir: &std::path::Path) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sticky-reminders"))
            .arg("--mcp")
            .env("STICKY_REMINDERS_DIR", dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (stdin, out) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        Server { child, stdin, out, id: 0 }
    }
    fn raw(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").unwrap();
    }
    fn read(&mut self) -> Value {
        let mut l = String::new();
        self.out.read_line(&mut l).unwrap();
        serde_json::from_str(&l).unwrap()
    }
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.raw(&json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params }).to_string());
        let r = self.read();
        assert_eq!(r["id"], self.id);
        r
    }
    fn call(&mut self, name: &str, args: Value) -> (String, bool) {
        let r = self.rpc("tools/call", json!({ "name": name, "arguments": args }));
        (r["result"]["content"][0]["text"].as_str().unwrap().to_string(), r["result"]["isError"] == true)
    }
}

#[test]
fn claude_can_manage_reminders() {
    let dir = std::env::temp_dir().join(format!("sr-mcp-{}", core::new_id()));
    let p = core::paths(dir.clone());
    let mut st = core::State::default();
    core::apply_op(&mut st, &json!({ "op": "add", "task": { "title": "Existing task" } }), core::now_ms()).unwrap();
    core::save(&p.file, &st).unwrap();
    let saved = std::fs::read(&p.file).unwrap();

    let mut srv = Server::start(&dir);
    let init = srv.rpc("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }));
    assert_eq!(init["result"]["serverInfo"]["name"], "sticky-reminders");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    srv.raw(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#); // no reply expected
    assert_eq!(srv.rpc("ping", json!({}))["result"], json!({}));

    // Same seven tools, names and required fields as before.
    let tl = srv.rpc("tools/list", json!({}));
    let tools = tl["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["add_reminder", "list_reminders", "complete_reminder", "snooze_reminder", "update_reminder", "move_reminder", "delete_reminder"]);
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["title"]));
    assert_eq!(tools[0]["inputSchema"]["properties"]["position"]["enum"], json!(["top", "bottom"]));
    assert_eq!(tools[3]["inputSchema"]["required"], json!(["id", "until"]));

    let (t, _) = srv.call("add_reminder", json!({ "title": "Call the accountant", "note": "Today 3pm", "urgent": true }));
    assert!(t.starts_with("Added [") && t.contains("] \"Call the accountant\".") && t.contains("within a few seconds"), "{t}");
    let (t, _) = srv.call("add_reminder", json!({ "title": "Later thing", "remind_at": "1h" }));
    assert!(t.contains("appearing"), "{t}");
    let (t, err) = srv.call("add_reminder", json!({ "title": "Bad time", "remind_at": "whenever" }));
    assert!(err && t.contains("Couldn't understand"), "{t}");
    // Deadlines and repeats, in plain English.
    let (t, err) = srv.call("add_reminder", json!({ "title": "VAT return", "due": "friday 5pm", "repeat": "monthly" }));
    assert!(!err && t.contains(", due ") && t.contains(", repeating monthly."), "{t}");
    let (t, err) = srv.call("add_reminder", json!({ "title": "Bad repeat", "repeat": "hourly" }));
    assert!(err && t.contains("Unknown repeat"), "{t}");
    let (t, _) = srv.call("list_reminders", json!({}));
    assert!(t.contains("VAT return · added by Claude · due ") && t.contains(" · repeats monthly"), "{t}");
    let (t, err) = srv.call("update_reminder", json!({ "id": "VAT", "due": "none", "repeat": "none" }));
    assert!(!err, "{t}");
    let (t, _) = srv.call("delete_reminder", json!({ "id": "VAT" }));
    assert_eq!(t, "Deleted \"VAT return\".");
    let vat_ops = 3;
    let (txt, _) = srv.call("list_reminders", json!({}));
    assert!(txt.starts_with("To do:\n1. ["), "{txt}");
    assert!(txt.find("Call the accountant").unwrap() < txt.find("Existing task").unwrap(), "Claude adds go on top");
    assert!(txt.contains("Call the accountant · urgent · Today 3pm · added by Claude"), "{txt}");
    assert!(txt.contains("\n\nSnoozed:\n[") && txt.contains("Later thing · added by Claude · snoozed until "), "{txt}");
    let (t, _) = srv.call("complete_reminder", json!({ "id": "existing" }));
    assert_eq!(t, "Completed \"Existing task\".");
    let (t, _) = srv.call("snooze_reminder", json!({ "id": "accountant", "until": "tomorrow" }));
    assert!(t.starts_with("Snoozed \"Call the accountant\" until "), "{t}");
    let (t, err) = srv.call("complete_reminder", json!({ "id": "nope" }));
    assert!(err && t.contains("No reminder matches"), "{t}");
    assert_eq!(core::pending_ops(&p.inbox).len(), 4 + vat_ops, "changes queued for the app");
    let (t, _) = srv.call("update_reminder", json!({ "id": "later", "title": "Later thing, renamed", "urgent": true }));
    assert_eq!(t, "Updated \"Later thing\".");
    let (t, _) = srv.call("complete_reminder", json!({ "id": "existing", "undo": true }));
    assert_eq!(t, "Re-opened \"Existing task\".");
    let (t, _) = srv.call("move_reminder", json!({ "id": "existing", "to": "top" }));
    assert_eq!(t, "Moved \"Existing task\" to top.");
    let (t, _) = srv.call("delete_reminder", json!({ "id": "renamed" }));
    assert_eq!(t, "Deleted \"Later thing, renamed\".");
    let (t, _) = srv.call("list_reminders", json!({ "include_done": true }));
    assert!(t.contains("Existing task") && !t.contains("Later thing") && t.contains("Snoozed:"), "{t}");

    // Days and sections: optional, kept whatever the layout, and the answer says when they don't show yet.
    assert!(tools[0]["inputSchema"]["properties"]["day"].is_object() && tools[4]["inputSchema"]["properties"]["section"].is_object());
    assert_eq!(tools[4]["inputSchema"]["required"], json!(["id"]));
    let (t, err) = srv.call("add_reminder", json!({ "title": "Book the van", "day": "tomorrow" }));
    assert!(!err && t.contains("\"Book the van\", under ") && t.contains("shows once the user picks the Days layout"), "{t}");
    let (t, err) = srv.call("add_reminder", json!({ "title": "Nope", "day": "blursday" }));
    assert!(err && t.contains("Couldn't understand the day"), "{t}");
    let (t, err) = srv.call("update_reminder", json!({ "id": "van", "section": "Deliveries" }));
    assert!(!err && t.starts_with("Updated \"Book the van\", in Deliveries.") && t.contains("Sections layout"), "{t}");
    let (t, _) = srv.call("list_reminders", json!({}));
    assert!(t.starts_with("To do:\n1. ["), "one list unless a layout is on: {t}");

    // The reminders file itself is never touched by the server...
    assert_eq!(std::fs::read(&p.file).unwrap(), saved);
    // ...the app applies the inbox the same way:
    let mut s = core::load(&p.file);
    for (_, op) in core::pending_ops(&p.inbox) {
        let op = op.unwrap();
        core::apply_op(&mut s, &op, core::now_ms()).unwrap_or_else(|e| panic!("{op}: {e}"));
    }
    assert_eq!(s.tasks.len(), 3);
    assert!(s.tasks.iter().any(|t| t.title() == "Existing task" && !t.done()));
    assert!(s.tasks.iter().any(|t| t.title() == "Call the accountant" && t.snooze_until().is_some() && t.urgent() && t.source() == "claude"));

    let van = s.tasks.iter().find(|t| t.title() == "Book the van").unwrap();
    assert_eq!(van.days_ahead(core::now_ms()), 1);
    assert_eq!(s.prefs.sections().iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["To do", "Deliveries"]);
    assert_eq!(van.section(), s.prefs.sections()[1].id);

    // With a layout switched on in the app, the list is grouped under its headings.
    // (The app has applied the changes above and emptied the inbox.)
    std::fs::remove_dir_all(&p.inbox).unwrap();
    core::apply_op(&mut s, &json!({ "op": "prefs", "prefs": { "layout": "days" } }), core::now_ms()).unwrap();
    core::save(&p.file, &s).unwrap();
    let (t, _) = srv.call("list_reminders", json!({}));
    assert!(t.starts_with("Laid out by day.\n\nToday:\n") && t.contains("\n\nTomorrow (") && t.contains("Book the van"), "{t}");
    assert!(t.find("Existing task").unwrap() < t.find("Tomorrow (").unwrap() && t.find("Tomorrow (").unwrap() < t.find("Book the van").unwrap(), "{t}");
    let (t, err) = srv.call("update_reminder", json!({ "id": "van", "day": "none" }));
    assert!(!err && t == "Updated \"Book the van\", under Today.", "{t}");
    let (t, err) = srv.call("add_reminder", json!({ "title": "Far off", "day": "2031-03-04" }));
    assert!(!err && t.contains(", under Tuesday 4 Mar.") && !t.contains("shows once"), "{t}");
    let (t, _) = srv.call("list_reminders", json!({}));
    assert!(!t.contains("Tomorrow (") && t.contains("\n\nLater:\n") && t.contains("Far off · added by Claude · filed under Tue 4 Mar"), "{t}");
    core::apply_op(&mut s, &json!({ "op": "prefs", "prefs": { "layout": "custom" } }), core::now_ms()).unwrap();
    core::save(&p.file, &s).unwrap();
    let (t, _) = srv.call("list_reminders", json!({}));
    assert!(t.starts_with("Laid out in sections.\n\nTo do:\n") && t.contains("\n\nDeliveries:\n") && t.find("Deliveries:").unwrap() < t.find("Book the van").unwrap(), "{t}");
    let (t, err) = srv.call("add_reminder", json!({ "title": "Seed order", "section": "deliveries", "position": "bottom" }));
    assert!(!err && t.contains(", in Deliveries.") && !t.contains("shows once"), "{t}");
    let (t, _) = srv.call("list_reminders", json!({}));
    assert!(t.find("Book the van").unwrap() < t.find("Seed order").unwrap() && t.find("Deliveries:").unwrap() < t.find("Seed order").unwrap(), "{t}");

    // Protocol edges: unknown method, bad JSON, a batch.
    assert_eq!(srv.rpc("nope/method", json!({}))["error"]["code"], -32601);
    srv.raw("{ not json");
    assert_eq!(srv.read()["error"]["code"], -32700);
    srv.raw(r#"[{"jsonrpc":"2.0","id":"a","method":"ping"},{"jsonrpc":"2.0","id":"b","method":"prompts/list"}]"#);
    assert_eq!(srv.read()["id"], "a");
    assert_eq!(srv.read()["result"]["prompts"], json!([]));

    // Closing stdin ends the server.
    drop(srv.stdin);
    assert!(srv.child.wait().unwrap().success());
    std::fs::remove_dir_all(dir).unwrap();
}
