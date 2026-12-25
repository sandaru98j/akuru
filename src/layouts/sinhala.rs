//! Sinhala Smart Wijesekara (SLS 1134:2004) layout processor.
//!
//! Features:
//! - Complete 4-layer SLS 1134 keymap (Normal, Shift, AltGr, AltGr+Shift)
//! - Visual-order kombuwa (`ෙ` / `ෛ`) reordering into canonical Unicode order
//! - Compound vowel signs (`ේ`, `ො`, `ෝ`, `ෞ`, `ෲ`, `ෳ`)
//! - Automatic ZWJ handling for Rakaransaya (`්‍ර`), Yansaya (`්‍ය`), Repaya (`ර්‍`),
//!   and Join/Touch conjuncts (`ක්‍ෂ`, `ත්‍ව`)
//! - Smart standalone vowel composition (`ආ`, `ඇ`, `ඈ`, `ඌ`, `ඎ`, `ඐ`, `ඒ`, `ඓ`, `ඕ`, `ඖ`)
//! - Step-by-step smart Backspace within the active syllable cluster

use crate::layouts::LayoutProcessor;
use crate::{Action, Key, KeyEvent, Modifiers};

const ZWJ: char = '\u{200D}';
const ZWNJ: char = '\u{200C}';
const AL_LAKUNA: char = '්'; // U+0DCA
/// Maximum conjunct consonants chained in a single syllable cluster (bounds preedit size).
const MAX_CONJUNCTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingPrefix {
    None,
    Kombuwa,       // f -> ෙ
    DoubleKombuwa, // f f -> ෛ
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JoinKind {
    /// `\` (al-lakuna + ZWJ): visible conjunct ligature (e.g. ක්‍ෂ)
    Join,
    /// `|` (ZWJ + al-lakuna): touching consonant form
    Touch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Medial {
    /// `` ` `` -> ් + ZWJ + ර (්‍ර)
    Rakaransaya,
    /// `H` -> ් + ZWJ + ය (්‍ය)
    Yansaya,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyToken {
    /// Standard Sinhala consonant (`ක`..`ෆ`).
    Consonant(char),
    /// Standalone base vowel (`අ`, `උ`, `ඍ`, `ඏ`, `එ`, `ඔ`, `ඉ`, `ඊ`, `ඎ`, `ඐ`).
    Vowel(char),
    /// Dependent vowel sign / pillama (`්`, `ා`, `ැ`, `ෑ`, `ි`, `ී`, `ු`, `ූ`, `ෘ`, `ෲ`, `ෟ`, `ෳ`).
    Pillama(char),
    /// Visual pre-base kombuwa (`f` -> `ෙ`).
    Kombuwa,
    /// Rakaransaya (`` ` `` -> `්‍ර`).
    Rakaransaya,
    /// Yansaya (`H` -> `්‍ය`).
    Yansaya,
    /// Repaya (`~` -> `ර්‍`), placed before the consonant it modifies.
    Repaya,
    /// Conjunct joiner (`\` -> `්` + ZWJ).
    Join,
    /// Touching joiner (`|` -> ZWJ + `්`).
    Touch,
    /// Explicit ZWJ (`AltGr+/`).
    Zwj,
    /// Atomic string committed immediately (e.g. `ං`, `ඃ`, `ළු`, `ළූ`, `෴`, punctuation).
    Direct(&'static str),
}

/// Map a US-QWERTY key + modifiers to an SLS 1134 Wijesekara token.
fn map_sls1134(ch: char, mods: Modifiers) -> Option<KeyToken> {
    if mods.altgr {
        return map_altgr(ch, mods.shift);
    }

    match ch {
        // Number row & grave/tilde
        '`' => Some(KeyToken::Rakaransaya),
        '~' => Some(KeyToken::Repaya),

        // Top row (Q-P, [, ], \)
        'q' => Some(KeyToken::Pillama('ු')),
        'Q' => Some(KeyToken::Pillama('ූ')),
        'w' => Some(KeyToken::Vowel('අ')),
        'W' => Some(KeyToken::Vowel('උ')),
        'e' => Some(KeyToken::Pillama('ැ')),
        'E' => Some(KeyToken::Pillama('ෑ')),
        'r' => Some(KeyToken::Consonant('ර')),
        'R' => Some(KeyToken::Vowel('ඍ')),
        't' => Some(KeyToken::Vowel('එ')),
        'T' => Some(KeyToken::Vowel('ඔ')),
        'y' => Some(KeyToken::Consonant('හ')),
        'Y' => Some(KeyToken::Consonant('ශ')),
        'u' => Some(KeyToken::Consonant('ම')),
        'U' => Some(KeyToken::Consonant('ඹ')),
        'i' => Some(KeyToken::Consonant('ස')),
        'I' => Some(KeyToken::Consonant('ෂ')),
        'o' => Some(KeyToken::Consonant('ද')),
        'O' => Some(KeyToken::Consonant('ධ')),
        'p' => Some(KeyToken::Consonant('ච')),
        'P' => Some(KeyToken::Consonant('ඡ')),
        '[' => Some(KeyToken::Consonant('ඤ')),
        '{' => Some(KeyToken::Consonant('ඥ')),
        ']' => Some(KeyToken::Direct(";")),
        '}' => Some(KeyToken::Direct(":")),
        '\\' => Some(KeyToken::Join),
        '|' => Some(KeyToken::Touch),

        // Home row (A-L, ;, ')
        'a' => Some(KeyToken::Pillama(AL_LAKUNA)),
        'A' => Some(KeyToken::Pillama('ෟ')),
        's' => Some(KeyToken::Pillama('ි')),
        'S' => Some(KeyToken::Pillama('ී')),
        'd' => Some(KeyToken::Pillama('ා')),
        'D' => Some(KeyToken::Pillama('ෘ')),
        'f' => Some(KeyToken::Kombuwa),
        'F' => Some(KeyToken::Consonant('ෆ')),
        'g' => Some(KeyToken::Consonant('ට')),
        'G' => Some(KeyToken::Consonant('ඨ')),
        'h' => Some(KeyToken::Consonant('ය')),
        'H' => Some(KeyToken::Yansaya),
        'j' => Some(KeyToken::Consonant('ව')),
        'J' => Some(KeyToken::Direct("ළු")),
        'k' => Some(KeyToken::Consonant('න')),
        'K' => Some(KeyToken::Consonant('ණ')),
        'l' => Some(KeyToken::Consonant('ක')),
        'L' => Some(KeyToken::Consonant('ඛ')),
        ';' => Some(KeyToken::Consonant('ත')),
        ':' => Some(KeyToken::Consonant('ථ')),
        '\'' => Some(KeyToken::Direct(".")),
        '"' => Some(KeyToken::Direct(",")),

        // Bottom row (Z-M, ,, ., /)
        'z' => Some(KeyToken::Direct("'")),
        'Z' => Some(KeyToken::Direct("\"")),
        'x' => Some(KeyToken::Direct("ං")),
        'X' => Some(KeyToken::Consonant('ඞ')),
        'c' => Some(KeyToken::Consonant('ජ')),
        'C' => Some(KeyToken::Consonant('ඣ')),
        'v' => Some(KeyToken::Consonant('ඩ')),
        'V' => Some(KeyToken::Consonant('ඪ')),
        'b' => Some(KeyToken::Vowel('ඉ')),
        'B' => Some(KeyToken::Vowel('ඊ')),
        'n' => Some(KeyToken::Consonant('බ')),
        'N' => Some(KeyToken::Consonant('භ')),
        'm' => Some(KeyToken::Consonant('ප')),
        'M' => Some(KeyToken::Consonant('ඵ')),
        ',' => Some(KeyToken::Consonant('ල')),
        '<' => Some(KeyToken::Consonant('ළ')),
        '.' => Some(KeyToken::Consonant('ග')),
        '>' => Some(KeyToken::Consonant('ඝ')),
        '/' => Some(KeyToken::Direct("/")),
        '?' => Some(KeyToken::Direct("?")),

        _ => None,
    }
}

/// AltGr and AltGr+Shift layer (Sanyaka consonants, rare vowels, Visargaya, Kunddaliya, ZWJ/ZWNJ).
fn map_altgr(ch: char, shift: bool) -> Option<KeyToken> {
    match (ch, shift) {
        // Sanyaka consonants
        ('o' | 'O', _) => Some(KeyToken::Consonant('ඳ')),
        ('.' | '>', _) => Some(KeyToken::Consonant('ඟ')),
        ('v' | 'V', _) => Some(KeyToken::Consonant('ඬ')),
        ('c' | 'C', _) => Some(KeyToken::Consonant('ඦ')),

        // Visargaya
        ('x' | 'X', _) => Some(KeyToken::Direct("ඃ")),

        // Rare standalone vowels & long vocalic signs
        ('r' | 'R', _) => Some(KeyToken::Vowel('ඎ')),
        (',', false) => Some(KeyToken::Vowel('ඏ')),
        ('<' | ',', true) => Some(KeyToken::Vowel('ඐ')),
        ('d' | 'D', _) => Some(KeyToken::Pillama('ෲ')),
        ('a' | 'A', _) => Some(KeyToken::Pillama('ෳ')),
        ('j' | 'J', _) => Some(KeyToken::Direct("ළූ")),

        // Kunddaliya & join control characters
        ('\'' | '"', false) => Some(KeyToken::Direct("෴")),
        ('/', false) => Some(KeyToken::Zwj),
        ('?' | '/', true) => Some(KeyToken::Direct("\u{200C}")), // ZWNJ

        // Sinhala Lith Illakkam (SLS 1134:2011) on AltGr + digits
        ('0', false) => Some(KeyToken::Direct("෦")),
        ('1', false) => Some(KeyToken::Direct("෧")),
        ('2', false) => Some(KeyToken::Direct("෨")),
        ('3', false) => Some(KeyToken::Direct("෩")),
        ('4', false) => Some(KeyToken::Direct("෪")),
        ('5', false) => Some(KeyToken::Direct("෫")),
        ('6', false) => Some(KeyToken::Direct("෬")),
        ('7', false) => Some(KeyToken::Direct("෭")),
        ('8', false) => Some(KeyToken::Direct("෮")),
        ('9', false) => Some(KeyToken::Direct("෯")),

        // Keep ZWNJ constant referenced cleanly
        _ => {
            let _ = ZWNJ;
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Syllable {
    repaya: bool,
    /// First consonant plus any `(JoinKind, consonant)` conjunct extensions.
    first: char,
    conjuncts: Vec<(JoinKind, char)>,
    pending_join: Option<JoinKind>,
    medial: Option<Medial>,
    vowel: Option<char>,
    /// True if `ෙ` or `ෛ` came from a pre-base `f` key so Backspace restores it cleanly.
    from_kombuwa_prefix: bool,
    /// True if `ෲ` or `ෳ` was formed by pressing `D`+`D` or `A`+`A` (for smart Backspace).
    doubled_sign: bool,
}

impl Syllable {
    fn new(first: char, repaya: bool, prefix: PendingPrefix) -> Self {
        let (vowel, from_kombuwa_prefix) = match prefix {
            PendingPrefix::None => (None, false),
            PendingPrefix::Kombuwa => (Some('ෙ'), true),
            PendingPrefix::DoubleKombuwa => (Some('ෛ'), true),
        };
        Self {
            repaya,
            first,
            conjuncts: Vec::new(),
            pending_join: None,
            medial: None,
            vowel,
            from_kombuwa_prefix,
            doubled_sign: false,
        }
    }

    fn render(&self) -> String {
        let mut out = String::with_capacity(12);
        if self.repaya {
            out.push('ර');
            out.push(AL_LAKUNA);
            out.push(ZWJ);
        }
        out.push(self.first);
        for &(kind, ch) in &self.conjuncts {
            match kind {
                JoinKind::Join => {
                    out.push(AL_LAKUNA);
                    out.push(ZWJ);
                }
                JoinKind::Touch => {
                    out.push(ZWJ);
                    out.push(AL_LAKUNA);
                }
            }
            out.push(ch);
        }
        if let Some(kind) = self.pending_join {
            match kind {
                JoinKind::Join => {
                    out.push(AL_LAKUNA);
                    out.push(ZWJ);
                }
                JoinKind::Touch => {
                    out.push(ZWJ);
                    out.push(AL_LAKUNA);
                }
            }
        }
        if let Some(medial) = self.medial {
            out.push(AL_LAKUNA);
            out.push(ZWJ);
            match medial {
                Medial::Rakaransaya => out.push('ර'),
                Medial::Yansaya => out.push('ය'),
            }
        }
        if let Some(v) = self.vowel {
            out.push(v);
        }
        out
    }

    /// Try to apply a pillama to this syllable. Returns `true` if absorbed.
    fn apply_pillama(&mut self, sign: char) -> bool {
        if self.pending_join.is_some() {
            return false;
        }
        match (self.vowel, sign) {
            (None, s) => {
                self.vowel = Some(s);
                self.doubled_sign = false;
                true
            }
            // Compound kombuwa rules
            (Some('ෙ'), AL_LAKUNA) => {
                self.vowel = Some('ේ');
                true
            }
            (Some('ෙ'), 'ා') => {
                self.vowel = Some('ො');
                true
            }
            (Some('ො'), AL_LAKUNA) | (Some('ේ'), 'ා') => {
                self.vowel = Some('ෝ');
                true
            }
            (Some('ෙ'), 'ෟ') => {
                self.vowel = Some('ෞ');
                true
            }
            // Double D (ෘ + ෘ -> ෲ) and double A (ෟ + ෟ -> ෳ)
            (Some('ෘ'), 'ෘ') => {
                self.vowel = Some('ෲ');
                self.doubled_sign = true;
                true
            }
            (Some('ෟ'), 'ෟ') => {
                self.vowel = Some('ෳ');
                self.doubled_sign = true;
                true
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VowelState {
    /// Standalone vowel that may combine with a pillama (e.g. `අ` + `ා` -> `ආ`).
    Base(char),
    /// Composed vowel (tracks origin so Backspace undoes one keystroke).
    Composed {
        result: char,
        previous: PreviousVowel,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviousVowel {
    Base(char),
    KombuwaPrefix, // f + t -> ඓ; Backspace returns to pending ෙ
}

impl VowelState {
    fn render(&self) -> String {
        match *self {
            VowelState::Base(c) => c.to_string(),
            VowelState::Composed { result, .. } => result.to_string(),
        }
    }

    fn combine_pillama(base: char, sign: char) -> Option<char> {
        match (base, sign) {
            ('අ', 'ා') => Some('ආ'),
            ('අ', 'ැ') => Some('ඇ'),
            ('අ', 'ෑ') => Some('ඈ'),
            ('උ', 'ෟ') => Some('ඌ'),
            ('ඍ', 'ෘ') => Some('ඎ'),
            ('ඏ', 'ෟ') => Some('ඐ'),
            ('එ', AL_LAKUNA) => Some('ඒ'),
            ('ඔ', AL_LAKUNA) => Some('ඕ'),
            ('ඔ', 'ෟ') => Some('ඖ'),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum State {
    #[default]
    Empty,
    Pending {
        prefix: PendingPrefix,
        repaya: bool,
    },
    Vowel(VowelState),
    Syllable(Syllable),
}

impl State {
    fn is_empty(&self) -> bool {
        matches!(self, State::Empty)
    }

    fn render(&self) -> String {
        match self {
            State::Empty => String::new(),
            State::Pending { prefix, repaya } => {
                let mut s = String::new();
                match prefix {
                    PendingPrefix::None => {}
                    PendingPrefix::Kombuwa => s.push('ෙ'),
                    PendingPrefix::DoubleKombuwa => s.push('ෛ'),
                }
                if *repaya {
                    s.push('ර');
                    s.push(AL_LAKUNA);
                    s.push(ZWJ);
                }
                s
            }
            State::Vowel(v) => v.render(),
            State::Syllable(syl) => syl.render(),
        }
    }
}

/// Stateful Smart Wijesekara processor.
#[derive(Debug, Default)]
pub struct SinhalaProcessor {
    state: State,
}

impl SinhalaProcessor {
    fn take_flushed(&mut self) -> Option<String> {
        if self.state.is_empty() {
            return None;
        }
        let text = self.state.render();
        self.state = State::Empty;
        if text.is_empty() { None } else { Some(text) }
    }

    fn handle_backspace(&mut self) -> Action {
        match &mut self.state {
            State::Empty => Action::PassThrough,
            State::Pending { prefix, repaya } => {
                if *repaya {
                    *repaya = false;
                } else {
                    match prefix {
                        PendingPrefix::DoubleKombuwa => *prefix = PendingPrefix::Kombuwa,
                        PendingPrefix::Kombuwa => *prefix = PendingPrefix::None,
                        PendingPrefix::None => {}
                    }
                }
                if *prefix == PendingPrefix::None && !*repaya {
                    self.state = State::Empty;
                }
                Action::preedit_only(self.state.render())
            }
            State::Vowel(vs) => {
                match *vs {
                    VowelState::Base(_) => {
                        self.state = State::Empty;
                    }
                    VowelState::Composed { previous, .. } => match previous {
                        PreviousVowel::Base(b) => self.state = State::Vowel(VowelState::Base(b)),
                        PreviousVowel::KombuwaPrefix => {
                            self.state = State::Pending {
                                prefix: PendingPrefix::Kombuwa,
                                repaya: false,
                            };
                        }
                    },
                }
                Action::preedit_only(self.state.render())
            }
            State::Syllable(syl) => {
                // Undo the last logical typing step on the active syllable.
                if let Some(v) = syl.vowel {
                    match v {
                        'ෝ' => syl.vowel = Some('ො'),
                        'ො' | 'ේ' | 'ෞ' => syl.vowel = Some('ෙ'),
                        'ෲ' if syl.doubled_sign => {
                            syl.vowel = Some('ෘ');
                            syl.doubled_sign = false;
                        }
                        'ෳ' if syl.doubled_sign => {
                            syl.vowel = Some('ෟ');
                            syl.doubled_sign = false;
                        }
                        'ෙ' | 'ෛ' if syl.from_kombuwa_prefix => {
                            // If medial/conjuncts exist, undo those before removing the consonant!
                            if syl.medial.is_some() {
                                syl.medial = None;
                            } else if syl.pending_join.is_some() {
                                syl.pending_join = None;
                            } else if let Some((kind, _)) = syl.conjuncts.pop() {
                                syl.pending_join = Some(kind);
                            } else {
                                // Remove the consonant and restore the pre-base kombuwa prefix
                                let prefix = if v == 'ෛ' {
                                    PendingPrefix::DoubleKombuwa
                                } else {
                                    PendingPrefix::Kombuwa
                                };
                                let repaya = syl.repaya;
                                self.state = State::Pending { prefix, repaya };
                            }
                        }
                        _ => syl.vowel = None,
                    }
                } else if syl.medial.is_some() {
                    syl.medial = None;
                } else if syl.pending_join.is_some() {
                    syl.pending_join = None;
                } else if let Some((kind, _)) = syl.conjuncts.pop() {
                    syl.pending_join = Some(kind);
                } else if syl.repaya {
                    self.state = State::Pending {
                        prefix: PendingPrefix::None,
                        repaya: true,
                    };
                } else {
                    self.state = State::Empty;
                }
                Action::preedit_only(self.state.render())
            }
        }
    }

    fn handle_token(&mut self, token: KeyToken) -> Action {
        match token {
            KeyToken::Kombuwa => match &mut self.state {
                State::Empty => {
                    self.state = State::Pending {
                        prefix: PendingPrefix::Kombuwa,
                        repaya: false,
                    };
                    Action::preedit_only(self.state.render())
                }
                State::Pending {
                    prefix: PendingPrefix::None,
                    repaya: true,
                } => {
                    self.state = State::Pending {
                        prefix: PendingPrefix::Kombuwa,
                        repaya: true,
                    };
                    Action::preedit_only(self.state.render())
                }
                State::Pending {
                    prefix: PendingPrefix::Kombuwa,
                    repaya,
                } => {
                    let repaya = *repaya;
                    self.state = State::Pending {
                        prefix: PendingPrefix::DoubleKombuwa,
                        repaya,
                    };
                    Action::preedit_only(self.state.render())
                }
                _ => {
                    let commit = self.take_flushed();
                    self.state = State::Pending {
                        prefix: PendingPrefix::Kombuwa,
                        repaya: false,
                    };
                    Action::commit_and_preedit(commit.unwrap_or_default(), self.state.render())
                }
            },

            KeyToken::Repaya => match &mut self.state {
                State::Empty => {
                    self.state = State::Pending {
                        prefix: PendingPrefix::None,
                        repaya: true,
                    };
                    Action::preedit_only(self.state.render())
                }
                State::Pending { prefix, repaya } if !*repaya => {
                    let prefix = *prefix;
                    self.state = State::Pending {
                        prefix,
                        repaya: true,
                    };
                    Action::preedit_only(self.state.render())
                }
                _ => {
                    let commit = self.take_flushed();
                    self.state = State::Pending {
                        prefix: PendingPrefix::None,
                        repaya: true,
                    };
                    Action::commit_and_preedit(commit.unwrap_or_default(), self.state.render())
                }
            },

            KeyToken::Consonant(c) => {
                // If active syllable is waiting for a conjunct consonant after Join/Touch, attach it!
                if let State::Syllable(syl) = &mut self.state
                    && let Some(kind) = syl.pending_join.take()
                {
                    if syl.conjuncts.len() < MAX_CONJUNCTS {
                        syl.conjuncts.push((kind, c));
                        return Action::preedit_only(syl.render());
                    }
                    // Cluster cap reached: commit previous cluster and start fresh.
                    let commit = self.take_flushed();
                    self.state = State::Syllable(Syllable::new(c, false, PendingPrefix::None));
                    return Action::commit_and_preedit(
                        commit.unwrap_or_default(),
                        self.state.render(),
                    );
                }

                // Consume pending Kombuwa / Repaya prefix if present; otherwise flush previous cluster.
                let (commit, prefix, repaya) = match &self.state {
                    State::Pending { prefix, repaya } => (None, *prefix, *repaya),
                    _ => (self.take_flushed(), PendingPrefix::None, false),
                };

                self.state = State::Syllable(Syllable::new(c, repaya, prefix));
                Action::commit_and_preedit(commit.unwrap_or_default(), self.state.render())
            }

            KeyToken::Vowel(v) => {
                // Smart rule: pending Kombuwa (`f`) + `එ` (`t`) -> `ඓ`!
                if v == 'එ'
                    && matches!(
                        self.state,
                        State::Pending {
                            prefix: PendingPrefix::Kombuwa,
                            repaya: false
                        }
                    )
                {
                    self.state = State::Vowel(VowelState::Composed {
                        result: 'ඓ',
                        previous: PreviousVowel::KombuwaPrefix,
                    });
                    return Action::preedit_only(self.state.render());
                }

                let commit = self.take_flushed();
                // Vowels that can compose with a following pillama stay in preedit; others commit now.
                if matches!(v, 'අ' | 'උ' | 'ඍ' | 'ඏ' | 'එ' | 'ඔ') {
                    self.state = State::Vowel(VowelState::Base(v));
                    Action::commit_and_preedit(commit.unwrap_or_default(), self.state.render())
                } else {
                    let mut out = commit.unwrap_or_default();
                    out.push(v);
                    Action::commit_only(out)
                }
            }

            KeyToken::Pillama(sign) => {
                match &mut self.state {
                    State::Syllable(syl) => {
                        if syl.apply_pillama(sign) {
                            return Action::preedit_only(syl.render());
                        }
                    }
                    State::Vowel(VowelState::Base(base)) => {
                        if let Some(composed) = VowelState::combine_pillama(*base, sign) {
                            let b = *base;
                            self.state = State::Vowel(VowelState::Composed {
                                result: composed,
                                previous: PreviousVowel::Base(b),
                            });
                            return Action::preedit_only(self.state.render());
                        }
                    }
                    _ => {}
                }

                // Fallback: flush current cluster and emit raw pillama.
                let mut out = self.take_flushed().unwrap_or_default();
                out.push(sign);
                Action::commit_only(out)
            }

            KeyToken::Rakaransaya => {
                if let State::Syllable(syl) = &mut self.state
                    && syl.medial.is_none()
                    && syl.pending_join.is_none()
                    && (syl.vowel.is_none()
                        || syl.vowel == Some(AL_LAKUNA)
                        || syl.from_kombuwa_prefix)
                {
                    // Absorb redundant al-lakuna (e.g. `l` + `a` + `` ` `` -> `ක්‍ර`).
                    if syl.vowel == Some(AL_LAKUNA) {
                        syl.vowel = None;
                    }
                    syl.medial = Some(Medial::Rakaransaya);
                    return Action::preedit_only(syl.render());
                }
                let mut out = self.take_flushed().unwrap_or_default();
                out.push(AL_LAKUNA);
                out.push(ZWJ);
                out.push('ර');
                Action::commit_only(out)
            }

            KeyToken::Yansaya => {
                if let State::Syllable(syl) = &mut self.state
                    && syl.medial.is_none()
                    && syl.pending_join.is_none()
                    && (syl.vowel.is_none()
                        || syl.vowel == Some(AL_LAKUNA)
                        || syl.from_kombuwa_prefix)
                {
                    if syl.vowel == Some(AL_LAKUNA) {
                        syl.vowel = None;
                    }
                    syl.medial = Some(Medial::Yansaya);
                    return Action::preedit_only(syl.render());
                }
                let mut out = self.take_flushed().unwrap_or_default();
                out.push(AL_LAKUNA);
                out.push(ZWJ);
                out.push('ය');
                Action::commit_only(out)
            }

            KeyToken::Join => {
                if let State::Syllable(syl) = &mut self.state
                    && syl.pending_join.is_none()
                    && syl.medial.is_none()
                    && (syl.vowel.is_none()
                        || syl.vowel == Some(AL_LAKUNA)
                        || syl.from_kombuwa_prefix)
                {
                    if syl.vowel == Some(AL_LAKUNA) {
                        syl.vowel = None;
                    }
                    syl.pending_join = Some(JoinKind::Join);
                    return Action::preedit_only(syl.render());
                }
                let mut out = self.take_flushed().unwrap_or_default();
                out.push(AL_LAKUNA);
                out.push(ZWJ);
                Action::commit_only(out)
            }

            KeyToken::Touch => {
                if let State::Syllable(syl) = &mut self.state
                    && syl.pending_join.is_none()
                    && syl.medial.is_none()
                    && (syl.vowel.is_none() || syl.from_kombuwa_prefix)
                {
                    syl.pending_join = Some(JoinKind::Touch);
                    return Action::preedit_only(syl.render());
                }
                let mut out = self.take_flushed().unwrap_or_default();
                out.push(ZWJ);
                out.push(AL_LAKUNA);
                Action::commit_only(out)
            }

            KeyToken::Zwj => {
                // Typing `consonant + ් + ZWJ` upgrades cleanly into a Join conjunct.
                if let State::Syllable(syl) = &mut self.state
                    && syl.vowel == Some(AL_LAKUNA)
                    && syl.pending_join.is_none()
                {
                    syl.vowel = None;
                    syl.pending_join = Some(JoinKind::Join);
                    return Action::preedit_only(syl.render());
                }
                let mut out = self.take_flushed().unwrap_or_default();
                out.push(ZWJ);
                Action::commit_only(out)
            }

            KeyToken::Direct(s) => {
                let mut out = self.take_flushed().unwrap_or_default();
                out.push_str(s);
                Action::commit_only(out)
            }
        }
    }
}

impl LayoutProcessor for SinhalaProcessor {
    fn process_key(&mut self, event: KeyEvent) -> Action {
        match event.key {
            Key::Backspace => self.handle_backspace(),
            Key::Escape => {
                if self.state.is_empty() {
                    Action::PassThrough
                } else {
                    self.state = State::Empty;
                    Action::Handled {
                        commit: None,
                        preedit: None,
                    }
                }
            }
            Key::Space => match self.take_flushed() {
                Some(flushed) => Action::commit_only(format!("{flushed} ")),
                None => Action::PassThrough,
            },
            Key::Enter | Key::Tab | Key::Other => match self.take_flushed() {
                Some(flushed) => Action::FlushAndPassThrough(flushed),
                None => Action::PassThrough,
            },
            Key::Char(ch) => {
                if let Some(token) = map_sls1134(ch, event.mods) {
                    self.handle_token(token)
                } else {
                    match self.take_flushed() {
                        Some(flushed) => Action::FlushAndPassThrough(flushed),
                        None => Action::PassThrough,
                    }
                }
            }
        }
    }

    fn flush(&mut self) -> Option<String> {
        self.take_flushed()
    }

    fn reset(&mut self) {
        self.state = State::Empty;
    }

    fn preedit(&self) -> String {
        self.state.render()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, Layout};

    fn si(input: &str) -> String {
        let mut engine = Engine::with_layout(Layout::Sinhala);
        engine.convert_str(input)
    }

    #[test]
    fn common_sinhala_words() {
        // කොහොමද = f l d + f y d + u + o
        assert_eq!(si("fldfyduo"), "කොහොමද");
        // අම්මා = w + u a + u d
        assert_eq!(si("wuau d").replace(' ', ""), "අම්මා");
        assert_eq!(si("wuaud"), "අම්මා");
        // ලංකා = , + x + l d
        assert_eq!(si(",xld"), "ලංකා");
        // සිංහල = i s + x + y + ,
        assert_eq!(si("isxy,"), "සිංහල");
        // ආයුබෝවන් = w d + h q + f n d a + j + k a
        assert_eq!(si("wdhqfndajka"), "ආයුබෝවන්");
        // මෙතන = f u + ; + k
        assert_eq!(si("fu;k"), "මෙතන");
        // කමෙ = l + f u (kombuwa attaches to ම, not ක!)
        assert_eq!(si("lfu"), "කමෙ");
    }

    #[test]
    fn rakaransaya_yansaya_repaya_and_conjuncts() {
        // ශ්‍රී = Y + ` + S
        assert_eq!(si("Y`S"), "ශ්\u{200D}රී");
        // ක්‍රමය = l + ` + u + h
        assert_eq!(si("l`uh"), "ක්\u{200D}රමය");
        // මුඛ්‍ය = u q + L + H
        assert_eq!(si("uqLH"), "මුඛ්\u{200D}ය");
        // ප්‍රේමය = f + m + ` + a + u + h (visual kombuwa + rakaransaya + diga!)
        assert_eq!(si("fm`auh"), "ප්\u{200D}රේමය");
        // කර්‍ම = l + ~ + u
        assert_eq!(si("l~u"), "කර්\u{200D}ම");
        // ක්‍ෂේ = f + l + \ + I + a (conjunct with visual kombuwa!)
        assert_eq!(si("fl\\Ia"), "ක්\u{200D}ෂේ");
    }

    #[test]
    fn standalone_vowel_composition() {
        assert_eq!(si("wd"), "ආ");
        assert_eq!(si("we"), "ඇ");
        assert_eq!(si("wE"), "ඈ");
        assert_eq!(si("WA"), "ඌ");
        assert_eq!(si("RD"), "ඎ");
        assert_eq!(si("ta"), "ඒ");
        assert_eq!(si("ft"), "ඓ");
        assert_eq!(si("Ta"), "ඕ");
        assert_eq!(si("TA"), "ඖ");
        assert_eq!(si("bB"), "ඉඊ");
    }

    #[test]
    fn compound_vowel_signs_and_double_signs() {
        // f l -> කෙ, f l a -> කේ, f l d -> කො, f l d a -> කෝ, f l A -> කෞ, f f l -> කෛ
        assert_eq!(si("fl"), "කෙ");
        assert_eq!(si("fla"), "කේ");
        assert_eq!(si("fld"), "කො");
        assert_eq!(si("flda"), "කෝ");
        assert_eq!(si("flA"), "කෞ");
        assert_eq!(si("ffl"), "කෛ");
        // ගෞරව = f . A r j
        assert_eq!(si("f.Arj"), "ගෞරව");
        // Double D -> ෲ, Double A -> ෳ
        assert_eq!(si("lD"), "කෘ");
        assert_eq!(si("lDD"), "කෲ");
        assert_eq!(si("lA"), "කෟ");
        assert_eq!(si("lAA"), "කෳ");
    }

    #[test]
    fn altgr_sanyaka_and_specials() {
        let mut engine = Engine::with_layout(Layout::Sinhala);
        let events = [
            KeyEvent::altgr('o'), // ඳ
            KeyEvent::altgr('.'), // ඟ
            KeyEvent::altgr('v'), // ඬ
            KeyEvent::altgr('c'), // ඦ
            KeyEvent::altgr('x'), // ඃ
            KeyEvent::altgr('\''), // ෴
        ];
        assert_eq!(engine.convert_events(&events), "ඳඟඬඦඃ෴");
    }

    #[test]
    fn smart_backspace_undoes_one_step_at_a_time() {
        let mut engine = Engine::with_layout(Layout::Sinhala);

        // Build ප්‍රේ: f -> m -> ` -> a
        engine.process_key(KeyEvent::char('f'));
        assert_eq!(engine.preedit(), "ෙ");
        engine.process_key(KeyEvent::char('m'));
        assert_eq!(engine.preedit(), "පෙ");
        engine.process_key(KeyEvent::char('`'));
        assert_eq!(engine.preedit(), "ප්\u{200D}රෙ");
        engine.process_key(KeyEvent::char('a'));
        assert_eq!(engine.preedit(), "ප්\u{200D}රේ");

        // Backspace unwinds cleanly step by step
        engine.process_key(KeyEvent::backspace());
        assert_eq!(engine.preedit(), "ප්\u{200D}රෙ");
        engine.process_key(KeyEvent::backspace());
        assert_eq!(engine.preedit(), "පෙ");
        engine.process_key(KeyEvent::backspace());
        assert_eq!(engine.preedit(), "ෙ");
        engine.process_key(KeyEvent::backspace());
        assert_eq!(engine.preedit(), "");

        // Once preedit is empty, Backspace passes through to the app
        assert_eq!(engine.process_key(KeyEvent::backspace()), Action::PassThrough);
    }

    #[test]
    fn smart_backspace_on_composed_vowels() {
        let mut engine = Engine::with_layout(Layout::Sinhala);
        engine.process_key(KeyEvent::char('w')); // අ
        engine.process_key(KeyEvent::char('d')); // ආ
        assert_eq!(engine.preedit(), "ආ");

        engine.process_key(KeyEvent::backspace());
        assert_eq!(engine.preedit(), "අ");
        engine.process_key(KeyEvent::backspace());
        assert_eq!(engine.preedit(), "");
    }

    #[test]
    fn enter_flushes_and_forwards_key() {
        let mut engine = Engine::with_layout(Layout::Sinhala);
        engine.process_key(KeyEvent::char('l'));
        assert_eq!(
            engine.process_key(KeyEvent::enter()),
            Action::FlushAndPassThrough("ක".to_string())
        );
        assert_eq!(engine.preedit(), "");
    }

    #[test]
    fn forgiving_halant_before_medial_and_reversed_o_sign() {
        // Accidental al-lakuna before rakaransaya/yansaya should not double-halant
        assert_eq!(si("la`"), "ක්\u{200D}ර");
        assert_eq!(si("laH"), "ක්\u{200D}ය");
        // Reversed `f l a d` still composes `කෝ`
        assert_eq!(si("flad"), "කෝ");
    }

    #[test]
    fn conjunct_chain_is_bounded() {
        let mut engine = Engine::with_layout(Layout::Sinhala);
        let mut input = String::from("l");
        for _ in 0..40 {
            input.push_str("\\l");
        }
        let out = engine.convert_str(&input);
        assert!(out.contains('ක'));
        assert!(engine.preedit().is_empty());
    }
}
