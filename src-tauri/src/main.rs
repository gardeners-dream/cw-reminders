// No console window on Windows. The MCP mode still talks over stdin/stdout:
// Claude starts it with pipes, which work the same without a console.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `--mcp` (and the path the 1.x versions used, which ended in mcp-server.js)
    // runs the Claude server instead of the app.
    if std::env::args().skip(1).any(|a| a == "--mcp" || a.ends_with("mcp-server.js")) {
        return sticky_reminders::mcp::run();
    }
}
