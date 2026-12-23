//! Touches, keys and buttons. One task carries everything out in order, so nothing overtakes anything.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use idevice::core_device::{
    ButtonState, IndigoHidClient, KeyboardUsage, MainKeyboardService, TOUCHSCREEN_STATE_CONTACT,
    TOUCHSCREEN_STATE_RELEASE, TouchscreenContact, UniversalHidServiceClient,
};
use tokio::sync::mpsc::Receiver;
use tokio::time::{Instant, sleep, sleep_until};

use super::clipboard::{Clip, Clipboard};
use super::grab::{self, Copied};
use super::phone::{Phone, Wire};
use super::session::{Event, Events};
use super::{Fail, Res, within};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Button {
    Home,
    Lock,
    VolumeUp,
    VolumeDown,
    Mute,
    Siri,
    /// Shows or hides the keyboard on the screen, as the eject key of a real keyboard does.
    Keyboard,
}

impl Button {
    fn code(self) -> u64 {
        match self {
            Button::Home => 0x40,
            Button::Lock => 0x30,
            Button::VolumeUp => 0xE9,
            Button::VolumeDown => 0xEA,
            Button::Mute => 0xE2,
            Button::Siri => 0xCF,
            Button::Keyboard => 0xB8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Press {
    Click,
    Down,
    Up,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// The place on the screen, 0 to 65535 in both directions.
    Touch { down: bool, x: u16, y: u16 },
    /// Two fingers, their places as above.
    Pinch { down: bool, fingers: [(u16, u16); 2] },
    /// All keys that are held now.
    Keys(Vec<u16>),
    Button(Button, Press),
    /// The next keyboard language on the phone.
    Layout,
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
    /// Puts these files on the phone's clipboard. The Given event follows.
    Give(Vec<PathBuf>),
}

/// A command and the pause before it.
pub type Queued = (Command, Duration);

const HOLD: Duration = Duration::from_millis(55);
const GAP: Duration = Duration::from_millis(25);
const CTRL: u16 = 0xE0;
const CMD: u16 = 0xE3;
const SPACE: u16 = 0x2C;
const C: u16 = 0x06;
const V: u16 = 0x19;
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
    /// Where the finger is on the screen.
    contact: Option<(u16, u16)>,
    /// The same for two fingers.
    fingers: Option<[(u16, u16); 2]>,
    began: Instant,
    ended: Instant,
    pressed: Vec<(Button, Instant)>,
}

fn millis(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

impl Worker {
    pub fn new(phone: Phone, clipboard: Arc<Clipboard>, events: Events, flags: Arc<Flags>) -> Self {
        let long_ago = Instant::now() - Duration::from_secs(1);
        Worker {
            phone, clipboard, events, flags, universal: None, buttons: None, keyboard: None, contact: None,
            fingers: None, began: long_ago, ended: long_ago, pressed: Vec::new(),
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
            let touch = matches!(command, Command::Touch { .. } | Command::Pinch { .. });
            let grab = matches!(command, Command::Grab { .. } | Command::GrabBy { .. });
            let board = matches!(command, Command::Paste(_) | Command::Put(..) | Command::Take);
            let by_itself = matches!(command, Command::Put(_, true));
            match within(if grab { 30.0 } else if board { 20.0 } else { 6.0 }, self.carry_out(command)).await {
                Ok(()) => {}
                Err(fail) if grab => {
                    crate::log!("grab", "{}", fail.short());
                    self.forget();
                    self.clipboard.hush(false);
                    (self.events)(Event::Grabbed(Vec::new()));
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
            Command::Pinch { down, fingers } => self.pinch(down, fingers).await,
            Command::Keys(keys) => self.keys(&keys).await,
            Command::Button(button, press) => self.button(button, press).await,
            Command::Layout => {
                let done = self.report(&[(&[CTRL], 25), (&[CTRL, SPACE], 65), (&[CTRL], 25)]).await;
                self.keys(&[]).await?;
                // iOS needs a moment before the next letters come in the new language.
                sleep(millis(220)).await;
                done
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
            sleep_until(self.ended + GAP).await;
        }
        if !down {
            sleep_until(self.began + HOLD).await;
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
            sleep_until(self.ended + GAP).await;
        }
        if !down {
            sleep_until(self.began + HOLD).await;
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
            self.keyboard = Some(client.create_main_keyboard().await.map_err(wrong)?);
            sleep(millis(300)).await;
        }
        let keyboard = self.keyboard.as_mut().expect("created above");
        let keys: Vec<KeyboardUsage> = keys.iter().filter_map(|k| KeyboardUsage::new(*k).ok()).collect();
        client.set_main_keyboard_usages(keyboard, keys).await.map_err(wrong)
    }

    async fn button(&mut self, button: Button, press: Press) -> Res<()> {
        const CONSUMER: u64 = 0x0C;
        self.open().await?;
        let client = self.buttons.as_mut().expect("opened above");
        if press != Press::Up {
            client.send_button(CONSUMER, button.code(), ButtonState::Down).await?;
            self.pressed.push((button, Instant::now()));
        }
        if press == Press::Click {
            sleep(if button == Button::Siri { Duration::from_secs(1) } else { millis(50) }).await;
        }
        if press != Press::Down {
            if let Some(i) = self.pressed.iter().position(|(b, _)| *b == button) {
                sleep_until(self.pressed.remove(i).1 + HOLD).await;
            }
            client.send_button(CONSUMER, button.code(), ButtonState::Up).await?;
        }
        Ok(())
    }
}
