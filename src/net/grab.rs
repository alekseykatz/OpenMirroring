//! Files from the phone: whatever the app on its screen copies, in full and unchanged.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use idevice::core_device::{
    DataInclusionPolicy, GENERAL_PASTEBOARD, PasteboardItem, PasteboardServiceClient, PasteboardSnapshot,
};
use idevice::xpc::XPCObject;
use plist::Value;
use tokio::time::{Instant, sleep};
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::clipboard::{Clipboard, inline};
use super::core::{Service, dict, text};
use super::phone::Wire;
use super::session::Event;
use super::{Fail, Res, names, within};

const SERVICE: &str = "com.apple.coredevice.pasteboardservice";

/// The kinds of data and the endings of their files. When there are several, the upper one is taken.
pub(super) const KINDS: [(&str, &str); 36] = [
    ("public.jpeg", "jpg"), ("public.png", "png"), ("com.compuserve.gif", "gif"), ("org.webmproject.webp", "webp"),
    ("public.heic", "heic"), ("public.heif", "heif"), ("public.tiff", "tif"), ("com.adobe.raw-image", "dng"),
    ("public.mpeg-4", "mp4"), ("com.apple.quicktime-movie", "mov"), ("com.apple.m4v-video", "m4v"),
    ("com.adobe.pdf", "pdf"), ("org.openxmlformats.wordprocessingml.document", "docx"),
    ("org.openxmlformats.spreadsheetml.sheet", "xlsx"), ("org.openxmlformats.presentationml.presentation", "pptx"),
    ("public.zip-archive", "zip"), ("com.pkware.zip-archive", "zip"), ("public.mp3", "mp3"),
    ("com.apple.m4a-audio", "m4a"), ("com.microsoft.waveform-audio", "wav"), ("public.mpeg-4-audio", "m4a"),
    ("public.aac-audio", "aac"), ("org.xiph.flac", "flac"), ("public.aiff-audio", "aif"), ("com.microsoft.bmp", "bmp"),
    ("public.svg-image", "svg"), ("com.microsoft.word.doc", "doc"), ("com.microsoft.excel.xls", "xls"),
    ("com.microsoft.powerpoint.ppt", "ppt"), ("org.idpf.epub-container", "epub"), ("com.rarlab.rar-archive", "rar"),
    ("org.7-zip.7-zip-archive", "7z"), ("com.apple.itunes.ipa", "ipa"), ("public.json", "json"),
    ("public.comma-separated-values-text", "csv"), ("public.utf8-plain-text", "txt"),
];
const FILMS: [&str; 3] = ["mp4", "mov", "m4v"];
/// Alone they are no files but something to look at or to read.
const PICTURES: [&str; 9] = ["jpg", "png", "gif", "webp", "heic", "heif", "tif", "dng", "bmp"];
const WORDS: [&str; 3] = ["txt", "json", "csv"];
const MOST: usize = 100;
/// From this size on the user wants to know how far it is.
const LARGE: usize = 2 << 20;
/// A long film takes its time, in seconds.
const LONG: f64 = 600.0;

/// What was copied, and the connection that can fetch it.
pub type Copied = (PasteboardServiceClient<Wire>, PasteboardSnapshot);

/// The ending inside the kind that iOS makes up for files it does not know: "dyn.a" and five bits in every letter.
fn made_up(kind: &str) -> Option<String> {
    let (mut bits, mut count, mut text) = (0u32, 0, String::new());
    for letter in kind.strip_prefix("dyn.a")?.bytes() {
        let value = b"abcdefghkmnpqrstuvwxyz0123456789".iter().position(|c| *c == letter)?;
        (bits, count) = (bits << 5 | value as u32, count + 5);
        if count >= 8 {
            count -= 8;
            text.push((bits >> count & 0xFF) as u8 as char);
        }
    }
    let ending = text.split(':').find_map(|part| part.strip_prefix("1="))?;
    let fits = (1..=8).contains(&ending.len()) && ending.bytes().all(|c| c.is_ascii_alphanumeric());
    fits.then(|| ending.to_ascii_lowercase())
}

/// What to take of one copied thing. Its first kind says what it is: a film brings a picture along, too.
fn best<'a>(kinds: &[&'a str]) -> Option<(&'a str, String)> {
    if let Some(ending) = kinds.first().and_then(|kind| made_up(kind)) {
        return Some((kinds[0], ending));
    }
    let known = |kind: &str| KINDS.iter().find(|(name, _)| *name == kind).map(|(_, ending)| *ending);
    // Many programs of Windows cannot open HEIC, so its JPEG goes first.
    let first = kinds.first().and_then(|kind| Some((*kind, known(kind)?))).filter(|(_, e)| !matches!(*e, "heic" | "heif"));
    let best = first.or_else(|| KINDS.iter().find_map(|(name, ending)| Some((*kinds.iter().find(|k| *k == name)?, *ending))));
    best.map(|(kind, ending)| (kind, ending.to_string()))
}

/// Everything worth asking for, the best first. A film may be there in two forms, and only one of them is handed over.
fn forms(kinds: &[&str]) -> Vec<(String, String)> {
    let Some((first, ending)) = best(kinds) else { return Vec::new() };
    let film = FILMS.contains(&ending.as_str());
    let more = KINDS.iter().filter(|(kind, ending)| film && *kind != first && FILMS.contains(ending) && kinds.contains(kind));
    let more = more.map(|(kind, ending)| (kind.to_string(), ending.to_string())).collect::<Vec<_>>();
    std::iter::once((first.to_string(), ending)).chain(more).collect()
}

fn is_film(item: &PasteboardItem) -> bool {
    best(&kinds(item)).is_some_and(|(_, ending)| FILMS.contains(&ending.as_str()))
}

/// Whether a film was copied. Photos may still be preparing it.
pub fn film(snapshot: &PasteboardSnapshot) -> bool {
    snapshot.items.iter().any(is_film)
}

/// Whether files were copied: a film, a document, or several of them or of photos at once. One photo alone is a picture
/// for Windows and not a file.
pub fn files(snapshot: &PasteboardSnapshot) -> bool {
    let several = snapshot.items.len() > 1;
    let file = |item: &PasteboardItem| {
        let kinds = kinds(item);
        let Some((kind, ending)) = best(&kinds) else { return false };
        // The app Files says so itself.
        let own = kinds.iter().map(|kind| kind.to_lowercase()).any(|kind| kind.contains("fpitem") || kind.contains("documentmanager"));
        let words = kinds.contains(&"public.utf8-plain-text") || WORDS.contains(&ending.as_str());
        let picture = PICTURES.contains(&ending.as_str());
        // Behind a text there may be a document as well, but a photo brings its JPEG along.
        is_film(item) || (several || !picture) && (own || !words && (picture || kind == kinds[0]))
    };
    !snapshot.items.is_empty() && snapshot.items.iter().all(file)
}

/// The name of whoever reports an error. It looks like "com.apple.something".
fn plain(name: &str) -> bool {
    name.len() < 80 && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

/// The content in an answer of the phone.
fn content(reply: &Value) -> Option<&[u8]> {
    match reply {
        Value::Data(data) => (!data.is_empty()).then_some(data),
        Value::Dictionary(d) => content(d.get("data")?),
        _ => None,
    }
}

/// The size of a file that the answer announces: it comes on a stream of its own.
fn announced(reply: &Value) -> Option<usize> {
    let d = reply.as_dictionary()?;
    if d.contains_key("msg_id") {
        let size = d.get("data")?.as_dictionary()?.get("s")?;
        let size = size.as_unsigned_integer().or(size.as_signed_integer().map(|v| v as u64))?;
        return (size > 0).then_some(size as usize);
    }
    d.values().find_map(announced)
}

/// What an answer consists of, for the log: names of fields and numbers, never the content or the name of a file.
fn outline(reply: &Value) -> String {
    match reply {
        Value::Dictionary(d) => {
            let parts: Vec<_> = d.iter().map(|(key, value)| match value {
                Value::String(name) if key == "domain" && plain(name) => format!("{key}: {name}"),
                _ => format!("{key}: {}", outline(value)),
            }).collect();
            format!("{{{}}}", parts.join(", "))
        }
        Value::Array(list) => format!("[{}]", list.iter().map(outline).collect::<Vec<_>>().join(", ")),
        Value::Integer(number) => number.to_string(),
        Value::String(text) if text.ends_with("ErrorDomain") && !text.contains(['/', ' ']) => text.clone(),
        Value::String(text) if text.is_empty() => "nothing".into(),
        Value::Data(data) => format!("{} bytes", data.len()),
        _ => "...".into(),
    }
}

pub(super) fn kinds(item: &PasteboardItem) -> Vec<&str> {
    let more = item.data.iter().map(|entry| entry.uti.as_str());
    item.types.iter().map(String::as_str).chain(more).collect()
}

/// A free name such as "iPhone 2026-12-23 05.20.11.jpg", as long as nobody knows a better one.
pub fn name(folder: &Path, ending: &str) -> PathBuf {
    let t = unsafe { GetLocalTime() };
    let stem = format!("iPhone {:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    free(folder, &stem, ending)
}

fn resolve(index: usize, kind: &str) -> XPCObject {
    dict([
        ("command", text("RESOLVE")),
        ("pasteboardName", text(GENERAL_PASTEBOARD)),
        ("itemIndex", XPCObject::Int64(index as i64)),
        ("type", text(kind)),
    ])
}

/// The first name that is not taken yet.
pub fn free(folder: &Path, stem: &str, ending: &str) -> PathBuf {
    let first = folder.join(format!("{stem}.{ending}"));
    let more = (2..).map(|i| folder.join(format!("{stem} ({i}).{ending}")));
    std::iter::once(first).chain(more).find(|path| !path.exists()).expect("the numbers do not end")
}

impl Clipboard {
    /// How often the clipboard has changed so far.
    pub async fn changes(&self) -> Option<i64> {
        within(2.0, async {
            let mut client: PasteboardServiceClient<Wire> = self.phone.client().await?;
            Ok(client.get_with_policy(GENERAL_PASTEBOARD, DataInclusionPolicy::AllPromised).await?.change_count)
        }).await.ok().flatten()
    }

    /// Waits for the copy that was asked for. None when nothing was copied.
    pub async fn changed(&self, before: Option<i64>, wait: Duration) -> Res<Option<Copied>> {
        if before.is_none() {
            return Ok(None);
        }
        let deadline = Instant::now() + wait;
        let mut client: PasteboardServiceClient<Wire> = within(4.0, self.phone.client()).await?;
        loop {
            let snapshot = within(8.0, async {
                Ok(client.get_with_policy(GENERAL_PASTEBOARD, DataInclusionPolicy::AllPromised).await?)
            }).await;
            match snapshot {
                Ok(snapshot) if snapshot.change_count.is_some() && snapshot.change_count != before => {
                    return Ok(Some((client, snapshot)));
                }
                Ok(_) => {}
                // While the phone prepares a film it may not answer, and a late answer must not be taken for the next.
                Err(_) if Instant::now() < deadline => client = within(6.0, self.phone.client()).await?,
                Err(fail) => return Err(fail),
            }
            if Instant::now() > deadline {
                return Ok(None);
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    /// Fetches everything that was copied into this folder, and calls it as the phone does. A film that is not ready yet
    /// is asked for again until the patience is over.
    pub async fn save(&self, copied: Copied, folder: &Path, patience: Duration) -> Res<Vec<PathBuf>> {
        // Both at once, because Photos may drop a film that is not taken soon.
        let names = self.names(copied.1.change_count);
        let contents = self.contents(copied, folder, patience);
        tokio::pin!(names, contents);
        let mut told = None;
        let files = loop {
            tokio::select! {
                files = &mut contents => break files?,
                names = &mut names, if told.is_none() => told = Some(names),
            }
        };
        if told.is_none() && !files.is_empty() {
            // A phone that is busy with a film may not answer for long, and the file is here already.
            told = tokio::time::timeout(Duration::from_millis(1500), names).await.ok();
        }
        let names = told.unwrap_or(Ok(Vec::new())).unwrap_or_else(|fail| {
            crate::log!("grab", "no names: {}", fail.short());
            Vec::new()
        });
        Ok(files.into_iter().map(|(place, path)| {
            let ending = path.extension().unwrap_or_default().to_string_lossy().into_owned();
            let better = names.get(place).and_then(Option::as_ref).and_then(|name| names::clean(name, &ending));
            let better = better.map(|stem| free(folder, &stem, &ending)).filter(|better| std::fs::rename(&path, better).is_ok());
            better.unwrap_or(path)
        }).collect())
    }

    /// What the phone calls the copied things, as far as it says so. On a connection of its own, so that a late answer
    /// is never taken for a file.
    async fn names(&self, change: Option<i64>) -> Res<Vec<Option<String>>> {
        let mut service = within(3.0, Service::open(&self.phone, SERVICE)).await?;
        let policy = dict([("allPromised", dict([]))]);
        let list = dict([("command", text("PULL")), ("pasteboardName", text(GENERAL_PASTEBOARD)), ("dataPolicy", policy)]);
        let list = within(3.0, service.plain(list)).await?;
        let (items, now) = names::items(&list);
        // Something else was copied in the meantime.
        if now != change {
            return Ok(Vec::new());
        }
        let (deadline, mut found, mut told) = (Instant::now() + Duration::from_secs(3), Vec::new(), "nothing");
        for (index, item) in items.iter().enumerate().take(MOST) {
            let mut name = names::field(item);
            if name.is_some() {
                told = "a field";
            }
            for kind in names::kinds(item) {
                if name.is_some() || Instant::now() > deadline {
                    break;
                }
                let here = item.as_dictionary().and_then(|item| item.get("data")?.as_dictionary()?.get(kind));
                name = here.and_then(content).and_then(|data| names::written(kind, data));
                if name.is_none() {
                    match within(2.0, service.plain(resolve(index, kind))).await {
                        Ok(reply) => name = content(&reply).and_then(|data| names::written(kind, data)),
                        // The next answer could belong to this question.
                        Err(_) => return Ok(found),
                    }
                }
                if name.is_some() {
                    told = kind;
                }
            }
            found.push(name);
        }
        crate::log!("grab", "names: {} of {}, told by {told}", found.iter().flatten().count(), items.len());
        // How this phone describes a file, without the name and the contents.
        if let Some(item) = items.first().filter(|_| told == "nothing") {
            crate::log!("grab", "the copied thing: {}", outline(item));
        }
        Ok(found)
    }

    async fn contents(&self, (mut client, mut snapshot): Copied, folder: &Path, patience: Duration) -> Res<Vec<(usize, PathBuf)>> {
        std::fs::create_dir_all(folder)?;
        let begun = Instant::now();
        let deadline = begun + patience;
        let (mut files, count, mut tries) = (Vec::new(), snapshot.items.len(), 0);
        'items: for place in 0..count.min(MOST) {
            let mut first = true;
            loop {
                let item = &snapshot.items[place];
                let last = !is_film(item) || Instant::now() >= deadline;
                tries += 1;
                match self.save_one(&mut client, item, folder, (first, last), (place, count.min(MOST))).await {
                    Ok(Some(path)) => {
                        files.push((place, path));
                        break;
                    }
                    Ok(None) if last => break,
                    Ok(None) if first => (self.events)(Event::Preparing(true)),
                    Ok(None) => {}
                    Err(fail) if last => return Err(fail),
                    Err(fail) => {
                        // Photos puts the film there anew when it is ready, and then the one before is gone.
                        crate::log!("grab", "once more: {}", fail.short());
                        client = within(6.0, self.phone.client()).await?;
                    }
                }
                first = false;
                sleep(Duration::from_millis(400)).await;
                let again = within(8.0, async {
                    Ok(client.get_with_policy(GENERAL_PASTEBOARD, DataInclusionPolicy::AllPromised).await?)
                }).await;
                match again {
                    Ok(again) if again.items.len() == count && is_film(&again.items[place]) => snapshot = again,
                    // Something else was copied in the meantime.
                    Ok(_) => break 'items,
                    // The answer could still come, so this connection is of no use any more.
                    Err(_) => client = within(6.0, self.phone.client()).await?,
                }
            }
        }
        crate::log!("grab", "{} of {count} saved after {} ms, {tries} tries", files.len(), begun.elapsed().as_millis());
        Ok(files)
    }

    /// `tell`: the answer of the phone is worth a line in the log. `last`: there will be no other try.
    async fn save_one(&self, client: &mut PasteboardServiceClient<Wire>, item: &PasteboardItem, folder: &Path,
        (tell, last): (bool, bool), turn: (usize, usize)) -> Res<Option<PathBuf>> {
        let forms = forms(&kinds(item));
        if forms.is_empty() {
            crate::log!("grab", "unknown kinds: {}", kinds(item).join(" "));
        }
        let keep = |data: &[u8], ending: &str| -> Res<Option<PathBuf>> {
            let path = name(folder, ending);
            std::fs::write(&path, data)?;
            Ok(Some(path))
        };
        for (kind, ending) in &forms {
            if let Some(data) = inline(item, kind) {
                return keep(data, ending);
            }
            let reply = within(LONG, async {
                Ok(client.resolve_raw(GENERAL_PASTEBOARD, item.index as i64, kind).await?)
            }).await?;
            if let Some(data) = content(&reply) {
                return keep(data, ending);
            }
            if tell {
                crate::log!("grab", "{kind}: {}", outline(&reply));
            }
            if announced(&reply).is_some()
                && let Some(path) = self.save_stream(item.index, kind, ending, folder, turn).await?
            {
                return Ok(Some(path));
            }
        }
        if !is_film(item) || !last {
            return Ok(None);
        }
        // What is not handed over by itself may come along with the list. That keeps the phone busy for seconds.
        let list = within(LONG, async {
            Ok(client.get_with_policy(GENERAL_PASTEBOARD, DataInclusionPolicy::PromiseSecondary).await?)
        }).await?;
        let found = list.items.get(item.index)
            .and_then(|item| forms.iter().find_map(|(kind, ending)| Some((inline(item, kind)?, ending))));
        match found {
            Some((data, ending)) => {
                crate::log!("grab", "it came with the list");
                keep(data, ending)
            }
            None => Ok(None),
        }
    }

    /// Tells how much is there: this one is the first of `count` or a later one, and so much of it has come.
    pub(super) fn tell(&self, (place, count): (usize, usize), done: usize, size: usize) {
        if size >= LARGE {
            let share = (place as f64 + (done as f64 / size as f64).min(1.0)) / count.max(1) as f64;
            // The last step is only done when the phone has answered.
            let percent = ((share * 100.0) as u32).min(99);
            if self.percent.swap(percent, Relaxed) != percent {
                (self.events)(Event::Share(percent));
            }
        }
    }

    /// Asks once more on a connection of its own, where the stream with the file can be read.
    async fn save_stream(&self, index: usize, kind: &str, ending: &str, folder: &Path, turn: (usize, usize)) -> Res<Option<PathBuf>> {
        let mut service = within(6.0, Service::open(&self.phone, SERVICE)).await?;
        let reply = within(LONG, service.plain(resolve(index, kind))).await?;
        let Some(size) = announced(&reply) else { return Ok(None) };
        let path = name(folder, ending);
        // A file that is not complete must not look like a film.
        let part = path.with_extension("part");
        let mut file = std::fs::File::create(&part)?;
        let mut written = 0;
        within(LONG, service.file(size, |chunk| {
            written += chunk.len();
            self.tell(turn, written, size);
            file.write_all(chunk)
        })).await?;
        drop(file);
        crate::log!("grab", "a stream of {} KB, {} KB are here", size >> 10, written >> 10);
        if written != size {
            let _ = std::fs::remove_file(&part);
            return Err(Fail::Link(-983, "the file is not complete".into()));
        }
        std::fs::rename(&part, &path)?;
        Ok(Some(path))
    }

    /// While this is on, nothing copied on the phone goes to Windows by itself.
    pub fn hush(&self, quiet: bool) {
        self.quiet.store(quiet, Relaxed);
        if quiet {
            self.stop();
        }
    }
}
