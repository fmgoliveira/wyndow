//! Key chords as GlazeWM writes them, e.g. `lwin+shift+left`.
//!
//! Key names and matching follow GlazeWM at commit `5709ad0a`:
//! <https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm-platform/src/models/key.rs>
//! <https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm-platform/src/keybinding_listener.rs>
//! The numbers are Windows virtual-key codes.

/// Which keys of one modifier family a chord asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    /// The family must not be held.
    #[default]
    None,
    Either,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chord {
    pub shift: Side,
    pub ctrl: Side,
    pub alt: Side,
    pub win: Side,
    /// Virtual-key code of the key that triggers the chord.
    pub key: u8,
}

bitflags::bitflags! {
    /// The modifier keys held down.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Held: u8 {
        const LSHIFT = 1;
        const RSHIFT = 1 << 1;
        const LCTRL = 1 << 2;
        const RCTRL = 1 << 3;
        const LALT = 1 << 4;
        const RALT = 1 << 5;
        const LWIN = 1 << 6;
        const RWIN = 1 << 7;
    }
}

impl Chord {
    pub fn has_modifiers(&self) -> bool {
        self.sides().iter().any(|(side, ..)| *side != Side::None)
    }

    fn sides(&self) -> [(Side, Held, Held); 4] {
        [
            (self.shift, Held::LSHIFT, Held::RSHIFT),
            (self.ctrl, Held::LCTRL, Held::RCTRL),
            (self.alt, Held::LALT, Held::RALT),
            (self.win, Held::LWIN, Held::RWIN),
        ]
    }

    /// Whether the held modifiers are the chord's, with no extra family held.
    pub fn matches(&self, held: Held) -> bool {
        self.sides()
            .into_iter()
            .all(|(side, left, right)| match side {
                Side::None => !held.intersects(left | right),
                Side::Either => held.intersects(left | right),
                Side::Left => held.contains(left),
                Side::Right => held.contains(right),
            })
    }

    /// How many modifiers name a side; the more, the more specific the chord.
    pub fn specificity(&self) -> usize {
        self.sides()
            .into_iter()
            .filter(|(side, ..)| matches!(side, Side::Left | Side::Right))
            .count()
    }

    pub fn uses_win(&self) -> bool {
        self.win != Side::None
    }
}

/// The wheel directions as keys, on codes Windows leaves unassigned.
pub const WHEEL_UP: u8 = 0x88;
pub const WHEEL_DOWN: u8 = 0x89;
pub const WHEEL_LEFT: u8 = 0x8A;
pub const WHEEL_RIGHT: u8 = 0x8B;

pub fn is_wheel(key: u8) -> bool {
    (WHEEL_UP..=WHEEL_RIGHT).contains(&key)
}

/// `(name, virtual key)` of the named keys.
const KEYS: &[(&str, u8)] = &[
    ("wheel_up", WHEEL_UP),
    ("wheel_down", WHEEL_DOWN),
    ("wheel_left", WHEEL_LEFT),
    ("wheel_right", WHEEL_RIGHT),
    ("space", 0x20),
    ("tab", 0x09),
    ("enter", 0x0D),
    ("return", 0x0D),
    ("delete", 0x2E),
    ("escape", 0x1B),
    ("backspace", 0x08),
    ("left", 0x25),
    ("up", 0x26),
    ("right", 0x27),
    ("down", 0x28),
    ("home", 0x24),
    ("end", 0x23),
    ("page_up", 0x21),
    ("page_down", 0x22),
    ("insert", 0x2D),
    ("num_lock", 0x90),
    ("scroll_lock", 0x91),
    ("caps_lock", 0x14),
    ("numpad_add", 0x6B),
    ("add", 0x6B),
    ("numpad_subtract", 0x6D),
    ("subtract", 0x6D),
    ("numpad_multiply", 0x6A),
    ("multiply", 0x6A),
    ("numpad_divide", 0x6F),
    ("divide", 0x6F),
    ("numpad_decimal", 0x6E),
    ("decimal", 0x6E),
    ("volume_up", 0xAF),
    ("volume_down", 0xAE),
    ("volume_mute", 0xAD),
    ("media_next_track", 0xB0),
    ("media_prev_track", 0xB1),
    ("media_stop", 0xB2),
    ("media_play_pause", 0xB3),
    ("print_screen", 0x2C),
    ("oem_semicolon", 0xBA),
    ("oem_question", 0xBF),
    ("oem_tilde", 0xC0),
    ("oem_open_brackets", 0xDB),
    ("oem_pipe", 0xDC),
    ("oem_close_brackets", 0xDD),
    ("oem_quotes", 0xDE),
    ("oem_8", 0xDF),
    ("oem_102", 0xE2),
    ("oem_plus", 0xBB),
    ("oem_comma", 0xBC),
    ("oem_minus", 0xBD),
    ("oem_period", 0xBE),
    ("muhenkan", 0x1D),
    ("henkan", 0x1C),
];

fn key_code(name: &str) -> Option<u8> {
    if let [byte] = name.as_bytes() {
        if byte.is_ascii_lowercase() {
            return Some(byte.to_ascii_uppercase());
        }
        if byte.is_ascii_digit() {
            return Some(*byte);
        }
    }
    // `d0`..`d9`, `f1`..`f24`, `numpad0`..`numpad9`.
    let numbered = |prefix: &str, low: u8, high: u8, base: u8| {
        let digits = name.strip_prefix(prefix)?;
        if digits.starts_with('+') || (digits.len() > 1 && digits.starts_with('0')) {
            return None;
        }
        let number: u8 = digits.parse().ok()?;
        (low..=high)
            .contains(&number)
            .then(|| base + (number - low))
    };
    numbered("d", 0, 9, b'0')
        .or_else(|| numbered("f", 1, 24, 0x70))
        .or_else(|| numbered("numpad", 0, 9, 0x60))
        .or_else(|| {
            KEYS.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, code)| *code)
        })
}

/// What a binding's text asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Press(Chord),
    /// `modifier+...+modifier..ms`: those modifiers held alone that long.
    /// The chord has no key; `None` is the configured duration.
    Hold(Chord, Option<u32>),
}

/// The longest hold that can be asked for.
const LONGEST_HOLD_MS: u32 = 10_000;

/// Parses a chord or a hold.
pub fn parse_trigger(text: &str) -> Result<Trigger, String> {
    let Some((keys, duration)) = text.split_once("..") else {
        return parse_chord(text).map(Trigger::Press);
    };
    let mut chord = Chord::default();
    for part in keys.split('+') {
        let name = part.trim().to_ascii_lowercase();
        if !set_modifier(&mut chord, &name) {
            return Err(format!("`{text}`: only modifier keys can be held"));
        }
    }
    let duration = match duration.trim() {
        "" => None,
        number => Some(
            number
                .parse()
                .ok()
                .filter(|ms| *ms <= LONGEST_HOLD_MS)
                .ok_or_else(|| {
                    format!("`{text}`: the duration is milliseconds, up to {LONGEST_HOLD_MS}")
                })?,
        ),
    };
    Ok(Trigger::Hold(chord, duration))
}

/// False if `name` is no modifier.
fn set_modifier(chord: &mut Chord, name: &str) -> bool {
    match name {
        "shift" => chord.shift = Side::Either,
        "lshift" => chord.shift = Side::Left,
        "rshift" => chord.shift = Side::Right,
        "ctrl" | "control" => chord.ctrl = Side::Either,
        "lctrl" => chord.ctrl = Side::Left,
        "rctrl" => chord.ctrl = Side::Right,
        "alt" | "menu" => chord.alt = Side::Either,
        "lalt" | "lmenu" => chord.alt = Side::Left,
        "ralt" | "rmenu" => chord.alt = Side::Right,
        "win" | "cmd" => chord.win = Side::Either,
        "lwin" | "lcmd" => chord.win = Side::Left,
        "rwin" | "rcmd" => chord.win = Side::Right,
        _ => return false,
    }
    true
}

/// Parses `modifier+...+key`, case-insensitively.
pub fn parse_chord(text: &str) -> Result<Chord, String> {
    let mut chord = Chord::default();
    let mut key = None;
    for part in text.split('+') {
        let name = part.trim().to_ascii_lowercase();
        if !set_modifier(&mut chord, &name) {
            let code = key_code(&name).ok_or_else(|| format!("unknown key `{name}`"))?;
            if key.replace(code).is_some() {
                return Err(format!("`{text}` has more than one non-modifier key"));
            }
        }
    }
    chord.key = key.ok_or_else(|| format!("`{text}` has no key besides modifiers"))?;
    // The mouse hook only runs while a modifier is held.
    let bare = chord.sides().iter().all(|(side, ..)| *side == Side::None);
    if is_wheel(chord.key) && bare {
        return Err(format!("`{text}` needs a modifier"));
    }
    Ok(chord)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names() {
        for (name, code) in [
            ("a", 0x41),
            ("Z", 0x5A),
            ("0", 0x30),
            ("d9", 0x39),
            ("f1", 0x70),
            ("f24", 0x87),
            ("numpad9", 0x69),
            ("page_down", 0x22),
            ("oem_plus", 0xBB),
        ] {
            assert_eq!(parse_chord(name).map(|c| c.key), Ok(code), "{name}");
        }
        for bad in ["f25", "f0", "f01", "", "lwin", "a+b", "super+a", "d10"] {
            assert!(parse_chord(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn wheel_chords_need_a_modifier() {
        let chord = parse_chord("lwin+shift+wheel_down").unwrap();
        assert_eq!(chord.key, WHEEL_DOWN);
        assert!(parse_chord("wheel_up").is_err());
    }

    #[test]
    fn matching_rejects_extra_modifiers() {
        let chord = parse_chord("lwin+shift+left").unwrap();
        assert!(chord.matches(Held::LWIN | Held::RSHIFT));
        assert!(!chord.matches(Held::RWIN | Held::LSHIFT));
        assert!(!chord.matches(Held::LWIN));
        assert!(!chord.matches(Held::LWIN | Held::LSHIFT | Held::LCTRL));
        let plain = parse_chord("h").unwrap();
        assert!(plain.matches(Held::empty()));
        assert!(!plain.matches(Held::LSHIFT));
    }
}
