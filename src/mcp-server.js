#!/usr/bin/env node
// Sticky Reminders MCP server: lets Claude add, list, complete and snooze reminders.
// Speaks MCP (JSON-RPC 2.0, one message per line) on stdin/stdout. No dependencies.
// Run with the app's own exe: ELECTRON_RUN_AS_NODE=1 "Sticky Reminders.exe" "<resources>\mcp\mcp-server.js"
'use strict';
const core = require('./core');
const VERSION = '1.0.0';
const P = core.paths();

// Current state = saved file + changes still waiting in the inbox.
function current() {
  const s = core.load(P.file);
  for (const { op } of core.pendingOps(P.inbox)) { if (op) try { core.applyOp(s, op); } catch {} }
  core.wakeDue(s);
  return s;
}

const fmt = ms => new Date(ms).toLocaleString('en-GB', { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
const line = (t, i) => `${i != null ? i + 1 + '. ' : ''}[${t.id}] ${t.title}` +
  [t.urgent && 'urgent', t.note, t.source === 'claude' && 'added by Claude', t.snoozeUntil && 'snoozed until ' + fmt(t.snoozeUntil), t.done && 'done']
    .filter(Boolean).map(x => ' · ' + x).join('');

const tools = [
  { name: 'add_reminder', description: 'Add a reminder to the user\'s Sticky Reminders desktop app. Use remind_at to make it appear later (it stays hidden until then, then pops up).',
    inputSchema: { type: 'object', properties: {
      title: { type: 'string', description: 'What to do, short and specific' },
      note: { type: 'string', description: 'Optional short detail, e.g. "Today 3pm" or "before Friday"' },
      urgent: { type: 'boolean', description: 'Mark as urgent (red note)' },
      remind_at: { type: 'string', description: 'Optional: when it should appear. "HH:MM" (today, or tomorrow if passed), "1h", "tomorrow", "week", or ISO 8601 local date-time' },
      position: { type: 'string', enum: ['top', 'bottom'], description: 'Where in the list. Default top.' } },
      required: ['title'] } },
  { name: 'list_reminders', description: 'List the user\'s reminders in priority order, with ids.',
    inputSchema: { type: 'object', properties: { include_done: { type: 'boolean', description: 'Also list completed reminders' } } } },
  { name: 'complete_reminder', description: 'Mark a reminder as done. id can be the id or a unique part of the title.',
    inputSchema: { type: 'object', properties: { id: { type: 'string' }, undo: { type: 'boolean', description: 'Re-open a completed reminder instead' } }, required: ['id'] } },
  { name: 'snooze_reminder', description: 'Hide a reminder until a time, when it comes back to the top.',
    inputSchema: { type: 'object', properties: { id: { type: 'string' }, until: { type: 'string', description: '"1h", "tomorrow" (8am), "week" (8am in 7 days), "HH:MM" or ISO 8601 local date-time' } }, required: ['id', 'until'] } },
  { name: 'update_reminder', description: 'Change a reminder\'s title, note or urgency.',
    inputSchema: { type: 'object', properties: { id: { type: 'string' }, title: { type: 'string' }, note: { type: 'string' }, urgent: { type: 'boolean' } }, required: ['id'] } },
  { name: 'move_reminder', description: 'Reprioritise: move an open reminder to "top", "bottom", "up", "down" or a 1-based position.',
    inputSchema: { type: 'object', properties: { id: { type: 'string' }, to: { type: 'string' } }, required: ['id', 'to'] } },
  { name: 'delete_reminder', description: 'Delete a reminder permanently. Prefer complete_reminder unless the user asks to delete.',
    inputSchema: { type: 'object', properties: { id: { type: 'string' } }, required: ['id'] } }
];

const ARRIVE = ' It will show in Sticky Reminders within a few seconds (or when the app next opens).';

function call(name, a = {}) {
  const s = current();
  const send = op => { const copy = JSON.parse(JSON.stringify(s)); const t = core.applyOp(copy, op); core.queueOp(P.inbox, op); return t; };
  switch (name) {
    case 'add_reminder': {
      const task = { id: core.newId(), title: a.title, note: a.note, urgent: a.urgent, source: 'claude' };
      if (a.remind_at) task.snoozeUntil = core.resolveWhen(a.remind_at, s.prefs);
      const t = send({ op: 'add', task, position: a.position === 'bottom' ? 'bottom' : 'top' });
      return `Added [${t.id}] "${t.title}"` + (t.snoozeUntil ? `, appearing ${fmt(t.snoozeUntil)}.` : '.') + ARRIVE;
    }
    case 'list_reminders': {
      const open = core.activeTasks(s), sn = s.tasks.filter(t => !t.done && t.snoozeUntil), dn = s.tasks.filter(t => t.done);
      let out = open.length ? 'To do:\n' + open.map(line).join('\n') : 'Nothing open.';
      if (sn.length) out += '\n\nSnoozed:\n' + sn.map(t => line(t)).join('\n');
      if (a.include_done && dn.length) out += '\n\nDone:\n' + dn.map(t => line(t)).join('\n');
      return out;
    }
    case 'complete_reminder': { const t = core.find(s, a.id); send({ op: 'complete', id: t.id, done: !a.undo }); return `${a.undo ? 'Re-opened' : 'Completed'} "${t.title}".`; }
    case 'snooze_reminder': { const t = core.find(s, a.id); const until = core.resolveWhen(a.until, s.prefs); send({ op: 'snooze', id: t.id, until }); return `Snoozed "${t.title}" until ${fmt(until)}.`; }
    case 'update_reminder': { const t = core.find(s, a.id); send({ op: 'update', id: t.id, title: a.title, note: a.note, urgent: a.urgent }); return `Updated "${t.title}".`; }
    case 'move_reminder': { const t = core.find(s, a.id); send({ op: 'move', id: t.id, to: a.to }); return `Moved "${t.title}" to ${a.to}.`; }
    case 'delete_reminder': { const t = core.find(s, a.id); send({ op: 'delete', id: t.id }); return `Deleted "${t.title}".`; }
    default: throw new Error('Unknown tool ' + name);
  }
}

function reply(id, result, error) {
  process.stdout.write(JSON.stringify(error ? { jsonrpc: '2.0', id, error } : { jsonrpc: '2.0', id, result }) + '\n');
}

function handle(msg) {
  const { id, method, params = {} } = msg;
  if (id === undefined || id === null) return; // notification
  try {
    if (method === 'initialize') return reply(id, { protocolVersion: params.protocolVersion || '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'sticky-reminders', version: VERSION },
      instructions: 'Manages the user\'s Sticky Reminders desktop app. Use add_reminder when the user says "remind me to…". Times are the user\'s local time.' });
    if (method === 'ping') return reply(id, {});
    if (method === 'tools/list') return reply(id, { tools });
    if (method === 'tools/call') {
      try { return reply(id, { content: [{ type: 'text', text: call(params.name, params.arguments) }] }); }
      catch (e) { return reply(id, { content: [{ type: 'text', text: e.message }], isError: true }); }
    }
    if (method === 'resources/list') return reply(id, { resources: [] });
    if (method === 'prompts/list') return reply(id, { prompts: [] });
    reply(id, null, { code: -32601, message: 'Method not found: ' + method });
  } catch (e) { reply(id, null, { code: -32603, message: e.message }); }
}

let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', chunk => {
  buf += chunk;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const l = buf.slice(0, i).trim(); buf = buf.slice(i + 1);
    if (!l) continue;
    let msg; try { msg = JSON.parse(l); } catch { reply(null, null, { code: -32700, message: 'Parse error' }); continue; }
    Array.isArray(msg) ? msg.forEach(handle) : handle(msg);
  }
});
process.stdin.on('end', () => process.exit(0));
