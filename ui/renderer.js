'use strict';
{
/* The app behind the page: `call` asks it for something, `on` hears from it. */
const call = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args);
const handlers = {};
window.__sr = (name, data) => handlers[name]?.(data);
const api = {
  init: () => call('init'),
  ready: timing => call('ready', { timing }),
  act: op => call('act', { op }),
  setMode: mode => call('set_mode', { mode }),
  hide: () => call('hide'),
  nextNudge: () => call('next_nudge'),
  autostart: () => call('autostart'),
  checkUpdates: () => call('update_check'),
  downloadUpdate: () => call('update_download'),
  installUpdate: () => call('update_install'),
  startDrag: () => call('start_drag'),
  toggleFull: () => call('toggle_full'),
  openReleases: () => call('open_releases'),
  pause: until => call('pause', { until }),
  preview: text => call('parse_preview', { text }),
  updateLater: () => call('update_later'),
  on: (name, fn) => { handlers[name] = fn; }
};
const $ = id => document.getElementById(id);
const body = $('body'), win = $('win');
let state = { tasks: [], prefs: {} }, mode = 'corner', sel = null, menu = null, editing = null, dragging = false, query = '';
const openSec = { snz: false, done: false };
// yellow, green, orange, pink, then blue (Claude's colour, which can also be picked by hand)
const PAPER = ['#ffe36e', '#c6efa9', '#ffca8c', '#ffc2dc', '#a9d1ff'], RED = '#ff9d92';
const COLOUR_NAMES = ['Yellow', 'Green', 'Orange', 'Pink', 'Blue'];
const REPEATS = [['', 'Off'], ['daily', 'Daily'], ['weekdays', 'Weekdays'], ['weekly', 'Weekly'], ['monthly', 'Monthly']];

const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const hm = d => d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
const sameDay = (a, b) => a.toDateString() === b.toDateString();
function when(ms) {
  const d = new Date(ms), now = new Date(), tm = new Date(now); tm.setDate(tm.getDate() + 1);
  if (sameDay(d, now)) return hm(d);
  if (sameDay(d, tm)) return 'tomorrow ' + hm(d);
  if (d - now < 6 * 864e5) return d.toLocaleDateString('en-GB', { weekday: 'short' }) + ' ' + hm(d);
  return d.toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short' }) + ' ' + hm(d);
}
const overdue = t => !t.done && t.due && t.due <= Date.now();
const colour = t => t.urgent || overdue(t) ? RED : t.source === 'claude' && !t.colorSet ? PAPER[4] : PAPER[(t.color ?? 0) % PAPER.length];
const tilt = t => { let h = 0; for (const c of t.id) h = (h * 31 + c.charCodeAt(0)) | 0; return ((Math.abs(h) % 9) - 4) * 0.08 + 'deg'; };
const active = () => state.tasks.filter(t => !t.done && !t.snoozeUntil);
const matches = t => !query || (t.title + ' ' + (t.note || '')).toLowerCase().includes(query);
const pausedUntil = () => state.prefs.pausedUntil > Date.now() ? state.prefs.pausedUntil : null;

let nextAt = null;
function nextNudgeLabel() { return !state.prefs.nudges ? 'pop-ups off' : pausedUntil() ? 'pop-ups paused until ' + when(pausedUntil()) : nextAt ? 'next pop-up ' + when(nextAt) : ''; }
async function refreshNext() { nextAt = await api.nextNudge(); $('sub').textContent = `${active().length} to do · ${nextNudgeLabel()}`; if (!$('settings').hidden) $('sNext').textContent = nextAt ? 'Next pop-up: ' + when(nextAt) : 'Pop-ups are off.'; }

const I = {
  tick: '<svg viewBox="0 0 12 12"><path d="M2.5 6.3l2.4 2.4L9.6 3.6" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  zz: '<svg viewBox="0 0 20 20"><circle cx="10" cy="10.5" r="6.5"/><path d="M10 7v3.8l2.4 1.6"/></svg>',
  grip: '<svg viewBox="0 0 20 20"><path d="M5 7h10M5 10h10M5 13h10"/></svg>'
};

const REPEAT_LABEL = { daily: 'Daily', weekdays: 'Weekdays', weekly: 'Weekly', monthly: 'Monthly' };
function hilite(s) {
  if (!query) return esc(s);
  const i = s.toLowerCase().indexOf(query);
  return i < 0 ? esc(s) : esc(s.slice(0, i)) + '<mark>' + esc(s.slice(i, i + query.length)) + '</mark>' + esc(s.slice(i + query.length));
}
function row(t, kind) {
  const late = overdue(t);
  const meta = [t.urgent && '<span class="hi">Urgent</span>', late && !kind && `<span class="od">Overdue · was due ${esc(when(t.due))}</span>`,
    t.source === 'claude' && '<span class="cl">via Claude</span>',
    t.snoozeUntil ? `<span>Back ${esc(when(t.snoozeUntil))}</span>` : t.done && t.doneAt ? `<span>Done ${esc(when(t.doneAt))}</span>` : '',
    t.due && !late && !t.done && `<span>Due ${esc(when(t.due))}</span>`,
    t.repeat && REPEAT_LABEL[t.repeat] && `<span title="Repeats">↻ ${REPEAT_LABEL[t.repeat]}</span>`,
    !t.snoozeUntil && !t.done && t.note && `<span>${hilite(t.note)}</span>`]
    .filter(Boolean).join(' · ');
  const title = editing === t.id ? `<input id="edit" value="${esc(t.title)}" maxlength="300">` : `<b>${hilite(t.title)}</b>`;
  return `<li class="row ${kind} ${sel === t.id && !kind ? 'sel' : ''}" data-id="${esc(t.id)}" style="--c:${colour(t)};--r:${tilt(t)}">
   <button class="chk" data-a="chk" title="${kind ? 'Put back on the list' : 'Done (Space)'}">${I.tick}</button>
   <div class="tx">${title}${meta ? `<div class="m">${meta}</div>` : ''}</div>
   ${kind ? '' : `<button class="zz" data-a="zz" title="Snooze (S)">${I.zz}</button><span class="grip" title="Drag to reprioritise">${I.grip}</span>`}
  </li>`;
}

function render() {
  const all = active(), act = all.filter(matches);
  const snz = state.tasks.filter(t => !t.done && t.snoozeUntil && matches(t)).sort((a, b) => a.snoozeUntil - b.snoozeUntil), dn = state.tasks.filter(t => t.done && matches(t));
  if (sel && !act.some(t => t.id === sel)) sel = null;
  $('sub').textContent = `${all.length} to do · ${nextNudgeLabel()}`;
  refreshNext();
  const scroll = body.scrollTop;
  // While searching, every section that has a match is open.
  const open = s => query || openSec[s] ? 'open' : '';
  const empty = query ? `<div class="empty"><b>No matches</b>Nothing open matches “${esc(query)}”.</div>` : `<div class="empty"><b>All clear</b>Nothing to do right now.</div>`;
  body.innerHTML = (act.length ? `<ul id="act">${act.map(t => row(t, '')).join('')}</ul>` : (query && (snz.length || dn.length) ? '' : empty)) +
    (snz.length ? `<div class="sec ${open('snz')}" data-s="snz"><div><button data-a="sec">Snoozed · ${snz.length}<i>›</i></button></div><ul>${snz.map(t => row(t, 'snzd')).join('')}</ul></div>` : '') +
    (dn.length ? `<div class="sec ${open('done')}" data-s="done"><div><button data-a="sec">Completed · ${dn.length}<i>›</i></button><button class="clr" data-a="clear">Clear</button></div><ul>${dn.map(t => row(t, 'done')).join('')}</ul></div>` : '');
  body.scrollTop = scroll;
  document.querySelectorAll('#tb [data-m]').forEach(b => b.classList.toggle('on', b.dataset.m === mode));
  win.className = 'win m-' + mode + (query ? ' searching' : '');
  $('bMore').classList.toggle('dot', ['available', 'ready'].includes(upd.state));
  const ed = $('edit'); if (ed) { ed.focus(); ed.select(); }
}

async function act(op, undoText) {
  const r = await api.act(op);
  if (!r.ok) { banner(r.error); return; }
  if (undoText) banner(undoText, true);
}

/* banner: a message, optionally with one action button */
let bt, bannerFn = null, bannerKind = '';
function banner(text, action, keep, kind = '') {
  if (action === true) action = { label: 'Undo', fn: () => act({ op: 'undo' }) };
  bannerFn = action ? action.fn : null; bannerKind = kind;
  $('bannerText').textContent = text;
  $('bannerAct').textContent = action ? action.label : '';
  $('banner').className = 'banner show' + (action ? ' act' : '') + (kind === 'upd' ? ' upd later' : '');
  clearTimeout(bt);
  if (!keep) bt = setTimeout(hideBanner, action ? 6000 : 12000);
}
// When any other message goes, a waiting update comes back (unless "Later" was pressed).
function hideBanner() { clearTimeout(bt); $('banner').className = 'banner'; const was = bannerKind; bannerKind = ''; if (was !== 'upd') setTimeout(updateBanner, 0); }
$('bannerAct').onclick = e => { e.stopPropagation(); const f = bannerFn; bannerKind = ''; hideBanner(); if (f) f(); };
$('bannerLater').onclick = e => { e.stopPropagation(); bannerKind = ''; $('banner').className = 'banner'; api.updateLater(); };
$('banner').addEventListener('click', e => { if (!e.target.closest('button')) hideBanner(); });

/* updates */
let upd = { state: 'idle' };
function updateBanner() {
  if ($('banner').classList.contains('show') && !['upd', 'dl'].includes(bannerKind)) return; // something else is showing
  if (upd.laterUntil && upd.laterUntil > Date.now()) return;
  if (upd.state === 'available') banner(`Version ${upd.version} of Sticky Reminders is available.`, { label: 'Install', fn: () => api.downloadUpdate() }, true, 'upd');
  else if (upd.state === 'ready') banner(`Version ${upd.version} is ready.`, { label: 'Restart now', fn: () => api.installUpdate() }, true, 'upd');
}
function showUpdate(u) {
  upd = u;
  $('bMore').classList.toggle('dot', ['available', 'ready'].includes(u.state));
    const m = u.manual;
  // Asked for by hand, it shows even after "Later".
  if (m && ['available', 'ready'].includes(u.state)) upd.laterUntil = null;
  if (u.state === 'checking' && m) banner('Checking for updates…', null, true);
  else if (u.state === 'none' && m) banner(`You're up to date (version ${u.current}).`);
  else if (u.state === 'available' || u.state === 'ready') { if (bannerKind === 'upd' || m) bannerKind = 'upd'; updateBanner(); }
  else if (u.state === 'downloading') banner(`Downloading update… ${u.percent || 0}%`, null, true, 'dl');
  else if (u.state === 'error' && m) banner(`Couldn't check for updates: ${u.error || 'no connection'}`);
  else if (u.state === 'unsupported' && m) banner('This copy can\'t update itself. Install the latest Setup.exe once, then updates work from here.', { label: 'Download', fn: () => api.openReleases() }, true);
}
function moreMenu(anchor) {
  const r = anchor.getBoundingClientRect();
  const waiting = ['available', 'ready'].includes(upd.state);
  const label = upd.state === 'ready' ? 'Restart to update' : upd.state === 'downloading' ? `Downloading… ${upd.percent || 0}%` : upd.state === 'available' ? `Install version ${upd.version}` : 'Check for updates';
  const updBtn = `<button data-c="upd" class="${waiting ? 'em' : ''}"><b>${esc(label)}</b>${upd.state === 'ready' ? `<span>${esc(upd.version || '')}</span>` : ''}</button>`;
  const p = pausedUntil();
  const pause = p ? `<button data-c="resume"><b>Resume pop-ups</b><span>paused until ${esc(when(p))}</span></button>`
    : `<button data-c="p1h"><b>Pause pop-ups for 1 hour</b></button><button data-c="ptm"><b>Pause until tomorrow</b></button>`;
  const m = openMenu((waiting ? updBtn + '<hr>' : '') + pause + `<hr><button data-c="find"><b>Search</b><span>Ctrl+F</span></button><button data-c="set"><b>Settings…</b></button>` +
    (waiting ? '' : updBtn) + `<p>Sticky Reminders ${esc(upd.current || '')}</p>`, r.right - 230, r.bottom + 4);
  m.addEventListener('click', e => {
    const c = e.target.closest('[data-c]')?.dataset.c; if (!c) return; closeMenu();
    if (c === 'set') openSettings();
    else if (c === 'find') openSearch();
    else if (c === 'p1h') api.pause('1h');
    else if (c === 'ptm') api.pause('tomorrow');
    else if (c === 'resume') api.pause(null);
    else if (c === 'upd') { if (upd.state === 'ready') api.installUpdate(); else if (upd.state === 'available') api.downloadUpdate(); else if (upd.state !== 'downloading') api.checkUpdates(); }
  });
}
$('bMore').onclick = e => { e.stopPropagation(); moreMenu(e.currentTarget); };
api.on('update', showUpdate);

/* chime */
function chime() {
  try {
    const ac = new AudioContext(), t = ac.currentTime;
    ac.resume?.();
    [[880, 0], [1318.5, .16]].forEach(([f, d]) => {
      const o = ac.createOscillator(), g = ac.createGain();
      o.type = 'sine'; o.frequency.value = f; g.gain.setValueAtTime(0, t + d);
      g.gain.linearRampToValueAtTime(.12, t + d + .02); g.gain.exponentialRampToValueAtTime(.0001, t + d + .9);
      o.connect(g).connect(ac.destination); o.start(t + d); o.stop(t + d + 1);
    });
    setTimeout(() => ac.close(), 1500);
  } catch {}
}

/* menus */
function closeMenu() { if (menu) { menu.remove(); menu = null; } }
function openMenu(html, x, y) {
  closeMenu();
  menu = document.createElement('div'); menu.className = 'menu'; menu.innerHTML = html;
  document.body.appendChild(menu);
  // Always inside the window: open below the pointer if it fits, else above, else as high as it
  // can go; a menu taller than the window scrolls.
  menu.style.maxHeight = (innerHeight - 12) + 'px';
  const w = menu.offsetWidth, h = menu.offsetHeight;
  menu.style.left = Math.max(6, Math.min(x, innerWidth - w - 6)) + 'px';
  const top = y + h <= innerHeight - 6 ? y : y - h >= 6 ? y - h : innerHeight - h - 6;
  menu.style.top = Math.max(6, top) + 'px';
  menu.querySelector('button')?.focus();
  return menu;
}
function snoozeMenu(id, anchor) {
  const r = anchor.getBoundingClientRect(), p = state.prefs, now = Date.now();
  const at = n => { const d = new Date(); d.setDate(d.getDate() + n); d.setHours(p.startHour ?? 8, 0, 0, 0); return d.getTime(); };
  const afternoon = new Date(); afternoon.setHours(14, 0, 0, 0);
  const toMonday = ((8 - new Date().getDay()) % 7) || 7; // days until next Monday (a week on a Monday)
  const opts = [['In 1 hour', '1h', now + 3600e3], afternoon > now && ['This afternoon', 'this afternoon', +afternoon], ['Tomorrow', 'tomorrow', at(1)],
    toMonday > 1 && ['Monday morning', 'monday morning', at(toMonday)], ['Next week', 'week', at(7)]].filter(Boolean);
  const m = openMenu('<p>Snooze until</p>' + opts.map(o => `<button data-u="${o[1]}"><b>${o[0]}</b><span>${esc(when(o[2]))}</span></button>`).join('') +
    `<hr><label>At <input type="time" id="snzT" value="${hm(new Date(now + 2 * 3600e3)).replace(/^(\d\d):\d\d$/, '$1:00')}"><button class="go" data-u="time">Set</button></label>`, r.right - 200, r.bottom + 4);
  m.addEventListener('click', e => {
    const b = e.target.closest('[data-u]'); if (!b) return;
    const until = b.dataset.u === 'time' ? $('snzT').value : b.dataset.u;
    if (!until) return;
    closeMenu(); act({ op: 'snooze', id, until }, 'Snoozed');
  });
}
function rowMenu(id, x, y) {
  const t = state.tasks.find(t => t.id === id); if (!t) return;
  const open = !t.done && !t.snoozeUntil;
  const chosen = t.source === 'claude' && !t.colorSet ? 4 : (t.color ?? 0) % PAPER.length;
  const dueVal = t.due ? new Date(t.due - new Date(t.due).getTimezoneOffset() * 6e4).toISOString().slice(0, 16) : '';
  const m = openMenu(`<button data-c="edit"><b>Edit</b><span>E</span></button>
    <button data-c="urgent"><b>${t.urgent ? 'Not urgent' : 'Mark urgent'}</b><span>U</span></button>
    ${open ? '<button data-c="top"><b>Move to top</b><span>Alt ↑</span></button><button data-c="snooze"><b>Snooze…</b><span>S</span></button>' : '<button data-c="back"><b>Put back on the list</b></button>'}
    <hr><p>Colour</p><div class="sw">${PAPER.map((c, i) => `<button data-col="${i}" class="${i === chosen ? 'on' : ''}" style="--c:${c}" title="${COLOUR_NAMES[i]}" aria-label="${COLOUR_NAMES[i]}"></button>`).join('')}</div>
    <p>Repeat</p><div class="row-btns">${REPEATS.map(([v, l]) => `<button data-rep="${v}" class="${(t.repeat || '') === v ? 'on' : ''}">${l}</button>`).join('')}</div>
    <p>Due</p><label><input type="datetime-local" id="dueT" value="${dueVal}"><button class="go" data-c="due">Set</button></label>
    ${t.due ? '<button data-c="nodue"><b>Remove due date</b></button>' : ''}
    <hr><button data-c="del" class="danger"><b>Delete</b><span>Del</span></button>`, x, y);
  m.addEventListener('click', e => {
    const col = e.target.closest('[data-col]'), rep = e.target.closest('[data-rep]');
    if (col) { closeMenu(); act({ op: 'update', id, color: +col.dataset.col }); return; }
    if (rep) { closeMenu(); act({ op: 'update', id, repeat: rep.dataset.rep || null }); return; }
    const c = e.target.closest('[data-c]')?.dataset.c; if (!c) return;
    if (c === 'due') { const v = $('dueT').value; if (!v) return; closeMenu(); act({ op: 'update', id, due: v }); return; }
    closeMenu();
    if (c === 'nodue') act({ op: 'update', id, due: null });
    if (c === 'edit') startEdit(id);
    if (c === 'urgent') act({ op: 'update', id, urgent: !t.urgent });
    if (c === 'top') act({ op: 'move', id, to: 'top' });
    if (c === 'back') act({ op: 'unsnooze', id });
    if (c === 'del') act({ op: 'delete', id }, 'Deleted');
    if (c === 'snooze') { const z = body.querySelector(`.row[data-id="${CSS.escape(id)}"] .zz`); if (z) snoozeMenu(id, z); }
  });
}
document.addEventListener('pointerdown', e => { if (menu && !menu.contains(e.target) && !e.target.closest('#bMore')) closeMenu(); });

/* search (Ctrl+F) */
function openSearch() { $('searchBar').hidden = false; $('search').focus(); $('search').select(); }
function closeSearch() { $('searchBar').hidden = true; $('search').value = ''; if (query) { query = ''; render(); } }
$('search').addEventListener('input', e => { query = e.target.value.trim().toLowerCase(); sel = null; render(); });
$('searchX').onclick = closeSearch;

/* editing */
function startEdit(id) { editing = id; render(); }
function finishEdit(save) {
  const ed = $('edit'); if (!ed || !editing) return;
  const id = editing, v = ed.value.trim(); editing = null;
  // A leading "!" marks it urgent, as in the add box.
  const urgent = v.startsWith('!'), title = v.replace(/^!+\s*/, '');
  if (save && title) act(urgent ? { op: 'update', id, title, urgent: true } : { op: 'update', id, title }); else render();
}
body.addEventListener('keydown', e => {
  if (e.target.id !== 'edit') return;
  if (e.key === 'Enter') { e.preventDefault(); finishEdit(true); }
  if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); finishEdit(false); }
});
body.addEventListener('focusout', e => { if (e.target.id === 'edit') finishEdit(true); });
body.addEventListener('dblclick', e => { const li = e.target.closest('.row'); if (li && e.target.closest('.tx b')) startEdit(li.dataset.id); });

/* clicks */
body.addEventListener('click', e => {
  const b = e.target.closest('[data-a]'); if (!b) return;
  const li = b.closest('.row'), id = li?.dataset.id, t = id && state.tasks.find(x => x.id === id);
  if (b.dataset.a === 'chk') {
    if (t.done) act({ op: 'complete', id, done: false });
    else if (t.snoozeUntil) act({ op: 'unsnooze', id });
    else { li.classList.add('tick'); setTimeout(() => act({ op: 'complete', id }, 'Done'), 300); }
  }
  if (b.dataset.a === 'zz') snoozeMenu(id, b);
  if (b.dataset.a === 'sec') { const s = b.closest('.sec').dataset.s; openSec[s] = !openSec[s]; render(); }
  if (b.dataset.a === 'clear') act({ op: 'clearDone' }, 'Cleared completed');
});
body.addEventListener('contextmenu', e => { const li = e.target.closest('.row'); if (!li) return; e.preventDefault(); sel = li.classList.contains('done') || li.classList.contains('snzd') ? sel : li.dataset.id; rowMenu(li.dataset.id, e.clientX, e.clientY); });

// Mark a note selected without redrawing the list, so a double-click on its title still lands.
function select(li) {
  sel = li.dataset.id;
  document.querySelectorAll('.row.sel').forEach(x => x !== li && x.classList.remove('sel'));
  li.classList.add('sel');
}

/* drag to reprioritise (handle, or the note itself) */
body.addEventListener('pointerdown', e => {
  if (e.button !== 0) return;
  const li = e.target.closest('#act>.row'); if (!li || e.target.closest('button,input')) return;
  if (query) { select(li); return; } // a filtered list can't be reordered
  const list = li.parentNode, r = li.getBoundingClientRect(), ox = e.clientX - r.left, oy = e.clientY - r.top;
  let tx = 0, ty = 0, moved = false;
  const place = ev => { const b = li.getBoundingClientRect(); tx = ev.clientX - ox - (b.left - tx); ty = ev.clientY - oy - (b.top - ty); li.style.translate = `${tx}px ${ty}px`; };
  const mv = ev => {
    if (!moved && Math.hypot(ev.clientX - e.clientX, ev.clientY - e.clientY) < 5) return;
    // Capture only once it is a drag: capturing on press would send a click or double-click to
    // the note itself instead of the title under the pointer.
    if (!moved) { moved = dragging = true; li.classList.add('lift'); closeMenu(); try { li.setPointerCapture(e.pointerId); } catch {} }
    place(ev);
    const kids = [...list.children];
    const s = kids.find(s => { if (s === li) return false; const q = s.getBoundingClientRect(); return ev.clientY > q.top && ev.clientY < q.bottom; });
    if (s) { kids.indexOf(s) > kids.indexOf(li) ? list.insertBefore(li, s.nextSibling) : list.insertBefore(li, s); place(ev); try { li.setPointerCapture(e.pointerId); } catch {} }
    const br = body.getBoundingClientRect();
    if (ev.clientY < br.top + 24) body.scrollTop -= 8; else if (ev.clientY > br.bottom - 24) body.scrollTop += 8;
  };
  const up = () => {
    removeEventListener('pointermove', mv); removeEventListener('pointerup', up); removeEventListener('pointercancel', up);
    dragging = false;
    if (!moved) { select(li); return; }
    li.style.translate = ''; li.classList.remove('lift');
    const ids = [...list.children].map(x => x.dataset.id);
    // Show the new order straight away, then save it.
    state.tasks = [...ids.map(id => state.tasks.find(t => t.id === id)), ...state.tasks.filter(t => !ids.includes(t.id))];
    render(); act({ op: 'reorder', ids });
  };
  // On the window, not the note: moving the note in the list drops its pointer capture,
  // and a quick drag would then leave it behind.
  addEventListener('pointermove', mv); addEventListener('pointerup', up); addEventListener('pointercancel', up);
});

/* new reminder */
// "call the bank at 3pm": the hint shows what the time was read as; clicking it keeps the words as typed.
let keepWords = false, previewSeq = 0;
async function preview() {
  const v = $('inp').value.trim().replace(/^!+\s*/, ''), seq = ++previewSeq, chip = $('when');
  if (!v || keepWords) { chip.hidden = true; return; }
  const p = await api.preview(v);
  if (seq !== previewSeq || !p) return;
  const parts = [p.at && '⏰ ' + when(p.at), p.due && 'Due ' + when(p.due), p.repeat && '↻ ' + REPEAT_LABEL[p.repeat]].filter(Boolean);
  chip.hidden = !parts.length;
  chip.textContent = parts.join(' · ');
}
$('inp').addEventListener('input', () => { if (!$('inp').value.trim()) keepWords = false; preview(); });
$('when').onclick = () => { keepWords = true; $('when').hidden = true; $('inp').focus(); };
$('f').addEventListener('submit', e => {
  e.preventDefault();
  let v = $('inp').value.trim(); if (!v) return;
  const urgent = v.startsWith('!'); if (urgent) v = v.replace(/^!+\s*/, '');
  if (!v) return;
  $('inp').value = ''; $('when').hidden = true;
  const parse = !keepWords; keepWords = false;
  act({ op: 'add', task: { title: v, urgent }, parse });
});
function focusNew() { $('inp').focus(); }
$('bAdd').onclick = focusNew;
$('bHide').onclick = () => api.hide();
$('tb').addEventListener('click', e => { const b = e.target.closest('[data-m]'); if (b) api.setMode(b.dataset.m); });

/* the title area moves the window; double-click it for full screen and back */
document.addEventListener('mousedown', e => {
  if (e.button !== 0 || !e.target.closest('.hd,.sh-hd') || e.target.closest('button,input,select,.tb')) return;
  e.preventDefault();
  if (e.detail === 2) api.toggleFull(); else if (e.detail === 1) api.startDrag();
});
/* this is an app, not a web page: no browser menu, reload, print, find or zoom */
document.addEventListener('contextmenu', e => { if (!e.target.closest('input')) e.preventDefault(); });
document.addEventListener('keydown', e => {
  const k = e.key.toLowerCase();
  if (['f3', 'f5', 'f7', 'f12'].includes(k) || (e.ctrlKey && ['r', 'p', 'f', 'g', 'j', 'u', 's', 'o', '+', '-', '=', '0'].includes(k))) e.preventDefault();
  if (e.ctrlKey && k === 'f' && $('settings').hidden) { closeMenu(); openSearch(); }
}, true);

/* keyboard */
document.addEventListener('keydown', e => {
  const k = e.key.toLowerCase(), inInput = e.target.tagName === 'INPUT';
  if (e.ctrlKey && ['1', '2', '3', '4'].includes(k)) { e.preventDefault(); api.setMode(['corner', 'tall', 'centre', 'full'][+k - 1]); return; }
  if (e.ctrlKey && k === 'z' && !inInput) { e.preventDefault(); act({ op: 'undo' }); return; }
  if (k === 'escape') {
    if (menu) { closeMenu(); return; }
    if (!$('settings').hidden) { closeSettings(); return; }
    if (!$('searchBar').hidden && (e.target.id === 'search' || query)) { closeSearch(); return; }
    if (inInput) { e.target.blur(); return; }
    api.hide(); return;
  }
  if (e.target.id === 'search' && (k === 'arrowdown' || k === 'enter')) { e.preventDefault(); e.target.blur(); const a = active().filter(matches); if (a.length) { sel = a[0].id; render(); } return; }
  if (inInput || menu || !$('settings').hidden) return;
  const a = active().filter(matches), i = a.findIndex(t => t.id === sel);
  if (k === 'n' || (e.ctrlKey && k === 'n')) { e.preventDefault(); focusNew(); return; }
  if (k === 'arrowdown' || k === 'arrowup') {
    e.preventDefault(); if (!a.length) return;
    const d = k === 'arrowdown' ? 1 : -1;
    if (e.altKey && i > -1 && !query) { act({ op: 'move', id: sel, to: d > 0 ? 'down' : 'up' }); return; }
    sel = a[Math.max(0, Math.min(a.length - 1, i < 0 ? 0 : i + d))].id; render();
    body.querySelector('.row.sel')?.scrollIntoView({ block: 'nearest' }); return;
  }
  if (i < 0) return;
  if (k === ' ' || k === 'enter') { e.preventDefault(); const next = (a[i + 1] || a[i - 1])?.id; act({ op: 'complete', id: sel }, 'Done'); sel = next; }
  else if (k === 's') { e.preventDefault(); const z = body.querySelector('.row.sel .zz'); if (z) snoozeMenu(sel, z); }
  else if (k === 'e' || k === 'f2') { e.preventDefault(); startEdit(sel); }
  else if (k === 'u') act({ op: 'update', id: sel, urgent: !a[i].urgent });
  else if (k === 'delete' || k === 'backspace') act({ op: 'delete', id: sel }, 'Deleted');
});


/* settings */
{
  const hours = Array.from({ length: 24 }, (_, h) => `<option value="${h}">${String(h).padStart(2, '0')}:00</option>`).join('');
  $('sStart').innerHTML = hours; $('sEnd').innerHTML = hours;
}
function fillSettings() {
  const p = state.prefs;
  $('sInt').value = !p.nudges ? 'off' : String(p.interval ?? 60);
  $('sDaily').value = p.dailyTime || '09:00';
  $('sStart').value = String(p.startHour ?? 8); $('sEnd').value = String(p.endHour ?? 17);
  $('fDaily').hidden = $('sInt').value !== 'daily';
  $('fHours').hidden = ['daily', 'off'].includes($('sInt').value);
  $('sWeekends').checked = !!p.weekends; $('sSound').checked = !!p.sound; $('sOnTop').checked = !!p.onTop; $('sSnap').checked = p.snap !== false; $('sClear').checked = p.autoClear !== false; $('sTaskbar').checked = !!p.taskbar;
  $('sVer').textContent = 'Sticky Reminders ' + (upd.current || '');
  refreshNext();
}
async function openSettings() { closeMenu(); $('settings').hidden = false; fillSettings(); $('sAuto').checked = await api.autostart(); $('sInt').focus(); }
function closeSettings() { $('settings').hidden = true; }
const setPref = prefs => act({ op: 'prefs', prefs });
$('sInt').addEventListener('change', e => { const v = e.target.value; setPref(v === 'off' ? { nudges: false } : { nudges: true, interval: v === 'daily' ? 'daily' : +v }); });
$('sDaily').addEventListener('change', e => { if (e.target.value) setPref({ dailyTime: e.target.value }); });
$('sStart').addEventListener('change', e => { const v = +e.target.value; setPref({ startHour: v, endHour: Math.max(v, +$('sEnd').value) }); });
$('sEnd').addEventListener('change', e => { const v = +e.target.value; setPref({ endHour: v, startHour: Math.min(v, +$('sStart').value) }); });
[['sWeekends', 'weekends'], ['sSound', 'sound'], ['sOnTop', 'onTop'], ['sSnap', 'snap'], ['sClear', 'autoClear'], ['sTaskbar', 'taskbar'], ['sAuto', 'autostart']].forEach(([id, key]) => $(id).addEventListener('change', e => setPref({ [key]: e.target.checked })));
$('sDone').onclick = closeSettings;
$('sUpd').onclick = () => { closeSettings(); api.checkUpdates(); };
api.on('open-settings', openSettings);

/* from the main process */
api.on('state', s => { state = s; if (!dragging && !editing) render(); if (!$('settings').hidden) fillSettings(); });
api.on('mode', m => { mode = m; render(); });
api.on('focus-new', focusNew);
api.on('nudge', n => { banner(n.text); if (n.sound && state.prefs.sound) chime(); });
api.on('ask', q => banner(q.text, { label: q.label, fn: () => call(q.action) }, true));
setInterval(() => { if (!dragging && !editing && !menu) render(); }, 60000); // keep "next nudge" fresh

// The app hands the page its data as it creates the window (no waiting to ask for it);
// asking is the fallback.
const t0 = performance.now();
Promise.resolve(window.__SR_INIT__ || api.init()).then(i => {
  const t1 = performance.now();
  state = i.state; mode = i.mode; upd = i.update; nextAt = i.next;
  render();
  if (['available', 'ready'].includes(upd.state)) showUpdate(upd);
  updateBanner();
  // Drawn (and the title font is in): tell the app, which shows the window and sends anything
  // that was waiting. Not requestAnimationFrame: a window that isn't shown yet never gets a frame.
  Promise.race([document.fonts.load('700 30px Caveat'), new Promise(r => setTimeout(r, 250))])
    .finally(() => api.ready({ scriptAt: Math.round(t0), dataAfter: Math.round(t1 - t0), drawnAfter: Math.round(performance.now() - t1) }));
});
}
