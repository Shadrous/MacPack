mod motion;

use motion::Motion;
use std::{cell::RefCell, ffi::c_void, ptr::null_mut, time::Instant};

type Handle = *mut c_void;
type Callback = extern "C" fn(Handle, u32, Handle, Handle) -> Handle;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        place: u32,
        order: u32,
        options: u32,
        mask: u64,
        cb: Callback,
        data: Handle,
    ) -> Handle;
    fn CGEventTapEnable(tap: Handle, enable: bool);
    fn CGEventGetIntegerValueField(event: Handle, field: u32) -> i64;
    fn CGEventSetIntegerValueField(event: Handle, field: u32, value: i64);
    fn CGEventGetLocation(event: Handle) -> Point;
    fn CGEventSetLocation(event: Handle, point: Point);
    fn CGEventGetFlags(event: Handle) -> u64;
    fn CGEventSetFlags(event: Handle, flags: u64);
    fn CGEventCreateScrollWheelEvent2(
        source: Handle,
        units: u32,
        axes: u32,
        y: i32,
        x: i32,
        z: i32,
    ) -> Handle;
    fn CGEventPost(place: u32, event: Handle);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: Handle;
    fn CFRunLoopGetMain() -> Handle;
    fn CFMachPortCreateRunLoopSource(allocator: Handle, port: Handle, order: isize) -> Handle;
    fn CFRunLoopAddSource(run_loop: Handle, source: Handle, mode: Handle);
    fn CFRelease(object: Handle);
}

unsafe extern "C" {
    fn animate(enabled: bool);
    fn run_app(managed: bool);
    fn show_permission_help();
    fn request_access();
}

// Values from CGEventTypes.h.
const SESSION: u32 = 1;
const SCROLL: u32 = 22;
const USER_DATA: u32 = 42;
const MARKER: i64 = 0x57474c494445;
const LINE_Y: u32 = 11;
const LINE_X: u32 = 12;
const LINE_Z: u32 = 13;
const POINT_Y: u32 = 96;
const POINT_X: u32 = 97;
const CONTINUOUS: u32 = 88;
const PHASE: u32 = 99;
const MOMENTUM: u32 = 123;
const MODIFIERS: u64 = 0xf << 17; // Shift, Control, Option, Command

#[derive(Default)]
struct State {
    motion: Motion,
    location: Point,
    flags: u64,
    tap: Handle,
}
thread_local! { static STATE: RefCell<State> = RefCell::default(); }

// AppKit calls this on the same main run loop as the tap callback.
#[unsafe(no_mangle)]
extern "C" fn frame() {
    STATE.with_borrow_mut(|s| unsafe {
        let dy = s.motion.step(Instant::now());
        if dy != 0 {
            let event = CGEventCreateScrollWheelEvent2(null_mut(), 0, 1, dy, 0, 0);
            if !event.is_null() {
                CGEventSetLocation(event, s.location);
                CGEventSetFlags(event, s.flags);
                CGEventSetIntegerValueField(event, USER_DATA, MARKER);
                CGEventPost(SESSION, event);
                CFRelease(event);
            }
        }
        if !s.motion.active() {
            animate(false);
        }
    });
}

extern "C" fn wheel(_: Handle, kind: u32, event: Handle, _: Handle) -> Handle {
    STATE.with_borrow_mut(|s| unsafe {
        if kind != SCROLL {
            s.motion = Motion::default();
            animate(false);
            if kind == u32::MAX - 1 {
                CGEventTapEnable(s.tap, true);
            }
            return event;
        }
        let field = |id| CGEventGetIntegerValueField(event, id);
        if field(USER_DATA) == MARKER {
            return event;
        }
        let flags = CGEventGetFlags(event);
        let lines = field(LINE_Y);
        if field(CONTINUOUS) != 0
            || field(PHASE) != 0
            || field(MOMENTUM) != 0
            || field(LINE_X) != 0
            || field(POINT_X) != 0
            || field(LINE_Z) != 0
            || flags & MODIFIERS != 0
            || lines == 0
        {
            if s.motion.active() {
                s.motion = Motion::default();
                animate(false);
            }
            return event;
        }
        let points = field(POINT_Y);
        let pixels = if points != 0 {
            points
        } else {
            lines.saturating_mul(10)
        };
        s.location = CGEventGetLocation(event);
        s.flags = flags;
        // Settings live on the event tap’s main run loop.
        let distance = (TRAVEL.with(|v| v.get()) * pixels as f64).round() as i32;
        let mut travel = i64::from(distance);
        if !s.motion.active() {
            let min_first_step = (48.0 * TRAVEL.with(|v| v.get().abs()) / 1.4).round() as i64;
            travel = travel.signum() * travel.abs().max(min_first_step);
        }
        s.motion.push(travel, Instant::now());
        animate(true);
        null_mut()
    })
}

thread_local! { static TRAVEL: std::cell::Cell<f64> = const {std::cell::Cell::new(-1.4)}; }
#[unsafe(no_mangle)]
extern "C" fn configure(travel: f64, inverse: bool) {
    if (0.25..=4.0).contains(&travel) {
        STATE.with_borrow_mut(|s| s.motion = Motion::default());
        unsafe {
            animate(false);
        }
        TRAVEL.with(|v| v.set(if inverse { -travel } else { travel }));
    }
}
fn main() {
    let managed = std::env::args().any(|s| s == "--macpack");
    unsafe {
        let tap = CGEventTapCreate(SESSION, 0, 0, 1 << SCROLL, wheel, null_mut());
        if tap.is_null() {
            if managed {
                request_access();
                println!(
                    "error Allow wheel access in Privacy & Security → Accessibility, then enable WheelGlide again."
                );
            } else {
                show_permission_help();
            }
            return;
        }
        let source = CFMachPortCreateRunLoopSource(null_mut(), tap, 0);
        if source.is_null() {
            eprintln!("Could not attach the wheel event tap.");
            CFRelease(tap);
            return;
        }
        STATE.with_borrow_mut(|s| s.tap = tap);
        CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
        CFRelease(source);
        CGEventTapEnable(tap, true);
        run_app(managed);
        CFRelease(tap);
    }
}

#[cfg(test)]
mod quartz_tests {
    use super::*;

    #[test]
    fn travel_and_direction_apply_to_first_step_and_full_events() {
        unsafe {
            let event = CGEventCreateScrollWheelEvent2(null_mut(), 1, 1, 1, 0, 0);
            assert!(!event.is_null());
            CGEventSetFlags(event, 0);
            for (travel, inverse, pixels, expected) in [
                (2.0, false, 100, 200),
                (0.5, true, 100, -50),
                (1.4, true, 10, -48),
            ] {
                configure(travel, inverse);
                CGEventSetIntegerValueField(event, POINT_Y, pixels);
                assert!(wheel(null_mut(), SCROLL, event, null_mut()).is_null());
                let emitted = STATE.with_borrow_mut(|s| {
                    s.motion
                        .step(Instant::now() + std::time::Duration::from_secs(1))
                });
                assert_eq!(emitted, expected);
            }
            configure(1.4, true);
            CFRelease(event);
        }
    }

    #[test]
    fn filter_classifies_quartz_events_without_posting_input() {
        unsafe {
            let event = CGEventCreateScrollWheelEvent2(null_mut(), 1, 1, 3, 0, 0);
            assert!(!event.is_null());
            CGEventSetFlags(event, 0);
            assert!(wheel(null_mut(), SCROLL, event, null_mut()).is_null());
            for input in [40, -40] {
                CGEventSetIntegerValueField(event, POINT_Y, input);
                STATE.with_borrow_mut(|s| s.motion = Motion::default());
                assert!(wheel(null_mut(), SCROLL, event, null_mut()).is_null());
                let settled = Instant::now() + std::time::Duration::from_secs(1);
                let emitted = STATE.with_borrow_mut(|s| s.motion.step(settled));
                assert_eq!(i64::from(emitted), -input * 7 / 5);
            }
            for direction in [-1, 1] {
                CGEventSetIntegerValueField(event, POINT_Y, direction * 10);
                STATE.with_borrow_mut(|s| s.motion = Motion::default());
                for _ in 0..2 {
                    assert!(wheel(null_mut(), SCROLL, event, null_mut()).is_null());
                }
                let settled = Instant::now() + std::time::Duration::from_secs(1);
                let emitted = STATE.with_borrow_mut(|s| s.motion.step(settled));
                assert_eq!(i64::from(emitted), -direction * (48 + 14));
            }
            CGEventSetFlags(event, 1 << 18);
            assert_eq!(wheel(null_mut(), SCROLL, event, null_mut()), event);
            assert!(!STATE.with_borrow(|s| s.motion.active()));
            CFRelease(event);

            for (units, y, x) in [(0, 12, 0), (1, 0, 3), (1, 2, 3)] {
                let event = CGEventCreateScrollWheelEvent2(null_mut(), units, 2, y, x, 0);
                assert!(!event.is_null());
                CGEventSetFlags(event, 0);
                assert_eq!(wheel(null_mut(), SCROLL, event, null_mut()), event);
                CFRelease(event);
            }
        }
    }
}
