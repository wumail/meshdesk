//! Windows backend: low-level `WH_KEYBOARD_LL` / `WH_MOUSE_LL` hooks on a
//! dedicated message-loop thread, with `SendInput` injection.
//!
//! Both hooks run on the same thread that installs them. `stop` posts
//! `WM_QUIT` to that thread (`PostThreadMessageW`) so the loop exits and the
//! hooks are removed on the owning thread.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU16, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use meshdesk_proto::{DisplayRect, EdgeSide, InputEvent, LogicalKey, ModifierMask, MouseButton};
use parking_lot::Mutex;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, FindWindowW, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetSystemMetrics, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW,
    SendMessageTimeoutW, SetCursorPos, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLMHF_INJECTED, MONITORINFOF_PRIMARY, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, SMTO_NORMAL, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNORMAL, WHEEL_DELTA, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WM_COPYDATA, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1,
};

use crate::keymap::{logical_to_win, win_translate, WinKeyCode};
use crate::platform::{now_millis, CapturedInput, InputCapture, InputInjector};
use crate::remap::{hotkey_slot_from_key, is_panic_hotkey};

const INJECT_MARKER: usize = 0x4D45_5348; // "MESH"
const LLKHF_INJECTED_BIT: u32 = LLKHF_INJECTED;

static CAPTURE_STATE: AtomicPtr<WindowsCaptureState> = AtomicPtr::new(ptr::null_mut());

// Declared directly to avoid needing the LibraryLoader feature for a single
// stable kernel32 export.
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> HMODULE;
}

// ---------------------------------------------------------------------------
// Elevation / displays / foreground app
// ---------------------------------------------------------------------------

/// `OpenProcessToken` + `GetTokenInformation(TokenElevation)`.
pub fn is_elevated() -> bool {
    is_process_elevated(unsafe { GetCurrentProcess() })
}

fn is_process_elevated(process: HANDLE) -> bool {
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation: TOKEN_ELEVATION = zeroed();
        let mut returned: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut TOKEN_ELEVATION as *mut c_void,
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

fn to_wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Relaunch the current Windows executable with an elevated UAC token.
pub fn relaunch_as_admin() -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| anyhow!("无法定位当前程序路径: {e}"))?;
    let exe_str = exe.to_string_lossy();
    let op = to_wide_null("runas");
    let file = to_wide_null(&exe_str);
    let args = to_wide_null("--elevated-relaunch");
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            args.as_ptr(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) <= 32 {
        return Err(anyhow!("管理员提权被取消或失败"));
    }
    Ok(())
}

/// When an elevated Windows instance launches while a non-elevated instance is
/// already holding the single-instance lock, ask the non-elevated instance to exit
/// cleanly so the elevated instance can take over.
pub fn handoff_existing_non_elevated_instance(identifier: &str) -> bool {
    if !is_elevated() {
        return false;
    }
    unsafe {
        let class_name = to_wide_null(&format!("{identifier}-sic"));
        let window_name = to_wide_null(&format!("{identifier}-siw"));
        let hwnd = FindWindowW(class_name.as_ptr(), window_name.as_ptr());
        if hwnd.is_null() {
            return false;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            // Failed to open existing process — likely already elevated / protected.
            return false;
        }
        let other_elevated = is_process_elevated(process);
        CloseHandle(process);
        if other_elevated {
            return false;
        }
        let payload = b"\0--replace-with-elevated";
        let cds = COPYDATASTRUCT {
            dwData: 1543,
            cbData: payload.len() as u32,
            lpData: payload.as_ptr() as *mut c_void,
        };
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            &cds as *const COPYDATASTRUCT as LPARAM,
            SMTO_NORMAL,
            2_000,
            ptr::null_mut(),
        ) != 0
    }
}

/// Allow non-elevated second launches (clicking the desktop shortcut or
/// Start Menu icon) to send `WM_COPYDATA` wake-up messages into an elevated
/// background instance despite UIPI isolation.
pub fn allow_non_elevated_single_instance_wakeup(identifier: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn ChangeWindowMessageFilterEx(
            hwnd: HWND,
            message: u32,
            action: u32,
            p_change_filter_struct: *mut c_void,
        ) -> i32;
    }
    const MSGFLT_ALLOW: u32 = 1;
    unsafe {
        let class_name = to_wide_null(&format!("{identifier}-sic"));
        let window_name = to_wide_null(&format!("{identifier}-siw"));
        let hwnd = FindWindowW(class_name.as_ptr(), window_name.as_ptr());
        if !hwnd.is_null() {
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, ptr::null_mut());
        }
    }
}

fn fallback_display() -> DisplayRect {
    DisplayRect {
        id: "win-fallback".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        scale: 1.0,
        primary: true,
    }
}

unsafe extern "system" fn monitor_enum_proc(
    monitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> i32 {
    let out = unsafe { &mut *(data as *mut Vec<DisplayRect>) };
    let mut info: MONITORINFO = unsafe { zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        let r = info.rcMonitor;
        out.push(DisplayRect {
            id: format!("hm-{}", monitor as usize),
            x: r.left,
            y: r.top,
            width: (r.right - r.left).max(1) as u32,
            height: (r.bottom - r.top).max(1) as u32,
            scale: 1.0,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    1
}

/// Enumerate monitors through `EnumDisplayMonitors` + `GetMonitorInfoW`.
pub fn detect_displays() -> Vec<DisplayRect> {
    let mut out: Vec<DisplayRect> = Vec::new();
    let data = &mut out as *mut Vec<DisplayRect> as LPARAM;
    unsafe {
        EnumDisplayMonitors(ptr::null_mut(), ptr::null(), Some(monitor_enum_proc), data);
    }
    if out.is_empty() {
        out.push(fallback_display());
    }
    out.sort_by_key(|d| !d.primary);
    out
}

fn foreground_app_impl() -> Option<String> {
    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        std::path::Path::new(&path)
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .or(Some(path))
    }
}

/// Public helper used by the injector trait.
pub fn foreground_app() -> Option<String> {
    foreground_app_impl()
}

// ---------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------

struct WindowsCaptureState {
    callback: Mutex<Option<Box<dyn FnMut(CapturedInput) + Send>>>,
    remote: AtomicBool,
    running: AtomicBool,
    warping: AtomicBool,
    slot_mask: AtomicU16,
    thread_id: AtomicU32,
    keyboard_hook: AtomicUsize,
    mouse_hook: AtomicUsize,
    last_local_mouse: Mutex<Option<POINT>>,
    anchor: Mutex<POINT>,
    restore_pos: Mutex<Option<POINT>>,
    esc_taps: Mutex<Vec<Instant>>,
    app_cache: Mutex<Option<(Option<String>, Instant)>>,
}

impl WindowsCaptureState {
    fn new() -> Self {
        Self {
            callback: Mutex::new(None),
            remote: AtomicBool::new(false),
            running: AtomicBool::new(false),
            warping: AtomicBool::new(false),
            slot_mask: AtomicU16::new(0),
            thread_id: AtomicU32::new(0),
            keyboard_hook: AtomicUsize::new(0),
            mouse_hook: AtomicUsize::new(0),
            last_local_mouse: Mutex::new(None),
            anchor: Mutex::new(POINT { x: 0, y: 0 }),
            restore_pos: Mutex::new(None),
            esc_taps: Mutex::new(Vec::with_capacity(4)),
            app_cache: Mutex::new(None),
        }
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

    fn foreground_app_cached(&self) -> Option<String> {
        let mut cache = self.app_cache.lock();
        let fresh = cache
            .as_ref()
            .map(|(_, at)| at.elapsed() < Duration::from_millis(400))
            .unwrap_or(false);
        if fresh {
            return cache.as_ref().and_then(|(app, _)| app.clone());
        }
        let app = foreground_app_impl();
        *cache = Some((app.clone(), Instant::now()));
        app
    }
}

impl Default for WindowsCaptureState {
    fn default() -> Self {
        Self::new()
    }
}

pub struct WindowsInputCapture {
    state: Arc<WindowsCaptureState>,
    raw_state: AtomicUsize,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl WindowsInputCapture {
    pub fn new() -> Result<Self> {
        Ok(Self {
            state: Arc::new(WindowsCaptureState::new()),
            raw_state: AtomicUsize::new(0),
            thread: Mutex::new(None),
        })
    }

    fn reclaim_raw_state(&self) {
        let raw = self.raw_state.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                drop(Arc::from_raw(raw as *const WindowsCaptureState));
            }
        }
    }

    fn clear_global(&self) {
        let raw = self.raw_state.load(Ordering::SeqCst);
        if raw != 0 {
            let _ = CAPTURE_STATE.compare_exchange(
                raw as *mut WindowsCaptureState,
                ptr::null_mut(),
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
        }
    }
}

impl InputCapture for WindowsInputCapture {
    fn start(&self, cb: Box<dyn FnMut(CapturedInput) + Send>) -> Result<()> {
        if self.state.running.load(Ordering::SeqCst) {
            return Err(anyhow!("Windows input capture is already running"));
        }
        if !CAPTURE_STATE.load(Ordering::SeqCst).is_null() {
            return Err(anyhow!("another Windows input capture is already active"));
        }
        *self.state.callback.lock() = Some(cb);

        let state = self.state.clone();
        let raw = Arc::as_ptr(&state) as *mut WindowsCaptureState;
        CAPTURE_STATE.store(raw, Ordering::SeqCst);
        self.raw_state.store(raw as usize, Ordering::SeqCst);

        let (tx, rx) = mpsc::channel::<Result<()>>();
        let handle = match thread::Builder::new()
            .name("meshdesk-win-capture".to_string())
            .spawn(move || run_capture_thread(state, tx))
        {
            Ok(h) => h,
            Err(e) => {
                self.clear_global();
                self.reclaim_raw_state();
                *self.state.callback.lock() = None;
                return Err(anyhow!("failed to spawn Windows capture thread: {e}"));
            }
        };

        match rx.recv() {
            Ok(Ok(())) => {
                *self.thread.lock() = Some(handle);
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = handle.join();
                self.clear_global();
                self.reclaim_raw_state();
                *self.state.callback.lock() = None;
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                self.clear_global();
                self.reclaim_raw_state();
                *self.state.callback.lock() = None;
                Err(anyhow!("Windows capture thread exited during startup"))
            }
        }
    }

    fn set_capture_remote(&self, active: bool) {
        let prev = self.state.remote.swap(active, Ordering::SeqCst);
        if prev == active {
            return;
        }
        self.state.esc_taps.lock().clear();
        if active {
            let current = {
                let mut point = POINT { x: 0, y: 0 };
                unsafe {
                    GetCursorPos(&mut point);
                }
                point
            };
            let center = virtual_screen_center();
            *self.state.restore_pos.lock() = Some(current);
            *self.state.anchor.lock() = center;
            self.state.warping.store(true, Ordering::SeqCst);
            unsafe {
                SetCursorPos(center.x, center.y);
            }
            self.state.warping.store(false, Ordering::SeqCst);
        } else if let Some(point) = self.state.restore_pos.lock().take() {
            self.state.warping.store(true, Ordering::SeqCst);
            unsafe {
                SetCursorPos(point.x, point.y);
            }
            self.state.warping.store(false, Ordering::SeqCst);
        }
    }

    fn set_hotkey_slot_mask(&self, mask: u16) {
        self.state.slot_mask.store(mask, Ordering::Relaxed);
    }

    fn set_local_cursor_pos(&self, x: i32, y: i32) {
        *self.state.restore_pos.lock() = None;
        *self.state.last_local_mouse.lock() = Some(POINT { x, y });
        self.state.warping.store(true, Ordering::SeqCst);
        unsafe {
            SetCursorPos(x, y);
        }
        self.state.warping.store(false, Ordering::SeqCst);
    }

    fn stop(&self) {
        self.state.running.store(false, Ordering::SeqCst);
        let tid = self.state.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
        if let Some(handle) = self.thread.lock().take() {
            let _ = handle.join();
        }
        self.state.remote.store(false, Ordering::SeqCst);
        *self.state.callback.lock() = None;
        self.clear_global();
        self.reclaim_raw_state();
    }

    fn is_running(&self) -> bool {
        self.state.running.load(Ordering::SeqCst)
    }

    fn is_remote_active(&self) -> bool {
        self.state.remote.load(Ordering::SeqCst)
    }
}

impl Drop for WindowsInputCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn virtual_screen_center() -> POINT {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if w <= 0 || h <= 0 {
            POINT { x: 960, y: 540 }
        } else {
            POINT {
                x: x + w / 2,
                y: y + h / 2,
            }
        }
    }
}

fn run_capture_thread(state: Arc<WindowsCaptureState>, tx: mpsc::Sender<Result<()>>) {
    unsafe {
        // Force creation of this thread's message queue before hooks or
        // PostThreadMessageW are used.
        let mut msg: MSG = zeroed();
        PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);

        let tid = GetCurrentThreadId();
        state.thread_id.store(tid, Ordering::SeqCst);
        let module = GetModuleHandleW(ptr::null());

        let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), module, 0);
        if keyboard.is_null() {
            let err = GetLastError();
            state.thread_id.store(0, Ordering::SeqCst);
            let _ = tx.send(Err(anyhow!(
                "SetWindowsHookExW(WH_KEYBOARD_LL) failed with error {err}"
            )));
            return;
        }

        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), module, 0);
        if mouse.is_null() {
            let err = GetLastError();
            UnhookWindowsHookEx(keyboard);
            state.thread_id.store(0, Ordering::SeqCst);
            let _ = tx.send(Err(anyhow!(
                "SetWindowsHookExW(WH_MOUSE_LL) failed with error {err}"
            )));
            return;
        }

        state
            .keyboard_hook
            .store(keyboard as usize, Ordering::SeqCst);
        state.mouse_hook.store(mouse as usize, Ordering::SeqCst);
        state.running.store(true, Ordering::SeqCst);
        let _ = tx.send(Ok(()));

        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnhookWindowsHookEx(keyboard);
        UnhookWindowsHookEx(mouse);
        state.keyboard_hook.store(0, Ordering::SeqCst);
        state.mouse_hook.store(0, Ordering::SeqCst);
        state.thread_id.store(0, Ordering::SeqCst);
        state.running.store(false, Ordering::SeqCst);
    }
}

fn vk_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn current_mods() -> ModifierMask {
    ModifierMask {
        ctrl: vk_down(VK_CONTROL),
        alt: vk_down(VK_MENU),
        shift: vk_down(VK_SHIFT),
        meta: vk_down(VK_LWIN) || vk_down(VK_RWIN),
    }
}

unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }
    let state_ptr = CAPTURE_STATE.load(Ordering::SeqCst);
    if state_ptr.is_null() {
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }
    let state = unsafe { &*state_ptr };
    let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
    if kb.flags & LLKHF_INJECTED_BIT != 0 || kb.dwExtraInfo == INJECT_MARKER {
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }

    let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    let up = matches!(wparam as u32, WM_KEYUP | WM_SYSKEYUP);
    if !down && !up {
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }

    let key = win_translate(
        kb.vkCode as u16,
        kb.scanCode as u16,
        kb.flags & LLKHF_EXTENDED != 0,
    );
    let mods = current_mods();

    if down {
        if let Some(key) = key {
            if is_panic_hotkey(key, mods) {
                state.remote.store(false, Ordering::SeqCst);
                if let Some(saved) = state.restore_pos.lock().take() {
                    unsafe {
                        SetCursorPos(saved.x, saved.y);
                    }
                }
                state.emit(InputEvent::ReleaseAll, false);
                state.emit(InputEvent::LeaveFocus, false);
                return 1;
            }
            if let Some(slot) = hotkey_slot_from_key(key, mods) {
                if (state.slot_mask.load(Ordering::Relaxed) & (1u16 << slot)) != 0 {
                    state.emit(InputEvent::Key { key, down: true, mods }, false);
                    return 1;
                }
            }
        }
    }

    if !state.remote.load(Ordering::SeqCst) {
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }

    match key {
        Some(key) => {
            if down
                && key == LogicalKey::Escape
                && mods.is_empty()
                && state.record_esc_tap()
            {
                state.remote.store(false, Ordering::SeqCst);
                if let Some(saved) = state.restore_pos.lock().take() {
                    state.warping.store(true, Ordering::SeqCst);
                    unsafe {
                        SetCursorPos(saved.x, saved.y);
                    }
                    state.warping.store(false, Ordering::SeqCst);
                }
                state.emit(InputEvent::LeaveFocus, false);
                return 1;
            }
            state.emit(InputEvent::Key { key, down, mods }, true);
            1
        }
        None => unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) },
    }
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }
    let state_ptr = CAPTURE_STATE.load(Ordering::SeqCst);
    if state_ptr.is_null() {
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }
    let state = unsafe { &*state_ptr };
    let ms = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
    if ms.flags & LLMHF_INJECTED != 0 || ms.dwExtraInfo == INJECT_MARKER {
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }

    let message = wparam as u32;
    if state.warping.load(Ordering::SeqCst) && message == WM_MOUSEMOVE {
        return if state.remote.load(Ordering::SeqCst) {
            1
        } else {
            unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
        };
    }
    if !state.remote.load(Ordering::SeqCst) {
        if message == WM_MOUSEMOVE {
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            let prev = {
                let mut last = state.last_local_mouse.lock();
                let prev = *last;
                *last = Some(ms.pt);
                prev
            };
            if vw > 0 && vh > 0 {
                let near_left = ms.pt.x <= vx + 4;
                let near_right = ms.pt.x >= vx + vw - 5;
                let near_top = ms.pt.y <= vy + 4;
                let near_bottom = ms.pt.y >= vy + vh - 5;
                if near_left || near_right || near_top || near_bottom {
                    let mut dx = prev.map(|p| ms.pt.x - p.x).unwrap_or(0);
                    let mut dy = prev.map(|p| ms.pt.y - p.y).unwrap_or(0);
                    if dx == 0 && dy.abs() <= 2 {
                        if ms.pt.x <= vx + 1 {
                            dx = -2;
                        } else if ms.pt.x >= vx + vw - 2 {
                            dx = 2;
                        }
                    }
                    if dy == 0 && dx.abs() <= 2 {
                        if ms.pt.y <= vy + 1 {
                            dy = -2;
                        } else if ms.pt.y >= vy + vh - 2 {
                            dy = 2;
                        }
                    }
                    if dx != 0 || dy != 0 {
                        state.emit_local_move(ms.pt.x, ms.pt.y, dx, dy);
                    }
                }
            }
        }
        return unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) };
    }
    match message {
        WM_MOUSEMOVE => {
            // Returning 1 from WH_MOUSE_LL already prevents OS cursor movement,
            // so we read the true pointer position once and NEVER call SetCursorPos
            // per event (avoiding the center-snap feedback loop).
            let mut cur = POINT { x: 0, y: 0 };
            let cur = if unsafe { GetCursorPos(&mut cur) } != 0 {
                cur
            } else {
                *state.anchor.lock()
            };
            let dx = ms.pt.x - cur.x;
            let dy = ms.pt.y - cur.y;
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            if vw > 32
                && vh > 32
                && (cur.x <= vx + 16
                    || cur.x >= vx + vw - 17
                    || cur.y <= vy + 16
                    || cur.y >= vy + vh - 17)
            {
                let anchor = *state.anchor.lock();
                state.warping.store(true, Ordering::SeqCst);
                unsafe {
                    SetCursorPos(anchor.x, anchor.y);
                }
                state.warping.store(false, Ordering::SeqCst);
            }
            if dx != 0 || dy != 0 {
                state.emit(InputEvent::MouseMoveRel { dx, dy }, false);
            }
            1
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
        | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let down = matches!(
                message,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
            );
            let button = match message {
                WM_LBUTTONDOWN | WM_LBUTTONUP => MouseButton::Left,
                WM_RBUTTONDOWN | WM_RBUTTONUP => MouseButton::Right,
                WM_MBUTTONDOWN | WM_MBUTTONUP => MouseButton::Middle,
                WM_XBUTTONDOWN | WM_XBUTTONUP => {
                    let which = ((ms.mouseData >> 16) & 0xFFFF) as u16;
                    if which == XBUTTON1 {
                        MouseButton::Back
                    } else {
                        MouseButton::Forward
                    }
                }
                _ => MouseButton::Left,
            };
            state.emit(InputEvent::MouseButton { button, down }, false);
            1
        }
        WM_MOUSEWHEEL => {
            let delta = (((ms.mouseData >> 16) & 0xFFFF) as u16 as i16) as i32;
            if delta != 0 {
                let wd = WHEEL_DELTA as i32;
                if delta % wd == 0 {
                    state.emit(
                        InputEvent::MouseScroll {
                            dx: 0,
                            dy: delta / wd,
                            pixel: false,
                        },
                        false,
                    );
                } else {
                    // Windows Precision Touchpad / high-res mouse wheel (sub-120 deltas).
                    // 120 WHEEL_DELTA ≈ 30 logical pixels => 1 px ≈ 4 WHEEL_DELTA.
                    let px = if delta > 0 {
                        (delta + 2) / 4
                    } else {
                        (delta - 2) / 4
                    };
                    let dy = if px == 0 { delta.signum() } else { px };
                    state.emit(
                        InputEvent::MouseScroll {
                            dx: 0,
                            dy,
                            pixel: true,
                        },
                        false,
                    );
                }
            }
            1
        }
        WM_MOUSEHWHEEL => {
            let delta = (((ms.mouseData >> 16) & 0xFFFF) as u16 as i16) as i32;
            if delta != 0 {
                let wd = WHEEL_DELTA as i32;
                if delta % wd == 0 {
                    state.emit(
                        InputEvent::MouseScroll {
                            dx: delta / wd,
                            dy: 0,
                            pixel: false,
                        },
                        false,
                    );
                } else {
                    let px = if delta > 0 {
                        (delta + 2) / 4
                    } else {
                        (delta - 2) / 4
                    };
                    let dx = if px == 0 { delta.signum() } else { px };
                    state.emit(
                        InputEvent::MouseScroll {
                            dx,
                            dy: 0,
                            pixel: true,
                        },
                        false,
                    );
                }
            }
            1
        }
        _ => unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) },
    }
}

// ---------------------------------------------------------------------------
// Injection
// ---------------------------------------------------------------------------

#[derive(Default)]
struct InjectorState {
    held: Mutex<BTreeMap<LogicalKey, ModifierMask>>,
    injected_mods: Mutex<ModifierMask>,
    held_buttons: Mutex<u8>,
    temp_mod_overrides: Mutex<BTreeMap<LogicalKey, Vec<(LogicalKey, bool)>>>,
}

pub struct WindowsInputInjector {
    state: InjectorState,
}

impl WindowsInputInjector {
    pub fn new() -> Result<Self> {
        Ok(Self {
            state: InjectorState::default(),
        })
    }

    fn send(input: INPUT) -> Result<()> {
        unsafe {
            let sent = SendInput(1, &input, size_of::<INPUT>() as i32);
            if sent != 1 {
                return Err(anyhow!("SendInput failed with error {}", GetLastError()));
            }
        }
        Ok(())
    }

    fn send_mouse(dx: i32, dy: i32, mouse_data: u32, flags: u32) -> Result<()> {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: mouse_data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: INJECT_MARKER,
                },
            },
        };
        Self::send(input)
    }

    fn send_abs_virtual_px(px: i32, py: i32, vx: i32, vy: i32, vw: i32, vh: i32) -> Result<()> {
        let denom_x = (vw - 1).max(1) as i64;
        let denom_y = (vh - 1).max(1) as i64;
        let ax = (((px - vx).clamp(0, vw - 1) as i64 * 65535) / denom_x) as i32;
        let ay = (((py - vy).clamp(0, vh - 1) as i64 * 65535) / denom_y) as i32;
        Self::send_mouse(
            ax,
            ay,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )
    }

    fn send_key(code: WinKeyCode, down: bool) -> Result<()> {
        let mut flags = 0u32;
        if !down {
            flags |= KEYEVENTF_KEYUP;
        }
        let is_win_key = code.vk == VK_LWIN || code.vk == VK_RWIN;
        let (vk, scan) = if !is_win_key && code.scan != 0 {
            flags |= KEYEVENTF_SCANCODE;
            if code.extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            (0, code.scan)
        } else {
            if code.extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            (code.vk, code.scan)
        };
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: INJECT_MARKER,
                },
            },
        };
        Self::send(input)
    }

    fn is_modifier_key(key: LogicalKey) -> bool {
        matches!(
            key,
            LogicalKey::LeftCtrl
                | LogicalKey::RightCtrl
                | LogicalKey::LeftAlt
                | LogicalKey::RightAlt
                | LogicalKey::LeftShift
                | LogicalKey::RightShift
                | LogicalKey::LeftMeta
                | LogicalKey::RightMeta
        )
    }

    fn update_modifier_mask(mask: &mut ModifierMask, key: LogicalKey, down: bool) {
        match key {
            LogicalKey::LeftCtrl | LogicalKey::RightCtrl => mask.ctrl = down,
            LogicalKey::LeftAlt | LogicalKey::RightAlt => mask.alt = down,
            LogicalKey::LeftShift | LogicalKey::RightShift => mask.shift = down,
            LogicalKey::LeftMeta | LogicalKey::RightMeta => mask.meta = down,
            _ => {}
        }
    }

    fn release_all_modifiers() -> Result<()> {
        for key in [
            LogicalKey::LeftCtrl,
            LogicalKey::RightCtrl,
            LogicalKey::LeftAlt,
            LogicalKey::RightAlt,
            LogicalKey::LeftShift,
            LogicalKey::RightShift,
            LogicalKey::LeftMeta,
            LogicalKey::RightMeta,
        ] {
            Self::send_key(logical_to_win(key), false)?;
        }
        Ok(())
    }

    fn release_all_buttons(&self) -> Result<()> {
        let buttons = {
            let mut b = self.state.held_buttons.lock();
            let prev = *b;
            *b = 0;
            prev
        };
        for (bit, flags, data) in [
            (0u8, MOUSEEVENTF_LEFTUP, 0u32),
            (1, MOUSEEVENTF_RIGHTUP, 0),
            (2, MOUSEEVENTF_MIDDLEUP, 0),
            (3, MOUSEEVENTF_XUP, (1u32) << 16),
            (4, MOUSEEVENTF_XUP, (2u32) << 16),
        ] {
            if buttons & (1 << bit) != 0 {
                Self::send_mouse(0, 0, data, flags)?;
            }
        }
        Ok(())
    }
}

impl InputInjector for WindowsInputInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        match event {
            InputEvent::MouseMoveRel { dx, dy } => {
                Self::send_mouse(*dx, *dy, 0, MOUSEEVENTF_MOVE)?;
            }
            InputEvent::MouseMoveAbs { nx, ny } => {
                let x = (nx.clamp(0.0, 1.0) * 65535.0).round() as i32;
                let y = (ny.clamp(0.0, 1.0) * 65535.0).round() as i32;
                Self::send_mouse(
                    x,
                    y,
                    0,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                )?;
            }
            InputEvent::MouseButton { button, down } => {
                let (flags, bit) = match (button, down) {
                    (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0u8),
                    (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
                    (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 1),
                    (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 1),
                    (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 2),
                    (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 2),
                    (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, 3),
                    (MouseButton::Back, false) => (MOUSEEVENTF_XUP, 3),
                    (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, 4),
                    (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, 4),
                };
                let data = match button {
                    MouseButton::Back => (1u32) << 16,
                    MouseButton::Forward => (2u32) << 16,
                    _ => 0,
                };
                {
                    let mut buttons = self.state.held_buttons.lock();
                    if *down {
                        *buttons |= 1 << bit;
                    } else {
                        *buttons &= !(1 << bit);
                    }
                }
                Self::send_mouse(0, 0, data, flags)?;
            }
            InputEvent::MouseScroll { dx, dy, pixel } => {
                if *pixel {
                    let max_delta = 12 * WHEEL_DELTA as i32;
                    if *dy != 0 {
                        let data = dy.saturating_mul(4).clamp(-max_delta, max_delta) as u32;
                        Self::send_mouse(0, 0, data, MOUSEEVENTF_WHEEL)?;
                    }
                    if *dx != 0 {
                        let data = dx.saturating_mul(4).clamp(-max_delta, max_delta) as u32;
                        Self::send_mouse(0, 0, data, MOUSEEVENTF_HWHEEL)?;
                    }
                } else {
                    if *dy != 0 {
                        let notches = (*dy).clamp(-12, 12);
                        let data = (notches * WHEEL_DELTA as i32) as u32;
                        Self::send_mouse(0, 0, data, MOUSEEVENTF_WHEEL)?;
                    }
                    if *dx != 0 {
                        let notches = (*dx).clamp(-12, 12);
                        let data = (notches * WHEEL_DELTA as i32) as u32;
                        Self::send_mouse(0, 0, data, MOUSEEVENTF_HWHEEL)?;
                    }
                }
            }
            InputEvent::Key { key, down, mods } => {
                if Self::is_modifier_key(*key) {
                    Self::send_key(logical_to_win(*key), *down)?;
                    Self::update_modifier_mask(&mut self.state.injected_mods.lock(), *key, *down);
                } else if *down {
                    let mut current_mods = *self.state.injected_mods.lock();
                    let mut steps: Vec<(LogicalKey, bool)> = Vec::new();
                    let mut sync_role = |have: bool, want: bool, lkey: LogicalKey| {
                        if have && !want {
                            steps.push((lkey, false));
                        } else if !have && want {
                            steps.push((lkey, true));
                        }
                    };
                    sync_role(current_mods.ctrl, mods.ctrl, LogicalKey::LeftCtrl);
                    sync_role(current_mods.alt, mods.alt, LogicalKey::LeftAlt);
                    sync_role(current_mods.shift, mods.shift, LogicalKey::LeftShift);
                    sync_role(current_mods.meta, mods.meta, LogicalKey::LeftMeta);
                    for (mkey, mdown) in &steps {
                        Self::send_key(logical_to_win(*mkey), *mdown)?;
                        Self::update_modifier_mask(&mut current_mods, *mkey, *mdown);
                    }
                    *self.state.injected_mods.lock() = current_mods;
                    if !steps.is_empty() {
                        let restore: Vec<(LogicalKey, bool)> =
                            steps.into_iter().rev().map(|(k, d)| (k, !d)).collect();
                        self.state.temp_mod_overrides.lock().insert(*key, restore);
                    }
                    Self::send_key(logical_to_win(*key), true)?;
                } else {
                    Self::send_key(logical_to_win(*key), false)?;
                    if let Some(restore) = self.state.temp_mod_overrides.lock().remove(key) {
                        let mut current_mods = *self.state.injected_mods.lock();
                        for (mkey, mdown) in restore {
                            Self::send_key(logical_to_win(mkey), mdown)?;
                            Self::update_modifier_mask(&mut current_mods, mkey, mdown);
                        }
                        *self.state.injected_mods.lock() = current_mods;
                    }
                }
                let mut held = self.state.held.lock();
                if *down {
                    held.insert(*key, *mods);
                } else {
                    held.remove(key);
                }
            }
            InputEvent::EnterEdge { edge, norm_pos } => {
                let (vx, vy, vw, vh) = unsafe {
                    (
                        GetSystemMetrics(SM_XVIRTUALSCREEN),
                        GetSystemMetrics(SM_YVIRTUALSCREEN),
                        GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
                        GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
                    )
                };
                let norm = (*norm_pos).clamp(0.0, 1.0);
                let inset = 12;
                let (px, py) = match edge {
                    EdgeSide::Left => (
                        vx + inset.min((vw - 1) / 2),
                        vy + (norm * (vh - 1) as f32).round() as i32,
                    ),
                    EdgeSide::Right => (
                        vx + (vw - 1 - inset).max(0),
                        vy + (norm * (vh - 1) as f32).round() as i32,
                    ),
                    EdgeSide::Top => (
                        vx + (norm * (vw - 1) as f32).round() as i32,
                        vy + inset.min((vh - 1) / 2),
                    ),
                    EdgeSide::Bottom => (
                        vx + (norm * (vw - 1) as f32).round() as i32,
                        vy + (vh - 1 - inset).max(0),
                    ),
                };
                Self::send_abs_virtual_px(px, py, vx, vy, vw, vh)?;
            }
            InputEvent::ReleaseAll | InputEvent::LeaveFocus => {
                let held: Vec<LogicalKey> = {
                    let mut h = self.state.held.lock();
                    let keys = h.keys().copied().collect();
                    h.clear();
                    keys
                };
                self.state.temp_mod_overrides.lock().clear();
                *self.state.injected_mods.lock() = ModifierMask::EMPTY;
                for key in held.into_iter().rev() {
                    Self::send_key(logical_to_win(key), false)?;
                }
                Self::release_all_modifiers()?;
                self.release_all_buttons()?;
            }
            InputEvent::MacRawEvent { .. } => {}
        }
        Ok(())
    }

    fn foreground_app(&self) -> Option<String> {
        foreground_app_impl()
    }

    fn displays(&self) -> Vec<DisplayRect> {
        detect_displays()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_query_is_safe() {
        let _ = is_elevated();
    }

    #[test]
    fn display_enumeration_is_non_empty() {
        let displays = detect_displays();
        assert!(!displays.is_empty());
        assert!(displays.iter().all(|d| d.width > 0 && d.height > 0));
    }
}
