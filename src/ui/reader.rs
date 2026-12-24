//! Reads the words on the phone's screen with the text recognition of Windows: to copy them, and to press an entry of
//! a menu there.
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::core::Result;

use super::paint::Rect;
use crate::board::Pixels;

/// "Copy" in the languages that this program speaks, as iOS writes it.
pub const COPY: [&str; 3] = ["Copy", "Скопировать", "Копировать"];

/// What stands between the buttons at the bottom of Photos while something is selected there.
pub const SELECTED: [&str; 5] = ["Selected", "Выбранные", "выбранные", "Выбрано", "выбрано"];

/// How well a line fits, and which of its words it is. An entry of its own is better than a part of a longer line.
fn rate(line: &[String], wanted: &[&str]) -> Option<(u8, usize)> {
    let plain = |word: &String| word.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
    let place = line.iter().position(|word| wanted.contains(&plain(word).as_str()))?;
    Some((if line.len() == 1 { 3 } else if place == 0 { 2 } else { 1 }, place))
}

fn halved(p: &Pixels) -> Pixels {
    let (w, h) = (p.width as usize / 2, p.height as usize / 2);
    let at = |x: usize, y: usize, c: usize| p.data[(y * p.width as usize + x) * 4 + c] as u32;
    let data = (0..h * w * 4).map(|i| {
        let (x, y, c) = (i / 4 % w * 2, i / 4 / w * 2, i % 4);
        ((at(x, y, c) + at(x + 1, y, c) + at(x, y + 1, c) + at(x + 1, y + 1, c)) / 4) as u8
    }).collect();
    Pixels { width: w as u32, height: h as u32, data }
}

const ROOM: usize = 24;

/// This part of the picture, in shares of its size, with some room around it: words at the very edge are not read.
pub fn part(p: &Pixels, area: Rect) -> Pixels {
    let (wide, high) = (p.width as usize, p.height as usize);
    let end = |from: usize, share: f32, all: usize| ((share * all as f32).round() as usize).clamp(from + 1, all);
    let (x, y) = (((area.x * wide as f32) as usize).min(wide - 1), ((area.y * high as f32) as usize).min(high - 1));
    let (right, bottom) = (end(x, area.right(), wide), end(y, area.bottom(), high));
    let (w, h) = (right - x + 2 * ROOM, bottom - y + 2 * ROOM);
    let mut data = Vec::with_capacity(w * h * 4);
    for row in 0..h {
        for column in 0..w {
            // The room has the colour of the nearest point.
            let from = ((y + row).saturating_sub(ROOM).clamp(y, bottom - 1), (x + column).saturating_sub(ROOM).clamp(x, right - 1));
            let i = (from.0 * wide + from.1) * 4;
            data.extend_from_slice(&p.data[i..i + 4]);
        }
    }
    Pixels { width: w as u32, height: h as u32, data }
}

/// Every text is read on a thread of its own. When the last of them ended, Windows would unload the recognition, while
/// this program still has the way to it: the next text would end the program. So it stays loaded.
fn keep_loaded() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = unsafe { CoIncrementMTAUsage() };
    });
}

fn bitmap(p: &Pixels) -> Result<SoftwareBitmap> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(&p.data)?;
    SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, p.width as i32, p.height as i32)
}

/// How much of a text looks like words. A language that is not the right one gives a jumble of letters, digits and
/// signs, with capitals in the middle. Between equals the text in one alphabet is better.
fn sense(text: &str) -> (i32, i32) {
    let script = |c: char| if c.is_ascii_alphabetic() { 1 } else if ('\u{400}'..='\u{4FF}').contains(&c) { 2 } else { 3 };
    let of = |kind| text.chars().filter(|c| c.is_alphabetic() && script(*c) == kind).count() as i32;
    let words = text.split_whitespace().map(|word| {
        let word: Vec<char> = word.trim_matches(|c: char| !c.is_alphanumeric()).chars().collect();
        let odd = word.windows(2).any(|w| {
            w[0].is_lowercase() && w[1].is_uppercase() || w[0].is_alphabetic() && w[1].is_numeric()
                || w[0].is_numeric() && w[1].is_alphabetic()
                || w[0].is_alphabetic() && w[1].is_alphabetic() && script(w[0]) != script(w[1])
        }) || word.iter().any(|c| !c.is_alphanumeric() && !"-'\u{2019}.,:/@_&+%".contains(*c));
        let letters = word.iter().filter(|c| c.is_alphabetic()).count() as i32;
        if odd { -letters } else { letters }
    }).sum();
    (words, -of(1).min(of(2)))
}

/// Reads everything, line by line. None when Windows cannot read any language. Takes a while, and COM has to be there
/// for the thread.
pub fn text(p: &Pixels) -> Result<Option<String>> {
    keep_loaded();
    let small;
    let p = if p.width.max(p.height) > OcrEngine::MaxImageDimension()? { small = halved(p); &small } else { p };
    let bitmap = bitmap(p)?;
    let mut best: Option<((i32, i32), String)> = None;
    for language in OcrEngine::AvailableRecognizerLanguages()? {
        let seen = OcrEngine::TryCreateFromLanguage(&language)?.RecognizeAsync(&bitmap)?.join()?;
        let lines = seen.Lines()?.into_iter().map(|line| Ok(line.Text()?.to_string())).collect::<Result<Vec<_>>>()?;
        let text = lines.join("\r\n");
        if best.as_ref().is_none_or(|(most, _)| sense(&text) > *most) {
            best = Some((sense(&text), text));
        }
    }
    Ok(best.map(|(_, text)| text))
}

/// Finds one of these words and returns its middle in shares of the width and the height. Takes a while, and COM has
/// to be there for the thread.
pub fn find(p: &Pixels, wanted: &[&str]) -> Result<Option<(f64, f64)>> {
    keep_loaded();
    let small;
    let p = if p.width.max(p.height) > OcrEngine::MaxImageDimension()? { small = halved(p); &small } else { p };
    let bitmap = bitmap(p)?;
    let languages: Vec<Language> = OcrEngine::AvailableRecognizerLanguages()?.into_iter()
        .filter(|l| l.LanguageTag().is_ok_and(|tag| ["en", "ru"].iter().any(|l| tag.to_string().starts_with(l)))).collect();
    let mut best: Option<(u8, (f64, f64))> = None;
    // All at the same time, and the others are not waited for when an entry of its own is found.
    let jobs = languages.iter().map(|language| OcrEngine::TryCreateFromLanguage(language)?.RecognizeAsync(&bitmap)).collect::<Result<Vec<_>>>()?;
    for job in jobs {
        if best.is_some_and(|(rate, _)| rate == 3) {
            break;
        }
        let seen = job.join()?;
        for line in seen.Lines()? {
            let words: Vec<_> = line.Words()?.into_iter().collect();
            let texts: Vec<String> = words.iter().map(|w| w.Text().unwrap_or_default().to_string()).collect();
            let Some((rate, place)) = rate(&texts, wanted) else { continue };
            if best.is_none_or(|(most, _)| rate > most) {
                let r = words[place].BoundingRect()?;
                let middle = ((r.X + r.Width / 2.0) as f64 / p.width as f64, (r.Y + r.Height / 2.0) as f64 / p.height as f64);
                best = Some((rate, middle));
            }
        }
    }
    Ok(best.map(|(_, middle)| middle))
}

/// The same for a picture that is only a moment later: first near the place where it was then, which is much faster.
pub fn find_again(p: &Pixels, before: Option<(f64, f64)>, wanted: &[&str]) -> Result<Option<(f64, f64)>> {
    if let Some((_, y)) = before {
        let top = (y as f32 - 0.08).clamp(0.0, 0.84);
        let some = part(p, Rect { x: 0.0, y: top, w: 1.0, h: 0.16 });
        if let Some((x, y)) = find(&some, wanted)? {
            let whole = |share: f64, size: u32, from: usize, all: u32| (share * size as f64 - ROOM as f64 + from as f64) / all as f64;
            let from = (top * p.height as f32) as usize;
            return Ok(Some((whole(x, some.width, 0, p.width), whole(y, some.height, from, p.height))));
        }
    }
    find(p, wanted)
}
