use std::collections::HashSet;
use std::ops::{BitOr, BitOrAssign};
use std::time::{Duration, Instant};

use agam_core::{AgamError, Result};

use crate::{HotkeyBinding, HotkeyEvent, HotkeyKind};

/// Default duration a modifier-only chord must be held before triggering push-to-talk.
pub const DEFAULT_HOLD_THRESHOLD_MS: u64 = 150;

/// Default maximum interval between two taps to trigger a double-tap binding.
pub const DEFAULT_DOUBLE_TAP_WINDOW_MS: u64 = 350;

/// Bitflag set of OS-agnostic modifier keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const CTRL: Self = Self(1 << 0);
    pub const SHIFT: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }

    pub const fn bits(self) -> u8 {
        self.0
    }
}

impl BitOr for Modifiers {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Platform-independent logical key codes supported by hotkey chords.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyCode {
    Char(char),   // Always uppercase ASCII letter ('A'..='Z') or digit ('0'..='9').
    Function(u8), // 1..=24
    Escape,
    Space,
    Enter,
    Tab,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    CapsLock,
}

/// A parsed hotkey accelerator chord.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParsedChord {
    pub modifiers: Modifiers,
    pub key: Option<KeyCode>,
    pub double_tap: bool,
}

impl ParsedChord {
    pub fn is_modifier_only(&self) -> bool {
        self.key.is_none()
    }
}

/// Parse an accelerator string like `"Ctrl+Super"`, `"Ctrl+Super double-tap"`,
/// `"Ctrl+Shift+Super"`, `"Alt+Super+N"`, or `"Escape"`.
pub fn parse_chord(raw: &str) -> Result<ParsedChord> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AgamError::Config(
            "hotkey accelerator must not be empty".into(),
        ));
    }

    let lower = trimmed.to_ascii_lowercase();
    let (chord_part, double_tap) = strip_double_tap_suffix(trimmed, &lower);
    let chord_part = chord_part.trim();
    if chord_part.is_empty() {
        return Err(AgamError::Config(format!(
            "invalid hotkey accelerator '{raw}'"
        )));
    }

    let mut modifiers = Modifiers::NONE;
    let mut key: Option<KeyCode> = None;

    for token in chord_part.split('+') {
        let tok = token.trim();
        if tok.is_empty() {
            return Err(AgamError::Config(format!(
                "empty token in hotkey accelerator '{raw}'"
            )));
        }
        let t = tok.to_ascii_lowercase();
        match t.as_str() {
            "ctrl" | "control" | "ctl" => modifiers |= Modifiers::CTRL,
            "shift" | "shft" => modifiers |= Modifiers::SHIFT,
            "alt" | "option" | "opt" => modifiers |= Modifiers::ALT,
            "super" | "win" | "windows" | "meta" | "cmd" | "command" => {
                modifiers |= Modifiers::SUPER
            }
            other => {
                if key.is_some() {
                    return Err(AgamError::Config(format!(
                        "multiple non-modifier keys in hotkey accelerator '{raw}'"
                    )));
                }
                key = Some(parse_key_token(other, raw)?);
            }
        }
    }

    if modifiers.is_empty() && key.is_none() {
        return Err(AgamError::Config(format!(
            "hotkey accelerator '{raw}' has no modifiers or key"
        )));
    }

    Ok(ParsedChord {
        modifiers,
        key,
        double_tap,
    })
}

/// Parse a `HotkeyBinding`, combining any `"double-tap"` suffix with `binding.double_tap`.
pub fn parse_binding(binding: &HotkeyBinding) -> Result<ParsedBinding> {
    let mut chord = parse_chord(&binding.accelerator)?;
    chord.double_tap |= binding.double_tap;
    Ok(ParsedBinding {
        kind: binding.kind,
        chord,
    })
}

fn strip_double_tap_suffix<'a>(original: &'a str, lower: &str) -> (&'a str, bool) {
    for suffix in ["double-tap", "double tap", "doubletap"] {
        if lower.ends_with(suffix) {
            let prefix_len = original.len() - suffix.len();
            let prefix = original[..prefix_len]
                .trim_end_matches(|c: char| c.is_whitespace() || c == '+' || c == ',' || c == ';');
            return (prefix, true);
        }
    }
    (original, false)
}

fn parse_key_token(lower: &str, raw: &str) -> Result<KeyCode> {
    match lower {
        "escape" | "esc" => return Ok(KeyCode::Escape),
        "space" | "spacebar" => return Ok(KeyCode::Space),
        "enter" | "return" => return Ok(KeyCode::Enter),
        "tab" => return Ok(KeyCode::Tab),
        "backspace" | "bksp" => return Ok(KeyCode::Backspace),
        "delete" | "del" => return Ok(KeyCode::Delete),
        "insert" | "ins" => return Ok(KeyCode::Insert),
        "home" => return Ok(KeyCode::Home),
        "end" => return Ok(KeyCode::End),
        "pageup" | "pgup" => return Ok(KeyCode::PageUp),
        "pagedown" | "pgdn" => return Ok(KeyCode::PageDown),
        "up" | "arrowup" => return Ok(KeyCode::Up),
        "down" | "arrowdown" => return Ok(KeyCode::Down),
        "left" | "arrowleft" => return Ok(KeyCode::Left),
        "right" | "arrowright" => return Ok(KeyCode::Right),
        "capslock" => return Ok(KeyCode::CapsLock),
        _ => {}
    }

    if let Some(rest) = lower.strip_prefix('f')
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit())
        && let Ok(num) = rest.parse::<u8>()
        && (1..=24).contains(&num)
    {
        return Ok(KeyCode::Function(num));
    }

    let mut chars = lower.chars();
    if let (Some(ch), None) = (chars.next(), chars.next())
        && ch.is_ascii_alphanumeric()
    {
        return Ok(KeyCode::Char(ch.to_ascii_uppercase()));
    }

    Err(AgamError::Config(format!(
        "unknown key '{lower}' in hotkey accelerator '{raw}'"
    )))
}

/// Registered binding with parsed chord.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBinding {
    pub kind: HotkeyKind,
    pub chord: ParsedChord,
}

/// Decision returned by `HotkeyStateMachine` for a single key transition.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HotkeyDecision {
    pub events: Vec<HotkeyEvent>,
    pub swallow: bool,
    pub suppress_start_menu: bool,
}

#[derive(Debug, Clone)]
struct PendingModHold {
    kind: HotkeyKind,
    modifiers: Modifiers,
    pressed_at: Instant,
    emitted: bool,
}

#[derive(Debug, Clone)]
struct ActiveKeyChord {
    kind: HotkeyKind,
    modifiers: Modifiers,
    key: KeyCode,
}

/// Pure, clock-injectable hotkey state machine used by OS keyboard hooks and unit tests.
///
/// Semantics:
/// - Modifier-only chords (e.g. `Ctrl+Super`, `Ctrl+Shift+Super`) wait until `hold_threshold`
///   elapses before emitting `Pressed(kind)`. More specific chords (more modifier bits) take
///   precedence when the user presses modifiers sequentially within the hold window.
/// - Releasing a modifier-only chord before `hold_threshold` is a tap: no `Pressed` is emitted.
///   If a double-tap binding matches those modifiers and two taps happen within
///   `double_tap_window`, `DoubleTapped(kind)` is emitted and the event is swallowed.
/// - Keyed chords (e.g. `Alt+Super+N`, `Escape`) fire `Pressed(kind)` immediately on keydown.
/// - When `Super` is released after participating in a fired/swallowed chord,
///   `suppress_start_menu` is set so Windows can inject a dummy `VK 0xE8` key-up.
pub struct HotkeyStateMachine {
    hold_threshold: Duration,
    double_tap_window: Duration,
    bindings: Vec<ParsedBinding>,
    pressed_mods: Modifiers,
    pressed_keys: HashSet<KeyCode>,
    pending_mod: Option<PendingModHold>,
    active_chord: Option<ActiveKeyChord>,
    last_tap: Option<(Modifiers, Instant)>,
    super_used_in_chord: bool,
    alt_used_in_chord: bool,
    cancel_swallow: bool,
}

impl HotkeyStateMachine {
    pub fn new(hold_threshold: Duration, double_tap_window: Duration) -> Self {
        Self {
            hold_threshold,
            double_tap_window,
            bindings: Vec::new(),
            pressed_mods: Modifiers::NONE,
            pressed_keys: HashSet::new(),
            pending_mod: None,
            active_chord: None,
            last_tap: None,
            super_used_in_chord: false,
            alt_used_in_chord: false,
            cancel_swallow: false,
        }
    }

    pub fn set_bindings(&mut self, bindings: &[HotkeyBinding]) -> Result<()> {
        let mut parsed = Vec::with_capacity(bindings.len());
        for b in bindings {
            parsed.push(parse_binding(b)?);
        }
        // Prefer more specific modifier chords first for deterministic matching.
        parsed.sort_by(|a, b| {
            b.chord
                .modifiers
                .count()
                .cmp(&a.chord.modifiers.count())
                .then_with(|| b.chord.key.is_some().cmp(&a.chord.key.is_some()))
        });
        self.bindings = parsed;
        self.reset_state();
        Ok(())
    }

    pub fn clear_bindings(&mut self) {
        self.bindings.clear();
        self.reset_state();
    }

    pub fn set_cancel_swallow(&mut self, swallow: bool) {
        self.cancel_swallow = swallow;
    }

    pub fn is_cancel_swallow(&self) -> bool {
        self.cancel_swallow
    }

    /// Update the hold threshold in-place without dropping registered bindings or cancel state.
    pub fn set_hold_threshold(&mut self, hold_threshold: Duration) {
        self.hold_threshold = hold_threshold.max(Duration::from_millis(50));
    }

    pub fn hold_threshold(&self) -> Duration {
        self.hold_threshold
    }

    pub fn reset_state(&mut self) {
        self.pressed_mods = Modifiers::NONE;
        self.pressed_keys.clear();
        self.pending_mod = None;
        self.active_chord = None;
        self.last_tap = None;
        self.super_used_in_chord = false;
        self.alt_used_in_chord = false;
    }

    /// Strip a synthetic `Modifiers::CTRL` bit injected by Windows immediately before `VK_RMENU`
    /// on AltGr / Indian English / International keyboard layouts so Right Alt behaves like Alt.
    pub fn strip_synthetic_ctrl_for_altgr(&mut self) {
        self.pressed_mods = Modifiers(self.pressed_mods.0 & !Modifiers::CTRL.0);
        if let Some(pending) = &self.pending_mod
            && !pending.emitted
            && pending.modifiers.contains(Modifiers::CTRL)
        {
            self.pending_mod = None;
        }
    }

    /// Reset all transient pressed/pending/tap/cancel state while preserving registered bindings
    /// and thresholds. Safe to call on power resume, session lock/unlock, or hook re-arm.
    pub fn reset_transient_state(&mut self) {
        self.reset_state();
        self.cancel_swallow = false;
    }

    /// Next instant at which a pending hold timer will fire, if any.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.pending_mod.as_ref().and_then(|p| {
            if p.emitted {
                None
            } else {
                Some(p.pressed_at + self.hold_threshold)
            }
        })
    }

    /// Advance hold timers up to `now` (call from a timer tick or before processing new input).
    pub fn tick(&mut self, now: Instant) -> Vec<HotkeyEvent> {
        let mut events = Vec::new();
        if let Some(pending) = &mut self.pending_mod
            && !pending.emitted
            && now.duration_since(pending.pressed_at) >= self.hold_threshold
        {
            pending.emitted = true;
            if pending.modifiers.contains(Modifiers::SUPER) {
                self.super_used_in_chord = true;
            }
            if pending.modifiers.contains(Modifiers::ALT) {
                self.alt_used_in_chord = true;
            }
            events.push(HotkeyEvent::Pressed(pending.kind));
        }
        events
    }

    pub fn on_modifier_down(&mut self, modifier: Modifiers, now: Instant) -> HotkeyDecision {
        let mut decision = HotkeyDecision::default();
        decision.events.extend(self.tick(now));

        let was_already_down = self.pressed_mods.contains(modifier);
        self.pressed_mods |= modifier;
        if was_already_down {
            return decision;
        }

        // Key repeats or additional modifiers cancel any active non-key hold if a more specific
        // modifier chord matches now (e.g. Ctrl+Super upgraded to Ctrl+Shift+Super).
        if self.active_chord.is_some() || !self.pressed_keys.is_empty() {
            return decision;
        }

        if let Some(hold_binding) = self.find_modifier_hold(self.pressed_mods) {
            match &self.pending_mod {
                Some(existing) if existing.modifiers == hold_binding.chord.modifiers => {}
                Some(existing) if existing.emitted => {
                    // Already emitted a less-specific hold; do not hijack mid-dictation.
                }
                _ => {
                    self.pending_mod = Some(PendingModHold {
                        kind: hold_binding.kind,
                        modifiers: hold_binding.chord.modifiers,
                        pressed_at: now,
                        emitted: false,
                    });
                }
            }
        } else if let Some(existing) = &self.pending_mod {
            // An unrelated modifier was added before the hold threshold elapsed -> abort pending.
            if !existing.emitted && self.pressed_mods != existing.modifiers {
                self.pending_mod = None;
            }
        }

        decision
    }

    pub fn on_modifier_up(&mut self, modifier: Modifiers, now: Instant) -> HotkeyDecision {
        let mut decision = HotkeyDecision::default();
        decision.events.extend(self.tick(now));

        let was_super = modifier.contains(Modifiers::SUPER);
        let was_alt = modifier.contains(Modifiers::ALT);
        self.pressed_mods = Modifiers(self.pressed_mods.0 & !modifier.0);

        if let Some(pending) = self.pending_mod.clone()
            && pending.modifiers.contains(modifier)
        {
            self.pending_mod = None;
            if pending.emitted {
                decision.events.push(HotkeyEvent::Released(pending.kind));
                // Never swallow modifier KEYUP so Windows never leaves Alt/Ctrl/Win stuck down.
                decision.swallow = false;
                if pending.modifiers.contains(Modifiers::SUPER) {
                    self.super_used_in_chord = true;
                }
                if pending.modifiers.contains(Modifiers::ALT) {
                    self.alt_used_in_chord = true;
                }
            } else {
                // Released before hold threshold: check for double-tap.
                let elapsed = now.duration_since(pending.pressed_at);
                if elapsed < self.hold_threshold
                    && let Some(dt_kind) = self.find_modifier_double_tap(pending.modifiers)
                {
                    if let Some((last_mods, last_at)) = self.last_tap
                        && last_mods == pending.modifiers
                        && now.duration_since(last_at) <= self.double_tap_window
                    {
                        self.last_tap = None;
                        decision.events.push(HotkeyEvent::DoubleTapped(dt_kind));
                        decision.swallow = true;
                        if pending.modifiers.contains(Modifiers::SUPER) {
                            self.super_used_in_chord = true;
                        }
                    } else {
                        self.last_tap = Some((pending.modifiers, now));
                    }
                }
            }
        }

        // If a modifier-only double-tap binding exists without a corresponding hold binding,
        // track taps on release as well.
        if decision.events.is_empty()
            && self.pressed_keys.is_empty()
            && let Some(dt_kind) = self.find_modifier_double_tap(modifier)
            && self.pressed_mods.is_empty()
        {
            if let Some((last_mods, last_at)) = self.last_tap
                && last_mods == modifier
                && now.duration_since(last_at) <= self.double_tap_window
            {
                self.last_tap = None;
                decision.events.push(HotkeyEvent::DoubleTapped(dt_kind));
                decision.swallow = true;
                if modifier.contains(Modifiers::SUPER) {
                    self.super_used_in_chord = true;
                }
            } else {
                self.last_tap = Some((modifier, now));
            }
        }

        if was_super && self.super_used_in_chord {
            decision.suppress_start_menu = true;
            self.super_used_in_chord = false;
        }
        if was_alt && self.alt_used_in_chord {
            decision.suppress_start_menu = true;
            self.alt_used_in_chord = false;
        }

        decision
    }

    pub fn on_key_down(&mut self, key: KeyCode, now: Instant) -> HotkeyDecision {
        let mut decision = HotkeyDecision::default();
        decision.events.extend(self.tick(now));

        let is_repeat = !self.pressed_keys.insert(key);
        if is_repeat {
            if let Some(active) = &self.active_chord
                && active.key == key
            {
                decision.swallow = active.kind != HotkeyKind::Cancel || self.cancel_swallow;
            }
            return decision;
        }

        // A non-modifier key cancels any un-emitted modifier-only hold (e.g. Win+R shouldn't start PTT).
        if let Some(pending) = &self.pending_mod
            && !pending.emitted
        {
            self.pending_mod = None;
        }
        self.last_tap = None;

        if let Some((kind, mods)) = self.find_key_binding(self.pressed_mods, key) {
            let swallow = kind != HotkeyKind::Cancel || self.cancel_swallow;
            decision.events.push(HotkeyEvent::Pressed(kind));
            decision.swallow = swallow;
            if mods.contains(Modifiers::SUPER) {
                self.super_used_in_chord = true;
            }
            self.active_chord = Some(ActiveKeyChord {
                kind,
                modifiers: mods,
                key,
            });
        }

        decision
    }

    pub fn on_key_up(&mut self, key: KeyCode, now: Instant) -> HotkeyDecision {
        let mut decision = HotkeyDecision::default();
        decision.events.extend(self.tick(now));
        self.pressed_keys.remove(&key);

        if let Some(active) = self.active_chord.clone()
            && active.key == key
        {
            self.active_chord = None;
            decision.events.push(HotkeyEvent::Released(active.kind));
            decision.swallow = active.kind != HotkeyKind::Cancel || self.cancel_swallow;
            if active.modifiers.contains(Modifiers::SUPER) {
                self.super_used_in_chord = true;
            }
        }

        decision
    }

    fn find_modifier_hold(&self, mods: Modifiers) -> Option<&ParsedBinding> {
        self.bindings.iter().find(|b| {
            b.chord.is_modifier_only() && !b.chord.double_tap && b.chord.modifiers == mods
        })
    }

    fn find_modifier_double_tap(&self, mods: Modifiers) -> Option<HotkeyKind> {
        self.bindings
            .iter()
            .find(|b| b.chord.is_modifier_only() && b.chord.double_tap && b.chord.modifiers == mods)
            .map(|b| b.kind)
    }

    fn find_key_binding(&self, mods: Modifiers, key: KeyCode) -> Option<(HotkeyKind, Modifiers)> {
        self.bindings
            .iter()
            .find(|b| !b.chord.double_tap && b.chord.key == Some(key) && b.chord.modifiers == mods)
            .map(|b| (b.kind, b.chord.modifiers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_bindings() -> Vec<HotkeyBinding> {
        vec![
            HotkeyBinding {
                kind: HotkeyKind::PushToTalk,
                accelerator: "Ctrl+Super".into(),
                double_tap: false,
            },
            HotkeyBinding {
                kind: HotkeyKind::HandsFree,
                accelerator: "Ctrl+Super double-tap".into(),
                double_tap: true,
            },
            HotkeyBinding {
                kind: HotkeyKind::Polish,
                accelerator: "Ctrl+Shift+Super".into(),
                double_tap: false,
            },
            HotkeyBinding {
                kind: HotkeyKind::Scratchpad,
                accelerator: "Alt+Super+N".into(),
                double_tap: false,
            },
            HotkeyBinding {
                kind: HotkeyKind::Cancel,
                accelerator: "Escape".into(),
                double_tap: false,
            },
        ]
    }

    #[test]
    fn parse_standard_chords() {
        let ptt = parse_chord("Ctrl+Super").expect("parse ptt");
        assert_eq!(ptt.modifiers, Modifiers::CTRL | Modifiers::SUPER);
        assert_eq!(ptt.key, None);
        assert!(!ptt.double_tap);

        let hf = parse_chord("Ctrl+Super double-tap").expect("parse double-tap");
        assert_eq!(hf.modifiers, Modifiers::CTRL | Modifiers::SUPER);
        assert_eq!(hf.key, None);
        assert!(hf.double_tap);

        let polish = parse_chord("Shift+Win+Control").expect("parse polish any order");
        assert_eq!(
            polish.modifiers,
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::SUPER
        );
        assert_eq!(polish.key, None);

        let scratch = parse_chord("Alt+Super+N").expect("parse scratchpad");
        assert_eq!(scratch.modifiers, Modifiers::ALT | Modifiers::SUPER);
        assert_eq!(scratch.key, Some(KeyCode::Char('N')));

        let esc = parse_chord("Escape").expect("parse esc");
        assert_eq!(esc.modifiers, Modifiers::NONE);
        assert_eq!(esc.key, Some(KeyCode::Escape));

        let fn_key = parse_chord("Cmd+Option+F12").expect("parse mac aliases");
        assert_eq!(fn_key.modifiers, Modifiers::SUPER | Modifiers::ALT);
        assert_eq!(fn_key.key, Some(KeyCode::Function(12)));
    }

    #[test]
    fn parse_invalid_chords_rejected() {
        assert!(parse_chord("").is_err());
        assert!(parse_chord("Ctrl++N").is_err());
        assert!(parse_chord("Ctrl+A+B").is_err());
        assert!(parse_chord("Ctrl+NotAKey").is_err());
        assert!(parse_chord("F25").is_err());
    }

    #[test]
    fn modifier_hold_emits_ptt_and_suppresses_start_menu() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&default_bindings()).unwrap();

        let t0 = Instant::now();
        assert!(sm.on_modifier_down(Modifiers::CTRL, t0).events.is_empty());
        assert!(
            sm.on_modifier_down(Modifiers::SUPER, t0 + Duration::from_millis(10))
                .events
                .is_empty()
        );
        assert!(sm.tick(t0 + Duration::from_millis(100)).is_empty());

        let fired = sm.tick(t0 + Duration::from_millis(165));
        assert_eq!(fired, vec![HotkeyEvent::Pressed(HotkeyKind::PushToTalk)]);

        let up = sm.on_modifier_up(Modifiers::SUPER, t0 + Duration::from_millis(500));
        assert_eq!(
            up.events,
            vec![HotkeyEvent::Released(HotkeyKind::PushToTalk)]
        );
        assert!(!up.swallow);
        assert!(up.suppress_start_menu);
    }

    #[test]
    fn alt_hold_emits_ptt_without_swallowing_keyup_and_suppresses_menu() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&[HotkeyBinding {
            kind: HotkeyKind::PushToTalk,
            accelerator: "Alt".into(),
            double_tap: false,
        }])
        .unwrap();

        let t0 = Instant::now();
        assert!(sm.on_modifier_down(Modifiers::ALT, t0).events.is_empty());
        let fired = sm.tick(t0 + Duration::from_millis(170));
        assert_eq!(fired, vec![HotkeyEvent::Pressed(HotkeyKind::PushToTalk)]);

        let up = sm.on_modifier_up(Modifiers::ALT, t0 + Duration::from_millis(600));
        assert_eq!(
            up.events,
            vec![HotkeyEvent::Released(HotkeyKind::PushToTalk)]
        );
        assert!(!up.swallow);
        assert!(up.suppress_start_menu);
    }

    #[test]
    fn alt_quick_tap_and_alt_tab_pass_through() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&[HotkeyBinding {
            kind: HotkeyKind::PushToTalk,
            accelerator: "Alt".into(),
            double_tap: false,
        }])
        .unwrap();

        let t0 = Instant::now();
        sm.on_modifier_down(Modifiers::ALT, t0);
        let up = sm.on_modifier_up(Modifiers::ALT, t0 + Duration::from_millis(60));
        assert!(up.events.is_empty());
        assert!(!up.swallow);
        assert!(!up.suppress_start_menu);

        let t1 = t0 + Duration::from_secs(1);
        sm.on_modifier_down(Modifiers::ALT, t1);
        let tab = sm.on_key_down(KeyCode::Tab, t1 + Duration::from_millis(20));
        assert!(tab.events.is_empty());
        assert!(!tab.swallow);
        assert!(sm.tick(t1 + Duration::from_millis(300)).is_empty());
    }

    #[test]
    fn capslock_hold_and_release_emits_ptt() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&[HotkeyBinding {
            kind: HotkeyKind::PushToTalk,
            accelerator: "CapsLock".into(),
            double_tap: false,
        }])
        .unwrap();

        let t0 = Instant::now();
        let down = sm.on_key_down(KeyCode::CapsLock, t0);
        assert_eq!(
            down.events,
            vec![HotkeyEvent::Pressed(HotkeyKind::PushToTalk)]
        );
        let up = sm.on_key_up(KeyCode::CapsLock, t0 + Duration::from_millis(400));
        assert_eq!(
            up.events,
            vec![HotkeyEvent::Released(HotkeyKind::PushToTalk)]
        );
    }

    #[test]
    fn altgr_synthetic_ctrl_stripped_for_alt_ptt() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&[HotkeyBinding {
            kind: HotkeyKind::PushToTalk,
            accelerator: "Alt".into(),
            double_tap: false,
        }])
        .unwrap();

        let t0 = Instant::now();
        sm.on_modifier_down(Modifiers::CTRL, t0);
        sm.strip_synthetic_ctrl_for_altgr();
        sm.on_modifier_down(Modifiers::ALT, t0 + Duration::from_millis(2));
        let fired = sm.tick(t0 + Duration::from_millis(180));
        assert_eq!(fired, vec![HotkeyEvent::Pressed(HotkeyKind::PushToTalk)]);

        let up = sm.on_modifier_up(Modifiers::ALT, t0 + Duration::from_millis(450));
        assert_eq!(
            up.events,
            vec![HotkeyEvent::Released(HotkeyKind::PushToTalk)]
        );
        assert!(!up.swallow);
        assert!(up.suppress_start_menu);
    }

    #[test]
    fn quick_tap_passes_through_and_double_tap_triggers_hands_free() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&default_bindings()).unwrap();

        let t0 = Instant::now();
        // First tap (50ms).
        sm.on_modifier_down(Modifiers::CTRL, t0);
        sm.on_modifier_down(Modifiers::SUPER, t0 + Duration::from_millis(5));
        let up1 = sm.on_modifier_up(Modifiers::SUPER, t0 + Duration::from_millis(55));
        assert!(up1.events.is_empty());
        assert!(!up1.swallow);
        assert!(!up1.suppress_start_menu);
        sm.on_modifier_up(Modifiers::CTRL, t0 + Duration::from_millis(60));

        // Second tap within 350ms.
        let t2 = t0 + Duration::from_millis(200);
        sm.on_modifier_down(Modifiers::CTRL, t2);
        sm.on_modifier_down(Modifiers::SUPER, t2 + Duration::from_millis(5));
        let up2 = sm.on_modifier_up(Modifiers::SUPER, t2 + Duration::from_millis(55));
        assert_eq!(
            up2.events,
            vec![HotkeyEvent::DoubleTapped(HotkeyKind::HandsFree)]
        );
        assert!(up2.swallow);
        assert!(up2.suppress_start_menu);
    }

    #[test]
    fn triple_modifier_upgrades_ptt_to_polish_within_hold_window() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&default_bindings()).unwrap();

        let t0 = Instant::now();
        sm.on_modifier_down(Modifiers::CTRL, t0);
        sm.on_modifier_down(Modifiers::SUPER, t0 + Duration::from_millis(15));
        sm.on_modifier_down(Modifiers::SHIFT, t0 + Duration::from_millis(40));

        let fired = sm.tick(t0 + Duration::from_millis(210));
        assert_eq!(fired, vec![HotkeyEvent::Pressed(HotkeyKind::Polish)]);

        let up = sm.on_modifier_up(Modifiers::SHIFT, t0 + Duration::from_millis(400));
        assert_eq!(up.events, vec![HotkeyEvent::Released(HotkeyKind::Polish)]);
    }

    #[test]
    fn keyed_chord_and_unrelated_win_shortcut() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&default_bindings()).unwrap();

        let t0 = Instant::now();
        // Scratchpad chord: Alt+Super+N.
        sm.on_modifier_down(Modifiers::ALT, t0);
        sm.on_modifier_down(Modifiers::SUPER, t0 + Duration::from_millis(5));
        let d = sm.on_key_down(KeyCode::Char('N'), t0 + Duration::from_millis(10));
        assert_eq!(d.events, vec![HotkeyEvent::Pressed(HotkeyKind::Scratchpad)]);
        assert!(d.swallow);

        let ku = sm.on_key_up(KeyCode::Char('N'), t0 + Duration::from_millis(40));
        assert_eq!(
            ku.events,
            vec![HotkeyEvent::Released(HotkeyKind::Scratchpad)]
        );
        let su = sm.on_modifier_up(Modifiers::SUPER, t0 + Duration::from_millis(50));
        assert!(su.suppress_start_menu);
        sm.on_modifier_up(Modifiers::ALT, t0 + Duration::from_millis(60));

        // Ctrl+Super+Left must cancel pending PTT and pass through.
        let t1 = t0 + Duration::from_secs(1);
        sm.on_modifier_down(Modifiers::CTRL, t1);
        sm.on_modifier_down(Modifiers::SUPER, t1 + Duration::from_millis(10));
        let left = sm.on_key_down(KeyCode::Left, t1 + Duration::from_millis(30));
        assert!(left.events.is_empty());
        assert!(!left.swallow);
        assert!(sm.tick(t1 + Duration::from_millis(300)).is_empty());
    }

    #[test]
    fn escape_respects_cancel_swallow_flag() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&default_bindings()).unwrap();

        let t0 = Instant::now();
        let d1 = sm.on_key_down(KeyCode::Escape, t0);
        assert_eq!(d1.events, vec![HotkeyEvent::Pressed(HotkeyKind::Cancel)]);
        assert!(!d1.swallow);
        sm.on_key_up(KeyCode::Escape, t0 + Duration::from_millis(20));

        sm.set_cancel_swallow(true);
        let d2 = sm.on_key_down(KeyCode::Escape, t0 + Duration::from_millis(100));
        assert_eq!(d2.events, vec![HotkeyEvent::Pressed(HotkeyKind::Cancel)]);
        assert!(d2.swallow);
    }

    #[test]
    fn reset_transient_state_clears_stuck_mods_and_cancel_preserving_bindings() {
        let mut sm =
            HotkeyStateMachine::new(Duration::from_millis(150), Duration::from_millis(350));
        sm.set_bindings(&default_bindings()).unwrap();

        let t0 = Instant::now();
        sm.on_modifier_down(Modifiers::CTRL, t0);
        sm.on_modifier_down(Modifiers::SUPER, t0 + Duration::from_millis(10));
        sm.set_cancel_swallow(true);
        assert!(sm.next_deadline().is_some());

        sm.reset_transient_state();
        assert!(sm.next_deadline().is_none());
        assert!(!sm.is_cancel_swallow());
        assert!(sm.tick(t0 + Duration::from_millis(500)).is_empty());

        // Bindings remain intact after reset.
        let t1 = t0 + Duration::from_secs(1);
        sm.on_modifier_down(Modifiers::CTRL, t1);
        sm.on_modifier_down(Modifiers::SUPER, t1 + Duration::from_millis(5));
        let fired = sm.tick(t1 + Duration::from_millis(200));
        assert_eq!(fired, vec![HotkeyEvent::Pressed(HotkeyKind::PushToTalk)]);
    }
}
