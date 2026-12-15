'use strict';
const { app, BrowserWindow, Tray, Menu, ipcMain, screen, nativeImage, nativeTheme, globalShortcut, dialog, shell, clipboard } = require('electron');
const fs = require('fs');
const path = require('path');
// Installed: core.js ships once, next to the Claude add-on in resources/mcp (the packager leaves it out of the app archive).
const core = require(app.isPackaged ? path.join(process.resourcesPath, 'mcp', 'core.js') : './core');

app.setName(core.APP_DIR_NAME);
app.setPath('userData', path.join(app.getPath('appData'), core.APP_DIR_NAME));
if (process.platform === 'win32') app.setAppUserModelId('com.stickyreminders.app');
if (!app.requestSingleInstanceLock()) { app.quit(); return; }

const P = core.paths(app.getPath('userData'));
let state = core.load(P.file);
let win = null, tray = null, quitting = false, animating = false, userMoving = false;
let lastNudgeKey = null;
const undoStack = [];

/* ---------- storage ---------- */
function persist() { try { core.save(P.file, state); } catch (e) { console.error('save failed', e); } }
function broadcast() { if (win && !win.isDestroyed()) win.webContents.send('state', state); refreshTray(); }

/* ---------- window sizes on the primary display ---------- */
const MODES = ['corner', 'tall', 'centre', 'full'];
function boundsFor(mode) {
  const wa = screen.getPrimaryDisplay().workArea, m = 12;
  const w = Math.min(wa.width - 2 * m, Math.max(380, Math.round(wa.width * 0.316)));
  const h = Math.min(wa.height - 2 * m, Math.max(300, Math.round(wa.height * 0.316)));
  if (mode === 'tall') return { x: wa.x + wa.width - w - m, y: wa.y + m, width: w, height: wa.height - 2 * m };
  if (mode === 'centre') {
    const cw = Math.min(wa.width - 48, Math.max(560, Math.round(wa.width * 0.46))), ch = Math.min(wa.height - 48, Math.round(wa.height * 0.78));
    return { x: wa.x + Math.round((wa.width - cw) / 2), y: wa.y + Math.round((wa.height - ch) / 2), width: cw, height: ch };
  }
  if (mode === 'full') return { ...wa };
  return { x: wa.x + wa.width - w - m, y: wa.y + wa.height - h - m, width: w, height: h };
}

function animateTo(b, ms = 180) {
  if (!win) return;
  const a = win.getBounds(), t0 = Date.now();
  animating = true;
  const ease = t => 1 - Math.pow(1 - t, 3);
  const step = () => {
    if (!win || win.isDestroyed()) return;
    const t = Math.min(1, (Date.now() - t0) / ms), e = ease(t);
    const r = k => Math.round(a[k] + (b[k] - a[k]) * e);
    win.setBounds({ x: r('x'), y: r('y'), width: r('width'), height: r('height') });
    if (t < 1) setTimeout(step, 12); else setTimeout(() => { animating = false; }, 60);
  };
  if (!win.isVisible()) { win.setBounds(b); animating = false; } else step();
}

function setMode(mode, animate = true) {
  if (!MODES.includes(mode)) mode = 'corner';
  state.prefs.mode = mode; persist();
  if (win.isMaximized()) win.unmaximize();
  const b = boundsFor(mode);
  animate ? animateTo(b) : win.setBounds(b);
  win.webContents.send('mode', mode);
}

// After the user drags the window, snap to the nearest preset on the main screen.
function snapAfterDrag() {
  if (!state.prefs.snap) return;
  const b = win.getBounds(), wa = screen.getPrimaryDisplay().workArea;
  const cx = (b.x + b.width / 2 - wa.x) / wa.width;
  const onPrimary = b.x + b.width / 2 >= wa.x && b.x + b.width / 2 <= wa.x + wa.width && b.y >= wa.y - 40 && b.y <= wa.y + wa.height;
  let m;
  if (onPrimary && b.y <= wa.y + 2) m = 'full';
  else if (onPrimary && cx > 0.62) m = state.prefs.mode === 'tall' ? 'tall' : 'corner';
  else if (onPrimary) m = 'centre';
  else m = state.prefs.mode; // dragged to another screen: send it home
  setMode(m);
}

function createWindow() {
  win = new BrowserWindow({
    ...boundsFor(state.prefs.mode),
    show: false, frame: false, resizable: true, minWidth: 320, minHeight: 220,
    backgroundColor: nativeTheme.shouldUseDarkColors ? '#1d1d20' : '#fbfbf9', title: 'Sticky Reminders', icon: path.join(__dirname, '..', 'assets', 'icon.png'),
    alwaysOnTop: !!state.prefs.onTop, skipTaskbar: false, maximizable: true, fullscreenable: false,
    webPreferences: { preload: path.join(__dirname, 'preload.js'), contextIsolation: true, sandbox: true, nodeIntegration: false, spellcheck: true }
  });
  win.removeMenu();
  win.loadFile(path.join(__dirname, 'renderer', 'index.html'));
  win.once('ready-to-show', () => { if (!process.argv.includes('--hidden')) win.show(); });
  win.on('close', e => { if (!quitting) { e.preventDefault(); win.hide(); } });
  win.on('will-move', () => { if (!animating) userMoving = true; });
  win.on('moved', () => { if (userMoving && !animating) { userMoving = false; snapAfterDrag(); } });
  // Double-clicking the title bar maximises; treat it as full screen / back.
  win.on('maximize', () => { win.unmaximize(); setMode(state.prefs.mode === 'full' ? 'corner' : 'full'); });
  win.webContents.setWindowOpenHandler(({ url }) => { if (/^https?:/.test(url)) shell.openExternal(url); return { action: 'deny' }; });
  win.webContents.on('will-navigate', e => e.preventDefault());
}

function showWindow({ focus = true, mode } = {}) {
  if (!win) return;
  if (mode) setMode(mode, false);
  if (win.isMinimized()) win.restore();
  if (focus) { win.show(); win.focus(); } else win.showInactive();
  win.moveTop();
  // Briefly sit above everything so the hourly nudge is actually seen.
  win.setAlwaysOnTop(true, 'screen-saver');
  setTimeout(() => { if (win && !win.isDestroyed()) win.setAlwaysOnTop(!!state.prefs.onTop); }, 1500);
  if (!win.isFocused()) win.flashFrame(true);
}

/* ---------- changes ---------- */
function act(op, { user = true } = {}) {
  if (op.op === 'undo') {
    const prev = undoStack.pop();
    if (!prev) return { ok: false, error: 'Nothing to undo' };
    state.tasks = prev; persist(); broadcast(); return { ok: true };
  }
  const before = JSON.stringify(state.tasks);
  try { core.applyOp(state, op); }
  catch (e) { return { ok: false, error: e.message }; }
  if (user && op.op !== 'prefs') { undoStack.push(JSON.parse(before)); if (undoStack.length > 30) undoStack.shift(); }
  if (op.op === 'prefs') applyPrefs(op.prefs || {});
  persist(); broadcast();
  return { ok: true };
}

function applyPrefs(changed = {}) {
  if (win) win.setAlwaysOnTop(!!state.prefs.onTop);
  if ('autostart' in changed && app.isPackaged) setAutostart(!!changed.autostart);
  // Changing the schedule shouldn't fire a pop-up for a time that has just passed.
  if ('interval' in changed || 'dailyTime' in changed || 'startHour' in changed || 'endHour' in changed) markNudged();
}

// Pick up changes that Claude (or anything else) dropped in the inbox folder.
function drainInbox() {
  const items = core.pendingOps(P.inbox);
  if (!items.length) return;
  const added = [];
  let changed = false;
  for (const { file, op } of items) {
    if (op) {
      try {
        const t = core.applyOp(state, op);
        changed = true;
        if (op.op === 'add' && t && !t.snoozeUntil) added.push(t.title);
      } catch (e) { console.warn('inbox op skipped:', e.message); }
    }
    try { fs.unlinkSync(file); } catch {}
  }
  if (!changed) return;
  persist(); broadcast();
  if (added.length) {
    showWindow({ focus: false });
    win.webContents.send('nudge', { kind: 'claude', text: added.length === 1 ? `Claude added: ${added[0]}` : `Claude added ${added.length} reminders` });
  }
}

/* ---------- scheduled pop-ups and snoozes ---------- */
function tick() {
  const now = new Date();
  const woke = core.wakeDue(state, now.getTime());
  if (woke.length) {
    persist(); broadcast();
    showWindow({ mode: ['centre', 'full', 'tall'].includes(state.prefs.mode) ? undefined : 'corner' });
    win.webContents.send('nudge', { kind: 'snooze', sound: true, text: woke.length === 1 ? `Back from snooze: ${woke[0].title}` : `${woke.length} reminders are back from snooze` });
  }
  const due = core.dueNudge(state.prefs, now);
  if (due && due.getTime() !== lastNudgeKey) {
    lastNudgeKey = due.getTime();
    const open = core.activeTasks(state).length;
    if (!win.isVisible() || win.isMinimized()) showWindow({ mode: 'corner' });
    else showWindow();
    const hm = due.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
    win.webContents.send('nudge', { kind: 'hour', sound: true, text: `It's ${hm}. ` + (open ? `${open} reminder${open > 1 ? 's' : ''} still open.` : 'Nothing left. Enjoy the break.') });
  }
}
// Treat any pop-up time that has just passed as already shown.
function markNudged() { const d = core.dueNudge(state.prefs, new Date()); lastNudgeKey = d ? d.getTime() : null; }

/* ---------- start with Windows ---------- */
function loginExe() { return process.env.PORTABLE_EXECUTABLE_FILE || process.execPath; }
function getAutostart() { return app.getLoginItemSettings({ path: loginExe(), args: ['--login'] }).openAtLogin; }
function setAutostart(on) { app.setLoginItemSettings({ openAtLogin: on, path: loginExe(), args: ['--login'] }); }

/* ---------- connect Claude ---------- */
function mcpCommand() {
  const script = app.isPackaged ? path.join(process.resourcesPath, 'mcp', 'mcp-server.js') : path.join(__dirname, 'mcp-server.js');
  return { command: process.execPath, args: [script], env: { ELECTRON_RUN_AS_NODE: '1' } };
}

function claudeConfigDirs() {
  const dirs = [];
  if (process.platform === 'win32') {
    dirs.push(path.join(process.env.APPDATA || '', 'Claude'));
    const pk = path.join(process.env.LOCALAPPDATA || '', 'Packages');
    try { for (const d of fs.readdirSync(pk)) if (/^Claude/i.test(d)) { const p = path.join(pk, d, 'LocalCache', 'Roaming', 'Claude'); if (fs.existsSync(p)) dirs.push(p); } } catch {}
  } else if (process.platform === 'darwin') dirs.push(path.join(app.getPath('home'), 'Library', 'Application Support', 'Claude'));
  else dirs.push(path.join(app.getPath('home'), '.config', 'Claude'));
  return dirs;
}

async function connectClaudeDesktop() {
  const { response } = await dialog.showMessageBox(win, {
    type: 'question', buttons: ['Connect', 'Cancel'], defaultId: 0, cancelId: 1, title: 'Connect to Claude Desktop',
    message: 'Let Claude add and manage your reminders?',
    detail: 'This adds "sticky-reminders" to Claude Desktop\'s settings file (a backup is kept). Restart Claude Desktop afterwards, then try: "remind me to call the bank at 3pm".'
  });
  if (response !== 0) return;
  const dirs = claudeConfigDirs().filter((d, i) => i === 0 || fs.existsSync(d));
  const done = [], failed = [];
  for (const d of dirs) {
    const f = path.join(d, 'claude_desktop_config.json');
    try {
      let cfg = {};
      if (fs.existsSync(f)) { const raw = fs.readFileSync(f, 'utf8'); cfg = raw.trim() ? JSON.parse(raw) : {}; fs.copyFileSync(f, f + '.bak'); }
      cfg.mcpServers = cfg.mcpServers || {};
      cfg.mcpServers['sticky-reminders'] = mcpCommand();
      core.writeAtomic(f, JSON.stringify(cfg, null, 2));
      done.push(f);
    } catch (e) { failed.push(`${f}: ${e.message}`); }
  }
  dialog.showMessageBox(win, {
    type: failed.length && !done.length ? 'error' : 'info', title: 'Connect to Claude Desktop',
    message: done.length ? 'Connected. Restart Claude Desktop to start using it.' : 'Could not update Claude Desktop\'s settings.',
    detail: [...done.map(f => 'Updated ' + f), ...failed].join('\n')
  });
}

function claudeCodeCommand() {
  const c = mcpCommand();
  return `claude mcp add sticky-reminders --scope user -e ELECTRON_RUN_AS_NODE=1 -- "${c.command}" "${c.args[0]}"`;
}


/* ---------- updates (from GitHub Releases) ---------- */
// Only the one-click installer build can update itself; dev runs and zip installs can't.
const canUpdate = app.isPackaged && process.platform === 'win32' && fs.existsSync(path.join(process.resourcesPath, 'app-update.yml')) && !process.env.PORTABLE_EXECUTABLE_FILE;
let updater = null, update = { state: 'idle', version: null, percent: 0, current: app.getVersion() };
function sendUpdate(extra = {}) { Object.assign(update, extra); if (win && !win.isDestroyed()) win.webContents.send('update', update); refreshTray(); }
function initUpdater() {
  if (!canUpdate) return;
  updater = require('electron-updater').autoUpdater;
  updater.autoDownload = false;          // ask first
  updater.autoInstallOnAppQuit = true;   // once downloaded, install when the app closes
  updater.on('checking-for-update', () => sendUpdate({ state: 'checking' }));
  updater.on('update-available', i => sendUpdate({ state: 'available', version: i.version }));
  updater.on('update-not-available', () => sendUpdate({ state: 'none' }));
  updater.on('download-progress', p => sendUpdate({ state: 'downloading', percent: Math.round(p.percent) }));
  updater.on('update-downloaded', i => sendUpdate({ state: 'ready', version: i.version }));
  updater.on('error', e => sendUpdate({ state: 'error', error: String(e && e.message || e).split('\n')[0].slice(0, 160) }));
  // A quiet check shortly after start, then once a day.
  setTimeout(() => checkUpdates(false), 60e3);
  setInterval(() => checkUpdates(false), 24 * 3600e3);
}
function checkUpdates(manual) {
  if (!updater) {
    if (manual) sendUpdate({ state: 'unsupported', manual });
    return;
  }
  if (['downloading', 'ready'].includes(update.state)) return sendUpdate({ manual });
  update.manual = manual;
  updater.checkForUpdates().catch(e => sendUpdate({ state: 'error', error: String(e.message || e).split('\n')[0] }));
  if (manual) showWindow();
}
function downloadUpdate() { if (updater && update.state === 'available') { sendUpdate({ state: 'downloading', percent: 0 }); updater.downloadUpdate().catch(() => {}); } }
function installUpdate() { if (updater && update.state === 'ready') { quitting = true; setImmediate(() => updater.quitAndInstall(true, true)); } }

/* ---------- tray ---------- */
function refreshTray() {
  if (!tray) return;
  const p = state.prefs, open = core.activeTasks(state).length;
  tray.setToolTip(`Sticky Reminders · ${open} to do`);
  const toggle = (label, key) => ({ label, type: 'checkbox', checked: !!p[key], click: () => act({ op: 'prefs', prefs: { [key]: !p[key] } }, { user: false }) });
  tray.setContextMenu(Menu.buildFromTemplate([
    { label: 'Show reminders', click: () => showWindow() },
    { label: 'New reminder', accelerator: 'Ctrl+Alt+R', click: () => { showWindow(); win.webContents.send('focus-new'); } },
    { type: 'separator' },
    { label: 'Window', submenu: [['Corner', 'corner'], ['Tall', 'tall'], ['Centre', 'centre'], ['Full screen', 'full']].map(([l, m]) => ({ label: l, type: 'radio', checked: p.mode === m, click: () => { showWindow(); setMode(m); } })) },
    { label: 'Pop up', submenu: [
      { label: 'On', type: 'checkbox', checked: !!p.nudges, click: () => act({ op: 'prefs', prefs: { nudges: !p.nudges } }, { user: false }) },
      { type: 'separator' },
      ...[[30, 'Every 30 minutes'], [60, 'Every hour'], [120, 'Every 2 hours'], [240, 'Every 4 hours'], ['daily', `Once a day at ${p.dailyTime}`]].map(([v, l]) =>
        ({ label: l, type: 'radio', checked: p.interval === v, click: () => act({ op: 'prefs', prefs: { interval: v, nudges: true } }, { user: false }) }))] },
    { label: 'Settings…', click: () => { showWindow(); win.webContents.send('open-settings'); } },
    { type: 'separator' },
    { label: 'Connect to Claude Desktop…', click: connectClaudeDesktop },
    { label: 'Copy Claude Code command', click: () => clipboard.writeText(claudeCodeCommand()) },
    { label: 'Open data folder', click: () => shell.openPath(P.dir) },
    { type: 'separator' },
    { label: update.state === 'ready' ? `Restart to install ${update.version}` : update.state === 'downloading' ? `Downloading update… ${update.percent}%` : 'Check for updates…',
      enabled: update.state !== 'downloading', click: () => update.state === 'ready' ? installUpdate() : checkUpdates(true) },
    { label: `Version ${app.getVersion()}`, enabled: false },
    { type: 'separator' },
    { label: 'Quit', click: () => { quitting = true; app.quit(); } }
  ]));
}

function createTray() {
  const img = nativeImage.createFromPath(path.join(__dirname, '..', 'assets', process.platform === 'win32' ? 'tray.ico' : 'tray.png'));
  tray = new Tray(img);
  tray.on('click', () => (win.isVisible() && win.isFocused()) ? win.hide() : showWindow());
  refreshTray();
}

/* ---------- IPC ---------- */
ipcMain.handle('state', () => state);
ipcMain.handle('act', (e, op) => act(op));
ipcMain.handle('mode', () => state.prefs.mode);
ipcMain.on('mode', (e, m) => setMode(m));
ipcMain.on('hide', () => win.hide());
ipcMain.handle('next-nudge', () => { const d = core.nextNudge(state.prefs); return d ? d.getTime() : null; });
ipcMain.handle('autostart', () => app.isPackaged ? getAutostart() : state.prefs.autostart !== false);
ipcMain.handle('update-state', () => ({ ...update, supported: canUpdate }));
ipcMain.on('update-check', () => checkUpdates(true));
ipcMain.on('update-download', downloadUpdate);
ipcMain.on('update-install', installUpdate);

/* ---------- start ---------- */
app.on('second-instance', () => showWindow());
app.whenReady().then(() => {
  fs.mkdirSync(P.inbox, { recursive: true });
  // First run: start with Windows by default (installed build only).
  // Start with Windows (on by default). Re-registered on every start so it always points at this copy of the exe.
  if (app.isPackaged && state.prefs.autostart !== false) setAutostart(true);
  if (!state.tasks.length && !state.prefs.welcomed) {
    state.prefs.welcomed = true;
    ['Drag notes by the ☰ handle to reprioritise', 'Right-click a note to edit, mark urgent or delete', 'Snooze with the clock: 1 hour, tomorrow or next week']
      .forEach(title => core.applyOp(state, { op: 'add', task: { title, note: 'Tip' } }));
  }
  core.wakeDue(state); persist();
  markNudged();
  createWindow(); createTray(); initUpdater();
  drainInbox();
  try { fs.watch(P.inbox, () => setTimeout(drainInbox, 150)); } catch {}
  setInterval(drainInbox, 3000);
  setInterval(tick, 15000);
  globalShortcut.register('Control+Alt+R', () => { showWindow(); win.webContents.send('focus-new'); });
  const reapply = () => setTimeout(() => setMode(state.prefs.mode, false), 300);
  screen.on('display-metrics-changed', reapply); screen.on('display-added', reapply); screen.on('display-removed', reapply);
  // Catch up after sleep: run a tick when the machine wakes.
  require('electron').powerMonitor.on('resume', () => setTimeout(tick, 3000));
});
app.on('before-quit', () => { quitting = true; });
app.on('will-quit', () => globalShortcut.unregisterAll());
app.on('window-all-closed', e => e.preventDefault());
