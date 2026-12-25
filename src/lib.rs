//! `akuru` — Lightweight multi-language keyboard engine for Arch Linux / Wayland.
//!
//! Designed with zero OS dependencies in the core library so the same state
//! machines power CLI tests today and a `zwp_input_method_v2` Wayland daemon
//! (Hyprland) in Phase 3.

pub mod daemon;
pub mod ipc;
pub mod layouts;

use std::fmt;
use std::str::FromStr;

use layouts::LayoutProcessor;
use layouts::german::GermanProcessor;
use layouts::sinhala::SinhalaProcessor;
use layouts::spanish::SpanishProcessor;

/// Active keyboard layout.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layout {
    #[default]
    English,
    Sinhala,
    German,
    Spanish,
}

impl Layout {
    /// Cycle to the next layout (triggered by `Super+Space`).
    pub fn next(self) -> Self {
        match self {
            Layout::English => Layout::Sinhala,
            Layout::Sinhala => Layout::German,
            Layout::German => Layout::Spanish,
            Layout::Spanish => Layout::English,
        }
    }

    /// Short indicator suitable for Waybar / status bars.
    pub fn label(self) -> &'static str {
        match self {
            Layout::English => "EN",
            Layout::Sinhala => "සි",
            Layout::German => "DE",
            Layout::Spanish => "ES",
        }
    }

    /// Short ASCII code for CLI flags, Waybar CSS class, and IPC.
    pub fn code(self) -> &'static str {
        match self {
            Layout::English => "en",
            Layout::Sinhala => "si",
            Layout::German => "de",
            Layout::Spanish => "es",
        }
    }

    /// Human-readable description for Waybar tooltips.
    pub fn description(self) -> &'static str {
        match self {
            Layout::English => "English (US)",
            Layout::Sinhala => "Sinhala (Smart Wijesekara)",
            Layout::German => "German (US + AltGr)",
            Layout::Spanish => "Spanish (US + AltGr)",
        }
    }

    /// Single-line JSON object formatted for Waybar `custom` modules (`return-type: json`).
    pub fn waybar_json(self) -> String {
        format!(
            r#"{{"text":"{}","alt":"{}","tooltip":"akuru: {}\nSuper+Space or click to switch","class":"{}"}}"#,
            self.label(),
            self.code(),
            self.description(),
            self.code()
        )
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for Layout {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "en" | "eng" | "english" => Ok(Layout::English),
            "si" | "sin" | "sinhala" | "wijesekara" | "lk" => Ok(Layout::Sinhala),
            "de" | "deu" | "ger" | "german" => Ok(Layout::German),
            "es" | "spa" | "spanish" => Ok(Layout::Spanish),
            other => Err(format!(
                "unknown layout '{other}' (expected one of: en, si, de, es)"
            )),
        }
    }
}

/// Active modifier keys for a key press event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub altgr: bool,
    pub ctrl: bool,
    pub super_key: bool,
}

/// Logical key pressed by the user (mapped from XKB/evdev in Wayland or ASCII in CLI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable US-QWERTY character (shifted or unshifted, e.g. `'a'`, `'A'`, `'~'`).
    Char(char),
    Backspace,
    Space,
    Enter,
    Tab,
    Escape,
    /// Non-text navigation/function key (arrows, Home, F1..F12, etc.).
    Other,
}

/// A single key press sent into [`Engine::process_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Modifiers,
}

impl KeyEvent {
    /// Create a plain character key event (infers `shift` for ASCII uppercase).
    pub fn char(ch: char) -> Self {
        Self {
            key: Key::Char(ch),
            mods: Modifiers {
                shift: ch.is_ascii_uppercase(),
                ..Modifiers::default()
            },
        }
    }

    /// Create an `AltGr` + character key event.
    pub fn altgr(ch: char) -> Self {
        Self {
            key: Key::Char(ch),
            mods: Modifiers {
                shift: ch.is_ascii_uppercase(),
                altgr: true,
                ..Modifiers::default()
            },
        }
    }

    pub fn backspace() -> Self {
        Self {
            key: Key::Backspace,
            mods: Modifiers::default(),
        }
    }

    pub fn space() -> Self {
        Self {
            key: Key::Space,
            mods: Modifiers::default(),
        }
    }

    pub fn enter() -> Self {
        Self {
            key: Key::Enter,
            mods: Modifiers::default(),
        }
    }

    pub fn escape() -> Self {
        Self {
            key: Key::Escape,
            mods: Modifiers::default(),
        }
    }

    /// `Super+Space` shortcut that cycles layouts.
    pub fn super_space() -> Self {
        Self {
            key: Key::Space,
            mods: Modifiers {
                super_key: true,
                ..Modifiers::default()
            },
        }
    }

    pub fn is_super_space(&self) -> bool {
        self.key == Key::Space
            && self.mods.super_key
            && !self.mods.ctrl
            && !self.mods.alt
            && !self.mods.altgr
    }
}

/// Output produced by the engine for a single [`KeyEvent`].
///
/// Maps directly to Wayland `zwp_input_method_v2` requests:
/// - `commit`  -> `commit_string`
/// - `preedit` -> `set_preedit_string`
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Let the compositor / focused application handle the key untouched.
    PassThrough,
    /// Commit flushed preedit text, clear preedit, AND forward the triggering key
    /// (e.g. `Enter`, `Tab`, arrow keys, or `Ctrl`/`Super` shortcuts).
    FlushAndPassThrough(String),
    /// The input method consumed the key.
    Handled {
        /// Finalized UTF-8 text to commit immediately, if any.
        commit: Option<String>,
        /// Updated live preedit string (`None` or empty clears preedit).
        preedit: Option<String>,
    },
    /// `Super+Space` switched the active layout (flushing any pending preedit).
    LayoutChanged {
        layout: Layout,
        commit: Option<String>,
    },
}

impl Action {
    pub fn commit_only(text: impl Into<String>) -> Self {
        Self::Handled {
            commit: Some(text.into()),
            preedit: None,
        }
    }

    pub fn preedit_only(text: impl Into<String>) -> Self {
        let s = text.into();
        Self::Handled {
            commit: None,
            preedit: if s.is_empty() { None } else { Some(s) },
        }
    }

    pub fn commit_and_preedit(commit: impl Into<String>, preedit: impl Into<String>) -> Self {
        let c = commit.into();
        let p = preedit.into();
        Self::Handled {
            commit: if c.is_empty() { None } else { Some(c) },
            preedit: if p.is_empty() { None } else { Some(p) },
        }
    }
}

/// Multi-layout keyboard state machine.
#[derive(Debug, Default)]
pub struct Engine {
    pub active: Layout,
    sinhala: SinhalaProcessor,
    german: GermanProcessor,
    spanish: SpanishProcessor,
}

impl Engine {
    /// Create a new engine starting on a specific layout.
    pub fn with_layout(active: Layout) -> Self {
        Self {
            active,
            ..Self::default()
        }
    }

    /// Cycle to the next layout, flushing any pending preedit from the previous layout.
    pub fn cycle_layout(&mut self) -> (Layout, Option<String>) {
        let flushed = self.flush();
        self.active = self.active.next();
        (self.active, flushed)
    }

    /// Explicitly switch to a layout, flushing any pending preedit first.
    pub fn set_layout(&mut self, layout: Layout) -> Option<String> {
        if self.active == layout {
            return None;
        }
        let flushed = self.flush();
        self.active = layout;
        flushed
    }

    /// Process a single key event according to the active layout.
    pub fn process_key(&mut self, event: KeyEvent) -> Action {
        if event.is_super_space() {
            let (layout, commit) = self.cycle_layout();
            return Action::LayoutChanged { layout, commit };
        }

        // Never hijack application shortcuts like Ctrl+C, Alt+Tab, or Super+Q; flush preedit first.
        if event.mods.ctrl || event.mods.alt || event.mods.super_key {
            return match self.flush() {
                Some(text) => Action::FlushAndPassThrough(text),
                None => Action::PassThrough,
            };
        }

        match self.active {
            Layout::English => Action::PassThrough,
            Layout::Sinhala => self.sinhala.process_key(event),
            Layout::German => self.german.process_key(event),
            Layout::Spanish => self.spanish.process_key(event),
        }
    }

    /// Commit and clear any pending preedit (call on focus loss or stream end).
    pub fn flush(&mut self) -> Option<String> {
        match self.active {
            Layout::English => None,
            Layout::Sinhala => self.sinhala.flush(),
            Layout::German => self.german.flush(),
            Layout::Spanish => self.spanish.flush(),
        }
    }

    /// Discard pending preedit without committing.
    pub fn reset(&mut self) {
        self.sinhala.reset();
        self.german.reset();
        self.spanish.reset();
    }

    /// Current live preedit string for the active layout.
    pub fn preedit(&self) -> String {
        match self.active {
            Layout::English => String::new(),
            Layout::Sinhala => self.sinhala.preedit(),
            Layout::German => self.german.preedit(),
            Layout::Spanish => self.spanish.preedit(),
        }
    }

    /// Convert a raw ASCII keystroke string using the active layout and flush.
    ///
    /// Useful for CLI piping (`echo "fldfyduo" | akuru -l si`) and tests.
    pub fn convert_str(&mut self, input: &str) -> String {
        let mut out = String::new();
        for ch in input.chars() {
            let event = match ch {
                ' ' => KeyEvent::space(),
                '\n' => KeyEvent::enter(),
                '\t' => KeyEvent {
                    key: Key::Tab,
                    mods: Modifiers::default(),
                },
                '\x08' | '\x7f' => KeyEvent::backspace(),
                c => KeyEvent::char(c),
            };
            self.apply_event_to_buffer(event, &mut out);
        }
        if let Some(tail) = self.flush() {
            out.push_str(&tail);
        }
        out
    }

    /// Feed a sequence of [`KeyEvent`]s (including AltGr, Backspace, Super+Space)
    /// into a simulated text buffer and flush at the end.
    pub fn convert_events(&mut self, events: &[KeyEvent]) -> String {
        let mut out = String::new();
        for &event in events {
            self.apply_event_to_buffer(event, &mut out);
        }
        if let Some(tail) = self.flush() {
            out.push_str(&tail);
        }
        out
    }

    fn apply_event_to_buffer(&mut self, event: KeyEvent, out: &mut String) {
        match self.process_key(event) {
            Action::PassThrough => Self::push_passthrough_key(event.key, out),
            Action::FlushAndPassThrough(text) => {
                out.push_str(&text);
                Self::push_passthrough_key(event.key, out);
            }
            Action::Handled { commit, .. } | Action::LayoutChanged { commit, .. } => {
                if let Some(text) = commit {
                    out.push_str(&text);
                }
            }
        }
    }

    fn push_passthrough_key(key: Key, out: &mut String) {
        match key {
            Key::Char(c) => out.push(c),
            Key::Space => out.push(' '),
            Key::Enter => out.push('\n'),
            Key::Tab => out.push('\t'),
            Key::Backspace => {
                out.pop();
            }
            Key::Escape | Key::Other => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn super_space_cycles_all_layouts() {
        let mut engine = Engine::default();
        assert_eq!(engine.active, Layout::English);
        assert_eq!(engine.active.label(), "EN");

        assert_eq!(
            engine.process_key(KeyEvent::super_space()),
            Action::LayoutChanged {
                layout: Layout::Sinhala,
                commit: None,
            }
        );
        assert_eq!(engine.active.label(), "සි");

        assert_eq!(
            engine.process_key(KeyEvent::super_space()),
            Action::LayoutChanged {
                layout: Layout::German,
                commit: None,
            }
        );
        assert_eq!(engine.active.label(), "DE");

        assert_eq!(
            engine.process_key(KeyEvent::super_space()),
            Action::LayoutChanged {
                layout: Layout::Spanish,
                commit: None,
            }
        );
        assert_eq!(engine.active.label(), "ES");

        assert_eq!(
            engine.process_key(KeyEvent::super_space()),
            Action::LayoutChanged {
                layout: Layout::English,
                commit: None,
            }
        );
    }

    #[test]
    fn switching_layouts_flushes_pending_preedit() {
        let mut engine = Engine::with_layout(Layout::Sinhala);
        // Type 'f' (ෙ) + 'l' (ක) -> preedit is "කෙ"
        engine.process_key(KeyEvent::char('f'));
        engine.process_key(KeyEvent::char('l'));
        assert_eq!(engine.preedit(), "කෙ");

        // Pressing Super+Space flushes "කෙ" and switches to German
        assert_eq!(
            engine.process_key(KeyEvent::super_space()),
            Action::LayoutChanged {
                layout: Layout::German,
                commit: Some("කෙ".to_string()),
            }
        );
        assert_eq!(engine.preedit(), "");
    }

    #[test]
    fn multi_language_session_with_super_space() {
        let mut engine = Engine::default();
        let events = [
            // English: "Hi "
            KeyEvent::char('H'),
            KeyEvent::char('i'),
            KeyEvent::space(),
            // Switch -> Sinhala: "කොහොමද " (f l d f y d u o Space)
            KeyEvent::super_space(),
            KeyEvent::char('f'),
            KeyEvent::char('l'),
            KeyEvent::char('d'),
            KeyEvent::char('f'),
            KeyEvent::char('y'),
            KeyEvent::char('d'),
            KeyEvent::char('u'),
            KeyEvent::char('o'),
            KeyEvent::space(),
            // Switch -> German: "über "
            KeyEvent::super_space(),
            KeyEvent::altgr('u'),
            KeyEvent::char('b'),
            KeyEvent::char('e'),
            KeyEvent::char('r'),
            KeyEvent::space(),
            // Switch -> Spanish: "¡Hola España!"
            KeyEvent::super_space(),
            KeyEvent::altgr('1'),
            KeyEvent::char('H'),
            KeyEvent::char('o'),
            KeyEvent::char('l'),
            KeyEvent::char('a'),
            KeyEvent::space(),
            KeyEvent::char('E'),
            KeyEvent::char('s'),
            KeyEvent::char('p'),
            KeyEvent::char('a'),
            KeyEvent::altgr('n'),
            KeyEvent::char('a'),
            KeyEvent::char('!'),
        ];

        assert_eq!(engine.convert_events(&events), "Hi කොහොමද über ¡Hola España!");
    }

    #[test]
    fn ctrl_shortcuts_always_pass_through() {
        let mut engine = Engine::with_layout(Layout::Sinhala);
        let ctrl_c = KeyEvent {
            key: Key::Char('c'),
            mods: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        };
        assert_eq!(engine.process_key(ctrl_c), Action::PassThrough);
    }
}
