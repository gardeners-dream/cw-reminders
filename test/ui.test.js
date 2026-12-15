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
      task('dddd4444', 'From Claude', { source: 'claude' }), task('eeee5555', 'Already done', { done: true, doneAt: now }), task('ffff6666', 'Snoozed one', { snoozeUntil: now + 3600e3 })],
    prefs: { mode: 'tall', nudges: true, interval: 60, dailyTime: '09:00', weekends: false, startHour: 8, endHour: 17, sound: false, onTop: false, snap: true }
  };
  const undo = [], calls = [];
  const push = (name, data) => window.__sr(name, data === undefined ? null : JSON.parse(JSON.stringify(data)));
  const find = id => state.tasks.find(t => t.id === id);
  function apply(op) {
    if (op.op === 'undo') { if (!undo.length) return { ok: false, error: 'Nothing to undo' }; state.tasks = undo.pop(); return { ok: true }; }
    if (op.op !== 'prefs') undo.push(JSON.parse(JSON.stringify(state.tasks)));
    const t = op.id && find(op.id);
    if (op.op === 'add') { if (!op.task.title) return { ok: false, error: 'A reminder needs a title' }; state.tasks.push(task(Math.random().toString(16).slice(2, 10), op.task.title, { urgent: !!op.task.urgent })); }
    else if (op.op === 'complete') { t.done = op.done !== false; t.doneAt = now; }
    else if (op.op === 'snooze') { t.snoozeUntil = now + 86400e3; }
    else if (op.op === 'unsnooze') { t.snoozeUntil = null; }
    else if (op.op === 'update') { if (op.title !== undefined) t.title = op.title; if (op.urgent !== undefined) t.urgent = op.urgent; }
    else if (op.op === 'delete') { state.tasks = state.tasks.filter(x => x !== t); }
    else if (op.op === 'reorder') { state.tasks = [...op.ids.map(find), ...state.tasks.filter(x => !op.ids.includes(x.id))]; }
    else if (op.op === 'move') { state.tasks = [t, ...state.tasks.filter(x => x !== t)]; }
    else if (op.op === 'clearDone') { state.tasks = state.tasks.filter(x => !x.done); }
    else if (op.op === 'prefs') { Object.assign(state.prefs, op.prefs); }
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
      return null;
    }
  };
}

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 607, height: 700 } });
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
  const banner = () => page.$eval('#banner', e => e.classList.contains('show') ? e.textContent.trim() : '');
  const push = (name, data) => page.evaluate(([n, d]) => window.__fake.push(n, d), [name, data]);
  const settle = () => page.waitForTimeout(60);

  // first draw: one request for everything, then "ready" exactly once
  await page.waitForSelector('#act .row');
  await page.waitForFunction(() => window.__fake.calls.some(c => c[0] === 'ready'));
  assert.strictEqual((await calls('init')).length, 1);
  assert.strictEqual((await calls('ready')).length, 1);
  assert.deepStrictEqual(await titles(), ['Water the ferns', 'Order compost', 'Call the nursery', 'From Claude']);
  assert.match(await page.textContent('#sub'), /^4 to do · next pop-up \d\d:\d\d$/);
  assert.ok(await page.$eval('#win', e => e.classList.contains('m-tall')));
  assert.ok(await page.$eval('[data-m=tall]', e => e.classList.contains('on')));
  assert.match(await page.textContent('#act .row:nth-child(3) .m'), /Urgent/);
  assert.match(await page.textContent('#act .row:nth-child(4) .m'), /via Claude/);
  assert.match(await page.textContent('.sec[data-s=snz] button'), /Snoozed · 1/);
  assert.match(await page.textContent('.sec[data-s=done] button'), /Completed · 1/);
  assert.strictEqual(await page.evaluate(() => getComputedStyle(document.querySelector('.hd h1')).fontFamily.split(',')[0]), 'Caveat');

  // add, and "!" for urgent
  await page.fill('#inp', 'Buy bulbs'); await page.press('#inp', 'Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Buy bulbs', urgent: false } });
  await page.fill('#inp', '!  Pay the invoice'); await page.press('#inp', 'Enter');
  assert.deepStrictEqual(await lastOp(), { op: 'add', task: { title: 'Pay the invoice', urgent: true } });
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
  assert.deepStrictEqual(await page.$$eval('.menu [data-u] b', e => e.map(x => x.textContent)), ['In 1 hour', 'Tomorrow', 'Next week']);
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

  // keyboard: select with arrows, U = urgent, Alt+Up = move, Delete, Ctrl+Z
  await page.click('.hd h1 small'); // somewhere neutral
  await page.keyboard.press('ArrowDown'); await page.keyboard.press('ArrowDown');
  const sel = await page.$eval('.row.sel', e => e.dataset.id);
  await page.keyboard.press('u');
  assert.deepStrictEqual(await lastOp(), { op: 'update', id: sel, urgent: true });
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
  await page.mouse.move(first.x + first.width / 2, first.y + 4, { steps: 15 }); await page.mouse.up();
  const op = await lastOp();
  assert.strictEqual(op.op, 'reorder');
  assert.deepStrictEqual(op.ids, [before[before.length - 1], ...before.slice(0, -1)]);
  await settle();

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
  await u({ state: 'available', version: '2.1.0', manual: false }); assert.strictEqual(await banner(), 'Version 2.1.0 is available.Install');
  await page.click('#bannerAct'); assert.strictEqual((await calls('update_download')).length, 1);
  await u({ state: 'downloading', percent: 42 }); assert.strictEqual(await banner(), 'Downloading update… 42%');
  await page.click('#bMore'); assert.match(await page.textContent('.menu'), /Downloading… 42%/); await page.keyboard.press('Escape');
  await u({ state: 'ready', version: '2.1.0' }); assert.strictEqual(await banner(), 'Version 2.1.0 is ready.Restart now');
  await page.click('#bannerAct'); assert.strictEqual((await calls('update_install')).length, 1);
  await u({ state: 'none', manual: false }); // a quiet background check says nothing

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

  assert.deepStrictEqual(errors, []);
  await browser.close(); server.close();
  console.log('ui: all tests passed');
})().catch(e => { console.error(e); process.exit(1); });
