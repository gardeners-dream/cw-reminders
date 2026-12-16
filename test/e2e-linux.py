#!/usr/bin/env python3
"""End-to-end check of the real Linux build, on a virtual screen.

Starts the app on a reminders file as version 1.0.2 writes it, then drives it with the mouse and
keyboard (xdotool) and through its real MCP server: typing a reminder, a snooze waking up, Claude
adding one, the four window sizes, the updater (against a local stand-in for GitHub Releases),
hiding, single instance, the global shortcut, the window being unloaded and rebuilt, and a pop-up
at a scheduled time. Takes about four minutes (it waits for real clock times).

    npx tauri build --no-bundle
    dbus-run-session -- xvfb-run -a -s "-screen 0 1920x1080x24" \
        python3 test/e2e-linux.py src-tauri/target/release/sticky-reminders /tmp/shots

Needs xvfb, xdotool, ImageMagick (import), dbus and python3-pil. Screenshots go to the second argument.
"""
import os, sys, time, json, subprocess, tempfile, shutil, signal, hashlib, base64, threading, http.server, datetime
APP = sys.argv[1]; SHOTS = sys.argv[2]; os.makedirs(SHOTS, exist_ok=True)
cfg = tempfile.mkdtemp(prefix='e2e-'); data = os.path.join(cfg, 'Sticky Reminders'); os.makedirs(os.path.join(data, 'inbox'))
F = os.path.join(data, 'reminders.json')
fails = []
def check(ok, what):
    print(('ok    ' if ok else 'FAIL  ') + what, flush=True)
    if not ok: fails.append(what)
def sh(*a): return subprocess.run(a, capture_output=True, text=True).stdout.strip()
def wins(visible=True):
    a = ['xdotool', 'search'] + (['--onlyvisible'] if visible else []) + ['--name', r'^Sticky Reminders( \([0-9]+\))?$']
    return [w for w in sh(*a).split() if w]
def geom(w):
    g = dict(l.split('=') for l in sh('xdotool', 'getwindowgeometry', '--shell', w).splitlines() if '=' in l)
    return int(g['X']), int(g['Y']), int(g['WIDTH']), int(g['HEIGHT'])
def wait(fn, secs=10, step=0.1):
    t = time.time()
    while time.time() - t < secs:
        v = fn()
        if v: return v
        time.sleep(step)
    return fn()
def shot(name): subprocess.run(['import', '-window', 'root', os.path.join(SHOTS, name + '.png')], capture_output=True)
def state(): return json.load(open(F, encoding='utf8'))
def titles(): return [t['title'] for t in state()['tasks']]
def click(w, dx, dy):
    subprocess.run(['xdotool', 'windowfocus', w])
    x, y, ww, hh = geom(w)
    subprocess.run(['xdotool', 'mousemove', str(x + (dx if dx >= 0 else ww + dx)), str(y + (dy if dy >= 0 else hh + dy)), 'click', '1'])
def procs():
    out = []
    for p in os.listdir('/proc'):
        if p.isdigit():
            try:
                c = open(f'/proc/{p}/cmdline').read().replace('\0', ' ')
                if cfg in open(f'/proc/{p}/environ').read(): out.append((int(p), c.split(' ')[0].split('/')[-1]))
            except Exception: pass
    return out
def pss(pids):
    t = 0
    for p in pids:
        try: t += sum(int(l.split()[1]) for l in open(f'/proc/{p}/smaps_rollup') if l.startswith('Pss:'))
        except Exception: pass
    return t / 1024

# ---- a local stand-in for GitHub Releases, offering version 9.9.9
installer = os.urandom(700_000); sha = base64.b64encode(hashlib.sha512(installer).digest()).decode()
yml = f"version: 9.9.9\nfiles:\n  - url: Sticky-Reminders-Setup-9.9.9.exe\n    sha512: {sha}\n    size: {len(installer)}\npath: Sticky-Reminders-Setup-9.9.9.exe\nsha512: {sha}\nreleaseDate: '2027-01-01T00:00:00.000Z'\n".encode()
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        if self.path == '/releases/latest/download/latest.yml':
            self.send_response(302); self.send_header('Location', '/releases/download/v9.9.9/latest.yml'); self.send_header('Content-Length', '0'); self.end_headers(); return
        body = yml if self.path == '/releases/download/v9.9.9/latest.yml' else installer if self.path == '/releases/download/v9.9.9/Sticky-Reminders-Setup-9.9.9.exe' else None
        if body is None: self.send_response(404); self.send_header('Content-Length', '0'); self.end_headers(); return
        self.send_response(200); self.send_header('Content-Length', str(len(body))); self.end_headers()
        for i in range(0, len(body), 70_000): self.wfile.write(body[i:i + 70_000]); time.sleep(0.05)
srv = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); threading.Thread(target=srv.serve_forever, daemon=True).start()

# ---- reminders exactly as version 1.0.2 writes them
now = int(time.time() * 1000)
t = lambda i, title, **k: dict(dict(id=i, title=title, note='', urgent=False, source='me', color=1, created=now - 5000, done=False, snoozeUntil=None), **k)
v1 = dict(version=1, tasks=[t('3fa9c1d2', 'Call the bank', note='Today 3pm', urgent=True, source='claude', color=2), t('aa11bb22', 'Book MOT — café', done=True, doneAt=now - 1000),
                             t('cc33dd44', 'Wakes in a moment', snoozeUntil=now + 14000), t('dd44ee55', 'Water the ferns', color=0)],
          prefs=dict(mode='corner', nudges=False, interval=60, dailyTime='09:00', weekends=True, startHour=8, endHour=17, sound=True, onTop=False, snap=True, welcomed=True, autostart=False, unloadAfterSeconds=60, autoGrow=False))
v1_text = json.dumps(v1, indent=2, ensure_ascii=False); open(F, 'w', encoding='utf8').write(v1_text)

env = dict(os.environ, XDG_CONFIG_HOME=cfg, XDG_DATA_HOME=cfg + '/data', XDG_CACHE_HOME=cfg + '/cache', TMPDIR=cfg, STICKY_UPDATE_BASE=f'http://127.0.0.1:{srv.server_port}/releases')
env.pop('APPDATA', None); env['GTK_USE_PORTAL'] = '0'
log = open(os.path.join(cfg, 'app.log'), 'w')
t0 = time.time()
app = subprocess.Popen([APP], env=env, stdout=log, stderr=log, start_new_session=True)
try:
    w = wait(lambda: wins(), 20)
    check(bool(w), f'window on screen {time.time() - t0:.2f}s after start'); w = w[0]
    check(geom(w) == (1301, 727, 607, 341), f'bottom-right corner of the 1920x1080 screen: {geom(w)}')
    def painted():
        shot('0-probe')
        from PIL import Image
        return len(set(Image.open(os.path.join(SHOTS, '0-probe.png')).convert('RGB').crop((1301, 727, 1908, 1068)).resize((120, 60)).getdata())) > 50
    tp = time.time(); check(wait(painted, 40, 0.5), f'page painted ({time.time() - tp:.1f}s after the window appeared; slow here because GTK waits on a desktop portal that is not there)')
    shot('1-start')
    s = state()
    check([x['title'] for x in s['tasks']] == [x['title'] for x in v1['tasks']] and s['tasks'][0] == v1['tasks'][0] and s['prefs'] == v1['prefs'], 'version-1 reminders and settings read as they were')
    check(open(os.path.join(data, 'reminders.before-v2.json'), encoding='utf8').read() == v1_text, 'untouched copy of the version-1 file kept')
    check(sorted(os.listdir(data)) == ['inbox', 'reminders.before-v2.json', 'reminders.json'], f'nothing else written to the data folder: {sorted(os.listdir(data))}')

    # type a reminder
    click(w, 200, -31); time.sleep(0.2)
    shot('1b-focused'); subprocess.run(['xdotool', 'type', '--delay', '15', '!Ring the nursery']); subprocess.run(['xdotool', 'key', 'Return'])
    check(wait(lambda: 'Ring the nursery' in titles(), 5), 'typed a reminder; saved to reminders.json')
    added = [x for x in state()['tasks'] if x['title'] == 'Ring the nursery'][0]
    check(added['urgent'] is True and added['source'] == 'me' and len(added['id']) == 8, '"!" made it urgent; same fields as version 1')
    # a time typed after it: taken off the title, and the reminder waits until then
    subprocess.run(['xdotool', 'type', '--delay', '15', 'Chase the quote in 2 hours']); time.sleep(0.4); shot('1c-typed-time'); subprocess.run(['xdotool', 'key', 'Return'])
    check(wait(lambda: 'Chase the quote' in titles(), 5), 'typed "Chase the quote in 2 hours": saved as "Chase the quote"')
    q = [x for x in state()['tasks'] if x['title'] == 'Chase the quote'][0]
    check(abs(q['snoozeUntil'] - (time.time() * 1000 + 2 * 3600e3)) < 30e3, '... snoozed for two hours')
    open_count = lambda: sum(1 for x in state()['tasks'] if not x['done'] and not x['snoozeUntil'])
    check(wait(lambda: sh('xdotool', 'getwindowname', w) == f'Sticky Reminders ({open_count()})', 3), f'window title carries the count for the taskbar: {sh("xdotool", "getwindowname", w)}')

    # snooze wake-up: comes back on its own, on top, and the window shows
    check(wait(lambda: state()['tasks'][0]['title'] == 'Wakes in a moment' and state()['tasks'][0]['snoozeUntil'] is None, 30, 0.5), 'snoozed reminder woke and moved to the top')
    time.sleep(0.5); shot('2-woke')

    # Claude adds one through the real MCP server
    m = subprocess.Popen([APP, '--mcp'], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    def rpc(i, method, params):
        m.stdin.write(json.dumps(dict(jsonrpc='2.0', id=i, method=method, params=params)) + '\n'); m.stdin.flush(); return json.loads(m.stdout.readline())
    rpc(1, 'initialize', dict(protocolVersion='2025-06-18', capabilities={}, clientInfo=dict(name='e2e', version='1')))
    r = rpc(2, 'tools/call', dict(name='add_reminder', arguments=dict(title='Approve the spring catalogue', note='From Claude')))
    check(r['result']['content'][0]['text'].startswith('Added ['), 'MCP add_reminder answered: ' + r['result']['content'][0]['text'][:60])
    check(wait(lambda: titles()[0] == 'Approve the spring catalogue', 5), 'app picked it up from the inbox within seconds, at the top')
    check(os.listdir(os.path.join(data, 'inbox')) == [], 'inbox emptied')
    time.sleep(0.4); shot('3-claude-added')
    r = rpc(3, 'tools/call', dict(name='list_reminders', arguments={}))
    check('Ring the nursery · urgent' in r['result']['content'][0]['text'], 'MCP list_reminders sees what was typed in the app')
    # a deadline a few seconds away: when it passes, the reminder moves to the top (and goes red)
    due_at = (datetime.datetime.now() + datetime.timedelta(seconds=7)).strftime('%Y-%m-%dT%H:%M:%S')
    r = rpc(31, 'tools/call', dict(name='add_reminder', arguments=dict(title='VAT return', due=due_at, position='bottom')))
    check(', due ' in r['result']['content'][0]['text'], 'MCP add_reminder with a due time: ' + r['result']['content'][0]['text'][:70])
    check(wait(lambda: 'VAT return' in titles() and titles()[0] != 'VAT return', 5), 'added at the bottom')
    check(wait(lambda: titles()[0] == 'VAT return' and state()['tasks'][0].get('overdueAt'), 20, 0.5), 'once overdue it moved to the top by itself')
    time.sleep(0.5); shot('3b-overdue')
    # repeating: ticking it off brings it back next time round
    r = rpc(32, 'tools/call', dict(name='add_reminder', arguments=dict(title='Timesheet', repeat='weekdays')))
    check(wait(lambda: 'Timesheet' in titles(), 5), 'repeating reminder added')
    r = rpc(33, 'tools/call', dict(name='complete_reminder', arguments=dict(id='Timesheet')))
    check('comes back' in r['result']['content'][0]['text'], 'completing it says when it comes back: ' + r['result']['content'][0]['text'][:80])
    check(wait(lambda: [x for x in state()['tasks'] if x['title'] == 'Timesheet'][0]['snoozeUntil'], 5), '... and the app snoozed it to the next weekday rather than finishing it')
    t_ = [x for x in state()['tasks'] if x['title'] == 'Timesheet'][0]
    check(not t_['done'] and datetime.datetime.fromtimestamp(t_['snoozeUntil'] / 1000).weekday() < 5, 'next occurrence is on a weekday')

    # ---- layouts: by day, then the user's own sections, then back to one list with nothing lost
    def inbox(op):
        open(os.path.join(data, 'inbox', 'x.tmp'), 'w').write(json.dumps(op)); os.rename(os.path.join(data, 'inbox', 'x.tmp'), os.path.join(data, 'inbox', f'{int(time.time()*1000)}-{len(os.listdir(os.path.join(data, "inbox")))}-e2e.json'))
    ymd = lambda n: (datetime.date.today() + datetime.timedelta(days=n)).isoformat()
    def said(r): return r['result']['content'][0]['text']
    def find(title): return [x for x in state()['tasks'] if x['title'] == title][0]
    tasks_before = state()['tasks']
    inbox(dict(op='prefs', prefs=dict(layout='days')))
    check(wait(lambda: state()['prefs'].get('layout') == 'days', 5) and state()['tasks'] == tasks_before, 'layout set to "by day": one setting changed, every reminder as it was')
    click(w, 200, -31); time.sleep(0.2)
    subprocess.run(['xdotool', 'type', '--delay', '15', 'Ring Sam tomorrow']); time.sleep(0.4); shot('3c-days-typed'); subprocess.run(['xdotool', 'key', 'Return'])
    check(wait(lambda: 'Ring Sam' in titles(), 5) and find('Ring Sam').get('day') == ymd(1) and not find('Ring Sam')['snoozeUntil'], 'typed "Ring Sam tomorrow": filed under tomorrow, in sight (not snoozed)')
    today_count = lambda: sum(1 for x in state()['tasks'] if not x['done'] and not x['snoozeUntil'] and (x.get('day', '') <= ymd(0) or (x.get('due') or 1e18) <= time.time() * 1000))
    check(wait(lambda: sh('xdotool', 'getwindowname', w) == f'Sticky Reminders ({today_count()})', 3) and today_count() == open_count() - 1, f'the count is what is left for today: {sh("xdotool", "getwindowname", w)}')
    r = rpc(34, 'tools/call', dict(name='add_reminder', arguments=dict(title='Book the van', day='tomorrow', position='bottom')))
    check(', under ' in said(r) and 'shows once' not in said(r), 'MCP add_reminder with a day: ' + said(r)[:70])
    check(wait(lambda: 'Book the van' in titles() and find('Book the van').get('day') == ymd(1), 5), '... filed under tomorrow by the app')
    r = rpc(35, 'tools/call', dict(name='list_reminders', arguments={}))
    check(said(r).startswith('Laid out by day.\n\nToday:\n') and '\n\nTomorrow (' in said(r) and said(r).index('Tomorrow (') < said(r).index('Ring Sam'), 'MCP list_reminders groups by day')
    time.sleep(0.4); shot('3d-days-corner')
    click(w, -190, 32); wait(lambda: geom(w) == (1301, 12, 607, 1056), 3); time.sleep(12.5); shot('3e-days-tall')   # (the "Claude added" message has gone by now)
    # drag a note from Today down past the other days with the real mouse: it is filed under a later day; Ctrl+Z puts it back
    x, y, ww, hh = geom(w)
    subprocess.run(['xdotool', 'mousemove', str(x + 300), str(y + 100)]); time.sleep(0.1); subprocess.run(['xdotool', 'mousedown', '1'])
    for yy in range(y + 110, y + hh - 110, 24): subprocess.run(['xdotool', 'mousemove', str(x + 300), str(yy)]); time.sleep(0.03)
    time.sleep(0.2); shot('3f-days-dragging'); subprocess.run(['xdotool', 'mouseup', '1'])
    far = lambda: [x['title'] for x in state()['tasks'] if x.get('day', '') > ymd(1)]
    check(wait(lambda: len(far()) == 1, 5), f'dragged a note from Today down to a later day with the mouse: {far()} {[x.get("day") for x in state()["tasks"] if x.get("day")]}')
    time.sleep(0.3); shot('3g-days-dragged')
    subprocess.run(['xdotool', 'key', 'ctrl+z'])
    check(wait(lambda: far() == [], 5), 'Ctrl+Z put it back in Today')
    # the user's own sections
    inbox(dict(op='prefs', prefs=dict(layout='custom')))
    check(wait(lambda: [s_['name'] for s_ in state()['prefs'].get('sections', [])] == ['To do'], 5), 'layout set to "own sections": starts with one section, "To do"')
    r = rpc(36, 'tools/call', dict(name='update_reminder', arguments=dict(id='Book the van', section='Deliveries')))
    check(said(r).startswith('Updated "Book the van", in Deliveries.'), 'MCP update_reminder with a section: ' + said(r)[:60])
    check(wait(lambda: [s_['name'] for s_ in state()['prefs']['sections']] == ['To do', 'Deliveries'] and find('Book the van').get('section') == state()['prefs']['sections'][1]['id'], 5), '... a new section name made the section, and the reminder is in it')
    r = rpc(37, 'tools/call', dict(name='list_reminders', arguments={}))
    check(said(r).startswith('Laid out in sections.\n\nTo do:\n') and '\n\nDeliveries:\n' in said(r), 'MCP list_reminders groups by section')
    time.sleep(0.4); shot('3h-sections-tall')
    subprocess.run(['xdotool', 'key', 'ctrl+1']); wait(lambda: geom(w) == (1301, 727, 607, 341), 3); time.sleep(0.4); shot('3i-sections-corner')
    order = [x['id'] for x in state()['tasks']]
    inbox(dict(op='prefs', prefs=dict(layout='list')))
    check(wait(lambda: state()['prefs'].get('layout') == 'list', 5) and [x['id'] for x in state()['tasks']] == order and all(t_ in state()['tasks'] for t_ in tasks_before), 'back to one list: same order, and the reminders from before are untouched')
    time.sleep(0.3); shot('3j-list-again')

    # the corner grows with the list (bottom-right corner fixed, up to half the screen) and shrinks back
    open_n = lambda: len([t_ for t_ in state()['tasks'] if not t_['done'] and not t_.get('snoozeUntil')])
    n_open = open_n()
    inbox(dict(op='prefs', prefs=dict(autoGrow=True)))
    grown = lambda: (lambda g: g[0] == 1301 and g[1] + g[3] == 1068 and g[3] != 341 and 220 <= g[3] <= 540)(geom(w))
    check(wait(grown, 5), f'corner fitted to {n_open} open notes, bottom edge kept: {geom(w)}'); time.sleep(0.6); h0 = geom(w)[3]; shot('3k-corner-fitted')
    for k in range(8):
        inbox(dict(op='add', task=dict(title=f'Growing list {k}'))); time.sleep(0.05)
    wait(lambda: open_n() == n_open + 8, 8)
    check(wait(lambda: geom(w)[3] == 540 and geom(w)[1] == 528, 6), f'with many notes, half the screen tall: {geom(w)}'); time.sleep(0.4); shot('3l-corner-half')
    for t_ in [t_ for t_ in state()['tasks'] if t_['title'].startswith('Growing list')]:
        inbox(dict(op='delete', id=t_['id'])); time.sleep(0.05)
    wait(lambda: open_n() == n_open, 8)
    # (the "Claude added" banner may still be showing, a line taller than before)
    check(wait(lambda: grown() and abs(geom(w)[3] - h0) <= 60, 8), f'shrinks back as notes go: {geom(w)} (was {h0})'); shot('3m-corner-shrunk')
    inbox(dict(op='prefs', prefs=dict(autoGrow=False)))
    check(wait(lambda: geom(w) == (1301, 727, 607, 341), 5), f'switched off: the fixed corner again: {geom(w)}')

    # window sizes
    click(w, -190, 32); check(wait(lambda: geom(w) == (1301, 12, 607, 1056), 3), f'Tall button: {geom(w)}')
    check(state()['prefs']['mode'] == 'tall', 'size remembered'); time.sleep(0.3); shot('4-tall')
    subprocess.run(['xdotool', 'key', 'ctrl+3']); check(wait(lambda: geom(w) == (519, 119, 883, 842), 3), f'Ctrl+3 centre: {geom(w)}')
    subprocess.run(['xdotool', 'key', 'ctrl+4']); check(wait(lambda: geom(w) == (0, 0, 1920, 1080), 3), f'Ctrl+4 full screen: {geom(w)}')
    subprocess.run(['xdotool', 'key', 'ctrl+1']); check(wait(lambda: geom(w) == (1301, 727, 607, 341), 3), f'Ctrl+1 back to the corner: {geom(w)}')

    # updater: the quiet check a minute after start finds 9.9.9; Install downloads and verifies it
    def upd_file(): return os.path.join(cfg, 'sticky-reminders-update', 'Sticky-Reminders-Setup-9.9.9.exe')
    time.sleep(max(0, 66 - (time.time() - t0))); shot('5-update-available')
    x, y, ww, hh = geom(w)
    subprocess.run(['xdotool', 'mousemove', str(x + ww - 90), str(y + 79), 'click', '1'])   # the banner's "Install" (left of "Later")
    check(wait(lambda: os.path.exists(upd_file()), 15), 'update offered, Install clicked, installer downloaded')
    check(os.path.exists(upd_file()) and open(upd_file(), 'rb').read() == installer, 'downloaded installer is byte-for-byte the published one')
    time.sleep(0.5); shot('6-update-ready')

    # hide; a second start brings the running copy back instead of opening another
    subprocess.run(['xdotool', 'mousemove', str(x + 300), str(y + 200), 'click', '1']); subprocess.run(['xdotool', 'key', 'Escape']); subprocess.run(['xdotool', 'key', 'Escape'])
    check(wait(lambda: not wins(), 3), 'Esc hides the window')
    second = subprocess.run([APP], env=env, capture_output=True, timeout=20)
    check(wait(lambda: bool(wins()), 5) and app.poll() is None, 'starting it again shows the running copy (single instance)')

    # a pop-up at a set time: hide, schedule "once a day" for the next minute, wait
    subprocess.run(['xdotool', 'mousemove', str(x + 300), str(y + 200), 'click', '1']); subprocess.run(['xdotool', 'key', 'Escape']); subprocess.run(['xdotool', 'key', 'Escape'])
    check(wait(lambda: not wins(), 3), 'hidden again')
    subprocess.run(['xdotool', 'key', 'ctrl+alt+r'])
    check(wait(lambda: bool(wins()), 5), 'Ctrl+Alt+R (global shortcut) shows it from anywhere')
    time.sleep(0.5); subprocess.run(['xdotool', 'type', '--delay', '15', 'Typed after the shortcut']); subprocess.run(['xdotool', 'key', 'Return'])
    check(wait(lambda: 'Typed after the shortcut' in titles(), 5), '... with the cursor already in "New reminder"')
    subprocess.run(['xdotool', 'key', 'Escape']); subprocess.run(['xdotool', 'key', 'Escape'])
    check(wait(lambda: not wins(), 3), 'hidden once more')
    hidden_at = time.time()
    before = [p for p in procs() if 'WebKit' in p[1]]
    mem_shown = pss([p[0] for p in procs()])
    check(wait(lambda: not [p for p in procs() if 'WebKitWebProcess' in p[1]], 90, 1), f'after ~{time.time() - hidden_at:.0f}s hidden (set to 60 s for this test) the window was unloaded: its web process is gone')
    time.sleep(1); left = procs(); mem_unloaded = pss([p[0] for p in left])
    print(f'      memory (PSS): {mem_shown:.0f} MB with the window loaded, {mem_unloaded:.0f} MB unloaded ({[p[1] for p in left]})')
    check(app.poll() is None and not wins(False), 'app still running with no window at all')
    # ... and it can still pop up: Claude adds a reminder
    r = rpc(4, 'tools/call', dict(name='add_reminder', arguments=dict(title='Added while unloaded')))
    w2 = wait(lambda: wins(), 10)
    check(bool(w2) and 'Added while unloaded' in titles(), 'a reminder from Claude rebuilt the window and showed it'); w = w2[0]
    check(geom(w) == (1301, 727, 607, 341), f'rebuilt window is in its place: {geom(w)}')
    time.sleep(0.5); shot('7-rebuilt-after-unload')
    m.stdin.close(); m.wait(5)

    # scheduled pop-up: once a day at the next minute (set through the inbox, as a settings change)
    x, y, ww, hh = geom(w)
    subprocess.run(['xdotool', 'mousemove', str(x + 300), str(y + 200), 'click', '1']); subprocess.run(['xdotool', 'key', 'Escape']); subprocess.run(['xdotool', 'key', 'Escape'])
    wait(lambda: not wins(), 3)
    nxt = datetime.datetime.now() + datetime.timedelta(minutes=1 if datetime.datetime.now().second < 50 else 2)
    op = dict(op='prefs', prefs=dict(nudges=True, interval='daily', dailyTime=nxt.strftime('%H:%M')))
    open(os.path.join(data, 'inbox', 'x.tmp'), 'w').write(json.dumps(op)); os.rename(os.path.join(data, 'inbox', 'x.tmp'), os.path.join(data, 'inbox', f'{int(time.time()*1000)}-e2e.json'))
    check(wait(lambda: state()['prefs'].get('dailyTime') == nxt.strftime('%H:%M'), 5), f'pop-up scheduled for {nxt.strftime("%H:%M")}')
    check(not wins(), 'still hidden before the time')
    due = nxt.replace(second=0, microsecond=0).timestamp()
    shown = wait(lambda: bool(wins()), due - time.time() + 12, 0.25)
    check(shown and time.time() >= due - 0.5, f'popped up on schedule ({time.time() - due:+.1f}s from {nxt.strftime("%H:%M")}:00)')
    time.sleep(0.6); shot('8-scheduled-pop-up')

    # paused: the next scheduled time passes quietly
    subprocess.run(['xdotool', 'key', 'Escape']); subprocess.run(['xdotool', 'key', 'Escape'])
    wait(lambda: not wins(), 3)
    nxt = datetime.datetime.now() + datetime.timedelta(minutes=1 if datetime.datetime.now().second < 50 else 2)
    for i, op in enumerate([dict(op='pause', until='1h'), dict(op='prefs', prefs=dict(dailyTime=nxt.strftime('%H:%M')))]):
        open(os.path.join(data, 'inbox', 'x.tmp'), 'w').write(json.dumps(op)); os.rename(os.path.join(data, 'inbox', 'x.tmp'), os.path.join(data, 'inbox', f'{int(time.time()*1000)}-{i}-e2e.json'))
    check(wait(lambda: (state()['prefs'].get('pausedUntil') or 0) > time.time() * 1000 + 3500e3, 5), 'pop-ups paused for an hour')
    due = nxt.replace(second=0, microsecond=0).timestamp()
    shown = wait(lambda: bool(wins()), due - time.time() + 12, 0.25)
    check(not shown, f'no pop-up at {nxt.strftime("%H:%M")} while paused')
    check(open(os.path.join(cfg, 'app.log')).read().count('panicked') == 0, 'no errors in the app log')
    final = state()
    check(final['version'] == 1 and all(k in final['prefs'] for k in v1['prefs']) and [x for x in final['tasks'] if x['id'] == '3fa9c1d2'][0] == v1['tasks'][0], 'file is still in the version-1 format; untouched reminders identical')
finally:
    try: os.killpg(app.pid, signal.SIGTERM)
    except Exception: pass
    time.sleep(0.5)
    print('--- app log:\n' + '\n'.join(l for l in open(os.path.join(cfg, 'app.log')).read().splitlines() if 'dbus' not in l.lower() and 'libEGL' not in l and l.strip())[:1500])
    shutil.rmtree(cfg, ignore_errors=True)
print('\n' + (f'{len(fails)} FAILED' if fails else 'all end-to-end checks passed'))
sys.exit(1 if fails else 0)
