# Sticky Reminders

A small Windows desktop app for reminders that pop up on a schedule, in a sticky-note style. You can type reminders into it yourself, or Claude can add them.

- Sits in the bottom-right of your **main** screen, taking about a tenth of it. It can expand upwards, go to the centre or go full screen (Ctrl+1–4), and drag-and-snap moves it between those.
- Comes to the front on a schedule: every 30 minutes (on the hour and half past), every hour, every 2 or 4 hours between your start and end hours, or once a day at a set time. The default is every hour from 8:00 to 17:00, Monday to Friday, with a soft chime. Change it in **⋯ → Settings** or from the tray.
- **Check for updates** in the ⋯ menu or the tray installs new versions from this repository's Releases.
- Add, drag to reprioritise, tick to complete, snooze (1 hour, tomorrow 8:00, next week or a set time), edit, mark urgent and delete, with undo.
- Starts with Windows and lives in the tray. Ctrl+Alt+R shows it from anywhere.
- **Claude:** the app's own exe is also an MCP server (`sticky-reminders.exe --mcp`), so nothing else needs installing. Use the tray menu to connect Claude Desktop, or to copy the Claude Code command.

## How it fits together

Version 2 is a [Tauri](https://tauri.app) app: a Rust program that uses the web view already in Windows (WebView2) to draw the same HTML/CSS/JS interface as version 1, instead of shipping its own browser. The installer is about 1.4 MB (version 1 was 116 MB).

| File | What it does |
|---|---|
| `ui/` | The interface (plain HTML/CSS/JS, no build step). It draws what the app sends it and asks the app to make changes |
| `src-tauri/src/core.rs` | Data model and every change (add, complete, snooze, move…), the pop-up schedule, the reminders file and the inbox. **New reminder features belong here**; it has no window code and is covered by `core_tests.rs` |
| `src-tauri/src/mcp.rs` | The MCP server for Claude (`--mcp`), built on `core.rs` |
| `src-tauri/src/app.rs` | The window, tray, timer, global shortcut, start with Windows, and the commands the interface can call |
| `src-tauri/src/layout.rs` | Window sizes on the primary display and drag-to-snap |
| `src-tauri/src/update.rs` | Check for updates: reads `latest.yml` from the latest release, downloads the installer, checks its SHA-512, runs it silently |
| `src-tauri/src/claude.rs` | Claude Desktop settings entry and the Claude Code command |
| `src-tauri/src/migrate.rs`, `src-tauri/windows/hooks.nsh` | Moving on from version 1.x: the installer removes the old program, the app tidies what it left behind |
| `src-tauri/src/platform.rs` | The few direct Windows calls: exact window placement, showing without stealing focus, waiting on the inbox folder |
| `scripts/` | Release helpers: `make-latest-yml.js` writes the update manifest; `windows-check.ps1` installs, updates, measures and uninstalls on a real Windows machine in CI |

Reminders are saved in `%APPDATA%\Sticky Reminders\reminders.json` (the same file and format as version 1). Claude's changes are dropped as small files in `inbox\`, and the app applies them within a couple of seconds. That way the app and Claude never write the same file at once, and Claude can still queue changes while the app is closed.

Once the window has been hidden for five minutes, the app closes it completely and idles as a tray icon using a few megabytes; the window is rebuilt when next needed (a pop-up, the tray, Ctrl+Alt+R, or Claude adding a reminder), which takes about half a second. `"unloadAfterSeconds"` in `prefs` in `reminders.json` changes the five minutes; `0` keeps the window loaded for good.

## Develop

Needs [Rust](https://rustup.rs) and Node.js. On Linux, also the WebKitGTK development packages Tauri lists.

```bash
npm install
```

```bash
npm start
```

```bash
npm test
```

`npm test` runs the Rust tests (core logic, the MCP server driven over stdin/stdout, the updater against a local web server, Claude settings, migration) and then `test/ui.test.js`, which drives the interface in Chromium if Playwright is installed. `test/e2e-linux.py` drives the real Linux build on a virtual screen (see the top of that file).

To see where start-up time goes, set the environment variable `STICKY_TRACE` to a file name; the app appends a timeline to it.

## Releasing an update

Bump `version` in `package.json` and push to `main`. The **Build and publish Windows installer** workflow sees that no release exists for that version yet, builds on Windows, checks the installer on that machine (`scripts/windows-check.ps1`: update from 1.0.2, MCP, uninstall), and publishes release `vX.Y.Z` (`Sticky-Reminders-Setup-X.Y.Z.exe` + `latest.yml`). Installed copies pick it up through **Check for updates**, including copies still on 1.0.2, whose updater reads the same `latest.yml`.

Pushes to the `slim` branch run the same build and checks without publishing anything; the installer is kept as a build artifact.

## Build

```bash
npm run build
```

On Windows this produces the installer in `src-tauri/target/release/bundle/nsis/`. On other systems, `npx tauri build --no-bundle` builds just the program.
