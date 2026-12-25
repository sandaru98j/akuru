//! Spanish (ES) layout processor — US-QWERTY base with AltGr & dead-key accents.
//!
//! - AltGr shortcuts:
//!   - `AltGr+a/e/i/o/u` (and uppercase) -> `á/é/í/ó/ú` (`Á/É/Í/Ó/Ú`)
//!   - `AltGr+n/N` -> `ñ` / `Ñ`
//!   - `AltGr+y/Y` -> `ü` / `Ü`
//!   - `AltGr+/` or `AltGr+?` -> `¿`
//!   - `AltGr+1` or `AltGr+!` -> `¡`
//!   - `AltGr+5` -> `€`
//! - Dead keys (US-International style):
//!   - `'` (acute): `'a` -> `á`, `'e` -> `é`, `'i` -> `í`, `'o` -> `ó`, `'u` -> `ú` (+ uppercase)
//!   - `~` (tilde): `~n` -> `ñ`, `~N` -> `Ñ`
//!   - `"` (diaeresis): `"u` -> `ü`, `"U` -> `Ü`
//!   - Dead key + `Space` -> literal dead-key char

use crate::layouts::LayoutProcessor;
use crate::{Action, Key, KeyEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeadKey {
    Acute,     // '
    Tilde,     // ~
    Diaeresis, // "
}

impl DeadKey {
    fn preview(self) -> &'static str {
        match self {
            DeadKey::Acute => "´",
            DeadKey::Tilde => "~",
            DeadKey::Diaeresis => "¨",
        }
    }

    fn literal(self) -> char {
        match self {
            DeadKey::Acute => '\'',
            DeadKey::Tilde => '~',
            DeadKey::Diaeresis => '"',
        }
    }

    fn combine(self, ch: char) -> Option<&'static str> {
        match (self, ch) {
            (DeadKey::Acute, 'a') => Some("á"),
            (DeadKey::Acute, 'A') => Some("Á"),
            (DeadKey::Acute, 'e') => Some("é"),
            (DeadKey::Acute, 'E') => Some("É"),
            (DeadKey::Acute, 'i') => Some("í"),
            (DeadKey::Acute, 'I') => Some("Í"),
            (DeadKey::Acute, 'o') => Some("ó"),
            (DeadKey::Acute, 'O') => Some("Ó"),
            (DeadKey::Acute, 'u') => Some("ú"),
            (DeadKey::Acute, 'U') => Some("Ú"),
            (DeadKey::Acute, '\'') => Some("'"),

            (DeadKey::Tilde, 'n') => Some("ñ"),
            (DeadKey::Tilde, 'N') => Some("Ñ"),
            (DeadKey::Tilde, '~') => Some("~"),

            (DeadKey::Diaeresis, 'u') => Some("ü"),
            (DeadKey::Diaeresis, 'U') => Some("Ü"),
            (DeadKey::Diaeresis, '"') => Some("\""),

            _ => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct SpanishProcessor {
    dead: Option<DeadKey>,
}

impl SpanishProcessor {
    fn dead_key_for(ch: char) -> Option<DeadKey> {
        match ch {
            '\'' => Some(DeadKey::Acute),
            '~' => Some(DeadKey::Tilde),
            '"' => Some(DeadKey::Diaeresis),
            _ => None,
        }
    }

    fn map_altgr(ch: char) -> Option<&'static str> {
        match ch {
            'a' => Some("á"),
            'A' => Some("Á"),
            'e' => Some("é"),
            'E' => Some("É"),
            'i' => Some("í"),
            'I' => Some("Í"),
            'o' => Some("ó"),
            'O' => Some("Ó"),
            'u' => Some("ú"),
            'U' => Some("Ú"),
            'n' => Some("ñ"),
            'N' => Some("Ñ"),
            'y' => Some("ü"),
            'Y' => Some("Ü"),
            '/' | '?' => Some("¿"),
            '1' | '!' => Some("¡"),
            '5' => Some("€"),
            _ => None,
        }
    }
}

impl LayoutProcessor for SpanishProcessor {
    fn process_key(&mut self, event: KeyEvent) -> Action {
        match event.key {
            Key::Backspace | Key::Escape => {
                if self.dead.take().is_some() {
                    Action::Handled {
                        commit: None,
                        preedit: None,
                    }
                } else {
                    Action::PassThrough
                }
            }
            Key::Space => {
                if let Some(dead) = self.dead.take() {
                    Action::commit_only(dead.literal().to_string())
                } else {
                    Action::PassThrough
                }
            }
            Key::Enter | Key::Tab | Key::Other => {
                if let Some(dead) = self.dead.take() {
                    Action::FlushAndPassThrough(dead.literal().to_string())
                } else {
                    Action::PassThrough
                }
            }
            Key::Char(ch) => {
                if event.mods.altgr
                    && let Some(mapped) = Self::map_altgr(ch)
                {
                    let mut out = String::new();
                    if let Some(dead) = self.dead.take() {
                        out.push(dead.literal());
                    }
                    out.push_str(mapped);
                    return Action::commit_only(out);
                }

                if let Some(dead) = self.dead.take() {
                    if let Some(composed) = dead.combine(ch) {
                        return Action::commit_only(composed);
                    }
                    // If the next key is a different dead key (e.g. `"` followed by `'a` -> `"á`),
                    // commit the first literally and start composing the second.
                    if !event.mods.altgr
                        && let Some(next_dead) = Self::dead_key_for(ch)
                    {
                        self.dead = Some(next_dead);
                        return Action::commit_and_preedit(
                            dead.literal().to_string(),
                            next_dead.preview(),
                        );
                    }
                    let mut out = dead.literal().to_string();
                    out.push(ch);
                    return Action::commit_only(out);
                }

                if !event.mods.altgr
                    && let Some(d) = Self::dead_key_for(ch)
                {
                    self.dead = Some(d);
                    return Action::preedit_only(d.preview());
                }

                Action::PassThrough
            }
        }
    }

    fn flush(&mut self) -> Option<String> {
        self.dead.take().map(|d| d.literal().to_string())
    }

    fn reset(&mut self) {
        self.dead = None;
    }

    fn preedit(&self) -> String {
        self.dead
            .map(|d| d.preview().to_string())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use crate::{Engine, KeyEvent, Layout};

    #[test]
    fn altgr_spanish_accents_and_inverted_punctuation() {
        let mut engine = Engine::with_layout(Layout::Spanish);
        let events = [
            KeyEvent::altgr('/'),
            KeyEvent::char('C'),
            KeyEvent::altgr('o'),
            KeyEvent::char('m'),
            KeyEvent::char('o'),
            KeyEvent::space(),
            KeyEvent::char('e'),
            KeyEvent::char('s'),
            KeyEvent::char('t'),
            KeyEvent::altgr('a'),
            KeyEvent::char('s'),
            KeyEvent::char('?'),
            KeyEvent::space(),
            KeyEvent::altgr('1'),
            KeyEvent::char('E'),
            KeyEvent::char('s'),
            KeyEvent::char('p'),
            KeyEvent::char('a'),
            KeyEvent::altgr('n'),
            KeyEvent::char('a'),
            KeyEvent::char('!'),
        ];
        assert_eq!(engine.convert_events(&events), "¿Cómo estás? ¡España!");
    }

    #[test]
    fn dead_keys_for_acute_tilde_and_diaeresis() {
        let mut engine = Engine::with_layout(Layout::Spanish);
        assert_eq!(
            engine.convert_str("ping\"uino ma~nana canci'on 'Arbol"),
            "pingüino mañana canción Árbol"
        );
        // Literal apostrophe via Space
        assert_eq!(engine.convert_str("don' t"), "don't");
    }

    #[test]
    fn backspace_cancels_dead_key() {
        let mut engine = Engine::with_layout(Layout::Spanish);
        let events = [
            KeyEvent::char('~'),
            KeyEvent::backspace(),
            KeyEvent::char('n'),
        ];
        assert_eq!(engine.convert_events(&events), "n");
    }

    #[test]
    fn adjacent_different_dead_keys_preserve_quotes_and_compose() {
        let mut engine = Engine::with_layout(Layout::Spanish);
        assert_eq!(engine.convert_str("\"'arbol\""), "\"árbol\"");
        assert_eq!(engine.convert_str("'~n"), "'ñ");
    }
}
