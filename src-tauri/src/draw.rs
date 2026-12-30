//! Pen: a transparent full-screen window on every monitor to draw on, under the dock and over everything else.
//! One window each, because macOS doesn't let a window span displays that have separate Spaces.
//! Switching it off closes the windows, which wipes the drawing.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, Monitor, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// Window labels are `draw-0`, `draw-1`, … (capabilities/default.json allows `draw-*`).
const LABEL: &str = "draw-";

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct DrawStyle {
    pub color: String,
    pub width: f64,
    pub highlighter: bool,
}

static STYLE: Mutex<Option<DrawStyle>> = Mutex::new(None);

fn valid(s: &DrawStyle) -> bool {
    let hex = s.color.strip_prefix('#').unwrap_or("");
    hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) && (1.0..=48.0).contains(&s.width)
}

/// The overlay page asks for the style it should start with.
#[tauri::command]
pub fn draw_style() -> Option<DrawStyle> {
    STYLE.lock().unwrap().clone()
}

/// Turns the pen on/off; a new style while on applies live. Returns whether the pen is on.
/// Async on purpose: Tauri runs sync commands on the main thread, where building a window deadlocks on Windows.
#[tauri::command]
pub async fn draw_set(app: AppHandle, on: bool, style: DrawStyle) -> Result<bool, String> {
    if !valid(&style) {
        return Err("bad pen style".into());
    }
    *STYLE.lock().unwrap() = Some(style.clone());
    let open = overlays(&app);
    crate::diag::log(&format!("pen on={on} open={}", open.len()));
    if !on {
        close(&app, &open)?;
    } else if open.is_empty() {
        if let Err(e) = open_all(&app) {
            let _ = close(&app, &overlays(&app)); // all screens or none: a half-open pen has no off switch
            return Err(e);
        }
    } else {
        app.emit("draw-style", style).map_err(|e| e.to_string())?;
    }
    Ok(on)
}

fn overlays(app: &AppHandle) -> Vec<WebviewWindow> {
    app.webview_windows().into_iter().filter(|(label, _)| label.starts_with(LABEL)).map(|(_, w)| w).collect()
}

fn close(app: &AppHandle, inks: &[WebviewWindow]) -> Result<(), String> {
    if let Some(main) = app.get_webview_window("main") {
        imp::unstack(inks, &main); // the dock must not go down with the ink window it is tied to
    }
    inks.iter().try_for_each(|w| w.close()).map_err(|e| e.to_string())
}

/// Covers every screen, whichever one the dock is on.
fn open_all(app: &AppHandle) -> Result<(), String> {
    let main = app.get_webview_window("main").ok_or("main window missing")?;
    let monitors = main.available_monitors().map_err(|e| e.to_string())?;
    if monitors.is_empty() {
        return Err("no screen".into());
    }
    let inks = monitors.iter().enumerate().map(|(i, m)| build(app, i, m)).collect::<Result<Vec<_>, _>>()?;
    imp::stack_below_dock(&inks, &main);
    Ok(())
}

/// Tells a page where its monitor sits in the desktop, so a stroke can run on from one screen to the
/// next: desktop = origin + page × unit. macOS lays monitors out in points, Windows in pixels.
fn origin_script(x: f64, y: f64, monitor: &Monitor) -> String {
    let (x, y, unit) = if cfg!(target_os = "macos") {
        (x, y, 1.0)
    } else {
        (monitor.position().x as f64, monitor.position().y as f64, monitor.scale_factor())
    };
    format!("window.__ledgeOrigin = {{ x: {x}, y: {y}, unit: {unit} }};")
}

fn build(app: &AppHandle, index: usize, monitor: &Monitor) -> Result<WebviewWindow, String> {
    let scale = monitor.scale_factor();
    let pos = monitor.position().to_logical::<f64>(scale);
    let size = monitor.size().to_logical::<f64>(scale);
    let w = WebviewWindowBuilder::new(app, format!("{LABEL}{index}"), WebviewUrl::App("draw.html".into()))
        .initialization_script(origin_script(pos.x, pos.y, monitor))
        .title("Ledge Draw")
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .accept_first_mouse(true)
        .focused(false)
        .visible(false) // shown by `stack_below_dock` once its stacking is set, so it never lands above the dock
        .position(pos.x, pos.y)
        .inner_size(size.width, size.height)
        .build()
        .map_err(|e| e.to_string())?;
    // Off macOS the builder converts with the main screen's scale, which misplaces the window on a
    // monitor with another one. Move first: arriving on a monitor rescales the window.
    #[cfg(not(target_os = "macos"))]
    {
        w.set_position(*monitor.position()).map_err(|e| e.to_string())?;
        w.set_size(*monitor.size()).map_err(|e| e.to_string())?;
    }
    Ok(w)
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    // The dock is always-on-top (NSFloatingWindowLevel = 3); one below keeps it clickable
    // while the ink still covers every normal app window.
    const BELOW_DOCK: isize = 2;
    // canJoinAllSpaces | fullScreenAuxiliary: also over full-screen apps (slides, browsers)
    const ALL_SPACES: usize = (1 << 0) | (1 << 8);

    pub fn stack_below_dock(inks: &[tauri::WebviewWindow], _dock: &tauri::WebviewWindow) {
        inks.iter().for_each(below_dock);
    }

    fn below_dock(w: &tauri::WebviewWindow) {
        let Ok(ns) = w.ns_window() else { return };
        let ns = ns as usize;
        let shown = w.clone();
        // draw_set is async (off the main thread); AppKit traps on window changes from any other thread
        let _ = w.run_on_main_thread(move || {
            let ns = ns as *mut AnyObject;
            unsafe {
                let _: () = msg_send![ns, setLevel: BELOW_DOCK];
                let _: () = msg_send![ns, setCollectionBehavior: ALL_SPACES];
            }
            let _ = shown.show();
        });
    }

    pub fn unstack(_inks: &[tauri::WebviewWindow], _dock: &tauri::WebviewWindow) {}
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWLP_HWNDPARENT, GWL_EXSTYLE, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, WS_EX_NOACTIVATE,
    };

    fn hwnd(w: &tauri::WebviewWindow) -> Option<HWND> {
        w.hwnd().ok().map(|h| HWND(h.0))
    }

    // Windows lifts a topmost window to the front whenever it is activated or WebView2 finishes with it,
    // so the ink layer kept burying the dock (and its off switch). An owned window always stays above
    // its owner, so while the pen is on the ink owns the dock; the ink also never takes activation.
    // A window has one owner, and the dock can be moved to any screen: each ink owns the next and the
    // last one owns the dock, which keeps the dock above them all.
    pub fn stack_below_dock(inks: &[tauri::WebviewWindow], dock: &tauri::WebviewWindow) {
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let mut owner: Option<HWND> = None;
        for w in inks {
            let _ = w.set_always_on_top(true);
            let Some(ink) = hwnd(w) else { continue };
            unsafe {
                let ex = GetWindowLongPtrW(ink, GWL_EXSTYLE);
                SetWindowLongPtrW(ink, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as isize);
                if let Some(owner) = owner {
                    SetWindowLongPtrW(ink, GWLP_HWNDPARENT, owner.0 as isize);
                }
                let _ = SetWindowPos(ink, Some(HWND_TOPMOST), 0, 0, 0, 0, keep | SWP_SHOWWINDOW);
            }
            owner = Some(ink);
        }
        let (Some(owner), Some(dock)) = (owner, hwnd(dock)) else { return };
        unsafe {
            SetWindowLongPtrW(dock, GWLP_HWNDPARENT, owner.0 as isize);
            let _ = SetWindowPos(dock, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
        }
    }

    /// Windows destroys owned windows along with their owner, so untie everything before closing.
    pub fn unstack(inks: &[tauri::WebviewWindow], dock: &tauri::WebviewWindow) {
        for w in std::iter::once(dock).chain(inks) {
            if let Some(h) = hwnd(w) {
                unsafe { SetWindowLongPtrW(h, GWLP_HWNDPARENT, 0) };
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    pub fn stack_below_dock(inks: &[tauri::WebviewWindow], _dock: &tauri::WebviewWindow) {
        for w in inks {
            let _ = w.set_always_on_top(true);
            let _ = w.show();
        }
    }

    pub fn unstack(_inks: &[tauri::WebviewWindow], _dock: &tauri::WebviewWindow) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_is_checked_before_use() {
        let ok = DrawStyle { color: "#ff3b30".into(), width: 4.0, highlighter: false };
        assert!(valid(&ok));
        assert!(!valid(&DrawStyle { color: "red".into(), ..ok.clone() }));
        assert!(!valid(&DrawStyle { color: "#ff3b3".into(), ..ok.clone() }));
        assert!(!valid(&DrawStyle { width: 0.0, ..ok.clone() }));
        assert!(!valid(&DrawStyle { width: 500.0, ..ok }));
    }
}
