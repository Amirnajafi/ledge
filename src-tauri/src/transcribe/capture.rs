//! Sound going into the transcript: the default microphone, and everything the computer plays.
//! Each capture hands over mono chunks at its device's own rate, with the time they arrived.

use super::engine::Source;
use std::sync::mpsc::Sender;
use std::time::Instant;

pub struct Chunk {
    pub source: Source,
    pub rate: u32,
    pub samples: Vec<f32>,
    pub at: Instant,
}

pub use imp::{device_key, open, Capture};

fn mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    interleaved.chunks(channels.max(1)).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect()
}

/// macOS: Core Audio directly, like `audio.rs`. The computer's sound comes from a process tap (macOS
/// 14.2+), looked up at run time so older systems still start Ledge and record the microphone.
#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSObject, NSString};
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    struct Addr {
        selector: u32,
        scope: u32,
        element: u32,
    }
    #[repr(C)]
    struct Buffer {
        channels: u32,
        bytes: u32,
        data: *const c_void,
    }
    #[repr(C)]
    struct BufferList {
        count: u32,
        buffers: [Buffer; 1],
    }
    type IoProc = extern "C" fn(u32, *const c_void, *const BufferList, *const c_void, *mut BufferList, *const c_void, *mut c_void) -> i32;
    type CreateTap = unsafe extern "C" fn(*mut AnyObject, *mut u32) -> i32;
    type DestroyTap = unsafe extern "C" fn(u32) -> i32;

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(id: u32, a: *const Addr, qs: u32, qd: *const c_void, sz: *mut u32, out: *mut c_void) -> i32;
        fn AudioDeviceCreateIOProcID(dev: u32, f: IoProc, ctx: *mut c_void, out: *mut *mut c_void) -> i32;
        fn AudioDeviceDestroyIOProcID(dev: u32, id: *mut c_void) -> i32;
        fn AudioDeviceStart(dev: u32, id: *mut c_void) -> i32;
        fn AudioDeviceStop(dev: u32, id: *mut c_void) -> i32;
        fn AudioHardwareCreateAggregateDevice(desc: *const c_void, out: *mut u32) -> i32;
        fn AudioHardwareDestroyAggregateDevice(id: u32) -> i32;
    }
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

    fn get<T: Copy + Default>(id: u32, selector: &[u8; 4]) -> Option<T> {
        let a = Addr { selector: u32::from_be_bytes(*selector), scope: u32::from_be_bytes(*b"glob"), element: 0 };
        let (mut v, mut sz) = (T::default(), size_of::<T>() as u32);
        let st = unsafe { AudioObjectGetPropertyData(id, &a, 0, std::ptr::null(), &mut sz, (&raw mut v).cast()) };
        (st == 0).then_some(v)
    }

    fn rate(dev: u32) -> Option<f64> {
        get::<f64>(dev, b"nsrt").filter(|r| *r >= 8000.0)
    }

    fn default_input() -> Option<u32> {
        get::<u32>(1, b"dIn ").filter(|d| *d != 0)
    }

    /// Changes when the capture should be reopened: another default microphone, or the same one at
    /// another rate (Bluetooth headsets switch when a call starts). The tap follows the output by itself.
    pub fn device_key(source: Source) -> String {
        match source {
            Source::Mic => default_input().map(|d| format!("{d}@{:?}", rate(d))).unwrap_or_default(),
            Source::System => "tap".into(),
        }
    }

    struct Context {
        source: Source,
        rate: u32,
        tx: Sender<Chunk>,
    }

    extern "C" fn on_audio(
        _dev: u32,
        _now: *const c_void,
        input: *const BufferList,
        _input_time: *const c_void,
        _output: *mut BufferList,
        _output_time: *const c_void,
        ctx: *mut c_void,
    ) -> i32 {
        let (ctx, input) = unsafe { (&*(ctx as *const Context), input.as_ref()) };
        let Some(list) = input else { return 0 };
        // the first buffer is the device's main stream; its samples are always 32-bit floats here
        let b = &list.buffers[0];
        if list.count == 0 || b.data.is_null() || b.bytes == 0 {
            return 0;
        }
        let all = unsafe { std::slice::from_raw_parts(b.data.cast::<f32>(), b.bytes as usize / 4) };
        let _ = ctx.tx.send(Chunk { source: ctx.source, rate: ctx.rate, samples: mono(all, b.channels as usize), at: Instant::now() });
        0
    }

    pub struct Capture {
        dev: u32,
        proc_id: *mut c_void,
        ctx: *mut Context,
        /// Only for the computer's sound: `dev` is ours, and so is the tap it records.
        tap: Option<Tap>,
    }

    /// A tap and the private device that records it; both go when dropped.
    struct Tap {
        id: u32,
        dev: u32,
        destroy: DestroyTap,
    }

    impl Drop for Tap {
        fn drop(&mut self) {
            unsafe {
                AudioHardwareDestroyAggregateDevice(self.dev);
                (self.destroy)(self.id);
            }
        }
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            unsafe {
                AudioDeviceStop(self.dev, self.proc_id);
                AudioDeviceDestroyIOProcID(self.dev, self.proc_id); // waits for a running callback
                drop(Box::from_raw(self.ctx));
            }
            self.tap = None;
        }
    }

    fn ok(status: i32, what: &str) -> Result<(), String> {
        if status == 0 { Ok(()) } else { Err(format!("{what} (error {status})")) }
    }

    fn open_tap() -> Result<Tap, String> {
        const OLD: &str = "Computer audio needs macOS 14.2 or later";
        let (create, destroy) =
            unsafe { (dlsym(RTLD_DEFAULT, c"AudioHardwareCreateProcessTap".as_ptr()), dlsym(RTLD_DEFAULT, c"AudioHardwareDestroyProcessTap".as_ptr())) };
        let cls = AnyClass::get(c"CATapDescription").filter(|_| !create.is_null() && !destroy.is_null()).ok_or(OLD)?;
        let (create, destroy) = unsafe { (std::mem::transmute::<*mut c_void, CreateTap>(create), std::mem::transmute::<*mut c_void, DestroyTap>(destroy)) };

        let nobody: Retained<NSArray<NSNumber>> = NSArray::new();
        let mut id = 0u32;
        let uid: Retained<NSString> = unsafe {
            let desc: *mut AnyObject = msg_send![cls, alloc];
            let desc: *mut AnyObject = msg_send![desc, initStereoGlobalTapButExcludeProcesses: &*nobody];
            let desc: Retained<AnyObject> = Retained::from_raw(desc).ok_or(OLD)?;
            let _: () = msg_send![&*desc, setPrivate: true];
            let _: () = msg_send![&*desc, setName: &*NSString::from_str("Ledge transcription")];
            ok(create(Retained::as_ptr(&desc).cast_mut(), &mut id), "Can't record the computer's audio")?;
            let uuid: Retained<AnyObject> = msg_send![&*desc, UUID];
            msg_send![&*uuid, UUIDString]
        };

        let key = NSString::from_str;
        let yes: Retained<NSObject> = NSNumber::new_bool(true).into_super().into_super();
        let text = |s: Retained<NSString>| -> Retained<NSObject> { s.into_super() };
        let sub = NSDictionary::from_retained_objects(&[&*key("uid"), &*key("drift")], &[text(uid.clone()), yes.clone()]);
        let taps = NSArray::from_retained_slice(&[sub]);
        let name = format!("com.mac.ledge.transcribe.{}.{id}", std::process::id());
        let desc: Retained<NSDictionary<NSString, NSObject>> = NSDictionary::from_retained_objects(
            &[&*key("name"), &*key("uid"), &*key("private"), &*key("tapautostart"), &*key("taps")],
            &[text(key("Ledge transcription")), text(key(&name)), yes.clone(), yes, unsafe { Retained::cast_unchecked(taps) }],
        );
        let mut dev = 0u32;
        let made = unsafe { AudioHardwareCreateAggregateDevice(Retained::as_ptr(&desc).cast(), &mut dev) };
        let tap = Tap { id, dev, destroy };
        ok(made, "Can't record the computer's audio")?;
        Ok(tap)
    }

    pub fn open(source: Source, tx: Sender<Chunk>) -> Result<Capture, String> {
        let tap = match source {
            Source::System => Some(open_tap()?),
            Source::Mic => None,
        };
        let dev = match &tap {
            Some(t) => t.dev,
            None => default_input().ok_or("No microphone found")?,
        };
        let rate = rate(dev).ok_or("The audio device isn't ready")? as u32;
        let ctx = Box::into_raw(Box::new(Context { source, rate, tx }));
        let mut proc_id = std::ptr::null_mut();
        let made = unsafe { AudioDeviceCreateIOProcID(dev, on_audio, ctx.cast(), &mut proc_id) };
        if made != 0 {
            drop(unsafe { Box::from_raw(ctx) });
            return Err(format!("Can't listen to the audio device (error {made})"));
        }
        let capture = Capture { dev, proc_id, ctx, tap };
        ok(unsafe { AudioDeviceStart(dev, proc_id) }, "Can't start listening")?;
        Ok(capture)
    }
}

/// Windows: WASAPI through cpal; an input stream on an output device records what it plays (loopback).
#[cfg(windows)]
mod imp {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample};

    pub struct Capture(#[allow(dead_code)] cpal::Stream); // recording stops when it is dropped

    fn device(source: Source) -> Option<Device> {
        let host = cpal::default_host();
        match source {
            Source::Mic => host.default_input_device(),
            Source::System => host.default_output_device(),
        }
    }

    /// Changes when the capture should be reopened on another device.
    pub fn device_key(source: Source) -> String {
        device(source).and_then(|d| d.id().ok()).map(|id| format!("{id:?}")).unwrap_or_default()
    }

    pub fn open(source: Source, tx: Sender<Chunk>) -> Result<Capture, String> {
        let dev = device(source).ok_or(if source == Source::Mic { "No microphone found" } else { "No speakers found" })?;
        let config = match source {
            Source::Mic => dev.default_input_config(),
            Source::System => dev.default_output_config(),
        }
        .map_err(|e| e.to_string())?;
        let stream = match config.sample_format() {
            SampleFormat::F32 => listen::<f32>(&dev, config.config(), source, tx),
            SampleFormat::I16 => listen::<i16>(&dev, config.config(), source, tx),
            SampleFormat::I32 => listen::<i32>(&dev, config.config(), source, tx),
            other => return Err(format!("Unsupported audio format {other}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Capture(stream))
    }

    fn listen<T: SizedSample>(dev: &Device, config: cpal::StreamConfig, source: Source, tx: Sender<Chunk>) -> Result<cpal::Stream, cpal::Error>
    where
        f32: FromSample<T>,
    {
        let (rate, channels) = (config.sample_rate, config.channels as usize);
        dev.build_input_stream(
            config,
            move |data: &[T], _| {
                let all: Vec<f32> = data.iter().map(|s| f32::from_sample(*s)).collect();
                let _ = tx.send(Chunk { source, rate, samples: mono(&all, channels), at: Instant::now() });
            },
            |e| crate::diag::log(&format!("transcribe: audio stream: {e}")),
            None,
        )
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use super::*;
    pub struct Capture;
    pub fn device_key(_source: Source) -> String {
        String::new()
    }
    pub fn open(_source: Source, _tx: Sender<Chunk>) -> Result<Capture, String> {
        Err("Transcription works on macOS and Windows only".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_averaged() {
        assert_eq!(mono(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
        assert_eq!(mono(&[1.0, 0.25], 1), vec![1.0, 0.25]);
    }

    /// Records both sources for a few seconds: `cargo test live_capture -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_capture_hears_something() {
        for source in [Source::System, Source::Mic] {
            let (tx, rx) = std::sync::mpsc::channel();
            let c = open(source, tx).map_err(|e| println!("{source:?}: {e}"));
            std::thread::sleep(std::time::Duration::from_secs(4));
            drop(c);
            let (mut n, mut rate, mut peak) = (0, 0, 0f32);
            for c in rx {
                (n, rate) = (n + c.samples.len(), c.rate);
                peak = c.samples.iter().fold(peak, |p, s| p.max(s.abs()));
            }
            println!("{source:?} [{}]: {n} samples at {rate} Hz, peak {peak}", device_key(source));
        }
    }
}
