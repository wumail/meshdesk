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
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use meshdesk_proto::{DisplayRect, EdgeSide, InputEvent, LogicalKey, ModifierMask, MouseButton};
use parking_lot::Mutex;

use crate::keymap::{
    logical_to_mac_keycode, mac_flags_to_modifiers, mac_keycode_to_logical, mac_modifier_flag,
    modifiers_to_mac_flags, CGEventFlags,
};
use crate::platform::{now_millis, CapturedInput, InputCapture, InputInjector};
use crate::remap::{hotkey_slot_from_key, is_panic_hotkey};

type CGEventRef = *mut c_void;
type CGEventSourceRef = *mut c_void;
type CGEventTapProxy = *mut c_void;
type CFMachPortRef = *mut c_void;
type CFRunLoopSourceRef = *mut c_void;
type CFRunLoopRef = *mut c_void;
type CFStringRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDataRef = *const c_void;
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
const kCGEventRotate: u32 = 18;
const kCGEventBeginGesture: u32 = 19;
const kCGEventEndGesture: u32 = 20;
const kCGEventScrollWheel: u32 = 22;
const kCGEventOtherMouseDown: u32 = 25;
const kCGEventOtherMouseUp: u32 = 26;
const kCGEventOtherMouseDragged: u32 = 27;
const kCGEventGesture: u32 = 29;
const kCGEventMagnify: u32 = 30;
const kCGEventSwipe: u32 = 31;
const kCGEventSmartMagnify: u32 = 32;
const kCGEventQuickLook: u32 = 33;
const kCGEventPressure: u32 = 34;
const kCGEventTapDisabledByTimeout: u32 = 0xFFFF_FFFE;
const kCGEventTapDisabledByUserInput: u32 = 0xFFFF_FFFF;

// Tap placement/options.
const kCGHIDEventTap: u32 = 0;
const kCGHeadInsertEventTap: u32 = 0;
const kCGEventTapOptionDefault: u32 = 0;

// CGEventField values.
const kCGMouseEventClickState: u32 = 1;
const kCGMouseEventButtonNumber: u32 = 3;
const kCGMouseEventDeltaX: u32 = 4;
const kCGMouseEventDeltaY: u32 = 5;
const kCGKeyboardEventKeycode: u32 = 9;
const kCGScrollWheelEventDeltaAxis1: u32 = 11;
const kCGScrollWheelEventDeltaAxis2: u32 = 12;
const kCGEventTargetProcessSerialNumber: u32 = 39;
const kCGEventTargetUnixProcessID: u32 = 40;
const kCGEventSourceUserData: u32 = 42;
const kCGScrollWheelEventIsContinuous: u32 = 88;
const kCGMouseEventWindowUnderMousePointer: u32 = 91;
const kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent: u32 = 92;
const kCGScrollWheelEventPointDeltaAxis1: u32 = 96;
const kCGScrollWheelEventPointDeltaAxis2: u32 = 97;
const kCGScrollWheelEventScrollPhase: u32 = 99;
const kCGScrollWheelEventMomentumPhase: u32 = 123;

const MAX_MAC_RAW_EVENT_BYTES: usize = 64 * 1024;
const CLOCK_UPTIME_RAW: c_int = 8;

const kCGScrollEventUnitPixel: u32 = 0;
const kCGScrollEventUnitLine: u32 = 1;
const kCGEventSourceStateHIDSystemState: i32 = 1;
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
    fn CGEventSetLocation(event: CGEventRef, location: CGPoint);
    fn CGEventGetType(event: CGEventRef) -> u32;
    fn CGEventGetTimestamp(event: CGEventRef) -> u64;
    fn CGEventSetTimestamp(event: CGEventRef, timestamp: u64);
    fn CGEventCreate(source: *mut c_void) -> CGEventRef;
    fn CGEventCreateData(allocator: CFAllocatorRef, event: CGEventRef) -> CFDataRef;
    fn CGEventCreateFromData(allocator: CFAllocatorRef, data: CFDataRef) -> CGEventRef;
    fn CGEventSourceCreate(state_id: i32) -> CGEventSourceRef;
    fn CGEventSourceSetLocalEventsSuppressionInterval(source: CGEventSourceRef, seconds: f64);
    fn CGEventSetType(event: CGEventRef, event_type: u32);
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
    fn CGEventCreateScrollWheelEvent2(
        source: *mut c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CGEventRef;
    fn CGEventPost(tap: u32, event: CGEventRef);
    fn CGAssociateMouseAndMouseCursorPosition(connected: c_int) -> c_int;
    fn CGWarpMouseCursorPosition(new_cursor_position: CGPoint) -> c_int;
    fn CGSetLocalEventsSuppressionInterval(seconds: f64) -> c_int;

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
    fn CGDisplayHideCursor(display: CGDirectDisplayID) -> c_int;
    fn CGDisplayShowCursor(display: CGDirectDisplayID) -> c_int;
    fn CGSMainConnectionID() -> u32;
    fn CGSSetConnectionProperty(
        cid: u32,
        target_cid: u32,
        key: CFStringRef,
        value: CFTypeRef,
    ) -> c_int;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFArrayRef;
    static kCGWindowOwnerName: CFStringRef;
    static kCGWindowLayer: CFStringRef;
}

fn enable_background_cursor_control() {
    unsafe {
        let key = CFString::new("SetsCursorInBackground");
        let val = CFBoolean::true_value();
        let cid = CGSMainConnectionID();
        let _ = CGSSetConnectionProperty(
            cid,
            cid,
            key.as_concrete_TypeRef().cast(),
            val.as_CFTypeRef(),
        );
        let _ = CGSetLocalEventsSuppressionInterval(0.0);
    }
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
    fn CFDataCreate(allocator: CFAllocatorRef, bytes: *const u8, length: CFIndex) -> CFDataRef;
    fn CFDataGetLength(the_data: CFDataRef) -> CFIndex;
    fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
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

extern "C" {
    fn clock_gettime_nsec_np(clock_id: c_int) -> u64;
}

fn uptime_ns() -> u64 {
    unsafe { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
}

fn is_mac_gesture_event_type(event_type: u32) -> bool {
    matches!(
        event_type,
        kCGEventRotate
            | kCGEventBeginGesture
            | kCGEventEndGesture
            | kCGEventGesture
            | kCGEventMagnify
            | kCGEventSwipe
            | kCGEventSmartMagnify
            | kCGEventQuickLook
            | kCGEventPressure
    )
}

fn is_allowed_mac_raw_event_type(event_type: u32) -> bool {
    event_type == kCGEventScrollWheel || is_mac_gesture_event_type(event_type)
}

fn serialize_cg_event(event: CGEventRef) -> Option<String> {
    if event.is_null() {
        return None;
    }
    unsafe {
        let cf_data = CGEventCreateData(ptr::null_mut(), event);
        if cf_data.is_null() {
            return None;
        }
        let len = CFDataGetLength(cf_data);
        let bytes_ptr = CFDataGetBytePtr(cf_data);
        let encoded = if len > 0 && (len as usize) <= MAX_MAC_RAW_EVENT_BYTES && !bytes_ptr.is_null()
        {
            let slice = std::slice::from_raw_parts(bytes_ptr, len as usize);
            Some(BASE64_STANDARD.encode(slice))
        } else {
            None
        };
        CFRelease(cf_data as CFTypeRef);
        encoded
    }
}

fn deserialize_mac_raw_event(expected_type: u32, data_base64: &str) -> Option<CGEventRef> {
    if !is_allowed_mac_raw_event_type(expected_type)
        || data_base64.is_empty()
        || data_base64.len() > MAX_MAC_RAW_EVENT_BYTES * 2
    {
        return None;
    }
    let bytes = BASE64_STANDARD.decode(data_base64).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_MAC_RAW_EVENT_BYTES {
        return None;
    }
    unsafe {
        let cf_data = CFDataCreate(ptr::null_mut(), bytes.as_ptr(), bytes.len() as CFIndex);
        if cf_data.is_null() {
            return None;
        }
        let event = CGEventCreateFromData(ptr::null_mut(), cf_data);
        CFRelease(cf_data as CFTypeRef);
        if event.is_null() {
            return None;
        }
        let actual_type = CGEventGetType(event);
        if actual_type != expected_type || !is_allowed_mac_raw_event_type(actual_type) {
            CFRelease(event as CFTypeRef);
            return None;
        }
        Some(event)
    }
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
    mac_raw_gestures: AtomicBool,
    mac_raw_scroll: AtomicBool,
    running: AtomicBool,
    warping: AtomicBool,
    slot_mask: AtomicU16,
    run_loop: AtomicUsize,
    tap: AtomicUsize,
    last_location: Mutex<CGPoint>,
    cursor_hidden: AtomicBool,
    park_point: Mutex<CGPoint>,
    last_park_reassert: Mutex<Instant>,
    modifier_down: Mutex<BTreeMap<u16, bool>>,
    esc_taps: Mutex<Vec<Instant>>,
    app_cache: Mutex<Option<(Option<String>, Instant)>>,
    bounds_cache: Mutex<Option<(CGRect, Instant)>>,
}

impl CaptureState {
    fn new() -> Self {
        Self {
            callback: Mutex::new(None),
            remote: AtomicBool::new(false),
            mac_raw_gestures: AtomicBool::new(false),
            mac_raw_scroll: AtomicBool::new(false),
            running: AtomicBool::new(false),
            warping: AtomicBool::new(false),
            slot_mask: AtomicU16::new(0),
            run_loop: AtomicUsize::new(0),
            tap: AtomicUsize::new(0),
            last_location: Mutex::new(CGPoint::default()),
            cursor_hidden: AtomicBool::new(false),
            park_point: Mutex::new(CGPoint::default()),
            last_park_reassert: Mutex::new(Instant::now()),
            modifier_down: Mutex::new(BTreeMap::new()),
            esc_taps: Mutex::new(Vec::with_capacity(4)),
            app_cache: Mutex::new(None),
            bounds_cache: Mutex::new(None),
        }
    }

    fn hide_cursor_if_needed(&self) {
        if !self.cursor_hidden.swap(true, Ordering::SeqCst) {
            unsafe {
                let _ = CGDisplayHideCursor(CGMainDisplayID());
            }
        }
    }

    fn show_cursor_if_needed(&self) {
        if self.cursor_hidden.swap(false, Ordering::SeqCst) {
            unsafe {
                let _ = CGDisplayShowCursor(CGMainDisplayID());
            }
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

    fn record_esc_tap(&self) -> bool {
        let now = Instant::now();
        let mut taps = self.esc_taps.lock();
        taps.retain(|t| now.duration_since(*t) <= Duration::from_millis(700));
        taps.push(now);
        if taps.len() >= 3 {
            taps.clear();
            true
        } else {
            false
        }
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
        let prev = self.state.remote.swap(active, Ordering::SeqCst);
        if prev == active {
            return;
        }
        self.state.modifier_down.lock().clear();
        self.state.esc_taps.lock().clear();
        if active {
            enable_background_cursor_control();
            let park = MacInputInjector::current_location();
            *self.state.park_point.lock() = park;
            *self.state.last_park_reassert.lock() = Instant::now();
            self.state.hide_cursor_if_needed();
            unsafe {
                CGAssociateMouseAndMouseCursorPosition(0);
            }
        } else {
            unsafe {
                CGAssociateMouseAndMouseCursorPosition(1);
            }
            self.state.show_cursor_if_needed();
        }
    }

    fn set_hotkey_slot_mask(&self, mask: u16) {
        self.state.slot_mask.store(mask, Ordering::Relaxed);
    }

    fn set_mac_raw_passthrough(&self, gestures: bool, raw_continuous_scroll: bool) {
        self.state
            .mac_raw_gestures
            .store(gestures, Ordering::Relaxed);
        self.state
            .mac_raw_scroll
            .store(raw_continuous_scroll, Ordering::Relaxed);
    }

    fn set_local_cursor_pos(&self, x: i32, y: i32) {
        let pt = CGPoint {
            x: x as f64,
            y: y as f64,
        };
        self.state.warping.store(true, Ordering::SeqCst);
        unsafe {
            let _ = CGSetLocalEventsSuppressionInterval(0.0);
            CGWarpMouseCursorPosition(pt);
            CGAssociateMouseAndMouseCursorPosition(1);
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
        let _ = self.state.remote.swap(false, Ordering::SeqCst);
        self.state.mac_raw_gestures.store(false, Ordering::Relaxed);
        self.state.mac_raw_scroll.store(false, Ordering::Relaxed);
        unsafe {
            CGAssociateMouseAndMouseCursorPosition(1);
        }
        self.state.show_cursor_if_needed();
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
            kCGEventRotate,
            kCGEventBeginGesture,
            kCGEventEndGesture,
            kCGEventScrollWheel,
            kCGEventOtherMouseDown,
            kCGEventOtherMouseUp,
            kCGEventOtherMouseDragged,
            kCGEventGesture,
            kCGEventMagnify,
            kCGEventSwipe,
            kCGEventSmartMagnify,
            kCGEventQuickLook,
            kCGEventPressure,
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

    // Panic hotkey and focus-slot hotkeys must work even before remote mode is entered.
    if event_type == kCGEventKeyDown {
        let flags = unsafe { CGEventGetFlags(event) };
        let mods = mac_flags_to_modifiers(flags);
        let keycode = unsafe { CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) } as u16;
        if let Some(key) = mac_keycode_to_logical(keycode) {
            if is_panic_hotkey(key, mods) {
                state.remote.store(false, Ordering::SeqCst);
                state.mac_raw_gestures.store(false, Ordering::Relaxed);
                state.mac_raw_scroll.store(false, Ordering::Relaxed);
                unsafe {
                    CGAssociateMouseAndMouseCursorPosition(1);
                }
                state.show_cursor_if_needed();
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
            let dx = unsafe { CGEventGetIntegerValueField(event, kCGMouseEventDeltaX) } as i32;
            let dy = unsafe { CGEventGetIntegerValueField(event, kCGMouseEventDeltaY) } as i32;
            if dx != 0 || dy != 0 {
                state.emit(InputEvent::MouseMoveRel { dx, dy }, false);
            }
            let park = *state.park_point.lock();
            let loc = unsafe { CGEventGetLocation(event) };
            if (loc.x - park.x).abs() > 8.0 || (loc.y - park.y).abs() > 8.0 {
                let mut last = state.last_park_reassert.lock();
                if last.elapsed() >= Duration::from_millis(40) {
                    *last = Instant::now();
                    drop(last);
                    state.warping.store(true, Ordering::SeqCst);
                    unsafe {
                        CGWarpMouseCursorPosition(park);
                        CGAssociateMouseAndMouseCursorPosition(0);
                    }
                    state.warping.store(false, Ordering::SeqCst);
                }
            }
            ptr::null_mut()
        }
        kCGEventScrollWheel => {
            let is_continuous = unsafe {
                CGEventGetIntegerValueField(event, kCGScrollWheelEventIsContinuous)
            } != 0;
            let scroll_phase =
                unsafe { CGEventGetIntegerValueField(event, kCGScrollWheelEventScrollPhase) };
            let momentum_phase =
                unsafe { CGEventGetIntegerValueField(event, kCGScrollWheelEventMomentumPhase) };

            // For Mac-to-Mac continuous trackpad scrolling (including zero-delta
            // MayBegin/Began/Ended/Cancelled phase markers that drive two-finger
            // back/forward swipe and elastic rubber-banding), forward the full
            // CGEvent losslessly when scroll inversion is not requested.
            if state.mac_raw_scroll.load(Ordering::Relaxed)
                && (is_continuous || scroll_phase != 0 || momentum_phase != 0)
            {
                if let Some(data_base64) = serialize_cg_event(event) {
                    state.emit(
                        InputEvent::MacRawEvent {
                            event_type: kCGEventScrollWheel,
                            data_base64,
                        },
                        false,
                    );
                    return ptr::null_mut();
                }
            }

            let pt_dy = unsafe {
                CGEventGetIntegerValueField(event, kCGScrollWheelEventPointDeltaAxis1)
            } as i32;
            let pt_dx = unsafe {
                CGEventGetIntegerValueField(event, kCGScrollWheelEventPointDeltaAxis2)
            } as i32;
            let axis_dy =
                unsafe { CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis1) } as i32;
            let axis_dx =
                unsafe { CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis2) } as i32;

            // Canonical wire sign: dy > 0 scrolls up, dx > 0 scrolls right.
            // macOS Axis2 is positive-left, so negate it on capture and restore on inject.
            if is_continuous {
                let dx = (-pt_dx).clamp(-600, 600);
                let dy = pt_dy.clamp(-600, 600);
                if dx != 0 || dy != 0 {
                    state.emit(
                        InputEvent::MouseScroll {
                            dx,
                            dy,
                            pixel: true,
                        },
                        false,
                    );
                }
            } else if axis_dy != 0 || axis_dx != 0 {
                let dx = (-axis_dx).clamp(-24, 24);
                let dy = axis_dy.clamp(-24, 24);
                state.emit(
                    InputEvent::MouseScroll {
                        dx,
                        dy,
                        pixel: false,
                    },
                    false,
                );
            } else if pt_dy != 0 || pt_dx != 0 {
                let dx = (-pt_dx).clamp(-600, 600);
                let dy = pt_dy.clamp(-600, 600);
                state.emit(
                    InputEvent::MouseScroll {
                        dx,
                        dy,
                        pixel: true,
                    },
                    false,
                );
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
        kCGEventKeyDown | kCGEventKeyUp => {
            let flags = unsafe { CGEventGetFlags(event) };
            let mods = mac_flags_to_modifiers(flags);
            let keycode =
                unsafe { CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) } as u16;
            match mac_keycode_to_logical(keycode) {
                Some(key) => {
                    let down = event_type == kCGEventKeyDown;
                    if down
                        && key == LogicalKey::Escape
                        && mods.is_empty()
                        && state.record_esc_tap()
                    {
                        state.remote.store(false, Ordering::SeqCst);
                        state.mac_raw_gestures.store(false, Ordering::Relaxed);
                        state.mac_raw_scroll.store(false, Ordering::Relaxed);
                        unsafe {
                            CGAssociateMouseAndMouseCursorPosition(1);
                        }
                        state.show_cursor_if_needed();
                        state.emit(InputEvent::LeaveFocus, false);
                        return ptr::null_mut();
                    }
                    state.emit(InputEvent::Key { key, down, mods }, true);
                    ptr::null_mut()
                }
                None => event,
            }
        }
        kCGEventFlagsChanged => {
            let flags = unsafe { CGEventGetFlags(event) };
            let mods = mac_flags_to_modifiers(flags);
            let keycode =
                unsafe { CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) } as u16;
            match mac_keycode_to_logical(keycode) {
                Some(key) => {
                    let mut map = state.modifier_down.lock();
                    let was_down = map.get(&keycode).copied().unwrap_or(false);
                    let down = match mac_modifier_flag(key) {
                        Some(flag) => {
                            if (flags & flag) == 0 {
                                false
                            } else {
                                !was_down
                            }
                        }
                        None => !was_down,
                    };
                    map.insert(keycode, down);
                    drop(map);
                    state.emit(InputEvent::Key { key, down, mods }, true);
                    ptr::null_mut()
                }
                None => event,
            }
        }
        t if is_mac_gesture_event_type(t) => {
            if state.mac_raw_gestures.load(Ordering::Relaxed) {
                if let Some(data_base64) = serialize_cg_event(event) {
                    state.emit(
                        InputEvent::MacRawEvent {
                            event_type: t,
                            data_base64,
                        },
                        false,
                    );
                }
            }
            // Swallow local trackpad gestures while controlling a remote host so
            // multi-finger swipes/pinches do not misfire on the local Mac.
            ptr::null_mut()
        }
        _ => event,
    }
}

// ---------------------------------------------------------------------------
// Injection
// ---------------------------------------------------------------------------

#[derive(Default)]
struct ClickTracker {
    last_button: Option<MouseButton>,
    last_point: CGPoint,
    last_at: Option<Instant>,
    count: i64,
}

impl ClickTracker {
    fn next_click_state(&mut self, button: MouseButton, point: CGPoint, down: bool) -> i64 {
        let now = Instant::now();
        if down {
            let same_button = self.last_button == Some(button);
            let within_time = self
                .last_at
                .map(|t| now.duration_since(t) <= Duration::from_millis(500))
                .unwrap_or(false);
            let within_dist =
                (point.x - self.last_point.x).abs() <= 6.0 && (point.y - self.last_point.y).abs() <= 6.0;
            if same_button && within_time && within_dist {
                self.count = (self.count % 3) + 1;
            } else {
                self.count = 1;
            }
            self.last_button = Some(button);
            self.last_point = point;
            self.last_at = Some(now);
        }
        self.count.max(1)
    }
}

/// Maps sender uptime timestamps into the local Mac's `CLOCK_UPTIME_RAW`
/// domain while preserving exact inter-event hardware spacing across bursty
/// network arrivals so macOS gesture velocity & scroll inertia stay authentic.
#[derive(Default)]
struct TimestampMapper {
    anchor_remote: u64,
    anchor_local: u64,
    last_mapped: u64,
    last_at: Option<Instant>,
}

impl TimestampMapper {
    fn reset(&mut self) {
        self.anchor_remote = 0;
        self.anchor_local = 0;
        self.last_mapped = 0;
        self.last_at = None;
    }

    fn map(&mut self, remote_ts: u64, local_now: u64) -> u64 {
        let now = Instant::now();
        if remote_ts == 0 {
            self.reset();
            self.last_mapped = local_now;
            self.last_at = Some(now);
            return local_now;
        }
        let stale = self
            .last_at
            .map(|at| at.elapsed() > Duration::from_millis(400))
            .unwrap_or(true);
        if stale || self.anchor_remote == 0 || remote_ts < self.anchor_remote {
            self.anchor_remote = remote_ts;
            self.anchor_local = local_now;
            let mapped = local_now.max(self.last_mapped);
            self.last_mapped = mapped;
            self.last_at = Some(now);
            return mapped;
        }
        let delta = remote_ts.saturating_sub(self.anchor_remote);
        let candidate = self.anchor_local.saturating_add(delta);
        const MAX_BEHIND_NS: u64 = 80_000_000;
        let mapped = if candidate > local_now || candidate.saturating_add(MAX_BEHIND_NS) < local_now
        {
            // Re-anchor to the lower-latency path (or recover from long stall)
            // while never emitting future or backwards timestamps.
            self.anchor_remote = remote_ts;
            self.anchor_local = local_now;
            local_now.max(self.last_mapped)
        } else {
            candidate.max(self.last_mapped)
        };
        self.last_mapped = mapped;
        self.last_at = Some(now);
        mapped
    }
}

#[derive(Default)]
struct InjectorState {
    held: Mutex<BTreeMap<LogicalKey, ModifierMask>>,
    held_mods: Mutex<ModifierMask>,
    held_buttons: Mutex<u8>,
    last_cursor: Mutex<Option<(CGPoint, Instant)>>,
    click_tracker: Mutex<ClickTracker>,
    timestamp_mapper: Mutex<TimestampMapper>,
}

pub struct MacInputInjector {
    state: InjectorState,
    event_source: usize,
}

impl Drop for MacInputInjector {
    fn drop(&mut self) {
        if self.event_source != 0 {
            unsafe {
                CFRelease(self.event_source as CFTypeRef);
            }
        }
    }
}

impl MacInputInjector {
    pub fn new() -> Result<Self> {
        let source = unsafe {
            let src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
            if !src.is_null() {
                CGEventSourceSetLocalEventsSuppressionInterval(src, 0.0);
            }
            src as usize
        };
        Ok(Self {
            state: InjectorState::default(),
            event_source: source,
        })
    }

    fn source(&self) -> *mut c_void {
        self.event_source as *mut c_void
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

    fn next_move_point(&self, dx: i32, dy: i32) -> CGPoint {
        let base = {
            let guard = self.state.last_cursor.lock();
            match *guard {
                Some((pt, at)) if at.elapsed() < Duration::from_millis(180) => pt,
                _ => Self::current_location(),
            }
        };
        Self::clamp_point(
            CGPoint {
                x: base.x + dx as f64,
                y: base.y + dy as f64,
            },
            virtual_bounds(),
        )
    }

    fn active_cursor_point(&self) -> CGPoint {
        let guard = self.state.last_cursor.lock();
        match *guard {
            Some((pt, at)) if at.elapsed() < Duration::from_millis(250) => pt,
            _ => Self::current_location(),
        }
    }

    fn clamp_point(point: CGPoint, bounds: CGRect) -> CGPoint {
        let max_x = bounds.origin.x + (bounds.size.width - 1.0).max(0.0);
        let max_y = bounds.origin.y + (bounds.size.height - 1.0).max(0.0);
        CGPoint {
            x: point.x.clamp(bounds.origin.x, max_x),
            y: point.y.clamp(bounds.origin.y, max_y),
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

    fn warp_and_post_move(&self, point: CGPoint, dx: i32, dy: i32) {
        let buttons = *self.state.held_buttons.lock();
        let (event_type, button_number) = if buttons & (1 << 0) != 0 {
            (kCGEventLeftMouseDragged, 0)
        } else if buttons & (1 << 1) != 0 {
            (kCGEventRightMouseDragged, 1)
        } else if buttons & (1 << 2) != 0 {
            (kCGEventOtherMouseDragged, 2)
        } else if buttons & (1 << 3) != 0 {
            (kCGEventOtherMouseDragged, 3)
        } else if buttons & (1 << 4) != 0 {
            (kCGEventOtherMouseDragged, 4)
        } else {
            (kCGEventMouseMoved, 0)
        };
        *self.state.last_cursor.lock() = Some((point, Instant::now()));
        unsafe {
            CGWarpMouseCursorPosition(point);
            CGAssociateMouseAndMouseCursorPosition(1);
            let event = CGEventCreateMouseEvent(self.source(), event_type, point, button_number);
            if event.is_null() {
                return;
            }
            let _ = CGEventSetIntegerValueField(event, kCGMouseEventDeltaX, dx as i64);
            let _ = CGEventSetIntegerValueField(event, kCGMouseEventDeltaY, dy as i64);
            Self::post(event);
        }
    }

    fn update_held_mods(mods: &mut ModifierMask, key: LogicalKey, down: bool) {
        match key {
            LogicalKey::LeftCtrl | LogicalKey::RightCtrl => mods.ctrl = down,
            LogicalKey::LeftAlt | LogicalKey::RightAlt => mods.alt = down,
            LogicalKey::LeftShift | LogicalKey::RightShift => mods.shift = down,
            LogicalKey::LeftMeta | LogicalKey::RightMeta => mods.meta = down,
            _ => {}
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
        let is_modifier_key = mac_modifier_flag(key).is_some();
        let effective_mods = if is_modifier_key {
            let mut m = self.state.held_mods.lock();
            Self::update_held_mods(&mut m, key, down);
            let snapshot = *m;
            if down {
                ModifierMask {
                    ctrl: snapshot.ctrl || mods.ctrl,
                    alt: snapshot.alt || mods.alt,
                    shift: snapshot.shift || mods.shift,
                    meta: snapshot.meta || mods.meta,
                }
            } else {
                snapshot
            }
        } else {
            mods
        };
        let flags = modifiers_to_mac_flags(effective_mods);
        unsafe {
            let event = CGEventCreateKeyboardEvent(self.source(), keycode, down as Boolean);
            if event.is_null() {
                return;
            }
            if is_modifier_key {
                CGEventSetType(event, kCGEventFlagsChanged);
            }
            CGEventSetFlags(event, flags);
            Self::post(event);
        }
        let mut held = self.state.held.lock();
        if down {
            held.insert(key, effective_mods);
        } else {
            held.remove(&key);
        }
    }

    fn inject_button(&self, button: MouseButton, down: bool) {
        let (event_type, button_number, bit) = match (button, down) {
            (MouseButton::Left, true) => (kCGEventLeftMouseDown, 0u32, 0u8),
            (MouseButton::Left, false) => (kCGEventLeftMouseUp, 0, 0),
            (MouseButton::Right, true) => (kCGEventRightMouseDown, 1, 1),
            (MouseButton::Right, false) => (kCGEventRightMouseUp, 1, 1),
            (MouseButton::Middle, true) => (kCGEventOtherMouseDown, 2, 2),
            (MouseButton::Middle, false) => (kCGEventOtherMouseUp, 2, 2),
            (MouseButton::Back, true) => (kCGEventOtherMouseDown, 3, 3),
            (MouseButton::Back, false) => (kCGEventOtherMouseUp, 3, 3),
            (MouseButton::Forward, true) => (kCGEventOtherMouseDown, 4, 4),
            (MouseButton::Forward, false) => (kCGEventOtherMouseUp, 4, 4),
        };
        {
            let mut buttons = self.state.held_buttons.lock();
            if down {
                *buttons |= 1 << bit;
            } else {
                *buttons &= !(1 << bit);
            }
        }
        let loc = self.active_cursor_point();
        let click_state = self
            .state
            .click_tracker
            .lock()
            .next_click_state(button, loc, down);
        unsafe {
            let event = CGEventCreateMouseEvent(self.source(), event_type, loc, button_number);
            if event.is_null() {
                return;
            }
            let _ =
                CGEventSetIntegerValueField(event, kCGMouseEventButtonNumber, button_number as i64);
            let _ = CGEventSetIntegerValueField(event, kCGMouseEventClickState, click_state);
            Self::post(event);
        }
    }

    fn inject_mac_raw_event(&self, expected_type: u32, data_base64: &str) {
        let Some(event) = deserialize_mac_raw_event(expected_type, data_base64) else {
            tracing::debug!(
                event_type = expected_type,
                "ignoring invalid or unsupported macOS raw event payload"
            );
            return;
        };
        let loc = self.active_cursor_point();
        let now_ns = uptime_ns();
        unsafe {
            let remote_ts = CGEventGetTimestamp(event);
            let mapped_ts = self.state.timestamp_mapper.lock().map(remote_ts, now_ns);
            CGEventSetLocation(event, loc);
            CGEventSetTimestamp(event, mapped_ts);
            // Clear sender-local target/window routing fields so WindowServer
            // hit-tests cleanly against the receiving Mac's window at `loc`.
            CGEventSetIntegerValueField(event, kCGEventTargetProcessSerialNumber, 0);
            CGEventSetIntegerValueField(event, kCGEventTargetUnixProcessID, 0);
            CGEventSetIntegerValueField(event, kCGMouseEventWindowUnderMousePointer, 0);
            CGEventSetIntegerValueField(
                event,
                kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent,
                0,
            );
            Self::post(event);
        }
    }

    fn release_all_inputs(&self) {
        let held: Vec<(LogicalKey, ModifierMask)> = {
            let mut h = self.state.held.lock();
            let keys = h.iter().map(|(k, m)| (*k, *m)).collect();
            h.clear();
            keys
        };
        *self.state.held_mods.lock() = ModifierMask::EMPTY;
        for (key, mods) in held.into_iter().rev() {
            let mut cleared = mods;
            Self::update_held_mods(&mut cleared, key, false);
            self.inject_key(key, false, cleared);
        }
        let buttons = {
            let mut b = self.state.held_buttons.lock();
            let prev = *b;
            *b = 0;
            prev
        };
        for (bit, btn) in [
            (0u8, MouseButton::Left),
            (1, MouseButton::Right),
            (2, MouseButton::Middle),
            (3, MouseButton::Back),
            (4, MouseButton::Forward),
        ] {
            if buttons & (1 << bit) != 0 {
                self.inject_button(btn, false);
            }
        }
        *self.state.last_cursor.lock() = None;
        self.state.timestamp_mapper.lock().reset();
    }
}

impl InputInjector for MacInputInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        match event {
            InputEvent::MouseMoveRel { dx, dy } => {
                let point = self.next_move_point(*dx, *dy);
                self.warp_and_post_move(point, *dx, *dy);
            }
            InputEvent::MouseMoveAbs { nx, ny } => {
                let bounds = virtual_bounds();
                let point = Self::clamp_point(
                    CGPoint {
                        x: bounds.origin.x
                            + ((*nx).clamp(0.0, 1.0) as f64 * (bounds.size.width - 1.0)),
                        y: bounds.origin.y
                            + ((*ny).clamp(0.0, 1.0) as f64 * (bounds.size.height - 1.0)),
                    },
                    bounds,
                );
                let (dx, dy) = {
                    let prev = self.state.last_cursor.lock();
                    match *prev {
                        Some((p, at)) if at.elapsed() < Duration::from_millis(250) => {
                            ((point.x - p.x).round() as i32, (point.y - p.y).round() as i32)
                        }
                        _ => (0, 0),
                    }
                };
                self.warp_and_post_move(point, dx, dy);
            }
            InputEvent::MouseButton { button, down } => {
                self.inject_button(*button, *down);
            }
            InputEvent::MouseScroll { dx, dy, pixel } => unsafe {
                let (units, sy, sx) = if *pixel {
                    (
                        kCGScrollEventUnitPixel,
                        (*dy).clamp(-600, 600),
                        dx.saturating_neg().clamp(-600, 600),
                    )
                } else {
                    (
                        kCGScrollEventUnitLine,
                        (*dy).clamp(-36, 36),
                        dx.saturating_neg().clamp(-36, 36),
                    )
                };
                if sy != 0 || sx != 0 {
                    let loc = self.active_cursor_point();
                    let event = CGEventCreateScrollWheelEvent2(
                        self.source(),
                        units,
                        2,
                        sy,
                        sx,
                        0,
                    );
                    if !event.is_null() {
                        CGEventSetLocation(event, loc);
                        Self::post(event);
                    }
                }
            },
            InputEvent::MacRawEvent {
                event_type,
                data_base64,
            } => {
                self.inject_mac_raw_event(*event_type, data_base64);
            }
            InputEvent::Key { key, down, mods } => {
                self.inject_key(*key, *down, *mods);
            }
            InputEvent::EnterEdge { edge, norm_pos } => {
                let bounds = virtual_bounds();
                let norm = (*norm_pos).clamp(0.0, 1.0) as f64;
                let inset: f64 = 12.0;
                let point = match edge {
                    EdgeSide::Left => CGPoint {
                        x: bounds.origin.x + inset.min((bounds.size.width - 1.0).max(0.0) / 2.0),
                        y: bounds.origin.y + norm * (bounds.size.height - 1.0).max(0.0),
                    },
                    EdgeSide::Right => CGPoint {
                        x: bounds.origin.x + (bounds.size.width - 1.0 - inset).max(0.0),
                        y: bounds.origin.y + norm * (bounds.size.height - 1.0).max(0.0),
                    },
                    EdgeSide::Top => CGPoint {
                        x: bounds.origin.x + norm * (bounds.size.width - 1.0).max(0.0),
                        y: bounds.origin.y + inset.min((bounds.size.height - 1.0).max(0.0) / 2.0),
                    },
                    EdgeSide::Bottom => CGPoint {
                        x: bounds.origin.x + norm * (bounds.size.width - 1.0).max(0.0),
                        y: bounds.origin.y + (bounds.size.height - 1.0 - inset).max(0.0),
                    },
                };
                self.warp_and_post_move(Self::clamp_point(point, bounds), 0, 0);
            }
            InputEvent::ReleaseAll | InputEvent::LeaveFocus => {
                self.release_all_inputs();
            }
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

    #[test]
    fn scroll_wheel_event2_preserves_pixel_and_line_axes() {
        unsafe {
            let src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
            let pixel_ev =
                CGEventCreateScrollWheelEvent2(src, kCGScrollEventUnitPixel, 2, -14, 6, 0);
            assert!(!pixel_ev.is_null());
            assert_eq!(
                CGEventGetIntegerValueField(pixel_ev, kCGScrollWheelEventIsContinuous),
                1
            );
            assert_eq!(
                CGEventGetIntegerValueField(pixel_ev, kCGScrollWheelEventPointDeltaAxis1),
                -14
            );
            assert_eq!(
                CGEventGetIntegerValueField(pixel_ev, kCGScrollWheelEventPointDeltaAxis2),
                6
            );
            CFRelease(pixel_ev as CFTypeRef);

            let line_ev =
                CGEventCreateScrollWheelEvent2(src, kCGScrollEventUnitLine, 2, -3, 2, 0);
            assert!(!line_ev.is_null());
            assert_eq!(
                CGEventGetIntegerValueField(line_ev, kCGScrollWheelEventIsContinuous),
                0
            );
            assert_eq!(
                CGEventGetIntegerValueField(line_ev, kCGScrollWheelEventDeltaAxis1),
                -3
            );
            assert_eq!(
                CGEventGetIntegerValueField(line_ev, kCGScrollWheelEventDeltaAxis2),
                2
            );
            CFRelease(line_ev as CFTypeRef);

            if !src.is_null() {
                CFRelease(src as CFTypeRef);
            }
        }
    }

    #[test]
    fn mac_raw_event_round_trips_phased_scroll_and_gesture_events() {
        unsafe {
            let src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
            let scroll =
                CGEventCreateScrollWheelEvent2(src, kCGScrollEventUnitPixel, 2, -18, 9, 0);
            assert!(!scroll.is_null());
            CGEventSetIntegerValueField(scroll, kCGScrollWheelEventScrollPhase, 2);
            CGEventSetIntegerValueField(scroll, kCGScrollWheelEventMomentumPhase, 1);

            let encoded = serialize_cg_event(scroll).expect("serialize phased scroll");
            CFRelease(scroll as CFTypeRef);

            let rebuilt = deserialize_mac_raw_event(kCGEventScrollWheel, &encoded)
                .expect("deserialize phased scroll");
            assert_eq!(CGEventGetType(rebuilt), kCGEventScrollWheel);
            assert_eq!(
                CGEventGetIntegerValueField(rebuilt, kCGScrollWheelEventIsContinuous),
                1
            );
            assert_eq!(
                CGEventGetIntegerValueField(rebuilt, kCGScrollWheelEventPointDeltaAxis1),
                -18
            );
            assert_eq!(
                CGEventGetIntegerValueField(rebuilt, kCGScrollWheelEventPointDeltaAxis2),
                9
            );
            assert_eq!(
                CGEventGetIntegerValueField(rebuilt, kCGScrollWheelEventScrollPhase),
                2
            );
            assert_eq!(
                CGEventGetIntegerValueField(rebuilt, kCGScrollWheelEventMomentumPhase),
                1
            );
            CFRelease(rebuilt as CFTypeRef);

            // Type 29 (NSEventTypeGesture) round-trip preserves private gesture fields.
            let gesture = CGEventCreate(src);
            assert!(!gesture.is_null());
            CGEventSetType(gesture, kCGEventGesture);
            CGEventSetIntegerValueField(gesture, 55, kCGEventGesture as i64);
            CGEventSetIntegerValueField(gesture, 110, 8);
            let g_encoded = serialize_cg_event(gesture).expect("serialize gesture");
            CFRelease(gesture as CFTypeRef);

            let g_rebuilt =
                deserialize_mac_raw_event(kCGEventGesture, &g_encoded).expect("deserialize gesture");
            assert_eq!(CGEventGetType(g_rebuilt), kCGEventGesture);
            assert_eq!(CGEventGetIntegerValueField(g_rebuilt, 55), kCGEventGesture as i64);
            assert_eq!(CGEventGetIntegerValueField(g_rebuilt, 110), 8);
            CFRelease(g_rebuilt as CFTypeRef);

            // Disallowed event types (e.g. forged keyboard event) and type mismatches are rejected.
            assert!(deserialize_mac_raw_event(kCGEventMagnify, &g_encoded).is_none());
            let key_ev = CGEventCreateKeyboardEvent(src, 0, 1);
            let key_encoded = serialize_cg_event(key_ev).expect("serialize key");
            CFRelease(key_ev as CFTypeRef);
            assert!(deserialize_mac_raw_event(kCGEventKeyDown, &key_encoded).is_none());
            assert!(deserialize_mac_raw_event(kCGEventGesture, &key_encoded).is_none());

            if !src.is_null() {
                CFRelease(src as CFTypeRef);
            }
        }
    }

    #[test]
    fn timestamp_mapper_preserves_inter_event_spacing_across_bursts() {
        let mut mapper = TimestampMapper::default();
        // First event anchors remote clock (1_000_000_000) to local clock (5_000_000_000).
        let t1 = mapper.map(1_000_000_000, 5_000_000_000);
        assert_eq!(t1, 5_000_000_000);

        // Two events arrive batched 0.01ms apart locally, but were 8ms apart on the sender's trackpad.
        let t2 = mapper.map(1_008_000_000, 5_018_000_000);
        let t3 = mapper.map(1_016_000_000, 5_018_010_000);
        assert_eq!(t2 - t1, 8_000_000);
        assert_eq!(t3 - t2, 8_000_000);
        assert!(t3 <= 5_018_010_000);

        // If a packet arrives faster than the initial anchor, it clamps & re-anchors monotonically.
        let t4 = mapper.map(1_024_000_000, 5_020_000_000);
        assert_eq!(t4, 5_020_000_000);
        assert!(t4 >= t3);
    }
}
