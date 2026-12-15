// No console window on Windows. The MCP mode still talks over stdin/stdout:
// Claude starts it with pipes, which work the same without a console.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `--mcp` runs the Claude server instead of the app (as does the script path
    // the 1.x versions were started with, so an old registration keeps working).
    if std::env::args().skip(1).any(|a| a == "--mcp" || a.ends_with("mcp-server.js")) {
        return sticky_reminders::mcp::run();
    }
    sticky_reminders::trace::mark("started");
    sticky_reminders::run()
}
