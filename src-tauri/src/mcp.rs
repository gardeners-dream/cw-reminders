//! MCP server: lets Claude add, list, complete and snooze reminders.
//! Speaks MCP (JSON-RPC 2.0, one message per line) on stdin/stdout.
//! Run as `sticky-reminders.exe --mcp`; nothing else needs installing.
//!
//! Changes are never written to reminders.json from here. Each one is dropped
//! in the inbox folder as a small file, which the app applies within seconds
//! (or when it next opens).

use crate::core::{self, Paths, Res, State, Task};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const ARRIVE: &str = " It will show in Sticky Reminders within a few seconds (or when the app next opens).";
const INSTRUCTIONS: &str = "Manages the user's Sticky Reminders desktop app. Use add_reminder when the user says \"remind me to…\". Times are the user's local time.";

/// Current state = saved file + changes still waiting in the inbox.
fn current(p: &Paths) -> State {
    let mut s = core::load(&p.file);
    let now = core::now_ms();
    for (_, op) in core::pending_ops(&p.inbox) {
        if let Some(op) = op {
            let _ = core::apply_op(&mut s, &op, now);
        }
    }
    core::wake_due(&mut s, now);
    s
}

/// "Mon 14 Dec, 15:30"
fn fmt(ms: i64) -> String {
    core::local(ms).format("%a %-d %b, %H:%M").to_string()
}

fn line(t: &Task, number: Option<usize>) -> String {
    let mut out = match number {
        Some(i) => format!("{}. [{}] {}", i + 1, t.id(), t.title()),
        None => format!("[{}] {}", t.id(), t.title()),
    };
    let mut part = |s: String| {
        out.push_str(" · ");
        out.push_str(&s);
    };
    if t.urgent() {
        part("urgent".into());
    }
    if !t.note().is_empty() {
        part(t.note().into());
    }
    if t.source() == "claude" {
        part("added by Claude".into());
    }
    if let Some(d) = t.due() {
        part(format!("{} {}", if t.overdue(core::now_ms()) { "OVERDUE, was due" } else { "due" }, fmt(d)));
    }
    if let Some(r) = t.repeat() {
        part(format!("repeats {r}"));
    }
    if let Some(u) = t.snooze_until() {
        part(format!("snoozed until {}", fmt(u)));
    }
    if t.done() {
        part("done".into());
    }
    out
}

pub fn tools() -> Value {
    json!([
        { "name": "add_reminder", "description": "Add a reminder to the user's Sticky Reminders desktop app. Use remind_at to make it appear later (it stays hidden until then, then pops up).",
          "inputSchema": { "type": "object", "properties": {
            "title": { "type": "string", "description": "What to do, short and specific" },
            "note": { "type": "string", "description": "Optional short detail, e.g. \"Today 3pm\" or \"before Friday\"" },
            "urgent": { "type": "boolean", "description": "Mark as urgent (red note)" },
            "remind_at": { "type": "string", "description": "Optional: when it should appear (hidden until then). \"HH:MM\" (today, or tomorrow if passed), \"1h\", \"tomorrow\", \"week\", \"friday 3pm\", \"monday morning\", \"in 2 hours\", or ISO 8601 local date-time" },
            "due": { "type": "string", "description": "Optional deadline, same formats as remind_at. The reminder shows now and turns red and moves to the top when it is overdue." },
            "repeat": { "type": "string", "enum": ["daily", "weekdays", "weekly", "monthly"], "description": "Optional: make it recurring. Ticking it off brings it back next time round (weekly/monthly follow remind_at's or due's day; time of day follows them too)." },
            "position": { "type": "string", "enum": ["top", "bottom"], "description": "Where in the list. Default top." } },
            "required": ["title"] } },
        { "name": "list_reminders", "description": "List the user's reminders in priority order, with ids.",
          "inputSchema": { "type": "object", "properties": { "include_done": { "type": "boolean", "description": "Also list completed reminders" } } } },
        { "name": "complete_reminder", "description": "Mark a reminder as done. id can be the id or a unique part of the title.",
          "inputSchema": { "type": "object", "properties": { "id": { "type": "string" }, "undo": { "type": "boolean", "description": "Re-open a completed reminder instead" } }, "required": ["id"] } },
        { "name": "snooze_reminder", "description": "Hide a reminder until a time, when it comes back to the top.",
          "inputSchema": { "type": "object", "properties": { "id": { "type": "string" }, "until": { "type": "string", "description": "\"1h\", \"tomorrow\" (8am), \"week\" (8am in 7 days), \"HH:MM\" or ISO 8601 local date-time" } }, "required": ["id", "until"] } },
        { "name": "update_reminder", "description": "Change a reminder's title, note, urgency, deadline or repeat.",
          "inputSchema": { "type": "object", "properties": { "id": { "type": "string" }, "title": { "type": "string" }, "note": { "type": "string" }, "urgent": { "type": "boolean" },
            "due": { "type": "string", "description": "New deadline (same formats as add_reminder), or \"none\" to remove it" },
            "repeat": { "type": "string", "enum": ["daily", "weekdays", "weekly", "monthly", "none"] } }, "required": ["id"] } },
        { "name": "move_reminder", "description": "Reprioritise: move an open reminder to \"top\", \"bottom\", \"up\", \"down\" or a 1-based position.",
          "inputSchema": { "type": "object", "properties": { "id": { "type": "string" }, "to": { "type": "string" } }, "required": ["id", "to"] } },
        { "name": "delete_reminder", "description": "Delete a reminder permanently. Prefer complete_reminder unless the user asks to delete.",
          "inputSchema": { "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"] } }
    ])
}

/// Run one tool. The change is checked against the current state first, so
/// Claude hears about a mistake straight away, then queued for the app.
pub fn call(p: &Paths, name: &str, a: &Value) -> Res<String> {
    let s = current(p);
    let now = core::now_ms();
    let send = |op: Value| -> Res<Option<Task>> {
        let t = core::apply_op(&mut s.clone(), &op, now)?;
        core::queue_op(&p.inbox, &op).map_err(|e| format!("Couldn't save the change: {e}"))?;
        Ok(t)
    };
    let found = || core::find(&s, a.get("id")).map(|i| &s.tasks[i]);
    let on = |k: &str| core::truthy(a.get(k));
    match name {
        "add_reminder" => {
            let mut task = json!({ "id": core::new_id(), "title": a.get("title"), "note": a.get("note"), "urgent": a.get("urgent"), "source": "claude" });
            if on("remind_at") {
                task["snoozeUntil"] = json!(core::resolve_when(&a["remind_at"], &s.prefs, now)?);
            }
            if on("due") {
                task["due"] = json!(core::resolve_when(&a["due"], &s.prefs, now)?);
            }
            if on("repeat") {
                task["repeat"] = a["repeat"].clone();
            }
            let position = if a.get("position").and_then(Value::as_str) == Some("bottom") { "bottom" } else { "top" };
            let t = send(json!({ "op": "add", "task": task, "position": position }))?.ok_or("Nothing was added")?;
            let mut when = t.snooze_until().map_or(String::new(), |u| format!(", appearing {}", fmt(u)));
            if let Some(d) = t.due() {
                when += &format!(", due {}", fmt(d));
            }
            if let Some(r) = t.repeat() {
                when += &format!(", repeating {r}");
            }
            when.push('.');
            Ok(format!("Added [{}] \"{}\"{when}{ARRIVE}", t.id(), t.title()))
        }
        "list_reminders" => {
            let open: Vec<String> = s.active().enumerate().map(|(i, t)| line(t, Some(i))).collect();
            let list = |keep: fn(&Task) -> bool| s.tasks.iter().filter(|t| keep(t)).map(|t| line(t, None)).collect::<Vec<_>>();
            let snoozed = list(|t| !t.done() && t.snooze_until().is_some());
            let done = list(|t| t.done());
            let mut out = if open.is_empty() { "Nothing open.".to_string() } else { format!("To do:\n{}", open.join("\n")) };
            if !snoozed.is_empty() {
                out += &format!("\n\nSnoozed:\n{}", snoozed.join("\n"));
            }
            if on("include_done") && !done.is_empty() {
                out += &format!("\n\nDone:\n{}", done.join("\n"));
            }
            Ok(out)
        }
        "complete_reminder" => {
            let t = found()?;
            let after = send(json!({ "op": "complete", "id": t.id(), "done": !on("undo") }))?;
            if let Some(next) = after.filter(|t| !on("undo") && !t.done()).and_then(|t| t.snooze_until()) {
                return Ok(format!("Completed \"{}\". It repeats, so it comes back {}.", t.title(), fmt(next)));
            }
            Ok(format!("{} \"{}\".", if on("undo") { "Re-opened" } else { "Completed" }, t.title()))
        }
        "snooze_reminder" => {
            let t = found()?;
            let until = core::resolve_when(a.get("until").unwrap_or(&Value::Null), &s.prefs, now)?;
            send(json!({ "op": "snooze", "id": t.id(), "until": until }))?;
            Ok(format!("Snoozed \"{}\" until {}.", t.title(), fmt(until)))
        }
        "update_reminder" => {
            let t = found()?;
            let mut op = json!({ "op": "update", "id": t.id() });
            for k in ["title", "note", "urgent"] {
                if let Some(v) = a.get(k).filter(|v| !v.is_null()) {
                    op[k] = v.clone();
                }
            }
            // "none" (or null) removes them.
            for k in ["due", "repeat"] {
                if let Some(v) = a.get(k) {
                    let off = !core::truthy(Some(v)) || matches!(core::text(Some(v)).trim().to_lowercase().as_str(), "none" | "off" | "never");
                    op[k] = if off { Value::Null } else { v.clone() };
                }
            }
            send(op)?;
            Ok(format!("Updated \"{}\".", t.title()))
        }
        "move_reminder" => {
            let t = found()?;
            send(json!({ "op": "move", "id": t.id(), "to": a.get("to") }))?;
            Ok(format!("Moved \"{}\" to {}.", t.title(), core::text(a.get("to"))))
        }
        "delete_reminder" => {
            let t = found()?;
            send(json!({ "op": "delete", "id": t.id() }))?;
            Ok(format!("Deleted \"{}\".", t.title()))
        }
        other => Err(format!("Unknown tool {other}")),
    }
}

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}
fn error(id: &Value, code: i64, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Answer one JSON-RPC message. Notifications (no id) get no answer.
pub fn handle(p: &Paths, msg: &Value) -> Option<Value> {
    let id = msg.get("id").filter(|v| !v.is_null())?;
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let none = json!({});
    let params = msg.get("params").unwrap_or(&none);
    Some(match method {
        "initialize" => reply(id, json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "sticky-reminders", "version": env!("APP_VERSION") },
            "instructions": INSTRUCTIONS
        })),
        "ping" => reply(id, json!({})),
        "tools/list" => reply(id, json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            match call(p, name, params.get("arguments").unwrap_or(&none)) {
                Ok(text) => reply(id, json!({ "content": [{ "type": "text", "text": text }] })),
                Err(text) => reply(id, json!({ "content": [{ "type": "text", "text": text }], "isError": true })),
            }
        }
        "resources/list" => reply(id, json!({ "resources": [] })),
        "prompts/list" => reply(id, json!({ "prompts": [] })),
        other => error(id, -32601, format!("Method not found: {other}")),
    })
}

/// Serve until stdin closes.
pub fn run() {
    let p = core::paths(core::data_dir());
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut send = |v: Value| {
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    };
    let mut input = stdin.lock();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match input.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&buf);
        let text = text.trim().trim_start_matches('\u{feff}');
        if text.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Array(batch)) => batch.iter().filter_map(|m| handle(&p, m)).for_each(&mut send),
            Ok(msg) => handle(&p, &msg).into_iter().for_each(&mut send),
            Err(_) => send(error(&Value::Null, -32700, "Parse error".into())),
        }
    }
}
