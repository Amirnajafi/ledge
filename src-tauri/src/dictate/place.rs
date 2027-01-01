//! Puts dictated text where the cursor is. With no text field in focus it goes to the clipboard; when the
//! app in front doesn't say what is in focus, both.

use tauri::AppHandle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placed {
    Typed,
    Copied,
    Both,
    /// Copied, because macOS doesn't let Ledge type.
    NotAllowed,
}

/// What has the keyboard in the app in front.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Focus {
    Text,
    Other,
    Unknown,
}

pub fn put(app: &AppHandle, text: &str) -> Placed {
    imp::put(app, text)
}

#[cfg(target_os = "macos")]
pub use imp::active_window;

/// Dictating twice in a row must not glue the sentences together.
#[cfg(any(target_os = "macos", test))]
fn spaced(before: Option<char>, text: &str) -> String {
    let spaceless = |c: char| matches!(c, '\u{0E00}'..='\u{0EFF}' | '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}' | '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}');
    let opens = |c: char| c.is_whitespace() || "([{<\"'“‘«/@#$".contains(c);
    let glue = before.is_none_or(opens) || text.chars().next().is_none_or(spaceless);
    format!("{}{text}", if glue { "" } else { " " })
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use crate::clip;
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    use std::ffi::c_void;
    use std::time::{Duration, Instant};

    type Ref = *const c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> Ref;
        fn AXUIElementSetMessagingTimeout(el: Ref, secs: f32) -> i32;
        fn AXUIElementCopyAttributeValue(el: Ref, name: Ref, out: *mut Ref) -> i32;
        fn AXUIElementIsAttributeSettable(el: Ref, name: Ref, out: *mut u8) -> i32;
        fn AXUIElementCopyParameterizedAttributeValue(el: Ref, name: Ref, arg: Ref, out: *mut Ref) -> i32;
        fn AXValueCreate(kind: u32, value: *const c_void) -> Ref;
        fn AXValueGetValue(v: Ref, kind: u32, out: *mut c_void) -> bool;
        fn CFRelease(p: Ref);
        fn CGEventCreateKeyboardEvent(source: Ref, key: u16, down: bool) -> *mut c_void;
        fn CGEventSetFlags(e: *mut c_void, flags: u64);
        fn CGEventPost(tap: u32, e: *mut c_void);
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }
    const AX_POINT: u32 = 1;
    const AX_SIZE: u32 = 2;
    const AX_RANGE: u32 = 4;
    const COMMAND: u64 = 1 << 20;
    /// Shift, Control, Option, Command and Fn.
    const MODIFIERS: u64 = (0b1111 << 17) | (1 << 23);
    const KEY_COMMAND: u16 = 55;
    const KEY_V: u16 = 9; // shortcut: the V key's place on QWERTY; Dvorak without a QWERTY ⌘ layout would need a lookup
    /// A stuck app must not hold up the text.
    const PATIENCE: f32 = 0.4;
    /// By then the app has read the clipboard, and it can have its old contents back.
    const PASTED: Duration = Duration::from_millis(700);

    /// A Core Foundation object we own.
    struct Owned(Ref);
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) };
        }
    }

    fn owned(p: Ref) -> Option<Owned> {
        (!p.is_null()).then(|| Owned(p))
    }

    fn name(s: &str) -> Retained<NSString> {
        NSString::from_str(s) // toll-free bridged to CFString
    }

    fn get(el: &Owned, attribute: &str) -> Option<Owned> {
        let mut out = std::ptr::null();
        let n = name(attribute);
        let st = unsafe { AXUIElementCopyAttributeValue(el.0, (&raw const *n).cast(), &mut out) };
        if st == 0 { owned(out) } else { None }
    }

    fn settable(el: &Owned, attribute: &str) -> bool {
        let (mut yes, n) = (0, name(attribute));
        unsafe { AXUIElementIsAttributeSettable(el.0, (&raw const *n).cast(), &mut yes) == 0 && yes != 0 }
    }

    /// Only for attributes that are always strings.
    fn string(v: &Owned) -> String {
        unsafe { &*v.0.cast::<NSString>() }.to_string()
    }

    fn value<T: Default>(v: &Owned, kind: u32) -> Option<T> {
        let mut out = T::default();
        unsafe { AXValueGetValue(v.0, kind, (&raw mut out).cast()) }.then_some(out)
    }

    fn front_app() -> Option<Owned> {
        let pid: i32 = autoreleasepool(|_| unsafe {
            let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            let app: *mut AnyObject = msg_send![ws, frontmostApplication];
            if app.is_null() { -1 } else { msg_send![app, processIdentifier] }
        });
        if pid <= 0 {
            return None;
        }
        let app = owned(unsafe { AXUIElementCreateApplication(pid) })?;
        unsafe { AXUIElementSetMessagingTimeout(app.0, PATIENCE) };
        Some(app)
    }

    /// Where the window in front is, in points from the main screen's top left.
    pub fn active_window() -> Option<(f64, f64, f64, f64)> {
        let w = get(&front_app()?, "AXFocusedWindow")?;
        let [x, y] = value::<[f64; 2]>(&get(&w, "AXPosition")?, AX_POINT)?;
        let [width, height] = value::<[f64; 2]>(&get(&w, "AXSize")?, AX_SIZE)?;
        Some((x, y, width, height))
    }

    /// `role` is None when the app doesn't answer, as many Electron apps don't.
    pub(super) fn kind(role: Option<&str>, editable: bool) -> Focus {
        match role {
            Some("AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField") => Focus::Text,
            _ if editable => Focus::Text,
            None | Some("AXWebArea" | "AXGroup" | "AXUnknown" | "AXWindow" | "AXApplication" | "AXScrollArea" | "AXLayoutArea") => Focus::Unknown,
            _ => Focus::Other,
        }
    }

    fn focus() -> (Focus, Option<Owned>) {
        let Some(el) = front_app().and_then(|a| get(&a, "AXFocusedUIElement")) else { return (Focus::Unknown, None) };
        let role = get(&el, "AXRole").map(|r| string(&r));
        let editable = settable(&el, "AXValue") && settable(&el, "AXSelectedTextRange");
        (kind(role.as_deref(), editable), Some(el))
    }

    /// The character left of the cursor (or of the selection).
    fn before(el: &Owned) -> Option<char> {
        let [at, _] = value::<[isize; 2]>(&get(el, "AXSelectedTextRange")?, AX_RANGE)?;
        if at < 1 {
            return None;
        }
        let range = owned(unsafe { AXValueCreate(AX_RANGE, [at - 1, 1].as_ptr().cast()) })?;
        let (mut out, n) = (std::ptr::null(), name("AXStringForRange"));
        let st = unsafe { AXUIElementCopyParameterizedAttributeValue(el.0, (&raw const *n).cast(), range.0, &mut out) };
        let text = if st == 0 { string(&owned(out)?) } else { return None };
        text.chars().last()
    }

    /// ⌘V. Waits for the dictation keys to come up first: with ⌥ still down it would be ⌥⌘V to some apps.
    fn press_paste() {
        let t = Instant::now();
        while unsafe { CGEventSourceFlagsState(0) } & MODIFIERS != 0 && t.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(10));
        }
        // ⌘ itself goes down and up too: without that macOS keeps thinking it is held until the next real key
        for (key, down, flags) in [(KEY_COMMAND, true, COMMAND), (KEY_V, true, COMMAND), (KEY_V, false, COMMAND), (KEY_COMMAND, false, 0)] {
            unsafe {
                let e = CGEventCreateKeyboardEvent(std::ptr::null(), key, down);
                if !e.is_null() {
                    CGEventSetFlags(e, flags);
                    CGEventPost(0, e);
                    CFRelease(e);
                }
            }
        }
    }

    pub fn put(app: &AppHandle, text: &str) -> Placed {
        if !crate::permissions::ensure_accessibility(app) {
            clip::write_text(text);
            return Placed::NotAllowed;
        }
        insert(text)
    }

    pub(super) fn insert(text: &str) -> Placed {
        let (focus, el) = focus();
        match focus {
            Focus::Other => {
                clip::write_text(text);
                Placed::Copied
            }
            Focus::Unknown => {
                clip::write_text(text);
                press_paste();
                Placed::Both
            }
            Focus::Text => {
                let old = clip::save();
                let ours = clip::write_passing(&spaced(el.as_ref().and_then(before), text));
                press_paste();
                std::thread::spawn(move || {
                    std::thread::sleep(PASTED);
                    clip::restore(&old, ours);
                });
                Placed::Typed
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationValuePattern, UIA_ComboBoxControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_ButtonControlTypeId,
        UIA_CheckBoxControlTypeId, UIA_DataItemControlTypeId, UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
        UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId, UIA_SliderControlTypeId, UIA_TabItemControlTypeId, UIA_TreeControlTypeId, UIA_TreeItemControlTypeId,
        UIA_ValuePatternId,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_V,
    };
    use std::time::{Duration, Instant};

    const CF_UNICODETEXT: u32 = 13;

    fn focus() -> Focus {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(ui) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return Focus::Unknown };
            let Ok(el) = ui.GetFocusedElement() else { return Focus::Unknown };
            let Ok(kind) = el.CurrentControlType() else { return Focus::Unknown };
            let writable = || {
                el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|v| v.CurrentIsReadOnly()).is_ok_and(|ro| !ro.as_bool())
            };
            let others = [
                UIA_ButtonControlTypeId,
                UIA_CheckBoxControlTypeId,
                UIA_DataItemControlTypeId,
                UIA_HyperlinkControlTypeId,
                UIA_ImageControlTypeId,
                UIA_ListControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_MenuItemControlTypeId,
                UIA_RadioButtonControlTypeId,
                UIA_SliderControlTypeId,
                UIA_TabItemControlTypeId,
                UIA_TreeControlTypeId,
                UIA_TreeItemControlTypeId,
            ];
            if kind == UIA_EditControlTypeId || kind == UIA_ComboBoxControlTypeId || (kind == UIA_DocumentControlTypeId && writable()) {
                Focus::Text
            } else if others.contains(&kind) {
                Focus::Other
            } else {
                Focus::Unknown
            }
        }
    }

    fn copy(text: &str) -> bool {
        let wide: Vec<u16> = text.replace('\n', "\r\n").encode_utf16().chain([0]).collect();
        unsafe {
            // another program may have it open for a moment
            if !(0..10).any(|_| OpenClipboard(None).is_ok() || { std::thread::sleep(Duration::from_millis(20)); false }) {
                return false;
            }
            let done = EmptyClipboard().and_then(|()| GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)).and_then(|mem| {
                let to = GlobalLock(mem).cast::<u16>();
                if to.is_null() {
                    return Err(windows::core::Error::from_thread());
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), to, wide.len());
                let _ = GlobalUnlock(mem);
                SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))) // Windows owns the memory from here
            });
            let _ = CloseClipboard();
            done.is_ok()
        }
    }

    fn key(vk: VIRTUAL_KEY, unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: unit, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    fn send(keys: &[INPUT]) {
        unsafe { SendInput(keys, size_of::<INPUT>() as i32) };
    }

    /// With the dictation keys still down, what follows would be shortcuts.
    fn wait_for_keys_up() {
        let t = Instant::now();
        let held = || [0x10, 0x11, 0x12, 0x5B, 0x5C].iter().any(|k| unsafe { GetAsyncKeyState(*k) } < 0);
        while held() && t.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn put(_app: &AppHandle, text: &str) -> Placed {
        match focus() {
            // typed letter by letter, so the clipboard stays as it was. Not with several lines: a typed line
            // break is the Enter key, which sends the message in a chat.
            Focus::Text if !text.contains('\n') => {
                wait_for_keys_up();
                let keys: Vec<INPUT> =
                    text.encode_utf16().flat_map(|u| [key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE), key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]).collect();
                keys.chunks(64).for_each(send);
                Placed::Typed
            }
            Focus::Other => {
                copy(text);
                Placed::Copied
            }
            Focus::Text | Focus::Unknown => {
                if copy(text) {
                    wait_for_keys_up();
                    let none = KEYBD_EVENT_FLAGS(0);
                    send(&[key(VK_CONTROL, 0, none), key(VK_V, 0, none), key(VK_V, 0, KEYEVENTF_KEYUP), key(VK_CONTROL, 0, KEYEVENTF_KEYUP)]);
                }
                Placed::Both
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use super::*;
    pub fn put(_app: &AppHandle, _text: &str) -> Placed {
        Placed::NotAllowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_dictation_gets_a_space_before_it() {
        assert_eq!(spaced(Some('.'), "And then"), " And then");
        assert_eq!(spaced(Some('،'), "سلام"), " سلام");
        assert_eq!(spaced(Some(' '), "And then"), "And then");
        assert_eq!(spaced(Some('('), "see below"), "see below");
        assert_eq!(spaced(None, "First"), "First");
        assert_eq!(spaced(Some('。'), "今天"), "今天");
    }

    /// Types into whatever has the keyboard three seconds from now: `cargo test live_place -- --ignored --nocapture`
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn live_place_into_the_app_in_front() {
        std::thread::sleep(std::time::Duration::from_secs(3));
        println!("window {:?}", active_window());
        for text in ["First sentence.", "Second one."] {
            let t = std::time::Instant::now();
            println!("{:?} in {:?}", imp::insert(text), t.elapsed());
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_text_field_gets_text_without_a_copy() {
        assert_eq!(imp::kind(Some("AXTextArea"), false), Focus::Text);
        assert_eq!(imp::kind(Some("AXGroup"), true), Focus::Text); // editable page content
        assert_eq!(imp::kind(Some("AXWebArea"), false), Focus::Unknown);
        assert_eq!(imp::kind(None, false), Focus::Unknown);
        assert_eq!(imp::kind(Some("AXButton"), false), Focus::Other);
        assert_eq!(imp::kind(Some("AXOutline"), false), Focus::Other);
    }
}
