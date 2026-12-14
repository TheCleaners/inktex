//! TeX mode: typed LaTeX commands become Unicode.
//!
//! A sans-IO state machine. A frontend feeds it key presses with
//! [`TexMode::process_key`], commits the text it returns, and after every
//! call shows [`TexMode::preedit`] and [`TexMode::candidates`]. See
//! `doc/design/input-modes.md` for the behaviour this implements.

use crate::symbols::{Symbol, SymbolTable};

/// A key, already translated from the platform's key codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Escape,
    Enter,
    Tab,
    Up,
    Down,
    PageUp,
    PageDown,
    /// Any key TeX mode has no use for (arrows, Home, function keys, …).
    Other,
}

/// Modifier state for a key press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub super_: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        control: false,
        alt: false,
        super_: false,
    };

    /// As bits: Shift 1, Control 2, Alt 4, Super 8 (the C ABI's
    /// `INKTEX_MOD_*`, and Frontend1's `Held` signal).
    pub fn bits(self) -> u32 {
        u32::from(self.shift)
            | u32::from(self.control) << 1
            | u32::from(self.alt) << 2
            | u32::from(self.super_) << 3
    }

    /// From [`Modifiers::bits`].
    pub fn from_bits(bits: u32) -> Modifiers {
        Modifiers {
            shift: bits & 1 != 0,
            control: bits & 2 != 0,
            alt: bits & 4 != 0,
            super_: bits & 8 != 0,
        }
    }

    /// Control, Alt or Super: shortcuts TeX mode never consumes.
    fn command_key(self) -> bool {
        self.control || self.alt || self.super_
    }
}

/// What a key press did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyResult {
    /// Whether TeX mode consumed the key. If false, the frontend passes the
    /// key on to the application *after* committing `commit`.
    pub handled: bool,
    /// Text to commit now (possibly empty).
    pub commit: String,
}

impl KeyResult {
    fn handled(commit: impl Into<String>) -> KeyResult {
        KeyResult {
            handled: true,
            commit: commit.into(),
        }
    }

    fn passed(commit: impl Into<String>) -> KeyResult {
        KeyResult {
            handled: false,
            commit: commit.into(),
        }
    }
}

/// One entry of the candidate list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// What committing this candidate inserts.
    pub text: String,
    /// The command it comes from, shown as a hint (may be empty).
    pub command: String,
}

impl Candidate {
    /// How a candidate list shows it: the text, then the command as a hint.
    pub fn label(&self) -> String {
        if self.command.is_empty() {
            self.text.clone()
        } else {
            format!("{}  {}", self.text, self.command)
        }
    }
}

/// Behaviour switches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TexConfig {
    /// Whether `^` and `_` start superscript and subscript conversion.
    pub scripts: bool,
    /// Candidates per page, for number-key selection and paging.
    pub page_size: usize,
    /// Upper bound on candidates offered for one prefix.
    pub max_candidates: usize,
}

impl Default for TexConfig {
    fn default() -> TexConfig {
        TexConfig {
            scripts: true,
            page_size: 9,
            max_candidates: 200,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// `\name`: `buf` includes the backslash.
    Command {
        buf: String,
        candidates: Vec<Candidate>,
        cursor: Option<usize>,
    },
    /// `^x`, `_x`, `^{…}`, `_{…}`.
    Script {
        sup: bool,
        braced: bool,
        buf: String,
    },
    /// `\hat{…}`: a combining accent applied to a group.
    Accent {
        command: String,
        combining: &'static str,
        buf: String,
    },
}

/// The TeX-mode state machine.
#[derive(Clone, Debug)]
pub struct TexMode {
    table: &'static SymbolTable,
    config: TexConfig,
    state: State,
}

impl Default for TexMode {
    fn default() -> TexMode {
        TexMode::new(TexConfig::default())
    }
}

impl TexMode {
    pub fn new(config: TexConfig) -> TexMode {
        TexMode::with_table(SymbolTable::builtin(), config)
    }

    pub fn with_table(table: &'static SymbolTable, config: TexConfig) -> TexMode {
        TexMode {
            table,
            config,
            state: State::Idle,
        }
    }

    pub fn config(&self) -> &TexConfig {
        &self.config
    }

    /// Takes new settings; any composition in progress ends.
    pub fn set_config(&mut self, config: TexConfig) {
        self.config = config;
        self.state = State::Idle;
    }

    /// Whether a composition is in progress (a preedit is showing).
    pub fn is_composing(&self) -> bool {
        self.state != State::Idle
    }

    /// The text being composed, as it should appear in the preedit.
    pub fn preedit(&self) -> String {
        match &self.state {
            State::Idle => String::new(),
            State::Command { buf, .. } => buf.clone(),
            State::Script { sup, braced, buf } => {
                let mut s = String::from(if *sup { "^" } else { "_" });
                if *braced {
                    s.push('{');
                }
                s.push_str(buf);
                s
            }
            State::Accent { command, buf, .. } => format!("{command}{{{buf}"),
        }
    }

    /// The current candidates, best first.
    pub fn candidates(&self) -> Vec<Candidate> {
        match &self.state {
            State::Idle => Vec::new(),
            State::Command { candidates, .. } => candidates.clone(),
            State::Script { sup, buf, .. } => self
                .convert_script(*sup, buf)
                .filter(|_| !buf.is_empty())
                .map(|text| {
                    vec![Candidate {
                        text,
                        command: self.preedit(),
                    }]
                })
                .unwrap_or_default(),
            State::Accent { combining, buf, .. } => accent(buf, combining)
                .map(|text| {
                    vec![Candidate {
                        text,
                        command: self.preedit(),
                    }]
                })
                .unwrap_or_default(),
        }
    }

    /// The highlighted candidate, if the user moved the cursor.
    pub fn cursor(&self) -> Option<usize> {
        match &self.state {
            State::Command { cursor, .. } => *cursor,
            _ => None,
        }
    }

    /// Index of the first candidate on the page being shown: the page
    /// holding the highlighted candidate, or the first page.
    pub fn page_start(&self) -> usize {
        let page = self.config.page_size.max(1);
        self.cursor().map_or(0, |i| i / page * page)
    }

    /// Commits candidate `index` of the page being shown (candidate lists
    /// report clicks relative to the visible page).
    pub fn select_on_page(&mut self, index: usize) -> Option<String> {
        if index >= self.config.page_size.max(1) {
            return None;
        }
        self.select(self.page_start() + index)
    }

    /// Ends any composition, returning its text unconverted (for example on
    /// focus-out, so nothing typed is lost).
    pub fn flush(&mut self) -> String {
        let text = self.preedit();
        self.state = State::Idle;
        text
    }

    /// Ends any composition and discards it.
    pub fn reset(&mut self) {
        self.state = State::Idle;
    }

    /// Commits candidate `index` (for example when it is clicked).
    pub fn select(&mut self, index: usize) -> Option<String> {
        let text = self.candidates().get(index)?.text.clone();
        self.state = State::Idle;
        Some(text)
    }

    /// Feeds one key press.
    pub fn process_key(&mut self, key: Key, mods: Modifiers) -> KeyResult {
        let state = std::mem::replace(&mut self.state, State::Idle);
        let (state, result) = match state {
            State::Idle => self.idle(key, mods),
            State::Command {
                buf,
                candidates,
                cursor,
            } => self.command(buf, candidates, cursor, key, mods),
            State::Script { sup, braced, buf } => self.script(sup, braced, buf, key, mods),
            State::Accent {
                command,
                combining,
                buf,
            } => self.accent(command, combining, buf, key, mods),
        };
        self.state = state;
        result
    }

    fn idle(&self, key: Key, mods: Modifiers) -> (State, KeyResult) {
        if mods.command_key() {
            return (State::Idle, KeyResult::passed(""));
        }
        match key {
            Key::Char('\\') => (self.start_command("\\".into()), KeyResult::handled("")),
            Key::Char(c @ ('^' | '_')) if self.config.scripts => (
                State::Script {
                    sup: c == '^',
                    braced: false,
                    buf: String::new(),
                },
                KeyResult::handled(""),
            ),
            _ => (State::Idle, KeyResult::passed("")),
        }
    }

    fn start_command(&self, buf: String) -> State {
        let candidates = self.command_candidates(&buf);
        State::Command {
            buf,
            candidates,
            cursor: None,
        }
    }

    /// Candidates for a partial command: an exact match first, then shorter
    /// commands before longer ones.
    fn command_candidates(&self, buf: &str) -> Vec<Candidate> {
        let mut matches: Vec<&Symbol> = self.table.with_prefix(buf).iter().collect();
        matches.sort_by(|a, b| {
            (a.command != buf, a.command.len(), a.command).cmp(&(
                b.command != buf,
                b.command.len(),
                b.command,
            ))
        });
        matches
            .into_iter()
            .take(self.config.max_candidates)
            .map(|s| Candidate {
                text: s.unicode.to_owned(),
                command: s.command.to_owned(),
            })
            .collect()
    }

    /// What a terminated command commits: the highlighted candidate, else an
    /// exact match, else the literal text. (Completing a prefix is Tab's job.)
    fn resolve(buf: &str, candidates: &[Candidate], cursor: Option<usize>) -> String {
        if let Some(c) = cursor.and_then(|i| candidates.get(i)) {
            return c.text.clone();
        }
        if let Some(c) = candidates.iter().find(|c| c.command == buf) {
            return c.text.clone();
        }
        buf.to_owned()
    }

    fn command(
        &self,
        mut buf: String,
        candidates: Vec<Candidate>,
        cursor: Option<usize>,
        key: Key,
        mods: Modifiers,
    ) -> (State, KeyResult) {
        let keep = |buf, candidates, cursor| State::Command {
            buf,
            candidates,
            cursor,
        };
        if mods.command_key() {
            return (State::Idle, KeyResult::passed(buf));
        }
        let page = self.config.page_size.max(1);
        match key {
            Key::Char(' ') if mods.shift => (State::Idle, KeyResult::handled(buf)),
            Key::Char(c) => {
                // A command name is a run of letters, as in TeX: letters
                // always extend it. Other characters extend it only where
                // the table has such a command (`\^2`, `\_+`).
                let mut extended = buf.clone();
                extended.push(c);
                if c.is_ascii_alphabetic() || self.table.has_prefix(&extended) {
                    return (self.start_command(extended), KeyResult::handled(""));
                }
                if let Some(d) = c.to_digit(10).filter(|d| *d >= 1)
                    && !candidates.is_empty()
                {
                    let first = cursor.map_or(0, |i| i / page * page);
                    let index = first + d as usize - 1;
                    return match candidates.get(index) {
                        Some(cand) if (d as usize) <= page => {
                            (State::Idle, KeyResult::handled(cand.text.clone()))
                        }
                        _ => (keep(buf, candidates, cursor), KeyResult::handled("")),
                    };
                }
                if c == '{'
                    && let Some(combining) = self.table.get(&buf).filter(|u| is_combining(u))
                {
                    return (
                        State::Accent {
                            command: buf,
                            combining,
                            buf: String::new(),
                        },
                        KeyResult::handled(""),
                    );
                }
                // Any other character ends the command and is typed as usual.
                let out = Self::resolve(&buf, &candidates, cursor);
                match c {
                    '\\' => (self.start_command("\\".into()), KeyResult::handled(out)),
                    '^' | '_' if self.config.scripts => (
                        State::Script {
                            sup: c == '^',
                            braced: false,
                            buf: String::new(),
                        },
                        KeyResult::handled(out),
                    ),
                    _ => (State::Idle, KeyResult::handled(out + &c.to_string())),
                }
            }
            Key::Backspace => {
                buf.pop();
                if buf.is_empty() {
                    (State::Idle, KeyResult::handled(""))
                } else {
                    (self.start_command(buf), KeyResult::handled(""))
                }
            }
            Key::Escape => (State::Idle, KeyResult::handled(buf)),
            Key::Enter => (
                State::Idle,
                KeyResult::handled(Self::resolve(&buf, &candidates, cursor)),
            ),
            Key::Tab => {
                let out = match cursor
                    .and_then(|i| candidates.get(i))
                    .or(candidates.first())
                {
                    Some(c) => c.text.clone(),
                    None => buf,
                };
                (State::Idle, KeyResult::handled(out))
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let last = candidates.len().saturating_sub(1);
                let cursor = if candidates.is_empty() {
                    None
                } else {
                    let i = cursor.unwrap_or(0);
                    Some(match key {
                        Key::Up => i.saturating_sub(1),
                        Key::Down if cursor.is_none() => 0,
                        Key::Down => (i + 1).min(last),
                        Key::PageUp => i.saturating_sub(page),
                        _ => (i + page).min(last),
                    })
                };
                (keep(buf, candidates, cursor), KeyResult::handled(""))
            }
            Key::Other => (State::Idle, KeyResult::passed(buf)),
        }
    }

    /// Converts a script group, if every character has a script form.
    fn convert_script(&self, sup: bool, group: &str) -> Option<String> {
        let prefix = if sup { "\\^" } else { "\\_" };
        group
            .chars()
            .map(|c| self.table.get(&format!("{prefix}{c}")))
            .collect()
    }

    fn script(
        &self,
        sup: bool,
        braced: bool,
        mut buf: String,
        key: Key,
        mods: Modifiers,
    ) -> (State, KeyResult) {
        let marker = if sup { "^" } else { "_" };
        let literal = |buf: &str, close: bool| {
            if braced {
                format!("{marker}{{{buf}{}", if close { "}" } else { "" })
            } else {
                format!("{marker}{buf}")
            }
        };
        if mods.command_key() {
            return (State::Idle, KeyResult::passed(literal(&buf, false)));
        }
        match key {
            Key::Char('{') if !braced && buf.is_empty() => (
                State::Script {
                    sup,
                    braced: true,
                    buf,
                },
                KeyResult::handled(""),
            ),
            Key::Char('}') if braced => {
                let out = self
                    .convert_script(sup, &buf)
                    .filter(|_| !buf.is_empty())
                    .unwrap_or_else(|| literal(&buf, true));
                (State::Idle, KeyResult::handled(out))
            }
            Key::Char('\\') if !braced => {
                (self.start_command("\\".into()), KeyResult::handled(marker))
            }
            Key::Char(c) if braced => {
                buf.push(c);
                (State::Script { sup, braced, buf }, KeyResult::handled(""))
            }
            Key::Char(c) => {
                let out = self
                    .convert_script(sup, &c.to_string())
                    .unwrap_or_else(|| format!("{marker}{c}"));
                (State::Idle, KeyResult::handled(out))
            }
            Key::Backspace => {
                if !buf.is_empty() {
                    buf.pop();
                    (State::Script { sup, braced, buf }, KeyResult::handled(""))
                } else if braced {
                    (
                        State::Script {
                            sup,
                            braced: false,
                            buf,
                        },
                        KeyResult::handled(""),
                    )
                } else {
                    (State::Idle, KeyResult::handled(""))
                }
            }
            Key::Escape | Key::Enter => (State::Idle, KeyResult::handled(literal(&buf, false))),
            _ => (State::Idle, KeyResult::passed(literal(&buf, false))),
        }
    }

    fn accent(
        &self,
        command: String,
        combining: &'static str,
        mut buf: String,
        key: Key,
        mods: Modifiers,
    ) -> (State, KeyResult) {
        let literal =
            |buf: &str, close: bool| format!("{command}{{{buf}{}", if close { "}" } else { "" });
        if mods.command_key() {
            return (State::Idle, KeyResult::passed(literal(&buf, false)));
        }
        match key {
            Key::Char('}') => {
                let out = accent(&buf, combining).unwrap_or_else(|| literal(&buf, true));
                (State::Idle, KeyResult::handled(out))
            }
            Key::Char(c) => {
                buf.push(c);
                (
                    State::Accent {
                        command,
                        combining,
                        buf,
                    },
                    KeyResult::handled(""),
                )
            }
            Key::Backspace if buf.is_empty() => {
                (self.start_command(command), KeyResult::handled(""))
            }
            Key::Backspace => {
                buf.pop();
                (
                    State::Accent {
                        command,
                        combining,
                        buf,
                    },
                    KeyResult::handled(""),
                )
            }
            Key::Escape | Key::Enter => (State::Idle, KeyResult::handled(literal(&buf, false))),
            _ => (State::Idle, KeyResult::passed(literal(&buf, false))),
        }
    }
}

/// A single base character with a combining accent; `None` for anything
/// else (Unicode has no wide accents over several characters).
pub(crate) fn accent(group: &str, combining: &str) -> Option<String> {
    let mut chars = group.chars();
    match (chars.next(), chars.next()) {
        (Some(base), None) if !base.is_whitespace() => Some(format!("{base}{combining}")),
        _ => None,
    }
}

/// Whether `s` is exactly one combining mark.
pub(crate) fn is_combining(s: &str) -> bool {
    let mut chars = s.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => matches!(c as u32,
            0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
