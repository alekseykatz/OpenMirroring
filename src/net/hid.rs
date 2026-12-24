//! Touches, keys and buttons. One task carries everything out in order, so nothing overtakes anything.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use idevice::core_device::{
    ButtonState, IndigoHidClient, KeyboardUsage, MainKeyboardService, TOUCHSCREEN_STATE_CONTACT,
    TOUCHSCREEN_STATE_RELEASE, TouchscreenContact, UniversalHidServiceClient,
};
use tokio::sync::mpsc::Receiver;
use tokio::sync::{Notify, watch};
use tokio::time::{Instant, sleep};

use super::clipboard::{Clip, Clipboard};
use super::grab::{self, Copied};
use super::language::{self, Heard};
use super::lock;
use super::phone::{Phone, Wire};
use super::session::{Event, Events};
use super::{Fail, Res, within};
use crate::code::Code;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Button {
    Home,
    Lock,
    VolumeUp,
    VolumeDown,
    /// The key of a keyboard that silences.
    Mute,
    /// The switch above the volume keys, up to iPhone 15. Every press moves it to its other place.
    Ring,
    /// It has taken the place of the switch.
    Action,
    Siri,
    /// Shows or hides the keyboard on the screen, as the eject key of a real keyboard does.
    Keyboard,
}

impl Button {
    /// The page and the number in the tables of USB HID.
    fn code(self) -> (u64, u64) {
        match self {
            Button::Home => (0x0C, 0x40),
            Button::Lock => (0x0C, 0x30),
            Button::VolumeUp => (0x0C, 0xE9),
            Button::VolumeDown => (0x0C, 0xEA),
            Button::Mute => (0x0C, 0xE2),
            Button::Siri => (0x0C, 0xCF),
            Button::Keyboard => (0x0C, 0xB8),
            Button::Action => (0x0B, 0x2D),
            Button::Ring => (0x0B, 0x2E),
        }
    }

    /// How long it is held at least. iOS takes a shorter press of the Action button for a mistake.
    fn hold(self) -> Duration {
        if self == Button::Action { Duration::from_secs(1) } else { HOLD }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Press {
    Click,
    Down,
    Up,
}

/// Where the finger goes. It may change until it is sent.
#[derive(Debug, Clone)]
pub struct Place(Arc<AtomicU64>);

const SENT: u64 = u64::MAX;

impl Place {
    pub fn new((x, y): (u16, u16)) -> Place {
        Place(Arc::new(AtomicU64::new((x as u64) << 16 | y as u64)))
    }

    /// False when it was sent already.
    pub fn set(&self, (x, y): (u16, u16)) -> bool {
        let new = (x as u64) << 16 | y as u64;
        self.0.try_update(Relaxed, Relaxed, |old| (old != SENT).then_some(new)).is_ok()
    }

    pub fn take(&self) -> Option<(u16, u16)> {
        let place = self.0.swap(SENT, Relaxed);
        (place != SENT).then_some(((place >> 16) as u16, place as u16))
    }
}

impl PartialEq for Place {
    fn eq(&self, other: &Place) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// The place on the screen, 0 to 65535 in both directions.
    Touch { down: bool, x: u16, y: u16 },
    /// The finger moves there.
    Move(Place),
    /// Two fingers, their places as above.
    Pinch { down: bool, fingers: [(u16, u16); 2] },
    /// All keys that are held now.
    Keys(Vec<u16>),
    Button(Button, Press),
    /// What is typed from now on is meant for this language of Windows.
    Speak(u16),
    Paste(Clip),
    /// Puts something on the phone's clipboard; true when that happens by itself.
    Put(Clip, bool),
    /// Takes what is on the phone's clipboard.
    Take,
    /// Lets the app on the screen copy what it shows and saves that as files in this folder. When there is nothing
    /// to copy, `open` opens the photo under the finger first, and `close` leaves it again.
    Grab { folder: PathBuf, open: Vec<Queued>, close: Vec<Queued> },
    /// The same, but these touches press "Copy" in a menu of the app.
    GrabBy { folder: PathBuf, touches: Vec<Queued> },
    /// Opens the locked phone with its code. `home`: it has a home button. `lit`: somebody has just
    /// lit it. The Entered event follows.
    Unlock { code: Code, home: bool, lit: bool },
    /// Puts these files on the phone's clipboard. The Given event follows.
    Give(Vec<PathBuf>),
}

/// A command and the pause before it.
pub type Queued = (Command, Duration);

const HOLD: Duration = Duration::from_millis(55);
const GAP: Duration = Duration::from_millis(25);
/// Between two moves of the finger. The phone draws 60 or 120 pictures a second, so more would bring nothing.
const MOVE: Duration = Duration::from_millis(4);
const CTRL: u16 = 0xE0;
const CMD: u16 = 0xE3;
const SPACE: u16 = 0x2C;
const C: u16 = 0x06;
const V: u16 = 0x19;
const DELETE: u16 = 0x2A;
const ENTER: u16 = 0x28;
const SHIFT: u16 = 0xE1;
const NOT_GIVEN: &str = "Не удалось отправить. Разблокируйте iPhone и повторите";

#[derive(Default)]
pub struct Flags {
    /// The stream was restarted: open the connections again.
    pub reopen: AtomicBool,
    /// Too many commands were waiting: forget them and release everything.
    pub overflow: AtomicBool,
}

pub struct Worker {
    phone: Phone,
    clipboard: Arc<Clipboard>,
    events: Events,
    flags: Arc<Flags>,
    universal: Option<UniversalHidServiceClient<Wire>>,
    buttons: Option<IndigoHidClient<Wire>>,
    keyboard: Option<MainKeyboardService>,
    heard: watch::Receiver<Heard>,
    /// Whether the phone is locked, when it tells.
    locked: watch::Receiver<Option<bool>>,
    /// Rung when nothing was heard.
    doubt: Arc<Notify>,
    /// How often the phone had told a language when its keyboard was connected. That keyboard has a language of its
    /// own, so what was told before does not count.
    since: u32,
    /// The language the phone shall write in, empty when it does not matter.
    want: String,
    /// The phone does not have that language or no field is open. When the phone has
    /// told something new since then, or its journal was opened again, it is worth another try.
    stuck: Option<(u32, u32)>,
    /// Where the finger is on the screen.
    contact: Option<(u16, u16)>,
    /// The same for two fingers.
    fingers: Option<[(u16, u16); 2]>,
    began: Instant,
    ended: Instant,
    moved: Instant,
    pressed: Vec<(Button, Instant)>,
    /// The switch was moved to silent. That lasts as long as the connection.
    silent: bool,
}

/// How the code goes in, in milliseconds: first as fast as iOS usually takes it, and if that has failed with plenty of time.
struct Pace {
    /// From the lit screen until it can be swiped.
    lit: u64,
    /// The finger stays at the edge first.
    hold: u64,
    step: u64,
    /// Until the field for the code is there.
    slide: u64,
    key: u64,
    /// Until the phone tells that it is unlocked.
    wait: u64,
}

const PACES: [Pace; 2] = [
    Pace { lit: 230, hold: 40, step: 10, slide: 350, key: 16, wait: 600 },
    Pace { lit: 500, hold: 90, step: 16, slide: 600, key: 50, wait: 2500 },
];
/// The same from the press that lights it, when the phone does not tell whether it is lit.
const DARK: u64 = 680;
/// The way up from the lower edge. It has to begin slowly there: iOS puts together what comes within one picture, and a
/// touch that seems to begin further up only scrolls the messages.
const RISE: [u16; 7] = [65200, 63500, 58500, 50500, 41500, 32000, 23200];

/// Whether these keys write something: a letter, a digit or a sign, or Shift, which goes ahead of them.
fn writes(keys: &[u16]) -> bool {
    !keys.iter().any(|k| matches!(k, 0xE0 | 0xE2..=0xE4 | 0xE6 | 0xE7))
        && keys.iter().any(|k| matches!(k, 0x04..=0x27 | 0x2C..=0x38 | 0x64 | 0xE1 | 0xE5))
}

/// Tokio may wake up 16 ms late on Windows, and that could be felt under the finger.
async fn exactly(until: Instant) {
    let left = until.saturating_duration_since(Instant::now());
    if !left.is_zero() {
        let _ = tokio::task::spawn_blocking(move || std::thread::sleep(left)).await;
    }
}

fn millis(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

impl Worker {
    pub fn new(phone: Phone, clipboard: Arc<Clipboard>, events: Events, flags: Arc<Flags>, heard: watch::Receiver<Heard>,
        doubt: Arc<Notify>, locked: watch::Receiver<Option<bool>>) -> Self {
        let long_ago = Instant::now() - Duration::from_secs(1);
        Worker {
            phone, clipboard, events, flags, heard, doubt, locked, universal: None, buttons: None, keyboard: None, contact: None,
            since: 0, want: String::new(), stuck: None,
            fingers: None, began: long_ago, ended: long_ago, moved: long_ago, pressed: Vec::new(),
            silent: false,
        }
    }

    pub async fn run(mut self, mut queue: Receiver<Queued>) {
        // Open the connections now, so that the first touch does not have to wait for them.
        let _ = self.open().await;
        while let Some((command, delay)) = queue.recv().await {
            if self.flags.overflow.swap(false, Relaxed) {
                let mut next = Some(command);
                while let Some(command) = next {
                    match command {
                        Command::Grab { .. } => (self.events)(Event::Grabbed(Vec::new())),
                        Command::Give(_) => (self.events)(Event::Given(Some(NOT_GIVEN))),
                        Command::Unlock { .. } => (self.events)(Event::Entered(None)),
                        _ => {}
                    }
                    next = queue.try_recv().ok().map(|(command, _)| command);
                }
                let _ = within(3.0, self.release()).await;
                (self.events)(Event::Notice("Задержка управления. Повторите жест"));
                continue;
            }
            if !delay.is_zero() {
                sleep(delay).await;
            }
            if self.flags.reopen.swap(false, Relaxed) {
                self.forget();
            }
            let touch = matches!(command, Command::Touch { .. } | Command::Move(_) | Command::Pinch { .. });
            let grab = matches!(command, Command::Grab { .. } | Command::GrabBy { .. });
            let board = matches!(command, Command::Paste(_) | Command::Put(..) | Command::Take);
            let by_itself = matches!(command, Command::Put(_, true));
            let unlock = matches!(command, Command::Unlock { .. });
            match within(if grab || unlock { 30.0 } else if board { 20.0 } else { 6.0 }, self.carry_out(command)).await {
                Ok(()) => {}
                Err(fail) if grab => {
                    crate::log!("grab", "{}", fail.short());
                    self.forget();
                    self.clipboard.hush(false);
                    (self.events)(Event::Grabbed(Vec::new()));
                }
                Err(fail) if unlock => {
                    crate::log!("unlock", "{}", fail.short());
                    self.forget();
                    (self.events)(Event::Entered(None));
                }
                Err(Fail::Text(text)) => (self.events)(Event::Notice(text)),
                Err(fail) => {
                    crate::log!("control", "{}", fail.short());
                    self.forget();
                    (self.events)(if touch {
                        Event::Notice("Ошибка касания. Повторите жест")
                    } else if board {
                        Event::ClipFailed(by_itself)
                    } else {
                        Event::Notice("Команда не выполнена")
                    });
                }
            }
        }
        let _ = within(1.0, self.release()).await;
        sleep(millis(100)).await;
    }

    fn forget(&mut self) {
        (self.universal, self.buttons, self.keyboard, self.contact, self.fingers) = (None, None, None, None, None);
        self.pressed.clear();
        self.silent = false;
    }

    async fn open(&mut self) -> Res<()> {
        if self.universal.is_none() {
            self.universal = Some(self.phone.client().await?);
        }
        if self.buttons.is_none() {
            self.buttons = Some(self.phone.client().await?);
        }
        Ok(())
    }

    /// Lifts the finger and all keys.
    async fn release(&mut self) -> Res<()> {
        if let Some((x, y)) = self.contact {
            self.touch(false, x, y).await?;
        }
        if let Some(fingers) = self.fingers {
            self.pinch(false, fingers).await?;
        }
        if self.keyboard.is_some() {
            self.keys(&[]).await?;
        }
        while let Some((button, _)) = self.pressed.first().copied() {
            self.button(button, Press::Up).await?;
        }
        Ok(())
    }

    async fn carry_out(&mut self, command: Command) -> Res<()> {
        match command {
            Command::Touch { down, x, y } => self.touch(down, x, y).await,
            Command::Move(place) => {
                exactly(self.moved + MOVE).await;
                let Some((x, y)) = place.take() else { return Ok(()) };
                self.moved = Instant::now();
                self.touch(true, x, y).await
            }
            Command::Pinch { down, fingers } => self.pinch(down, fingers).await,
            Command::Keys(keys) => {
                if writes(&keys) {
                    Box::pin(self.speak(3)).await?;
                }
                self.keys(&keys).await
            }
            Command::Button(button, press) => self.button(button, press).await,
            Command::Speak(language) => {
                let first = self.want.is_empty();
                (self.want, self.stuck) = (language::code(language), None);
                if self.heard.borrow().open {
                    // Before the first letter there is no hurry, and iOS would hide its own keyboard.
                    if self.keyboard.is_some() { Box::pin(self.speak(2)).await } else { Ok(()) }
                } else if first {
                    Ok(())
                } else {
                    self.step(1).await.map(|_| ())
                }
            }
            Command::Take => {
                match self.clipboard.read().await? {
                    Some(clip) => (self.events)(Event::Clip(clip)),
                    None => return Err(Fail::Text("На iPhone нет текста или картинки")),
                }
                Ok(())
            }
            Command::Put(clip, by_itself) => {
                self.clipboard.write(&clip).await?;
                if by_itself { Ok(()) } else { Err(Fail::Text("Скопировано на iPhone")) }
            }
            Command::Grab { folder, open, close } => {
                self.clipboard.hush(true);
                let before = self.clipboard.changes().await;
                // An open photo, or several that are selected.
                self.copy().await?;
                let (mut copied, mut opened) = (None, false);
                if !open.is_empty() {
                    copied = self.clipboard.changed(before, millis(450)).await?;
                    opened = copied.is_none();
                }
                // Only for this short time other touches have to wait: they would open something else.
                if opened {
                    self.touches(open).await?;
                    // While the photo is still opening, the keys may go nowhere.
                    for pause in [450, 0, 0, 0] {
                        sleep(millis(pause)).await;
                        self.copy().await?;
                        copied = self.clipboard.changed(before, millis(500)).await?;
                        if copied.is_some() {
                            break;
                        }
                    }
                    // Photos needs a moment to prepare a film, and may drop it when the film is closed too early.
                    let mut film = None;
                    for _ in 0..3 {
                        let Some(found) = copied.take_if(|copied| grab::film(copied)) else { break };
                        let (clipboard, folder, now) = (self.clipboard.clone(), folder.clone(), found.1.change_count);
                        let mut task = tokio::spawn(async move { clipboard.save(found, &folder, Duration::ZERO).await });
                        match tokio::time::timeout(millis(2500), &mut task).await {
                            // It is coming, and the phone can be used meanwhile.
                            Err(_) => {
                                film = Some(task);
                                break;
                            }
                            Ok(Ok(Ok(files))) if !files.is_empty() => {
                                film = Some(tokio::spawn(async move { Ok(files) }));
                                break;
                            }
                            _ => {}
                        }
                        sleep(millis(500)).await;
                        self.copy().await?;
                        copied = self.clipboard.changed(now, millis(700)).await?;
                        if copied.is_none() {
                            copied = self.clipboard.changed(before, Duration::ZERO).await?;
                        }
                    }
                    self.touches(close).await?;
                    if let Some(film) = film {
                        crate::log!("grab", "copied: true, a film");
                        self.clipboard.mine(self.clipboard.changes().await);
                        let clipboard = self.clipboard.clone();
                        self.finish(async move {
                            if let Ok(Ok(files)) = film.await
                                && !files.is_empty()
                            {
                                return Ok(files);
                            }
                            match clipboard.changed(before, Duration::ZERO).await? {
                                Some(copied) => clipboard.save(copied, &folder, Duration::from_secs(60)).await,
                                None => Ok(Vec::new()),
                            }
                        });
                        return Ok(());
                    }
                }
                self.collect(before, copied, opened, folder);
                Ok(())
            }
            Command::GrabBy { folder, touches } => {
                self.clipboard.hush(true);
                let before = self.clipboard.changes().await;
                self.touches(touches).await?;
                self.collect(before, None, false, folder);
                Ok(())
            }
            Command::Unlock { code, home, lit } => {
                let opened = self.unlock(&code, home, lit).await?;
                (self.events)(Event::Entered(Some(opened)));
                Ok(())
            }
            Command::Give(files) => {
                let (clipboard, events) = (self.clipboard.clone(), self.events.clone());
                // The phone can be used meanwhile.
                tokio::spawn(async move {
                    clipboard.hush(true);
                    let result = clipboard.give(files).await;
                    if let Err(fail) = &result {
                        crate::log!("give", "{}", fail.short());
                    }
                    events(Event::Given(match result {
                        Ok(()) => None,
                        Err(Fail::Text(text)) => Some(text),
                        Err(_) => Some(NOT_GIVEN),
                    }));
                    // The phone reports its new clipboard a moment later; it need not come back here.
                    sleep(millis(1500)).await;
                    clipboard.hush(false);
                });
                Ok(())
            }
            Command::Paste(clip) => {
                if !self.clipboard.confirm(&clip).await? {
                    return Err(Fail::Text("iPhone не подтвердил содержимое буфера. Вставка отменена"));
                }
                let done = self.report(&[(&[CMD], 40), (&[CMD, V], 80), (&[CMD], 25)]).await;
                let up = self.keys(&[]).await;
                sleep(millis(90)).await;
                done.and(up).map_err(|_| {
                    self.forget();
                    Fail::Text("Буфер на iPhone обновлён. В поле нажмите «Вставить»")
                })
            }
        }
    }

    /// The language the phone writes in now, None when it has not told it.
    fn spoken(&self) -> Option<String> {
        let heard = self.heard.borrow();
        (heard.count != self.since).then(|| heard.language.clone())
    }

    /// Goes to the next language of the phone and returns it, when the phone tells it. iOS jumps between the last two;
    /// pressing Space more often while Ctrl is held leads to the others.
    async fn step(&mut self, times: usize) -> Res<Option<String>> {
        if self.keyboard.is_none() {
            self.keys(&[]).await?;
        }
        let before = self.heard.borrow_and_update().count;
        let mut presses: Vec<(&[u16], u64)> = vec![(&[CTRL], 25)];
        for _ in 0..times {
            presses.extend([(&[CTRL, SPACE][..], 65), (&[CTRL][..], if times > 1 { 90 } else { 25 })]);
        }
        let done = self.report(&presses).await;
        self.keys(&[]).await?;
        done?;
        if !self.heard.borrow().open {
            // iOS needs a moment before the next letters come in the new language.
            sleep(millis(220)).await;
            return Ok(None);
        }
        let told = self.heard.wait_for(|heard| heard.count != before);
        let told = tokio::time::timeout(millis(280), told).await.is_ok_and(|heard| heard.is_ok());
        if told {
            sleep(millis(100)).await;
        }
        Ok(if told { self.spoken() } else { None })
    }

    /// Brings the phone to the language of Windows, when it has that one. After so many tries without an answer there
    /// is no field to write in.
    async fn speak(&mut self, tries: usize) -> Res<()> {
        let now = |heard: &watch::Receiver<Heard>| { let h = heard.borrow(); (h.count, h.opened) };
        if self.want.is_empty() || self.heard.borrow().opened == 0 || self.stuck == Some(now(&self.heard)) {
            return Ok(());
        }
        if !self.heard.borrow().open && !language::anew(&mut self.heard, &self.doubt).await {
            self.stuck = Some(now(&self.heard));
            return Ok(());
        }
        if self.keyboard.is_none() {
            self.keys(&[]).await?;
        }
        if self.spoken().as_ref() == Some(&self.want) {
            return Ok(());
        }
        let (mut way, mut silent, mut doubted) = (String::new(), 0, false);
        for times in [1, 1, 2, 2, 1, 1] {
            let now = self.step(times).await?;
            way += &format!(" {}", now.as_deref().unwrap_or("-"));
            if now.as_ref() == Some(&self.want) {
                crate::log!("language", "{}:{way}", self.want);
                return Ok(());
            }
            silent = if now.is_none() { silent + 1 } else { 0 };
            if silent > 0 && !std::mem::replace(&mut doubted, true) && language::anew(&mut self.heard, &self.doubt).await {
                (way, silent) = (way + " new process", 0);
            }
            if silent == tries {
                break;
            }
        }
        crate::log!("language", "{}:{way}, given up", self.want);
        // The first letter is worth another try.
        self.stuck = (tries > 2).then(|| now(&self.heard));
        Ok(())
    }

    /// Waits for what the app copies and fetches it. From here on the phone can be used, however long it takes.
    fn collect(&self, before: Option<i64>, mut copied: Option<Copied>, opened: bool, folder: PathBuf) {
        let clipboard = self.clipboard.clone();
        self.finish(async move {
            // The list of a film that could not be had is still there, but it is not a new copy.
            if copied.is_none() {
                copied = clipboard.changed(before, millis(if opened { 0 } else { 2500 })).await?;
            }
            crate::log!("grab", "copied: {}, opened: {opened}", copied.is_some());
            clipboard.mine(copied.as_ref().and_then(|(_, snapshot)| snapshot.change_count));
            match copied {
                Some(copied) => clipboard.save(copied, &folder, Duration::from_secs(60)).await,
                None => Ok(Vec::new()),
            }
        });
    }

    fn finish(&self, files: impl Future<Output = Res<Vec<PathBuf>>> + Send + 'static) {
        let (clipboard, events) = (self.clipboard.clone(), self.events.clone());
        tokio::spawn(async move {
            let files = files.await;
            if let Err(fail) = &files {
                crate::log!("grab", "{}", fail.short());
            }
            clipboard.hush(false);
            events(Event::Grabbed(files.unwrap_or_default()));
        });
    }

    /// Asks the phone itself, and only if it does not answer takes what it has told before.
    async fn is_locked(&self) -> bool {
        match within(2.0, lock::now(&self.phone)).await {
            Ok(locked) => locked,
            Err(_) => *self.locked.borrow() == Some(true),
        }
    }

    async fn tap(&mut self, key: u16, pause: u64) -> Res<()> {
        for keys in [&[key][..], &[]] {
            self.keys(keys).await?;
            exactly(Instant::now() + millis(pause)).await;
        }
        Ok(())
    }

    /// Lights the screen, opens the field for the code and types it there. True when the phone is unlocked then.
    /// It has to say that it is locked right before that: anywhere else the code would end up in whatever is open.
    /// `lit`: somebody has lit the screen just now, so the home button is not needed for that at first.
    async fn unlock(&mut self, code: &Code, home: bool, lit: bool) -> Res<bool> {
        let start = Instant::now();
        self.release().await?;
        for (n, pace) in PACES.iter().enumerate() {
            // At first it has just told so by itself.
            if (n > 0 || *self.locked.borrow() != Some(true)) && !self.is_locked().await {
                return Ok(true);
            }
            if n > 0 || !lit {
                self.button(Button::Home, Press::Click).await?;
                let pressed = Instant::now();
                // A new keyboard takes a moment.
                self.keys(&[]).await?;
                // Twice in a row the home button opens the Wallet.
                let shines = lock::lit(&self.phone, millis(DARK)).await;
                crate::log!("unlock", "the screen is lit: {shines}, {} ms", pressed.elapsed().as_millis());
                exactly(if shines && !home { Instant::now() + millis(pace.lit) } else { pressed + millis(DARK) }).await;
            } else {
                self.keys(&[]).await?;
            }
            if home {
                self.button(Button::Home, Press::Click).await?;
            } else {
                // The lock screen is always upright.
                for (step, y) in RISE.into_iter().enumerate() {
                    self.touch(true, 32768, y).await?;
                    exactly(Instant::now() + millis(if step == 0 { pace.hold } else { pace.step })).await;
                }
                self.touch(false, 32768, RISE[RISE.len() - 1]).await?;
            }
            // The field slides in. Meanwhile a face or a finger may have been faster.
            let slides = Instant::now();
            if !self.is_locked().await {
                crate::log!("unlock", "opened without the code");
                return Ok(true);
            }
            exactly(slides + millis(pace.slide)).await;
            if n > 0 {
                // Some digits may still be in it.
                for _ in 0..=code.count() {
                    self.tap(DELETE, PACES[0].key).await?;
                }
                sleep(millis(350)).await;
            }
            if *self.locked.borrow() == Some(false) {
                crate::log!("unlock", "opened without the code");
                return Ok(true);
            }
            if n > 0 && code.letters() && !matches!(self.heard.borrow().language.as_str(), "" | "en") {
                // The letters may have come in another language.
                self.step(1).await?;
            }
            for (shift, key) in code.keys() {
                if shift {
                    self.keys(&[SHIFT]).await?;
                    exactly(Instant::now() + millis(pace.key)).await;
                    self.keys(&[SHIFT, key]).await?;
                    exactly(Instant::now() + millis(pace.key)).await;
                    self.tap(SHIFT, pace.key).await?;
                } else {
                    self.tap(key, pace.key).await?;
                }
            }
            if code.enter() {
                self.tap(ENTER, pace.key).await?;
            }
            let opened = self.locked.wait_for(|locked| *locked == Some(false));
            if tokio::time::timeout(millis(pace.wait), opened).await.is_ok_and(|locked| locked.is_ok()) {
                crate::log!("unlock", "opened with the code, try {}, {} ms", n + 1, start.elapsed().as_millis());
                return Ok(true);
            }
        }
        if !code.enter() && self.is_locked().await {
            // Four or six digits, but the phone has it as one of any length.
            self.tap(ENTER, PACES[1].key).await?;
            let opened = self.locked.wait_for(|locked| *locked == Some(false));
            if tokio::time::timeout(millis(PACES[1].wait), opened).await.is_ok_and(|locked| locked.is_ok()) {
                crate::log!("unlock", "opened with Enter after the code, {} ms", start.elapsed().as_millis());
                return Ok(true);
            }
        }
        crate::log!("unlock", "still locked after {} ms", start.elapsed().as_millis());
        Ok(false)
    }

    /// Asks the app on the screen to copy.
    async fn copy(&mut self) -> Res<()> {
        let done = self.report(&[(&[CMD], 40), (&[CMD, C], 80), (&[CMD], 25)]).await;
        self.keys(&[]).await.and(done)
    }

    async fn touches(&mut self, steps: Vec<Queued>) -> Res<()> {
        for (command, pause) in steps {
            sleep(pause).await;
            if let Command::Touch { down, x, y } = command {
                self.touch(down, x, y).await?;
            }
        }
        Ok(())
    }

    async fn report(&mut self, steps: &[(&[u16], u64)]) -> Res<()> {
        for (keys, pause) in steps {
            self.keys(keys).await?;
            sleep(millis(*pause)).await;
        }
        Ok(())
    }

    async fn touch(&mut self, down: bool, x: u16, y: u16) -> Res<()> {
        let first = self.contact.is_none();
        if first && !down {
            return Ok(());
        }
        self.open().await?;
        if first {
            // Presses that waited for the connection would otherwise arrive without a pause between them.
            exactly(self.ended + GAP).await;
        }
        if !down {
            exactly(self.began + HOLD).await;
        }
        let state = if down { TOUCHSCREEN_STATE_CONTACT } else { TOUCHSCREEN_STATE_RELEASE };
        self.universal.as_mut().expect("opened above").send_touchscreen(state, x, y, None).await?;
        if first {
            self.began = Instant::now();
        }
        self.contact = down.then_some((x, y));
        if !down {
            self.ended = Instant::now();
        }
        Ok(())
    }

    async fn pinch(&mut self, down: bool, fingers: [(u16, u16); 2]) -> Res<()> {
        let first = self.fingers.is_none();
        if first && !down {
            return Ok(());
        }
        if let Some((x, y)) = self.contact {
            self.touch(false, x, y).await?;
        }
        self.open().await?;
        if first {
            exactly(self.ended + GAP).await;
        }
        if !down {
            exactly(self.began + HOLD).await;
        }
        let contact = |identity: u8, (x, y): (u16, u16)| TouchscreenContact { identity, touching: down, x, y };
        let contacts = [contact(0, fingers[0]), contact(1, fingers[1])];
        self.universal.as_mut().expect("opened above").send_multitouch(&contacts, None).await?;
        if first {
            self.began = Instant::now();
        }
        self.fingers = down.then_some(fingers);
        if !down {
            self.ended = Instant::now();
        }
        Ok(())
    }

    async fn keys(&mut self, keys: &[u16]) -> Res<()> {
        self.open().await?;
        let client = self.universal.as_mut().expect("opened above");
        let wrong = |e| Fail::Link(-989, format!("{e:?}"));
        if self.keyboard.is_none() {
            // Only now: with a keyboard connected iOS does not show its own on the screen.
            self.since = self.heard.borrow().count;
            self.keyboard = Some(client.create_main_keyboard().await.map_err(wrong)?);
            sleep(millis(300)).await;
        }
        let keyboard = self.keyboard.as_mut().expect("created above");
        let keys: Vec<KeyboardUsage> = keys.iter().filter_map(|k| KeyboardUsage::new(*k).ok()).collect();
        client.set_main_keyboard_usages(keyboard, keys).await.map_err(wrong)
    }

    async fn button(&mut self, button: Button, press: Press) -> Res<()> {
        self.open().await?;
        let client = self.buttons.as_mut().expect("opened above");
        let (page, code) = button.code();
        if button == Button::Ring {
            // It has two places instead of being pressed and let go: up is silent.
            if press != Press::Up {
                client.send_button(page, code, if self.silent { ButtonState::Down } else { ButtonState::Up }).await?;
                self.silent = !self.silent;
            }
            return Ok(());
        }
        if press != Press::Up {
            client.send_button(page, code, ButtonState::Down).await?;
            self.pressed.push((button, Instant::now()));
        }
        if press == Press::Click {
            sleep(if button == Button::Siri { Duration::from_secs(1) } else { millis(50) }).await;
        }
        if press != Press::Down {
            if let Some(i) = self.pressed.iter().position(|(b, _)| *b == button) {
                exactly(self.pressed.remove(i).1 + button.hold()).await;
            }
            client.send_button(page, code, ButtonState::Up).await?;
        }
        Ok(())
    }
}
