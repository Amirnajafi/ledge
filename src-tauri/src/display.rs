//! Screens: which one is active (under the pointer), its brightness and its warmth (less blue light).
//! Apple screens (built-in, Studio Display) get real backlight control through DisplayServices;
//! any other monitor is dimmed in software with its gamma table, so every screen responds.
//! Warmth always uses the gamma table, on every screen. macOS restores the tables when Ledge quits.

/// How much of red, green and blue is left at `warmth` 0 (neutral) … 1 (candle-like, very little blue).
#[cfg(any(target_os = "macos", test))]
fn tint(warmth: f64) -> [f32; 3] {
    let w = warmth.clamp(0.0, 1.0) as f32;
    [1.0, 1.0 - 0.35 * w, 1.0 - 0.7 * w]
}

#[cfg(target_os = "macos")]
mod imp {
    use std::collections::HashMap;
    use std::ffi::{c_char, c_void};
    use std::sync::{Mutex, OnceLock};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    struct Bounds {
        origin: Point,
        width: f64,
        height: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const c_void) -> *mut c_void;
        fn CGEventGetLocation(e: *mut c_void) -> Point;
        fn CGGetDisplaysWithPoint(p: Point, max: u32, out: *mut u32, count: *mut u32) -> i32;
        fn CGMainDisplayID() -> u32;
        fn CGDisplayBounds(d: u32) -> Bounds;
        #[allow(clippy::too_many_arguments)]
        fn CGSetDisplayTransferByFormula(
            d: u32,
            r_min: f32,
            r_max: f32,
            r_gamma: f32,
            g_min: f32,
            g_max: f32,
            g_gamma: f32,
            b_min: f32,
            b_max: f32,
            b_gamma: f32,
        ) -> i32;
        fn CFRelease(p: *const c_void);
    }

    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    struct Backlight {
        get: unsafe extern "C" fn(u32, *mut f32) -> i32,
        set: unsafe extern "C" fn(u32, f32) -> i32,
    }

    /// Never dim a monitor to black: you'd have nothing to slide back up with.
    const MIN_GAMMA: f32 = 0.12;

    /// What the gamma table adds to a screen: software dimming and warmth share the one table.
    #[derive(Clone, Copy)]
    struct Look {
        dim: f64,
        warmth: f64,
    }
    const PLAIN: Look = Look { dim: 1.0, warmth: 0.0 };

    static LOOKS: Mutex<Option<HashMap<u32, Look>>> = Mutex::new(None);

    fn look(id: u32) -> Look {
        LOOKS.lock().unwrap().as_ref().and_then(|m| m.get(&id).copied()).unwrap_or(PLAIN)
    }

    fn set_look(id: u32, l: Look) {
        let max = MIN_GAMMA + (1.0 - MIN_GAMMA) * l.dim as f32;
        let [r, g, b] = super::tint(l.warmth).map(|c| c * max);
        unsafe { CGSetDisplayTransferByFormula(id, 0.0, r, 1.0, 0.0, g, 1.0, 0.0, b, 1.0) };
        LOOKS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, l);
    }

    fn backlight() -> Option<&'static Backlight> {
        static B: OnceLock<Option<Backlight>> = OnceLock::new();
        B.get_or_init(|| unsafe {
            let h = dlopen(c"/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices".as_ptr(), 2);
            if h.is_null() {
                return None;
            }
            let get = dlsym(h, c"DisplayServicesGetBrightness".as_ptr());
            let set = dlsym(h, c"DisplayServicesSetBrightness".as_ptr());
            (!get.is_null() && !set.is_null()).then(|| Backlight { get: std::mem::transmute(get), set: std::mem::transmute(set) })
        })
        .as_ref()
    }

    /// The screen at a point, in the coordinates of `bounds`.
    pub fn at(x: f64, y: f64) -> Option<u32> {
        let (mut id, mut n) = (0u32, 0u32);
        (unsafe { CGGetDisplaysWithPoint(Point { x, y }, 1, &mut id, &mut n) } == 0 && n > 0).then_some(id)
    }

    /// The screen under the pointer (falls back to the main screen).
    pub fn active() -> u32 {
        unsafe {
            let e = CGEventCreate(std::ptr::null());
            if !e.is_null() {
                let p = CGEventGetLocation(e);
                CFRelease(e);
                if let Some(id) = at(p.x, p.y) {
                    return id;
                }
            }
            CGMainDisplayID()
        }
    }

    /// x, y, width, height on the desktop, in points from the top left of the main screen.
    pub fn bounds(id: u32) -> (f64, f64, f64, f64) {
        let b = unsafe { CGDisplayBounds(id) };
        (b.origin.x, b.origin.y, b.width, b.height)
    }

    fn hardware_level(id: u32) -> Option<f64> {
        let b = backlight()?;
        let mut v = 0f32;
        (unsafe { (b.get)(id, &mut v) } == 0).then_some(v.clamp(0.0, 1.0) as f64)
    }

    pub fn brightness(id: u32) -> f64 {
        hardware_level(id).unwrap_or_else(|| look(id).dim)
    }

    pub fn set_brightness(id: u32, v: f64) {
        let v = v.clamp(0.0, 1.0);
        if hardware_level(id).is_some() {
            if let Some(b) = backlight() {
                unsafe { (b.set)(id, v as f32) };
            }
            return;
        }
        // shortcut: gamma dimming can't go above the monitor's own brightness; real DDC/CI control
        // (IOAVService on Apple silicon) is the upgrade if that matters
        set_look(id, Look { dim: v, ..look(id) });
    }

    pub fn warmth(id: u32) -> f64 {
        look(id).warmth
    }

    pub fn set_warmth(id: u32, v: f64) {
        set_look(id, Look { warmth: v.clamp(0.0, 1.0), ..look(id) });
    }
}

#[cfg(target_os = "macos")]
pub use imp::{active, at, bounds, brightness, set_brightness, set_warmth, warmth};

#[cfg(test)]
mod tests {
    use super::tint;

    #[test]
    fn warmth_removes_blue_first_and_never_all_of_it() {
        assert_eq!(tint(0.0), [1.0, 1.0, 1.0]);
        let [r, g, b] = tint(1.0);
        assert!(r == 1.0 && g < r && b < g && b > 0.2);
        assert_eq!(tint(5.0), tint(1.0));
    }
}
