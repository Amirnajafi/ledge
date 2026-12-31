//! Monitors off: every screen of this computer goes dark while the computer itself stays awake, and any
//! key or mouse movement brings them back. "All my computers" passes the same request on over Tailscale.

use crate::sync::Sync;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use tauri::State;

/// The hand is still on the mouse right after the click: wait for this much quiet, or it would wake them again.
const QUIET: Duration = Duration::from_millis(1500);
/// ... but not forever.
const PATIENCE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(500);

static OFF: AtomicBool = AtomicBool::new(false);

/// Off, or about to be. Ledge must not restart now: that would drop the hold that keeps the computer awake.
pub fn off() -> bool {
    OFF.load(Ordering::SeqCst)
}

/// Turns this computer's monitors off in the background.
pub fn turn_off() {
    if OFF.swap(true, Ordering::SeqCst) {
        return;
    }
    thread::spawn(|| {
        let awake = imp::stay_awake();
        let asked = Instant::now();
        while imp::idle() < QUIET && asked.elapsed() < PATIENCE {
            thread::sleep(Duration::from_millis(100));
        }
        match imp::screens_off() {
            Ok(()) => {
                crate::diag::log("monitors: off");
                let since = Instant::now();
                loop {
                    thread::sleep(POLL);
                    if used_since(imp::idle(), since.elapsed()) {
                        break;
                    }
                }
                crate::diag::log(&format!("monitors: in use again after {} s", since.elapsed().as_secs()));
            }
            Err(e) => crate::diag::log(&format!("monitors: {e}")),
        }
        drop(awake);
        OFF.store(false, Ordering::SeqCst);
    });
}

/// Whether the last key press or mouse movement came after the monitors went off.
fn used_since(idle: Duration, off_for: Duration) -> bool {
    idle < off_for
}

/// Returns the names of the other computers that took the request.
#[tauri::command(async)] // off the main thread: a computer that's gone takes seconds to give up on
pub fn monitors_off(sync: State<'_, Arc<Sync>>, everywhere: bool) -> Vec<String> {
    let took = if everywhere { sync.monitors_off_elsewhere() } else { vec![] };
    turn_off();
    took
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2_foundation::NSString;
    use std::ffi::c_void;
    use std::process::Command;
    use std::time::Duration;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
    }
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: *const c_void, level: u32, name: *const c_void, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    const HID_STATE: i32 = 1;
    const ANY_INPUT: u32 = !0;
    const LEVEL_ON: u32 = 255;

    pub fn idle() -> Duration {
        Duration::try_from_secs_f64(unsafe { CGEventSourceSecondsSinceLastEventType(HID_STATE, ANY_INPUT) }).unwrap_or_default()
    }

    /// Needs no admin rights.
    pub fn screens_off() -> Result<(), String> {
        let out = Command::new("/usr/bin/pmset").arg("displaysleepnow").output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    }

    pub struct Awake(Vec<u32>);

    /// No idle sleep; on mains power, no sleep at all. macOS drops both if Ledge quits.
    pub fn stay_awake() -> Awake {
        let name = NSString::from_str("Ledge: monitors off, computer on");
        let hold = |kind: &str| {
            let kind = NSString::from_str(kind);
            let mut id = 0;
            // NSString is toll-free bridged to CFString
            let r = unsafe { IOPMAssertionCreateWithName((&raw const *kind).cast(), LEVEL_ON, (&raw const *name).cast(), &mut id) };
            (r == 0).then_some(id)
        };
        Awake(["PreventUserIdleSystemSleep", "PreventSystemSleep"].into_iter().filter_map(hold).collect())
    }

    impl Drop for Awake {
        fn drop(&mut self) {
            for id in &self.0 {
                unsafe { IOPMAssertionRelease(*id) };
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::time::Duration;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SendMessageW, SC_MONITORPOWER, WINDOW_EX_STYLE, WM_SYSCOMMAND, WS_POPUP,
    };
    use windows::core::w;

    pub fn idle() -> Duration {
        let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        unsafe {
            if !GetLastInputInfo(&mut last).as_bool() {
                return Duration::ZERO;
            }
            Duration::from_millis(GetTickCount().wrapping_sub(last.dwTime) as u64)
        }
    }

    /// The request goes to a hidden window of our own: broadcasting it can hang on any stuck program.
    pub fn screens_off() -> Result<(), String> {
        const POWER_OFF: isize = 2;
        unsafe {
            let win = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("Ledge monitors"), WS_POPUP, 0, 0, 0, 0, None, None, None, None)
                .map_err(|e| e.to_string())?;
            SendMessageW(win, WM_SYSCOMMAND, Some(WPARAM(SC_MONITORPOWER as usize)), Some(LPARAM(POWER_OFF)));
            let _ = DestroyWindow(win);
        }
        Ok(())
    }

    /// Belongs to the thread that asked, which is also the one that drops it.
    pub struct Awake;

    pub fn stay_awake() -> Awake {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        Awake
    }

    impl Drop for Awake {
        fn drop(&mut self) {
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use std::time::Duration;
    pub fn idle() -> Duration {
        Duration::MAX
    }
    pub fn screens_off() -> Result<(), String> {
        Err("not implemented on this OS yet".into())
    }
    pub fn stay_awake() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_input_after_the_monitors_went_off_counts() {
        let s = Duration::from_secs;
        assert!(!used_since(s(5), s(3))); // last touched before
        assert!(used_since(s(1), s(3)));
    }
}
