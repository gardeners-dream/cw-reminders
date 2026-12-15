'use strict';
const assert = require('assert');
const core = require('../src/core');
const s = core.defaultState();
const now = new Date(2026, 11, 14, 10, 58).getTime(); // Mon 14 Dec 2026 10:58
const add = (title, extra = {}) => core.applyOp(s, { op: 'add', task: { title, ...extra } }, now);
const a = add('One'), b = add('Two'), c = add('Three', { urgent: true });
assert.deepStrictEqual(core.activeTasks(s).map(t => t.title), ['One', 'Two', 'Three']);
core.applyOp(s, { op: 'add', task: { title: 'Top', source: 'claude' }, position: 'top' }, now);
assert.strictEqual(core.activeTasks(s)[0].title, 'Top');
core.applyOp(s, { op: 'reorder', ids: [c.id, a.id, b.id] });
assert.deepStrictEqual(core.activeTasks(s).map(t => t.title), ['Three', 'One', 'Two', 'Top']);
core.applyOp(s, { op: 'move', id: 'top', to: 'top' });
assert.strictEqual(core.activeTasks(s)[0].title, 'Top');
core.applyOp(s, { op: 'move', id: a.id, to: 'down' });
assert.deepStrictEqual(core.activeTasks(s).map(t => t.title), ['Top', 'Three', 'Two', 'One']);
// snooze
assert.strictEqual(core.resolveWhen('1h', s.prefs, now), now + 3600e3);
assert.strictEqual(new Date(core.resolveWhen('tomorrow', s.prefs, now)).toString(), new Date(2026, 11, 15, 8, 0).toString());
assert.strictEqual(new Date(core.resolveWhen('week', s.prefs, now)).toString(), new Date(2026, 11, 21, 8, 0).toString());
assert.strictEqual(new Date(core.resolveWhen('15:30', s.prefs, now)).toString(), new Date(2026, 11, 14, 15, 30).toString());
assert.strictEqual(new Date(core.resolveWhen('09:00', s.prefs, now)).toString(), new Date(2026, 11, 15, 9, 0).toString());
assert.throws(() => core.resolveWhen('whenever', s.prefs, now));
core.applyOp(s, { op: 'snooze', id: 'Two', until: '1h' }, now);
assert.ok(!core.activeTasks(s).some(t => t.title === 'Two'));
assert.strictEqual(core.wakeDue(s, now + 1000).length, 0);
assert.strictEqual(core.wakeDue(s, now + 3600e3).length, 1);
assert.strictEqual(core.activeTasks(s)[0].title, 'Two'); // comes back on top
// complete / update / find / delete
core.applyOp(s, { op: 'complete', id: 'one' });
assert.ok(s.tasks.find(t => t.title === 'One').done);
core.applyOp(s, { op: 'update', id: c.id, title: 'Three!', urgent: false });
assert.strictEqual(core.find(s, c.id).title, 'Three!');
assert.throws(() => core.find(s, 'zzz'), /No reminder/);
add('Call bank'); add('Call bank manager');
assert.throws(() => core.find(s, 'call bank'), /matches 2/);
core.applyOp(s, { op: 'delete', id: 'manager' });
assert.ok(!s.tasks.some(t => t.title === 'Call bank manager'));
core.applyOp(s, { op: 'clearDone' });
assert.ok(!s.tasks.some(t => t.done));
assert.throws(() => add('   '), /needs a title/);
// pop-up schedule (Mon 14 Dec 2026 is a Monday; Sat 19 Dec a Saturday)
const P = { ...s.prefs };
const at = (d, h, m = 0) => new Date(2026, 11, d, h, m);
const T = (prefs, d) => core.isNudgeTime(prefs, d);
assert.ok(T(P, at(14, 8)) && T(P, at(14, 17)) && T(P, at(14, 12)));
assert.ok(!T(P, at(14, 7)) && !T(P, at(14, 18)) && !T(P, at(14, 12, 30)));
assert.ok(!T(P, at(19, 10)));
assert.ok(T({ ...P, weekends: true }, at(19, 10)));
const P30 = { ...P, interval: 30 };
assert.ok(T(P30, at(14, 8, 30)) && T(P30, at(14, 9)) && T(P30, at(14, 17)) && !T(P30, at(14, 17, 30)) && !T(P30, at(14, 9, 15)));
const P2 = { ...P, interval: 120 };
assert.deepStrictEqual([8, 9, 10, 12, 14, 16, 17].map(h => T(P2, at(14, h))), [true, false, true, true, true, true, false]);
const P4 = { ...P, interval: 240 };
assert.deepStrictEqual([8, 10, 12, 16, 17].map(h => T(P4, at(14, h))), [true, false, true, true, false]);
const PD = { ...P, interval: 'daily', dailyTime: '07:45' };
assert.ok(T(PD, at(14, 7, 45)) && !T(PD, at(14, 8)) && !T(PD, at(19, 7, 45)));
assert.ok(!T({ ...P, nudges: false }, at(14, 9)));
// due within 10 minutes after the time, not before
assert.strictEqual(core.dueNudge(P30, at(14, 9, 4)).toString(), at(14, 9).toString());
assert.strictEqual(core.dueNudge(P30, at(14, 9, 12)), null);
assert.strictEqual(core.dueNudge(P, at(14, 8, 59)), null);
// next pop-up
assert.strictEqual(core.nextNudge(P, at(18, 17, 30)).toString(), at(21, 8).toString()); // Fri evening -> Mon 8:00
assert.strictEqual(core.nextNudge(P30, at(14, 10, 5)).toString(), at(14, 10, 30).toString());
assert.strictEqual(core.nextNudge(PD, at(14, 9)).toString(), at(15, 7, 45).toString());
assert.strictEqual(core.nextNudge({ ...P, nudges: false }), null);
console.log('core: all tests passed');
