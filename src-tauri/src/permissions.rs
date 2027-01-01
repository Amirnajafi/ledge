//! What Ledge needs from the OS, whether it has it, and a shortcut to the right System Settings pane.

use serde::Serialize;
use tauri::AppHandle;

#[derive(Serialize, Clone, Debug)]
pub struct Permission {
    pub id: &'static str,
    pub name: &'static str,
    pub why: &'static str,
    /// "granted" | "denied" | "not-asked" | "unknown"
    pub status: &'static str,
}

/// Whether the microphone may be used; shows macOS's prompt the first time. Blocks: not for the main thread.
pub fn ask_microphone() -> bool {
    imp::ask_microphone()
}

#[tauri::command]
pub fn permissions(app: AppHandle) -> Vec<Permission> {
    static LOGGED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let list = imp::list(&app);
    // polled while Settings is open: log changes only, so a report shows what macOS really answered
    let line = list.iter().map(|p| format!("{}={}", p.id, p.status)).collect::<Vec<_>>().join(" ");
    let mut logged = LOGGED.lock().unwrap();
    if *logged != line {
        crate::diag::log(&format!("permissions: {line}"));
        *logged = line;
    }
    list
}

/// Gets `id` granted: macOS's own prompt where there is one, otherwise its settings pane (fixed table —
/// never an arbitrary URL) with Ledge registered in the list. A refusal is cleared first, see `forget`.
/// A camera that was never asked gets macOS's own prompt (the web view can't trigger it: it just fails
/// with "Invalid constraint"); answers arrive as a "permissions" event.
#[tauri::command(async)] // prompts wait for the answer: not on the main thread
pub fn permission_open(app: AppHandle, id: String) -> Result<(), String> {
    let url = imp::pane(&id).ok_or("unknown permission")?;
    crate::diag::log(&format!("permissions: asked to allow {id}"));
    if imp::prompt(&app, &id) {
        return Ok(());
    }
    imp::register(&app, &id);
    open_url(url)
}

/// Whether Ledge may send key presses. If not, asks macOS for it, once per run.
#[cfg(target_os = "macos")]
pub fn ensure_accessibility(app: &AppHandle) -> bool {
    static ASKED: std::sync::Once = std::sync::Once::new();
    let ok = imp::accessibility_status() == "granted";
    if !ok {
        ASKED.call_once(|| imp::register(app, "accessibility"));
    }
    ok
}

fn open_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(url).status();
    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd").args(["/C", "start", "", url]).status();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let status = std::process::Command::new("xdg-open").arg(url).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("could not open settings ({s})")),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Permission;
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::{NSDictionary, NSNumber, NSString};
    use std::ffi::{CStr, c_char, c_void};
    use tauri::{AppHandle, Manager};

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightPostEventAccess() -> bool;
    }

    #[repr(C)]
    struct AEDesc {
        descriptor_type: u32,
        data_handle: *mut c_void,
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn AECreateDesc(type_code: u32, data: *const c_void, size: isize, result: *mut AEDesc) -> i16;
        fn AEDisposeDesc(desc: *mut AEDesc) -> i16;
        fn AEDeterminePermissionToAutomateTarget(target: *const AEDesc, class: u32, id: u32, ask: u8) -> i32;
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    }

    pub fn pane(id: &str) -> Option<&'static str> {
        Some(match id {
            "camera" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera",
            "microphone" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
            "system-audio" => "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture",
            "accessibility" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            "downloads" => "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders",
            "automation" => "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation",
            _ => return None,
        })
    }

    /// Drops what macOS has saved for Ledge under `id`. It files a permission under the signing certificate
    /// of the copy that asked: after a change of certificate the switch in System Settings still shows on,
    /// but counts for the old copy only, and flipping it doesn't help. Forgetting it lets Ledge ask afresh.
    fn forget(app: &AppHandle, id: &str) {
        let services: &[&str] = match id {
            "camera" => &["Camera"],
            "microphone" => &["Microphone"],
            "system-audio" => &["AudioCapture"],
            "accessibility" => &["Accessibility", "PostEvent"],
            "downloads" => &["SystemPolicyDownloadsFolder"],
            "automation" => &["AppleEvents"],
            _ => return,
        };
        for service in services {
            let out = std::process::Command::new("/usr/bin/tccutil").args(["reset", service, &app.config().identifier]).output();
            let said = out.map_or_else(|e| e.to_string(), |o| String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).lines().next().unwrap_or("").to_string());
            crate::diag::log(&format!("permissions: renewing {service}: {said}"));
        }
    }

    /// Shows the system prompt where macOS still can. false = nothing to prompt, open Settings instead.
    pub fn prompt(app: &AppHandle, id: &str) -> bool {
        use tauri::Emitter;
        let media = match id {
            "camera" => VIDEO,
            "microphone" => AUDIO,
            "system-audio" => {
                if system_audio_status() == "denied" {
                    forget(app, id);
                }
                let app = app.clone();
                return system_audio_status() == "not-asked" && ask_system_audio(move || drop(app.emit("permissions", ())));
            }
            // these prompt by being used; the answer is there when the call returns
            "downloads" | "automation" => {
                let status = || if id == "downloads" { downloads(app) } else { automation_status(false) };
                if status() == "denied" {
                    forget(app, id);
                }
                if id == "automation" {
                    automation_status(true);
                }
                let granted = status() == "granted";
                let _ = app.emit("permissions", ());
                return granted;
            }
            _ => return false,
        };
        if media_status(media) == "denied" {
            forget(app, id);
        }
        if media_status(media) != "not-asked" {
            return false;
        }
        let app = app.clone();
        ask(media, move |_| drop(app.emit("permissions", ())))
    }

    /// Shows the system prompt; `done` gets the answer on some other thread.
    fn ask(media: &str, done: impl Fn(bool) + 'static) -> bool {
        let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return false };
        let media = NSString::from_str(media);
        let done = block2::RcBlock::new(move |granted: objc2::runtime::Bool| done(granted.as_bool()));
        let _: () = unsafe { msg_send![cls, requestAccessForMediaType: &*media, completionHandler: &*done] };
        true
    }

    /// Whether the microphone may be used, asking (and waiting for the answer) the first time.
    pub fn ask_microphone() -> bool {
        if media_status(AUDIO) == "not-asked" {
            let (tx, rx) = std::sync::mpsc::channel();
            if ask(AUDIO, move |granted| _ = tx.send(granted)) {
                return rx.recv_timeout(std::time::Duration::from_secs(120)).unwrap_or(false);
            }
        }
        media_status(AUDIO) != "denied"
    }

    /// Puts Ledge in the Accessibility list, switched off, with macOS's own message about it.
    pub fn register(app: &AppHandle, id: &str) {
        if id == "accessibility" && accessibility_status() != "granted" {
            forget(app, id);
            let options = NSDictionary::from_slices(&[&*NSString::from_str("AXTrustedCheckOptionPrompt")], &[&*NSNumber::new_bool(true)]);
            // toll-free bridged to CFDictionary
            unsafe { AXIsProcessTrustedWithOptions((&raw const *options).cast()) };
        }
    }

    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    /// macOS has no public call for this permission; the one its own frameworks use may be missing one day.
    fn tcc(name: &CStr) -> Option<*mut c_void> {
        let f = unsafe {
            let h = dlopen(c"/System/Library/PrivateFrameworks/TCC.framework/TCC".as_ptr(), 2);
            if h.is_null() { h } else { dlsym(h, name.as_ptr()) }
        };
        (!f.is_null()).then_some(f)
    }

    const SYSTEM_AUDIO: &str = "kTCCServiceAudioCapture";

    pub fn system_audio_status() -> &'static str {
        type Preflight = unsafe extern "C" fn(*const c_void, *const c_void) -> i32;
        let Some(f) = tcc(c"TCCAccessPreflight") else { return "unknown" };
        let service = NSString::from_str(SYSTEM_AUDIO);
        // NSString is toll-free bridged to CFString
        match unsafe { std::mem::transmute::<*mut c_void, Preflight>(f)((&raw const *service).cast(), std::ptr::null()) } {
            0 => "granted",
            1 => "denied",
            2 => "not-asked",
            _ => "unknown",
        }
    }

    /// Shows the system prompt; `done` runs on some other thread once it's answered. false = can't prompt.
    fn ask_system_audio(done: impl Fn() + 'static) -> bool {
        type Request = unsafe extern "C" fn(*const c_void, *const c_void, *const c_void);
        let Some(f) = tcc(c"TCCAccessRequest") else { return false };
        let service = NSString::from_str(SYSTEM_AUDIO);
        let done = block2::RcBlock::new(move |_granted: objc2::runtime::Bool| done());
        unsafe { std::mem::transmute::<*mut c_void, Request>(f)((&raw const *service).cast(), std::ptr::null(), (&raw const *done).cast()) };
        true
    }

    pub fn camera_status() -> &'static str {
        media_status(VIDEO)
    }

    const VIDEO: &str = "vide"; // AVMediaTypeVideo
    const AUDIO: &str = "soun"; // AVMediaTypeAudio

    fn media_status(media: &str) -> &'static str {
        let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return "unknown" };
        let video = NSString::from_str(media);
        let status: isize = unsafe { msg_send![cls, authorizationStatusForMediaType: &*video as *const NSString as *const AnyObject] };
        match status {
            0 => "not-asked",
            3 => "granted",
            1 | 2 => "denied",
            _ => "unknown",
        }
    }

    pub fn accessibility_status() -> &'static str {
        // AXIsProcessTrusted reflects a toggle flip live; the CG preflight can lag until relaunch
        if unsafe { AXIsProcessTrusted() || CGPreflightPostEventAccess() } { "granted" } else { "denied" }
    }

    /// Chrome must be running for macOS to answer; otherwise "unknown". `ask` prompts and waits if it never did.
    fn automation_status(ask: bool) -> &'static str {
        const TYPE_BUNDLE_ID: u32 = u32::from_be_bytes(*b"bund");
        const ANY: u32 = u32::from_be_bytes(*b"****");
        let id = b"com.google.Chrome";
        let mut desc = AEDesc { descriptor_type: 0, data_handle: std::ptr::null_mut() };
        if unsafe { AECreateDesc(TYPE_BUNDLE_ID, id.as_ptr().cast(), id.len() as isize, &mut desc) } != 0 {
            return "unknown";
        }
        let status = unsafe { AEDeterminePermissionToAutomateTarget(&desc, ANY, ANY, ask as u8) };
        unsafe { AEDisposeDesc(&mut desc) };
        match status {
            0 => "granted",
            -1743 => "denied",
            -1744 => "not-asked",
            _ => "unknown", // -600: Chrome not running
        }
    }

    fn downloads(app: &AppHandle) -> &'static str {
        let Ok(dir) = app.path().download_dir() else { return "unknown" };
        match std::fs::read_dir(dir) {
            Ok(_) => "granted",
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => "denied",
            Err(_) => "unknown",
        }
    }

    pub fn list(app: &AppHandle) -> Vec<Permission> {
        vec![
            Permission { id: "camera", name: "Camera", why: "Live preview in the camera panel", status: camera_status() },
            Permission { id: "microphone", name: "Microphone", why: "Dictation, and your side of a transcript", status: media_status(AUDIO) },
            Permission { id: "system-audio", name: "System audio recording", why: "The other side of a transcript", status: system_audio_status() },
            Permission { id: "accessibility", name: "Accessibility", why: "Dictation, media keys and trackpad gestures", status: accessibility_status() },
            Permission { id: "downloads", name: "Downloads folder", why: "Save files sent from your devices", status: downloads(app) },
            Permission { id: "automation", name: "Control Chrome", why: "Camera on/off in Google Meet", status: automation_status(false) },
        ]
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::Permission;
    use tauri::AppHandle;

    pub fn pane(id: &str) -> Option<&'static str> {
        match id {
            "camera" => Some("ms-settings:privacy-webcam"),
            "microphone" => Some("ms-settings:privacy-microphone"),
            _ => None,
        }
    }

    pub fn register(_app: &AppHandle, _id: &str) {}

    pub fn ask_microphone() -> bool {
        true // Windows has no prompt for desktop apps; a blocked microphone fails to open
    }

    pub fn prompt(_app: &AppHandle, _id: &str) -> bool {
        false
    }

    pub fn list(_app: &AppHandle) -> Vec<Permission> {
        // shortcut: Windows only gates the camera; status isn't readable without WinRT, so it shows "unknown"
        vec![
            Permission { id: "camera", name: "Camera", why: "Live preview in the camera panel", status: "unknown" },
            Permission { id: "microphone", name: "Microphone", why: "Dictation, and your side of a transcript", status: "unknown" },
        ]
    }
}

#[cfg(all(test, target_os = "macos"))]
mod live_tests {
    /// Reads real TCC state: `cargo test live_permissions -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_permissions_read_without_crashing() {
        let cam = super::imp::camera_status();
        let acc = super::imp::accessibility_status();
        println!("camera={cam} accessibility={acc} system-audio={}", super::imp::system_audio_status());
        assert!(["granted", "denied", "not-asked", "unknown"].contains(&cam));
        assert!(super::imp::pane("camera").is_some() && super::imp::pane("nope").is_none());
    }
}
