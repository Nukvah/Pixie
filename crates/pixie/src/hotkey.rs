//! The global hotkey: reading it from text, and turning a key press in the
//! Settings window into the text that is saved.
//!
//! The saved text is what people read, such as `Alt+Space` or `Ctrl+Shift+K`.

use global_hotkey::hotkey::HotKey;
use iced::keyboard::key::{Code, Physical};
use iced::keyboard::Modifiers;

/// Reads a hotkey such as `Alt+Space`, `Ctrl+Shift+K` or `Win+F2`.
pub fn parse(text: &str) -> Option<HotKey> {
    let tokens: Vec<&str> = text
        .split('+')
        .map(|t| {
            let t = t.trim();
            // The parser calls the Windows key Super.
            if t.eq_ignore_ascii_case("win") {
                "Super"
            } else {
                t
            }
        })
        .collect();
    tokens.join("+").parse().ok()
}

/// What pressing a key in the Settings window means for the hotkey.
#[derive(Debug, PartialEq, Eq)]
pub enum Pressed {
    /// Only a modifier so far: wait for the rest.
    Modifier,
    /// A hotkey that can be used, as text.
    Hotkey(String),
    /// A key that is not allowed on its own, or that Pixie cannot use.
    Rejected(&'static str),
}

/// Turns a key press into hotkey text.
pub fn from_press(key: &Physical, mods: Modifiers) -> Pressed {
    let Physical::Code(code) = key else {
        return Pressed::Rejected("Pixie can't use that key. Try another one.");
    };
    if is_modifier(*code) {
        return Pressed::Modifier;
    }
    let name = key_name(*code);
    let mut parts: Vec<&str> = Vec::new();
    if mods.control() {
        parts.push("Ctrl");
    }
    if mods.alt() {
        parts.push("Alt");
    }
    if mods.shift() {
        parts.push("Shift");
    }
    if mods.logo() {
        parts.push("Win");
    }
    // A plain letter or Shift+letter would stop that key working for typing.
    let function_key =
        name.len() >= 2 && name.starts_with('F') && name[1..].chars().all(|c| c.is_ascii_digit());
    let only_shift = parts.iter().all(|&p| p == "Shift");
    if only_shift && !function_key {
        return Pressed::Rejected("Hold Ctrl, Alt or Win with the key.");
    }
    parts.push(&name);
    let text = parts.join("+");
    if parse(&text).is_some() {
        Pressed::Hotkey(text)
    } else {
        Pressed::Rejected("Pixie can't use that key. Try another one.")
    }
}

fn is_modifier(code: Code) -> bool {
    matches!(
        code,
        Code::ShiftLeft
            | Code::ShiftRight
            | Code::ControlLeft
            | Code::ControlRight
            | Code::AltLeft
            | Code::AltRight
            | Code::SuperLeft
            | Code::SuperRight
            | Code::Meta
            | Code::Hyper
            | Code::Fn
            | Code::FnLock
    )
}

/// The name of a key as the hotkey parser reads it, shortened where that is
/// what people call it: `KeyK` is `K`, `Digit1` is `1`, `ArrowUp` is `Up`.
fn key_name(code: Code) -> String {
    let full = format!("{code:?}");
    for prefix in ["Key", "Digit", "Arrow"] {
        if let Some(rest) = full.strip_prefix(prefix) {
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    full
}

#[cfg(test)]
mod tests {
    use super::*;
    use global_hotkey::hotkey::{Code as HkCode, Modifiers as HkMods};

    fn press(code: Code, mods: Modifiers) -> Pressed {
        from_press(&Physical::Code(code), mods)
    }

    #[test]
    fn reads_what_people_write() {
        let h = parse("Alt+Space").unwrap();
        assert_eq!(h, HotKey::new(Some(HkMods::ALT), HkCode::Space));
        let w = parse("Win + K").unwrap();
        assert_eq!(w, HotKey::new(Some(HkMods::SUPER), HkCode::KeyK));
        assert!(parse("Alt+").is_none());
        assert!(parse("Banana").is_none());
    }

    #[test]
    fn turns_presses_into_text() {
        assert_eq!(
            press(Code::Space, Modifiers::ALT),
            Pressed::Hotkey("Alt+Space".into())
        );
        assert_eq!(
            press(Code::KeyK, Modifiers::CTRL | Modifiers::SHIFT),
            Pressed::Hotkey("Ctrl+Shift+K".into())
        );
        assert_eq!(
            press(Code::Digit1, Modifiers::LOGO),
            Pressed::Hotkey("Win+1".into())
        );
        assert_eq!(
            press(Code::ArrowUp, Modifiers::CTRL | Modifiers::ALT),
            Pressed::Hotkey("Ctrl+Alt+Up".into())
        );
        assert_eq!(
            press(Code::F9, Modifiers::empty()),
            Pressed::Hotkey("F9".into())
        );
    }

    #[test]
    fn every_saved_text_reads_back() {
        for (code, mods) in [
            (Code::Space, Modifiers::ALT),
            (Code::KeyK, Modifiers::CTRL | Modifiers::SHIFT),
            (Code::Digit1, Modifiers::LOGO),
            (Code::ArrowUp, Modifiers::CTRL),
            (Code::Backquote, Modifiers::CTRL),
            (Code::F12, Modifiers::SHIFT),
        ] {
            let Pressed::Hotkey(text) = press(code, mods) else {
                panic!("{code:?} was rejected");
            };
            assert!(parse(&text).is_some(), "{text} does not read back");
        }
    }

    #[test]
    fn waits_for_more_than_a_modifier_and_refuses_plain_letters() {
        assert_eq!(press(Code::AltLeft, Modifiers::ALT), Pressed::Modifier);
        assert!(matches!(
            press(Code::KeyA, Modifiers::empty()),
            Pressed::Rejected(_)
        ));
        assert!(matches!(
            press(Code::KeyA, Modifiers::SHIFT),
            Pressed::Rejected(_)
        ));
    }
}
