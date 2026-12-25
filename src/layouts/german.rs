//! German (DE) layout processor — US-QWERTY base with AltGr & dead-key accents.
//!
//! - AltGr shortcuts:
//!   - `AltGr+a/A` -> `ä` / `Ä`
//!   - `AltGr+o/O` -> `ö` / `Ö`
//!   - `AltGr+u/U` -> `ü` / `Ü`
//!   - `AltGr+s/S` -> `ß` / `ẞ`
//!   - `AltGr+e` / `AltGr+5` -> `€`
//!   - `AltGr+,` / `AltGr+.` -> `„` / `“`
//! - Dead-key `"` (diaeresis):
//!   - `"a` -> `ä`, `"o` -> `ö`, `"u` -> `ü`, `"s` -> `ß` (and uppercase)
//!   - `"` + `Space` -> `"` (literal double quote)
//!   - `"` + any other key `c` -> `"c`

use crate::layouts::LayoutProcessor;
use crate::{Action, Key, KeyEvent};

#[derive(Debug, Default)]
pub struct GermanProcessor {
    dead_diaeresis: bool,
}

impl GermanProcessor {
    fn map_altgr(ch: char) -> Option<&'static str> {
        match ch {
            'a' => Some("ä"),
            'A' => Some("Ä"),
            'o' => Some("ö"),
            'O' => Some("Ö"),
            'u' => Some("ü"),
            'U' => Some("Ü"),
            's' => Some("ß"),
            'S' => Some("ẞ"),
            'e' | 'E' | '5' => Some("€"),
            ',' => Some("„"),
            '.' => Some("“"),
            _ => None,
        }
    }

    fn combine_diaeresis(ch: char) -> Option<&'static str> {
        match ch {
            'a' => Some("ä"),
            'A' => Some("Ä"),
            'o' => Some("ö"),
            'O' => Some("Ö"),
            'u' => Some("ü"),
            'U' => Some("Ü"),
            's' => Some("ß"),
            'S' => Some("ẞ"),
            '"' => Some("\""),
            _ => None,
        }
    }
}

impl LayoutProcessor for GermanProcessor {
    fn process_key(&mut self, event: KeyEvent) -> Action {
        match event.key {
            Key::Backspace => {
                if self.dead_diaeresis {
                    self.dead_diaeresis = false;
                    Action::Handled {
                        commit: None,
                        preedit: None,
                    }
                } else {
                    Action::PassThrough
                }
            }
            Key::Escape => {
                if self.dead_diaeresis {
                    self.dead_diaeresis = false;
                    Action::Handled {
                        commit: None,
                        preedit: None,
                    }
                } else {
                    Action::PassThrough
                }
            }
            Key::Space => {
                if self.dead_diaeresis {
                    self.dead_diaeresis = false;
                    Action::commit_only("\"")
                } else {
                    Action::PassThrough
                }
            }
            Key::Enter | Key::Tab | Key::Other => {
                if self.dead_diaeresis {
                    self.dead_diaeresis = false;
                    Action::FlushAndPassThrough("\"".to_string())
                } else {
                    Action::PassThrough
                }
            }
            Key::Char(ch) => {
                if event.mods.altgr
                    && let Some(mapped) = Self::map_altgr(ch)
                {
                    let mut out = String::new();
                    if self.dead_diaeresis {
                        self.dead_diaeresis = false;
                        out.push('"');
                    }
                    out.push_str(mapped);
                    return Action::commit_only(out);
                }

                if self.dead_diaeresis {
                    self.dead_diaeresis = false;
                    if let Some(composed) = Self::combine_diaeresis(ch) {
                        return Action::commit_only(composed);
                    }
                    return Action::commit_only(format!("\"{ch}"));
                }

                if ch == '"' && !event.mods.altgr {
                    self.dead_diaeresis = true;
                    return Action::preedit_only("¨");
                }

                Action::PassThrough
            }
        }
    }

    fn flush(&mut self) -> Option<String> {
        if self.dead_diaeresis {
            self.dead_diaeresis = false;
            Some("\"".to_string())
        } else {
            None
        }
    }

    fn reset(&mut self) {
        self.dead_diaeresis = false;
    }

    fn preedit(&self) -> String {
        if self.dead_diaeresis {
            "¨".to_string()
        } else {
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Engine, KeyEvent, Layout};

    #[test]
    fn altgr_umlauts_and_eszett() {
        let mut engine = Engine::with_layout(Layout::German);
        let events = [
            KeyEvent::char('G'),
            KeyEvent::char('r'),
            KeyEvent::altgr('u'),
            KeyEvent::altgr('s'),
            KeyEvent::char('e'),
            KeyEvent::space(),
            KeyEvent::altgr('A'),
            KeyEvent::altgr('O'),
            KeyEvent::altgr('U'),
            KeyEvent::space(),
            KeyEvent::char('5'),
            KeyEvent::altgr('e'),
        ];
        assert_eq!(engine.convert_events(&events), "Grüße ÄÖÜ 5€");
    }

    #[test]
    fn dead_key_diaeresis_and_literal_quotes() {
        let mut engine = Engine::with_layout(Layout::German);
        assert_eq!(engine.convert_str("\"uber Stra\"se \"Osterreich"), "über Straße Österreich");

        // Literal quote with space or non-vowel
        assert_eq!(engine.convert_str("\" hallo\""), "\"hallo\"");
        assert_eq!(engine.convert_str("\"hallo\""), "\"hallo\"");
    }

    #[test]
    fn backspace_cancels_pending_dead_key() {
        let mut engine = Engine::with_layout(Layout::German);
        let events = [
            KeyEvent::char('"'),
            KeyEvent::backspace(),
            KeyEvent::char('a'),
        ];
        assert_eq!(engine.convert_events(&events), "a");
    }
}
