//! Where the window goes: four sizes on the primary display, and which of them
//! a dragged window snaps to. Pure arithmetic in physical pixels.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const MODES: [&str; 4] = ["corner", "tall", "centre", "full"];

pub fn valid_mode(mode: &str) -> &'static str {
    MODES.iter().find(|m| **m == mode).copied().unwrap_or("corner")
}

/// `wa` is the primary display's work area; `scale` its scale factor (1.0 = 96 dpi).
pub fn bounds_for(mode: &str, wa: Rect, scale: f64) -> Rect {
    let px = |v: f64| (v * scale).round() as i32;
    let pct = |v: i32, f: f64| (v as f64 * f).round() as i32;
    let m = px(12.0);
    let w = (wa.w - 2 * m).min(px(380.0).max(pct(wa.w, 0.316)));
    let h = (wa.h - 2 * m).min(px(300.0).max(pct(wa.h, 0.316)));
    match mode {
        "tall" => Rect { x: wa.x + wa.w - w - m, y: wa.y + m, w, h: wa.h - 2 * m },
        "centre" => {
            let cw = (wa.w - px(48.0)).min(px(560.0).max(pct(wa.w, 0.46)));
            let ch = (wa.h - px(48.0)).min(pct(wa.h, 0.78));
            let half = |v: i32| (v as f64 / 2.0).round() as i32;
            Rect { x: wa.x + half(wa.w - cw), y: wa.y + half(wa.h - ch), w: cw, h: ch }
        }
        "full" => wa,
        _ => Rect { x: wa.x + wa.w - w - m, y: wa.y + wa.h - h - m, w, h },
    }
}

/// The corner window grown or shrunk to `want` (the height its content asks for, in CSS
/// pixels), anchored to the bottom-right: never shorter than 220, never taller than half the
/// work area. Width and the right/bottom edges stay where `corner` puts them.
pub fn corner_fit(corner: Rect, wa: Rect, scale: f64, want: f64) -> Rect {
    let min = (220.0 * scale).round() as i32;
    let max = (wa.h / 2).max(min);
    let h = ((want * scale).round() as i32).clamp(min, max);
    Rect { y: corner.y + corner.h - h, h, ..corner }
}

/// After the user drags the window, the preset nearest to where they left it.
pub fn snap_mode(b: Rect, wa: Rect, scale: f64, current: &str) -> &'static str {
    let px = |v: f64| (v * scale).round() as i32;
    let mid = b.x + b.w / 2;
    let on_primary = mid >= wa.x && mid <= wa.x + wa.w && b.y >= wa.y - px(40.0) && b.y <= wa.y + wa.h;
    if !on_primary {
        return valid_mode(current); // dragged to another screen: send it home
    }
    if b.y <= wa.y + px(2.0) {
        "full"
    } else if (mid - wa.x) as f64 / wa.w as f64 > 0.62 {
        if current == "tall" { "tall" } else { "corner" }
    } else {
        "centre"
    }
}

pub fn lerp(a: Rect, b: Rect, t: f64) -> Rect {
    let e = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3); // ease out
    let r = |a: i32, b: i32| (a as f64 + (b - a) as f64 * e).round() as i32;
    Rect { x: r(a.x, b.x), y: r(a.y, b.y), w: r(a.w, b.w), h: r(a.h, b.h) }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WA: Rect = Rect { x: 0, y: 0, w: 1920, h: 1040 };

    #[test]
    fn sizes_match_version_1() {
        // The numbers the Electron version produced on a 1920x1080 display with a 40px taskbar.
        assert_eq!(bounds_for("corner", WA, 1.0), Rect { x: 1301, y: 699, w: 607, h: 329 });
        assert_eq!(bounds_for("tall", WA, 1.0), Rect { x: 1301, y: 12, w: 607, h: 1016 });
        assert_eq!(bounds_for("centre", WA, 1.0), Rect { x: 519, y: 115, w: 883, h: 811 });
        assert_eq!(bounds_for("full", WA, 1.0), WA);
        assert_eq!(bounds_for("nonsense", WA, 1.0), bounds_for("corner", WA, 1.0));
        // Small screens: minimum sizes, never larger than the screen.
        let small = Rect { x: 0, y: 0, w: 1024, h: 728 };
        assert_eq!(bounds_for("corner", small, 1.0), Rect { x: 632, y: 416, w: 380, h: 300 });
        let tiny = Rect { x: 0, y: 0, w: 360, h: 300 };
        assert_eq!(bounds_for("corner", tiny, 1.0), Rect { x: 12, y: 12, w: 336, h: 276 });
        // 150% scaling: margins and minimums scale, so it looks the same size.
        let hi = Rect { x: 0, y: 0, w: 2880, h: 1560 };
        assert_eq!(bounds_for("corner", hi, 1.5), Rect { x: 1952, y: 1049, w: 910, h: 493 });
    }

    #[test]
    fn snapping() {
        let at = |x, y| Rect { x, y, w: 600, h: 330 };
        assert_eq!(snap_mode(at(1300, 600), WA, 1.0, "corner"), "corner");
        assert_eq!(snap_mode(at(1300, 600), WA, 1.0, "tall"), "tall");
        assert_eq!(snap_mode(at(400, 300), WA, 1.0, "corner"), "centre");
        assert_eq!(snap_mode(at(400, 0), WA, 1.0, "corner"), "full");
        assert_eq!(snap_mode(at(2500, 300), WA, 1.0, "centre"), "centre"); // other screen: back home
        assert_eq!(snap_mode(at(-900, 300), WA, 1.0, "tall"), "tall");
    }

    #[test]
    fn corner_grows_with_content() {
        let c = bounds_for("corner", WA, 1.0);
        let fit = |want| corner_fit(c, WA, 1.0, want);
        assert_eq!(fit(150.0), Rect { y: c.y + c.h - 220, h: 220, ..c }); // compact floor
        assert_eq!(fit(400.0), Rect { y: c.y + c.h - 400, h: 400, ..c });
        assert_eq!(fit(5000.0).h, WA.h / 2); // half the screen at most
        assert_eq!(fit(5000.0).y + fit(5000.0).h, c.y + c.h); // bottom edge fixed
        let hi = corner_fit(bounds_for("corner", WA, 1.5), WA, 1.5, 300.0);
        assert_eq!(hi.h, 450);
    }

    #[test]
    fn animation_ends_exactly_on_target() {
        let (a, b) = (bounds_for("corner", WA, 1.0), bounds_for("full", WA, 1.0));
        assert_eq!(lerp(a, b, 0.0), a);
        assert_eq!(lerp(a, b, 1.0), b);
        assert_eq!(lerp(a, b, 7.0), b);
        let mid = lerp(a, b, 0.5);
        assert!(mid.w > a.w && mid.w < b.w && mid.x < a.x);
    }
}
