//! Bidirectional key-code translation between MeshDesk's [`LogicalKey`] and the
//! three host input APIs: macOS `CGKeyCode` + `CGEventFlags`, Windows
//! `VK_*` + hardware scan codes, and Linux evdev key codes.
//!
//! Keeping a single, testable translation table is the foundation of the KVM
//! matrix remapper: capture translates physical events *into* `LogicalKey`,
//! the remap engine reasons only in logical space, and the injector translates
//! back out to the target platform.

use meshdesk_proto::{LogicalKey, ModifierMask, ModifierRole};

// ---------------------------------------------------------------------------
// macOS
// ---------------------------------------------------------------------------

/// macOS virtual key code (`CGKeyCode`). These are layout-independent.
pub type CGKeyCode = u16;
/// `CGEventFlags` bits carried by a `CGEvent` (a `u64` bitfield).
pub type CGEventFlags = u64;

pub const MAC_FLAG_ALPHA_SHIFT: CGEventFlags = 0x0001_0000;
pub const MAC_FLAG_SHIFT: CGEventFlags = 0x0002_0000;
pub const MAC_FLAG_CONTROL: CGEventFlags = 0x0004_0000;
pub const MAC_FLAG_OPTION: CGEventFlags = 0x0008_0000;
pub const MAC_FLAG_COMMAND: CGEventFlags = 0x0010_0000;
pub const MAC_FLAG_NUMERIC_PAD: CGEventFlags = 0x0020_0000;
pub const MAC_FLAG_SECONDARY_FN: CGEventFlags = 0x0080_0000;

// Private key codes for logical keys that have no physical macOS equivalent.
// They preserve an exhaustive, lossless round-trip in the logical layer.
const MAC_PRIVATE_BASE: CGKeyCode = 0xE000;
pub const MAC_KEY_PRINT_SCREEN: CGKeyCode = MAC_PRIVATE_BASE + 1;
pub const MAC_KEY_SCROLL_LOCK: CGKeyCode = MAC_PRIVATE_BASE + 2;
pub const MAC_KEY_PAUSE: CGKeyCode = MAC_PRIVATE_BASE + 3;
pub const MAC_KEY_MEDIA_PLAY_PAUSE: CGKeyCode = MAC_PRIVATE_BASE + 4;
pub const MAC_KEY_MEDIA_NEXT: CGKeyCode = MAC_PRIVATE_BASE + 5;
pub const MAC_KEY_MEDIA_PREV: CGKeyCode = MAC_PRIVATE_BASE + 6;
const MAC_KEY_F21: CGKeyCode = MAC_PRIVATE_BASE + 7;
const MAC_KEY_F22: CGKeyCode = MAC_PRIVATE_BASE + 8;
const MAC_KEY_F23: CGKeyCode = MAC_PRIVATE_BASE + 9;
const MAC_KEY_F24: CGKeyCode = MAC_PRIVATE_BASE + 10;

/// Alias for [`mac_flags_to_modifiers`].
pub fn mac_flags_to_mods(flags: CGEventFlags) -> ModifierMask {
    mac_flags_to_modifiers(flags)
}

/// Alias for [`modifiers_to_mac_flags`].
pub fn mods_to_mac_flags(mods: ModifierMask) -> CGEventFlags {
    modifiers_to_mac_flags(mods)
}

/// Convert `CGEventFlags` into the device-independent modifier mask used by
/// the MeshDesk protocol.
pub fn mac_flags_to_modifiers(flags: CGEventFlags) -> ModifierMask {
    ModifierMask {
        ctrl: flags & MAC_FLAG_CONTROL != 0,
        alt: flags & MAC_FLAG_OPTION != 0,
        shift: flags & MAC_FLAG_SHIFT != 0,
        meta: flags & MAC_FLAG_COMMAND != 0,
    }
}

/// Convert a modifier mask into `CGEventFlags`.
pub fn modifiers_to_mac_flags(mods: ModifierMask) -> CGEventFlags {
    let mut flags = 0;
    if mods.ctrl {
        flags |= MAC_FLAG_CONTROL;
    }
    if mods.alt {
        flags |= MAC_FLAG_OPTION;
    }
    if mods.shift {
        flags |= MAC_FLAG_SHIFT;
    }
    if mods.meta {
        flags |= MAC_FLAG_COMMAND;
    }
    flags
}

/// Flag bit that changes when this physical modifier key is pressed.
pub fn mac_modifier_flag(key: LogicalKey) -> Option<CGEventFlags> {
    match key {
        LogicalKey::LeftShift | LogicalKey::RightShift => Some(MAC_FLAG_SHIFT),
        LogicalKey::LeftCtrl | LogicalKey::RightCtrl => Some(MAC_FLAG_CONTROL),
        LogicalKey::LeftAlt | LogicalKey::RightAlt => Some(MAC_FLAG_OPTION),
        LogicalKey::LeftMeta | LogicalKey::RightMeta => Some(MAC_FLAG_COMMAND),
        LogicalKey::CapsLock => Some(MAC_FLAG_ALPHA_SHIFT),
        _ => None,
    }
}

/// Translate a macOS virtual key code into a logical key.
pub fn mac_keycode_to_logical(code: CGKeyCode) -> Option<LogicalKey> {
    use LogicalKey::*;
    Some(match code {
        0 => A,
        1 => S,
        2 => D,
        3 => F,
        4 => H,
        5 => G,
        6 => Z,
        7 => X,
        8 => C,
        9 => V,
        11 => B,
        12 => Q,
        13 => W,
        14 => E,
        15 => R,
        16 => Y,
        17 => T,
        18 => Key1,
        19 => Key2,
        20 => Key3,
        21 => Key4,
        22 => Key6,
        23 => Key5,
        24 => Equal,
        25 => Key9,
        26 => Key7,
        27 => Minus,
        28 => Key8,
        29 => Key0,
        30 => RightBracket,
        31 => O,
        32 => U,
        33 => LeftBracket,
        34 => I,
        35 => P,
        36 => Enter,
        37 => L,
        38 => J,
        39 => Quote,
        40 => K,
        41 => Semicolon,
        42 => Backslash,
        43 => Comma,
        44 => Slash,
        45 => N,
        46 => M,
        47 => Period,
        48 => Tab,
        49 => Space,
        50 => Grave,
        51 => Backspace,
        53 => Escape,
        54 => RightMeta,
        55 => LeftMeta,
        56 => LeftShift,
        57 => CapsLock,
        58 => LeftAlt,
        59 => LeftCtrl,
        60 => RightShift,
        61 => RightAlt,
        62 => RightCtrl,
        // Function keys on Apple keyboards are scattered.
        64 => F17,
        65 => NumpadDecimal,
        67 => NumpadMultiply,
        69 => NumpadAdd,
        71 => NumLock,
        72 => VolumeUp,
        73 => VolumeDown,
        74 => VolumeMute,
        75 => NumpadDivide,
        76 => NumpadEnter,
        78 => NumpadSubtract,
        79 => F18,
        80 => F19,
        82 => Numpad0,
        83 => Numpad1,
        84 => Numpad2,
        85 => Numpad3,
        86 => Numpad4,
        87 => Numpad5,
        88 => Numpad6,
        89 => Numpad7,
        90 => F20,
        91 => Numpad8,
        92 => Numpad9,
        96 => F5,
        97 => F6,
        98 => F7,
        99 => F3,
        100 => F8,
        101 => F9,
        103 => F11,
        105 => F13,
        106 => F16,
        107 => F14,
        109 => F10,
        111 => F12,
        113 => F15,
        114 => Insert,
        115 => Home,
        116 => PageUp,
        117 => Delete,
        118 => F4,
        119 => End,
        120 => F2,
        121 => PageDown,
        122 => F1,
        123 => ArrowLeft,
        124 => ArrowRight,
        125 => ArrowDown,
        126 => ArrowUp,
        MAC_KEY_PRINT_SCREEN => PrintScreen,
        MAC_KEY_SCROLL_LOCK => ScrollLock,
        MAC_KEY_PAUSE => Pause,
        MAC_KEY_MEDIA_PLAY_PAUSE => MediaPlayPause,
        MAC_KEY_MEDIA_NEXT => MediaNext,
        MAC_KEY_MEDIA_PREV => MediaPrev,
        MAC_KEY_F21 => F21,
        MAC_KEY_F22 => F22,
        MAC_KEY_F23 => F23,
        MAC_KEY_F24 => F24,
        _ => return None,
    })
}

/// Translate a logical key into the macOS virtual key code used for injection.
pub fn logical_to_mac_keycode(key: LogicalKey) -> Option<CGKeyCode> {
    use LogicalKey::*;
    Some(match key {
        A => 0,
        S => 1,
        D => 2,
        F => 3,
        H => 4,
        G => 5,
        Z => 6,
        X => 7,
        C => 8,
        V => 9,
        B => 11,
        Q => 12,
        W => 13,
        E => 14,
        R => 15,
        Y => 16,
        T => 17,
        Key1 => 18,
        Key2 => 19,
        Key3 => 20,
        Key4 => 21,
        Key6 => 22,
        Key5 => 23,
        Equal => 24,
        Key9 => 25,
        Key7 => 26,
        Minus => 27,
        Key8 => 28,
        Key0 => 29,
        RightBracket => 30,
        O => 31,
        U => 32,
        LeftBracket => 33,
        I => 34,
        P => 35,
        Enter => 36,
        L => 37,
        J => 38,
        Quote => 39,
        K => 40,
        Semicolon => 41,
        Backslash => 42,
        Comma => 43,
        Slash => 44,
        N => 45,
        M => 46,
        Period => 47,
        Tab => 48,
        Space => 49,
        Grave => 50,
        Backspace => 51,
        Escape => 53,
        RightMeta => 54,
        LeftMeta => 55,
        LeftShift => 56,
        CapsLock => 57,
        LeftAlt => 58,
        LeftCtrl => 59,
        RightShift => 60,
        RightAlt => 61,
        RightCtrl => 62,
        F17 => 64,
        NumpadDecimal => 65,
        NumpadMultiply => 67,
        NumpadAdd => 69,
        NumLock => 71,
        VolumeUp => 72,
        VolumeDown => 73,
        VolumeMute => 74,
        NumpadDivide => 75,
        NumpadEnter => 76,
        NumpadSubtract => 78,
        F18 => 79,
        F19 => 80,
        Numpad0 => 82,
        Numpad1 => 83,
        Numpad2 => 84,
        Numpad3 => 85,
        Numpad4 => 86,
        Numpad5 => 87,
        Numpad6 => 88,
        Numpad7 => 89,
        F20 => 90,
        Numpad8 => 91,
        Numpad9 => 92,
        F5 => 96,
        F6 => 97,
        F7 => 98,
        F3 => 99,
        F8 => 100,
        F9 => 101,
        F11 => 103,
        F13 => 105,
        F16 => 106,
        F14 => 107,
        F10 => 109,
        F12 => 111,
        F15 => 113,
        Insert => 114,
        Home => 115,
        PageUp => 116,
        Delete => 117,
        F4 => 118,
        End => 119,
        F2 => 120,
        PageDown => 121,
        F1 => 122,
        ArrowLeft => 123,
        ArrowRight => 124,
        ArrowDown => 125,
        ArrowUp => 126,
        PrintScreen => MAC_KEY_PRINT_SCREEN,
        ScrollLock => MAC_KEY_SCROLL_LOCK,
        Pause => MAC_KEY_PAUSE,
        MediaPlayPause => MAC_KEY_MEDIA_PLAY_PAUSE,
        MediaNext => MAC_KEY_MEDIA_NEXT,
        MediaPrev => MAC_KEY_MEDIA_PREV,
        F21 => MAC_KEY_F21,
        F22 => MAC_KEY_F22,
        F23 => MAC_KEY_F23,
        F24 => MAC_KEY_F24,
    })
}

/// Translate a macOS key code plus event flags into `(LogicalKey, ModifierMask)`.
pub fn mac_translate(code: CGKeyCode, flags: CGEventFlags) -> Option<(LogicalKey, ModifierMask)> {
    mac_keycode_to_logical(code).map(|key| (key, mac_flags_to_modifiers(flags)))
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

/// A Windows key identity: virtual key, set-1 hardware scan code and the
/// extended-key flag. All three matter for faithful re-injection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WinKeyCode {
    pub vk: u16,
    pub scan: u16,
    pub extended: bool,
}

impl WinKeyCode {
    pub const fn new(vk: u16, scan: u16, extended: bool) -> Self {
        Self { vk, scan, extended }
    }
}

// Common virtual-key constants (kept here so the keymap has no platform
// dependency and can be tested everywhere).
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_CLEAR: u16 = 0x0C;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_PAUSE: u16 = 0x13;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_PRIOR: u16 = 0x21;
pub const VK_NEXT: u16 = 0x22;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_SNAPSHOT: u16 = 0x2C;
pub const VK_INSERT: u16 = 0x2D;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;
pub const VK_MULTIPLY: u16 = 0x6A;
pub const VK_ADD: u16 = 0x6B;
pub const VK_SUBTRACT: u16 = 0x6D;
pub const VK_DECIMAL: u16 = 0x6E;
pub const VK_DIVIDE: u16 = 0x6F;
pub const VK_NUMLOCK: u16 = 0x90;
pub const VK_SCROLL: u16 = 0x91;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
pub const VK_OEM_1: u16 = 0xBA;
pub const VK_OEM_PLUS: u16 = 0xBB;
pub const VK_OEM_COMMA: u16 = 0xBC;
pub const VK_OEM_MINUS: u16 = 0xBD;
pub const VK_OEM_PERIOD: u16 = 0xBE;
pub const VK_OEM_2: u16 = 0xBF;
pub const VK_OEM_3: u16 = 0xC0;
pub const VK_OEM_4: u16 = 0xDB;
pub const VK_OEM_5: u16 = 0xDC;
pub const VK_OEM_6: u16 = 0xDD;
pub const VK_OEM_7: u16 = 0xDE;
pub const VK_OEM_102: u16 = 0xE2;
pub const VK_PACKET: u16 = 0xE7;
pub const VK_VOLUME_MUTE: u16 = 0xAD;
pub const VK_VOLUME_DOWN: u16 = 0xAE;
pub const VK_VOLUME_UP: u16 = 0xAF;
pub const VK_MEDIA_NEXT_TRACK: u16 = 0xB0;
pub const VK_MEDIA_PREV_TRACK: u16 = 0xB1;
pub const VK_MEDIA_PLAY_PAUSE: u16 = 0xB3;

const fn w(vk: u16, scan: u16, extended: bool) -> WinKeyCode {
    WinKeyCode::new(vk, scan, extended)
}

/// Translate a logical key into the Windows virtual key, scan code and
/// extended flag used by `SendInput`.
pub fn logical_to_win(key: LogicalKey) -> WinKeyCode {
    use LogicalKey::*;
    match key {
        A => w(0x41, 0x1E, false),
        B => w(0x42, 0x30, false),
        C => w(0x43, 0x2E, false),
        D => w(0x44, 0x20, false),
        E => w(0x45, 0x12, false),
        F => w(0x46, 0x21, false),
        G => w(0x47, 0x22, false),
        H => w(0x48, 0x23, false),
        I => w(0x49, 0x17, false),
        J => w(0x4A, 0x24, false),
        K => w(0x4B, 0x25, false),
        L => w(0x4C, 0x26, false),
        M => w(0x4D, 0x32, false),
        N => w(0x4E, 0x31, false),
        O => w(0x4F, 0x18, false),
        P => w(0x50, 0x19, false),
        Q => w(0x51, 0x10, false),
        R => w(0x52, 0x13, false),
        S => w(0x53, 0x1F, false),
        T => w(0x54, 0x14, false),
        U => w(0x55, 0x16, false),
        V => w(0x56, 0x2F, false),
        W => w(0x57, 0x11, false),
        X => w(0x58, 0x2D, false),
        Y => w(0x59, 0x15, false),
        Z => w(0x5A, 0x2C, false),
        Key0 => w(0x30, 0x0B, false),
        Key1 => w(0x31, 0x02, false),
        Key2 => w(0x32, 0x03, false),
        Key3 => w(0x33, 0x04, false),
        Key4 => w(0x34, 0x05, false),
        Key5 => w(0x35, 0x06, false),
        Key6 => w(0x36, 0x07, false),
        Key7 => w(0x37, 0x08, false),
        Key8 => w(0x38, 0x09, false),
        Key9 => w(0x39, 0x0A, false),
        F1 => w(0x70, 0x3B, false),
        F2 => w(0x71, 0x3C, false),
        F3 => w(0x72, 0x3D, false),
        F4 => w(0x73, 0x3E, false),
        F5 => w(0x74, 0x3F, false),
        F6 => w(0x75, 0x40, false),
        F7 => w(0x76, 0x41, false),
        F8 => w(0x77, 0x42, false),
        F9 => w(0x78, 0x43, false),
        F10 => w(0x79, 0x44, false),
        F11 => w(0x7A, 0x57, false),
        F12 => w(0x7B, 0x58, false),
        F13 => w(0x7C, 0x64, false),
        F14 => w(0x7D, 0x65, false),
        F15 => w(0x7E, 0x66, false),
        F16 => w(0x7F, 0x67, false),
        F17 => w(0x80, 0x68, false),
        F18 => w(0x81, 0x69, false),
        F19 => w(0x82, 0x6A, false),
        F20 => w(0x83, 0x6B, false),
        F21 => w(0x84, 0x6C, false),
        F22 => w(0x85, 0x6D, false),
        F23 => w(0x86, 0x6E, false),
        F24 => w(0x87, 0x6F, false),
        Enter => w(VK_RETURN, 0x1C, false),
        Escape => w(VK_ESCAPE, 0x01, false),
        Backspace => w(VK_BACK, 0x0E, false),
        Tab => w(VK_TAB, 0x0F, false),
        Space => w(VK_SPACE, 0x39, false),
        Minus => w(VK_OEM_MINUS, 0x0C, false),
        Equal => w(VK_OEM_PLUS, 0x0D, false),
        LeftBracket => w(VK_OEM_4, 0x1A, false),
        RightBracket => w(VK_OEM_6, 0x1B, false),
        Backslash => w(VK_OEM_5, 0x2B, false),
        Semicolon => w(VK_OEM_1, 0x27, false),
        Quote => w(VK_OEM_7, 0x28, false),
        Grave => w(VK_OEM_3, 0x29, false),
        Comma => w(VK_OEM_COMMA, 0x33, false),
        Period => w(VK_OEM_PERIOD, 0x34, false),
        Slash => w(VK_OEM_2, 0x35, false),
        CapsLock => w(VK_CAPITAL, 0x3A, false),
        Insert => w(VK_INSERT, 0x52, true),
        Delete => w(VK_DELETE, 0x53, true),
        Home => w(VK_HOME, 0x47, true),
        End => w(VK_END, 0x4F, true),
        PageUp => w(VK_PRIOR, 0x49, true),
        PageDown => w(VK_NEXT, 0x51, true),
        ArrowUp => w(VK_UP, 0x48, true),
        ArrowDown => w(VK_DOWN, 0x50, true),
        ArrowLeft => w(VK_LEFT, 0x4B, true),
        ArrowRight => w(VK_RIGHT, 0x4D, true),
        PrintScreen => w(VK_SNAPSHOT, 0x37, true),
        ScrollLock => w(VK_SCROLL, 0x46, false),
        Pause => w(VK_PAUSE, 0x45, false),
        NumLock => w(VK_NUMLOCK, 0x45, false),
        Numpad0 => w(0x60, 0x52, false),
        Numpad1 => w(0x61, 0x4F, false),
        Numpad2 => w(0x62, 0x50, false),
        Numpad3 => w(0x63, 0x51, false),
        Numpad4 => w(0x64, 0x4B, false),
        Numpad5 => w(0x65, 0x4C, false),
        Numpad6 => w(0x66, 0x4D, false),
        Numpad7 => w(0x67, 0x47, false),
        Numpad8 => w(0x68, 0x48, false),
        Numpad9 => w(0x69, 0x49, false),
        NumpadAdd => w(VK_ADD, 0x4E, false),
        NumpadSubtract => w(VK_SUBTRACT, 0x4A, false),
        NumpadMultiply => w(VK_MULTIPLY, 0x37, false),
        NumpadDivide => w(VK_DIVIDE, 0x35, true),
        NumpadDecimal => w(VK_DECIMAL, 0x53, false),
        NumpadEnter => w(VK_RETURN, 0x1C, true),
        LeftCtrl => w(VK_LCONTROL, 0x1D, false),
        RightCtrl => w(VK_RCONTROL, 0x1D, true),
        LeftAlt => w(VK_LMENU, 0x38, false),
        RightAlt => w(VK_RMENU, 0x38, true),
        LeftShift => w(VK_LSHIFT, 0x2A, false),
        RightShift => w(VK_RSHIFT, 0x36, false),
        LeftMeta => w(VK_LWIN, 0x5B, true),
        RightMeta => w(VK_RWIN, 0x5C, true),
        VolumeUp => w(VK_VOLUME_UP, 0, false),
        VolumeDown => w(VK_VOLUME_DOWN, 0, false),
        VolumeMute => w(VK_VOLUME_MUTE, 0, false),
        MediaPlayPause => w(VK_MEDIA_PLAY_PAUSE, 0, false),
        MediaNext => w(VK_MEDIA_NEXT_TRACK, 0, false),
        MediaPrev => w(VK_MEDIA_PREV_TRACK, 0, false),
    }
}

/// Virtual-key component of [`logical_to_win`].
pub fn logical_to_win_vk(key: LogicalKey) -> u16 {
    logical_to_win(key).vk
}

/// Hardware scan code + extended flag component of [`logical_to_win`].
pub fn logical_to_win_scan(key: LogicalKey) -> (u16, bool) {
    let code = logical_to_win(key);
    (code.scan, code.extended)
}

/// Translate a Windows virtual key + scan code + extended flag into a logical
/// key. Virtual-key identity wins; the scan code is used to disambiguate
/// left/right modifiers and as a fallback when the VK is `VK_PACKET`.
pub fn win_translate(vk: u16, scan: u16, extended: bool) -> Option<LogicalKey> {
    use LogicalKey::*;
    // Generic modifier VKs need scan/extended disambiguation.
    let modifier = match vk {
        VK_LSHIFT => Some(LeftShift),
        VK_RSHIFT => Some(RightShift),
        VK_SHIFT => Some(if scan == 0x36 { RightShift } else { LeftShift }),
        VK_LCONTROL => Some(LeftCtrl),
        VK_RCONTROL => Some(RightCtrl),
        VK_CONTROL => Some(if extended { RightCtrl } else { LeftCtrl }),
        VK_LMENU => Some(LeftAlt),
        VK_RMENU => Some(RightAlt),
        VK_MENU => Some(if extended { RightAlt } else { LeftAlt }),
        VK_LWIN => Some(LeftMeta),
        VK_RWIN => Some(RightMeta),
        _ => None,
    };
    if let Some(key) = modifier {
        return Some(key);
    }

    if vk != 0 && vk != VK_PACKET {
        if let Some(key) = win_vk_to_logical(vk) {
            // Extended return is keypad enter.
            if key == Enter && extended {
                return Some(NumpadEnter);
            }
            return Some(key);
        }
    }

    win_scan_to_logical(scan, extended)
}

/// Map a Windows virtual key (letters, digits, OEM and named keys).
pub fn win_vk_to_logical(vk: u16) -> Option<LogicalKey> {
    use LogicalKey::*;
    Some(match vk {
        0x31 => Key1,
        0x32 => Key2,
        0x33 => Key3,
        0x34 => Key4,
        0x35 => Key5,
        0x36 => Key6,
        0x37 => Key7,
        0x38 => Key8,
        0x39 => Key9,
        0x30 => Key0,
        0x41 => A,
        0x42 => B,
        0x43 => C,
        0x44 => D,
        0x45 => E,
        0x46 => F,
        0x47 => G,
        0x48 => H,
        0x49 => I,
        0x4A => J,
        0x4B => K,
        0x4C => L,
        0x4D => M,
        0x4E => N,
        0x4F => O,
        0x50 => P,
        0x51 => Q,
        0x52 => R,
        0x53 => S,
        0x54 => T,
        0x55 => U,
        0x56 => V,
        0x57 => W,
        0x58 => X,
        0x59 => Y,
        0x5A => Z,
        VK_BACK => Backspace,
        VK_TAB => Tab,
        VK_RETURN => Enter,
        VK_ESCAPE => Escape,
        VK_SPACE => Space,
        VK_CAPITAL => CapsLock,
        VK_OEM_MINUS => Minus,
        VK_OEM_PLUS => Equal,
        VK_OEM_4 => LeftBracket,
        VK_OEM_6 => RightBracket,
        VK_OEM_5 => Backslash,
        VK_OEM_1 => Semicolon,
        VK_OEM_7 => Quote,
        VK_OEM_3 => Grave,
        VK_OEM_COMMA => Comma,
        VK_OEM_PERIOD => Period,
        VK_OEM_2 => Slash,
        VK_OEM_102 => Backslash,
        VK_INSERT => Insert,
        VK_DELETE => Delete,
        VK_HOME => Home,
        VK_END => End,
        VK_PRIOR => PageUp,
        VK_NEXT => PageDown,
        VK_UP => ArrowUp,
        VK_DOWN => ArrowDown,
        VK_LEFT => ArrowLeft,
        VK_RIGHT => ArrowRight,
        VK_SNAPSHOT => PrintScreen,
        VK_SCROLL => ScrollLock,
        VK_PAUSE => Pause,
        VK_NUMLOCK => NumLock,
        0x60 => Numpad0,
        0x61 => Numpad1,
        0x62 => Numpad2,
        0x63 => Numpad3,
        0x64 => Numpad4,
        0x65 => Numpad5,
        0x66 => Numpad6,
        0x67 => Numpad7,
        0x68 => Numpad8,
        0x69 => Numpad9,
        VK_ADD => NumpadAdd,
        VK_SUBTRACT => NumpadSubtract,
        VK_MULTIPLY => NumpadMultiply,
        VK_DIVIDE => NumpadDivide,
        VK_DECIMAL => NumpadDecimal,
        0x70 => F1,
        0x71 => F2,
        0x72 => F3,
        0x73 => F4,
        0x74 => F5,
        0x75 => F6,
        0x76 => F7,
        0x77 => F8,
        0x78 => F9,
        0x79 => F10,
        0x7A => F11,
        0x7B => F12,
        0x7C => F13,
        0x7D => F14,
        0x7E => F15,
        0x7F => F16,
        0x80 => F17,
        0x81 => F18,
        0x82 => F19,
        0x83 => F20,
        0x84 => F21,
        0x85 => F22,
        0x86 => F23,
        0x87 => F24,
        VK_VOLUME_MUTE => VolumeMute,
        VK_VOLUME_DOWN => VolumeDown,
        VK_VOLUME_UP => VolumeUp,
        VK_MEDIA_NEXT_TRACK => MediaNext,
        VK_MEDIA_PREV_TRACK => MediaPrev,
        VK_MEDIA_PLAY_PAUSE => MediaPlayPause,
        _ => return None,
    })
}

/// Map a set-1 hardware scan code into a logical key. The extended flag
/// disambiguates the navigation cluster from the numeric keypad.
pub fn win_scan_to_logical(scan: u16, extended: bool) -> Option<LogicalKey> {
    use LogicalKey::*;
    Some(match scan {
        0x01 => Escape,
        0x02 => Key1,
        0x03 => Key2,
        0x04 => Key3,
        0x05 => Key4,
        0x06 => Key5,
        0x07 => Key6,
        0x08 => Key7,
        0x09 => Key8,
        0x0A => Key9,
        0x0B => Key0,
        0x0C => Minus,
        0x0D => Equal,
        0x0E => Backspace,
        0x0F => Tab,
        0x10 => Q,
        0x11 => W,
        0x12 => E,
        0x13 => R,
        0x14 => T,
        0x15 => Y,
        0x16 => U,
        0x17 => I,
        0x18 => O,
        0x19 => P,
        0x1A => LeftBracket,
        0x1B => RightBracket,
        0x1C if extended => NumpadEnter,
        0x1C => Enter,
        0x1D if extended => RightCtrl,
        0x1D => LeftCtrl,
        0x1E => A,
        0x1F => S,
        0x20 => D,
        0x21 => F,
        0x22 => G,
        0x23 => H,
        0x24 => J,
        0x25 => K,
        0x26 => L,
        0x27 => Semicolon,
        0x28 => Quote,
        0x29 => Grave,
        0x2A => LeftShift,
        0x2B => Backslash,
        0x2C => Z,
        0x2D => X,
        0x2E => C,
        0x2F => V,
        0x30 => B,
        0x31 => N,
        0x32 => M,
        0x33 => Comma,
        0x34 => Period,
        0x35 if extended => NumpadDivide,
        0x35 => Slash,
        0x36 => RightShift,
        0x37 if extended => PrintScreen,
        0x37 => NumpadMultiply,
        0x38 if extended => RightAlt,
        0x38 => LeftAlt,
        0x39 => Space,
        0x3A => CapsLock,
        0x3B => F1,
        0x3C => F2,
        0x3D => F3,
        0x3E => F4,
        0x3F => F5,
        0x40 => F6,
        0x41 => F7,
        0x42 => F8,
        0x43 => F9,
        0x44 => F10,
        0x45 => NumLock,
        0x46 => ScrollLock,
        0x47 if extended => Home,
        0x47 => Numpad7,
        0x48 if extended => ArrowUp,
        0x48 => Numpad8,
        0x49 if extended => PageUp,
        0x49 => Numpad9,
        0x4A => NumpadSubtract,
        0x4B if extended => ArrowLeft,
        0x4B => Numpad4,
        0x4C => Numpad5,
        0x4D if extended => ArrowRight,
        0x4D => Numpad6,
        0x4E => NumpadAdd,
        0x4F if extended => End,
        0x4F => Numpad1,
        0x50 if extended => ArrowDown,
        0x50 => Numpad2,
        0x51 if extended => PageDown,
        0x51 => Numpad3,
        0x52 if extended => Insert,
        0x52 => Numpad0,
        0x53 if extended => Delete,
        0x53 => NumpadDecimal,
        0x57 => F11,
        0x58 => F12,
        0x64 => F13,
        0x65 => F14,
        0x66 => F15,
        0x67 => F16,
        0x68 => F17,
        0x69 => F18,
        0x6A => F19,
        0x6B => F20,
        0x6C => F21,
        0x6D => F22,
        0x6E => F23,
        0x6F => F24,
        0x5B => LeftMeta,
        0x5C => RightMeta,
        _ => return None,
    })
}

/// Modifier role for a logical modifier key.
pub fn logical_modifier_role(key: LogicalKey) -> Option<ModifierRole> {
    match key {
        LogicalKey::LeftCtrl | LogicalKey::RightCtrl => Some(ModifierRole::Ctrl),
        LogicalKey::LeftAlt | LogicalKey::RightAlt => Some(ModifierRole::Alt),
        LogicalKey::LeftShift | LogicalKey::RightShift => Some(ModifierRole::Shift),
        LogicalKey::LeftMeta | LogicalKey::RightMeta => Some(ModifierRole::Meta),
        _ => None,
    }
}

/// Windows modifier role for a virtual key/scan pair.
pub fn win_modifier_role(vk: u16, scan: u16, extended: bool) -> Option<ModifierRole> {
    logical_modifier_role(win_translate(vk, scan, extended)?)
}

// ---------------------------------------------------------------------------
// Linux evdev
// ---------------------------------------------------------------------------

/// Translate a Linux evdev key code (`input-event-codes.h`, `KEY_*`) into a
/// logical key.
pub fn linux_keycode_to_logical(code: u16) -> Option<LogicalKey> {
    use LogicalKey::*;
    Some(match code {
        1 => Escape,
        2 => Key1,
        3 => Key2,
        4 => Key3,
        5 => Key4,
        6 => Key5,
        7 => Key6,
        8 => Key7,
        9 => Key8,
        10 => Key9,
        11 => Key0,
        12 => Minus,
        13 => Equal,
        14 => Backspace,
        15 => Tab,
        16 => Q,
        17 => W,
        18 => E,
        19 => R,
        20 => T,
        21 => Y,
        22 => U,
        23 => I,
        24 => O,
        25 => P,
        26 => LeftBracket,
        27 => RightBracket,
        28 => Enter,
        29 => LeftCtrl,
        30 => A,
        31 => S,
        32 => D,
        33 => F,
        34 => G,
        35 => H,
        36 => J,
        37 => K,
        38 => L,
        39 => Semicolon,
        40 => Quote,
        41 => Grave,
        42 => LeftShift,
        43 => Backslash,
        44 => Z,
        45 => X,
        46 => C,
        47 => V,
        48 => B,
        49 => N,
        50 => M,
        51 => Comma,
        52 => Period,
        53 => Slash,
        54 => RightShift,
        55 => NumpadMultiply,
        56 => LeftAlt,
        57 => Space,
        58 => CapsLock,
        59 => F1,
        60 => F2,
        61 => F3,
        62 => F4,
        63 => F5,
        64 => F6,
        65 => F7,
        66 => F8,
        67 => F9,
        68 => F10,
        69 => NumLock,
        70 => ScrollLock,
        71 => Numpad7,
        72 => Numpad8,
        73 => Numpad9,
        74 => NumpadSubtract,
        75 => Numpad4,
        76 => Numpad5,
        77 => Numpad6,
        78 => NumpadAdd,
        79 => Numpad1,
        80 => Numpad2,
        81 => Numpad3,
        82 => Numpad0,
        83 => NumpadDecimal,
        87 => F11,
        88 => F12,
        96 => NumpadEnter,
        97 => RightCtrl,
        98 => NumpadDivide,
        99 => PrintScreen,
        100 => RightAlt,
        102 => Home,
        103 => ArrowUp,
        104 => PageUp,
        105 => ArrowLeft,
        106 => ArrowRight,
        107 => End,
        108 => ArrowDown,
        109 => PageDown,
        110 => Insert,
        111 => Delete,
        113 => VolumeMute,
        114 => VolumeDown,
        115 => VolumeUp,
        119 => Pause,
        125 => LeftMeta,
        126 => RightMeta,
        163 => MediaNext,
        164 => MediaPlayPause,
        165 => MediaPrev,
        183 => F13,
        184 => F14,
        185 => F15,
        186 => F16,
        187 => F17,
        188 => F18,
        189 => F19,
        190 => F20,
        191 => F21,
        192 => F22,
        193 => F23,
        194 => F24,
        _ => return None,
    })
}

/// Translate a logical key into a Linux evdev key code.
pub fn logical_to_linux_keycode(key: LogicalKey) -> Option<u16> {
    use LogicalKey::*;
    Some(match key {
        Escape => 1,
        Key1 => 2,
        Key2 => 3,
        Key3 => 4,
        Key4 => 5,
        Key5 => 6,
        Key6 => 7,
        Key7 => 8,
        Key8 => 9,
        Key9 => 10,
        Key0 => 11,
        Minus => 12,
        Equal => 13,
        Backspace => 14,
        Tab => 15,
        Q => 16,
        W => 17,
        E => 18,
        R => 19,
        T => 20,
        Y => 21,
        U => 22,
        I => 23,
        O => 24,
        P => 25,
        LeftBracket => 26,
        RightBracket => 27,
        Enter => 28,
        LeftCtrl => 29,
        A => 30,
        S => 31,
        D => 32,
        F => 33,
        G => 34,
        H => 35,
        J => 36,
        K => 37,
        L => 38,
        Semicolon => 39,
        Quote => 40,
        Grave => 41,
        LeftShift => 42,
        Backslash => 43,
        Z => 44,
        X => 45,
        C => 46,
        V => 47,
        B => 48,
        N => 49,
        M => 50,
        Comma => 51,
        Period => 52,
        Slash => 53,
        RightShift => 54,
        NumpadMultiply => 55,
        LeftAlt => 56,
        Space => 57,
        CapsLock => 58,
        F1 => 59,
        F2 => 60,
        F3 => 61,
        F4 => 62,
        F5 => 63,
        F6 => 64,
        F7 => 65,
        F8 => 66,
        F9 => 67,
        F10 => 68,
        NumLock => 69,
        ScrollLock => 70,
        Numpad7 => 71,
        Numpad8 => 72,
        Numpad9 => 73,
        NumpadSubtract => 74,
        Numpad4 => 75,
        Numpad5 => 76,
        Numpad6 => 77,
        NumpadAdd => 78,
        Numpad1 => 79,
        Numpad2 => 80,
        Numpad3 => 81,
        Numpad0 => 82,
        NumpadDecimal => 83,
        F11 => 87,
        F12 => 88,
        NumpadEnter => 96,
        RightCtrl => 97,
        NumpadDivide => 98,
        PrintScreen => 99,
        RightAlt => 100,
        Home => 102,
        ArrowUp => 103,
        PageUp => 104,
        ArrowLeft => 105,
        ArrowRight => 106,
        End => 107,
        ArrowDown => 108,
        PageDown => 109,
        Insert => 110,
        Delete => 111,
        VolumeMute => 113,
        VolumeDown => 114,
        VolumeUp => 115,
        Pause => 119,
        LeftMeta => 125,
        RightMeta => 126,
        MediaNext => 163,
        MediaPlayPause => 164,
        MediaPrev => 165,
        F13 => 183,
        F14 => 184,
        F15 => 185,
        F16 => 186,
        F17 => 187,
        F18 => 188,
        F19 => 189,
        F20 => 190,
        F21 => 191,
        F22 => 192,
        F23 => 193,
        F24 => 194,
    })
}

// ---------------------------------------------------------------------------
// Full logical key catalogue
// ---------------------------------------------------------------------------

/// Every `LogicalKey` variant, in protocol order. Useful for exhaustive
/// round-trip tests and for generating remapper UI tables.
pub const ALL_LOGICAL_KEYS: [LogicalKey; 121] = [
    LogicalKey::A,
    LogicalKey::B,
    LogicalKey::C,
    LogicalKey::D,
    LogicalKey::E,
    LogicalKey::F,
    LogicalKey::G,
    LogicalKey::H,
    LogicalKey::I,
    LogicalKey::J,
    LogicalKey::K,
    LogicalKey::L,
    LogicalKey::M,
    LogicalKey::N,
    LogicalKey::O,
    LogicalKey::P,
    LogicalKey::Q,
    LogicalKey::R,
    LogicalKey::S,
    LogicalKey::T,
    LogicalKey::U,
    LogicalKey::V,
    LogicalKey::W,
    LogicalKey::X,
    LogicalKey::Y,
    LogicalKey::Z,
    LogicalKey::Key0,
    LogicalKey::Key1,
    LogicalKey::Key2,
    LogicalKey::Key3,
    LogicalKey::Key4,
    LogicalKey::Key5,
    LogicalKey::Key6,
    LogicalKey::Key7,
    LogicalKey::Key8,
    LogicalKey::Key9,
    LogicalKey::F1,
    LogicalKey::F2,
    LogicalKey::F3,
    LogicalKey::F4,
    LogicalKey::F5,
    LogicalKey::F6,
    LogicalKey::F7,
    LogicalKey::F8,
    LogicalKey::F9,
    LogicalKey::F10,
    LogicalKey::F11,
    LogicalKey::F12,
    LogicalKey::F13,
    LogicalKey::F14,
    LogicalKey::F15,
    LogicalKey::F16,
    LogicalKey::F17,
    LogicalKey::F18,
    LogicalKey::F19,
    LogicalKey::F20,
    LogicalKey::F21,
    LogicalKey::F22,
    LogicalKey::F23,
    LogicalKey::F24,
    LogicalKey::Enter,
    LogicalKey::Escape,
    LogicalKey::Backspace,
    LogicalKey::Tab,
    LogicalKey::Space,
    LogicalKey::Minus,
    LogicalKey::Equal,
    LogicalKey::LeftBracket,
    LogicalKey::RightBracket,
    LogicalKey::Backslash,
    LogicalKey::Semicolon,
    LogicalKey::Quote,
    LogicalKey::Grave,
    LogicalKey::Comma,
    LogicalKey::Period,
    LogicalKey::Slash,
    LogicalKey::CapsLock,
    LogicalKey::Insert,
    LogicalKey::Delete,
    LogicalKey::Home,
    LogicalKey::End,
    LogicalKey::PageUp,
    LogicalKey::PageDown,
    LogicalKey::ArrowUp,
    LogicalKey::ArrowDown,
    LogicalKey::ArrowLeft,
    LogicalKey::ArrowRight,
    LogicalKey::PrintScreen,
    LogicalKey::ScrollLock,
    LogicalKey::Pause,
    LogicalKey::NumLock,
    LogicalKey::Numpad0,
    LogicalKey::Numpad1,
    LogicalKey::Numpad2,
    LogicalKey::Numpad3,
    LogicalKey::Numpad4,
    LogicalKey::Numpad5,
    LogicalKey::Numpad6,
    LogicalKey::Numpad7,
    LogicalKey::Numpad8,
    LogicalKey::Numpad9,
    LogicalKey::NumpadAdd,
    LogicalKey::NumpadSubtract,
    LogicalKey::NumpadMultiply,
    LogicalKey::NumpadDivide,
    LogicalKey::NumpadDecimal,
    LogicalKey::NumpadEnter,
    LogicalKey::LeftCtrl,
    LogicalKey::RightCtrl,
    LogicalKey::LeftAlt,
    LogicalKey::RightAlt,
    LogicalKey::LeftShift,
    LogicalKey::RightShift,
    LogicalKey::LeftMeta,
    LogicalKey::RightMeta,
    LogicalKey::VolumeUp,
    LogicalKey::VolumeDown,
    LogicalKey::VolumeMute,
    LogicalKey::MediaPlayPause,
    LogicalKey::MediaNext,
    LogicalKey::MediaPrev,
];

/// Convenience: modifier mask containing only the role of `key`, if any.
pub fn modifier_mask_for_key(key: LogicalKey) -> ModifierMask {
    let mut mask = ModifierMask::EMPTY;
    match logical_modifier_role(key) {
        Some(ModifierRole::Ctrl) => mask.ctrl = true,
        Some(ModifierRole::Alt) => mask.alt = true,
        Some(ModifierRole::Shift) => mask.shift = true,
        Some(ModifierRole::Meta) => mask.meta = true,
        None => {}
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_logical_keys_are_listed() {
        let mut unique = std::collections::BTreeSet::new();
        for key in ALL_LOGICAL_KEYS {
            assert!(unique.insert(key), "duplicate {key:?}");
        }
        assert_eq!(unique.len(), ALL_LOGICAL_KEYS.len());
    }

    #[test]
    fn mac_round_trip_letters_modifiers_arrows_function_keys() {
        for key in ALL_LOGICAL_KEYS {
            let code = logical_to_mac_keycode(key)
                .unwrap_or_else(|| panic!("missing mac keycode for {key:?}"));
            let back = mac_keycode_to_logical(code)
                .unwrap_or_else(|| panic!("missing logical key for mac code {code}"));
            assert_eq!(back, key, "mac round-trip failed for {key:?}");
        }
        // Spot check the physical key codes.
        assert_eq!(logical_to_mac_keycode(LogicalKey::A), Some(0));
        assert_eq!(logical_to_mac_keycode(LogicalKey::C), Some(8));
        assert_eq!(logical_to_mac_keycode(LogicalKey::LeftMeta), Some(55));
        assert_eq!(logical_to_mac_keycode(LogicalKey::RightCtrl), Some(62));
        assert_eq!(logical_to_mac_keycode(LogicalKey::ArrowUp), Some(126));
        assert_eq!(logical_to_mac_keycode(LogicalKey::F12), Some(111));
    }

    #[test]
    fn mac_flags_round_trip_modifiers() {
        let mods = ModifierMask {
            ctrl: true,
            alt: true,
            shift: true,
            meta: true,
        };
        let flags = modifiers_to_mac_flags(mods);
        assert_eq!(mac_flags_to_modifiers(flags), mods);
        assert_eq!(
            flags,
            MAC_FLAG_CONTROL | MAC_FLAG_OPTION | MAC_FLAG_SHIFT | MAC_FLAG_COMMAND
        );
        assert_eq!(mac_flags_to_modifiers(0), ModifierMask::EMPTY);
    }

    #[test]
    fn windows_round_trip_letters_modifiers_arrows_function_keys() {
        for key in ALL_LOGICAL_KEYS {
            let code = logical_to_win(key);
            let back = win_translate(code.vk, code.scan, code.extended)
                .unwrap_or_else(|| panic!("missing logical key for win code {code:?}"));
            // NumpadEnter and Enter share VK_RETURN but are disambiguated by
            // the extended flag, so the full round-trip must be exact.
            assert_eq!(
                back, key,
                "windows round-trip failed for {key:?} ({code:?})"
            );
        }
        assert_eq!(logical_to_win(LogicalKey::C).vk, 0x43);
        assert_eq!(logical_to_win(LogicalKey::C).scan, 0x2E);
        assert_eq!(logical_to_win(LogicalKey::RightCtrl).extended, true);
        assert_eq!(
            win_translate(VK_CONTROL, 0x1D, true),
            Some(LogicalKey::RightCtrl)
        );
        assert_eq!(
            win_translate(VK_CONTROL, 0x1D, false),
            Some(LogicalKey::LeftCtrl)
        );
    }

    #[test]
    fn windows_scan_fallback() {
        assert_eq!(win_translate(0, 0x1E, false), Some(LogicalKey::A));
        assert_eq!(
            win_translate(VK_PACKET, 0x48, true),
            Some(LogicalKey::ArrowUp)
        );
        assert_eq!(
            win_translate(VK_PACKET, 0x48, false),
            Some(LogicalKey::Numpad8)
        );
    }

    #[test]
    fn linux_round_trip_letters_modifiers_arrows_function_keys() {
        for key in ALL_LOGICAL_KEYS {
            let code = logical_to_linux_keycode(key)
                .unwrap_or_else(|| panic!("missing linux keycode for {key:?}"));
            let back = linux_keycode_to_logical(code)
                .unwrap_or_else(|| panic!("missing logical key for linux code {code}"));
            assert_eq!(back, key, "linux round-trip failed for {key:?}");
        }
        assert_eq!(logical_to_linux_keycode(LogicalKey::A), Some(30));
        assert_eq!(logical_to_linux_keycode(LogicalKey::C), Some(46));
        assert_eq!(logical_to_linux_keycode(LogicalKey::LeftCtrl), Some(29));
        assert_eq!(logical_to_linux_keycode(LogicalKey::ArrowUp), Some(103));
        assert_eq!(logical_to_linux_keycode(LogicalKey::F12), Some(88));
    }

    #[test]
    fn modifier_roles() {
        assert_eq!(
            logical_modifier_role(LogicalKey::LeftMeta),
            Some(ModifierRole::Meta)
        );
        assert_eq!(
            win_modifier_role(VK_RSHIFT, 0x36, false),
            Some(ModifierRole::Shift)
        );
        assert!(modifier_mask_for_key(LogicalKey::RightAlt).alt);
        assert!(modifier_mask_for_key(LogicalKey::C).is_empty());
    }
}
