//! The clipboard of the iPhone. What is copied on one side comes to the other by itself.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use idevice::core_device::{
    DataInclusionPolicy, GENERAL_PASTEBOARD, PasteboardItem, PasteboardPayload, PasteboardServiceClient,
    PasteboardSnapshot, UTI_PNG,
};
use idevice::notification_proxy::NotificationProxyClient;
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep};

use super::grab::{self, Copied, KINDS, kinds};
use super::phone::{Phone, Wire};
use super::session::{Event, Events};
use super::{Fail, Res, within};

const CHANGED: &str = "com.apple.pasteboard.notify.changed";
/// Links count as text.
const TEXTS: [&str; 4] = ["public.utf8-plain-text", "public.plain-text", "public.text", "public.url"];
/// The best first: not every Windows can open HEIC.
const IMAGES: [&str; 6] = ["public.png", "public.jpeg", "public.heic", "public.tiff", "com.compuserve.gif",
    "org.webmproject.webp"];
/// These bring a small picture along, which is not what was copied.
const FILES: [&str; 11] = ["mp4", "mov", "m4v", "pdf", "docx", "xlsx", "pptx", "zip", "mp3", "m4a", "wav"];
const ECHO: Duration = Duration::from_secs(3);
/// Photos may put the same there once more, so long after it was taken with the mouse.
const TWICE: Duration = Duration::from_secs(15);
/// Photos prepares a film before it hands it over, a long one for longer.
pub(super) const PREPARING: Duration = Duration::from_secs(120);
#[derive(Debug, Clone, PartialEq)]
pub enum Clip {
    Text(String),
    /// An encoded picture, PNG when it goes to the phone.
    Image(Vec<u8>),
}

/// Changes of the phone's clipboard, by its own count.
#[derive(Default)]
struct Marks {
    /// The last one that was looked at.
    seen: Option<i64>,
    /// The last one that comes from this computer.
    ours: Option<i64>,
}

pub struct Clipboard {
    pub(super) phone: Phone,
    pub(super) events: Events,
    /// The percent that were told last.
    pub(super) percent: AtomicU32,
    /// A file is being taken: what is copied for that stays out of the clipboard of Windows.
    pub(super) quiet: AtomicBool,
    /// What this computer has sent last: the phone reports it back as a change.
    sent: Mutex<Option<(Clip, Instant)>>,
    marks: Mutex<Marks>,
    /// Held while something is put there, so that it is not taken for something new.
    turn: tokio::sync::Mutex<()>,
    /// Files on their way to the clipboard of Windows, and when some were taken with the mouse.
    files: Mutex<Option<AbortHandle>>,
    taken: Mutex<Option<Instant>>,
}

/// Where the last files that were copied lie for as long as somebody may paste them.
pub fn folder() -> PathBuf {
    crate::paths::data_dir().join("clipboard")
}

pub(super) fn inline<'a>(item: &'a PasteboardItem, kind: &str) -> Option<&'a [u8]> {
    item.data.iter().find(|entry| entry.uti == kind).and_then(|entry| match &entry.payload {
        PasteboardPayload::Inline(data) if !data.is_empty() => Some(data.as_slice()),
        _ => None,
    })
}

/// The forms worth taking, in the order to try them. A text goes before a picture.
fn wanted(snapshot: &PasteboardSnapshot) -> Vec<(&PasteboardItem, &'static str)> {
    let file = |item: &PasteboardItem| kinds(item).first()
        .is_some_and(|first| KINDS.iter().any(|(kind, ending)| kind == first && FILES.contains(ending)));
    TEXTS.iter().chain(&IMAGES).filter_map(|kind| {
        let item = snapshot.items.iter().find(|item| !file(item) && kinds(item).contains(kind))?;
        Some((item, *kind))
    }).collect()
}

fn clip(kind: &str, data: &[u8]) -> Option<Clip> {
    if IMAGES.contains(&kind) {
        return (!data.is_empty()).then(|| Clip::Image(data.to_vec()));
    }
    let text = if data.starts_with(b"bplist") {
        // A link may come as a list: the address first.
        let value = plist::Value::from_reader(std::io::Cursor::new(data)).ok()?;
        value.as_string().or_else(|| value.as_array()?.first()?.as_string())?.to_string()
    } else {
        std::str::from_utf8(data).ok()?.to_string()
    };
    // Next to a picture there may be a text of a single placeholder.
    let empty = text.trim_matches(|c: char| c == '\u{FFFC}' || c.is_whitespace()).is_empty();
    (!empty).then_some(Clip::Text(text))
}

/// What came along with the list itself.
fn content(snapshot: &PasteboardSnapshot) -> Option<Clip> {
    wanted(snapshot).into_iter().find_map(|(item, kind)| clip(kind, inline(item, kind)?))
}

impl Clipboard {
    pub fn new(phone: Phone, events: Events) -> Self {
        Clipboard {
            phone, events, percent: AtomicU32::new(0), quiet: AtomicBool::new(false), sent: Mutex::default(), marks: Mutex::default(), turn: Default::default(),
            files: Mutex::default(), taken: Mutex::default(),
        }
    }

    /// Fetches the one form that is needed. All forms at once can block the phone for a minute.
    async fn fetch(client: &mut PasteboardServiceClient<Wire>, snapshot: &PasteboardSnapshot) -> Res<Option<Clip>> {
        let forms = wanted(snapshot);
        for (item, kind) in &forms {
            let data = match inline(item, kind) {
                Some(data) => Some(data.to_vec()),
                None => client.resolve(GENERAL_PASTEBOARD, item.index as i64, kind).await?,
            };
            if let Some(clip) = data.and_then(|data| clip(kind, &data)) {
                return Ok(Some(clip));
            }
        }
        if forms.is_empty() {
            return Ok(None);
        }
        Ok(content(&client.get_with_policy(GENERAL_PASTEBOARD, DataInclusionPolicy::PromiseSecondary).await?))
    }

    pub async fn read(&self) -> Res<Option<Clip>> {
        within(18.0, async {
            let mut client: PasteboardServiceClient<Wire> = self.phone.client().await?;
            let snapshot = client.get_with_policy(GENERAL_PASTEBOARD, DataInclusionPolicy::AllPromised).await?;
            Self::fetch(&mut client, &snapshot).await
        }).await
    }

    pub async fn write(&self, clip: &Clip) -> Res<()> {
        let _turn = self.turn.lock().await;
        self.note(clip);
        within(15.0, async {
            let mut client: PasteboardServiceClient<Wire> = self.phone.client().await?;
            match clip {
                Clip::Text(text) => client.set_text(text, GENERAL_PASTEBOARD).await?,
                Clip::Image(data) => client.set_image(data, UTI_PNG, GENERAL_PASTEBOARD).await?,
            }
            Ok(())
        }).await?;
        self.mine(self.changes().await);
        self.note(clip);
        Ok(())
    }

    fn note(&self, clip: &Clip) {
        *self.sent.lock().unwrap() = Some((clip.clone(), Instant::now()));
    }

    fn echo(&self, clip: &Clip) -> bool {
        self.sent.lock().unwrap().as_ref().is_some_and(|(sent, at)| sent == clip && at.elapsed() < ECHO)
    }

    /// This change comes from here, so it does not go back to Windows.
    pub(super) fn mine(&self, count: Option<i64>) {
        if count.is_some() {
            self.marks.lock().unwrap().ours = count;
        }
    }

    /// Whether this change was copied on the phone since the last look. The first look only remembers what is there.
    fn is_new(&self, count: Option<i64>) -> bool {
        let mut marks = self.marks.lock().unwrap();
        if marks.seen.is_none() {
            marks.seen = count;
            return false;
        }
        count.is_none() || count != marks.seen && count != marks.ours
    }

    /// Files were taken with the mouse.
    pub(super) fn took(&self) {
        *self.taken.lock().unwrap() = Some(Instant::now());
    }

    pub(super) fn stop(&self) {
        if let Some(files) = self.files.lock().unwrap().take().filter(|files| !files.is_finished()) {
            files.abort();
            (self.events)(Event::Copying(false));
        }
    }

    /// Fetches the files that were copied, while the phone can be used. The Copying and the Files event tell of it.
    fn bring(self: &Arc<Self>, copied: Copied) {
        self.stop();
        let (clipboard, events) = (self.clone(), self.events.clone());
        events(Event::Copying(true));
        let task = tokio::spawn(async move {
            let files = clipboard.save(copied, &folder(), PREPARING).await;
            if let Err(fail) = &files {
                crate::log!("clipboard", "{}", fail.short());
            }
            events(Event::Files(files.unwrap_or_default()));
        });
        *self.files.lock().unwrap() = Some(task.abort_handle());
    }

    /// The same because the user wants it now. False when there are no files.
    pub async fn files(self: &Arc<Self>) -> Res<bool> {
        let copied = within(8.0, async {
            let mut client: PasteboardServiceClient<Wire> = self.phone.client().await?;
            let snapshot = client.get_with_policy(GENERAL_PASTEBOARD, DataInclusionPolicy::AllPromised).await?;
            Ok((client, snapshot))
        }).await?;
        let files = grab::files(&copied.1);
        if files {
            self.bring(copied);
        }
        Ok(files)
    }

    /// Reports everything copied on the phone from now on. Returns when the connection breaks; the next call begins
    /// with what was copied in between.
    pub async fn watch(self: &Arc<Self>, copied: impl Fn(Clip) + Send + Sync, ready: impl FnOnce() + Send) -> Res<()> {
        let mut news: NotificationProxyClient = self.phone.client().await?;
        news.observe_notification(CHANGED).await?;
        ready();
        loop {
            match within(20.0, self.look(&copied)).await {
                Err(fail @ Fail::Link(-999, _)) => crate::log!("clipboard", "{}", fail.short()),
                other => other?,
            }
            while news.receive_notification().await? != CHANGED {}
        }
    }

    async fn look(self: &Arc<Self>, copied: &(impl Fn(Clip) + Send + Sync)) -> Res<()> {
        let _turn = self.turn.lock().await;
        if self.quiet.load(Relaxed) {
            return Ok(());
        }
        let mut client: PasteboardServiceClient<Wire> = self.phone.client().await?;
        let snapshot = client.get_with_policy(GENERAL_PASTEBOARD, DataInclusionPolicy::AllPromised).await?;
        if !self.is_new(snapshot.change_count) {
            return Ok(());
        }
        self.stop();
        if grab::files(&snapshot) {
            self.marks.lock().unwrap().seen = snapshot.change_count;
            if self.taken.lock().unwrap().is_none_or(|taken| taken.elapsed() > TWICE) {
                self.bring((client, snapshot));
            }
            return Ok(());
        }
        let clip = Self::fetch(&mut client, &snapshot).await?;
        self.marks.lock().unwrap().seen = snapshot.change_count;
        match clip {
            Some(clip) if !self.echo(&clip) && !self.quiet.load(Relaxed) => copied(clip),
            Some(_) => {}
            None => crate::log!("clipboard", "nothing for Windows in {} items", snapshot.items.len()),
        }
        Ok(())
    }

    /// Puts the clip on the phone and makes sure that it is there.
    pub async fn confirm(&self, clip: &Clip) -> Res<bool> {
        let before = self.changes().await;
        // Usually it is there already, because everything copied here goes to the phone by itself.
        let sent = self.sent.lock().unwrap().as_ref().is_some_and(|(sent, _)| sent == clip);
        if sent && before.is_some() && before == self.marks.lock().unwrap().ours {
            return Ok(true);
        }
        self.write(clip).await?;
        if before.is_some() && self.changes().await.is_some_and(|now| Some(now) != before) {
            return Ok(true);
        }
        for delay in [40, 80, 160, 320, 500] {
            sleep(Duration::from_millis(delay)).await;
            if self.read().await?.as_ref() == Some(clip) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
