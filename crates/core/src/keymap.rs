use std::collections::{BTreeMap, HashMap, HashSet};

/// A single key press, independent of any terminal library.
/// The binary converts crossterm::event::KeyEvent → KeyPress.
#[derive(Hash, Eq, PartialEq, Clone, Debug)]
pub struct KeyPress {
    pub key: Key,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Abstract key code — no dependency on crossterm.
#[derive(Hash, Eq, PartialEq, Clone, Debug)]
pub enum Key {
    Char(char),
    Escape,
    Enter,
    Backspace,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    F(u8),
}

impl KeyPress {
    pub fn char(ch: char) -> Self {
        KeyPress {
            key: Key::Char(ch),
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    pub fn ctrl(ch: char) -> Self {
        KeyPress {
            key: Key::Char(ch),
            ctrl: true,
            alt: false,
            shift: false,
        }
    }

    pub fn special(key: Key) -> Self {
        KeyPress {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    /// The one form a key takes in a keymap, applied to parsed bindings and
    /// to frontend input so the two compare equal: a character carries its
    /// Shift in itself, and Shift+Tab is `BackTab` with no Shift flag.
    pub fn canonical(mut self) -> Self {
        if self.key == Key::Tab && self.shift {
            self.key = Key::BackTab;
        }
        if matches!(self.key, Key::Char(_) | Key::BackTab) {
            self.shift = false;
        }
        self
    }
}

/// Result of looking up a key sequence in a keymap.
#[derive(Debug, PartialEq)]
pub enum LookupResult<'a> {
    /// Full match — execute this command.
    Exact(&'a str),
    /// The sequence is a prefix of one or more bindings — wait for more keys.
    Prefix,
    /// No match and not a prefix of anything.
    None,
}

/// Entry for the which-key popup: the next key to press and what it does.
#[derive(Debug, Clone)]
pub struct WhichKeyEntry {
    pub key: KeyPress,
    pub label: String,
    pub is_group: bool,
    /// Optional command doc string (from CommandRegistry), shown dimmed in popup.
    pub doc: Option<String>,
}

/// A named keymap mapping key sequences to command names.
///
/// Emacs lesson: keymap.c uses alists for O(n) lookup on every keystroke.
/// We use HashMap for O(1) lookup. Prefixes are tracked in a HashSet for
/// efficient multi-key sequence handling (dd, gg, C-c C-v, etc.)
pub struct Keymap {
    pub name: String,
    /// If set, keys not found in this keymap fall back to the parent.
    pub parent: Option<String>,
    bindings: HashMap<Vec<KeyPress>, String>,
    /// All proper prefixes of bound key sequences, for multi-key detection.
    prefixes: HashSet<Vec<KeyPress>>,
    /// Human-readable group labels for key prefixes (e.g. [SPC, b] → "+buffer").
    group_names: HashMap<Vec<KeyPress>, String>,
}

impl Keymap {
    pub fn new(name: impl Into<String>) -> Self {
        Keymap {
            name: name.into(),
            parent: None,
            bindings: HashMap::new(),
            prefixes: HashSet::new(),
            group_names: HashMap::new(),
        }
    }

    /// Create a keymap with a named parent for fallback lookup.
    pub fn with_parent(name: impl Into<String>, parent: impl Into<String>) -> Self {
        Keymap {
            name: name.into(),
            parent: Some(parent.into()),
            bindings: HashMap::new(),
            prefixes: HashSet::new(),
            group_names: HashMap::new(),
        }
    }

    /// Bind a key sequence to a command name.
    /// Returns the previous command if this overwrites an existing binding.
    pub fn bind(&mut self, seq: Vec<KeyPress>, command: impl Into<String>) -> Option<String> {
        // Register all proper prefixes
        for i in 1..seq.len() {
            self.prefixes.insert(seq[..i].to_vec());
        }
        self.bindings.insert(seq, command.into())
    }

    /// Look up a key sequence.
    ///
    /// If the sequence is both an exact match AND a prefix of longer bindings,
    /// Prefix wins — the dispatch layer must wait for more keys or a timeout.
    /// This is critical for vi-style operators: "d" must wait for "dd"/"dw"/etc.
    pub fn lookup(&self, seq: &[KeyPress]) -> LookupResult<'_> {
        let is_prefix = self.prefixes.contains(seq);
        if is_prefix {
            return LookupResult::Prefix;
        }
        if let Some(cmd) = self.bindings.get(seq) {
            return LookupResult::Exact(cmd);
        }
        LookupResult::None
    }

    /// Look up a key sequence, ignoring prefix status.
    /// Returns `Some(cmd)` if there's an exact binding, even if the
    /// sequence is also a prefix of longer bindings.
    pub fn exact_match(&self, seq: &[KeyPress]) -> Option<&str> {
        self.bindings.get(seq).map(|s| s.as_str())
    }

    /// Remove a binding.
    pub fn unbind(&mut self, seq: &[KeyPress]) {
        self.bindings.remove(seq);
        // Note: we don't clean up prefixes — they're harmless if stale
        // and rebuilding them would require scanning all remaining bindings.
    }

    /// Iterate over all bindings.
    pub fn bindings(&self) -> impl Iterator<Item = (&Vec<KeyPress>, &String)> {
        self.bindings.iter()
    }

    /// Set a human-readable label for a key prefix group.
    /// e.g. `set_group_name(&[Char(' '), Char('b')], "+buffer")`
    pub fn set_group_name(&mut self, prefix: Vec<KeyPress>, label: impl Into<String>) {
        self.group_names.insert(prefix, label.into());
    }

    /// Given a prefix sequence, return the immediate next-level keys with labels.
    /// Groups (prefixes leading to more keys) show the group name.
    /// Leaf commands show the command name.
    pub fn which_key_entries(
        &self,
        prefix: &[KeyPress],
        commands: &crate::commands::CommandRegistry,
    ) -> Vec<WhichKeyEntry> {
        // Use BTreeMap with a string key for deterministic ordering
        let mut seen: BTreeMap<String, WhichKeyEntry> = BTreeMap::new();
        let next_idx = prefix.len();

        for (seq, cmd_name) in &self.bindings {
            if seq.len() <= next_idx {
                continue;
            }
            if &seq[..next_idx] != prefix {
                continue;
            }
            let next_key = &seq[next_idx];
            let sort_key = format!("{:?}", next_key);

            if seen.contains_key(&sort_key) {
                continue;
            }

            let is_leaf = seq.len() == next_idx + 1;

            if is_leaf {
                let cmd_info = commands.get(cmd_name);
                let label = cmd_info
                    .map(|c| c.which_key_label().to_string())
                    .unwrap_or_else(|| cmd_name.clone());
                let doc = cmd_info.map(|c| c.doc.clone());
                seen.insert(
                    sort_key,
                    WhichKeyEntry {
                        key: next_key.clone(),
                        label,
                        is_group: false,
                        doc,
                    },
                );
            } else {
                // It's a group — look up group label or generate one
                let mut group_prefix = prefix.to_vec();
                group_prefix.push(next_key.clone());
                let label = self
                    .group_names
                    .get(&group_prefix)
                    .cloned()
                    .unwrap_or_else(|| "+...".to_string());
                seen.insert(
                    sort_key,
                    WhichKeyEntry {
                        key: next_key.clone(),
                        label,
                        is_group: true,
                        doc: None,
                    },
                );
            }
        }

        seen.into_values().collect()
    }
}

/// Parse a human-readable key string into a key sequence.
///
/// Formats:
/// - "j" → single char key
/// - "dd" → two char keys (multi-key sequence)
/// - "C-r" → ctrl+r
/// - "M-x" → alt+x
/// - "M-Left", "C-Enter", "S-Tab", "C-M-x", "C-S-Left" → modified keys
/// - "<M-Left>" → the same keys in bracket form
/// - "escape" → escape key
/// - "enter", "backspace", "tab", "up", "down", "left", "right" → special keys
///
/// `C-` and `M-` apply to the following key name if a whole one follows,
/// otherwise to one character ("M-Lefty" is alt+L, then "efty"). `S-` is a
/// modifier only before a key name; before a character it is literal text,
/// since the character itself carries the Shift ("A", not "S-a").
pub fn parse_key_seq(s: &str) -> Vec<KeyPress> {
    let mut result = Vec::new();
    let mut chars = s.chars().peekable();

    while chars.peek().is_some() {
        // Handle <Token> bracketed syntax (e.g. <F1>, <Esc>, <C-x>)
        if chars.peek() == Some(&'<') {
            // Peek ahead for a closing '>' to distinguish bracket tokens from bare '<'.
            let rest: String = chars.clone().collect();
            if let Some(close_pos) = rest[1..].find('>') {
                let token = &rest[1..1 + close_pos];
                if let Some(kp) = parse_macro_token(token) {
                    // Consume '<', token chars, and '>'.
                    for _ in 0..close_pos + 2 {
                        chars.next();
                    }
                    result.push(kp);
                    continue;
                }
            }
            // No closing '>' or unrecognized token — treat '<' as a literal char.
            chars.next();
            result.push(KeyPress::char('<'));
            continue;
        }

        // Modifier prefixes (C-, M-, S-)
        let remaining: String = chars.clone().collect();
        if let Some((kp, len)) = parse_modified(&remaining, false) {
            for _ in 0..remaining[..len].chars().count() {
                chars.next();
            }
            result.push(kp);
            continue;
        }

        // Check for named keys
        let lower = remaining.to_lowercase();
        if let Some((key, len)) = match_named_key(&lower) {
            result.push(KeyPress::special(key));
            for _ in 0..len {
                chars.next();
            }
            continue;
        }

        // Single character
        if let Some(ch) = chars.next() {
            result.push(KeyPress::char(ch));
        }
    }

    result
}

/// Parse a space-separated key sequence. Each whitespace-delimited token is
/// parsed independently by `parse_key_seq`, then concatenated.
///
/// "SPC b k" → [Char(' '), Char('b'), Char('k')]
/// "C-w v"   → [Ctrl-w, Char('v')]  (2 keys, not 3 — the space is a delimiter)
/// "dd"      → [Char('d'), Char('d')] (single token, no spaces)
pub fn parse_key_seq_spaced(s: &str) -> Vec<KeyPress> {
    s.split_whitespace().flat_map(parse_key_seq).collect()
}

/// Serialize one `KeyPress` to the macro string format.
/// Plain printable chars (except `<` and space) map to themselves.
/// Everything else uses `<Token>` notation.
pub fn serialize_keypress(kp: &KeyPress) -> String {
    let modified = kp.ctrl || kp.alt;
    let name = match kp.key {
        Key::Char(' ') => "Space".to_string(),
        Key::Char('<') if !modified => "lt".to_string(),
        Key::Char(ch) if !modified => return ch.to_string(),
        Key::Char(ch) => ch.to_string(),
        Key::Escape => "Esc".to_string(),
        Key::Enter => "CR".to_string(),
        Key::Backspace => "BS".to_string(),
        Key::Tab | Key::BackTab => "Tab".to_string(),
        Key::Up => "Up".to_string(),
        Key::Down => "Down".to_string(),
        Key::Left => "Left".to_string(),
        Key::Right => "Right".to_string(),
        Key::Home => "Home".to_string(),
        Key::End => "End".to_string(),
        Key::PageUp => "PageUp".to_string(),
        Key::PageDown => "PageDown".to_string(),
        Key::Delete => "Del".to_string(),
        Key::F(n) => format!("F{n}"),
    };
    let shift = match kp.key {
        Key::Char(_) => false,
        Key::BackTab => true,
        _ => kp.shift,
    };
    let c = if kp.ctrl { "C-" } else { "" };
    let m = if kp.alt { "M-" } else { "" };
    let s = if shift { "S-" } else { "" };
    format!("<{c}{m}{s}{name}>")
}

/// Serialize a key sequence (macro body) to a compact string.
pub fn serialize_macro(keys: &[KeyPress]) -> String {
    keys.iter().map(serialize_keypress).collect()
}

/// Format a key sequence as a human-readable string with spaces between keys.
/// E.g. `[SPC, m, l]` → `"SPC m l"`.
pub fn format_key_seq(keys: &[KeyPress]) -> String {
    keys.iter()
        .map(|kp| {
            let s = serialize_keypress(kp);
            if s == "<Space>" {
                "SPC".to_string()
            } else if s.starts_with('<') && s.ends_with('>') {
                s[1..s.len() - 1].to_string()
            } else {
                s
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Snapshot all keymap bindings as `(keymap_name, key_sequence) → command` pairs.
/// Used for detecting keybinding conflicts before/after module loading.
pub fn snapshot_all_keymaps(
    keymaps: &HashMap<String, Keymap>,
) -> HashMap<(String, Vec<KeyPress>), String> {
    let mut snap = HashMap::new();
    for (name, km) in keymaps {
        for (seq, cmd) in km.bindings() {
            snap.insert((name.clone(), seq.clone()), cmd.clone());
        }
    }
    snap
}

/// Deserialize a macro string back to a `Vec<KeyPress>`.
///
/// Format: bare printable chars plus `<Token>` bracketed specials.
/// Unknown tokens are silently skipped.
pub fn deserialize_macro(s: &str) -> Vec<KeyPress> {
    let mut result = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch == '<' {
            chars.next(); // consume '<'
            let token: String = chars.by_ref().take_while(|&c| c != '>').collect();
            if let Some(kp) = parse_macro_token(&token) {
                result.push(kp);
            }
        } else {
            chars.next();
            result.push(KeyPress::char(ch));
        }
    }
    result
}

/// Parse a modified key at the start of `s`: one or more of `C-`, `M-`, `S-`
/// followed by a key. Returns the key and the number of bytes consumed, or
/// `None` if `s` does not start with a modified key.
///
/// With `bracket`, `s` is the inside of a `<...>` token: prefixes are
/// case-insensitive and the key must be the whole of the rest.
fn parse_modified(s: &str, bracket: bool) -> Option<(KeyPress, usize)> {
    parse_modified_with(s, bracket, true).or_else(|| parse_modified_with(s, bracket, false))
}

fn parse_modified_with(s: &str, bracket: bool, allow_shift: bool) -> Option<(KeyPress, usize)> {
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    let mut rest = s;
    // A prefix counts only if something follows it ("C-M-" is ctrl+M, "-").
    while rest.len() > 2 && rest.as_bytes()[1] == b'-' {
        let mut letter = rest.as_bytes()[0] as char;
        if bracket {
            letter = letter.to_ascii_uppercase();
        }
        match letter {
            'C' => ctrl = true,
            'M' => alt = true,
            'S' if allow_shift => shift = true,
            _ => break,
        }
        rest = &rest[2..];
    }
    if !(ctrl || alt || shift) {
        return None;
    }

    let lower = rest.to_ascii_lowercase();
    let named = if bracket {
        named_token(&lower).map(|key| (key, rest.len()))
    } else {
        match_named_key(&lower).or_else(|| {
            [("space", Key::Char(' ')), ("return", Key::Enter)]
                .into_iter()
                .find(|(name, _)| lower == *name)
                .map(|(name, key)| (key, name.len()))
        })
    };
    let (key, len) = match named {
        Some(found) => found,
        None => {
            let ch = rest.chars().next()?;
            if bracket && ch.len_utf8() != rest.len() {
                return None;
            }
            // `<C-X>` means C-x: neither frontend produces ctrl+uppercase.
            let ch = if bracket && ctrl {
                ch.to_ascii_lowercase()
            } else {
                ch
            };
            (Key::Char(ch), rest.chars().next()?.len_utf8())
        }
    };
    // Shift on a character is part of the character, not a modifier.
    if shift && matches!(key, Key::Char(_)) {
        return None;
    }
    let kp = KeyPress {
        key,
        ctrl,
        alt,
        shift,
    };
    Some((kp.canonical(), s.len() - rest.len() + len))
}

/// The key named by a whole bracket token, without modifiers.
fn named_token(lower: &str) -> Option<Key> {
    Some(match lower {
        "esc" | "escape" => Key::Escape,
        "cr" | "enter" | "return" => Key::Enter,
        "bs" | "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "backtab" => Key::BackTab,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "del" | "delete" => Key::Delete,
        "space" | "spc" => Key::Char(' '),
        "lt" => Key::Char('<'),
        // F-keys: "f1", "f12"
        _ => Key::F(lower.strip_prefix('f')?.parse().ok()?),
    })
}

fn parse_macro_token(token: &str) -> Option<KeyPress> {
    if let Some((kp, _)) = parse_modified(token, true) {
        return Some(kp);
    }
    named_token(&token.to_ascii_lowercase()).map(KeyPress::special)
}

fn match_named_key(s: &str) -> Option<(Key, usize)> {
    // Only match named keys at the start of the string
    // SPC must come before longer names to avoid being shadowed
    if s.starts_with("spc") && (s.len() == 3 || !s.as_bytes()[3].is_ascii_alphabetic()) {
        return Some((Key::Char(' '), 3));
    }

    let named = [
        ("escape", Key::Escape),
        ("enter", Key::Enter),
        ("backspace", Key::Backspace),
        ("tab", Key::Tab),
        ("backtab", Key::BackTab),
        ("up", Key::Up),
        ("down", Key::Down),
        ("left", Key::Left),
        ("right", Key::Right),
        ("home", Key::Home),
        ("end", Key::End),
        ("pageup", Key::PageUp),
        ("pagedown", Key::PageDown),
        ("delete", Key::Delete),
    ];

    for (name, key) in &named {
        if s.starts_with(name) {
            // Make sure it's a complete word (not a prefix of something else)
            // For multi-char sequences like "dd", "escape" shouldn't match "e"
            if s.len() == name.len() || !s.as_bytes()[name.len()].is_ascii_alphabetic() {
                return Some((key.clone(), name.len()));
            }
        }
    }

    // F-keys
    if let Some(rest) = s.strip_prefix('f') {
        if let Some(end) = rest.find(|c: char| !c.is_ascii_digit()) {
            if let Ok(n) = rest[..end].parse::<u8>() {
                return Some((Key::F(n), 1 + end));
            }
        } else if let Ok(n) = rest.parse::<u8>() {
            return Some((Key::F(n), s.len()));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- KeyPress construction ---

    #[test]
    fn keypress_char() {
        let k = KeyPress::char('j');
        assert_eq!(k.key, Key::Char('j'));
        assert!(!k.ctrl);
        assert!(!k.alt);
    }

    #[test]
    fn keypress_ctrl() {
        let k = KeyPress::ctrl('r');
        assert_eq!(k.key, Key::Char('r'));
        assert!(k.ctrl);
    }

    // --- Key sequence parsing ---

    #[test]
    fn parse_single_char() {
        let seq = parse_key_seq("j");
        assert_eq!(seq.len(), 1);
        assert_eq!(seq[0], KeyPress::char('j'));
    }

    #[test]
    fn parse_multi_char() {
        let seq = parse_key_seq("dd");
        assert_eq!(seq.len(), 2);
        assert_eq!(seq[0], KeyPress::char('d'));
        assert_eq!(seq[1], KeyPress::char('d'));
    }

    #[test]
    fn parse_ctrl_modifier() {
        let seq = parse_key_seq("C-r");
        assert_eq!(seq.len(), 1);
        assert_eq!(seq[0], KeyPress::ctrl('r'));
    }

    #[test]
    fn parse_alt_modifier() {
        let seq = parse_key_seq("M-x");
        assert_eq!(seq.len(), 1);
        assert!(seq[0].alt);
        assert_eq!(seq[0].key, Key::Char('x'));
    }

    #[test]
    fn parse_escape() {
        let seq = parse_key_seq("escape");
        assert_eq!(seq.len(), 1);
        assert_eq!(seq[0].key, Key::Escape);
    }

    #[test]
    fn parse_enter() {
        let seq = parse_key_seq("enter");
        assert_eq!(seq.len(), 1);
        assert_eq!(seq[0].key, Key::Enter);
    }

    #[test]
    fn parse_gg() {
        let seq = parse_key_seq("gg");
        assert_eq!(seq.len(), 2);
        assert_eq!(seq[0], KeyPress::char('g'));
        assert_eq!(seq[1], KeyPress::char('g'));
    }

    // --- Keymap binding and lookup ---

    #[test]
    fn bind_and_lookup_single_key() {
        let mut km = Keymap::new("normal");
        km.bind(vec![KeyPress::char('j')], "move-down");
        assert_eq!(
            km.lookup(&[KeyPress::char('j')]),
            LookupResult::Exact("move-down")
        );
    }

    #[test]
    fn lookup_missing_key_returns_none() {
        let km = Keymap::new("normal");
        assert_eq!(km.lookup(&[KeyPress::char('z')]), LookupResult::None);
    }

    #[test]
    fn multi_key_sequence_with_prefix() {
        let mut km = Keymap::new("normal");
        km.bind(
            vec![KeyPress::char('d'), KeyPress::char('d')],
            "delete-line",
        );
        // Single 'd' is a prefix
        assert_eq!(km.lookup(&[KeyPress::char('d')]), LookupResult::Prefix);
        // 'dd' is an exact match
        assert_eq!(
            km.lookup(&[KeyPress::char('d'), KeyPress::char('d')]),
            LookupResult::Exact("delete-line")
        );
    }

    #[test]
    fn prefix_wins_over_exact_when_longer_bindings_exist() {
        let mut km = Keymap::new("normal");
        km.bind(vec![KeyPress::char('d')], "delete-char");
        km.bind(
            vec![KeyPress::char('d'), KeyPress::char('d')],
            "delete-line",
        );
        // When both 'd' (exact) and 'dd' (longer) are bound,
        // Prefix wins — dispatch must wait for more keys.
        // This is critical for vi-style operators.
        assert_eq!(km.lookup(&[KeyPress::char('d')]), LookupResult::Prefix);
        assert_eq!(
            km.lookup(&[KeyPress::char('d'), KeyPress::char('d')]),
            LookupResult::Exact("delete-line")
        );
    }

    #[test]
    fn ctrl_key_binding() {
        let mut km = Keymap::new("normal");
        km.bind(vec![KeyPress::ctrl('r')], "redo");
        assert_eq!(
            km.lookup(&[KeyPress::ctrl('r')]),
            LookupResult::Exact("redo")
        );
        // Plain 'r' should not match
        assert_eq!(km.lookup(&[KeyPress::char('r')]), LookupResult::None);
    }

    #[test]
    fn unbind_removes_binding() {
        let mut km = Keymap::new("normal");
        km.bind(vec![KeyPress::char('j')], "move-down");
        km.unbind(&[KeyPress::char('j')]);
        assert_eq!(km.lookup(&[KeyPress::char('j')]), LookupResult::None);
    }

    #[test]
    fn parse_and_bind_integration() {
        let mut km = Keymap::new("normal");
        km.bind(parse_key_seq("C-r"), "redo");
        km.bind(parse_key_seq("gg"), "move-to-first-line");
        km.bind(parse_key_seq("G"), "move-to-last-line");

        assert_eq!(
            km.lookup(&parse_key_seq("C-r")),
            LookupResult::Exact("redo")
        );
        assert_eq!(
            km.lookup(&parse_key_seq("gg")),
            LookupResult::Exact("move-to-first-line")
        );
        assert_eq!(km.lookup(&parse_key_seq("g")), LookupResult::Prefix);
        assert_eq!(
            km.lookup(&parse_key_seq("G")),
            LookupResult::Exact("move-to-last-line")
        );
    }

    // --- parse_key_seq_spaced ---

    #[test]
    fn parse_key_seq_spaced_ctrl_w_v() {
        let seq = parse_key_seq_spaced("C-w v");
        assert_eq!(seq.len(), 2);
        assert_eq!(seq[0], KeyPress::ctrl('w'));
        assert_eq!(seq[1], KeyPress::char('v'));
    }

    #[test]
    fn parse_key_seq_spaced_leader() {
        let seq = parse_key_seq_spaced("SPC b k");
        assert_eq!(seq.len(), 3);
        assert_eq!(seq[0], KeyPress::char(' '));
        assert_eq!(seq[1], KeyPress::char('b'));
        assert_eq!(seq[2], KeyPress::char('k'));
    }

    #[test]
    fn parse_spc_named_key() {
        let seq = parse_key_seq("SPC");
        assert_eq!(seq.len(), 1);
        assert_eq!(seq[0].key, Key::Char(' '));
    }

    #[test]
    fn parse_key_seq_spaced_single_token() {
        let seq = parse_key_seq_spaced("dd");
        assert_eq!(seq.len(), 2);
        assert_eq!(seq[0], KeyPress::char('d'));
        assert_eq!(seq[1], KeyPress::char('d'));
    }

    // --- which_key_entries ---

    #[test]
    fn which_key_entries_empty_prefix() {
        use crate::commands::CommandRegistry;

        let mut km = Keymap::new("normal");
        km.bind(parse_key_seq_spaced("SPC b s"), "save");
        km.bind(parse_key_seq_spaced("SPC w v"), "split-vertical");
        km.set_group_name(parse_key_seq_spaced("SPC b"), "+buffer");
        km.set_group_name(parse_key_seq_spaced("SPC w"), "+window");

        let reg = CommandRegistry::with_builtins();
        let entries = km.which_key_entries(&parse_key_seq("SPC"), &reg);

        // Should have 'b' and 'w' groups
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.is_group));
        let labels: Vec<&str> = entries.iter().map(|e| e.label.as_str()).collect();
        assert!(labels.contains(&"+buffer"));
        assert!(labels.contains(&"+window"));
    }

    #[test]
    fn which_key_entries_buffer_prefix() {
        use crate::commands::CommandRegistry;

        let mut km = Keymap::new("normal");
        km.bind(parse_key_seq_spaced("SPC b s"), "save");
        km.bind(parse_key_seq_spaced("SPC b d"), "kill-buffer");

        let mut reg = CommandRegistry::with_builtins();
        reg.register_builtin("kill-buffer", "Close current buffer");

        let prefix = parse_key_seq_spaced("SPC b");
        let entries = km.which_key_entries(&prefix, &reg);

        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| !e.is_group));
        // Should have doc strings as labels
        let labels: Vec<&str> = entries.iter().map(|e| e.label.as_str()).collect();
        assert!(labels.contains(&"Save current buffer"));
        assert!(labels.contains(&"Close current buffer"));
    }

    #[test]
    fn which_key_entries_have_doc() {
        use crate::commands::CommandRegistry;

        let mut km = Keymap::new("normal");
        km.bind(parse_key_seq_spaced("SPC b s"), "save");

        let reg = CommandRegistry::with_builtins();
        let prefix = parse_key_seq_spaced("SPC b");
        let entries = km.which_key_entries(&prefix, &reg);

        assert_eq!(entries.len(), 1);
        // The doc field should be populated from the command registry
        assert!(
            entries[0].doc.is_some(),
            "which-key entry should have doc field populated"
        );
        assert!(
            entries[0].doc.as_ref().unwrap().contains("Save"),
            "doc should contain command description"
        );
    }

    #[test]
    fn which_key_group_has_no_doc() {
        use crate::commands::CommandRegistry;

        let mut km = Keymap::new("normal");
        km.bind(parse_key_seq_spaced("SPC b s"), "save");
        km.set_group_name(parse_key_seq_spaced("SPC b"), "+buffer");

        let reg = CommandRegistry::with_builtins();
        let entries = km.which_key_entries(&parse_key_seq("SPC"), &reg);

        assert_eq!(entries.len(), 1);
        assert!(entries[0].is_group);
        assert!(entries[0].doc.is_none(), "groups should not have doc");
    }

    #[test]
    fn which_key_uppercase_group_coexists_with_lowercase() {
        use crate::commands::CommandRegistry;

        let mut km = Keymap::new("normal");
        // Lowercase: SPC c → +code (LSP)
        km.bind(parse_key_seq_spaced("SPC c d"), "lsp-goto-definition");
        km.set_group_name(parse_key_seq_spaced("SPC c"), "+code");
        // Uppercase: SPC C → +collaboration
        km.bind(parse_key_seq_spaced("SPC C s"), "collab-start");
        km.bind(parse_key_seq_spaced("SPC C c"), "collab-connect");
        km.set_group_name(parse_key_seq_spaced("SPC C"), "+collaboration");

        let mut reg = CommandRegistry::with_builtins();
        reg.register_builtin("lsp-goto-definition", "Go to definition");
        reg.register_builtin("collab-start", "Start server");
        reg.register_builtin("collab-connect", "Connect");

        let entries = km.which_key_entries(&parse_key_seq("SPC"), &reg);

        let labels: Vec<(&str, bool)> = entries
            .iter()
            .map(|e| (e.label.as_str(), e.is_group))
            .collect();
        assert!(
            labels.contains(&("+code", true)),
            "Should have +code group, got: {:?}",
            labels
        );
        assert!(
            labels.contains(&("+collaboration", true)),
            "Should have +collaboration group, got: {:?}",
            labels
        );
        assert!(
            labels.len() >= 2,
            "Should have at least 2 groups, got: {:?}",
            labels
        );

        // Verify the keys are distinct
        let keys: Vec<&Key> = entries.iter().map(|e| &e.key.key).collect();
        assert!(keys.contains(&&Key::Char('c')), "Should have lowercase c");
        assert!(keys.contains(&&Key::Char('C')), "Should have uppercase C");
    }

    #[test]
    fn lookup_prefix_only_returns_prefix() {
        let mut km = Keymap::new("normal");
        km.bind(parse_key_seq("dd"), "delete-line");
        km.bind(parse_key_seq("gg"), "move-to-first-line");

        // 'd' is prefix, 'g' is prefix
        assert_eq!(km.lookup(&parse_key_seq("d")), LookupResult::Prefix);
        assert_eq!(km.lookup(&parse_key_seq("g")), LookupResult::Prefix);
        // 'x' is nothing
        assert_eq!(km.lookup(&parse_key_seq("x")), LookupResult::None);
    }

    // --- Macro serialization ---

    #[test]
    fn serialize_plain_char() {
        assert_eq!(serialize_keypress(&KeyPress::char('j')), "j");
        assert_eq!(serialize_keypress(&KeyPress::char('$')), "$");
        assert_eq!(serialize_keypress(&KeyPress::char('0')), "0");
    }

    #[test]
    fn serialize_space() {
        assert_eq!(serialize_keypress(&KeyPress::char(' ')), "<Space>");
    }

    #[test]
    fn serialize_lt() {
        assert_eq!(serialize_keypress(&KeyPress::char('<')), "<lt>");
    }

    #[test]
    fn serialize_special_keys() {
        assert_eq!(serialize_keypress(&KeyPress::special(Key::Escape)), "<Esc>");
        assert_eq!(serialize_keypress(&KeyPress::special(Key::Enter)), "<CR>");
        assert_eq!(
            serialize_keypress(&KeyPress::special(Key::Backspace)),
            "<BS>"
        );
        assert_eq!(serialize_keypress(&KeyPress::special(Key::Tab)), "<Tab>");
        assert_eq!(serialize_keypress(&KeyPress::special(Key::F(1))), "<F1>");
        assert_eq!(serialize_keypress(&KeyPress::special(Key::F(12))), "<F12>");
    }

    #[test]
    fn serialize_ctrl() {
        assert_eq!(serialize_keypress(&KeyPress::ctrl('r')), "<C-r>");
    }

    #[test]
    fn serialize_alt() {
        let kp = KeyPress {
            key: Key::Char('x'),
            ctrl: false,
            alt: true,
            shift: false,
        };
        assert_eq!(serialize_keypress(&kp), "<M-x>");
    }

    #[test]
    fn serialize_macro_sequence() {
        let keys = vec![
            KeyPress::char('d'),
            KeyPress::char('d'),
            KeyPress::char('j'),
            KeyPress::special(Key::Escape),
        ];
        assert_eq!(serialize_macro(&keys), "ddj<Esc>");
    }

    #[test]
    fn deserialize_plain_chars() {
        let keys = deserialize_macro("ddj");
        assert_eq!(
            keys,
            vec![
                KeyPress::char('d'),
                KeyPress::char('d'),
                KeyPress::char('j'),
            ]
        );
    }

    #[test]
    fn deserialize_special_tokens() {
        let keys = deserialize_macro("<Esc><CR><BS>");
        assert_eq!(keys[0].key, Key::Escape);
        assert_eq!(keys[1].key, Key::Enter);
        assert_eq!(keys[2].key, Key::Backspace);
    }

    #[test]
    fn deserialize_space_token() {
        let keys = deserialize_macro("<Space>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::Char(' '));
    }

    #[test]
    fn deserialize_ctrl_token() {
        let keys = deserialize_macro("<C-r>");
        assert_eq!(keys.len(), 1);
        assert!(keys[0].ctrl);
        assert_eq!(keys[0].key, Key::Char('r'));
    }

    #[test]
    fn serialize_deserialize_roundtrip() {
        let keys = vec![
            KeyPress::char('d'),
            KeyPress::char('d'),
            KeyPress::special(Key::Escape),
            KeyPress::ctrl('r'),
            KeyPress::char(' '),
            KeyPress::char('<'),
        ];
        let s = serialize_macro(&keys);
        let back = deserialize_macro(&s);
        assert_eq!(back, keys);
    }

    #[test]
    fn deserialize_unknown_token_skipped() {
        let keys = deserialize_macro("<bogus>j");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::Char('j'));
    }

    // --- parse_key_seq bracket syntax ---

    #[test]
    fn parse_key_seq_bracket_f_keys() {
        let keys = parse_key_seq("<F1>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::F(1));

        let keys = parse_key_seq("<F12>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::F(12));
    }

    #[test]
    fn parse_key_seq_bracket_specials() {
        let keys = parse_key_seq("<Esc>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::Escape);

        let keys = parse_key_seq("<CR>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::Enter);
    }

    #[test]
    fn parse_key_seq_bracket_ctrl() {
        let keys = parse_key_seq("<C-x>");
        assert_eq!(keys.len(), 1);
        assert!(keys[0].ctrl);
        assert_eq!(keys[0].key, Key::Char('x'));
    }

    #[test]
    fn serialize_backtab() {
        assert_eq!(
            serialize_keypress(&KeyPress::special(Key::BackTab)),
            "<S-Tab>"
        );
    }

    #[test]
    fn deserialize_backtab() {
        let keys = deserialize_macro("<S-Tab>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::BackTab);
    }

    #[test]
    fn backtab_roundtrip() {
        let keys = vec![KeyPress::special(Key::BackTab)];
        let s = serialize_macro(&keys);
        assert_eq!(s, "<S-Tab>");
        let back = deserialize_macro(&s);
        assert_eq!(back, keys);
    }

    #[test]
    fn parse_backtab_named_key() {
        let seq = parse_key_seq("backtab");
        assert_eq!(seq.len(), 1);
        assert_eq!(seq[0].key, Key::BackTab);
    }

    #[test]
    fn parse_m_arrow_keys() {
        let keys = deserialize_macro("<M-Left>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::Left);
        assert!(keys[0].alt);
        assert!(!keys[0].ctrl);

        let keys = deserialize_macro("<M-Right>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::Right);
        assert!(keys[0].alt);

        let keys = deserialize_macro("<M-Up>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::Up);
        assert!(keys[0].alt);

        let keys = deserialize_macro("<M-Down>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::Down);
        assert!(keys[0].alt);
    }

    #[test]
    fn serialize_m_arrow_roundtrip() {
        let kp = KeyPress {
            key: Key::Left,
            ctrl: false,
            alt: true,
            shift: false,
        };
        assert_eq!(serialize_keypress(&kp), "<M-Left>");
        let back = deserialize_macro("<M-Left>");
        assert_eq!(back[0], kp);
    }

    #[test]
    fn parse_key_seq_spaced_bracket_in_shell_keymap() {
        // This is how define-key from Scheme passes "<F1>"
        let keys = parse_key_seq_spaced("<F1>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].key, Key::F(1));
    }

    // --- Bare `<` and `>` parsing ---

    #[test]
    fn parse_key_seq_angle_brackets() {
        // `<<` should produce two bare '<' chars, not trigger bracket syntax.
        let keys = parse_key_seq("<<");
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0], KeyPress::char('<'));
        assert_eq!(keys[1], KeyPress::char('<'));

        // `>>` should produce two bare '>' chars.
        let keys = parse_key_seq(">>");
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0], KeyPress::char('>'));
        assert_eq!(keys[1], KeyPress::char('>'));
    }

    #[test]
    fn parse_key_seq_bare_lt_then_token() {
        // `<` followed by a valid bracket token: `<<CR>` should be [Char('<'), Enter].
        let keys = parse_key_seq("<<CR>");
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0], KeyPress::char('<'));
        assert_eq!(keys[1].key, Key::Enter);
    }

    #[test]
    fn parse_key_seq_lt_bracket_token() {
        // `<lt>` is the escape for literal '<'
        let keys = parse_key_seq("<lt>");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0], KeyPress::char('<'));
    }

    // --- Named keys under modifiers (#570) ---

    /// Every non-character key, with the bare spelling `define-key` accepts.
    fn named_keys() -> Vec<(Key, &'static str)> {
        let mut keys = vec![
            (Key::Escape, "Escape"),
            (Key::Enter, "Enter"),
            (Key::Backspace, "Backspace"),
            (Key::Tab, "Tab"),
            (Key::BackTab, "BackTab"),
            (Key::Up, "Up"),
            (Key::Down, "Down"),
            (Key::Left, "Left"),
            (Key::Right, "Right"),
            (Key::Home, "Home"),
            (Key::End, "End"),
            (Key::PageUp, "PageUp"),
            (Key::PageDown, "PageDown"),
            (Key::Delete, "Delete"),
        ];
        for (n, name) in ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10"]
            .iter()
            .enumerate()
        {
            keys.push((Key::F(n as u8 + 1), name));
        }
        keys.push((Key::F(11), "F11"));
        keys.push((Key::F(12), "F12"));
        keys
    }

    /// What a modifier set on a named key means: Shift+Tab is `BackTab`, and
    /// `BackTab` carries its Shift in the key itself.
    fn expected(key: &Key, ctrl: bool, alt: bool, shift: bool) -> KeyPress {
        let backtab = *key == Key::BackTab || (*key == Key::Tab && shift);
        KeyPress {
            key: if backtab { Key::BackTab } else { key.clone() },
            ctrl,
            alt,
            shift: shift && !backtab,
        }
    }

    #[test]
    fn named_keys_parse_under_every_modifier_combination() {
        for (key, name) in named_keys() {
            for bits in 0..8u8 {
                let (ctrl, alt, shift) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                let want = expected(&key, ctrl, alt, shift);
                let mut mods = String::new();
                for (on, m) in [(ctrl, "C-"), (alt, "M-"), (shift, "S-")] {
                    if on {
                        mods.push_str(m);
                    }
                }
                let bare = format!("{mods}{name}");
                assert_eq!(parse_key_seq(&bare), vec![want.clone()], "{bare}");
                let bracket = format!("<{bare}>");
                assert_eq!(parse_key_seq(&bracket), vec![want.clone()], "{bracket}");
                // In a sequence, the keys around it are unaffected.
                let spaced = format!("g {bare} S M");
                assert_eq!(
                    parse_key_seq_spaced(&spaced),
                    vec![
                        KeyPress::char('g'),
                        want.clone(),
                        KeyPress::char('S'),
                        KeyPress::char('M')
                    ],
                    "{spaced}"
                );
            }
        }
    }

    #[test]
    fn serialize_parse_round_trip() {
        let mut keys = named_keys();
        for c in ['a', 'x', 'z', '1', '-', '/', '\\', '<', ' ', 'é'] {
            keys.push((Key::Char(c), ""));
        }
        for c in ['Q', 'S', 'M'] {
            keys.push((Key::Char(c), "upper"));
        }
        for (key, tag) in keys {
            for bits in 0..8u8 {
                let (ctrl, alt, mut shift) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                // A character carries its Shift in itself; Ctrl+uppercase is
                // never produced by either frontend.
                if matches!(key, Key::Char(_)) {
                    shift = false;
                    if ctrl && tag == "upper" {
                        continue;
                    }
                }
                let kp = expected(&key, ctrl, alt, shift);
                let s = serialize_keypress(&kp);
                assert_eq!(parse_key_seq(&s), vec![kp.clone()], "parse {s:?} of {kp:?}");
                assert_eq!(deserialize_macro(&s), vec![kp.clone()], "macro {s:?}");
            }
        }
    }

    #[test]
    fn unknown_names_under_a_modifier_are_not_mapped_to_a_named_key() {
        let chars = |s: &str| s.chars().map(KeyPress::char).collect::<Vec<_>>();
        // Bare form: the modifier takes one character, the rest are plain keys.
        for (input, first, rest) in [
            ("M-Lefty", 'L', "efty"),
            ("M-Entr", 'E', "ntr"),
            ("M-xy", 'x', "y"),
        ] {
            let mut want = vec![KeyPress {
                key: Key::Char(first),
                ctrl: false,
                alt: true,
                shift: false,
            }];
            want.extend(chars(rest));
            assert_eq!(parse_key_seq(input), want, "{input}");
        }
        // Shift applies only to named keys; otherwise "S-" stays literal.
        assert_eq!(parse_key_seq("S-a"), chars("S-a"));
        assert_eq!(parse_key_seq("S-Lefty"), chars("S-Lefty"));
        let mut want = vec![KeyPress::ctrl('S')];
        want.extend(chars("-x"));
        assert_eq!(parse_key_seq("C-S-x"), want);
        assert_eq!(parse_key_seq("S"), chars("S"));
        assert_eq!(parse_key_seq_spaced("g M"), chars("gM"));
        // Bracket form: an unknown token is not a key at all. In a binding
        // string its `<` stays literal and no named key comes out of it.
        for token in ["<M-Lefty>", "<S-a>", "<C-xyz>"] {
            assert_eq!(deserialize_macro(token), vec![], "{token}");
            let keys = parse_key_seq(token);
            assert_eq!(keys[0], KeyPress::char('<'), "{token}");
            assert!(
                keys.iter().all(|k| matches!(k.key, Key::Char(_))),
                "{token}: {keys:?}"
            );
        }
    }
}
