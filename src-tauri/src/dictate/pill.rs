//! The floating line that shows what is being said, at the bottom of the active window. It never takes
//! clicks or the keyboard: the cursor has to stay where the text will go.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

const LABEL: &str = "dictate"; // also in capabilities/default.json
const W: f64 = 560.0;
const H: f64 = 76.0;
const MARGIN: f64 = 28.0;
/// The page's fade-out (dictate.html).
const FADE: std::time::Duration = std::time::Duration::from_millis(180);

#[derive(Serialize, Clone)]
#[serde(rename_all = "lowercase", tag = "state", content = "text")]
pub enum Show {
    Listening,
    Text(String),
    /// The key is up; the last words are being read.
    Working,
    Done,
    Note(String),
    Problem(String),
    Hidden,
}

pub fn tell(app: &AppHandle, show: Show) {
    let _ = app.emit_to(LABEL, "dictate", show);
}

pub fn level(app: &AppHandle, level: f32) {
    let _ = app.emit_to(LABEL, "dictate-level", level);
}

/// Builds the window ahead of time, so it is there as soon as the key goes down.
pub fn prepare(app: &AppHandle) -> Result<(), String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(()); // the UI can ask twice at once while it starts
    let _one = ONE.lock().unwrap();
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    imp::build(app)
}

pub fn open(app: &AppHandle) {
    tell(app, Show::Listening);
    imp::show(app);
}

pub fn close(app: &AppHandle) {
    tell(app, Show::Hidden);
    std::thread::sleep(FADE);
    imp::hide(app);
}

type Rect = (f64, f64, f64, f64); // x, y, width, height from the top left

/// Bottom middle of the active window, always fully on its screen.
fn spot((sx, sy, sw, sh): Rect, window: Option<Rect>, (w, h, margin): (f64, f64, f64)) -> (f64, f64) {
    let (wx, wy, ww, wh) = window.unwrap_or((sx, sy, sw, sh));
    let x = (wx + (ww - w) / 2.0).min(sx + sw - w).max(sx);
    let y = (wy + wh - h - margin).min(sy + sh - h - margin).max(sy);
    (x, y)
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use crate::{display, hud};
    use tauri::LogicalPosition;

    pub fn build(app: &AppHandle) -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let main = app.clone();
        app.run_on_main_thread(move || drop(tx.send(hud::window(&main, LABEL, "dictate.html", "Ledge Dictation", W, H)))).map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    }

    pub fn show(app: &AppHandle) {
        let window = super::super::place::active_window();
        let middle = window.map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0));
        let screen = middle.and_then(|(x, y)| display::at(x, y)).unwrap_or_else(display::active);
        let (x, y) = spot(display::bounds(screen), window, (W, H, MARGIN));
        let main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = main.get_webview_window(LABEL) {
                let _ = w.set_position(LogicalPosition::new(x, y));
                hud::order(&w, true);
            }
        });
    }

    pub fn hide(app: &AppHandle) {
        let main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = main.get_webview_window(LABEL) {
                hud::order(&w, false);
            }
        });
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use tauri::{WebviewUrl, WebviewWindowBuilder};
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    };

    pub fn build(app: &AppHandle) -> Result<(), String> {
        WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("dictate.html".into()))
            .title("Ledge Dictation")
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .resizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .focused(false)
            .focusable(false)
            .visible(false)
            .inner_size(W, H)
            .build()
            .and_then(|w| w.set_ignore_cursor_events(true))
            .map_err(|e| e.to_string())
    }

    fn rect(r: RECT) -> Rect {
        (r.left as f64, r.top as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64)
    }

    /// Tauri's own `show` could make the window active and take the keyboard.
    pub fn show(app: &AppHandle) {
        let Some(own) = app.get_webview_window(LABEL).and_then(|w| w.hwnd().ok()) else { return };
        let scale_at = |x: f64, y: f64| app.monitor_from_point(x, y).ok().flatten().map_or(1.0, |m| m.scale_factor());
        unsafe {
            let front = GetForegroundWindow();
            let mut window = RECT::default();
            let found = !front.is_invalid() && GetWindowRect(front, &mut window).is_ok();
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST), &mut info);
            let screen = rect(info.rcWork);
            let k = scale_at(screen.0 + 1.0, screen.1 + 1.0);
            let (x, y) = spot(screen, found.then(|| rect(window)), (W * k, H * k, MARGIN * k));
            let _ = SetWindowPos(HWND(own.0), Some(HWND_TOPMOST), x as i32, y as i32, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    pub fn hide(app: &AppHandle) {
        if let Some(own) = app.get_webview_window(LABEL).and_then(|w| w.hwnd().ok()) {
            let _ = unsafe { ShowWindow(HWND(own.0), SW_HIDE) };
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use super::*;
    pub fn build(_app: &AppHandle) -> Result<(), String> {
        Err("Dictation works on macOS and Windows only".into())
    }
    pub fn show(_app: &AppHandle) {}
    pub fn hide(_app: &AppHandle) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sits_at_the_bottom_of_the_active_window_but_never_off_screen() {
        let size = (560.0, 76.0, 28.0);
        let screen = (1000.0, 0.0, 1600.0, 900.0);
        assert_eq!(spot(screen, None, size), (1520.0, 796.0));
        assert_eq!(spot(screen, Some((1200.0, 100.0, 1000.0, 500.0)), size), (1420.0, 496.0));
        assert_eq!(spot(screen, Some((2500.0, 700.0, 400.0, 600.0)), size), (2040.0, 796.0)); // hangs over the corner
        assert_eq!(spot(screen, Some((900.0, 10.0, 300.0, 60.0)), size), (1000.0, 0.0)); // tiny, at the top left
    }

    #[test]
    fn the_page_gets_a_state_and_its_text() {
        let json = |s: Show| serde_json::to_string(&s).unwrap();
        assert_eq!(json(Show::Text("hi".into())), r#"{"state":"text","text":"hi"}"#);
        assert_eq!(json(Show::Working), r#"{"state":"working"}"#);
    }
}
