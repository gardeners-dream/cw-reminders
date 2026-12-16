//! The desktop app: one small window, a tray icon and a once-a-second timer.
//!
//! All data lives here (in `Inner`), not in the web page. The page only draws
//! what it is sent, which is what lets the window be closed completely while
//! hidden: the app then idles as a tray icon in a few megabytes and rebuilds
//! the window when it is next needed.
//!
//! Locking rule: never hold the `Inner` lock while calling into a window, the
//! tray or the web page. Those calls can re-enter our event handlers.

use crate::core::{self, Paths, State, Task};
use crate::layout::{self, Rect};
use crate::update::{self, Manifest};
use crate::{claude, migrate, platform, trace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt as _, ShortcutState};

const WINDOW: &str = "main";
const TRAY: &str = "main";
/// A hidden window is closed completely after this many seconds, freeing the web view's
/// memory (`prefs.unloadAfterSeconds` overrides it; 0 keeps the window loaded for good).
const UNLOAD_AFTER_SECS: i64 = 300;
/// Events the page must not miss; they wait for it if it is still loading.
const QUEUED: [&str; 4] = ["nudge", "focus-new", "open-settings", "ask"];

#[derive(Default)]
struct Update {
    state: &'static str, // idle, checking, none, available, downloading, ready, error, unsupported
    version: Option<String>,
    percent: u8,
    error: Option<String>,
    manual: bool,
    manifest: Option<Manifest>,
    installer: Option<PathBuf>,
    /// "Later" was pressed on the update banner: don't bring it back before this time.
    later_until: Option<i64>,
}

struct Inner {
    paths: Paths,
    state: State,
    /// Earlier reminders, with the sections as they were (a deleted section comes back too).
    undo: Vec<(Vec<Task>, Option<Value>)>,
    /// The date last drawn: at midnight the Days layout and the count move on.
    today: chrono::NaiveDate,
    last_nudge: Option<i64>,
    update: Update,
    quitting: bool,
    // window
    creating: bool,
    page_ready: bool,
    /// Show the window once its page has loaded; the bool is whether to focus it.
    show_when_ready: Option<bool>,
    queued: Vec<(String, Value)>,
    hidden_since: Option<Instant>,
    last_blur: Option<Instant>,
    last_work_area: Option<(Rect, f64)>,
    /// The height (CSS px) the page's content asks for in the corner, so the window can grow.
    fit_height: Option<f64>,
    // moving
    anim: u64,
    animating: bool,
    ignore_moves_until: Instant,
    moved_at: Option<Instant>,
    watching_move: bool,
}

pub struct Shared(Mutex<Inner>);

fn with<R>(app: &AppHandle, f: impl FnOnce(&mut Inner) -> R) -> R {
    let shared = app.state::<Shared>();
    let mut inner = shared.0.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut inner)
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(WINDOW)
}

/* ---------- storage ---------- */

fn persist(app: &AppHandle) {
    with(app, |i| {
        if let Err(e) = core::save(&i.paths.file, &i.state) {
            eprintln!("save failed: {e}");
        }
    });
}

/// Send something to the page, as `window.__sr(name, payload)`.
fn push(app: &AppHandle, name: &str, payload: Value) {
    let ready = with(app, |i| {
        if !i.page_ready && QUEUED.contains(&name) {
            i.queued.push((name.to_string(), payload.clone()));
        }
        i.page_ready
    });
    if ready {
        if let Some(w) = window(app) {
            let _ = w.eval(format!("window.__sr&&window.__sr({},{})", json!(name), payload));
        }
    }
}

fn broadcast(app: &AppHandle) {
    let state = with(app, |i| i.state.to_value());
    push(app, "state", state);
    refresh_tray(app);
    show_count(app);
}

/// How many are open, on the taskbar button (a small red badge) and in the window's title.
fn show_count(app: &AppHandle) {
    let Some(w) = window(app) else { return };
    let open = with(app, |i| i.state.open_count(core::now_ms()));
    let _ = w.set_title(&if open == 0 { "Sticky Reminders".to_string() } else { format!("Sticky Reminders ({open})") });
    // The taskbar badge only when there is a taskbar button; the tray icon always shows the count.
    #[cfg(windows)]
    let _ = w.set_overlay_icon(if with(app, |i| i.state.prefs.taskbar()) { platform::badge(open) } else { None });
}

/* ---------- window sizes on the primary display ---------- */

fn work_area(app: &AppHandle) -> Option<(Rect, f64)> {
    let m = app.primary_monitor().ok().flatten()?;
    let wa = m.work_area();
    Some((Rect { x: wa.position.x, y: wa.position.y, w: wa.size.width as i32, h: wa.size.height as i32 }, m.scale_factor()))
}

fn bounds_for(app: &AppHandle, mode: &str) -> Option<Rect> {
    let (wa, scale) = work_area(app)?;
    let b = layout::bounds_for(mode, wa, scale);
    let fit = with(app, |i| i.fit_height.filter(|_| i.state.prefs.auto_grow()));
    Some(match fit {
        Some(want) if mode == "corner" => layout::corner_fit(b, wa, scale, want),
        _ => b,
    })
}

/// The page says how tall its content is; in the corner, grow or shrink to it.
#[tauri::command]
fn fit_height(app: AppHandle, height: f64) {
    if !height.is_finite() || height <= 0.0 {
        return;
    }
    with(&app, |i| i.fit_height = Some(height));
    if current_mode(&app) != "corner" || with(&app, |i| !i.state.prefs.auto_grow()) {
        return;
    }
    let Some(w) = window(&app) else { return };
    if w.is_maximized().unwrap_or(false) {
        return;
    }
    if let (Some(want), Some(now)) = (bounds_for(&app, "corner"), platform::bounds(&w)) {
        if want != now {
            if w.is_visible().unwrap_or(false) { animate_to(&app, &w, want) } else { place(&app, &w, want) }
        }
    }
}

fn place(app: &AppHandle, w: &WebviewWindow, r: Rect) {
    with(app, |i| {
        i.anim += 1;
        i.animating = false;
        i.ignore_moves_until = Instant::now() + Duration::from_millis(400);
    });
    platform::set_bounds(w, r);
}

fn animate_to(app: &AppHandle, w: &WebviewWindow, to: Rect) {
    let Some(from) = platform::bounds(w) else { return place(app, w, to) };
    let run = with(app, |i| {
        i.anim += 1;
        i.animating = true;
        i.anim
    });
    let (app, w) = (app.clone(), w.clone());
    thread::spawn(move || {
        let (t0, ms) = (Instant::now(), 180.0);
        loop {
            let t = (t0.elapsed().as_secs_f64() * 1000.0 / ms).min(1.0);
            if with(&app, |i| i.anim != run) {
                return; // a newer move took over
            }
            platform::set_bounds(&w, layout::lerp(from, to, t));
            if t >= 1.0 {
                break;
            }
            thread::sleep(Duration::from_millis(12));
        }
        thread::sleep(Duration::from_millis(60));
        with(&app, |i| {
            if i.anim == run {
                i.animating = false;
                i.ignore_moves_until = Instant::now() + Duration::from_millis(200);
            }
        });
    });
}

fn set_mode(app: &AppHandle, mode: &str, animate: bool) {
    let mode = layout::valid_mode(mode);
    with(app, |i| i.state.prefs.0.insert("mode".into(), json!(mode)));
    persist(app);
    if let Some(w) = window(app) {
        if w.is_maximized().unwrap_or(false) {
            let _ = w.unmaximize();
        }
        if let Some(b) = bounds_for(app, mode) {
            if animate && w.is_visible().unwrap_or(false) {
                animate_to(app, &w, b);
            } else {
                place(app, &w, b);
            }
        }
    }
    push(app, "mode", json!(mode));
    refresh_tray(app);
}

fn current_mode(app: &AppHandle) -> String {
    with(app, |i| layout::valid_mode(i.state.prefs.mode()).to_string())
}

/// After the user drags the window, snap to the nearest preset on the main screen.
fn snap_after_drag(app: &AppHandle) {
    let (snap, mode) = with(app, |i| (i.state.prefs.snap(), i.state.prefs.mode().to_string()));
    let Some(w) = window(app) else { return };
    if !snap || w.is_maximized().unwrap_or(false) || w.is_minimized().unwrap_or(false) {
        return;
    }
    if let (Some(b), Some((wa, scale))) = (platform::bounds(&w), work_area(app)) {
        set_mode(app, layout::snap_mode(b, wa, scale, &mode), true);
    }
}

/// The window moved. If that was the user dragging it, wait for them to let go, then snap.
fn on_moved(app: &AppHandle) {
    // Where we can see the mouse buttons (Windows), `start_drag` follows the drag itself.
    if platform::mouse_buttons_up().is_some() {
        return;
    }
    let start = with(app, |i| {
        if i.animating || Instant::now() < i.ignore_moves_until {
            return false;
        }
        i.moved_at = Some(Instant::now());
        !std::mem::replace(&mut i.watching_move, true)
    });
    if !start {
        return;
    }
    let app = app.clone();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(40));
        let Some(still_for) = with(&app, |i| i.moved_at.map(|t| t.elapsed())) else {
            with(&app, |i| i.watching_move = false);
            return; // cancelled
        };
        if still_for > Duration::from_millis(400) {
            with(&app, |i| {
                i.watching_move = false;
                i.moved_at = None;
            });
            return snap_after_drag(&app);
        }
    });
}

/* ---------- the window itself ---------- */

fn create_window(app: &AppHandle) {
    let (mode, on_top, taskbar) = with(app, |i| (i.state.prefs.mode().to_string(), i.state.prefs.on_top(), i.state.prefs.taskbar()));
    let built = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("index.html".into()))
        .title("Sticky Reminders")
        .visible(false)
        .decorations(false)
        .resizable(true)
        .maximizable(true)
        .min_inner_size(320.0, 220.0)
        .inner_size(607.0, 329.0)
        .always_on_top(on_top)
        .skip_taskbar(!taskbar)
        // Web view switches (Windows). The first two lines are what Tauri sets by default; the
        // rest stop the web view's own background chores (update checks, syncing, reporting),
        // none of which a page that only ever shows local files needs. On a Windows test
        // machine this cut idle CPU with the window showing to about a third.
        .additional_browser_args(concat!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
            " --autoplay-policy=no-user-gesture-required",
            " --disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --no-pings"
        ))
        // The page gets its data with the window, so it can draw without asking first.
        .initialization_script(format!("window.__SR_INIT__={};", first_draw(app)))
        // Only the app's own page may load here.
        .on_navigation(|url| matches!(url.scheme(), "tauri" | "about") || url.host_str() == Some("tauri.localhost"))
        // Loaded means drawn (the page draws as its script runs), so the window can be shown.
        .on_page_load(|w, load| {
            if load.event() == tauri::webview::PageLoadEvent::Finished && load.url().scheme() != "about" {
                trace::mark("page loaded");
                page_is_ready(w.app_handle());
            }
        })
        .build();
    trace::mark("window created");
    let w = match built {
        Ok(w) => w,
        Err(e) => {
            eprintln!("could not create the window: {e}");
            return with(app, |i| i.creating = false);
        }
    };
    let dark = matches!(w.theme(), Ok(tauri::Theme::Dark));
    let _ = w.set_background_color(Some(if dark { tauri::window::Color(0x1d, 0x1d, 0x20, 255) } else { tauri::window::Color(0xfb, 0xfb, 0xf9, 255) }));
    if let Some(b) = bounds_for(app, &mode) {
        place(app, &w, b);
    }
    with(app, |i| {
        i.creating = false;
        i.last_work_area = None;
    });
}

/// The page has drawn itself: show the window if someone is waiting for it, and deliver what queued up.
fn page_is_ready(app: &AppHandle) {
    let Some((show_now, queued)) = with(app, |i| {
        (!std::mem::replace(&mut i.page_ready, true)).then(|| {
            i.hidden_since = Some(Instant::now());
            (i.show_when_ready.take(), std::mem::take(&mut i.queued))
        })
    }) else {
        return; // already done
    };
    if let (Some(focus), Some(w)) = (show_now, window(app)) {
        present(app, &w, focus);
    }
    // Anything that changed while the page was loading.
    broadcast(app);
    for (name, payload) in queued {
        push(app, &name, payload);
    }
}

/// Start loading the window without showing it, so that it is ready (or nearly) if it is
/// asked for in a moment. If nobody asks, it is unloaded again like any hidden window.
fn prewarm(app: &AppHandle) {
    if window(app).is_none() && !with(app, |i| std::mem::replace(&mut i.creating, true)) {
        let app = app.clone();
        thread::spawn(move || create_window(&app));
    }
}

/// Bring the window to the user. Creates it first if it has been unloaded.
fn show(app: &AppHandle, focus: bool, mode: Option<&str>) {
    if let Some(m) = mode {
        set_mode(app, m, false);
    }
    let w = window(app);
    let create = with(app, |i| {
        if w.is_some() && i.page_ready {
            return None;
        }
        i.show_when_ready = Some(focus || i.show_when_ready == Some(true));
        Some(w.is_none() && !std::mem::replace(&mut i.creating, true))
    });
    match (create, w) {
        (None, Some(w)) => present(app, &w, focus),
        (Some(true), _) => {
            // Never build a window from inside an event handler (it can deadlock on Windows).
            let app = app.clone();
            thread::spawn(move || create_window(&app));
        }
        _ => {} // already loading; it shows itself when ready
    }
}

fn present(app: &AppHandle, w: &WebviewWindow, focus: bool) {
    // Without focus, showing it restores a minimised window too (without activating it).
    if focus && w.is_minimized().unwrap_or(false) {
        let _ = w.unminimize();
    }
    if focus {
        let _ = w.show();
        let _ = w.set_focus();
    } else {
        platform::show_inactive(w);
    }
    trace::mark("window shown");
    // Now that it is on screen its exact frame is known; nudge it if the first placement was a pixel out.
    if let (Some(want), Some(now)) = (bounds_for(app, &current_mode(app)), platform::bounds(w)) {
        let close = |a: i32, b: i32| (a - b).abs() <= 16;
        if now != want && close(now.x, want.x) && close(now.y, want.y) && close(now.w, want.w) && close(now.h, want.h) {
            place(app, w, want);
        }
    }
    with(app, |i| i.hidden_since = None);
    // Briefly sit above everything so a pop-up is actually seen.
    let _ = w.set_always_on_top(true);
    let (app, w2) = (app.clone(), w.clone());
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(1500));
        let _ = w2.set_always_on_top(with(&app, |i| i.state.prefs.on_top()));
    });
    if !w.is_focused().unwrap_or(false) {
        let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
    }
}

fn hide(app: &AppHandle) {
    if let Some(w) = window(app) {
        let _ = w.hide();
    }
    with(app, |i| i.hidden_since = Some(Instant::now()));
}

fn is_showing(app: &AppHandle) -> bool {
    window(app).is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
}

/// Close the hidden window for real once it has been out of sight for a while.
fn unload_if_idle(app: &AppHandle) {
    let due = with(app, |i| {
        let after = i.state.prefs.get("unloadAfterSeconds").and_then(Value::as_i64).unwrap_or(UNLOAD_AFTER_SECS);
        after > 0
            && i.page_ready
            && i.update.state != "downloading"
            && i.show_when_ready.is_none()
            && i.hidden_since.is_some_and(|t| t.elapsed() > Duration::from_secs(after as u64))
    });
    if !due {
        return;
    }
    if let Some(w) = window(app).filter(|w| !w.is_visible().unwrap_or(true)) {
        with(app, |i| {
            i.page_ready = false;
            i.hidden_since = None;
        });
        let _ = w.destroy();
    }
}

fn on_window_event(w: &tauri::Window, event: &WindowEvent) {
    let app = w.app_handle();
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            if !with(app, |i| i.quitting) {
                api.prevent_close();
                hide(app);
            }
        }
        WindowEvent::Moved(_) => on_moved(app),
        WindowEvent::Resized(_) => {
            // Dragging to the top of the screen (or double-clicking the title) maximises:
            // treat it as full screen / back.
            if w.is_maximized().unwrap_or(false) && !with(app, |i| i.animating) {
                with(app, |i| i.moved_at = None);
                let _ = w.unmaximize();
                toggle_full(app.clone());
            }
        }
        WindowEvent::Focused(false) => with(app, |i| i.last_blur = Some(Instant::now())),
        WindowEvent::ScaleFactorChanged { .. } => with(app, |i| i.last_work_area = None),
        WindowEvent::Destroyed => with(app, |i| {
            i.page_ready = false;
            i.hidden_since = None;
        }),
        _ => {}
    }
}

/// If the screen changed (resolution, scaling, taskbar), put the window back in its place.
fn follow_display(app: &AppHandle) {
    let Some(now) = work_area(app) else { return };
    let changed = with(app, |i| i.last_work_area.replace(now).is_some_and(|old| old != now));
    if changed {
        let mode = current_mode(app);
        set_mode(app, &mode, false);
    }
}

/* ---------- changes ---------- */

fn act(app: &AppHandle, op: &Value, user: bool) -> Value {
    let kind = op.get("op").and_then(Value::as_str).unwrap_or("");
    let result = with(app, |i| {
        if kind == "undo" {
            let (tasks, sections) = i.undo.pop().ok_or("Nothing to undo")?;
            i.state.tasks = tasks;
            match sections {
                Some(s) => i.state.prefs.0.insert("sections".into(), s),
                None => i.state.prefs.0.remove("sections"),
            };
            return Ok(());
        }
        let before = (i.state.tasks.clone(), i.state.prefs.get("sections").cloned());
        core::apply_op(&mut i.state, op, core::now_ms())?;
        // Settings, and folding a section away, are not things to undo.
        if user && kind != "prefs" && op.get("action").and_then(Value::as_str) != Some("collapse") {
            i.undo.push(before);
            if i.undo.len() > 30 {
                i.undo.remove(0);
            }
        }
        Ok::<(), String>(())
    });
    if let Err(e) = result {
        return json!({ "ok": false, "error": e });
    }
    if kind == "prefs" {
        apply_prefs(app, op.get("prefs").unwrap_or(&Value::Null));
    }
    persist(app);
    broadcast(app);
    json!({ "ok": true })
}

fn apply_prefs(app: &AppHandle, changed: &Value) {
    if let Some(w) = window(app) {
        let _ = w.set_always_on_top(with(app, |i| i.state.prefs.on_top()));
        if changed.get("autoGrow").is_some() && current_mode(app) == "corner" {
            if let Some(b) = bounds_for(app, "corner") {
                animate_to(app, &w, b);
            }
        }
        if changed.get("taskbar").is_some() {
            let _ = w.set_skip_taskbar(!with(app, |i| i.state.prefs.taskbar()));
            show_count(app);
        }
    }
    if let Some(on) = changed.get("autostart") {
        set_autostart(core::truthy(Some(on)));
    }
    // Changing the schedule shouldn't fire a pop-up for a time that has just passed.
    if ["interval", "dailyTime", "startHour", "endHour"].iter().any(|k| changed.get(k).is_some()) {
        mark_nudged(app);
    }
}

/// Pick up changes that Claude (or anything else) dropped in the inbox folder.
fn drain_inbox(app: &AppHandle) {
    let inbox = with(app, |i| i.paths.inbox.clone());
    let items = core::pending_ops(&inbox);
    if items.is_empty() {
        return;
    }
    let now = core::now_ms();
    let (changed, added, prefs) = with(app, |i| {
        let (mut changed, mut added, mut prefs) = (false, vec![], vec![]);
        for (_, op) in &items {
            let Some(op) = op else { continue };
            match core::apply_op(&mut i.state, op, now) {
                Ok(t) => {
                    changed = true;
                    if op["op"] == "prefs" {
                        prefs.push(op["prefs"].clone());
                    }
                    if let Some(t) = t.filter(|t| op["op"] == "add" && t.snooze_until().is_none()) {
                        added.push(t.title().to_string());
                    }
                }
                Err(e) => eprintln!("inbox op skipped: {e}"),
            }
        }
        (changed, added, prefs)
    });
    if changed {
        persist(app);
    }
    for p in &prefs {
        apply_prefs(app, p);
    }
    // Only now that the changes are saved do the inbox files go.
    for (file, _) in &items {
        let _ = std::fs::remove_file(file);
    }
    if !changed {
        return;
    }
    broadcast(app);
    if !added.is_empty() && !with(app, |i| i.state.prefs.paused(now)) {
        show(app, false, None);
        let text = if added.len() == 1 { format!("Claude added: {}", added[0]) } else { format!("Claude added {} reminders", added.len()) };
        push(app, "nudge", json!({ "kind": "claude", "text": text }));
    }
}

/* ---------- scheduled pop-ups and snoozes ---------- */

/// Pop up without taking the keyboard from whatever the user is typing in: the window
/// comes to the front, and a click on it gives it the keyboard as usual.
fn pop_up(app: &AppHandle, kind: &str, text: String) {
    let mode = current_mode(app);
    let keep = is_showing(app) || ["centre", "full", "tall"].contains(&mode.as_str());
    show(app, false, if keep { None } else { Some("corner") });
    push(app, "nudge", json!({ "kind": kind, "sound": true, "text": text }));
}

fn tick(app: &AppHandle) {
    let now = core::now_ms();
    let (woke, late, cleared, paused) = with(app, |i| {
        let woke = core::wake_due(&mut i.state, now);
        let late = core::escalate_overdue(&mut i.state, now);
        (woke, late, core::clear_old_done(&mut i.state, now), i.state.prefs.paused(now))
    });
    let new_day = with(app, |i| std::mem::replace(&mut i.today, core::local(now).date()) != core::local(now).date());
    if !woke.is_empty() || !late.is_empty() || cleared > 0 || new_day {
        persist(app);
        broadcast(app);
    }
    // While pop-ups are paused, reminders still come back to the list, quietly.
    if !late.is_empty() && !paused {
        let text = if late.len() == 1 { format!("Overdue: {}", late[0].title()) } else { format!("{} reminders are overdue", late.len()) };
        pop_up(app, "due", text);
    } else if !woke.is_empty() && !paused {
        let text = if woke.len() == 1 { format!("Back from snooze: {}", woke[0].title()) } else { format!("{} reminders are back from snooze", woke.len()) };
        pop_up(app, "snooze", text);
    }
    let due = with(app, |i| {
        let d = core::due_nudge(&i.state.prefs, core::local(now), 10)?;
        let key = core::to_ms(d);
        (i.last_nudge != Some(key)).then(|| {
            i.last_nudge = Some(key);
            (d, i.state.open_count(now))
        })
    });
    if let Some((time, open)) = due {
        let rest = match open {
            0 => "Nothing left. Enjoy the break.".to_string(),
            1 => "1 reminder still open.".to_string(),
            n => format!("{n} reminders still open."),
        };
        pop_up(app, "hour", format!("It's {}. {rest}", time.format("%H:%M")));
    }
}

/// Treat any pop-up time that has just passed as already shown.
fn mark_nudged(app: &AppHandle) {
    with(app, |i| i.last_nudge = core::due_nudge(&i.state.prefs, core::local(core::now_ms()), 10).map(core::to_ms));
}

/* ---------- start with Windows ---------- */

/// Only an installed copy registers itself; a development build never does.
const INSTALLED: bool = cfg!(all(windows, not(debug_assertions)));

/// The per-user "run at sign-in" entry (HKCU\...\Run on Windows), named after the app.
fn login_item() -> Option<auto_launch::AutoLaunch> {
    auto_launch::AutoLaunchBuilder::new()
        .set_app_name(core::APP_DIR_NAME)
        .set_app_path(&exe().to_string_lossy())
        .set_args(&["--login"])
        .set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser)
        .build()
        .ok()
}

fn set_autostart(on: bool) {
    if let Some(item) = login_item().filter(|_| INSTALLED) {
        let _ = if on { item.enable() } else { item.disable() };
    }
}

fn autostart_on(app: &AppHandle) -> bool {
    if INSTALLED {
        login_item().is_some_and(|item| item.is_enabled().unwrap_or(false))
    } else {
        with(app, |i| i.state.prefs.autostart())
    }
}

/* ---------- connect Claude ---------- */

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("sticky-reminders"))
}

fn ask_connect_claude(app: &AppHandle) {
    show(app, true, None);
    push(app, "ask", json!({
        "text": "Let Claude add and manage your reminders? This adds \"sticky-reminders\" to Claude Desktop's settings (a backup is kept).",
        "label": "Connect", "action": "connect_claude"
    }));
}

fn copy_claude_code_command(app: &AppHandle) {
    let mut cmd = claude::claude_code_command(&exe());
    if claude::claude_code_is_stale(&core::home_dir(), &exe()) {
        // Already registered by an older version: replace that entry.
        cmd = format!("claude mcp remove {} --scope user\r\n{cmd}", claude::SERVER_NAME);
    }
    if !platform::copy_text(&cmd) {
        show(app, true, None);
        push(app, "nudge", json!({ "kind": "claude", "text": "Couldn't copy to the clipboard." }));
    }
}

/* ---------- updates (from GitHub Releases) ---------- */

/// Where to look, or `None` if this copy can't update itself (development and
/// non-Windows builds, unless a test points them at a server).
fn update_base() -> Option<String> {
    if INSTALLED {
        return Some(update::RELEASES.to_string());
    }
    std::env::var("STICKY_UPDATE_BASE").ok().filter(|v| !v.is_empty())
}

fn update_json(app: &AppHandle) -> Value {
    let current = app.package_info().version.to_string();
    with(app, |i| {
        let u = &i.update;
        json!({ "state": if u.state.is_empty() { "idle" } else { u.state }, "version": u.version, "percent": u.percent, "error": u.error,
                "manual": u.manual, "current": current, "supported": update_base().is_some(), "laterUntil": u.later_until })
    })
}

fn set_update(app: &AppHandle, f: impl FnOnce(&mut Update)) {
    with(app, |i| f(&mut i.update));
    push(app, "update", update_json(app));
    refresh_tray(app);
}

fn check_updates(app: &AppHandle, manual: bool) {
    let Some(base) = update_base() else {
        if manual {
            show(app, true, None);
            set_update(app, |u| (u.state, u.manual) = ("unsupported", true));
        }
        return;
    };
    if manual {
        show(app, true, None);
    }
    if with(app, |i| ["checking", "downloading", "ready"].contains(&i.update.state)) {
        return set_update(app, |u| u.manual = manual);
    }
    set_update(app, |u| (u.state, u.manual) = ("checking", manual));
    let app = app.clone();
    thread::spawn(move || {
        let current = app.package_info().version.to_string();
        match update::fetch_manifest(&base) {
            Ok(m) if update::is_newer(&m.version, &current) => set_update(&app, |u| {
                (u.state, u.version) = ("available", Some(m.version.clone()));
                u.manifest = Some(m);
            }),
            Ok(_) => set_update(&app, |u| u.state = "none"),
            Err(e) => set_update(&app, |u| (u.state, u.error) = ("error", Some(e))),
        }
    });
}

fn download_update(app: &AppHandle) {
    let (Some(base), Some(m)) = (update_base(), with(app, |i| i.update.manifest.clone().filter(|_| i.update.state == "available"))) else { return };
    set_update(app, |u| (u.state, u.percent) = ("downloading", 0));
    let app = app.clone();
    thread::spawn(move || {
        let progress = |p| set_update(&app, |u| u.percent = p);
        match update::download(&base, &m, &update::download_dir(), progress) {
            Ok(file) => set_update(&app, |u| (u.state, u.installer) = ("ready", Some(file))),
            Err(e) => set_update(&app, |u| (u.state, u.error, u.manual) = ("error", Some(e), true)),
        }
    });
}

/// Run the downloaded installer and get out of its way.
fn install_update(app: &AppHandle, relaunch: bool) {
    let Some(file) = with(app, |i| i.update.installer.clone().filter(|_| i.update.state == "ready")) else { return };
    if !cfg!(windows) {
        return; // nothing to run on other systems; tests stop at "ready"
    }
    match update::run_installer(&file, relaunch) {
        Ok(()) => quit(app, false),
        Err(e) => set_update(app, |u| (u.state, u.error, u.manual) = ("error", Some(format!("couldn't start the installer: {e}")), true)),
    }
}

fn quit(app: &AppHandle, install_pending: bool) {
    if install_pending && cfg!(windows) {
        // An update that was downloaded but not yet installed goes in as the app closes.
        if let Some(file) = with(app, |i| i.update.installer.clone().filter(|_| i.update.state == "ready")) {
            let _ = update::run_installer(&file, false);
        }
    }
    with(app, |i| i.quitting = true);
    persist(app);
    app.exit(0);
}

/* ---------- tray ---------- */

fn tray_icon(scale: f64) -> tauri::image::Image<'static> {
    // The same artwork at the sizes Windows asks for at 100%, 150%, 200% and 300% scaling.
    const ICONS: [(u32, &[u8]); 4] = [
        (16, include_bytes!("../icons/tray-16.rgba")),
        (24, include_bytes!("../icons/tray-24.rgba")),
        (32, include_bytes!("../icons/tray-32.rgba")),
        (48, include_bytes!("../icons/tray-48.rgba")),
    ];
    let want = (16.0 * scale).round() as u32;
    let (size, rgba) = ICONS.iter().find(|(s, _)| *s >= want).unwrap_or(&ICONS[3]);
    tauri::image::Image::new(rgba, *size, *size)
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let (mode, nudges, interval, daily, update_label, downloading) = with(app, |i| {
        let (p, u) = (&i.state.prefs, &i.update);
        let label = match u.state {
            "ready" => format!("Restart to install {}", u.version.as_deref().unwrap_or("")),
            "downloading" => format!("Downloading update… {}%", u.percent),
            "available" => format!("● Update available: install {}", u.version.as_deref().unwrap_or("")),
            _ => "Check for updates…".to_string(),
        };
        (p.mode().to_string(), p.nudges(), p.interval(), p.daily_time().to_string(), label, u.state == "downloading")
    });
    let paused = with(app, |i| i.state.prefs.paused_until().filter(|p| *p > core::now_ms()));
    let item = |id: &str, label: &str| MenuItem::with_id(app, id, label, true, None::<&str>);
    let check = |id: String, label: &str, on: bool| CheckMenuItem::with_id(app, id, label, true, on, None::<&str>);
    let sep = || PredefinedMenuItem::separator(app);

    let sizes = [("Corner", "corner"), ("Tall", "tall"), ("Centre", "centre"), ("Full screen", "full")];
    let window_menu = Submenu::with_id(app, "window", "Window", true)?;
    for (label, m) in sizes {
        window_menu.append(&check(format!("mode:{m}"), label, mode == m)?)?;
    }
    let popup = Submenu::with_id(app, "popup", "Pop up", true)?;
    popup.append(&check("nudges".into(), "On", nudges)?)?;
    popup.append(&sep()?)?;
    let daily_label = format!("Once a day at {daily}");
    let every = [(core::Interval::Minutes(30), "30", "Every 30 minutes"), (core::Interval::Minutes(60), "60", "Every hour"),
        (core::Interval::Minutes(120), "120", "Every 2 hours"), (core::Interval::Minutes(240), "240", "Every 4 hours"),
        (core::Interval::Daily, "daily", daily_label.as_str())];
    for (iv, id, label) in every {
        popup.append(&check(format!("every:{id}"), label, interval == iv)?)?;
    }
    popup.append(&sep()?)?;
    match paused {
        Some(until) => {
            let label = format!("Resume (paused until {})", core::local(until).format("%a %H:%M"));
            popup.append(&item("pause:off", &label)?)?;
        }
        None => {
            popup.append(&item("pause:1h", "Pause for 1 hour")?)?;
            popup.append(&item("pause:tomorrow", "Pause until tomorrow")?)?;
        }
    }
    let version = MenuItem::with_id(app, "version", format!("Version {}", app.package_info().version), false, None::<&str>)?;
    let update = MenuItem::with_id(app, "update", update_label, !downloading, None::<&str>)?;
    Menu::with_items(app, &[
        &item("show", "Show reminders")?,
        &item("new", "New reminder\tCtrl+Alt+R")?,
        &sep()?,
        &window_menu,
        &popup,
        &item("settings", "Settings…")?,
        &sep()?,
        &item("claude", "Connect to Claude Desktop…")?,
        &item("claude-code", "Copy Claude Code command")?,
        &item("folder", "Open data folder")?,
        &sep()?,
        &update,
        &version,
        &sep()?,
        &item("quit", "Quit")?,
    ])
}

fn refresh_tray(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY) else { return };
    let (open, paused, update) = with(app, |i| {
        let paused = i.state.prefs.paused_until().filter(|p| *p > core::now_ms());
        (i.state.open_count(core::now_ms()), paused, matches!(i.update.state, "available" | "ready"))
    });
    let mut tip = format!("Sticky Reminders · {open} to do");
    if let Some(p) = paused {
        tip += &format!(" · pop-ups paused until {}", core::local(p).format("%H:%M"));
    }
    if update {
        tip += " · update available";
    }
    let _ = tray.set_tooltip(Some(tip));
    let scale = work_area(app).map_or(1.0, |(_, s)| s);
    let _ = tray.set_icon(Some(platform::with_count(tray_icon(scale), open)));
    if let Ok(menu) = build_menu(app) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn on_menu(app: &AppHandle, id: &str) {
    let pref = |prefs: Value| {
        act(app, &json!({ "op": "prefs", "prefs": prefs }), false);
    };
    match id {
        "show" => show(app, true, None),
        "new" => {
            show(app, true, None);
            push(app, "focus-new", Value::Null);
        }
        "nudges" => pref(json!({ "nudges": !with(app, |i| i.state.prefs.nudges()) })),
        "settings" => {
            show(app, true, None);
            push(app, "open-settings", Value::Null);
        }
        "claude" => ask_connect_claude(app),
        "claude-code" => copy_claude_code_command(app),
        "folder" => platform::open_folder(&with(app, |i| i.paths.dir.clone())),
        "update" => {
            if with(app, |i| i.update.state == "ready") {
                install_update(app, true)
            } else {
                check_updates(app, true)
            }
        }
        "quit" => quit(app, true),
        _ => {
            if let Some(m) = id.strip_prefix("mode:") {
                show(app, true, None);
                set_mode(app, m, true);
            } else if let Some(until) = id.strip_prefix("pause:") {
                pause(app, if until == "off" { None } else { Some(until) });
            } else if let Some(iv) = id.strip_prefix("every:") {
                pref(json!({ "interval": iv.parse::<i64>().map_or(json!("daily"), Value::from), "nudges": true }));
            }
        }
    }
    // Windows flips a ticked item by itself when clicked; redraw from the real settings.
    refresh_tray(app);
}

fn create_tray(app: &AppHandle) {
    let scale = work_area(app).map_or(1.0, |(_, s)| s);
    let tray = TrayIconBuilder::with_id(TRAY)
        .icon(tray_icon(scale))
        .tooltip("Sticky Reminders")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| on_menu(app, e.id().as_ref()))
        .on_tray_icon_event(|tray, e| {
            // The pointer reaching the icon usually means a click is coming: get the window ready.
            if matches!(e, TrayIconEvent::Enter { .. } | TrayIconEvent::Move { .. }) {
                prewarm(tray.app_handle());
            }
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                let app = tray.app_handle();
                // Clicking the tray takes focus away first, so "was just in front" counts as in front.
                let in_front = window(app).is_some_and(|w| w.is_focused().unwrap_or(false))
                    || with(app, |i| i.last_blur.is_some_and(|t| t.elapsed() < Duration::from_millis(400)));
                if is_showing(app) && in_front {
                    hide(app)
                } else {
                    show(app, true, None)
                }
            }
        })
        .build(app);
    match tray {
        Ok(_) => refresh_tray(app),
        Err(e) => eprintln!("no tray icon: {e}"),
    }
}

/* ---------- what the page can ask for ---------- */

/// Everything the page needs for its first draw.
fn first_draw(app: &AppHandle) -> Value {
    let (state, next) = with(app, |i| (i.state.to_value(), core::next_nudge(&i.state.prefs, core::local(core::now_ms())).map(core::to_ms)));
    json!({ "state": state, "mode": current_mode(app), "update": update_json(app), "next": next })
}

#[tauri::command]
fn init(app: AppHandle) -> Value {
    trace::mark("page asked for its data");
    first_draw(&app)
}

/// The page says it has drawn itself. Normally `page_is_ready` has already run by now
/// (the page-loaded event gets there first); this is the belt to that pair of braces.
#[tauri::command]
fn ready(app: AppHandle, timing: Option<Value>) {
    trace::mark(&format!("page says it has drawn {}", timing.unwrap_or_default()));
    page_is_ready(&app);
}

#[tauri::command(rename = "act")]
fn act_command(app: AppHandle, op: Value) -> Value {
    act(&app, &op, true)
}

#[tauri::command(rename = "set_mode")]
fn set_mode_command(app: AppHandle, mode: String) {
    set_mode(&app, &mode, true)
}

#[tauri::command(rename = "hide")]
fn hide_command(app: AppHandle) {
    hide(&app)
}

#[tauri::command]
fn next_nudge(app: AppHandle) -> Option<i64> {
    with(&app, |i| core::next_nudge(&i.state.prefs, core::local(core::now_ms())).map(core::to_ms))
}

#[tauri::command]
fn autostart(app: AppHandle) -> bool {
    autostart_on(&app)
}

#[tauri::command]
fn update_check(app: AppHandle) {
    check_updates(&app, true)
}

#[tauri::command]
fn update_download(app: AppHandle) {
    download_update(&app)
}

#[tauri::command]
fn update_install(app: AppHandle) {
    install_update(&app, true)
}

/// The title area was pressed: let the system drag the window, and snap it when the user lets go.
#[tauri::command]
fn start_drag(app: AppHandle) {
    let Some(w) = window(&app) else { return };
    let before = platform::bounds(&w);
    with(&app, |i| i.ignore_moves_until = Instant::now());
    let _ = w.start_dragging();
    if platform::mouse_buttons_up().is_none() {
        return; // can't see the buttons here: `on_moved` notices when the window stops moving
    }
    thread::spawn(move || {
        let t0 = Instant::now();
        while platform::mouse_buttons_up() == Some(false) && t0.elapsed() < Duration::from_secs(300) {
            thread::sleep(Duration::from_millis(25));
        }
        // With "show window contents while dragging" off, Windows moves the window only now.
        thread::sleep(Duration::from_millis(150));
        if platform::bounds(&w) != before && !with(&app, |i| i.animating) {
            snap_after_drag(&app);
        }
    });
}

/// Double-click on the title: full screen and back.
#[tauri::command]
fn toggle_full(app: AppHandle) {
    let next = if current_mode(&app) == "full" { "corner" } else { "full" };
    set_mode(&app, next, true);
}

#[tauri::command]
fn open_releases() {
    platform::open_url(&format!("{}/latest", update::RELEASES));
}

fn pause(app: &AppHandle, until: Option<&str>) {
    act(app, &json!({ "op": "pause", "until": until }), false);
    mark_nudged(app);
}

#[tauri::command(rename = "pause")]
fn pause_command(app: AppHandle, until: Option<String>) {
    pause(&app, until.as_deref())
}

/// What a new reminder's text would turn into, for the hint under the box.
#[tauri::command]
fn parse_preview(app: AppHandle, text: String) -> Value {
    let p = with(&app, |i| crate::natural::parse(&text, &i.state.prefs, core::now_ms()));
    json!({ "title": p.title, "at": p.at, "due": p.due, "repeat": p.repeat, "day": p.day })
}

/// "Later" on the update banner: leave it until tomorrow.
#[tauri::command]
fn update_later(app: AppHandle) {
    let until = with(&app, |i| core::resolve_when(&json!("tomorrow"), &i.state.prefs, core::now_ms()).ok());
    set_update(&app, |u| u.later_until = until);
}

#[tauri::command]
fn connect_claude(app: AppHandle) {
    let (done, failed) = claude::connect(&claude::config_dirs(), &exe());
    let text = if !done.is_empty() {
        "Connected. Restart Claude Desktop, then try: \"remind me to call the bank at 3pm\".".to_string()
    } else {
        format!("Couldn't update Claude Desktop's settings. {}", failed.join("; "))
    };
    push(&app, "nudge", json!({ "kind": "claude", "text": text }));
}

/* ---------- start ---------- */

fn first_run(state: &mut State) {
    if !state.tasks.is_empty() || state.prefs.on("welcomed") {
        return;
    }
    state.prefs.0.insert("welcomed".into(), json!(true));
    let now = core::now_ms();
    for title in ["Drag notes by the ☰ handle to reprioritise", "Right-click a note to edit, mark urgent or delete", "Type a time after a reminder: “call the bank at 3pm”, “VAT by friday”, “every monday”"] {
        let _ = core::apply_op(state, &json!({ "op": "add", "task": { "title": title, "note": "Tip" } }), now);
    }
}

fn setup(app: &AppHandle, hidden: bool) {
    trace::mark("setup");
    let paths = core::paths(core::data_dir());
    let _ = std::fs::create_dir_all(&paths.inbox);
    migrate::keep_v1_copy(&paths.file);
    let mut state = core::load(&paths.file);
    first_run(&mut state);
    core::wake_due(&mut state, core::now_ms());
    core::clear_old_done(&mut state, core::now_ms());
    let autostart = state.prefs.autostart();
    let now = Instant::now();
    app.manage(Shared(Mutex::new(Inner {
        paths,
        state,
        undo: vec![],
        today: core::local(core::now_ms()).date(),
        last_nudge: None,
        update: Update::default(),
        quitting: false,
        creating: false,
        page_ready: false,
        show_when_ready: None,
        queued: vec![],
        hidden_since: None,
        last_blur: None,
        last_work_area: None,
        fit_height: None,
        anim: 0,
        animating: false,
        ignore_moves_until: now,
        moved_at: None,
        watching_move: false,
    })));
    persist(app);
    mark_nudged(app);
    if !hidden {
        with(app, |i| (i.creating, i.show_when_ready) = (true, Some(true)));
        create_window(app);
    }
    create_tray(app);
    trace::mark("tray created");
    let _ = app.global_shortcut().on_shortcut("ctrl+alt+r", |app, _, e| {
        if e.state == ShortcutState::Pressed {
            show(app, true, None);
            push(app, "focus-new", Value::Null);
        }
    });
    drain_inbox(app);

    // Everything that isn't needed to put the window on screen happens off to the side.
    let app = app.clone();
    thread::spawn(move || {
        if autostart {
            // Re-registered on every start so it always points at this copy of the exe.
            set_autostart(true);
        }
        if INSTALLED {
            // Keep an existing Claude Desktop connection working across the move from 1.x.
            claude::repair(&claude::config_dirs(), &exe());
            if claude::claude_code_is_stale(&core::home_dir(), &exe()) {
                push(&app, "nudge", json!({ "kind": "claude", "text": "Claude Code still points at the old version. Use the tray menu's “Copy Claude Code command” and run it once." }));
            }
            let _ = std::fs::remove_dir_all(update::download_dir());
        }
        // From here on the app mostly sleeps: it wakes when Claude drops a change in the
        // inbox, and every five seconds to see whether a pop-up or a snoozed reminder is due.
        const EVERY: Duration = Duration::from_secs(5);
        let inbox = platform::FolderWatch::new(&with(&app, |i| i.paths.inbox.clone()));
        let (started, mut last_check, mut last_tick) = (Instant::now(), None::<Instant>, Instant::now());
        loop {
            if inbox.wait(EVERY.saturating_sub(last_tick.elapsed())) {
                drain_inbox(&app);
            }
            if last_tick.elapsed() < EVERY {
                continue;
            }
            last_tick = Instant::now();
            drain_inbox(&app); // in case a change was missed
            tick(&app);
            follow_display(&app);
            unload_if_idle(&app);
            // A quiet check shortly after start, then every four hours.
            let due = last_check.map_or(started.elapsed() > Duration::from_secs(60), |t| t.elapsed() > Duration::from_secs(4 * 3600));
            if due {
                last_check = Some(Instant::now());
                check_updates(&app, false);
                if INSTALLED {
                    migrate::clean_up_version_1(&with(&app, |i| i.paths.dir.clone()));
                }
            }
        }
    });
}

pub fn run() {
    let hidden = std::env::args().any(|a| a == "--hidden");
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app, true, None)))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            init, ready, act_command, set_mode_command, hide_command, next_nudge, autostart, update_check, update_download,
            update_install, start_drag, toggle_full, open_releases, connect_claude, pause_command, parse_preview, update_later,
            fit_height
        ])
        .on_window_event(on_window_event)
        .setup(move |app| {
            setup(app.handle(), hidden);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("could not start Sticky Reminders");
    app.run(|app, event| {
        // Closing (or unloading) the window doesn't end the app; only Quit does.
        if let RunEvent::ExitRequested { api, code: None, .. } = event {
            if !with(app, |i| i.quitting) {
                api.prevent_exit();
            }
        }
    });
}
