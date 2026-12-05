//! macOS backend: `CGEventTap` capture and `CGEventPost` injection.
//!
//! The event tap is an active HID filter. While remote control is active it
//! returns `NULL` for mouse/key events (swallowing local delivery), forwards
//! relative deltas and logical keys to the controller, and repeatedly warps
//! the physical cursor back to an anchor so the local pointer appears locked.
//! The panic hotkey is checked on every key event, even outside remote mode.

#![allow(non_upper_case_globals)]

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::os::raw::{c_char, c_int};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use meshdesk_proto::{DisplayRect, InputEvent, LogicalKey, ModifierMask, MouseButton};
use parking_lot::Mutex;

use crate::keymap::{
    logical_to_mac_keycode, mac_flags_to_modifiers, mac_keycode_to_logical, mac_modifier_flag,
    modifiers_to_mac_flags, CGEventFlags,
};
use crate::platform::{now_millis, CapturedInput, InputCapture, InputInjector};
use crate::remap::{hotkey_slot_from_key, is_panic_hotkey};

type CGEventRef = *mut c_void;
type CGEventTapProxy = *mut c_void;
type CFMachPortRef = *mut c_void;
type CFRunLoopSourceRef = *mut c_void;
type CFRunLoopRef = *mut c_void;
type CFStringRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFAllocatorRef = *mut c_void;
type CFTypeRef = *const c_void;
type CFIndex = isize;
type CGDirectDisplayID = u32;
type Boolean = u8;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

type CGEventTapCallBack = unsafe extern "C" fn(
    proxy: CGEventTapProxy,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef;

// Event types (CGEventType).
const kCGEventLeftMouseDown: u32 = 1;
const kCGEventLeftMouseUp: u32 = 2;
const kCGEventRightMouseDown: u32 = 3;
const kCGEventRightMouseUp: u32 = 4;
const kCGEventMouseMoved: u32 = 5;
const kCGEventLeftMouseDragged: u32 = 6;
const kCGEventRightMouseDragged: u32 = 7;
const kCGEventKeyDown: u32 = 10;
const kCGEventKeyUp: u32 = 11;
const kCGEventFlagsChanged: u32 = 12;
const kCGEventScrollWheel: u32 = 22;
const kCGEventOtherMouseDown: u32 = 25;
const kCGEventOtherMouseUp: u32 = 26;
const kCGEventOtherMouseDragged: u32 = 27;
const kCGEventTapDisabledByTimeout: u32 = 0xFFFF_FFFE;
const kCGEventTapDisabledByUserInput: u32 = 0xFFFF_FFFF;

// Tap placement/options.
const kCGHIDEventTap: u32 = 0;
const kCGHeadInsertEventTap: u32 = 0;
const kCGEventTapOptionDefault: u32 = 0;

// CGEventField values.
const kCGMouseEventButtonNumber: u32 = 3;
const kCGMouseEventDeltaX: u32 = 4;
const kCGMouseEventDeltaY: u32 = 5;
const kCGKeyboardEventKeycode: u32 = 9;
const kCGScrollWheelEventDeltaAxis1: u32 = 11;
const kCGScrollWheelEventDeltaAxis2: u32 = 12;
const kCGScrollWheelEventPointDeltaAxis1: u32 = 96;
const kCGScrollWheelEventPointDeltaAxis2: u32 = 97;
const kCGEventSourceUserData: u32 = 42;

const kCGScrollEventUnitPixel: u32 = 0;
const kCFStringEncodingUTF8: u32 = 0x0800_0100;
const kCFNumberSInt64Type: c_int = 4;
const kCGWindowListOptionOnScreenOnly: u32 = 1;
const kCGNullWindowID: u32 = 0;

/// Marker placed into events we inject so the tap ignores them.
const INJECT_MARKER: i64 = 0x4D45_5348; // "MESH"

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> Boolean;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> Boolean;
    static kAXTrustedCheckOptionPrompt: CFStringRef;

    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: Option<CGEventTapCallBack>,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: Boolean);

    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    fn CGEventGetFlags(event: CGEventRef) -> CGEventFlags;
    fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    fn CGEventCreate(source: *mut c_void) -> CGEventRef;
    fn CGEventCreateKeyboardEvent(
        source: *mut c_void,
        virtual_key: u16,
        key_down: Boolean,
    ) -> CGEventRef;
    fn CGEventCreateMouseEvent(
        source: *mut c_void,
        mouse_type: u32,
        mouse_cursor_position: CGPoint,
        mouse_button: u32,
    ) -> CGEventRef;
    fn CGEventCreateScrollWheelEvent(
        source: *mut c_void,
        units: u32,
        wheel_count: u32,
        ...
    ) -> CGEventRef;
    fn CGEventPost(tap: u32, event: CGEventRef);
    fn CGAssociateMouseAndMouseCursorPosition(connected: c_int) -> c_int;
    fn CGWarpMouseCursorPosition(new_cursor_position: CGPoint) -> c_int;

    fn CGMainDisplayID() -> CGDirectDisplayID;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGGetActiveDisplayList(
        max_displays: u32,
        active_displays: *mut CGDirectDisplayID,
        display_count: *mut u32,
    ) -> c_int;
    fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    fn CGDisplayPixelsWide(display: CGDirectDisplayID) -> usize;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFArrayRef;
    static kCGWindowOwnerName: CFStringRef;
    static kCGWindowLayer: CFStringRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(
        allocator: CFAllocatorRef,
        port: CFMachPortRef,
        order: CFIndex,
    ) -> CFRunLoopSourceRef;
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopRun();
    fn CFRunLoopStop(rl: CFRunLoopRef);
    fn CFRelease(cf: CFTypeRef);
    fn CFArrayGetCount(array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: CFIndex) -> *const c_void;
    fn CFDictionaryGetValue(dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> Boolean;
    fn CFNumberGetValue(number: *const c_void, the_type: c_int, value_ptr: *mut c_void) -> Boolean;
    static kCFRunLoopCommonModes: CFStringRef;
}

// ---------------------------------------------------------------------------
// Permissions / displays
// ---------------------------------------------------------------------------

/// `AXIsProcessTrusted()` — true when the host app has Accessibility access.
pub fn has_accessibility_permission() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Prompt macOS TCC for Accessibility access so this exact binary registers in Privacy & Security.
pub fn request_accessibility_permission() -> bool {
    unsafe {
        let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt.cast());
        let val = CFBoolean::true_value();
        let dict = CFDictionary::<CFString, CFBoolean>::from_CFType_pairs(&[(key, val)]);
        AXIsProcessTrustedWithOptions(dict.as_concrete_TypeRef().cast()) != 0
    }
}

/// Enumerate active displays via `CGGetActiveDisplayList` + `CGDisplayBounds`.
pub fn detect_displays() -> Vec<DisplayRect> {
    unsafe {
        let mut ids = [0u32; 16];
        let mut count: u32 = 0;
        let status = CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count);
        if status != 0 {
            return vec![default_display()];
        }
        let count = (count as usize).min(ids.len());
        let main_id = CGMainDisplayID();
        let mut out = Vec::with_capacity(count);
        for &id in ids.iter().take(count) {
            if id == 0 {
                continue;
            }
            let bounds = CGDisplayBounds(id);
            let width = bounds.size.width.round().max(1.0) as u32;
            let height = bounds.size.height.round().max(1.0) as u32;
            let pixels_wide = CGDisplayPixelsWide(id) as f32;
            let scale = if bounds.size.width > 0.0 {
                pixels_wide / bounds.size.width as f32
            } else {
                1.0
            };
            out.push(DisplayRect {
                id: format!("cg-{id}"),
                x: bounds.origin.x.round() as i32,
                y: bounds.origin.y.round() as i32,
                width,
                height,
                scale: if scale > 0.0 { scale } else { 1.0 },
                primary: id == main_id,
            });
        }
        if out.is_empty() {
            vec![default_display()]
        } else {
            out.sort_by_key(|d| !d.primary);
            out
        }
    }
}

fn default_display() -> DisplayRect {
    DisplayRect {
        id: "cg-main".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        scale: 1.0,
        primary: true,
    }
}

fn virtual_bounds() -> CGRect {
    let displays = detect_displays();
    if displays.is_empty() {
        return CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: 1920.0,
                height: 1080.0,
            },
        };
    }
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    for d in &displays {
        min_x = min_x.min(d.x);
        min_y = min_y.min(d.y);
        max_x = max_x.max(d.x + d.width as i32);
        max_y = max_y.max(d.y + d.height as i32);
    }
    CGRect {
        origin: CGPoint {
            x: min_x as f64,
            y: min_y as f64,
        },
        size: CGSize {
            width: (max_x - min_x).max(1) as f64,
            height: (max_y - min_y).max(1) as f64,
        },
    }
}

// ---------------------------------------------------------------------------
// Foreground app
// ---------------------------------------------------------------------------

fn cfstring_to_string(string: CFStringRef) -> Option<String> {
    if string.is_null() {
        return None;
    }
    let mut buf = [0 as c_char; 512];
    let ok = unsafe {
        CFStringGetCString(
            string,
            buf.as_mut_ptr(),
            buf.len() as CFIndex,
            kCFStringEncodingUTF8,
        )
    };
    if ok == 0 {
        return None;
    }
    let cstr = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    cstr.to_str().ok().map(|s| s.to_string())
}

/// Frontmost window owner name using `CGWindowListCopyWindowInfo`.
pub fn foreground_app() -> Option<String> {
    unsafe {
        let array = CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID);
        if array.is_null() {
            return None;
        }
        let count = CFArrayGetCount(array);
        let mut result = None;
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(array, i) as CFDictionaryRef;
            if dict.is_null() {
                continue;
            }
            // Only normal application windows (window layer 0).
            let layer_ref = CFDictionaryGetValue(dict, kCGWindowLayer as *const c_void);
            if !layer_ref.is_null() {
                let mut layer: i64 = 0;
                let ok = CFNumberGetValue(
                    layer_ref,
                    kCFNumberSInt64Type,
                    &mut layer as *mut i64 as *mut c_void,
                );
                if ok != 0 && layer != 0 {
                    continue;
                }
            }
            let owner =
                CFDictionaryGetValue(dict, kCGWindowOwnerName as *const c_void) as CFStringRef;
            if let Some(name) = cfstring_to_string(owner) {
                if !name.is_empty() {
                    result = Some(name);
                    break;
                }
            }
        }
        CFRelease(array as CFTypeRef);
        result
    }
}

// ---------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------

struct CaptureState {
    callback: Mutex<Option<Box<dyn FnMut(CapturedInput) + Send>>>,
    remote: AtomicBool,
    running: AtomicBool,
    warping: AtomicBool,
    slot_mask: AtomicU16,
    run_loop: AtomicUsize,
    tap: AtomicUsize,
    anchor: Mutex<CGPoint>,
    last_location: Mutex<CGPoint>,
    modifier_down: Mutex<BTreeMap<u16, bool>>,
    app_cache: Mutex<Option<(Option<String>, Instant)>>,
    bounds_cache: Mutex<Option<(CGRect, Instant)>>,
}

impl CaptureState {
    fn new() -> Self {
        Self {
            callback: Mutex::new(None),
            remote: AtomicBool::new(false),
            running: AtomicBool::new(false),
            warping: AtomicBool::new(false),
            slot_mask: AtomicU16::new(0),
            run_loop: AtomicUsize::new(0),
            tap: AtomicUsize::new(0),
            anchor: Mutex::new(CGPoint::default()),
            last_location: Mutex::new(CGPoint::default()),
            modifier_down: Mutex::new(BTreeMap::new()),
            app_cache: Mutex::new(None),
            bounds_cache: Mutex::new(None),
        }
    }

    fn emit(&self, event: InputEvent, with_app: bool) {
        let app = if with_app {
            self.foreground_app_cached()
        } else {
            None
        };
        let input = CapturedInput {
            event,
            foreground_app: app,
            timestamp_ms: now_millis(),
            local_cursor: None,
        };
        if let Some(cb) = self.callback.lock().as_mut() {
            cb(input);
        }
    }

    fn emit_local_move(&self, x: i32, y: i32, dx: i32, dy: i32) {
        let input = CapturedInput::local_move(x, y, dx, dy);
        if let Some(cb) = self.callback.lock().as_mut() {
            cb(input);
        }
    }

    fn virtual_bounds_cached(&self) -> CGRect {
        let mut cache = self.bounds_cache.lock();
        if let Some((bounds, at)) = *cache {
            if at.elapsed() < Duration::from_secs(2) {
                return bounds;
            }
        }
        let bounds = virtual_bounds();
        *cache = Some((bounds, Instant::now()));
        bounds
    }

    fn foreground_app_cached(&self) -> Option<String> {
        let mut cache = self.app_cache.lock();
        let fresh = cache
            .as_ref()
            .map(|(_, at)| at.elapsed() < Duration::from_millis(400))
            .unwrap_or(false);
        if fresh {
            return cache.as_ref().and_then(|(app, _)| app.clone());
        }
        let app = foreground_app();
        *cache = Some((app.clone(), Instant::now()));
        app
    }

    fn warp_to_anchor(&self) {
        let anchor = *self.anchor.lock();
        self.warping.store(true, Ordering::SeqCst);
        unsafe {
            CGWarpMouseCursorPosition(anchor);
        }
        *self.last_location.lock() = anchor;
        self.warping.store(false, Ordering::SeqCst);
    }
}

impl Default for CaptureState {
    fn default() -> Self {
        Self::new()
    }
}

pub struct MacInputCapture {
    state: Arc<CaptureState>,
    raw_state: AtomicUsize,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl MacInputCapture {
    pub fn new() -> Result<Self> {
        // Creating the backend is cheap; permission is checked when the tap
        // is installed so the UI can display a precise error.
        Ok(Self {
            state: Arc::new(CaptureState::new()),
            raw_state: AtomicUsize::new(0),
            thread: Mutex::new(None),
        })
    }

    fn reclaim_raw_state(&self) {
        let raw = self.raw_state.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                drop(Arc::from_raw(raw as *const CaptureState));
            }
        }
    }
}

impl InputCapture for MacInputCapture {
    fn start(&self, cb: Box<dyn FnMut(CapturedInput) + Send>) -> Result<()> {
        if self.state.running.load(Ordering::SeqCst) {
            return Err(anyhow!("macOS input capture is already running"));
        }
        *self.state.callback.lock() = Some(cb);
        let (tx, rx) = mpsc::channel::<Result<()>>();
        let state = self.state.clone();
        let raw = Arc::as_ptr(&state) as usize;
        self.raw_state.store(raw, Ordering::SeqCst);

        let handle = thread::Builder::new()
            .name("meshdesk-mac-capture".to_string())
            .spawn(move || run_event_tap(state, tx))
            .map_err(|e| {
                self.reclaim_raw_state();
                anyhow!("failed to spawn macOS capture thread: {e}")
            })?;

        match rx.recv() {
            Ok(Ok(())) => {
                *self.thread.lock() = Some(handle);
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = handle.join();
                self.reclaim_raw_state();
                *self.state.callback.lock() = None;
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                self.reclaim_raw_state();
                *self.state.callback.lock() = None;
                Err(anyhow!(
                    "macOS capture thread exited before installing the event tap \
                     (Accessibility permission missing?)"
                ))
            }
        }
    }

    fn set_capture_remote(&self, active: bool) {
        self.state.remote.store(active, Ordering::SeqCst);
        if active {
            let center = {
                let bounds = virtual_bounds();
                CGPoint {
                    x: bounds.origin.x + bounds.size.width / 2.0,
                    y: bounds.origin.y + bounds.size.height / 2.0,
                }
            };
            *self.state.anchor.lock() = center;
            *self.state.last_location.lock() = center;
            unsafe {
                CGWarpMouseCursorPosition(center);
                CGAssociateMouseAndMouseCursorPosition(0);
            }
        } else {
            unsafe {
                CGAssociateMouseAndMouseCursorPosition(1);
            }
        }
    }

    fn set_hotkey_slot_mask(&self, mask: u16) {
        self.state.slot_mask.store(mask, Ordering::Relaxed);
    }

    fn set_local_cursor_pos(&self, x: i32, y: i32) {
        let pt = CGPoint {
            x: x as f64,
            y: y as f64,
        };
        self.state.warping.store(true, Ordering::SeqCst);
        unsafe {
            CGWarpMouseCursorPosition(pt);
        }
        *self.state.last_location.lock() = pt;
        self.state.warping.store(false, Ordering::SeqCst);
    }

    fn stop(&self) {
        self.state.running.store(false, Ordering::SeqCst);
        let rl = self.state.run_loop.load(Ordering::SeqCst) as CFRunLoopRef;
        if !rl.is_null() {
            unsafe {
                CFRunLoopStop(rl);
            }
        }
        if let Some(handle) = self.thread.lock().take() {
            let _ = handle.join();
        }
        if self.state.remote.swap(false, Ordering::SeqCst) {
            unsafe {
                CGAssociateMouseAndMouseCursorPosition(1);
            }
        }
        *self.state.callback.lock() = None;
        self.reclaim_raw_state();
    }

    fn is_running(&self) -> bool {
        self.state.running.load(Ordering::SeqCst)
    }

    fn is_remote_active(&self) -> bool {
        self.state.remote.load(Ordering::SeqCst)
    }
}

impl Drop for MacInputCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_event_tap(state: Arc<CaptureState>, tx: mpsc::Sender<Result<()>>) {
    unsafe {
        let mut mask: u64 = 0;
        for event_type in [
            kCGEventLeftMouseDown,
            kCGEventLeftMouseUp,
            kCGEventRightMouseDown,
            kCGEventRightMouseUp,
            kCGEventMouseMoved,
            kCGEventLeftMouseDragged,
            kCGEventRightMouseDragged,
            kCGEventKeyDown,
            kCGEventKeyUp,
            kCGEventFlagsChanged,
            kCGEventScrollWheel,
            kCGEventOtherMouseDown,
            kCGEventOtherMouseUp,
            kCGEventOtherMouseDragged,
        ] {
            mask |= 1u64 << event_type;
        }

        let user_info = Arc::as_ptr(&state) as *mut c_void;
        let tap = CGEventTapCreate(
            kCGHIDEventTap,
            kCGHeadInsertEventTap,
            kCGEventTapOptionDefault,
            mask,
            Some(event_tap_callback),
            user_info,
        );
        if tap.is_null() {
            let _ = tx.send(Err(anyhow!(
                "CGEventTapCreate failed; grant Accessibility permission in \
                 System Settings > Privacy & Security > Accessibility"
            )));
            return;
        }

        let source = CFMachPortCreateRunLoopSource(ptr::null_mut(), tap, 0);
        if source.is_null() {
            CFRelease(tap as CFTypeRef);
            let _ = tx.send(Err(anyhow!("CFMachPortCreateRunLoopSource failed")));
            return;
        }

        let rl = CFRunLoopGetCurrent();
        CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, 1);
        state.run_loop.store(rl as usize, Ordering::SeqCst);
        state.tap.store(tap as usize, Ordering::SeqCst);
        state.running.store(true, Ordering::SeqCst);
        let _ = tx.send(Ok(()));

        CFRunLoopRun();

        CGEventTapEnable(tap, 0);
        CFRelease(source as CFTypeRef);
        CFRelease(tap as CFTypeRef);
        state.run_loop.store(0, Ordering::SeqCst);
        state.tap.store(0, Ordering::SeqCst);
        state.running.store(false, Ordering::SeqCst);
    }
}

unsafe extern "C" fn event_tap_callback(
    _proxy: CGEventTapProxy,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef {
    if event.is_null() || user_info.is_null() {
        return event;
    }
    let state = unsafe { &*(user_info as *const CaptureState) };

    if event_type == kCGEventTapDisabledByTimeout || event_type == kCGEventTapDisabledByUserInput {
        let tap = state.tap.load(Ordering::SeqCst) as CFMachPortRef;
        if !tap.is_null() {
            unsafe {
                CGEventTapEnable(tap, 1);
            }
        }
        return event;
    }

    // Ignore synthetic events we posted ourselves.
    let user_data = unsafe { CGEventGetIntegerValueField(event, kCGEventSourceUserData) };
    if user_data == INJECT_MARKER {
        return event;
    }

    // A warp may synchronously generate another move; swallow it while the
    // lock anchor is being restored.
    if state.warping.load(Ordering::SeqCst)
        && matches!(
            event_type,
            kCGEventMouseMoved
                | kCGEventLeftMouseDragged
                | kCGEventRightMouseDragged
                | kCGEventOtherMouseDragged
        )
    {
        return ptr::null_mut();
    }

    let flags = unsafe { CGEventGetFlags(event) };
    let mods = mac_flags_to_modifiers(flags);

    // Panic hotkey must work even before remote mode is entered.
    let keycode = unsafe { CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) } as u16;
    let logical = mac_keycode_to_logical(keycode);
    if event_type == kCGEventKeyDown {
        if let Some(key) = logical {
            if is_panic_hotkey(key, mods) {
                state.remote.store(false, Ordering::SeqCst);
                unsafe {
                    CGAssociateMouseAndMouseCursorPosition(1);
                }
                state.emit(InputEvent::ReleaseAll, false);
                state.emit(InputEvent::LeaveFocus, false);
                return ptr::null_mut();
            }
            if let Some(slot) = hotkey_slot_from_key(key, mods) {
                if (state.slot_mask.load(Ordering::Relaxed) & (1u16 << slot)) != 0 {
                    state.emit(InputEvent::Key { key, down: true, mods }, false);
                    return ptr::null_mut();
                }
            }
        }
    }

    if !state.remote.load(Ordering::SeqCst) {
        // Check outer screen edges in local mode for seamless cursor crossing,
        // while keeping native local cursor movement untouched.
        if matches!(
            event_type,
            kCGEventMouseMoved
                | kCGEventLeftMouseDragged
                | kCGEventRightMouseDragged
                | kCGEventOtherMouseDragged
        ) {
            let loc = unsafe { CGEventGetLocation(event) };
            let bounds = state.virtual_bounds_cached();
            let near_edge = loc.x <= bounds.origin.x + 5.0
                || loc.x >= bounds.origin.x + bounds.size.width - 6.0
                || loc.y <= bounds.origin.y + 5.0
                || loc.y >= bounds.origin.y + bounds.size.height - 6.0;
            if near_edge {
                let dx = unsafe { CGEventGetIntegerValueField(event, kCGMouseEventDeltaX) } as i32;
                let dy = unsafe { CGEventGetIntegerValueField(event, kCGMouseEventDeltaY) } as i32;
                if dx != 0 || dy != 0 {
                    state.emit_local_move(loc.x.round() as i32, loc.y.round() as i32, dx, dy);
                }
            }
        }
        return event;
    }

    match event_type {
        kCGEventMouseMoved
        | kCGEventLeftMouseDragged
        | kCGEventRightMouseDragged
        | kCGEventOtherMouseDragged => {
            let mut dx = unsafe { CGEventGetIntegerValueField(event, kCGMouseEventDeltaX) } as i32;
            let mut dy = unsafe { CGEventGetIntegerValueField(event, kCGMouseEventDeltaY) } as i32;
            if dx == 0 && dy == 0 {
                let loc = unsafe { CGEventGetLocation(event) };
                let last = *state.last_location.lock();
                dx = (loc.x - last.x).round() as i32;
                dy = (loc.y - last.y).round() as i32;
            }
            state.warp_to_anchor();
            if dx != 0 || dy != 0 {
                state.emit(InputEvent::MouseMoveRel { dx, dy }, false);
            }
            ptr::null_mut()
        }
        kCGEventScrollWheel => {
            let point_dy =
                unsafe { CGEventGetIntegerValueField(event, kCGScrollWheelEventPointDeltaAxis1) }
                    as i32;
            let point_dx =
                unsafe { CGEventGetIntegerValueField(event, kCGScrollWheelEventPointDeltaAxis2) }
                    as i32;
            let dy = if point_dy != 0 {
                point_dy
            } else {
                (unsafe { CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis1) })
                    as i32
            };
            let dx = if point_dx != 0 {
                point_dx
            } else {
                (unsafe { CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis2) })
                    as i32
            };
            if dx != 0 || dy != 0 {
                state.emit(InputEvent::MouseScroll { dx, dy }, false);
            }
            ptr::null_mut()
        }
        kCGEventLeftMouseDown
        | kCGEventLeftMouseUp
        | kCGEventRightMouseDown
        | kCGEventRightMouseUp
        | kCGEventOtherMouseDown
        | kCGEventOtherMouseUp => {
            let down = matches!(
                event_type,
                kCGEventLeftMouseDown | kCGEventRightMouseDown | kCGEventOtherMouseDown
            );
            let button_number =
                unsafe { CGEventGetIntegerValueField(event, kCGMouseEventButtonNumber) } as u8;
            let button = match button_number {
                0 => MouseButton::Left,
                1 => MouseButton::Right,
                2 => MouseButton::Middle,
                3 => MouseButton::Back,
                _ => MouseButton::Forward,
            };
            state.emit(InputEvent::MouseButton { button, down }, false);
            ptr::null_mut()
        }
        kCGEventKeyDown | kCGEventKeyUp => match logical {
            Some(key) => {
                let down = event_type == kCGEventKeyDown;
                state.emit(InputEvent::Key { key, down, mods }, true);
                ptr::null_mut()
            }
            None => event,
        },
        kCGEventFlagsChanged => match logical {
            Some(key) => {
                let mut map = state.modifier_down.lock();
                let was_down = map.get(&keycode).copied().unwrap_or(false);
                let down = !was_down;
                map.insert(keycode, down);
                drop(map);
                state.emit(InputEvent::Key { key, down, mods }, true);
                ptr::null_mut()
            }
            None => event,
        },
        _ => event,
    }
}

// ---------------------------------------------------------------------------
// Injection
// ---------------------------------------------------------------------------

#[derive(Default)]
struct InjectorState {
    held: Mutex<BTreeMap<LogicalKey, ModifierMask>>,
}

pub struct MacInputInjector {
    state: InjectorState,
}

impl MacInputInjector {
    pub fn new() -> Result<Self> {
        Ok(Self {
            state: InjectorState::default(),
        })
    }

    fn current_location() -> CGPoint {
        unsafe {
            let event = CGEventCreate(ptr::null_mut());
            if event.is_null() {
                return CGPoint::default();
            }
            let loc = CGEventGetLocation(event);
            CFRelease(event as CFTypeRef);
            loc
        }
    }

    fn post(event: CGEventRef) {
        if event.is_null() {
            return;
        }
        unsafe {
            let _ = CGEventSetIntegerValueField(event, kCGEventSourceUserData, INJECT_MARKER);
            CGEventPost(kCGHIDEventTap, event);
            CFRelease(event as CFTypeRef);
        }
    }

    fn post_mouse_move(point: CGPoint, dx: i32, dy: i32) {
        unsafe {
            let event = CGEventCreateMouseEvent(ptr::null_mut(), kCGEventMouseMoved, point, 0);
            if event.is_null() {
                return;
            }
            let _ = CGEventSetIntegerValueField(event, kCGMouseEventDeltaX, dx as i64);
            let _ = CGEventSetIntegerValueField(event, kCGMouseEventDeltaY, dy as i64);
            CGWarpMouseCursorPosition(point);
            Self::post(event);
        }
    }

    fn inject_key(&self, key: LogicalKey, down: bool, mods: ModifierMask) {
        let Some(keycode) = logical_to_mac_keycode(key) else {
            tracing::warn!(?key, "no macOS key code for logical key; skipping");
            return;
        };
        if keycode >= 0xE000 {
            // Private logical-only keys (PrintScreen/ScrollLock/media) have no
            // injectable macOS equivalent.
            return;
        }
        let mut flags = modifiers_to_mac_flags(mods);
        if let Some(flag) = mac_modifier_flag(key) {
            if down {
                flags |= flag;
            } else {
                flags &= !flag;
            }
        }
        unsafe {
            let event = CGEventCreateKeyboardEvent(ptr::null_mut(), keycode, down as Boolean);
            if event.is_null() {
                return;
            }
            CGEventSetFlags(event, flags);
            Self::post(event);
        }
        let mut held = self.state.held.lock();
        if down {
            held.insert(key, mods);
        } else {
            held.remove(&key);
        }
    }

    fn inject_button(button: MouseButton, down: bool) {
        let (event_type, button_number) = match (button, down) {
            (MouseButton::Left, true) => (kCGEventLeftMouseDown, 0),
            (MouseButton::Left, false) => (kCGEventLeftMouseUp, 0),
            (MouseButton::Right, true) => (kCGEventRightMouseDown, 1),
            (MouseButton::Right, false) => (kCGEventRightMouseUp, 1),
            (MouseButton::Middle, true) => (kCGEventOtherMouseDown, 2),
            (MouseButton::Middle, false) => (kCGEventOtherMouseUp, 2),
            (MouseButton::Back, true) => (kCGEventOtherMouseDown, 3),
            (MouseButton::Back, false) => (kCGEventOtherMouseUp, 3),
            (MouseButton::Forward, true) => (kCGEventOtherMouseDown, 4),
            (MouseButton::Forward, false) => (kCGEventOtherMouseUp, 4),
        };
        unsafe {
            let loc = Self::current_location();
            let event = CGEventCreateMouseEvent(ptr::null_mut(), event_type, loc, button_number);
            if event.is_null() {
                return;
            }
            let _ =
                CGEventSetIntegerValueField(event, kCGMouseEventButtonNumber, button_number as i64);
            Self::post(event);
        }
    }
}

impl InputInjector for MacInputInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        match event {
            InputEvent::MouseMoveRel { dx, dy } => {
                let loc = Self::current_location();
                let point = CGPoint {
                    x: loc.x + *dx as f64,
                    y: loc.y + *dy as f64,
                };
                Self::post_mouse_move(point, *dx, *dy);
            }
            InputEvent::MouseMoveAbs { nx, ny } => {
                let bounds = virtual_bounds();
                let point = CGPoint {
                    x: bounds.origin.x + ((*nx).clamp(0.0, 1.0) as f64 * (bounds.size.width - 1.0)),
                    y: bounds.origin.y
                        + ((*ny).clamp(0.0, 1.0) as f64 * (bounds.size.height - 1.0)),
                };
                Self::post_mouse_move(point, 0, 0);
            }
            InputEvent::MouseButton { button, down } => {
                Self::inject_button(*button, *down);
            }
            InputEvent::MouseScroll { dx, dy } => unsafe {
                let event = CGEventCreateScrollWheelEvent(
                    ptr::null_mut(),
                    kCGScrollEventUnitPixel,
                    2,
                    *dy as c_int,
                    *dx as c_int,
                );
                Self::post(event);
            },
            InputEvent::Key { key, down, mods } => {
                self.inject_key(*key, *down, *mods);
            }
            InputEvent::ReleaseAll => {
                let held: Vec<(LogicalKey, ModifierMask)> = {
                    let mut h = self.state.held.lock();
                    let keys = h.iter().map(|(k, m)| (*k, *m)).collect();
                    h.clear();
                    keys
                };
                for (key, mods) in held.into_iter().rev() {
                    self.inject_key(key, false, mods);
                }
            }
            InputEvent::EnterEdge { .. } | InputEvent::LeaveFocus => {}
        }
        Ok(())
    }

    fn foreground_app(&self) -> Option<String> {
        foreground_app()
    }

    fn displays(&self) -> Vec<DisplayRect> {
        detect_displays()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_query_is_safe() {
        let _ = has_accessibility_permission();
    }

    #[test]
    fn display_enumeration_is_well_formed() {
        let displays = detect_displays();
        assert!(!displays.is_empty());
        for d in displays {
            assert!(d.width > 0);
            assert!(d.height > 0);
            assert!(d.scale > 0.0);
        }
    }

    #[test]
    fn foreground_lookup_is_safe() {
        let _ = foreground_app();
    }
}
