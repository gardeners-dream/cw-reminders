//! Connecting Claude: the entry for Claude Desktop's settings file and the
//! command for Claude Code. Both run this same executable with `--mcp`.

use crate::core;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const SERVER_NAME: &str = "sticky-reminders";

pub fn mcp_entry(exe: &Path) -> Value {
    json!({ "command": exe.to_string_lossy(), "args": ["--mcp"] })
}

pub fn claude_code_command(exe: &Path) -> String {
    format!("claude mcp add {SERVER_NAME} --scope user -- \"{}\" --mcp", exe.to_string_lossy())
}

/// Folders that may hold `claude_desktop_config.json`. The first is the usual
/// one and is created if needed; the rest (Microsoft Store installs) only count if they exist.
pub fn config_dirs() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        let mut dirs = vec![env("APPDATA").unwrap_or_else(|| core::home_dir().join("AppData").join("Roaming")).join("Claude")];
        let packages = env("LOCALAPPDATA").unwrap_or_else(|| core::home_dir().join("AppData").join("Local")).join("Packages");
        for e in std::fs::read_dir(packages).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().to_lowercase().starts_with("claude") {
                let p = e.path().join("LocalCache").join("Roaming").join("Claude");
                if p.exists() {
                    dirs.push(p);
                }
            }
        }
        dirs
    } else if cfg!(target_os = "macos") {
        vec![core::home_dir().join("Library").join("Application Support").join("Claude")]
    } else {
        vec![env("XDG_CONFIG_HOME").unwrap_or_else(|| core::home_dir().join(".config")).join("Claude")]
    }
}

fn read_config(file: &Path) -> Result<Map<String, Value>, String> {
    match std::fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e.to_string()),
        Ok(raw) => {
            let raw = raw.trim_start_matches('\u{feff}');
            if raw.trim().is_empty() {
                return Ok(Map::new());
            }
            match serde_json::from_str(raw) {
                Ok(Value::Object(m)) => Ok(m),
                Ok(_) => Err("the settings file isn't in the expected format".into()),
                Err(e) => Err(format!("the settings file couldn't be read ({e})")),
            }
        }
    }
}

fn write_entry(file: &Path, mut cfg: Map<String, Value>, exe: &Path) -> Result<(), String> {
    if file.exists() {
        let mut bak = file.as_os_str().to_owned();
        bak.push(".bak");
        std::fs::copy(file, PathBuf::from(bak)).map_err(|e| e.to_string())?;
    }
    let servers = cfg.entry("mcpServers").or_insert_with(|| json!({}));
    if !servers.is_object() {
        *servers = json!({});
    }
    servers[SERVER_NAME] = mcp_entry(exe);
    let text = serde_json::to_string_pretty(&Value::Object(cfg)).map_err(|e| e.to_string())?;
    core::write_atomic(file, &text).map_err(|e| e.to_string())
}

/// Add (or replace) the entry in Claude Desktop's settings. A backup is kept
/// next to each file changed. Returns the files updated and the failures.
pub fn connect(dirs: &[PathBuf], exe: &Path) -> (Vec<String>, Vec<String>) {
    let (mut done, mut failed) = (vec![], vec![]);
    for (i, d) in dirs.iter().enumerate() {
        if i > 0 && !d.exists() {
            continue;
        }
        let f = d.join("claude_desktop_config.json");
        match read_config(&f).and_then(|cfg| write_entry(&f, cfg, exe)) {
            Ok(()) => done.push(f.to_string_lossy().into_owned()),
            Err(e) => failed.push(format!("{}: {e}", f.to_string_lossy())),
        }
    }
    (done, failed)
}

/// Does a registered server entry still run a copy of this app that is no longer
/// there? True for the form the 1.x versions wrote (their exe run as a script
/// host), and for one of our exes that has since moved. An entry the user has
/// pointed somewhere of their own is not ours to change.
fn is_stale(entry: &Value, exe: &Path) -> bool {
    let command = entry.get("command").and_then(Value::as_str).unwrap_or("");
    if command.eq_ignore_ascii_case(&exe.to_string_lossy()) {
        return false;
    }
    let script = entry.get("args").and_then(Value::as_array).is_some_and(|a| a.iter().any(|v| v.as_str().is_some_and(|s| s.ends_with("mcp-server.js"))));
    let version_1 = script || entry.get("env").and_then(|e| e.get("ELECTRON_RUN_AS_NODE")).is_some();
    let name = command.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    let ours_but_gone = matches!(name.as_str(), "sticky-reminders.exe" | "sticky reminders.exe" | "sticky-reminders") && !Path::new(command).exists();
    version_1 || ours_but_gone
}

/// If Claude Desktop is connected but its entry runs a copy of the app that has
/// gone (see `is_stale`), point it at this exe. Files without such an entry are
/// left alone. Returns how many were fixed.
pub fn repair(dirs: &[PathBuf], exe: &Path) -> usize {
    let mut fixed = 0;
    for d in dirs {
        let f = d.join("claude_desktop_config.json");
        let Ok(cfg) = read_config(&f) else { continue };
        match cfg.get("mcpServers").and_then(|s| s.get(SERVER_NAME)) {
            Some(entry) if is_stale(entry, exe) => {}
            _ => continue,
        }
        if write_entry(&f, cfg, exe).is_ok() {
            fixed += 1;
        }
    }
    fixed
}

/// True if Claude Code (`~/.claude.json`) has our server registered in a way
/// that no longer works (see `is_stale`).
pub fn claude_code_is_stale(home: &Path, exe: &Path) -> bool {
    let Ok(cfg) = read_config(&home.join(".claude.json")) else { return false };
    cfg.get("mcpServers").and_then(|s| s.get(SERVER_NAME)).is_some_and(|e| is_stale(e, exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connects_and_repairs_claude_desktop() {
        let root = std::env::temp_dir().join(format!("sr-claude-{}", core::new_id()));
        let (main, store, missing) = (root.join("Claude"), root.join("Store").join("Claude"), root.join("Nope"));
        std::fs::create_dir_all(&store).unwrap();
        let exe = Path::new(r"C:\Users\me\AppData\Local\Sticky Reminders\sticky-reminders.exe");
        let old = r#"{
  "theme": "dark",
  "mcpServers": {
    "other": { "command": "npx", "args": ["-y", "something"] },
    "sticky-reminders": {
      "command": "C:\\Users\\me\\AppData\\Local\\Programs\\sticky-reminders\\Sticky Reminders.exe",
      "args": ["C:\\Users\\me\\AppData\\Local\\Programs\\sticky-reminders\\resources\\mcp\\mcp-server.js"],
      "env": { "ELECTRON_RUN_AS_NODE": "1" }
    }
  }
}"#;
        let dirs = [main.clone(), store.clone(), missing.clone()];
        let read = |d: &Path| serde_json::from_str::<Value>(&std::fs::read_to_string(d.join("claude_desktop_config.json")).unwrap()).unwrap();

        // Nothing connected yet: repair leaves everything alone and creates nothing.
        assert_eq!(repair(&dirs, exe), 0);
        assert!(!main.exists());

        // A 1.x entry is rewritten; the user's other settings and servers are kept, with a backup.
        std::fs::write(store.join("claude_desktop_config.json"), old).unwrap();
        assert_eq!(repair(&dirs, exe), 1);
        let cfg = read(&store);
        assert_eq!(cfg["mcpServers"][SERVER_NAME], json!({ "command": exe.to_string_lossy(), "args": ["--mcp"] }));
        assert!(cfg["theme"] == "dark" && cfg["mcpServers"]["other"]["command"] == "npx");
        assert_eq!(std::fs::read_to_string(store.join("claude_desktop_config.json.bak")).unwrap(), old);
        assert_eq!(repair(&dirs, exe), 0); // already right
        // An entry the user set up their own way is not touched.
        let own = r#"{"mcpServers":{"sticky-reminders":{"command":"wsl.exe","args":["some","wrapper"]}}}"#;
        std::fs::write(store.join("claude_desktop_config.json"), own).unwrap();
        assert_eq!(repair(&dirs, exe), 0);
        assert_eq!(std::fs::read_to_string(store.join("claude_desktop_config.json")).unwrap(), own);
        // One of our exes that has moved away is.
        std::fs::write(store.join("claude_desktop_config.json"), r#"{"mcpServers":{"sticky-reminders":{"command":"D:\\Old place\\sticky-reminders.exe","args":["--mcp"]}}}"#).unwrap();
        assert_eq!(repair(&dirs, exe), 1);

        // Connect: creates the main file, updates existing extra folders, skips missing ones.
        let (done, failed) = connect(&dirs, exe);
        assert!(done.len() == 2 && failed.is_empty(), "{done:?} {failed:?}");
        assert_eq!(read(&main)["mcpServers"][SERVER_NAME]["args"], json!(["--mcp"]));
        assert!(!missing.exists());

        // A settings file we can't understand is reported, not overwritten.
        std::fs::write(main.join("claude_desktop_config.json"), "{ broken").unwrap();
        let (done, failed) = connect(&dirs, exe);
        assert!(done.len() == 1 && failed.len() == 1 && failed[0].contains("couldn't be read"));
        assert_eq!(std::fs::read_to_string(main.join("claude_desktop_config.json")).unwrap(), "{ broken");

        // Claude Code
        assert!(!claude_code_is_stale(&root, exe));
        std::fs::write(root.join(".claude.json"), r#"{"mcpServers":{"sticky-reminders":{"type":"stdio","command":"C:\\old\\Sticky Reminders.exe","args":["x"]}}}"#).unwrap();
        assert!(claude_code_is_stale(&root, exe));
        std::fs::write(root.join(".claude.json"), json!({ "mcpServers": { SERVER_NAME: mcp_entry(exe) } }).to_string()).unwrap();
        assert!(!claude_code_is_stale(&root, exe));
        assert_eq!(claude_code_command(exe), r#"claude mcp add sticky-reminders --scope user -- "C:\Users\me\AppData\Local\Sticky Reminders\sticky-reminders.exe" --mcp"#);
        std::fs::remove_dir_all(root).unwrap();
    }
}
