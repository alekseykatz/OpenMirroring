//! What a copied file is called on the phone. The clipboard is made for contents, so the name may be in several places.
use plist::{Dictionary, Value};
use windows::Win32::Globalization::{NormalizationC, NormalizeString};

use super::grab::KINDS;

/// Endings that mean the same as others or are left out there.
const MORE: [&str; 6] = ["jpeg", "tiff", "aiff", "markdown", "text", "htm"];
/// Longer names make trouble in deep folders.
const LONGEST: usize = 120;

/// The copied things in an answer to PULL, and how often the clipboard had changed by then.
pub fn items(reply: &Value) -> (&[Value], Option<i64>) {
    let Some(all) = reply.as_dictionary() else { return (&[], None) };
    let all = all.get("pasteboard").and_then(Value::as_dictionary).unwrap_or(all);
    let count = all.get("metadata").and_then(Value::as_dictionary).and_then(|about| about.get("changeCount"));
    (all.get("items").and_then(Value::as_array).map_or(&[], Vec::as_slice), count.and_then(Value::as_signed_integer))
}

/// A field beside the contents that says it directly.
pub fn field(item: &Value) -> Option<String> {
    let item = item.as_dictionary()?;
    item.iter().filter(|(key, _)| *key != "data" && *key != "types").find_map(|(key, value)| match value {
        Value::String(name) if is_name(key) && !name.is_empty() => Some(name.clone()),
        Value::Dictionary(_) => field(value),
        _ => None,
    })
}

fn is_name(key: &str) -> bool {
    let key: String = key.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_lowercase();
    key.ends_with("suggestedname") || key.ends_with("filename")
}

/// The kinds of data in which a name can be.
pub fn kinds(item: &Value) -> Vec<&str> {
    let part = |key: &str| item.as_dictionary().and_then(|item| item.get(key));
    let listed = part("types").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_string);
    let given = part("data").and_then(Value::as_dictionary).into_iter().flat_map(Dictionary::keys).map(String::as_str);
    let mut kinds: Vec<&str> = Vec::new();
    for kind in listed.chain(given) {
        let small = kind.to_lowercase();
        let worth = ["file-url", "fileurl", "file-name", "filename", "fpitem", "documentmanager"].iter().any(|w| small.contains(w));
        if (worth || kind == "public.url") && !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds
}

/// The name in the data of such a kind: a link to the file, a record of the Files app, or the name itself.
pub fn written(kind: &str, data: &[u8]) -> Option<String> {
    if data.starts_with(b"bplist") || data.starts_with(b"<?xml") {
        return listed(&plist::from_bytes(data).ok()?);
    }
    let text = std::str::from_utf8(data).ok()?.trim_end_matches('\0');
    linked(text).or_else(|| (kind.to_lowercase().contains("name") && !text.is_empty()).then(|| text.to_string()))
}

/// The last part of a link to a file.
fn linked(link: &str) -> Option<String> {
    let way = link.strip_prefix("file://")?.trim_end_matches('/');
    // Such a link has only a number.
    if way.contains("/.file/id=") {
        return None;
    }
    let (last, mut bytes) = (way.rsplit('/').next()?.as_bytes(), Vec::new());
    let mut at = 0;
    while at < last.len() {
        let code = last.get(at + 1..at + 3).and_then(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok());
        match code.filter(|_| last[at] == b'%') {
            Some(byte) => (bytes.push(byte), at += 3).1,
            None => (bytes.push(last[at]), at += 1).1,
        }
    }
    String::from_utf8(bytes).ok().filter(|name| !name.is_empty())
}

/// The name in a list, or in objects that iOS has packed with NSKeyedArchiver.
fn listed(value: &Value) -> Option<String> {
    let objects = match value {
        Value::String(text) => return linked(text),
        Value::Array(list) => return list.iter().find_map(listed),
        Value::Dictionary(all) => match all.get("$objects").and_then(Value::as_array) {
            Some(objects) => objects,
            None => return field(value),
        },
        _ => return None,
    };
    // A value is a number in the list of objects, and a text may be packed once more.
    let look = |value: &Value| {
        let value = value.as_uid().and_then(|uid| objects.get(uid.get() as usize)).unwrap_or(value);
        let value = value.as_dictionary().and_then(|text| text.get("NS.string")).unwrap_or(value);
        value.as_string().filter(|text| !text.is_empty() && *text != "$null").map(str::to_string)
    };
    let all = || objects.iter().filter_map(Value::as_dictionary).flat_map(Dictionary::iter);
    let shown = |key: &str| key.to_lowercase().ends_with("displayname");
    all().filter(|(key, _)| is_name(key)).find_map(|(_, value)| look(value))
        .or_else(|| all().filter(|(key, _)| *key == "NS.relative").find_map(|(_, value)| linked(&look(value)?)))
        .or_else(|| all().filter(|(key, _)| shown(key)).find_map(|(_, value)| look(value)))
}

/// The name without its ending, so that Windows takes it. The ending always comes from the contents.
pub fn clean(name: &str, ending: &str) -> Option<String> {
    let known = |other: &str| {
        other.eq_ignore_ascii_case(ending) || KINDS.iter().map(|(_, e)| *e).chain(MORE).any(|e| other.eq_ignore_ascii_case(e))
    };
    let stem = name.rsplit_once('.').filter(|(stem, other)| !stem.is_empty() && known(other)).map_or(name, |(stem, _)| stem);
    let mut clean = String::new();
    for letter in whole(stem).chars() {
        match letter {
            // These turn the direction of the text, and the name would look like another one.
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' => continue,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => clean.push('_'),
            letter if letter.is_control() => clean.push(' '),
            letter => clean.push(letter),
        }
        if clean.encode_utf16().count() >= LONGEST {
            break;
        }
    }
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    let first = clean.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let numbered = |word: &str| first.strip_prefix(word).is_some_and(|rest| rest.chars().count() == 1 && !rest.starts_with('0'));
    let taken = ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str()) || numbered("COM") || numbered("LPT");
    (!clean.is_empty()).then(|| if taken { format!("_{clean}") } else { clean.to_string() })
}

/// Letters such as й come in two parts from the phone, and Windows shows and finds them in one.
fn whole(text: &str) -> String {
    let parts: Vec<u16> = text.encode_utf16().collect();
    if parts.is_empty() {
        return String::new();
    }
    let mut one = vec![0; parts.len() * 3 + 16];
    let size = unsafe { NormalizeString(NormalizationC, &parts, Some(&mut one)) };
    if size > 0 { String::from_utf16_lossy(&one[..size as usize]) } else { text.to_string() }
}
