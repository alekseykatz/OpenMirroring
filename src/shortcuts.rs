//! Keys: what the phone gets for a key of the computer, and the combinations of the window. "keys" in the
//! settings can replace every one of them.
use serde_json::Value;

use crate::config::Config;

/// The name and the usual combinations.
const ACTIONS: [(&str, &[&str]); 29] = [
    ("home", &["Esc", "Ctrl+H"]),
    ("lock", &["Ctrl+L"]),
    ("siri", &["Ctrl+S"]),
    ("switcher", &["Ctrl+2"]),
    ("control", &["Ctrl+4"]),
    ("notices", &["Ctrl+5"]),
    ("back", &["Alt+←"]),
    ("unlock", &["Ctrl+U"]),
    ("keyboard", &["Ctrl+Alt+K"]),
    ("volume-up", &["Ctrl+]"]),
    ("volume-down", &["Ctrl+["]),
    ("mute", &["Ctrl+\\"]),
    ("sound", &["Ctrl+M"]),
    ("dim", &["Ctrl+D"]),
    ("shot", &["Ctrl+P"]),
    ("record", &["Ctrl+Shift+R"]),
    ("words", &["Alt+C"]),
    ("scan", &["Alt+Q"]),
    ("passcode", &["Alt+P"]),
    ("turn", &["Alt+H"]),
    ("copy", &["Ctrl+C"]),
    ("paste", &["Ctrl+V"]),
    ("push", &["Ctrl+Shift+V"]),
    ("apps", &["F4", "Ctrl+K"]),
    ("zoom-in", &["Ctrl++"]),
    ("zoom-out", &["Ctrl+−"]),
    ("zoom", &["Ctrl+0"]),
    ("full", &["F11", "Alt+Enter"]),
    ("quit", &["Ctrl+W", "Ctrl+Q"]),
];

/// The keys that are held together with another one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// The name of a virtual key of Windows. It does not depend on the language of the keyboard.
fn name(key: u16) -> Option<String> {
    let text = match key {
        0x30..=0x39 | 0x41..=0x5A => return Some((key as u8 as char).to_string()),
        0x60..=0x69 => return Some((key - 0x60).to_string()),
        0x70..=0x87 => return Some(format!("F{}", key - 0x6F)),
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x13 => "Pause",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "PgUp",
        0x22 => "PgDn",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "←",
        0x26 => "↑",
        0x27 => "→",
        0x28 => "↓",
        0x2D => "Ins",
        0x2E => "Del",
        0x6A => "*",
        0x6B | 0xBB => "+",
        0x6D | 0xBD => "−",
        0x6E | 0xBE => ".",
        0x6F | 0xBF => "/",
        0x91 => "ScrLk",
        0xBA => ";",
        0xBC => ",",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        _ => return None,
    };
    Some(text.into())
}

/// "Ctrl+Shift+V" for a pressed key, None for a modifier alone.
pub fn combo(key: u16, held: Held) -> Option<String> {
    let name = name(key)?;
    if held.win {
        return None;
    }
    let mut out = String::new();
    for (on, text) in [(held.ctrl, "Ctrl+"), (held.alt, "Alt+"), (held.shift && name != "+", "Shift+")] {
        if on {
            out.push_str(text);
        }
    }
    Some(out + &name)
}

fn usual(action: &str) -> Vec<String> {
    ACTIONS.iter().find(|a| a.0 == action).map(|a| a.1.iter().map(|k| k.to_string()).collect()).unwrap_or_default()
}

/// The combinations of an action. Only what differs from the usual ones is in the settings.
fn of(config: &Config, action: &str) -> Vec<String> {
    let own = config.get("keys").get(action).and_then(Value::as_array)
        .and_then(|keys| keys.iter().map(|k| k.as_str().map(String::from)).collect());
    own.unwrap_or_else(|| usual(action))
}

pub fn action(config: &Config, keys: &str) -> Option<&'static str> {
    ACTIONS.iter().map(|a| a.0).find(|name| of(config, name).iter().any(|k| k == keys))
}

pub fn first(config: &Config, action: &str) -> String {
    of(config, action).into_iter().next().unwrap_or_default()
}

pub const SPACE: u16 = 0x2C;

/// The key of the phone for a key of the computer, by its place on the keyboard (0x100: extended).
pub fn usage(scan: u16) -> Option<u16> {
    const ROWS: [(u16, &[u8]); 5] = [
        (0x02, &[0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E, 0x2A, 0x2B,
                 0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x28]),
        (0x1E, &[0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34, 0x35]),
        (0x2B, &[0x31, 0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38]),
        (0x47, &[0x5F, 0x60, 0x61, 0x56, 0x5C, 0x5D, 0x5E, 0x57, 0x59, 0x5A, 0x5B, 0x62, 0x63]),
        (0x147, &[0x4A, 0x52, 0x4B]),
    ];
    let single = match scan {
        0x37 => 0x55,
        0x39 => SPACE,
        0x56 => 0x64,
        0x11C => 0x58,
        0x135 => 0x54,
        0x14B => 0x50,
        0x14D => 0x4F,
        0x14F => 0x4D,
        0x150 => 0x51,
        0x151 => 0x4E,
        0x153 => 0x4C,
        _ => 0,
    };
    if single != 0 {
        return Some(single);
    }
    ROWS.iter().find_map(|(first, row)| scan.checked_sub(*first).and_then(|i| row.get(i as usize))).map(|v| *v as u16)
}
