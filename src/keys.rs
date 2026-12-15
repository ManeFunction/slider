//! Keys are matched by their physical position, so hotkeys keep working
//! whatever keyboard layout is active (Russian included).

use winit::keyboard::KeyCode;

/// The character a physical key types on a US layout, for keys a hotkey can use.
pub fn key_char(code: KeyCode) -> Option<char> {
    use KeyCode::*;
    Some(match code {
        KeyA => 'a',
        KeyB => 'b',
        KeyC => 'c',
        KeyD => 'd',
        KeyE => 'e',
        KeyF => 'f',
        KeyG => 'g',
        KeyH => 'h',
        KeyI => 'i',
        KeyJ => 'j',
        KeyK => 'k',
        KeyL => 'l',
        KeyM => 'm',
        KeyN => 'n',
        KeyO => 'o',
        KeyP => 'p',
        KeyQ => 'q',
        KeyR => 'r',
        KeyS => 's',
        KeyT => 't',
        KeyU => 'u',
        KeyV => 'v',
        KeyW => 'w',
        KeyX => 'x',
        KeyY => 'y',
        KeyZ => 'z',
        BracketLeft => '[',
        BracketRight => ']',
        Semicolon => ';',
        Quote => '\'',
        Comma => ',',
        Period => '.',
        Backquote => '`',
        _ => return None,
    })
}

/// The digit of a number key (top row or keypad).
pub fn digit(code: KeyCode) -> Option<u8> {
    use KeyCode::*;
    Some(match code {
        Digit0 | Numpad0 => 0,
        Digit1 | Numpad1 => 1,
        Digit2 | Numpad2 => 2,
        Digit3 | Numpad3 => 3,
        Digit4 | Numpad4 => 4,
        Digit5 | Numpad5 => 5,
        Digit6 | Numpad6 => 6,
        Digit7 | Numpad7 => 7,
        Digit8 | Numpad8 => 8,
        Digit9 | Numpad9 => 9,
        _ => return None,
    })
}

const RU: &str = "йцукенгшщзхъфывапролджэячсмитьбюё";
const US: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`";

/// Maps a hotkey letter written in a name to the US character of the same key:
/// Latin letters are lowercased, Russian letters map to their ЙЦУКЕН key.
pub fn normalize(c: char) -> Option<char> {
    let lower = c.to_lowercase().next()?;
    if lower.is_ascii_lowercase() {
        return Some(lower);
    }
    RU.chars()
        .position(|r| r == lower)
        .and_then(|i| US.chars().nth(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_line_up() {
        assert_eq!(RU.chars().count(), US.chars().count());
    }

    #[test]
    fn normalizes_latin_and_cyrillic() {
        assert_eq!(normalize('F'), Some('f'));
        assert_eq!(normalize('Л'), Some('k'));
        assert_eq!(normalize('ж'), Some(';'));
        assert_eq!(normalize('1'), None);
        assert_eq!(normalize('ß'), None);
    }
}
