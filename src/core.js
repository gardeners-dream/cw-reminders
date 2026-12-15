// Shared logic for the app and the Claude (MCP) add-on.
// Plain Node: no Electron imports, so the MCP server can use it too.
'use strict';
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const os = require('os');

const APP_DIR_NAME = 'Sticky Reminders';
const COLOURS = 4; // yellow, green, orange, pink (urgent = red, Claude = blue)

function dataDir() {
  if (process.env.STICKY_REMINDERS_DIR) return process.env.STICKY_REMINDERS_DIR;
  const base = process.env.APPDATA ||
    (process.platform === 'darwin' ? path.join(os.homedir(), 'Library', 'Application Support') : path.join(os.homedir(), '.config'));
  return path.join(base, APP_DIR_NAME);
}
const paths = (dir = dataDir()) => ({ dir, file: path.join(dir, 'reminders.json'), inbox: path.join(dir, 'inbox') });

const newId = () => crypto.randomUUID().replace(/-/g, '').slice(0, 8);

function defaultState() {
  return {
    version: 1,
    tasks: [],
    prefs: { mode: 'corner', nudges: true, interval: 60, dailyTime: '09:00', weekends: false, startHour: 8, endHour: 17, sound: true, onTop: false, snap: true }
  };
}

function load(file) {
  const def = defaultState();
  let raw;
  try { raw = fs.readFileSync(file, 'utf8'); } catch { return def; }
  try {
    const s = JSON.parse(raw);
    return { ...def, ...s, tasks: Array.isArray(s.tasks) ? s.tasks : [], prefs: { ...def.prefs, ...(s.prefs || {}) } };
  } catch {
    // Keep the unreadable file for recovery rather than losing it.
    try { fs.copyFileSync(file, file + '.corrupt-' + Date.now()); } catch {}
    return def;
  }
}

function writeAtomic(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const tmp = file + '.' + process.pid + '.' + newId() + '.tmp';
  fs.writeFileSync(tmp, text);
  fs.renameSync(tmp, file);
}
const save = (file, state) => writeAtomic(file, JSON.stringify(state, null, 2));

// Turn "1h", "tomorrow", "week", "15:30", an ISO date or a number into a timestamp.
function resolveWhen(spec, prefs = defaultState().prefs, now = Date.now()) {
  if (typeof spec === 'number' && isFinite(spec)) return spec;
  const s = String(spec || '').trim().toLowerCase();
  const start = prefs.startHour ?? 8;
  const at = (daysAhead) => { const d = new Date(now); d.setDate(d.getDate() + daysAhead); d.setHours(start, 0, 0, 0); return d.getTime(); };
  if (s === '1h' || s === 'hour' || s === 'in 1 hour') return now + 3600e3;
  if (s === 'tomorrow' || s === 'day' || s === '1d') return at(1);
  if (s === 'week' || s === 'next week' || s === '1w') return at(7);
  const hm = s.match(/^(\d{1,2})[:.](\d{2})$/);
  if (hm) {
    const d = new Date(now); d.setHours(+hm[1], +hm[2], 0, 0);
    if (+hm[1] > 23 || +hm[2] > 59) throw new Error(`"${spec}" is not a valid time`);
    if (d.getTime() <= now) d.setDate(d.getDate() + 1);
    return d.getTime();
  }
  const t = Date.parse(spec);
  if (!isNaN(t)) return t;
  throw new Error(`Couldn't understand the time "${spec}". Use 1h, tomorrow, week, HH:MM or an ISO date-time.`);
}

const isActive = t => !t.done && !t.snoozeUntil;
const activeTasks = s => s.tasks.filter(isActive);

// Find by id, id prefix, or a unique piece of the title.
function find(state, ref) {
  if (!ref) throw new Error('No reminder given');
  const r = String(ref).trim().toLowerCase();
  let hit = state.tasks.find(t => t.id === r) || state.tasks.filter(t => t.id.startsWith(r)).length === 1 && state.tasks.find(t => t.id.startsWith(r));
  if (hit) return hit;
  const m = state.tasks.filter(t => t.title.toLowerCase().includes(r));
  const open = m.filter(t => !t.done);
  if (open.length === 1) return open[0];
  if (m.length === 1) return m[0];
  if (!m.length) throw new Error(`No reminder matches "${ref}"`);
  throw new Error(`"${ref}" matches ${m.length} reminders; use the id instead`);
}

function makeTask(t, now) {
  const title = String(t.title || '').trim();
  if (!title) throw new Error('A reminder needs a title');
  return {
    id: t.id || newId(),
    title: title.slice(0, 300),
    note: t.note ? String(t.note).slice(0, 200) : '',
    urgent: !!t.urgent,
    source: t.source === 'claude' ? 'claude' : 'me',
    color: Number.isInteger(t.color) ? t.color : Math.floor(Math.random() * COLOURS),
    created: now,
    done: false,
    snoozeUntil: t.snoozeUntil ? resolveWhen(t.snoozeUntil, undefined, now) : null
  };
}

// Apply one change. Mutates state; returns the affected task (if any).
function applyOp(state, op, now = Date.now()) {
  const T = state.tasks;
  switch (op.op) {
    case 'add': {
      const task = makeTask(op.task || {}, now);
      if (task.snoozeUntil) task.snoozeUntil = resolveWhen(op.task.snoozeUntil, state.prefs, now);
      if (T.some(t => t.id === task.id)) return T.find(t => t.id === task.id); // replayed op
      if (op.position === 'top') {
        const i = T.findIndex(isActive);
        T.splice(i < 0 ? 0 : i, 0, task);
      } else {
        let last = -1; T.forEach((t, i) => { if (isActive(t)) last = i; });
        T.splice(last + 1, 0, task);
      }
      return task;
    }
    case 'complete': { const t = find(state, op.id); t.done = op.done !== false; t.doneAt = t.done ? now : null; if (t.done) t.snoozeUntil = null; return t; }
    case 'snooze': { const t = find(state, op.id); t.snoozeUntil = resolveWhen(op.until, state.prefs, now); t.done = false; return t; }
    case 'unsnooze': { const t = find(state, op.id); t.snoozeUntil = null; t.done = false; return t; }
    case 'update': {
      const t = find(state, op.id);
      if (op.title !== undefined) { const v = String(op.title).trim(); if (!v) throw new Error('Title cannot be empty'); t.title = v.slice(0, 300); }
      if (op.note !== undefined) t.note = String(op.note || '').slice(0, 200);
      if (op.urgent !== undefined) t.urgent = !!op.urgent;
      return t;
    }
    case 'delete': { const t = find(state, op.id); state.tasks = T.filter(x => x !== t); return t; }
    case 'reorder': {
      const ids = (op.ids || []).filter(id => T.some(t => t.id === id));
      const moved = ids.map(id => T.find(t => t.id === id));
      state.tasks = [...moved, ...T.filter(t => !ids.includes(t.id))];
      return null;
    }
    case 'move': {
      const t = find(state, op.id), act = activeTasks(state);
      let i = act.indexOf(t); if (i < 0) throw new Error('Only open reminders can be moved');
      let j = op.to === 'top' ? 0 : op.to === 'bottom' ? act.length - 1 : op.to === 'up' ? i - 1 : op.to === 'down' ? i + 1 : Number(op.to) - 1;
      if (!Number.isFinite(j)) throw new Error('Unknown position');
      j = Math.max(0, Math.min(act.length - 1, j));
      act.splice(i, 1); act.splice(j, 0, t);
      state.tasks = [...act, ...T.filter(x => !isActive(x))];
      return t;
    }
    case 'clearDone': state.tasks = T.filter(t => !t.done); return null;
    case 'prefs': Object.assign(state.prefs, op.prefs || {}); return null;
    default: throw new Error('Unknown operation ' + op.op);
  }
}

// Bring back snoozed reminders whose time has come.
function wakeDue(state, now = Date.now()) {
  const woke = state.tasks.filter(t => !t.done && t.snoozeUntil && t.snoozeUntil <= now);
  woke.forEach(t => { t.snoozeUntil = null; t.returned = now; });
  // Returned reminders go to the top of the list.
  if (woke.length) state.tasks = [...woke, ...state.tasks.filter(t => !woke.includes(t))];
  return woke;
}

// Pop-up schedule. interval: 30, 60, 120 or 240 minutes, counted from startHour
// (so 30 = on the hour and half past, 60 = on the hour) up to endHour:00, or
// 'daily' at dailyTime ("HH:MM"). Weekends are skipped unless prefs.weekends.
const INTERVALS = [30, 60, 120, 240, 'daily'];
function isNudgeTime(prefs, d = new Date()) {
  if (!prefs.nudges) return false;
  const day = d.getDay();
  if (!prefs.weekends && (day === 0 || day === 6)) return false;
  const iv = INTERVALS.includes(prefs.interval) ? prefs.interval : 60;
  const mins = d.getHours() * 60 + d.getMinutes();
  if (iv === 'daily') {
    const m = String(prefs.dailyTime || '09:00').match(/^(\d{1,2}):(\d{2})$/);
    return !!m && mins === (+m[1]) * 60 + (+m[2]);
  }
  const start = (prefs.startHour ?? 8) * 60, end = (prefs.endHour ?? 17) * 60;
  return mins >= start && mins <= end && (mins - start) % iv === 0;
}
// The pop-up time that is due now: one that passed less than `grace` ms ago.
function dueNudge(prefs, now = new Date(), grace = 10 * 60e3) {
  const d = new Date(now); d.setSeconds(0, 0);
  for (let i = 0; i * 60e3 < grace; i++) {
    if (isNudgeTime(prefs, d)) return d;
    d.setMinutes(d.getMinutes() - 1);
  }
  return null;
}
function nextNudge(prefs, now = new Date()) {
  if (!prefs.nudges) return null;
  const d = new Date(now); d.setSeconds(0, 0);
  for (let i = 0; i < 60 * 24 * 9; i++) { d.setMinutes(d.getMinutes() + 1); if (isNudgeTime(prefs, d)) return d; }
  return null;
}

// Inbox: other programs (the Claude add-on) drop one JSON file per change here.
function queueOp(inbox, op) {
  fs.mkdirSync(inbox, { recursive: true });
  const name = `${Date.now()}-${newId()}`;
  const tmp = path.join(inbox, name + '.tmp');
  fs.writeFileSync(tmp, JSON.stringify(op));
  fs.renameSync(tmp, path.join(inbox, name + '.json'));
}
function pendingOps(inbox) {
  let files = [];
  try { files = fs.readdirSync(inbox).filter(f => f.endsWith('.json')).sort(); } catch { return []; }
  return files.map(f => { const p = path.join(inbox, f); try { return { file: p, op: JSON.parse(fs.readFileSync(p, 'utf8')) }; } catch { return { file: p, op: null }; } });
}

module.exports = { APP_DIR_NAME, COLOURS, dataDir, paths, newId, defaultState, load, save, writeAtomic, resolveWhen, isActive, activeTasks, find, applyOp, wakeDue, INTERVALS, isNudgeTime, dueNudge, nextNudge, queueOp, pendingOps };
