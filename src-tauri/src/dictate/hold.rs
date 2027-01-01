//! Watches one modifier key that is held on its own (Fn, right Option, …). The system's shortcuts only take
//! a modifier together with another key. Reading key states needs no permission.

use super::Key;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Once;
use std::time::{Duration, Instant};

/// Held this long it isn't the start of an ordinary shortcut.
const ALONE: Duration = Duration::from_millis(180);
const POLL: Duration = Duration::from_millis(20);

static KEY: AtomicU16 = AtomicU16::new(0);

/// Starts watching `name`; a name this system doesn't know (or none) stops it.
pub fn watch(name: &str, send: impl Fn(Key) + Send + 'static) {
    let key = imp::KEYS.iter().find(|(n, _)| *n == name).map_or(0, |(_, k)| *k);
    KEY.store(key, Ordering::SeqCst);
    static THREAD: Once = Once::new();
    if key != 0 {
        THREAD.call_once(|| drop(std::thread::spawn(move || run(send))));
    }
}

fn run(send: impl Fn(Key)) {
    let mut h = Hold::default();
    loop {
        let key = KEY.load(Ordering::SeqCst);
        let (down, alone) = if key == 0 { (false, false) } else { imp::state(key) };
        if let Some(k) = h.step(down, alone, imp::presses(key), Instant::now()) {
            send(k);
        }
        std::thread::sleep(if key == 0 { POLL * 15 } else { POLL });
    }
}

/// What the key was doing at the last look.
#[derive(Default)]
enum Hold {
    #[default]
    Up,
    /// Down, not long enough yet.
    Waiting { since: Instant, presses: u32 },
    Talking { presses: u32 },
    /// Down as part of something else: nothing until it is up again.
    Spoiled,
}

impl Hold {
    /// `alone`: no other modifier is down. `presses`: a count that changes when another key is pressed.
    fn step(&mut self, down: bool, alone: bool, presses: u32, now: Instant) -> Option<Key> {
        let (next, out) = match *self {
            Hold::Up if down => (if alone { Hold::Waiting { since: now, presses } } else { Hold::Spoiled }, None),
            Hold::Waiting { .. } | Hold::Spoiled if !down => (Hold::Up, None),
            Hold::Waiting { presses: p, .. } if p != presses || !alone => (Hold::Spoiled, None),
            Hold::Waiting { since, presses } if now.duration_since(since) >= ALONE => (Hold::Talking { presses }, Some(Key::Down)),
            Hold::Talking { .. } if !down => (Hold::Up, Some(Key::Up)),
            Hold::Talking { presses: p } if p != presses => (Hold::Spoiled, Some(Key::Cancel)),
            _ => return None,
        };
        *self = next;
        out
    }
}

#[cfg(target_os = "macos")]
mod imp {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state: i32) -> u64;
        fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
        fn CGEventSourceCounterForEventType(state: i32, kind: u32) -> u32;
    }
    const SESSION: i32 = 0; // kCGEventSourceStateCombinedSessionState
    const KEY_DOWN: u32 = 10;
    const FN: u16 = 63;

    /// Name and virtual key code.
    pub const KEYS: &[(&str, u16)] = &[("Fn", FN), ("AltRight", 61), ("MetaRight", 54), ("ControlRight", 62)];

    /// Shift, Control, Option, Command, Fn in the event flags.
    const SHIFT: u64 = 1 << 17;
    const CONTROL: u64 = 1 << 18;
    const OPTION: u64 = 1 << 19;
    const COMMAND: u64 = 1 << 20;
    const SECONDARY_FN: u64 = 1 << 23;

    pub fn state(key: u16) -> (bool, bool) {
        let all = unsafe { CGEventSourceFlagsState(SESSION) };
        let flags = all & (SHIFT | CONTROL | OPTION | COMMAND | SECONDARY_FN);
        // each key's general flag, and the one that tells right from left (NX_DEVICER…KEYMASK; Fn has one side)
        let (own, right) = match key {
            61 => (OPTION, 0x40),
            54 => (COMMAND, 0x10),
            62 => (CONTROL, 0x2000),
            _ => (SECONDARY_FN, SECONDARY_FN),
        };
        let down = all & right != 0 || key != FN && unsafe { CGEventSourceKeyState(SESSION, key) };
        (down, flags & !own == 0)
    }

    pub fn presses(_key: u16) -> u32 {
        unsafe { CGEventSourceCounterForEventType(SESSION, KEY_DOWN) }
    }
}

#[cfg(windows)]
mod imp {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

    pub const KEYS: &[(&str, u16)] = &[("ControlRight", 0xA3), ("AltRight", 0xA5), ("MetaRight", 0x5C)];
    /// Left and right Shift, Control, Alt and the Windows keys.
    const MODIFIERS: [u16; 8] = [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C];

    fn down(key: u16) -> bool {
        unsafe { GetAsyncKeyState(key as i32) < 0 }
    }

    pub fn state(key: u16) -> (bool, bool) {
        (down(key), !MODIFIERS.iter().any(|m| *m != key && down(*m)))
    }

    /// Windows keeps no count: how many ordinary keys are down right now does the same job here.
    pub fn presses(key: u16) -> u32 {
        // 0x10…0x12 are the modifiers again, without a side; below 0x08 are mouse buttons
        if key == 0 { 0 } else { (0x08..0xFF).filter(|k| !(0x10..=0x12).contains(k) && !MODIFIERS.contains(k) && down(*k)).count() as u32 }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    pub const KEYS: &[(&str, u16)] = &[];
    pub fn state(_key: u16) -> (bool, bool) {
        (false, false)
    }
    pub fn presses(_key: u16) -> u32 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (milliseconds, down, alone, presses)
    fn play(steps: &[(u64, bool, bool, u32)]) -> Vec<Key> {
        let (mut h, t) = (Hold::default(), Instant::now());
        steps.iter().filter_map(|(ms, down, alone, n)| h.step(*down, *alone, *n, t + Duration::from_millis(*ms))).collect()
    }

    #[test]
    fn holding_the_key_alone_talks_until_it_is_up() {
        assert_eq!(play(&[(0, true, true, 7), (100, true, true, 7), (200, true, true, 7), (900, true, true, 7), (920, false, true, 7)]), [Key::Down, Key::Up]);
    }

    #[test]
    fn a_tap_or_an_ordinary_shortcut_does_nothing() {
        assert!(play(&[(0, true, true, 7), (100, false, true, 7), (400, false, true, 7)]).is_empty());
        assert!(play(&[(0, true, true, 7), (100, true, true, 8), (900, true, true, 8), (950, false, true, 8)]).is_empty());
        assert!(play(&[(0, true, false, 7), (900, true, true, 7), (950, false, true, 7)]).is_empty());
    }

    #[test]
    fn typing_while_holding_cancels_once() {
        assert_eq!(play(&[(0, true, true, 7), (200, true, true, 7), (400, true, true, 8), (600, true, true, 9), (700, false, true, 9)]), [Key::Down, Key::Cancel]);
    }
}
