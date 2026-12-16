# Sticky Reminders

A small Windows desktop app for reminders that pop up on a schedule, in a sticky-note style. You can type reminders into it yourself, or Claude can add them.

- Sits in the bottom-right of your **main** screen, taking about a tenth of it. It can expand upwards, go to the centre or go full screen (Ctrl+1–4), and drag-and-snap moves it between those.
- Comes to the front on a schedule: every 30 minutes (on the hour and half past), every hour, every 2 or 4 hours between your start and end hours, or once a day at a set time. The default is every hour from 8:00 to 17:00, Monday to Friday, with a soft chime. Change it in **⋯ → Settings** or from the tray. Pop-ups come to the front **without taking the keyboard** from whatever you're typing in; click the window to use it.
- **Pause pop-ups** for an hour or until tomorrow from the ⋯ menu or the tray's **Pop up** menu.
- Add, drag to reprioritise, tick to complete, snooze (1 hour, this afternoon, tomorrow 8:00, Monday morning, next week or a set time), edit, mark urgent and delete, with undo.
- **Type a time after a reminder** and it's understood: "call the bank at 3pm", "ring Sam tomorrow", "chase the quote in 2 hours", "monday 9am". The reminder waits (snoozed) until then. A small hint under the box shows how it was read; click the hint to keep your words as typed.
- **Due dates:** "VAT return by friday" (or right-click → Due) shows now and, once overdue, turns red and moves to the top.
- **Repeating reminders:** "stock report every monday 9am", "timesheet every weekday", "pay rent monthly", or right-click → Repeat. Ticking one off brings it back next time round.
- **Layout** (⋯ → Layout, or Settings): **One list** as always; **By day**, with Today first, then Tomorrow, the next five days by name and Later; or **Sections** under your own headings. Switching changes nothing about the notes: there is one order, and going back to one list shows it as it was.
  - *By day:* drag a note onto another day (empty days open up as you drag), or right-click → Day. A note with no day, or whose day has passed, is today's, and so is anything overdue. The count on the tray and in the pop-up is what is left for **today**. In this layout a day typed with no time files the note under that day, in sight ("ring Sam thursday"); with a time ("thursday 3pm") it waits out of sight as before and comes back to Today. Snoozed and repeating notes come back to Today.
  - *Sections:* starts with one section, "To do", holding everything. **+ Add section**; a heading's ⋯ (or a right-click) renames, moves or deletes it. Deleting a section moves its notes to the first one, and Undo brings it all back.
  - The **+** on a heading aims the "New reminder" box at that day or section. Alt+↑/↓ moves a note within its section and on into the next.
  - The corner view stays short: by day it shows today's notes only, with one line for how many are on later days; with sections it shows thin headings for the sections that have something in them.
- **Colours:** a new note takes the paper colour least used on the board (on a tie, the next one round). Right-click a note to pick another.
- **Search** with Ctrl+F.
- **Small window grows with your list:** in the corner, the window grows upwards as notes are added (up to half the screen, then it scrolls) and shrinks back as they go. Settings → "Small window grows with your list" turns it off.
- It lives in the tray only, with no taskbar button (Settings → "Show on the taskbar too" adds one). The number of open reminders shows as a small red badge on the tray icon (and on the taskbar button, if shown), in the window's title and in the tray tooltip.
- Completed reminders are cleared a week after they were ticked (switch off in Settings).
- **Updates:** checked every four hours. A waiting update puts a red dot on the ⋯ button, leads its menu ("Install version X", then "Restart to update"), shows in the tray menu and comes back as a banner after other messages until you install it or press **Later** (which hides the banner until tomorrow). **Check for updates** is in the ⋯ menu and the tray.
- Starts with Windows and lives in the tray. Ctrl+Alt+R shows it from anywhere.
- **Claude:** the app's own exe is also an MCP server (`sticky-reminders.exe --mcp`), so nothing else needs installing. Use the tray menu to connect Claude Desktop, or to copy the Claude Code command. Claude can add reminders with a time, a due date or a repeat, in the same plain English ("friday 3pm"), file them under a day or one of your sections, and sees the list grouped the way you have it laid out.

## How it fits together

Version 2 is a [Tauri](https://tauri.app) app: a Rust program that uses the web view already in Windows (WebView2) to draw the same HTML/CSS/JS interface as version 1, instead of shipping its own browser. The installer is about 1.4 MB (version 1 was 116 MB).

| File | What it does |
|---|---|
| `ui/` | The interface (plain HTML/CSS/JS, no build step). It draws what the app sends it and asks the app to make changes |
| `src-tauri/src/core.rs` | Data model and every change (add, complete, snooze, move…), the pop-up schedule, the reminders file and the inbox. **New reminder features belong here**; it has no window code and is covered by `core_tests.rs` |
| `src-tauri/src/natural.rs` | Plain-English times at the end of a reminder ("at 3pm", "by friday", "every monday") |
| `src-tauri/src/mcp.rs` | The MCP server for Claude (`--mcp`), built on `core.rs` |
| `src-tauri/src/app.rs` | The window, tray, timer, global shortcut, start with Windows, and the commands the interface can call |
| `src-tauri/src/layout.rs` | Window sizes on the primary display and drag-to-snap |
| `src-tauri/src/update.rs` | Check for updates: reads `latest.yml` from the latest release, downloads the installer, checks its SHA-512, runs it silently |
| `src-tauri/src/claude.rs` | Claude Desktop settings entry and the Claude Code command |
| `src-tauri/src/migrate.rs`, `src-tauri/windows/hooks.nsh` | Moving on from version 1.x: the installer removes the old program, the app tidies what it left behind |
| `src-tauri/src/platform.rs` | The few direct Windows calls: exact window placement, showing without stealing focus, waiting on the inbox folder |
| `scripts/` | Release helpers: `make-latest-yml.js` writes the update manifest; `windows-check.ps1` installs, updates, measures and uninstalls on a real Windows machine in CI |

Reminders are saved in `%APPDATA%\Sticky Reminders\reminders.json` (the same file and format as version 1). The layout adds only optional fields (`prefs.layout`, `prefs.sections`, and a reminder's `day` and `section`); how they work is set out in [docs/sections-scope.md](docs/sections-scope.md). Claude's changes are dropped as small files in `inbox\`, and the app applies them within a couple of seconds. That way the app and Claude never write the same file at once, and Claude can still queue changes while the app is closed.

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

Pushes to any other branch run the same build and checks (and the Linux tests) without publishing anything; the installer is kept as a build artifact.

## Build

```bash
npm run build
```

On Windows this produces the installer in `src-tauri/target/release/bundle/nsis/`. On other systems, `npx tauri build --no-bundle` builds just the program.
