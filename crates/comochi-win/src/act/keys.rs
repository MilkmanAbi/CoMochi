//! Key names and shortcuts.

#[derive(Debug, PartialEq, Eq)]
pub struct Combo {
    /// Virtual key codes held while `key` is pressed.
    pub modifiers: Vec<u16>,
    pub key: u16,
    /// Set for a single printable character with no modifier.
    pub character: Option<char>,
}

pub const SHIFT: u16 = 0x10;
pub const CONTROL: u16 = 0x11;
pub const ALT: u16 = 0x12;
pub const WINDOWS: u16 = 0x5B;
pub const TAB: u16 = 0x09;
pub const ENTER: u16 = 0x0D;
pub const ESCAPE: u16 = 0x1B;
pub const F4: u16 = 0x73;

/// Parses `ctrl+shift+s`, `enter`, `alt+f4`, `a`.
pub fn parse(text: &str) -> Option<Combo> {
    let mut modifiers = Vec::new();
    let parts: Vec<&str> = if text == "+" {
        vec!["+"]
    } else {
        text.split('+').map(str::trim).collect()
    };
    let (last, mods) = parts.split_last()?;
    for m in mods {
        modifiers.push(match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => CONTROL,
            "shift" => SHIFT,
            "alt" => ALT,
            "win" | "super" | "meta" | "cmd" => WINDOWS,
            _ => return None,
        });
    }
    let name = last.to_ascii_lowercase();
    let named = match name.as_str() {
        "enter" | "return" => Some(ENTER),
        "tab" => Some(TAB),
        "esc" | "escape" => Some(ESCAPE),
        "space" => Some(0x20),
        "backspace" => Some(0x08),
        "delete" | "del" => Some(0x2E),
        "insert" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" => Some(0x21),
        "pagedown" => Some(0x22),
        "left" => Some(0x25),
        "up" => Some(0x26),
        "right" => Some(0x27),
        "down" => Some(0x28),
        f if f.len() > 1 && f.starts_with('f') => f[1..]
            .parse::<u16>()
            .ok()
            .filter(|n| (1..=24).contains(n))
            .map(|n| 0x6F + n),
        _ => None,
    };
    if let Some(key) = named {
        return Some(Combo {
            modifiers,
            key,
            character: None,
        });
    }
    let mut chars = last.chars();
    let (c, rest) = (chars.next()?, chars.next());
    if rest.is_some() {
        return None;
    }
    let key = if c.is_ascii_alphanumeric() {
        c.to_ascii_uppercase() as u16
    } else {
        match c {
            ';' => 0xBA,
            '=' | '+' => 0xBB,
            ',' => 0xBC,
            '-' => 0xBD,
            '.' => 0xBE,
            '/' => 0xBF,
            '`' => 0xC0,
            '[' => 0xDB,
            '\\' => 0xDC,
            ']' => 0xDD,
            '\'' => 0xDE,
            _ if modifiers.is_empty() => 0,
            _ => return None,
        }
    };
    let character = modifiers.is_empty().then_some(c);
    Some(Combo {
        modifiers,
        key,
        character,
    })
}

/// Shortcuts that act on the shell rather than the app. They could start any
/// program or switch to one, stepping around the policy.
pub fn reaches_shell(combo: &Combo) -> bool {
    let has = |m: u16| combo.modifiers.contains(&m);
    has(WINDOWS)
        || (has(CONTROL) && combo.key == ESCAPE)
        || (has(ALT) && matches!(combo.key, TAB | ESCAPE))
}

/// Keys that need the extended-key flag.
pub fn is_extended(key: u16) -> bool {
    matches!(key, 0x21..=0x28 | 0x2D | 0x2E | WINDOWS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts_and_rejects_nonsense() {
        assert_eq!(
            parse("ctrl+shift+s"),
            Some(Combo {
                modifiers: vec![CONTROL, SHIFT],
                key: 0x53,
                character: None
            })
        );
        assert_eq!(parse("F4").map(|c| c.key), Some(F4));
        assert_eq!(parse("a").and_then(|c| c.character), Some('a'));
        assert_eq!(parse("é").and_then(|c| c.character), Some('é'));
        for bad in ["hyper+a", "ctrl+banana", "f99", ""] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn shortcuts_that_reach_the_shell_are_recognised() {
        for shell in [
            "win+r",
            "super+d",
            "ctrl+esc",
            "ctrl+shift+esc",
            "alt+tab",
            "alt+esc",
        ] {
            assert!(reaches_shell(&parse(shell).unwrap()), "{shell}");
        }
        for fine in ["ctrl+s", "alt+f4", "esc", "tab", "ctrl+tab", "shift+tab"] {
            assert!(!reaches_shell(&parse(fine).unwrap()), "{fine}");
        }
    }
}
