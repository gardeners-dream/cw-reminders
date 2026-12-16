// Drives the real interface (ui/) in Chromium with the app behind it replaced by
// a small stand-in, and checks what the page shows and what it asks the app to do.
// The reminder logic itself is tested in Rust (src-tauri/src/core_tests.rs).
//   npm i -D playwright && npx playwright install chromium   (once)
'use strict';
const assert = require('assert');
const path = require('path');
let chromium;
try { ({ chromium } = require('playwright')); }
catch { console.log('ui: skipped (Playwright is not installed)'); process.exit(0); }

// Runs inside the page before its own script: a stand-in for the app.
function fakeApp() {
  const now = Date.now();
  const task = (id, title, extra = {}) => ({ id, title, note: '', urgent: false, source: 'me', color: 0, created: now, done: false, snoozeUntil: null, ...extra });
  const state = {
    version: 1,
    tasks: [task('aaaa1111', 'Water the ferns'), task('bbbb2222', 'Order compost', { note: 'Before Friday', color: 1 }), task('cccc3333', 'Call the nursery', { urgent: true }),
      task('dddd4444', 'From Claude', { source: 'claude' }), task('eeee5555', 'Already done', { done: true, doneAt: now }), task('ffff6666', 'Snoozed one', { snoozeUntil: now + 3600e3 }),
      task('gggg7777', 'Weekly stock report', { due: now - 60e3, repeat: 'weekly' })],
    prefs: { mode: 'tall', nudges: true, interval: 60, dailyTime: '09:00', weekends: false, startHour: 8, endHour: 17, sound: false, onTop: false, snap: true }
  };
  const undo = [], calls = [];
  const push = (name, data) => window.__sr(name, data === undefined ? null : JSON.parse(JSON.stringify(data)));
  const find = id => state.tasks.find(t => t.id === id);
  function apply(op) {
    if (op.op === 'undo') { if (!undo.length) return { ok: false, error: 'Nothing to undo' }; [state.tasks, state.prefs.sections] = undo.pop(); return { ok: true }; }
    if (op.op !== 'prefs') undo.push(JSON.parse(JSON.stringify([state.tasks, state.prefs.sections || null])));
    const file = (t, from) => { for (const k of ['day', 'section']) if (k in from) { if (from[k] == null) delete t[k]; else t[k] = from[k]; } };
    const t = op.id && find(op.id);
    if (op.op === 'add') { if (!op.task.title) return { ok: false, error: 'A reminder needs a title' }; const n = task(Math.random().toString(16).slice(2, 10), op.task.title, { urgent: !!op.task.urgent }); file(n, op.task); state.tasks.push(n); }
    else if (op.op === 'complete') { t.done = op.done !== false; t.doneAt = now; }
    else if (op.op === 'snooze') { t.snoozeUntil = now + 86400e3; }
    else if (op.op === 'unsnooze') { t.snoozeUntil = null; }
    else if (op.op === 'update') { for (const k of ['title', 'urgent', 'color', 'due', 'repeat']) if (op[k] !== undefined) t[k] = op[k]; if (op.color !== undefined) t.colorSet = true; if (typeof op.due === 'string') t.due = Date.parse(op.due); file(t, op); }
    else if (op.op === 'place') {
      file(t, op);
      const other = op.before || op.after, rest = state.tasks.filter(x => x !== t), j = rest.findIndex(x => x.id === other);
      if (j > -1) { rest.splice(j + (op.before ? 0 : 1), 0, t); state.tasks = rest; }
    }
    else if (op.op === 'section') {
      const S = state.prefs.sections, i = S.findIndex(x => x.id === op.id);
      if (op.action === 'add') S.splice(op.after ? S.findIndex(x => x.id === op.after) + 1 : S.length, 0, { id: op.id, name: op.name });
      else if (op.action === 'rename') S[i].name = op.name;
      else if (op.action === 'collapse') S[i].collapsed = op.collapsed;
      else if (op.action === 'move') { const [x] = S.splice(i, 1); S.splice(i + (op.to === 'up' ? -1 : 1), 0, x); }
      else if (op.action === 'delete') { S.splice(i, 1); state.tasks.forEach(x => { if (x.section === op.id) delete x.section; }); }
    }
    else if (op.op === 'delete') { state.tasks = state.tasks.filter(x => x !== t); }
    else if (op.op === 'reorder') { state.tasks = [...op.ids.map(find), ...state.tasks.filter(x => !op.ids.includes(x.id))]; }
    else if (op.op === 'move') { state.tasks = [t, ...state.tasks.filter(x => x !== t)]; }
    else if (op.op === 'clearDone') { state.tasks = state.tasks.filter(x => !x.done); }
    else if (op.op === 'prefs') { Object.assign(state.prefs, op.prefs); if (state.prefs.layout === 'custom' && !state.prefs.sections) state.prefs.sections = [{ id: 'sec0todo', name: 'To do' }]; }
    return { ok: true };
  }
  const update = { state: 'idle', version: null, percent: 0, current: '2.0.0', supported: true };
  window.__fake = { calls, state, push };
  window.__TAURI_INTERNALS__ = {
    invoke: async (cmd, args = {}) => {
      calls.push([cmd, args]);
      if (cmd === 'init') return JSON.parse(JSON.stringify({ state, mode: state.prefs.mode, update, next: now + 1800e3 }));
      if (cmd === 'act') { const r = apply(args.op); if (r.ok) setTimeout(() => push('state', state)); return r; }
      if (cmd === 'set_mode') { state.prefs.mode = args.mode; setTimeout(() => push('mode', args.mode)); }
      if (cmd === 'next_nudge') return state.prefs.nudges ? now + 1800e3 : null;
      if (cmd === 'autostart') return true;
      if (cmd === 'parse_preview' && state.prefs.layout === 'days' && / tomorrow$/.test(args.text)) { const d = new Date(now + 864e5); return { title: 'x', at: null, due: null, repeat: null, day: `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}` }; }
      if (cmd === 'parse_preview') { const m = /^(.*) at 3pm$/.exec(args.text); return m ? { title: m[1], at: now + 3600e3, due: null, repeat: null } : / every day$/.test(args.text) ? { title: 'x', at: null, due: null, repeat: 'daily' } : { title: args.text, at: null, due: null, repeat: null }; }
      if (cmd === 'pause') { state.prefs.pausedUntil = args.until ? now + 3600e3 : null; setTimeout(() => push('state', state)); }
      return null;
    }
  };
}

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 607, height: 1000 }, colorScheme: process.env.DARK ? 'dark' : 'light' });
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', m => { if (m.type() === 'error') errors.push(m.text()); });
  await page.addInitScript(fakeApp);
  // Served over http, as in the app (fonts and scripts behave differently from file://).
  const ui = path.join(__dirname, '..', 'ui'), types = { html: 'text/html', css: 'text/css', js: 'text/javascript', woff2: 'font/woff2' };
  const server = require('http').createServer((req, res) => {
    const file = path.join(ui, path.basename(req.url.split('?')[0]) || 'index.html');
    require('fs').readFile(file, (err, data) => { res.writeHead(err ? 404 : 200, { 'Content-Type': types[file.split('.').pop()] || 'text/plain' }); res.end(err ? '' : data); });
  });
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
  const calls = name => page.evaluate(n => window.__fake.calls.filter(c => c[0] === n).map(c => c[1]), name);
  const lastOp = async () => (await calls('act')).pop().op;
  const titles = () => page.$$eval('#act .row b', e => e.map(x => x.textContent));
  // What the banner shows: its text and the buttons that are visible.
  const banner = () => page.$eval('#banner', e => e.classList.contains('show') ? [...e.children].filter(x => getComputedStyle(x).display !== 'none').map(x => x.textContent).join('').trim() : '');
  const push = (name, data) => page.evaluate(([n, d]) => window.__fake.push(n, d), [name, data]);
  const settle = () => page.waitForTimeout(60);

  // first draw: one request for everything, then "ready" exactly once
  await page.waitForSelector('#act .row');
  await page.waitForFunction(() => window.__fake.calls.some(c => c[0] === 'ready'));
  assert.strictEqual((await calls('init')).length, 1);
  assert.strictEqual((await calls('ready')).length, 1);
  assert.deepStrictEqual(await titles(), ['Water the ferns', 'Order compost', 'Call the nursery', 'From Claude', 'Weekly stock report']);
  assert.match(await page.textContent('#sub'), /^5 to do · next pop-up \d\d:\d\d$/);
  // overdue: red, says so, shows its repeat
  assert.match(await page.textContent('.row[data-id=gggg7777] .m'), /^Overdue · was due \d\d:\d\d · ↻ Weekly$/);
  assert.strictEqual(await page.$eval('.row[data-id=gggg7777]', e => e.style.getPropertyValue('--c')), '#ff9d92');
  await page.evaluate(() => { const f = window.__fake; f.state.tasks = f.state.tasks.filter(t => t.id !== 'gggg7777'); f.push('state', f.state); });
  assert.ok(await page.$eval('#win', e => e.classList.contains('m-tall')));
  assert.ok(await page.$eval('[data-m=tall]', e => e.classList.contains('on')));
  assert.match(await page.textContent('#act .row:nth-child(3) .m'), /Urgent/);
  assert.match(await page.textContent('#act .row:nth-child(4) .m'), /via Claude/);
  assert.match(await page.textContent('.sec[data-s=snz] button'), /Snoozed · 1/);
  assert.match(await page.textContent('.sec[data-s=done] button'), /Completed · 1/);
  assert.strictEqual(await page.evaluate(() => getComputedStyle(document.querySelector('.hd h1')).fontFamily.split(',')[0]), 'Caveat');

  // add, and "!" for urgent
  await page.fill('#inp', 'Buy bulbs'); await page.press('#inp', 'Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Buy bulbs', urgent: false }, parse: true });
  await page.fill('#inp', '!  Pay the invoice'); await page.press('#inp', 'Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Pay the invoice', urgent: true }, parse: true });
  // a time in the text: the hint shows how it was read; clicking the hint keeps the words as typed
  await page.fill('#inp', 'Call the bank at 3pm');
  await page.waitForSelector('#when:not([hidden])');
  assert.match(await page.textContent('#when'), /^⏰ \d\d:\d\d$/);
  await page.press('#inp', 'Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Call the bank at 3pm', urgent: false }, parse: true });
  assert.ok(await page.isHidden('#when'));
  await page.fill('#inp', 'Water the ferns every day');
  await page.waitForFunction(() => document.querySelector('#when').textContent === '↻ Daily');
  await page.click('#when');
  assert.ok(await page.isHidden('#when'));
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'inp');
  await page.press('#inp', 'Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Water the ferns every day', urgent: false }, parse: false });
  await page.waitForSelector('text=Pay the invoice');
  assert.strictEqual(await page.inputValue('#inp'), '');

  // tick to complete, banner offers Undo, undo puts it back
  await page.click('#act .row:first-child .chk');
  await page.waitForFunction(() => document.querySelector('#bannerText').textContent === 'Done');
  assert.deepStrictEqual(await lastOp(), { op: 'complete', id: 'aaaa1111' });
  assert.ok(!(await titles()).includes('Water the ferns'));
  await page.click('#bannerAct');
  await page.waitForSelector('#act .row b:text("Water the ferns")');
  assert.deepStrictEqual(await lastOp(), { op: 'undo' });

  // snooze from the clock
  await page.click('#act .row[data-id=bbbb2222] .zz');
  {
    const d = new Date(), presets = ['In 1 hour', d.getHours() < 14 && 'This afternoon', 'Tomorrow', d.getDay() !== 0 && 'Monday morning', 'Next week'].filter(Boolean);
    assert.deepStrictEqual(await page.$$eval('.menu [data-u] b', e => e.map(x => x.textContent)), presets);
  }
  await page.click('.menu [data-u=tomorrow]');
  assert.deepStrictEqual(await lastOp(), { op: 'snooze', id: 'bbbb2222', until: 'tomorrow' });
  await page.waitForFunction(() => /Snoozed · 2/.test(document.querySelector('.sec[data-s=snz] button').textContent));
  await page.click('.sec[data-s=snz] [data-a=sec]');
  await page.click('.row.snzd[data-id=bbbb2222] .chk'); // put back
  assert.deepStrictEqual(await lastOp(), { op: 'unsnooze', id: 'bbbb2222' });
  await settle();

  // right-click menu: edit in place
  await page.click('#act .row[data-id=cccc3333] .tx', { button: 'right' });
  assert.deepStrictEqual(await page.$$eval('.menu button b', e => e.map(x => x.textContent)), ['Edit', 'Not urgent', 'Move to top', 'Snooze…', 'Delete']);
  await page.click('.menu [data-c=edit]');
  await page.fill('#edit', 'Call the nursery today'); await page.press('#edit', 'Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'cccc3333', title: 'Call the nursery today' });
  await page.waitForSelector('text=Call the nursery today');
  // ... colour, repeat and due date from the same menu
  const rowMenu = id => page.click(`#act .row[data-id=${id}] .tx`, { button: 'right' });
  await settle(); await rowMenu('aaaa1111');
  assert.strictEqual(await page.$$eval('.menu .sw button', e => e.length), 5);
  assert.ok(await page.$eval('.menu .sw [data-col="0"]', e => e.classList.contains('on')));
  await page.click('.menu .sw [data-col="2"]');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'aaaa1111', color: 2 });
  await page.waitForFunction(() => document.querySelector('.row[data-id=aaaa1111]').style.getPropertyValue('--c') === '#ffca8c');
  await rowMenu('dddd4444');
  assert.ok(await page.$eval('.menu .sw [data-col="4"]', e => e.classList.contains('on')), "Claude's notes start blue");
  await page.click('.menu [data-rep=weekdays]');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'dddd4444', repeat: 'weekdays' });
  await page.waitForFunction(() => /↻ Weekdays/.test(document.querySelector('.row[data-id=dddd4444] .m').textContent));
  await rowMenu('dddd4444');
  assert.ok(await page.$eval('.menu [data-rep=weekdays]', e => e.classList.contains('on')));
  await page.click('.menu [data-rep=""]');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'dddd4444', repeat: null });
  await settle(); await rowMenu('dddd4444');
  await page.fill('#dueT', '2030-01-02T15:30'); await page.click('.menu [data-c=due]');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'dddd4444', due: '2030-01-02T15:30' });
  await settle(); await rowMenu('dddd4444');
  assert.strictEqual(await page.inputValue('#dueT'), '2030-01-02T15:30');
  await page.click('.menu [data-c=nodue]');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'dddd4444', due: null });
  await settle();

  // keyboard: select with arrows, U = urgent, Alt+Up = move, Delete, Ctrl+Z
  await page.click('.hd h1 small'); // somewhere neutral
  await page.keyboard.press('ArrowDown'); await page.keyboard.press('ArrowDown');
  const sel = await page.$eval('.row.sel', e => e.dataset.id);
  const wasUrgent = await page.evaluate(id => window.__fake.state.tasks.find(t => t.id === id).urgent, sel);
  await page.keyboard.press('u');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: sel, urgent: !wasUrgent });
  await settle();
  await page.keyboard.press('Alt+ArrowUp');
  assert.deepStrictEqual(await lastOp(), { op: 'move', id: sel, to: 'up' });
  await settle();
  await page.keyboard.press('Delete');
  assert.deepStrictEqual(await lastOp(), { op: 'delete', id: sel });
  await page.waitForFunction(() => document.querySelector('#bannerText').textContent === 'Deleted');
  await page.keyboard.press('Control+z');
  assert.deepStrictEqual(await lastOp(), { op: 'undo' });
  await settle();

  // drag the last note to the top
  const before = await page.$$eval('#act .row', e => e.map(x => x.dataset.id));
  const rows = await page.$$('#act .row');
  const first = await rows[0].boundingBox(), last = await rows[rows.length - 1].boundingBox();
  await page.mouse.move(last.x + last.width / 2, last.y + last.height / 2); await page.mouse.down();
  await page.mouse.move(last.x + last.width / 2, last.y - 10, { steps: 5 });
  // a quick drag: big steps, as a real hand makes
  await page.mouse.move(first.x + first.width / 2, first.y + 4, { steps: 6 }); await page.mouse.up();
  const op = await lastOp();
  assert.strictEqual(op.op, 'reorder');
  assert.deepStrictEqual(op.ids, [before[before.length - 1], ...before.slice(0, -1)]);
  await settle();

  // search: Ctrl+F filters every section; a filtered list can't be dragged; Esc closes it
  await page.click('.hd h1 small');
  await page.keyboard.press('Control+f');
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'search');
  await page.keyboard.type('NURS');
  assert.deepStrictEqual(await titles(), ['Call the nursery today']);
  assert.strictEqual(await page.textContent('#act .row mark'), 'nurs');
  await page.fill('#search', 'already');
  await page.waitForSelector('.sec.open[data-s=done] .row');
  assert.deepStrictEqual(await titles(), []);
  await page.fill('#search', 'zzz');
  assert.match(await page.textContent('.empty'), /No matches/);
  await page.press('#search', 'Escape');
  assert.ok(await page.isHidden('#searchBar'));
  assert.strictEqual((await titles()).length, await page.evaluate(() => window.__fake.state.tasks.filter(t => !t.done && !t.snoozeUntil).length));

  // window sizes: buttons and Ctrl+1..4 ask the app; the page follows what the app says
  await page.click('[data-m=centre]');
  await page.keyboard.press('Control+1');
  assert.deepStrictEqual(await calls('set_mode'), [{ mode: 'centre' }, { mode: 'corner' }]);
  await page.waitForFunction(() => document.querySelector('#win').classList.contains('m-corner'));
  assert.strictEqual(await page.isVisible('.sec'), false, 'corner hides the extra sections');
  await push('mode', 'tall');
  await page.waitForFunction(() => document.querySelector('#win').classList.contains('m-tall'));

  // the title area drags the window; double-click toggles full screen; buttons there do neither
  const hd = await page.$eval('.hd h1', e => { const r = e.getBoundingClientRect(); return { x: r.left + 150, y: r.top + 10 }; });
  const dragsBefore = (await calls('start_drag')).length;
  await page.mouse.click(hd.x, hd.y);
  assert.strictEqual((await calls('start_drag')).length, dragsBefore + 1);
  await page.mouse.dblclick(hd.x, hd.y);
  assert.strictEqual((await calls('toggle_full')).length, 1);
  const drags = (await calls('start_drag')).length;
  await page.click('#bAdd');
  assert.strictEqual((await calls('start_drag')).length, drags);
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'inp');

  // pause pop-ups from the ⋯ menu
  await page.click('#bMore'); await page.click('.menu [data-c=p1h]');
  assert.deepStrictEqual((await calls('pause')).pop(), { until: '1h' });
  await page.waitForFunction(() => /pop-ups paused until \d\d:\d\d$/.test(document.querySelector('#sub').textContent));
  await page.click('#bMore');
  assert.match(await page.textContent('.menu [data-c=resume]'), /Resume pop-ups/);
  await page.click('.menu [data-c=resume]');
  assert.deepStrictEqual((await calls('pause')).pop(), { until: null });
  await page.waitForFunction(() => /next pop-up/.test(document.querySelector('#sub').textContent));

  // settings
  await page.click('#bMore'); await page.click('.menu [data-c=set]');
  assert.ok(await page.isVisible('#settings'));
  assert.strictEqual(await page.inputValue('#sInt'), '60');
  assert.strictEqual(await page.isChecked('#sAuto'), true);
  assert.ok(await page.isHidden('#fDaily'));
  await page.selectOption('#sInt', 'daily');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { nudges: true, interval: 'daily' } });
  await page.waitForSelector('#fDaily', { state: 'visible' });
  assert.ok(await page.isHidden('#fHours'));
  await page.selectOption('#sInt', '30');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { nudges: true, interval: 30 } });
  await page.selectOption('#sStart', '19');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { startHour: 19, endHour: 19 } });
  await page.click('#sWeekends');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { weekends: true } });
  await page.click('#sAuto');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { autostart: false } });
  assert.strictEqual(await page.isChecked('#sClear'), true);
  await page.click('#sClear');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { autoClear: false } });
  await page.selectOption('#sInt', 'off');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { nudges: false } });
  await page.waitForFunction(() => document.querySelector('#sNext').textContent === 'Pop-ups are off.');
  assert.strictEqual(await page.textContent('#sVer'), 'Sticky Reminders 2.0.0');
  await push('open-settings'); // from the tray
  await page.click('#sUpd');
  assert.ok(await page.isHidden('#settings'));
  assert.strictEqual((await calls('update_check')).length, 1);

  // updates: every state the app can report
  const u = extra => push('update', { state: 'idle', version: null, percent: 0, current: '2.0.0', supported: true, manual: true, ...extra });
  await u({ state: 'checking' }); assert.strictEqual(await banner(), 'Checking for updates…');
  await u({ state: 'none' }); assert.match(await banner(), /^You're up to date \(version 2\.0\.0\)\./);
  await u({ state: 'error', error: 'no connection' }); assert.match(await banner(), /^Couldn't check for updates: no connection/);
  await u({ state: 'unsupported' }); assert.match(await banner(), /can't update itself.*Download$/);
  await page.click('#bannerAct'); assert.strictEqual((await calls('open_releases')).length, 1);
  await page.click('.hd h1 small'); // dismiss
  assert.ok(!(await page.$eval('#bMore', e => e.classList.contains('dot'))));
  await u({ state: 'available', version: '2.1.0', manual: false }); assert.strictEqual(await banner(), 'Version 2.1.0 of Sticky Reminders is available.InstallLater');
  // the ⋯ button keeps a dot, and its menu leads with the update
  assert.ok(await page.$eval('#bMore', e => e.classList.contains('dot')));
  await page.click('#bMore');
  assert.strictEqual(await page.textContent('.menu button:first-child b'), 'Install version 2.1.0');
  await page.keyboard.press('Escape');
  // another message takes the banner's place; when it goes, the update comes back
  await push('nudge', { kind: 'hour', text: "It's 11:00." });
  assert.strictEqual(await banner(), "It's 11:00.");
  await page.click('#bannerText');
  await page.waitForFunction(() => /^Version 2\.1\.0 of Sticky Reminders is available\./.test(document.querySelector('#bannerText').textContent) && document.querySelector('#banner').classList.contains('show'));
  assert.strictEqual(await banner(), 'Version 2.1.0 of Sticky Reminders is available.InstallLater');
  // "Later" puts it away until tomorrow (the app remembers), but the dot stays
  await page.click('#bannerLater');
  assert.strictEqual(await banner(), '');
  assert.strictEqual((await calls('update_later')).length, 1);
  await u({ state: 'available', version: '2.1.0', manual: false, laterUntil: Date.now() + 864e5 });
  await push('nudge', { kind: 'hour', text: "It's 12:00." }); await page.click('#bannerText');
  await page.waitForTimeout(50); // give it the chance to come back (it shouldn't)
  assert.strictEqual(await banner(), '');
  assert.ok(await page.$eval('#bMore', e => e.classList.contains('dot')));
  await page.click('#bMore'); await page.click('.menu [data-c=upd]');
  assert.strictEqual((await calls('update_download')).length, 1);
  await u({ state: 'available', version: '2.1.0' }); // asked for by hand: shows despite "Later"
  assert.strictEqual(await banner(), 'Version 2.1.0 of Sticky Reminders is available.InstallLater');
  await page.click('#bannerAct'); assert.strictEqual((await calls('update_download')).length, 2);
  await u({ state: 'downloading', percent: 42 }); assert.strictEqual(await banner(), 'Downloading update… 42%');
  await page.click('#bMore'); assert.match(await page.textContent('.menu'), /Downloading… 42%/); await page.keyboard.press('Escape');
  await u({ state: 'ready', version: '2.1.0' }); assert.strictEqual(await banner(), 'Version 2.1.0 is ready.Restart nowLater');
  await page.click('#bMore'); assert.strictEqual(await page.textContent('.menu button:first-child b'), 'Restart to update'); await page.keyboard.press('Escape');
  await page.click('#bannerAct'); assert.strictEqual((await calls('update_install')).length, 1);
  await u({ state: 'none', manual: false }); // a quiet background check says nothing
  assert.ok(!(await page.$eval('#bMore', e => e.classList.contains('dot'))));

  // messages from the app
  await push('nudge', { kind: 'hour', sound: true, text: "It's 10:00. 5 reminders still open." });
  assert.strictEqual(await banner(), "It's 10:00. 5 reminders still open.");
  await push('ask', { text: 'Let Claude add and manage your reminders?', label: 'Connect', action: 'connect_claude' });
  assert.strictEqual(await banner(), 'Let Claude add and manage your reminders?Connect');
  await page.click('#bannerAct');
  assert.strictEqual((await calls('connect_claude')).length, 1);
  await push('focus-new'); assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'inp');

  // a change made elsewhere (Claude, the tray) shows up
  await page.evaluate(() => { const f = window.__fake; f.state.tasks.unshift({ id: '99990000', title: 'Added by Claude just now', note: '', urgent: false, source: 'claude', color: 0, created: 1, done: false, snoozeUntil: null }); f.push('state', f.state); });
  assert.strictEqual((await titles())[0], 'Added by Claude just now');

  // Esc hides; browser shortcuts and the browser's own menu are off
  await page.keyboard.press('Escape'); await page.keyboard.press('Escape');
  assert.ok((await calls('hide')).length >= 1);
  assert.strictEqual(await page.evaluate(() => !document.body.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }))), true);
  assert.strictEqual(await page.evaluate(() => !document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'r', ctrlKey: true, bubbles: true, cancelable: true }))), true);

  // corner: the page asks the app to grow with the list, and shrink back
  await page.setViewportSize({ width: 607, height: 341 });
  await push('mode', 'corner');
  const fits = async () => { await page.waitForTimeout(150); return (await calls('fit_height')).map(a => a.height); };
  const fit0 = (await fits()).pop();
  assert.ok(fit0 > 0, 'asked for a height in the corner');
  await page.evaluate(() => { const f = window.__fake; for (let k = 0; k < 6; k++) f.state.tasks.unshift({ id: 'grow000' + k, title: 'Extra note ' + k, note: '', urgent: false, source: 'me', color: k % 4, created: 1, done: false, snoozeUntil: null }); f.push('state', f.state); });
  const grown = (await fits()).pop();
  {
    // at the height it asked for, the last note sits fully above the add box, and nothing scrolls
    await page.setViewportSize({ width: 607, height: grown }); await page.waitForTimeout(100);
    const g = await page.evaluate(() => { const rows = [...document.querySelectorAll('#body .row')].filter(r => r.getBoundingClientRect().height); const b = document.getElementById('body');
      return { last: rows.at(-1).getBoundingClientRect().bottom, form: document.getElementById('f').getBoundingClientRect().top, sh: b.scrollHeight, ch: b.clientHeight, html: document.documentElement.clientHeight, win: document.getElementById('win').getBoundingClientRect().height }; });
    assert.ok(g.last <= g.form && g.sh <= g.ch + 1, 'fits at the asked height: ' + JSON.stringify(g));
    await page.setViewportSize({ width: 607, height: 341 }); await page.waitForTimeout(100);
  }
  assert.ok(grown > fit0 + 200, `taller with more notes: ${fit0} -> ${grown}`);
  await page.evaluate(() => { const f = window.__fake; f.state.tasks = f.state.tasks.filter(t => !t.id.startsWith('grow')); f.push('state', f.state); });
  assert.ok(Math.abs((await fits()).pop() - fit0) < 4, 'back to the old height');
  // the same with a tall window scrolled to the bottom (as the real corner is at half the screen)
  await page.setViewportSize({ width: 607, height: 540 });
  await page.evaluate(() => { const f = window.__fake; for (let k = 0; k < 12; k++) f.state.tasks.unshift({ id: 'grow100' + k, title: 'Extra note ' + k, note: '', urgent: false, source: 'me', color: k % 4, created: 1, done: false, snoozeUntil: null }); f.push('state', f.state); });
  await fits(); await page.evaluate(() => { document.getElementById('body').scrollTop = 1e6; });
  await page.evaluate(() => { const f = window.__fake; f.state.tasks = f.state.tasks.filter(t => !t.id.startsWith('grow')); f.push('state', f.state); });
  const after = (await fits()).pop();
  assert.ok(Math.abs(after - fit0) < 4, `scrolled tall corner shrinks back: ${after} vs ${fit0}`);
  await page.setViewportSize({ width: 607, height: 341 });
  const fitCount = (await calls('fit_height')).length;
  await push('mode', 'tall'); await page.evaluate(() => { const f = window.__fake; f.push('state', f.state); });
  assert.strictEqual((await fits()).length, fitCount, 'only the corner asks');

  // corner-sized window: the right-click menu stays inside it (scrolling if it must)
  await page.setViewportSize({ width: 607, height: 341 });
  await page.evaluate(() => window.__fake.push('state', window.__fake.state));
  const cRows = await page.$$('#act .row');
  const lastRow = await cRows[Math.min(3, cRows.length - 1)].boundingBox();
  await page.mouse.click(lastRow.x + 200, Math.min(lastRow.y + 20, 320), { button: 'right' });
  const mb = await page.$eval('.menu', m => { const r = m.getBoundingClientRect(); return { top: r.top, bottom: r.bottom, scroll: m.scrollHeight > m.clientHeight }; });
  assert.ok(mb.top >= 0 && mb.bottom <= 341, 'menu inside the window: ' + JSON.stringify(mb));
  await page.keyboard.press('Escape');

  // double-click edits only on the title text, not elsewhere on the note
  await page.setViewportSize({ width: 607, height: 1000 });
  const firstRow = await page.$('#act .row');
  const metaEl = await firstRow.$('.tx .m');
  if (metaEl) { await metaEl.dblclick(); assert.strictEqual(await page.$('#edit'), null, 'meta line does not edit'); }
  const row2 = await page.$('#act .row');
  const rowBox = await row2.boundingBox(), tb = await (await row2.$('.tx b')).boundingBox();
  await page.mouse.dblclick(tb.x + tb.width + 40, rowBox.y + rowBox.height / 2);
  assert.strictEqual(await page.$('#edit'), null, 'empty part of the note does not edit');
  await (await page.$('#act .row .tx b')).dblclick();
  assert.ok(await page.$('#edit'), 'title edits');
  await page.fill('#edit', '!Now urgent'); await page.press('#edit', 'Enter');
  assert.deepStrictEqual((await calls('act')).pop().op, { op: 'update', id: '99990000', title: 'Now urgent', urgent: true });

  // drag handles all the same grey, selected or not
  await page.keyboard.press('ArrowDown');
  const gripLooks = await page.$$eval('#act .row .grip', g => [...new Set(g.map(e => getComputedStyle(e).color + '/' + getComputedStyle(e).opacity))]);
  assert.strictEqual(gripLooks.length, 1, 'grips: ' + gripLooks);

  // tray only by default; the taskbar switch saves a setting
  await page.evaluate(() => window.__sr('open-settings', null));
  assert.strictEqual(await page.$eval('#sTaskbar', e => e.checked), false);
  await page.click('label:has(#sTaskbar)');
  assert.deepStrictEqual((await calls('act')).pop(), { op: { op: 'prefs', prefs: { taskbar: true } } });

  await page.click('#sDone');

  /* ---------- layouts: one list, by day, own sections ---------- */
  const shot = async (name, still) => { if (process.env.SHOTS) { if (!still) await page.mouse.move(5, 5); await page.waitForTimeout(250); await page.screenshot({ path: path.join(process.env.SHOTS, name + '.png') }); } };
  const ymd = n => { const d = new Date(); d.setDate(d.getDate() + n); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`; };
  const weekend = n => [0, 6].includes(new Date(Date.now() + n * 864e5).getDay());
  const longDay = n => new Date(Date.now() + n * 864e5).toLocaleDateString('en-GB', { weekday: 'long' });
  const seed = (tasks, prefs) => page.evaluate(([tasks, prefs]) => {
    const f = window.__fake, now = Date.now();
    f.state.tasks = tasks.map(([id, title, extra]) => ({ id, title, note: '', urgent: false, source: 'me', color: 0, created: now, done: false, snoozeUntil: null, ...extra }));
    Object.assign(f.state.prefs, { weekends: false, nudges: true, pausedUntil: null }, prefs); f.push('state', f.state);
  }, [tasks, prefs]);
  const base = [['n1', 'Water the ferns', { color: 0 }], ['n2', 'Order compost', { color: 1, note: 'Peat-free' }], ['n3', 'Ring the nursery', { color: 2, urgent: true }], ['n4', 'Price up the hanging baskets', { color: 3 }],
    ['n5', 'Stock report', { color: 1, repeat: 'weekly' }], ['n6', 'Reply to Claude about the catalogue', { source: 'claude' }], ['z1', 'Waiting on the grower', { snoozeUntil: Date.now() + 5 * 3600e3 }], ['x1', 'Posted the samples', { done: true, doneAt: Date.now() - 3600e3 }]];
  const ids = () => page.$$eval('#act .row', e => e.map(x => x.dataset.id));
  const inGroup = key => page.$$eval(`.grp[data-g="${key}"] .row`, e => e.map(x => x.dataset.id));
  const heads = () => page.$$eval('.grp', e => e.filter(g => g.querySelector('.gh') && getComputedStyle(g).display !== 'none').map(g => g.querySelector('.gh b, .gh input')?.textContent));
  const centre = async sel => { const b = await (await page.$(sel)).boundingBox(); return [b.x + b.width / 2, b.y + b.height / 2]; };
  // Press on a note, move onto something else (in real steps, as a hand does) and let go.
  const drag = async (id, toSel, during) => {
    const [x, y] = await centre(`#act .row[data-id=${id}] .grip`);
    await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x, y + 12, { steps: 3 });
    // Aimed once the drag has opened the empty sections; and again for a section, since those below move up as the note leaves its own.
    for (let k = 0; k < (/ ul$/.test(toSel) ? 2 : 1); k++) { const [tx, ty] = await centre(toSel); await page.mouse.move(tx, ty, { steps: 8 }); }
    if (during) await during();
    await page.mouse.up(); await settle();
  };
  await seed(base, { layout: undefined, sections: undefined, mode: 'tall' });
  await push('mode', 'tall');
  assert.deepStrictEqual(await ids(), ['n1', 'n2', 'n3', 'n4', 'n5', 'n6']);
  assert.strictEqual(await page.$eval('#act', e => e.tagName), 'UL');
  await shot('list-tall');

  // By day, from the ⋯ menu: Today first with no heading of its own, then tomorrow and the days after
  await page.click('#bMore');
  assert.deepStrictEqual(await page.$$eval('.menu [data-lay]', e => e.map(x => x.textContent + (x.classList.contains('on') ? '*' : ''))), ['One list*', 'By day', 'Sections']);
  await page.click('.menu [data-lay=days]');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { layout: 'days' } });
  await page.waitForSelector('#act.l-days');
  assert.deepStrictEqual(await inGroup('d0'), ['n1', 'n2', 'n3', 'n4', 'n5', 'n6'], 'everything starts in Today, in the same order');
  assert.strictEqual(await page.$('.grp[data-g=d0] .gh'), null);
  const days = [1, 2, 3, 4, 5, 6].filter(n => n === 1 || !weekend(n));
  assert.deepStrictEqual(await heads(), days.map(n => n === 1 ? 'Tomorrow' : longDay(n)), 'empty weekend days and Later stay out of the way');
  assert.match(await page.textContent('#sub'), /^6 to do today · /);
  assert.ok(await page.isVisible('.sec[data-s=snz]') && await page.isVisible('.sec[data-s=done]'), 'Snoozed and Completed are still there');
  // filed days: tomorrow, far off (Later, with its date), a day gone by (Today), and an overdue one (Today whatever its day)
  await seed([...base.slice(0, 2), ['n3', 'Ring the nursery', { color: 2, urgent: true, day: ymd(1) }], ['n4', 'Price up the hanging baskets', { color: 3, day: ymd(1) }],
    ['n5', 'Stock report', { color: 1, repeat: 'weekly', day: ymd(-3) }], ['n6', 'Reply to Claude about the catalogue', { source: 'claude', day: ymd(30) }],
    ['n7', 'VAT return', { day: ymd(2), due: Date.now() - 60e3 }], ...base.slice(6)], {});
  assert.deepStrictEqual([await inGroup('d0'), await inGroup('d1'), await inGroup('d7')], [['n1', 'n2', 'n5', 'n7'], ['n3', 'n4'], ['n6']]);
  assert.match(await page.textContent('#sub'), /^4 to do today, 3 later · /);
  assert.match(await page.textContent('.grp[data-g=d1] [data-a=grp]'), /^›Tomorrow\d+ \w+2$/);
  assert.match(await page.textContent('.row[data-id=n6] .m'), /via Claude · \w+ \d+ \w+$/);
  assert.deepStrictEqual((await heads()).slice(-1), ['Later']);
  await shot('days-tall');
  // drag a note from Today onto tomorrow's heading: it goes to the top of tomorrow
  await drag('n2', '.grp[data-g=d1] .gh b');
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n2', day: ymd(1), before: 'n3' });
  assert.deepStrictEqual([await inGroup('d0'), await inGroup('d1')], [['n1', 'n5', 'n7'], ['n2', 'n3', 'n4']]);
  // ... reorder inside a day: only the place changes
  await drag('n2', '.row[data-id=n4] .tx');
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n2', after: 'n4' });
  // ... onto an empty day: it opens as a place to drop while a note is being dragged
  const emptyDay = [2, 3, 4, 5, 6].find(n => !weekend(n));
  assert.strictEqual(await page.isVisible(`.grp[data-g=d${emptyDay}] ul`), false, 'an empty day is one line');
  assert.ok((await (await page.$(`.grp[data-g=d${emptyDay}]`)).boundingBox()).height < 30);
  await drag('n1', `.grp[data-g=d${emptyDay}] ul`, async () => {
    assert.ok(await page.isVisible(`.grp[data-g=d${emptyDay}] ul`));
    assert.strictEqual(await page.$$eval('.grp', e => e.filter(g => getComputedStyle(g).display === 'none').length), 0, 'every day shows while dragging');
    await shot('days-dragging', true);
  });
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n1', day: ymd(emptyDay) });
  assert.deepStrictEqual(await inGroup('d' + emptyDay), ['n1']);
  // ... and back to Today clears the day
  await drag('n1', '.row[data-id=n5] .tx');
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n1', day: null, before: 'n5' });
  // a drag that ends where it began changes nothing
  const opsBefore = (await calls('act')).length;
  await drag('n5', '.row[data-id=n5] .tx');
  assert.strictEqual((await calls('act')).length, opsBefore);
  // right-click: the day can be picked without dragging
  await page.click('#act .row[data-id=n4] .tx', { button: 'right' });
  assert.deepStrictEqual(await page.$$eval('.menu [data-day]', e => e.map(x => x.classList.contains('on'))), [false, true, false, false, false, false, false, false]);
  assert.strictEqual(await page.textContent('.menu [data-day="7"]'), 'Later');
  await page.click('.menu [data-day="0"]');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'n4', day: null });
  await settle();
  await page.click('#act .row[data-id=n4] .tx', { button: 'right' }); await page.click('.menu [data-day="1"]');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'n4', day: ymd(1) });
  await settle();
  // keyboard: arrows walk every day in the order shown; Alt+arrows cross from one day into the next
  assert.deepStrictEqual(await ids(), ['n1', 'n5', 'n7', 'n3', 'n4', 'n2', 'n6']);
  await page.click('.hd h1 small');
  for (let k = 0; k < 8; k++) await page.keyboard.press('ArrowUp');
  for (let k = 0; k < 3; k++) await page.keyboard.press('ArrowDown');
  assert.strictEqual(await page.$eval('.row.sel', e => e.dataset.id), 'n3');
  await page.keyboard.press('Alt+ArrowUp');
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n3', day: null, after: 'n7' });
  await settle();
  await page.keyboard.press('Alt+ArrowUp');
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n3', before: 'n7' });
  await settle();
  // fold a day away: its notes are out of the arrow keys' way too
  await page.click('.grp[data-g=d1] [data-a=grp]');
  assert.strictEqual(await page.isVisible('.grp[data-g=d1] ul'), false);
  assert.deepStrictEqual(await ids().then(a => a.length), 7);
  await page.click('.hd h1 small');
  for (let k = 0; k < 9; k++) await page.keyboard.press('ArrowDown');
  assert.strictEqual(await page.$eval('.row.sel', e => e.dataset.id), 'n6');
  // ... a note dropped on a folded day's heading goes into it
  await drag('n1', '.grp[data-g=d1] .gh b', async () => assert.ok(await page.$eval('.grp[data-g=d1]', e => e.classList.contains('over'))));
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n1', day: ymd(1) });
  await page.click('.grp[data-g=d1] [data-a=grp]');
  assert.deepStrictEqual((await inGroup('d1')).sort(), ['n1', 'n2', 'n4']);
  // the + on a day aims the box at it; words typed win in the app; the label clears it
  await page.click('.grp[data-g=d1] [data-a=gadd]');
  assert.strictEqual(await page.textContent('#into'), 'Tomorrow');
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'inp');
  await page.keyboard.type('Buy string'); await page.keyboard.press('Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Buy string', urgent: false, day: ymd(1) }, parse: true });
  await page.waitForFunction(() => document.querySelector('.grp[data-g=d1]').textContent.includes('Buy string'));
  await page.click('#into');
  assert.ok(await page.isHidden('#into'));
  await page.fill('#inp', 'Plain note'); await page.press('#inp', 'Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Plain note', urgent: false }, parse: true });
  // a day typed after a note: the hint says where it will be filed
  await page.fill('#inp', 'Ring Sam tomorrow');
  await page.waitForFunction(() => document.querySelector('#when').textContent === '📅 Tomorrow');
  await page.fill('#inp', ''); await settle();
  // search looks in every day and hides the days with no match
  await page.keyboard.press('Control+f'); await page.keyboard.type('string');
  assert.deepStrictEqual([await titles(), await heads()], [['Buy string'], ['Tomorrow']]);
  await page.press('#search', 'Escape');
  // corner: today's notes only, no headings, and one quiet line for the rest
  await page.setViewportSize({ width: 607, height: 341 });
  await push('mode', 'corner');
  await page.waitForFunction(() => document.querySelector('#win').classList.contains('m-corner'));
  assert.deepStrictEqual(await heads(), []);
  assert.deepStrictEqual((await ids()).slice(0, 3).sort(), ['n3', 'n5', 'n7']);
  assert.strictEqual((await ids()).length, 4, 'the three for today and the plain note');
  assert.strictEqual(await page.textContent('.more'), '+5 on later days');
  await shot('days-corner');
  await page.click('.more');
  assert.deepStrictEqual((await calls('set_mode')).pop(), { mode: 'tall' });
  await page.waitForFunction(() => document.querySelector('#win').classList.contains('m-tall'));
  await push('mode', 'corner');
  // nothing left for today: says so, and still points at the rest
  await seed([['n3', 'Ring the nursery', { day: ymd(1) }]], {});
  assert.match(await page.textContent('#body'), /All clear.*Nothing left for today.*\+1 on later days/);
  assert.match(await page.textContent('#sub'), /^0 to do today, 1 later · /);
  await page.setViewportSize({ width: 607, height: 1000 });
  await push('mode', 'tall');
  assert.strictEqual(await page.textContent('.nil'), 'Nothing left for today');

  // Own sections, from Settings: one section to start with, holding everything in the same order
  await seed(base, {});
  await push('open-settings');
  assert.strictEqual(await page.inputValue('#sLayout'), 'days');
  await page.selectOption('#sLayout', 'custom');
  assert.deepStrictEqual(await lastOp(), { op: 'prefs', prefs: { layout: 'custom' } });
  await page.waitForFunction(() => /^Your own headings/.test(document.querySelector('#sLayoutHint').textContent));
  await page.click('#sDone');
  assert.deepStrictEqual([await heads(), await inGroup('sec0todo')], [['To do'], ['n1', 'n2', 'n3', 'n4', 'n5', 'n6']]);
  assert.match(await page.textContent('#sub'), /^6 to do · /);
  // add a section: it is there straight away with its name ready to type over
  await page.click('[data-a=addsec]');
  await page.waitForSelector('#secEdit');
  let added = await lastOp();
  assert.deepStrictEqual({ ...added, id: '' }, { op: 'section', action: 'add', id: '', name: 'New section' });
  assert.match(added.id, /^[0-9a-f]{8}$/);
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'secEdit');
  await push('state', await page.evaluate(() => window.__fake.state)); // a change from elsewhere doesn't take the box away
  await page.keyboard.type('Garden  show'); await page.keyboard.press('Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'section', action: 'rename', id: added.id, name: 'Garden show' });
  await page.waitForFunction(() => [...document.querySelectorAll('.gh b')].some(b => b.textContent === 'Garden show'));
  const garden = added.id;
  await page.click('[data-a=addsec]'); await page.waitForSelector('#secEdit');
  const office = (await lastOp()).id;
  await page.keyboard.type('Office'); await page.keyboard.press('Enter'); await settle();
  assert.deepStrictEqual(await heads(), ['To do', 'Garden show', 'Office']);
  // drag notes into them
  await drag('n2', `.grp[data-g="${garden}"] ul`);
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n2', section: garden });
  await drag('n4', '.row[data-id=n2] .tx');
  const dropped = await lastOp();
  assert.deepStrictEqual({ op: dropped.op, id: dropped.id, section: dropped.section, beside: dropped.before || dropped.after }, { op: 'place', id: 'n4', section: garden, beside: 'n2' });
  // right-click a note: its section can be picked
  await page.click('#act .row[data-id=n6] .tx', { button: 'right' });
  assert.deepStrictEqual(await page.$$eval('.menu [data-sec]', e => e.map(x => x.textContent + (x.classList.contains('on') ? '*' : ''))), ['To do*', 'Garden show', 'Office']);
  await page.click(`.menu [data-sec="${office}"]`);
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: 'n6', section: office });
  await settle();
  assert.deepStrictEqual([await inGroup('sec0todo'), (await inGroup(garden)).sort(), await inGroup(office)], [['n1', 'n3', 'n5'], ['n2', 'n4'], ['n6']]);
  await shot('sections-tall');
  // the + on a heading aims the box at that section
  await page.click(`.grp[data-g="${office}"] [data-a=gadd]`);
  assert.strictEqual(await page.textContent('#into'), 'Office');
  await page.keyboard.type('Order toner'); await page.keyboard.press('Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Order toner', urgent: false, section: office }, parse: true });
  await settle();
  // a heading's ⋯ (or a right-click on it): rename, move, add below, delete
  await page.click(`.grp[data-g="${office}"] [data-a=gmenu]`);
  assert.deepStrictEqual(await page.$$eval('.menu button b', e => e.map(x => x.textContent)), ['Rename', 'Move up', 'Add a section below', 'Delete section']);
  await page.click('.menu [data-c=up]');
  assert.deepStrictEqual(await lastOp(), { op: 'section', id: office, action: 'move', to: 'up' });
  await settle();
  assert.deepStrictEqual(await heads(), ['To do', 'Office', 'Garden show']);
  await page.click('.grp[data-g=sec0todo] .gh b', { button: 'right' });
  assert.deepStrictEqual(await page.$$eval('.menu button b', e => e.map(x => x.textContent)), ['Rename', 'Move down', 'Add a section below', 'Delete section']);
  await page.click('.menu [data-c=rename]');
  await page.fill('#secEdit', 'Today’s jobs'); await page.press('#secEdit', 'Escape'); // Esc leaves the name alone
  assert.deepStrictEqual(await heads(), ['To do', 'Office', 'Garden show']);
  // fold a section away (saved, unlike a day), and drop a note on its heading
  await page.click(`.grp[data-g="${garden}"] [data-a=grp]`);
  assert.deepStrictEqual(await lastOp(), { op: 'section', action: 'collapse', id: garden, collapsed: true });
  await settle();
  assert.strictEqual(await page.isVisible(`.grp[data-g="${garden}"] ul`), false);
  await drag('n1', `.grp[data-g="${garden}"] .gh b`);
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n1', section: garden });
  await page.click(`.grp[data-g="${garden}"] [data-a=grp]`); await settle();
  // keyboard: Alt+Down at the foot of a section goes into the next one
  await page.click('.hd h1 small');
  for (let k = 0; k < 9; k++) await page.keyboard.press('ArrowUp');
  await page.keyboard.press('ArrowDown');
  assert.strictEqual(await page.$eval('.row.sel', e => e.dataset.id), 'n5');
  await page.keyboard.press('Alt+ArrowDown');
  assert.deepStrictEqual(await lastOp(), { op: 'place', id: 'n5', section: office, before: 'n6' });
  await settle();
  // corner: thin headings only for sections with something in them; no "Add section"
  await page.setViewportSize({ width: 607, height: 341 });
  await push('mode', 'corner');
  await page.waitForFunction(() => document.querySelector('#win').classList.contains('m-corner'));
  assert.deepStrictEqual(await heads(), ['To do', 'Office', 'Garden show']);
  assert.strictEqual(await page.$('[data-a=addsec]'), null);
  assert.strictEqual(await page.isVisible('.gh .gb'), false);
  await shot('sections-corner');
  await page.setViewportSize({ width: 607, height: 1000 });
  await push('mode', 'tall');
  await page.waitForFunction(() => document.querySelector('#win').classList.contains('m-tall'));
  // delete a section: its notes go to the first one, and Undo brings the section and its notes back
  const gardenNotes = await inGroup(garden);
  await page.click(`.grp[data-g="${garden}"] [data-a=gmenu]`); await page.click('.menu [data-c=del]');
  assert.deepStrictEqual(await lastOp(), { op: 'section', id: garden, action: 'delete' });
  await page.waitForFunction(() => /^Deleted “Garden show”; its 3 notes are now in “To do”$/.test(document.querySelector('#bannerText').textContent));
  await settle();
  assert.deepStrictEqual(await heads(), ['To do', 'Office']);
  assert.strictEqual((await inGroup('sec0todo')).length, 1 + gardenNotes.length);
  await page.click('#bannerAct'); await settle();
  assert.deepStrictEqual([await heads(), await inGroup(garden)], [['To do', 'Office', 'Garden show'], gardenNotes]);
  // back to one list: the one order, with everything in it
  const order = await ids();
  await page.click('#bMore'); await page.click('.menu [data-lay=list]');
  await page.waitForSelector('ul#act');
  assert.deepStrictEqual((await ids()).slice().sort(), order.slice().sort());
  assert.deepStrictEqual(await ids(), await page.evaluate(() => window.__fake.state.tasks.filter(t => !t.done && !t.snoozeUntil).map(t => t.id)));
  assert.deepStrictEqual(await heads(), []);

  assert.deepStrictEqual(errors, []);
  await browser.close(); server.close();
  console.log('ui: all tests passed');
})().catch(e => { console.error(e); process.exit(1); });
