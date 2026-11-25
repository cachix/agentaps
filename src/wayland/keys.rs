use std::collections::HashSet;
use std::fmt::Write as _;

use super::Key;
use gpui_kit::Modifiers;
use smithay::input::keyboard::{Keysym, XkbConfig, xkb};

const EVDEV: u32 = 8;
const FIRST_SLOT: u32 = 600;
const LAST_SLOT: u32 = 1023 - EVDEV;
const SHIFT: u32 = 42;
const CONTROL: u32 = 29;
const ALT: u32 = 56;
const META: u32 = 125;

const NAMED: [(&str, u32); 31] = [
    ("enter", 28),
    ("escape", 1),
    ("backspace", 14),
    ("tab", 15),
    ("space", 57),
    ("left", 105),
    ("right", 106),
    ("up", 103),
    ("down", 108),
    ("home", 102),
    ("end", 107),
    ("pageup", 104),
    ("pagedown", 109),
    ("insert", 110),
    ("delete", 111),
    ("menu", 127),
    ("f1", 59),
    ("f2", 60),
    ("f3", 61),
    ("f4", 62),
    ("f5", 63),
    ("f6", 64),
    ("f7", 65),
    ("f8", 66),
    ("f9", 67),
    ("f10", 68),
    ("f11", 87),
    ("f12", 88),
    ("printscreen", 99),
    ("scrolllock", 70),
    ("pause", 119),
];

const ROWS: [(&str, &str, &[u32]); 4] = [
    (
        "1234567890-=",
        "!@#$%^&*()_+",
        &[2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13],
    ),
    (
        "qwertyuiop[]",
        "QWERTYUIOP{}",
        &[16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27],
    ),
    (
        "asdfghjkl;'`",
        "ASDFGHJKL:\"~",
        &[30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41],
    ),
    (
        "\\zxcvbnm,./",
        "|ZXCVBNM<>?",
        &[43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53],
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stroke {
    Us { code: u32, shift: bool },
    Typed(u32),
}

#[derive(Debug, Default)]
pub(crate) struct Keys {
    slots: Vec<Keysym>,
    next_slot: usize,
    held: HashSet<u32>,
    pressed: Modifiers,
}

#[derive(Default)]
pub(crate) struct Press {
    pub(crate) events: Vec<(u32, bool)>,
    pub(crate) keymap: Option<String>,
}

impl Keys {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn config() -> XkbConfig<'static> {
        XkbConfig {
            layout: "us",
            ..XkbConfig::default()
        }
    }

    pub(crate) fn press(&mut self, key: &Key) -> Press {
        let named = named_code(&key.key);
        if !key.down {
            let mut events = self.sync(key.modifiers);
            if let Some(code) = named
                && self.held.remove(&code)
            {
                events.push((code, false));
            }
            return Press {
                events,
                keymap: None,
            };
        }
        if named.is_some_and(|code| !self.held.insert(code)) {
            return Press::default();
        }
        let Some(stroke) = stroke(key) else {
            return Press::default();
        };
        let (code, wanted, keymap) = match stroke {
            Stroke::Us { code, shift } => (
                code,
                Modifiers {
                    shift: key.modifiers.shift || shift,
                    ..key.modifiers
                },
                None,
            ),
            Stroke::Typed(keysym) => {
                let (code, grown) = self.slot(Keysym::new(keysym));
                let wanted = Modifiers {
                    shift: false,
                    ..key.modifiers
                };
                (code, wanted, grown.then(|| self.keymap()))
            }
        };
        let mut events = self.sync(wanted);
        events.push((code, true));
        if named.is_none() {
            events.push((code, false));
            events.extend(self.sync(key.modifiers));
        }
        Press { events, keymap }
    }

    pub(super) fn release_all(&mut self) -> Vec<u32> {
        let mut released: Vec<_> = self.held.drain().collect();
        released.extend(
            self.sync(Modifiers::default())
                .into_iter()
                .map(|(code, _)| code),
        );
        released
    }

    fn slot(&mut self, keysym: Keysym) -> (u32, bool) {
        if let Some(index) = self.slots.iter().position(|slot| *slot == keysym) {
            return (FIRST_SLOT + index as u32, false);
        }
        let index = self.next_slot;
        if index == self.slots.len() {
            self.slots.push(keysym);
        } else {
            self.slots[index] = keysym;
        }
        self.next_slot = (index + 1) % (LAST_SLOT - FIRST_SLOT + 1) as usize;
        (FIRST_SLOT + index as u32, true)
    }

    pub(super) fn sync(&mut self, wanted: Modifiers) -> Vec<(u32, bool)> {
        let pairs = [
            (self.pressed.shift, wanted.shift, SHIFT),
            (self.pressed.control, wanted.control, CONTROL),
            (self.pressed.alt, wanted.alt, ALT),
            (self.pressed.platform, wanted.platform, META),
        ];
        self.pressed = wanted;
        pairs
            .into_iter()
            .filter(|(was, now, _)| was != now)
            .map(|(_, now, code)| (code, now))
            .collect()
    }

    pub(crate) fn keymap(&self) -> String {
        let mut codes = String::new();
        let mut symbols = String::new();
        for (code, keysym) in (FIRST_SLOT..).zip(&self.slots) {
            let _ = writeln!(codes, "    <M{code}> = {};", code + EVDEV);
            let _ = writeln!(
                symbols,
                "    key <M{code}> {{ [ {} ] }};",
                xkb::keysym_get_name(*keysym)
            );
        }
        format!(
            "xkb_keymap {{\n  xkb_keycodes {{\n    include \"evdev+aliases(qwerty)\"\n    minimum = 8;\n    maximum = 1023;\n{codes}  }};\n  xkb_types {{ include \"complete\" }};\n  xkb_compat {{ include \"complete\" }};\n  xkb_symbols {{\n    include \"pc+us+inet(evdev)\"\n{symbols}  }};\n}};\n"
        )
    }
}

fn named_code(key: &str) -> Option<u32> {
    NAMED
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, code)| *code)
}

pub(crate) fn stroke(key: &Key) -> Option<Stroke> {
    if let Some(code) = named_code(&key.key) {
        return Some(Stroke::Us { code, shift: false });
    }
    let wanted = key
        .text
        .as_deref()
        .and_then(single)
        .or_else(|| single(&key.key))?;
    us(wanted).or_else(|| {
        let keysym = xkb::utf32_to_keysym(u32::from(wanted));
        (keysym.raw() != 0).then_some(Stroke::Typed(keysym.raw()))
    })
}

fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

fn us(wanted: char) -> Option<Stroke> {
    ROWS.iter().find_map(|(plain, shifted, codes)| {
        let at = |row: &str| row.chars().position(|c| c == wanted);
        at(plain)
            .map(|index| (index, false))
            .or_else(|| at(shifted).map(|index| (index, true)))
            .map(|(index, shift)| Stroke::Us {
                code: codes[index],
                shift,
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: &str, text: Option<&str>, down: bool) -> Key {
        Key {
            key: key.to_owned(),
            text: text.map(str::to_owned),
            modifiers: Modifiers::default(),
            down,
        }
    }

    #[test]
    fn us_keys_named_keys_and_shifted_symbols_map_to_their_codes() {
        assert_eq!(
            stroke(&key("a", Some("a"), true)),
            Some(Stroke::Us {
                code: 30,
                shift: false
            })
        );
        assert_eq!(
            stroke(&key("@", Some("@"), true)),
            Some(Stroke::Us {
                code: 3,
                shift: true
            })
        );
        assert_eq!(
            stroke(&key("enter", None, true)),
            Some(Stroke::Us {
                code: 28,
                shift: false
            })
        );
        assert_eq!(
            stroke(&key("ф", Some("ф"), true)),
            Some(Stroke::Typed(0x6c6))
        );
        assert_eq!(stroke(&key("shift", None, true)), None);
    }

    #[test]
    fn other_scripts_get_their_own_keys_and_a_new_keymap_once() {
        let mut keys = Keys::new();
        let first = keys.press(&key("ф", Some("ф"), true));
        assert_eq!(first.events, [(FIRST_SLOT, true), (FIRST_SLOT, false)]);
        assert!(first.keymap.unwrap().contains("Cyrillic_ef"));
        let again = keys.press(&key("ф", Some("ф"), true));
        assert!(again.keymap.is_none());
        let up = keys.press(&key("ф", None, false));
        assert!(up.events.is_empty());
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let compiled = xkb::Keymap::new_from_string(
            &context,
            keys.keymap(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
        assert!(compiled.is_some());
    }

    #[test]
    fn translated_text_and_host_repeat_leave_held_navigation_alone() {
        let mut keys = Keys::new();
        assert_eq!(keys.press(&key("left", None, true)).events, [(105, true)]);
        for (name, text, released, code) in [
            ("!", "!", "1", 2),
            ("1", "1", "!", 2),
            ("\"", "\"", "2", 40),
            ("eacute", "é", "e", FIRST_SLOT),
        ] {
            for _ in 0..2 {
                let events = keys.press(&key(name, Some(text), true)).events;
                assert!(
                    events
                        .windows(2)
                        .any(|pair| pair == [(code, true), (code, false)])
                );
            }
            assert!(keys.press(&key(released, None, false)).events.is_empty());
        }
        assert!(keys.press(&key("left", None, true)).events.is_empty());
        assert_eq!(keys.press(&key("left", None, false)).events, [(105, false)]);
        assert!(keys.release_all().is_empty());
    }

    #[test]
    fn unicode_slots_stay_within_the_keymap() {
        let mut keys = Keys::new();
        for n in 0..=LAST_SLOT - FIRST_SLOT {
            assert_eq!(
                keys.slot(xkb::utf32_to_keysym(0x4e00 + n)),
                (FIRST_SLOT + n, true)
            );
        }
        assert_eq!(
            keys.slot(xkb::utf32_to_keysym('ф' as u32)),
            (FIRST_SLOT, true)
        );
        assert_eq!(keys.slots.len(), (LAST_SLOT - FIRST_SLOT + 1) as usize);
    }

    #[test]
    fn modifiers_follow_each_key_and_let_go_on_release() {
        let mut keys = Keys::new();
        let mut copy = key("c", None, true);
        copy.modifiers.control = true;
        let pressed = keys.press(&copy);
        assert_eq!(pressed.events, [(CONTROL, true), (46, true), (46, false)]);
        let released = keys.press(&key("c", None, false));
        assert_eq!(released.events, [(CONTROL, false)]);
    }
}
