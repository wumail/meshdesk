//! Cross-OS shortcut matrix remapping and stuck-modifier protection.
//!
//! The engine works exclusively in `LogicalKey` space. Platform capture
//! translates physical events into logical chords, this module resolves the
//! active `RemapProfile` and produces the chord the target machine should
//! receive, and the injector translates that chord to its native API.
//!
//! Two details matter for real-world usability:
//! * `app_filter` rules (terminal `Ctrl+C`) must win over generic rules.
//! * key-up must release exactly what key-down emitted, even when the user
//!   releases modifiers out of order or switches profiles mid-hold.

use std::collections::{BTreeMap, HashSet};

use meshdesk_proto::{
    KeyChord, KeyRemapTestResult, LogicalKey, ModifierMask, ModifierRole, ModifierSwap, OsKind,
    RemapMatrixConfig, RemapProfile, RemapTarget, ShortcutRule,
};

use crate::keymap::logical_modifier_role;

/// Default foreground-app filter for shell/terminal windows. Matched
/// case-insensitively against pipe-separated tokens.
pub const TERMINAL_APP_FILTER: &str = "terminal|wezterm|wt.exe|powershell|cmd.exe|alacritty";

fn mask(ctrl: bool, alt: bool, shift: bool, meta: bool) -> ModifierMask {
    ModifierMask {
        ctrl,
        alt,
        shift,
        meta,
    }
}

fn chord(key: LogicalKey, mods: ModifierMask) -> KeyChord {
    KeyChord { key, mods }
}

fn key_with_mods(key: LogicalKey, ctrl: bool, alt: bool, shift: bool, meta: bool) -> KeyChord {
    chord(key, mask(ctrl, alt, shift, meta))
}

fn rule(
    id: &str,
    description: &str,
    from: KeyChord,
    to: RemapTarget,
    app_filter: Option<&str>,
) -> ShortcutRule {
    ShortcutRule {
        id: id.to_string(),
        enabled: true,
        description: description.to_string(),
        from,
        to,
        app_filter: app_filter.map(str::to_string),
    }
}

fn chord_rule(id: &str, description: &str, from: KeyChord, to: KeyChord) -> ShortcutRule {
    rule(id, description, from, RemapTarget::Chord(to), None)
}

/// Build the built-in matrix used by a fresh MeshDesk install.
///
/// Profiles are searched in this order by [`RemapEngine`]:
/// 1. a profile pinned to a specific target node (`target_node_id`),
/// 2. a profile matching the `(source_os, target_os)` pair,
/// 3. the `passthrough` identity profile.
pub fn default_matrix_config() -> RemapMatrixConfig {
    let cmd = |key: LogicalKey| key_with_mods(key, false, false, false, true);
    let cmd_shift = |key: LogicalKey| key_with_mods(key, false, false, true, true);
    let opt = |key: LogicalKey| key_with_mods(key, false, true, false, false);
    let ctrl = |key: LogicalKey| key_with_mods(key, true, false, false, false);
    let alt = |key: LogicalKey| key_with_mods(key, false, true, false, false);
    let ctrl_shift = |key: LogicalKey| key_with_mods(key, true, false, true, false);
    let meta_shift = |key: LogicalKey| key_with_mods(key, false, false, true, true);
    let meta = |key: LogicalKey| key_with_mods(key, false, false, false, true);
    let plain = |key: LogicalKey| key_with_mods(key, false, false, false, false);

    // -- macOS -> Windows ---------------------------------------------------
    let mut mac_to_win_rules = vec![
        // Terminal Ctrl+C must be swallowed/forwarded as Ctrl+C and must never
        // become Win+C. App-filtered rules are evaluated before generic ones.
        rule(
            "mac-terminal-ctrl-c-passthrough",
            "Terminal: physical Ctrl+C is forwarded as Ctrl+C",
            ctrl(LogicalKey::C),
            RemapTarget::Passthrough,
            Some(TERMINAL_APP_FILTER),
        ),
        chord_rule(
            "mac-cmd-tab",
            "Cmd+Tab -> Alt+Tab",
            cmd(LogicalKey::Tab),
            alt(LogicalKey::Tab),
        ),
        chord_rule(
            "mac-cmd-shift-tab",
            "Cmd+Shift+Tab -> Alt+Shift+Tab",
            cmd_shift(LogicalKey::Tab),
            key_with_mods(LogicalKey::Tab, false, true, true, false),
        ),
        chord_rule(
            "mac-cmd-q",
            "Cmd+Q -> Alt+F4",
            cmd(LogicalKey::Q),
            alt(LogicalKey::F4),
        ),
        chord_rule(
            "mac-cmd-c",
            "Cmd+C -> Ctrl+C",
            cmd(LogicalKey::C),
            ctrl(LogicalKey::C),
        ),
        chord_rule(
            "mac-cmd-v",
            "Cmd+V -> Ctrl+V",
            cmd(LogicalKey::V),
            ctrl(LogicalKey::V),
        ),
        chord_rule(
            "mac-cmd-x",
            "Cmd+X -> Ctrl+X",
            cmd(LogicalKey::X),
            ctrl(LogicalKey::X),
        ),
        chord_rule(
            "mac-cmd-z",
            "Cmd+Z -> Ctrl+Z",
            cmd(LogicalKey::Z),
            ctrl(LogicalKey::Z),
        ),
        chord_rule(
            "mac-cmd-shift-z",
            "Cmd+Shift+Z -> Ctrl+Y",
            cmd_shift(LogicalKey::Z),
            ctrl(LogicalKey::Y),
        ),
        chord_rule(
            "mac-cmd-s",
            "Cmd+S -> Ctrl+S",
            cmd(LogicalKey::S),
            ctrl(LogicalKey::S),
        ),
        chord_rule(
            "mac-cmd-f",
            "Cmd+F -> Ctrl+F",
            cmd(LogicalKey::F),
            ctrl(LogicalKey::F),
        ),
        chord_rule(
            "mac-cmd-a",
            "Cmd+A -> Ctrl+A",
            cmd(LogicalKey::A),
            ctrl(LogicalKey::A),
        ),
        chord_rule(
            "mac-cmd-w",
            "Cmd+W -> Ctrl+W",
            cmd(LogicalKey::W),
            ctrl(LogicalKey::W),
        ),
        chord_rule(
            "mac-cmd-t",
            "Cmd+T -> Ctrl+T",
            cmd(LogicalKey::T),
            ctrl(LogicalKey::T),
        ),
        chord_rule(
            "mac-cmd-n",
            "Cmd+N -> Ctrl+N",
            cmd(LogicalKey::N),
            ctrl(LogicalKey::N),
        ),
        chord_rule(
            "mac-cmd-r",
            "Cmd+R -> Ctrl+R",
            cmd(LogicalKey::R),
            ctrl(LogicalKey::R),
        ),
        chord_rule(
            "mac-cmd-left",
            "Cmd+Left -> Home",
            cmd(LogicalKey::ArrowLeft),
            plain(LogicalKey::Home),
        ),
        chord_rule(
            "mac-cmd-right",
            "Cmd+Right -> End",
            cmd(LogicalKey::ArrowRight),
            plain(LogicalKey::End),
        ),
        chord_rule(
            "mac-cmd-backspace",
            "Cmd+Backspace -> Delete",
            cmd(LogicalKey::Backspace),
            plain(LogicalKey::Delete),
        ),
        chord_rule(
            "mac-opt-left",
            "Opt+Left -> Ctrl+Left",
            opt(LogicalKey::ArrowLeft),
            ctrl(LogicalKey::ArrowLeft),
        ),
        chord_rule(
            "mac-opt-right",
            "Opt+Right -> Ctrl+Right",
            opt(LogicalKey::ArrowRight),
            ctrl(LogicalKey::ArrowRight),
        ),
    ];
    mac_to_win_rules.sort_by_key(|r| if r.app_filter.is_some() { 0 } else { 1 });

    let mac_to_win = RemapProfile {
        id: "mac_to_win".to_string(),
        name: "macOS -> Windows".to_string(),
        source_os: OsKind::MacOs,
        target_os: OsKind::Windows,
        target_node_id: None,
        modifier_swap: ModifierSwap {
            ctrl: ModifierRole::Meta,
            alt: ModifierRole::Alt,
            shift: ModifierRole::Shift,
            meta: ModifierRole::Ctrl,
        },
        shortcut_rules: mac_to_win_rules,
        scroll_invert: true,
    };

    // -- Windows -> macOS ---------------------------------------------------
    let mut win_to_mac_rules = vec![
        chord_rule(
            "win-ctrl-tab",
            "Ctrl+Tab -> Cmd+Tab",
            ctrl(LogicalKey::Tab),
            meta(LogicalKey::Tab),
        ),
        chord_rule(
            "win-alt-tab",
            "Alt+Tab -> Cmd+Tab",
            alt(LogicalKey::Tab),
            meta(LogicalKey::Tab),
        ),
        chord_rule(
            "win-alt-f4",
            "Alt+F4 -> Cmd+Q",
            alt(LogicalKey::F4),
            meta(LogicalKey::Q),
        ),
        chord_rule(
            "win-ctrl-c",
            "Ctrl+C -> Cmd+C",
            ctrl(LogicalKey::C),
            meta(LogicalKey::C),
        ),
        chord_rule(
            "win-ctrl-v",
            "Ctrl+V -> Cmd+V",
            ctrl(LogicalKey::V),
            meta(LogicalKey::V),
        ),
        chord_rule(
            "win-ctrl-x",
            "Ctrl+X -> Cmd+X",
            ctrl(LogicalKey::X),
            meta(LogicalKey::X),
        ),
        chord_rule(
            "win-ctrl-z",
            "Ctrl+Z -> Cmd+Z",
            ctrl(LogicalKey::Z),
            meta(LogicalKey::Z),
        ),
        chord_rule(
            "win-ctrl-shift-z",
            "Ctrl+Shift+Z -> Cmd+Shift+Z",
            ctrl_shift(LogicalKey::Z),
            meta_shift(LogicalKey::Z),
        ),
        chord_rule(
            "win-ctrl-y",
            "Ctrl+Y -> Cmd+Shift+Z",
            ctrl(LogicalKey::Y),
            meta_shift(LogicalKey::Z),
        ),
        chord_rule(
            "win-ctrl-s",
            "Ctrl+S -> Cmd+S",
            ctrl(LogicalKey::S),
            meta(LogicalKey::S),
        ),
        chord_rule(
            "win-ctrl-f",
            "Ctrl+F -> Cmd+F",
            ctrl(LogicalKey::F),
            meta(LogicalKey::F),
        ),
        chord_rule(
            "win-ctrl-a",
            "Ctrl+A -> Cmd+A",
            ctrl(LogicalKey::A),
            meta(LogicalKey::A),
        ),
        chord_rule(
            "win-ctrl-w",
            "Ctrl+W -> Cmd+W",
            ctrl(LogicalKey::W),
            meta(LogicalKey::W),
        ),
        chord_rule(
            "win-ctrl-t",
            "Ctrl+T -> Cmd+T",
            ctrl(LogicalKey::T),
            meta(LogicalKey::T),
        ),
        chord_rule(
            "win-ctrl-n",
            "Ctrl+N -> Cmd+N",
            ctrl(LogicalKey::N),
            meta(LogicalKey::N),
        ),
        chord_rule(
            "win-ctrl-r",
            "Ctrl+R -> Cmd+R",
            ctrl(LogicalKey::R),
            meta(LogicalKey::R),
        ),
    ];
    win_to_mac_rules.sort_by_key(|r| if r.app_filter.is_some() { 0 } else { 1 });

    let win_to_mac = RemapProfile {
        id: "win_to_mac".to_string(),
        name: "Windows -> macOS".to_string(),
        source_os: OsKind::Windows,
        target_os: OsKind::MacOs,
        target_node_id: None,
        modifier_swap: ModifierSwap {
            ctrl: ModifierRole::Meta,
            alt: ModifierRole::Alt,
            shift: ModifierRole::Shift,
            meta: ModifierRole::Ctrl,
        },
        shortcut_rules: win_to_mac_rules,
        scroll_invert: true,
    };

    // -- macOS -> Linux -----------------------------------------------------
    let mut mac_to_linux_rules = vec![
        rule(
            "mac-linux-terminal-ctrl-c-passthrough",
            "Terminal: physical Ctrl+C is forwarded as Ctrl+C",
            ctrl(LogicalKey::C),
            RemapTarget::Passthrough,
            Some(TERMINAL_APP_FILTER),
        ),
        chord_rule(
            "mac-linux-cmd-c",
            "Cmd+C -> Ctrl+C",
            cmd(LogicalKey::C),
            ctrl(LogicalKey::C),
        ),
        chord_rule(
            "mac-linux-cmd-v",
            "Cmd+V -> Ctrl+V",
            cmd(LogicalKey::V),
            ctrl(LogicalKey::V),
        ),
        chord_rule(
            "mac-linux-cmd-x",
            "Cmd+X -> Ctrl+X",
            cmd(LogicalKey::X),
            ctrl(LogicalKey::X),
        ),
        chord_rule(
            "mac-linux-cmd-z",
            "Cmd+Z -> Ctrl+Z",
            cmd(LogicalKey::Z),
            ctrl(LogicalKey::Z),
        ),
        chord_rule(
            "mac-linux-cmd-s",
            "Cmd+S -> Ctrl+S",
            cmd(LogicalKey::S),
            ctrl(LogicalKey::S),
        ),
        chord_rule(
            "mac-linux-cmd-f",
            "Cmd+F -> Ctrl+F",
            cmd(LogicalKey::F),
            ctrl(LogicalKey::F),
        ),
        chord_rule(
            "mac-linux-cmd-a",
            "Cmd+A -> Ctrl+A",
            cmd(LogicalKey::A),
            ctrl(LogicalKey::A),
        ),
        chord_rule(
            "mac-linux-cmd-w",
            "Cmd+W -> Ctrl+W",
            cmd(LogicalKey::W),
            ctrl(LogicalKey::W),
        ),
        chord_rule(
            "mac-linux-cmd-t",
            "Cmd+T -> Ctrl+T",
            cmd(LogicalKey::T),
            ctrl(LogicalKey::T),
        ),
        chord_rule(
            "mac-linux-cmd-tab",
            "Cmd+Tab -> Alt+Tab",
            cmd(LogicalKey::Tab),
            alt(LogicalKey::Tab),
        ),
        chord_rule(
            "mac-linux-cmd-q",
            "Cmd+Q -> Alt+F4",
            cmd(LogicalKey::Q),
            alt(LogicalKey::F4),
        ),
        chord_rule(
            "mac-linux-cmd-left",
            "Cmd+Left -> Home",
            cmd(LogicalKey::ArrowLeft),
            plain(LogicalKey::Home),
        ),
        chord_rule(
            "mac-linux-cmd-right",
            "Cmd+Right -> End",
            cmd(LogicalKey::ArrowRight),
            plain(LogicalKey::End),
        ),
        chord_rule(
            "mac-linux-cmd-backspace",
            "Cmd+Backspace -> Delete",
            cmd(LogicalKey::Backspace),
            plain(LogicalKey::Delete),
        ),
    ];
    mac_to_linux_rules.sort_by_key(|r| if r.app_filter.is_some() { 0 } else { 1 });

    let mac_to_linux = RemapProfile {
        id: "mac_to_linux".to_string(),
        name: "macOS -> Linux".to_string(),
        source_os: OsKind::MacOs,
        target_os: OsKind::Linux,
        target_node_id: None,
        modifier_swap: ModifierSwap {
            ctrl: ModifierRole::Ctrl,
            alt: ModifierRole::Alt,
            shift: ModifierRole::Shift,
            meta: ModifierRole::Ctrl,
        },
        shortcut_rules: mac_to_linux_rules,
        scroll_invert: false,
    };

    // -- Identity -----------------------------------------------------------
    let passthrough = RemapProfile {
        id: "passthrough".to_string(),
        name: "Passthrough (same OS)".to_string(),
        source_os: OsKind::MacOs,
        target_os: OsKind::MacOs,
        target_node_id: None,
        modifier_swap: ModifierSwap::default(),
        shortcut_rules: Vec::new(),
        scroll_invert: false,
    };

    RemapMatrixConfig {
        profiles: vec![mac_to_win, win_to_mac, mac_to_linux, passthrough],
        panic_hotkey_label: "Ctrl + Alt + Shift + Esc".to_string(),
    }
}

/// Logical identity profile information returned when no configured profile
/// matches a source/target pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityProfile {
    pub id: String,
    pub name: String,
}

impl IdentityProfile {
    pub fn new() -> Self {
        Self {
            id: "identity".to_string(),
            name: "Identity (no matching profile)".to_string(),
        }
    }
}

impl Default for IdentityProfile {
    fn default() -> Self {
        Self::new()
    }
}

/// Resolve chords through the configured matrix.
#[derive(Debug, Clone)]
pub struct RemapEngine {
    config: RemapMatrixConfig,
}

impl RemapEngine {
    pub fn new(config: RemapMatrixConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &RemapMatrixConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut RemapMatrixConfig {
        &mut self.config
    }

    pub fn set_config(&mut self, config: RemapMatrixConfig) {
        self.config = config;
    }

    /// Profile priority: explicit node target > source/target OS pair >
    /// passthrough identity.
    pub fn resolve_profile(
        &self,
        source_os: OsKind,
        target_os: OsKind,
        target_node_id: Option<&str>,
    ) -> Option<&RemapProfile> {
        if let Some(node_id) = target_node_id {
            if let Some(profile) =
                self.config.profiles.iter().find(|p| {
                    p.target_node_id.as_deref() == Some(node_id) && p.source_os == source_os
                })
            {
                return Some(profile);
            }
        }

        if let Some(profile) = self.config.profiles.iter().find(|p| {
            p.target_node_id.is_none() && p.source_os == source_os && p.target_os == target_os
        }) {
            return Some(profile);
        }

        if source_os == target_os {
            // A single passthrough profile covers all same-OS pairs.
            if let Some(profile) = self
                .config
                .profiles
                .iter()
                .find(|p| p.id == "passthrough" && p.source_os == p.target_os)
            {
                return Some(profile);
            }
        }

        None
    }

    /// Whether the resolved profile is an identity profile.
    pub fn is_identity(profile: &RemapProfile) -> bool {
        profile.id == "passthrough"
            && profile.shortcut_rules.is_empty()
            && profile.modifier_swap == ModifierSwap::default()
    }

    /// Transform one key/chord through the resolved matrix.
    pub fn remap_key(
        &self,
        source_os: OsKind,
        target_os: OsKind,
        target_node_id: Option<&str>,
        key: LogicalKey,
        mods: ModifierMask,
        foreground_app: Option<&str>,
    ) -> RemapTarget {
        match self.resolve_profile(source_os, target_os, target_node_id) {
            Some(profile) => Self::remap_with_profile(profile, key, mods, foreground_app).1,
            None => RemapTarget::Passthrough,
        }
    }

    /// Apply a concrete profile. Returns `(matched_rule_id, output)`.
    pub fn remap_with_profile(
        profile: &RemapProfile,
        key: LogicalKey,
        mods: ModifierMask,
        foreground_app: Option<&str>,
    ) -> (Option<String>, RemapTarget) {
        // App-filtered rules are checked first so terminal-specific behaviour
        // wins over generic remaps.
        for rule in profile
            .shortcut_rules
            .iter()
            .filter(|r| r.app_filter.is_some())
        {
            if rule_matches(rule, key, mods, foreground_app) {
                return (Some(rule.id.clone()), rule.to.clone());
            }
        }
        for rule in profile
            .shortcut_rules
            .iter()
            .filter(|r| r.app_filter.is_none())
        {
            if rule_matches(rule, key, mods, foreground_app) {
                return (Some(rule.id.clone()), rule.to.clone());
            }
        }

        if Self::is_identity(profile) {
            return (None, RemapTarget::Passthrough);
        }

        let swapped = swap_modifiers(&profile.modifier_swap, mods);
        let out_key = remap_modifier_key(key, &profile.modifier_swap).unwrap_or(key);
        (
            None,
            RemapTarget::Chord(KeyChord {
                key: out_key,
                mods: swapped,
            }),
        )
    }

    /// UI/test helper: resolve a profile and return a protocol
    /// [`KeyRemapTestResult`].
    pub fn test_chord(
        &self,
        source_os: OsKind,
        target_os: OsKind,
        key: LogicalKey,
        mods: ModifierMask,
        foreground_app: Option<&str>,
    ) -> KeyRemapTestResult {
        self.test_chord_for_node(source_os, target_os, None, key, mods, foreground_app)
    }

    /// Like [`Self::test_chord`], but includes the target-node priority tier.
    pub fn test_chord_for_node(
        &self,
        source_os: OsKind,
        target_os: OsKind,
        target_node_id: Option<&str>,
        key: LogicalKey,
        mods: ModifierMask,
        foreground_app: Option<&str>,
    ) -> KeyRemapTestResult {
        match self.resolve_profile(source_os, target_os, target_node_id) {
            Some(profile) => {
                let (matched_rule_id, output) =
                    Self::remap_with_profile(profile, key, mods, foreground_app);
                KeyRemapTestResult {
                    profile_id: profile.id.clone(),
                    profile_name: profile.name.clone(),
                    matched_rule_id,
                    output,
                }
            }
            None => KeyRemapTestResult {
                profile_id: "identity".to_string(),
                profile_name: "Identity (no matching profile)".to_string(),
                matched_rule_id: None,
                output: RemapTarget::Passthrough,
            },
        }
    }

    /// True when scroll wheel direction should be inverted for the active
    /// target.
    pub fn scroll_invert(
        &self,
        source_os: OsKind,
        target_os: OsKind,
        target_node_id: Option<&str>,
    ) -> bool {
        self.resolve_profile(source_os, target_os, target_node_id)
            .map(|p| p.scroll_invert)
            .unwrap_or(false)
    }
}

fn rule_matches(
    rule: &ShortcutRule,
    key: LogicalKey,
    mods: ModifierMask,
    foreground_app: Option<&str>,
) -> bool {
    if !rule.enabled || rule.from.key != key || rule.from.mods != mods {
        return false;
    }
    match &rule.app_filter {
        None => true,
        Some(filter) => match foreground_app {
            None => false,
            Some(app) => app_filter_matches(filter, app),
        },
    }
}

/// Case-insensitive match against a pipe-separated token list.
pub fn app_filter_matches(filter: &str, app: &str) -> bool {
    let app = app.to_ascii_lowercase();
    filter
        .split('|')
        .map(|token| token.trim().to_ascii_lowercase())
        .filter(|token| !token.is_empty())
        .any(|token| app.contains(&token))
}

fn role_enabled(role: ModifierRole, mods: ModifierMask) -> bool {
    match role {
        ModifierRole::Ctrl => mods.ctrl,
        ModifierRole::Alt => mods.alt,
        ModifierRole::Shift => mods.shift,
        ModifierRole::Meta => mods.meta,
    }
}

fn set_role(role: ModifierRole, out: &mut ModifierMask) {
    match role {
        ModifierRole::Ctrl => out.ctrl = true,
        ModifierRole::Alt => out.alt = true,
        ModifierRole::Shift => out.shift = true,
        ModifierRole::Meta => out.meta = true,
    }
}

/// Apply a `ModifierSwap` to a chord's mask.
pub fn swap_modifiers(swap: &ModifierSwap, mods: ModifierMask) -> ModifierMask {
    let mut out = ModifierMask::EMPTY;
    if role_enabled(ModifierRole::Ctrl, mods) {
        set_role(swap.ctrl, &mut out);
    }
    if role_enabled(ModifierRole::Alt, mods) {
        set_role(swap.alt, &mut out);
    }
    if role_enabled(ModifierRole::Shift, mods) {
        set_role(swap.shift, &mut out);
    }
    if role_enabled(ModifierRole::Meta, mods) {
        set_role(swap.meta, &mut out);
    }
    out
}

fn swapped_role(swap: &ModifierSwap, role: ModifierRole) -> ModifierRole {
    match role {
        ModifierRole::Ctrl => swap.ctrl,
        ModifierRole::Alt => swap.alt,
        ModifierRole::Shift => swap.shift,
        ModifierRole::Meta => swap.meta,
    }
}

/// Build the physical logical key for a modifier role and side.
pub fn modifier_key_for_role(role: ModifierRole, right: bool) -> LogicalKey {
    match (role, right) {
        (ModifierRole::Ctrl, false) => LogicalKey::LeftCtrl,
        (ModifierRole::Ctrl, true) => LogicalKey::RightCtrl,
        (ModifierRole::Alt, false) => LogicalKey::LeftAlt,
        (ModifierRole::Alt, true) => LogicalKey::RightAlt,
        (ModifierRole::Shift, false) => LogicalKey::LeftShift,
        (ModifierRole::Shift, true) => LogicalKey::RightShift,
        (ModifierRole::Meta, false) => LogicalKey::LeftMeta,
        (ModifierRole::Meta, true) => LogicalKey::RightMeta,
    }
}

fn is_right_side(key: LogicalKey) -> bool {
    matches!(
        key,
        LogicalKey::RightCtrl
            | LogicalKey::RightAlt
            | LogicalKey::RightShift
            | LogicalKey::RightMeta
    )
}

/// Map a physical modifier key through a swap, preserving left/right side.
pub fn remap_modifier_key(key: LogicalKey, swap: &ModifierSwap) -> Option<LogicalKey> {
    let role = logical_modifier_role(key)?;
    let target = swapped_role(swap, role);
    Some(modifier_key_for_role(target, is_right_side(key)))
}

/// Tracks every physically pressed key and the exact chord emitted on
/// key-down. Key-up therefore releases what was actually sent, never a
/// profile re-evaluation against a changed matrix or a partial modifier mask.
#[derive(Debug, Clone, Default)]
pub struct StuckKeyGuard {
    active: BTreeMap<LogicalKey, KeyChord>,
    order: Vec<LogicalKey>,
}

impl StuckKeyGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a key-down. Returns `true` when this was the first press.
    /// Auto-repeat keeps the original emitted chord so key-up stays exact.
    pub fn on_key_down(&mut self, physical: LogicalKey, emitted: KeyChord) -> bool {
        if self.active.contains_key(&physical) {
            return false;
        }
        self.active.insert(physical, emitted);
        self.order.push(physical);
        true
    }

    /// Release exactly the chord that was emitted for this physical key.
    pub fn on_up(&mut self, physical: LogicalKey) -> Option<KeyChord> {
        if let Some(pos) = self.order.iter().position(|k| *k == physical) {
            self.order.remove(pos);
        }
        self.active.remove(&physical)
    }

    pub fn is_active(&self, physical: LogicalKey) -> bool {
        self.active.contains_key(&physical)
    }

    pub fn active_len(&self) -> usize {
        self.active.len()
    }

    pub fn active_physical_keys(&self) -> Vec<LogicalKey> {
        self.order.clone()
    }

    pub fn clear(&mut self) {
        self.active.clear();
        self.order.clear();
    }

    /// Emergency release: returns every distinct key/modifier that must be
    /// released, with keys before their modifiers. The guard is cleared.
    pub fn panic_release_all(&mut self) -> Vec<(LogicalKey, ModifierMask)> {
        let mut emitted = Vec::new();
        let mut seen = HashSet::new();

        // Release ordinary keys first (reverse press order), then modifiers.
        for physical in self.order.iter().rev() {
            let Some(chord) = self.active.get(physical) else {
                continue;
            };
            if logical_modifier_role(chord.key).is_none() && seen.insert(chord.key) {
                emitted.push((chord.key, chord.mods));
            }
        }

        // Include modifier keys explicitly referenced by any emitted chord.
        let mut modifier_keys = Vec::new();
        for physical in self.order.iter() {
            let Some(chord) = self.active.get(physical) else {
                continue;
            };
            if logical_modifier_role(chord.key).is_some() && seen.insert(chord.key) {
                modifier_keys.push((chord.key, ModifierMask::EMPTY));
            }
            for (enabled, role) in [
                (chord.mods.ctrl, ModifierRole::Ctrl),
                (chord.mods.alt, ModifierRole::Alt),
                (chord.mods.shift, ModifierRole::Shift),
                (chord.mods.meta, ModifierRole::Meta),
            ] {
                if enabled {
                    let key = modifier_key_for_role(role, false);
                    if seen.insert(key) {
                        modifier_keys.push((key, ModifierMask::EMPTY));
                    }
                }
            }
        }

        emitted.extend(modifier_keys);
        self.clear();
        emitted
    }
}

/// Panic escape: `Ctrl + Alt + Shift + Escape`.
pub fn is_panic_hotkey(key: LogicalKey, mods: ModifierMask) -> bool {
    key == LogicalKey::Escape && mods.ctrl && mods.alt && mods.shift
}

/// Global focus-slot switch hotkey: pure `Opt/Alt + 1..9`.
pub fn hotkey_slot_from_key(key: LogicalKey, mods: ModifierMask) -> Option<u8> {
    if !mods.alt || mods.ctrl || mods.meta || mods.shift {
        return None;
    }
    match key {
        LogicalKey::Key1 => Some(1),
        LogicalKey::Key2 => Some(2),
        LogicalKey::Key3 => Some(3),
        LogicalKey::Key4 => Some(4),
        LogicalKey::Key5 => Some(5),
        LogicalKey::Key6 => Some(6),
        LogicalKey::Key7 => Some(7),
        LogicalKey::Key8 => Some(8),
        LogicalKey::Key9 => Some(9),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> RemapEngine {
        RemapEngine::new(default_matrix_config())
    }

    fn expect_chord(
        key: LogicalKey,
        ctrl: bool,
        alt: bool,
        shift: bool,
        meta: bool,
    ) -> RemapTarget {
        RemapTarget::Chord(KeyChord {
            key,
            mods: ModifierMask {
                ctrl,
                alt,
                shift,
                meta,
            },
        })
    }

    #[test]
    fn built_in_profiles_are_present_and_configured() {
        let config = default_matrix_config();
        assert_eq!(config.profiles.len(), 4);
        assert_eq!(config.panic_hotkey_label, "Ctrl + Alt + Shift + Esc");
        let ids: Vec<_> = config.profiles.iter().map(|p| p.id.as_str()).collect();
        assert!(ids.contains(&"mac_to_win"));
        assert!(ids.contains(&"win_to_mac"));
        assert!(ids.contains(&"mac_to_linux"));
        assert!(ids.contains(&"passthrough"));
        assert!(config.profiles[0].scroll_invert);
        assert!(config.profiles[1].scroll_invert);
    }

    #[test]
    fn mac_to_win_cmd_c_becomes_ctrl_c() {
        let result = engine().test_chord(
            OsKind::MacOs,
            OsKind::Windows,
            LogicalKey::C,
            mask(false, false, false, true),
            None,
        );
        assert_eq!(result.profile_id, "mac_to_win");
        assert_eq!(result.matched_rule_id.as_deref(), Some("mac-cmd-c"));
        assert_eq!(
            result.output,
            expect_chord(LogicalKey::C, true, false, false, false)
        );
    }

    #[test]
    fn mac_to_win_cmd_tab_becomes_alt_tab() {
        let result = engine().test_chord(
            OsKind::MacOs,
            OsKind::Windows,
            LogicalKey::Tab,
            mask(false, false, false, true),
            None,
        );
        assert_eq!(
            result.output,
            expect_chord(LogicalKey::Tab, false, true, false, false)
        );
    }

    #[test]
    fn mac_to_win_cmd_q_becomes_alt_f4() {
        let result = engine().test_chord(
            OsKind::MacOs,
            OsKind::Windows,
            LogicalKey::Q,
            mask(false, false, false, true),
            None,
        );
        assert_eq!(
            result.output,
            expect_chord(LogicalKey::F4, false, true, false, false)
        );
    }

    #[test]
    fn mac_to_win_terminal_ctrl_c_passes_through() {
        let e = engine();
        let result = e.test_chord(
            OsKind::MacOs,
            OsKind::Windows,
            LogicalKey::C,
            mask(true, false, false, false),
            Some("Terminal"),
        );
        assert_eq!(
            result.matched_rule_id.as_deref(),
            Some("mac-terminal-ctrl-c-passthrough")
        );
        assert_eq!(result.output, RemapTarget::Passthrough);

        // Without the app filter the same physical chord is modifier-swapped
        // to Win+C, proving the terminal exception is genuinely scoped.
        let no_app = e.test_chord(
            OsKind::MacOs,
            OsKind::Windows,
            LogicalKey::C,
            mask(true, false, false, false),
            Some("com.example.Editor"),
        );
        assert_eq!(
            no_app.output,
            expect_chord(LogicalKey::C, false, false, false, true)
        );

        assert!(app_filter_matches(
            TERMINAL_APP_FILTER,
            "com.apple.Terminal"
        ));
        assert!(app_filter_matches(TERMINAL_APP_FILTER, "wezterm-gui.exe"));
        assert!(!app_filter_matches(TERMINAL_APP_FILTER, "notepad.exe"));
    }

    #[test]
    fn mac_to_win_modifier_swap_and_special_rules() {
        let e = engine();
        // Cmd alone becomes Ctrl.
        assert_eq!(
            e.remap_key(
                OsKind::MacOs,
                OsKind::Windows,
                None,
                LogicalKey::LeftMeta,
                mask(false, false, false, true),
                None,
            ),
            expect_chord(LogicalKey::LeftCtrl, true, false, false, false)
        );
        // Ctrl alone becomes Win.
        assert_eq!(
            e.remap_key(
                OsKind::MacOs,
                OsKind::Windows,
                None,
                LogicalKey::LeftCtrl,
                mask(true, false, false, false),
                None,
            ),
            expect_chord(LogicalKey::LeftMeta, false, false, false, true)
        );
        // Cmd+Shift+Z -> Ctrl+Y.
        let redo = e.test_chord(
            OsKind::MacOs,
            OsKind::Windows,
            LogicalKey::Z,
            mask(false, false, true, true),
            None,
        );
        assert_eq!(
            redo.output,
            expect_chord(LogicalKey::Y, true, false, false, false)
        );
        // Opt+Left -> Ctrl+Left; Cmd+Left -> Home.
        let opt_left = e.test_chord(
            OsKind::MacOs,
            OsKind::Windows,
            LogicalKey::ArrowLeft,
            mask(false, true, false, false),
            None,
        );
        assert_eq!(
            opt_left.output,
            expect_chord(LogicalKey::ArrowLeft, true, false, false, false)
        );
        let cmd_left = e.test_chord(
            OsKind::MacOs,
            OsKind::Windows,
            LogicalKey::ArrowLeft,
            mask(false, false, false, true),
            None,
        );
        assert_eq!(
            cmd_left.output,
            expect_chord(LogicalKey::Home, false, false, false, false)
        );
    }

    #[test]
    fn win_to_mac_ctrl_c_and_alt_f4() {
        let e = engine();
        let copy = e.test_chord(
            OsKind::Windows,
            OsKind::MacOs,
            LogicalKey::C,
            mask(true, false, false, false),
            None,
        );
        assert_eq!(copy.profile_id, "win_to_mac");
        assert_eq!(
            copy.output,
            expect_chord(LogicalKey::C, false, false, false, true)
        );

        let quit = e.test_chord(
            OsKind::Windows,
            OsKind::MacOs,
            LogicalKey::F4,
            mask(false, true, false, false),
            None,
        );
        assert_eq!(
            quit.output,
            expect_chord(LogicalKey::Q, false, false, false, true)
        );

        let alt_tab = e.test_chord(
            OsKind::Windows,
            OsKind::MacOs,
            LogicalKey::Tab,
            mask(false, true, false, false),
            None,
        );
        assert_eq!(
            alt_tab.output,
            expect_chord(LogicalKey::Tab, false, false, false, true)
        );
    }

    #[test]
    fn mac_to_linux_rules() {
        let e = engine();
        let copy = e.test_chord(
            OsKind::MacOs,
            OsKind::Linux,
            LogicalKey::C,
            mask(false, false, false, true),
            None,
        );
        assert_eq!(
            copy.output,
            expect_chord(LogicalKey::C, true, false, false, false)
        );
        let quit = e.test_chord(
            OsKind::MacOs,
            OsKind::Linux,
            LogicalKey::Q,
            mask(false, false, false, true),
            None,
        );
        assert_eq!(
            quit.output,
            expect_chord(LogicalKey::F4, false, true, false, false)
        );
        let terminal = e.test_chord(
            OsKind::MacOs,
            OsKind::Linux,
            LogicalKey::C,
            mask(true, false, false, false),
            Some("alacritty"),
        );
        assert_eq!(terminal.output, RemapTarget::Passthrough);
    }

    #[test]
    fn same_os_is_passthrough_and_identity_fallback() {
        let e = engine();
        let same = e.test_chord(
            OsKind::MacOs,
            OsKind::MacOs,
            LogicalKey::C,
            mask(false, false, false, true),
            None,
        );
        assert_eq!(same.profile_id, "passthrough");
        assert_eq!(same.output, RemapTarget::Passthrough);

        // The built-in passthrough profile covers Windows/Linux same-OS pairs
        // too; an unknown pair without a profile falls back to identity.
        let win_same = e.test_chord(
            OsKind::Windows,
            OsKind::Windows,
            LogicalKey::C,
            mask(true, false, false, false),
            None,
        );
        assert_eq!(win_same.output, RemapTarget::Passthrough);
        assert_eq!(
            e.remap_key(
                OsKind::Linux,
                OsKind::Windows,
                None,
                LogicalKey::A,
                ModifierMask::EMPTY,
                None
            ),
            RemapTarget::Passthrough
        );
    }

    #[test]
    fn node_specific_profile_wins_over_os_pair() {
        let mut config = default_matrix_config();
        let mut node_profile = config.profiles[0].clone();
        node_profile.id = "node-win-1".to_string();
        node_profile.name = "Node-specific Windows".to_string();
        node_profile.target_node_id = Some("node-1".to_string());
        // Make the node rule distinctive.
        node_profile.shortcut_rules = vec![chord_rule(
            "node-a-to-b",
            "A -> B",
            chord(LogicalKey::A, ModifierMask::EMPTY),
            chord(LogicalKey::B, ModifierMask::EMPTY),
        )];
        config.profiles.push(node_profile);

        let e = RemapEngine::new(config);
        let result = e.test_chord_for_node(
            OsKind::MacOs,
            OsKind::Windows,
            Some("node-1"),
            LogicalKey::A,
            ModifierMask::EMPTY,
            None,
        );
        assert_eq!(result.profile_id, "node-win-1");
        assert_eq!(
            result.output,
            expect_chord(LogicalKey::B, false, false, false, false)
        );

        let other = e.test_chord_for_node(
            OsKind::MacOs,
            OsKind::Windows,
            Some("node-2"),
            LogicalKey::A,
            ModifierMask::EMPTY,
            None,
        );
        assert_eq!(other.profile_id, "mac_to_win");
    }

    #[test]
    fn stuck_guard_releases_exact_chord_out_of_order() {
        let mut guard = StuckKeyGuard::new();
        let cmd = KeyChord {
            key: LogicalKey::LeftCtrl,
            mods: mask(true, false, false, false),
        };
        let copy = KeyChord {
            key: LogicalKey::C,
            mods: mask(true, false, false, false),
        };

        assert!(guard.on_key_down(LogicalKey::LeftMeta, cmd.clone()));
        assert!(guard.on_key_down(LogicalKey::C, copy.clone()));
        assert_eq!(guard.active_len(), 2);

        // User releases Cmd first, C second.
        assert_eq!(guard.on_up(LogicalKey::LeftMeta), Some(cmd));
        assert_eq!(guard.on_up(LogicalKey::C), Some(copy));
        assert_eq!(guard.active_len(), 0);
        assert!(guard.on_up(LogicalKey::C).is_none());
    }

    #[test]
    fn stuck_guard_keeps_original_chord_across_profile_change() {
        let mut guard = StuckKeyGuard::new();
        let original = KeyChord {
            key: LogicalKey::C,
            mods: mask(true, false, false, false),
        };
        let changed = KeyChord {
            key: LogicalKey::C,
            mods: mask(false, false, false, true),
        };
        assert!(guard.on_key_down(LogicalKey::C, original.clone()));
        // Auto-repeat under another profile must not overwrite the key-down
        // chord used for the eventual key-up.
        assert!(!guard.on_key_down(LogicalKey::C, changed));
        assert_eq!(guard.on_up(LogicalKey::C), Some(original));
    }

    #[test]
    fn panic_release_all_clears_keys_and_modifiers() {
        let mut guard = StuckKeyGuard::new();
        guard.on_key_down(
            LogicalKey::LeftMeta,
            KeyChord {
                key: LogicalKey::LeftCtrl,
                mods: mask(true, false, false, false),
            },
        );
        guard.on_key_down(
            LogicalKey::C,
            KeyChord {
                key: LogicalKey::C,
                mods: mask(true, false, false, false),
            },
        );
        let released = guard.panic_release_all();
        assert_eq!(guard.active_len(), 0);
        assert!(released.contains(&(LogicalKey::C, mask(true, false, false, false))));
        assert!(released.iter().any(|(k, _)| *k == LogicalKey::LeftCtrl));
    }

    #[test]
    fn panic_hotkey_detection() {
        assert!(is_panic_hotkey(
            LogicalKey::Escape,
            mask(true, true, true, false)
        ));
        assert!(!is_panic_hotkey(
            LogicalKey::Escape,
            mask(true, true, false, false)
        ));
        assert!(!is_panic_hotkey(
            LogicalKey::F1,
            mask(true, true, true, false)
        ));
        // Extra meta does not prevent the emergency escape.
        assert!(is_panic_hotkey(
            LogicalKey::Escape,
            mask(true, true, true, true)
        ));
    }

    #[test]
    fn swap_modifiers_is_a_mask_permutation() {
        let eng = engine();
        let mac_to_win = &eng.config().profiles[0];
        let swapped = swap_modifiers(&mac_to_win.modifier_swap, mask(true, false, false, true));
        assert_eq!(swapped, mask(true, false, false, true));
        assert_eq!(swapped.ctrl, true);
        assert_eq!(swapped.meta, true);
        assert_eq!(
            remap_modifier_key(LogicalKey::RightMeta, &mac_to_win.modifier_swap),
            Some(LogicalKey::RightCtrl)
        );
        assert!(crate::keymap::modifier_mask_for_key(LogicalKey::LeftCtrl).ctrl);
    }
}
