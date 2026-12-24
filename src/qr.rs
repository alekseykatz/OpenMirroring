//! Finds a QR code on the screen of the phone and tells what it holds. All of that happens on this computer.
use rqrr::PreparedImage;

use crate::board::Pixels;

#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// A page on the web, and the host it really is on.
    Page { address: String, host: String },
    Wifi { name: String, password: String },
    Text(String),
}

struct Grey {
    wide: usize,
    high: usize,
    data: Vec<u8>,
}

impl Grey {
    fn of(p: &Pixels) -> Grey {
        let light = |p: &[u8]| ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8;
        Grey { wide: p.width as usize, high: p.height as usize, data: p.data.chunks_exact(4).map(light).collect() }
    }

    fn halved(&self) -> Grey {
        let (wide, high) = (self.wide / 2, self.high / 2);
        let at = |x: usize, y: usize| self.data[y * self.wide + x] as u32;
        let data = (0..wide * high).map(|i| {
            let (x, y) = (i % wide * 2, i / wide * 2);
            ((at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1)) / 4) as u8
        }).collect();
        Grey { wide, high, data }
    }

    /// What the largest code holds. `light`: its squares are light on a dark ground.
    fn read(&self, light: bool) -> Option<Vec<u8>> {
        let mut image = PreparedImage::prepare_from_greyscale(self.wide, self.high, |x, y| {
            let value = self.data[y * self.wide + x];
            if light { 255 - value } else { value }
        });
        let mut found: Vec<(i64, Vec<u8>)> = image.detect_grids().iter().filter_map(|grid| {
            let mut bytes = Vec::new();
            grid.decode_to(&mut bytes).ok()?;
            let area = (0..4).map(|i| {
                let (a, b) = (grid.bounds[i], grid.bounds[(i + 1) % 4]);
                a.x as i64 * b.y as i64 - b.x as i64 * a.y as i64
            }).sum::<i64>().abs();
            (!bytes.is_empty()).then_some((area, bytes))
        }).collect();
        found.sort_by_key(|(area, _)| *area);
        found.pop().map(|(_, bytes)| bytes)
    }
}

/// Most codes are UTF-8; some in Russia still have the letters of Windows.
fn text(bytes: Vec<u8>) -> String {
    let text = String::from_utf8(bytes).unwrap_or_else(|wrong| wrong.into_bytes().into_iter().map(|byte| match byte {
        0xC0.. => char::from_u32(0x410 + byte as u32 - 0xC0).unwrap_or(' '),
        0xA8 => 'Ё',
        0xB8 => 'ё',
        _ => byte as char,
    }).collect());
    text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).collect::<String>().trim().to_string()
}

/// Takes a moment. A code that nobody can read must not end the program.
pub fn read(p: &Pixels) -> Option<Found> {
    if p.width < 2 || p.height < 2 || p.data.len() < p.width as usize * p.height as usize * 4 {
        return None;
    }
    let whole = Grey::of(p);
    let half = whole.halved();
    // The smaller picture is faster and has less noise; a very fine code needs the whole one.
    [(&half, false), (&whole, false), (&half, true), (&whole, true)].into_iter().find_map(|(grey, light)| {
        let bytes = std::panic::catch_unwind(|| grey.read(light)).ok().flatten()?;
        Some(text(bytes)).filter(|text| !text.is_empty())
    }).map(sort)
}

/// The host of an address that a browser may open. Everything unusual counts as text, so that nothing else than what is
/// shown can be opened.
fn host(address: &str) -> Option<&str> {
    let start = ["https://", "http://"].iter().find(|start| {
        address.get(..start.len()).is_some_and(|begin| begin.eq_ignore_ascii_case(start))
    })?;
    if address.len() > 2000 || address.chars().any(|c| c.is_whitespace() || c.is_control() || "\"<>\\`".contains(c)) {
        return None;
    }
    let rest = &address[start.len()..];
    let site = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    // Before an @ there is only a name that shall look like another site.
    let site = site.rsplit('@').next()?;
    let name = match site.strip_prefix('[') {
        Some(rest) => &site[..rest.find(']')? + 2],
        None => site.split(':').next()?,
    };
    (!name.is_empty()).then_some(name)
}

/// The fields of "WIFI:S:name;T:WPA;P:password;;".
fn wifi(text: &str) -> Option<Found> {
    let rest = text.get(..5).filter(|start| start.eq_ignore_ascii_case("WIFI:")).map(|_| &text[5..])?;
    let (mut fields, mut field, mut escaped) = (Vec::new(), String::new(), false);
    for c in rest.chars() {
        match c {
            _ if escaped => {
                field.push(c);
                escaped = false;
            }
            '\\' => escaped = true,
            ';' => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    fields.push(field);
    let get = |key: &str| fields.iter().find_map(|field| field.strip_prefix(key)).unwrap_or("").to_string();
    let name = get("S:");
    (!name.is_empty()).then(|| Found::Wifi { name, password: get("P:") })
}

fn sort(text: String) -> Found {
    if let Some(host) = host(&text) {
        let host = host.strip_prefix("www.").unwrap_or(host).to_string();
        return Found::Page { address: text, host };
    }
    wifi(&text).unwrap_or(Found::Text(text))
}
