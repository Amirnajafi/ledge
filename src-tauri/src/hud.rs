//! Level bar: a small see-through window at the right of the active screen that shows how far a trackpad
//! slide has taken the volume, brightness or blue light. It never takes clicks or keyboard focus.
//! macOS only, like the trackpad gestures that drive it.

use crate::trackpad::Slide;
use objc2::msg_send;
use objc2::runtime::AnyObject;
use serde::Serialize;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const LABEL: &str = "hud"; // also in capabilities/default.json
const W: f64 = 92.0;
const H: f64 = 300.0;
const MARGIN: f64 = 12.0;
/// How long the bar stays after the finger lifts, and after the last change if it never does.
const AFTER_LIFT: Duration = Duration::from_millis(900);
const AFTER_CHANGE: Duration = Duration::from_secs(4);
/// The page's fade-out (hud.html).
const FADE: Duration = Duration::from_millis(220);

// NSStatusWindowLevel: over the dock, the pen and full-screen apps
const LEVEL: isize = 25;
// canJoinAllSpaces | stationary | ignoresCycle | fullScreenAuxiliary
const BEHAVIOR: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);

#[derive(Serialize, Clone, Copy)]
struct Shown {
    kind: Slide,
    level: f64,
}

/// When to hide; None while hidden.
static HIDE_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// The display the bar was last placed on.
static SCREEN: AtomicU32 = AtomicU32::new(0);

/// Builds the window ahead of the first slide, so the bar is there at once. Main thread only.
pub fn prepare(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    if let Err(e) = window(app, LABEL, "hud.html", "Ledge Level", W, H) {
        crate::diag::log(&format!("level bar: {e}"));
    }
}

/// A see-through window over everything that takes neither clicks nor the keyboard; hidden at first, see
/// `order`. Main thread only.
pub fn window(app: &AppHandle, label: &str, page: &str, title: &str, width: f64, height: f64) -> Result<(), String> {
    let w = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
        .title(title)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .inner_size(width, height)
        .build()
        .map_err(|e| e.to_string())?;
    let ns = w.set_ignore_cursor_events(true).and_then(|_| w.ns_window()).map_err(|e| e.to_string())? as *mut AnyObject;
    unsafe {
        let _: () = msg_send![ns, setLevel: LEVEL];
        let _: () = msg_send![ns, setCollectionBehavior: BEHAVIOR];
    }
    Ok(())
}

/// Shows `level` (0…1) on the screen under the pointer. Any thread.
pub fn show(app: &AppHandle, kind: Slide, level: f64) {
    let mut hide_at = HIDE_AT.lock().unwrap();
    let opening = hide_at.replace(Instant::now() + AFTER_CHANGE).is_none();
    drop(hide_at);
    let main = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(w) = main.get_webview_window(LABEL) else { return };
        let screen = crate::display::active();
        if SCREEN.swap(screen, Ordering::SeqCst) != screen || opening {
            let (x, y) = spot(crate::display::bounds(screen), dock_rect(&main));
            let _ = w.set_position(LogicalPosition::new(x, y));
            order(&w, true);
        }
        let _ = main.emit_to(LABEL, "hud-level", Shown { kind, level });
    });
    if opening {
        let app = app.clone();
        std::thread::spawn(move || hide_when_due(&app));
    }
}

/// The finger lifted: leave the bar up for a moment, then hide it.
pub fn release() {
    if let Some(at) = HIDE_AT.lock().unwrap().as_mut() {
        *at = Instant::now() + AFTER_LIFT;
    }
}

fn hide_when_due(app: &AppHandle) {
    loop {
        std::thread::sleep(Duration::from_millis(60));
        let mut hide_at = HIDE_AT.lock().unwrap();
        let Some(at) = *hide_at else { return };
        if Instant::now() < at {
            continue;
        }
        // Not marked hidden until it is: a slide starting mid-fade just brings the bar back.
        if Instant::now() < at + FADE {
            drop(hide_at);
            let _ = app.emit_to(LABEL, "hud-hide", ());
            std::thread::sleep(FADE);
            continue;
        }
        *hide_at = None;
        // queued while locked, so a slide that opens the bar next is ordered in after this
        let main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = main.get_webview_window(LABEL) {
                order(&w, false);
            }
        });
        return;
    }
}

/// Tauri's own `show` would make the window key and take the keyboard from the app in front.
pub fn order(w: &WebviewWindow, front: bool) {
    let Ok(ns) = w.ns_window() else { return };
    let ns = ns as *mut AnyObject;
    unsafe {
        if front {
            let _: () = msg_send![ns, orderFrontRegardless];
        } else {
            let _: () = msg_send![ns, orderOut: std::ptr::null::<AnyObject>()];
        }
    }
}

type Rect = (f64, f64, f64, f64); // x, y, width, height in points, top-left origin

fn dock_rect(app: &AppHandle) -> Option<Rect> {
    let w = app.get_webview_window("main")?;
    let scale = w.scale_factor().ok()?;
    let p = w.outer_position().ok()?.to_logical::<f64>(scale);
    let s = w.outer_size().ok()?.to_logical::<f64>(scale);
    Some((p.x, p.y, s.width, s.height))
}

/// Middle of the screen's right side, or just left of the dock when the dock is there.
fn spot((sx, sy, sw, sh): Rect, dock: Option<Rect>) -> (f64, f64) {
    let (x, y) = (sx + sw - W - MARGIN, sy + (sh - H) / 2.0);
    match dock {
        Some((dx, dy, dw, dh)) if dx < x + W && dx + dw > x && dy < y + H && dy + dh > y => ((dx - W - MARGIN).max(sx), y),
        _ => (x, y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sits_at_the_right_of_its_screen_and_beside_a_dock_there() {
        let second = (2560.0, 0.0, 1920.0, 1080.0);
        let free = (2560.0 + 1920.0 - W - MARGIN, 390.0);
        assert_eq!(spot(second, None), free);
        assert_eq!(spot(second, Some((0.0, 500.0, 22.0, 72.0))), free); // dock on another screen
        assert_eq!(spot(second, Some((4420.0, 300.0, 60.0, 480.0))), (4420.0 - W - MARGIN, 390.0));
    }
}
