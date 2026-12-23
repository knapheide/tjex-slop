//! Key names.
//!
//! Keys are identified by the names curses' `keyname` function would give
//! them, so that existing configuration files keep working.

#[cfg(feature = "cli")]
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Human readable names for keys that are otherwise hard to write down.
pub const KEY_ALIASES: &[(&str, &str)] = &[
    ("C-g", "\x07"),
    ("C-q", "\x11"),
    ("C-d", "\x04"),
    ("C-o", "\x0f"),
    ("C-_", "\x1f"),
    ("C-e", "\x05"),
    ("C-a", "\x01"),
    ("C-k", "\x0b"),
    ("C-l", "\x0c"),
    ("C-<delete>", "kDC5"),
    ("C-<backspace>", "\x08"),
    ("C-f", "\x06"),
    ("C-<right>", "kRIT5"),
    ("M-<right>", "kRIT3"),
    ("C-b", "\x02"),
    ("C-<left>", "kLFT5"),
    ("M-<left>", "kLFT3"),
    ("C-p", "\x10"),
    ("C-n", "\x0e"),
    ("C-y", "\x19"),
    ("C-s", "\x13"),
    ("C-r", "\x12"),
];

/// Resolve an alias like `C-g` to the actual key name.
pub fn resolve_alias(key: &str) -> &str {
    KEY_ALIASES
        .iter()
        .find(|(alias, _)| *alias == key)
        .map_or(key, |(_, k)| k)
}

/// Inverse of [`resolve_alias`].
pub fn reverse_alias(key: &str) -> &str {
    KEY_ALIASES
        .iter()
        .rev()
        .find(|(_, k)| *k == key)
        .map_or(key, |(alias, _)| alias)
}

#[cfg(feature = "cli")]
/// The curses-style name of a key press, e.g. `a`, `\x07`, `KEY_UP`,
/// `kRIT5` or `M-f`.
pub fn key_name(event: &KeyEvent) -> Option<String> {
    let mods = event.modifiers;
    let alt = mods.contains(KeyModifiers::ALT);
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    let shift = mods.contains(KeyModifiers::SHIFT);

    // Special keys with modifiers get xterm-style names like `kRIT5`.
    let special = |plain: &str, shifted: Option<&str>, base: &str| -> String {
        match (shift, alt, ctrl) {
            (false, false, false) => plain.to_string(),
            (true, false, false) if shifted.is_some() => shifted.unwrap().to_string(),
            _ => format!("{base}{}", 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8),
        }
    };

    let name = match event.code {
        KeyCode::Char(c) => {
            let c = if ctrl {
                match c {
                    'a'..='z' => char::from(c as u8 - b'a' + 1),
                    'A'..='Z' => char::from(c as u8 - b'A' + 1),
                    '4'..='7' => char::from(c as u8 - b'4' + 0x1c),
                    ' ' | '@' | '2' => '\0',
                    '[' | '3' => '\x1b',
                    '\\' => '\x1c',
                    ']' => '\x1d',
                    '^' => '\x1e',
                    '_' | '/' => '\x1f',
                    c => c,
                }
            } else {
                c
            };
            c.to_string()
        }
        KeyCode::Enter => "\n".to_string(),
        KeyCode::Tab => "\t".to_string(),
        KeyCode::BackTab => "KEY_BTAB".to_string(),
        KeyCode::Backspace if ctrl => "\x08".to_string(),
        KeyCode::Backspace => "KEY_BACKSPACE".to_string(),
        KeyCode::Esc => return Some(if alt { "M-ESC" } else { "ESC" }.to_string()),
        KeyCode::Up => special("KEY_UP", Some("KEY_SR"), "kUP"),
        KeyCode::Down => special("KEY_DOWN", Some("KEY_SF"), "kDN"),
        KeyCode::Left => special("KEY_LEFT", Some("KEY_SLEFT"), "kLFT"),
        KeyCode::Right => special("KEY_RIGHT", Some("KEY_SRIGHT"), "kRIT"),
        KeyCode::Home => special("KEY_HOME", Some("KEY_SHOME"), "kHOM"),
        KeyCode::End => special("KEY_END", Some("KEY_SEND"), "kEND"),
        KeyCode::PageUp => special("KEY_PPAGE", Some("KEY_SPREVIOUS"), "kPRV"),
        KeyCode::PageDown => special("KEY_NPAGE", Some("KEY_SNEXT"), "kNXT"),
        KeyCode::Delete => special("KEY_DC", Some("KEY_SDC"), "kDC"),
        KeyCode::Insert => special("KEY_IC", Some("KEY_SIC"), "kIC"),
        KeyCode::F(n) => return Some(format!("KEY_F({n})")),
        _ => return None,
    };
    let is_special = !matches!(
        event.code,
        KeyCode::Char(_) | KeyCode::Enter | KeyCode::Tab | KeyCode::Backspace
    );
    Some(if alt && !is_special {
        format!("M-{name}")
    } else {
        name
    })
}

#[cfg(all(test, feature = "cli"))]
mod tests {
    use super::*;

    fn name(code: KeyCode, mods: KeyModifiers) -> String {
        key_name(&KeyEvent::new(code, mods)).unwrap()
    }

    #[test]
    fn names() {
        assert_eq!(name(KeyCode::Char('g'), KeyModifiers::CONTROL), "\x07");
        assert_eq!(name(KeyCode::Char('7'), KeyModifiers::CONTROL), "\x1f");
        assert_eq!(name(KeyCode::Char('o'), KeyModifiers::ALT), "M-o");
        assert_eq!(name(KeyCode::Char('<'), KeyModifiers::ALT), "M-<");
        assert_eq!(name(KeyCode::Enter, KeyModifiers::ALT), "M-\n");
        assert_eq!(
            name(KeyCode::Backspace, KeyModifiers::ALT),
            "M-KEY_BACKSPACE"
        );
        assert_eq!(name(KeyCode::Right, KeyModifiers::CONTROL), "kRIT5");
        assert_eq!(name(KeyCode::Right, KeyModifiers::ALT), "kRIT3");
        assert_eq!(name(KeyCode::Delete, KeyModifiers::NONE), "KEY_DC");
        assert_eq!(name(KeyCode::PageDown, KeyModifiers::NONE), "KEY_NPAGE");
        assert_eq!(name(KeyCode::Esc, KeyModifiers::NONE), "ESC");
    }
}
