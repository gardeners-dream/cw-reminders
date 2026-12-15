# Sticky Reminders

A small Windows desktop app for reminders that pop up on a schedule, in a sticky-note style. You can type reminders into it yourself, or Claude can add them.

- Sits in the bottom-right of your **main** screen, taking about a tenth of it. It can expand upwards, go to the centre or go full screen (Ctrl+1–4), and drag-and-snap moves it between those.
- Comes to the front on a schedule: every 30 minutes (on the hour and half past), every hour, every 2 or 4 hours between your start and end hours, or once a day at a set time. The default is every hour from 8:00 to 17:00, Monday to Friday, with a soft chime. Change it in **⋯ → Settings** or from the tray.
- **Check for updates** in the ⋯ menu or the tray installs new versions from this repository's Releases.
- Add, drag to reprioritise, tick to complete, snooze (1 hour, tomorrow 8:00, next week or a set time), edit, mark urgent and delete, with undo.
- Starts with Windows and lives in the tray. Ctrl+Alt+R shows it from anywhere.
- **Claude:** an MCP server is included (`src/mcp-server.js`), run by the app's own exe, so no separate Node install is needed. Use the tray menu to connect Claude Desktop, or to copy the Claude Code command.

## How it fits together

| File | What it does |
|---|---|
| `src/main.js` | Window sizes on the primary display, tray, hourly nudge, snooze wake-ups, start with Windows, Claude Desktop setup |
| `src/renderer/` | The interface (HTML/CSS/JS) |
| `src/core.js` | Data model and every change (add, complete, snooze, move…), shared with the MCP server |
| `src/mcp-server.js` | MCP server for Claude, with no dependencies |

Reminders are saved in `%APPDATA%\Sticky Reminders\reminders.json`. Claude's changes are dropped as small files in `inbox\`, and the app applies them within a few seconds. That way the app and Claude never write the same file at once, and Claude can still queue changes while the app is closed.

## Develop

```bash
npm install
```

```bash
npm start
```

```bash
npm test
```

## Releasing an update

Bump `version` in `package.json`, commit, then push a matching tag:

```bash
git tag v1.0.3
```

```bash
git push origin main v1.0.3
```

The **Build and publish Windows installer** workflow builds on Windows and publishes the Release (`Sticky-Reminders-Setup-x.y.z.exe` + `latest.yml`), which installed copies pick up through **Check for updates**.

## Build

```bash
npx electron-builder --win dir --x64
```

The command above builds the app folder (`dist/win-unpacked`), which can be done from any OS. `packaging/` has the per-user install and uninstall scripts used for the zip release.

```bash
npm run dist
```

This builds a one-click NSIS installer (`dist/Sticky-Reminders-Setup-*.exe`). It needs Windows, or Wine on Linux. Alternatively, run the **Build Windows installer** GitHub Actions workflow and download the artifact.
