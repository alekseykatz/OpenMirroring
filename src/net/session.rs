//! One connection to the iPhone from the search to the end. Runs on its own thread; the window sends commands and
//! gets events.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::SyncSender;
use std::time::Duration;

use idevice::lockdown::LockdownClient;
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::sleep;

use super::apps::{App, Apps, Ask};
use super::clipboard::{Clip, Clipboard};
use super::hid::{Command, Flags, Queued, Worker};
use super::stream::{Feed, Media, News};
use super::tools::{Job, Outcome, Tools, keep_awake, light_up};
use super::{Fail, Res, front, image, language, lock, pair, phone, within};

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A sentence for the waiting screen.
    Progress(&'static str),
    /// The name of the phone, as set on the phone, and its model, such as "iPhone18,1".
    Device(String, String),
    /// Where the code of this phone is kept, when there is one.
    Phone(PathBuf),
    /// Whether the phone is locked; None when it does not tell.
    Locked(Option<bool>),
    /// Whether the screen of the phone is lit; None when it does not tell.
    Lit(Option<bool>),
    /// The side button of the phone itself or a tap has lit its screen.
    Pressed,
    /// Whether the saved code has unlocked the phone; None when it could not be typed.
    Entered(Option<bool>),
    /// The first picture is here.
    Live,
    Suspended(bool),
    Busy,
    Notice(&'static str),
    /// Something from the phone's clipboard.
    Clip(Clip),
    /// A film was copied there and is on its way, or not any more because of something newer. Then the files, none when
    /// that did not work.
    Copying(bool),
    Files(Vec<PathBuf>),
    /// True when something should have gone there by itself.
    ClipFailed(bool),
    /// The app that has come to the front, empty for the home screen. None: the phone does not tell it any more.
    Front(Option<String>),
    /// A job and its result, None when it did not work.
    Tool(Job, Option<Outcome>),
    /// The apps of the phone, None when it did not tell them.
    Apps(Option<Vec<App>>),
    /// The icon of an app as PNG, empty when there is none.
    Icon(String, Vec<u8>),
    /// Whether an app was opened.
    Opened(bool),
    /// How much of the files is on its way already, in percent. Only for large ones.
    Share(u32),
    /// The phone needs a while before it hands over what was asked for. False when it has not even copied it yet.
    Preparing(bool),
    /// Files taken from the phone, none when nothing was copied there.
    Grabbed(Vec<PathBuf>),
    /// Files are on the clipboard of the phone, or the reason why not.
    Given(Option<&'static str>),
    /// The end. Without a text the user has ended it, or the phone is gone.
    Ended(Option<&'static str>),
}

pub type Events = Arc<dyn Fn(Event) + Send + Sync>;

/// What the session needs from the player.
pub struct Outputs {
    pub feed: SyncSender<Feed>,
    pub sound: Box<dyn Fn(&[u8]) + Send + Sync>,
    /// Set by the decoder when it needs a complete picture.
    pub want_key: Arc<AtomicBool>,
}

pub struct Session {
    commands: mpsc::Sender<Queued>,
    jobs: mpsc::Sender<Job>,
    asks: mpsc::Sender<Ask>,
    halt: watch::Sender<bool>,
    flags: Arc<Flags>,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    live: AtomicBool,
    /// The window wants to know at once which app is open.
    front: Arc<Notify>,
    /// The window wants to know when the side button of the locked phone is pressed.
    button: watch::Sender<bool>,
}

const RETRY: &str = "Разблокируйте iPhone, проверьте Wi-Fi и режим разработчика. Если пары ещё нет, нажмите «Создать пару».";
const SLOW: &str = "Истекло время подключения. Проверьте Wi-Fi и доступ к образу разработчика.";
const OCCUPIED: &str = "Закройте старый просмотр, камеру и запись звука на iPhone. Повторите подключение.";
const NO_VIDEO: &str = "iPhone не прислал параметры видео. Остановите предыдущую трансляцию и повторите.";
pub const NO_PAIR: &str = "Пары с iPhone ещё нет. Нажмите «Создать пару».";
/// The phone is there, but the user has removed this computer on it.
pub const UNPAIRED: &str = "На iPhone удалили пару с этим компьютером. Создайте её заново.";

impl Session {
    /// `dimmed`: the last connection has left the phone turned down; inside is the brightness before.
    pub fn start(dimmed: Option<Option<i64>>, outputs: Outputs, events: Events) -> Session {
        let (commands, command_queue) = mpsc::channel(256);
        let (jobs, job_queue) = mpsc::channel(32);
        let (asks, ask_queue) = mpsc::channel(32);
        let (halt, stopped) = watch::channel(false);
        let flags = Arc::new(Flags::default());
        let shared = Arc::new(Shared::default());
        let work = Work {
            events, flags: flags.clone(), shared: shared.clone(), stopped, dimmed,
            command_queue: Some(command_queue), job_queue: Some(job_queue),
            ask_queue: Some(ask_queue),
        };
        let thread = std::thread::Builder::new().name("iphone".into()).stack_size(8 << 20).spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(3)
                .thread_stack_size(8 << 20).enable_all().build();
            match runtime {
                Ok(runtime) => {
                    runtime.block_on(work.run(outputs));
                    runtime.shutdown_timeout(Duration::from_millis(500));
                }
                Err(_) => (work.events)(Event::Ended(Some(RETRY))),
            }
        }).ok();
        Session { commands, jobs, asks, halt, flags, shared, thread }
    }

    pub fn live(&self) -> bool {
        self.shared.live.load(Relaxed)
    }

    pub fn send(&self, command: Command) {
        self.send_after(command, Duration::ZERO);
    }

    pub fn send_after(&self, command: Command, delay: Duration) {
        if self.live() && let Err(mpsc::error::TrySendError::Full(_)) = self.commands.try_send((command, delay)) {
            self.flags.overflow.store(true, Relaxed);
        }
    }

    pub fn job(&self, job: Job) -> bool {
        self.live() && self.jobs.try_send(job).is_ok()
    }

    pub fn ask(&self, ask: Ask) -> bool {
        self.live() && self.asks.try_send(ask).is_ok()
    }

    /// Asks which app is open. An answer comes only when it is another one than before.
    pub fn look_in_front(&self) {
        self.shared.front.notify_one();
    }

    /// Whether a press of the side button on the locked phone is to be told.
    pub fn await_button(&self, wanted: bool) {
        self.shared.button.send_if_modified(|now| std::mem::replace(now, wanted) != wanted);
    }

    /// Ends the session; the Ended event follows.
    pub fn stop(&self) {
        self.halt.send_replace(true);
    }

    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
}

struct Work {
    events: Events,
    flags: Arc<Flags>,
    shared: Arc<Shared>,
    stopped: watch::Receiver<bool>,
    dimmed: Option<Option<i64>>,
    command_queue: Option<mpsc::Receiver<Queued>>,
    job_queue: Option<mpsc::Receiver<Job>>,
    ask_queue: Option<mpsc::Receiver<Ask>>,
}

impl Work {
    async fn run(mut self, outputs: Outputs) {
        let mut stopped = self.stopped.clone();
        let halted = async move {
            let _ = stopped.wait_for(|stop| *stop).await;
        };
        let events = self.events.clone();
        let result = tokio::select! {
            result = self.connect() => result.map(Some),
            _ = halted => Ok(None),
        };
        let end = match result {
            Ok(None) => None,
            Ok(Some(phone)) => {
                // At once: the picture may take a while, or need the phone to be unlocked first.
                let light = self.dimmed.take().map(|before| tokio::spawn(light_up(phone.clone(), before, self.events.clone())));
                let end = self.show(&phone, outputs).await;
                if let Some(light) = light {
                    light.abort();
                }
                phone.close().await;
                end
            }
            Err(Fail::Text(text)) => Some(text),
            Err(Fail::Stranger) => {
                log!("session", "the pair was removed on the phone");
                Some(UNPAIRED)
            }
            Err(fail) => {
                log!("session", "not connected: {}", fail.short());
                Some(if matches!(fail, Fail::Link(-999, _)) { SLOW } else { RETRY })
            }
        };
        self.shared.live.store(false, Relaxed);
        events(Event::Ended(end));
    }

    async fn connect(&mut self) -> Res<phone::Phone> {
        let pairs = pair::load_all();
        if pairs.is_empty() {
            return Err(Fail::Text(NO_PAIR));
        }
        within(150.0, async {
            let (phone, index) = phone::connect(&pairs).await?;
            let model = phone.property("ProductType").and_then(|v| v.into_string()).unwrap_or_default();
            log!("session", "connected, {model}, iOS {}.{}", phone.version().0, phone.version().1);
            image::ensure(&phone).await?;
            let name = device_name(&phone).await.unwrap_or_else(|| pairs[index].name.clone());
            (self.events)(Event::Device(name, model));
            (self.events)(Event::Phone(pairs[index].code_file()));
            Ok(phone)
        }).await
    }

    /// Shows the screen until the end. Returns the reason, None when it is a normal end.
    async fn show(&mut self, phone: &phone::Phone, outputs: Outputs) -> Option<&'static str> {
        let want_key = outputs.want_key.clone();
        (self.events)(Event::Progress("Получаю изображение"));
        let (gone, mut ended) = watch::channel(false);
        let (events, flags) = (self.events.clone(), self.flags.clone());
        let media = Media::new(phone.clone(), outputs.feed, outputs.sound, Arc::new(move |news| match news {
            News::Silent(silent) => events(Event::Suspended(silent)),
            News::Busy => events(Event::Busy),
            News::Restarted => flags.reopen.store(true, Relaxed),
            News::Gone => {
                gone.send_replace(true);
            }
        }));
        let mut stopped = self.stopped.clone();
        let mut tasks = Vec::new();
        let started = tokio::select! {
            result = self.first_picture(&media, &mut tasks) => result,
            _ = stopped.wait_for(|stop| *stop) => Err(None),
        };
        let result = match started {
            Err(reason) => reason,
            Ok(()) => {
                self.shared.live.store(true, Relaxed);
                (self.events)(Event::Live);
                let clipboard = Arc::new(Clipboard::new(phone.clone(), self.events.clone()));
                let (stop, halt) = watch::channel(false);
                let commands = self.command_queue.take().expect("a session runs once");
                let jobs = self.job_queue.take().expect("a session runs once");
                let (tell, heard) = watch::channel(language::Heard::default());
                let doubt = Arc::new(Notify::new());
                let (tell_lock, locked) = watch::channel(None);
                let worker = Worker::new(phone.clone(), clipboard.clone(), self.events.clone(), self.flags.clone(), heard,
                    doubt.clone(), locked.clone());
                let helpers = [
                    tokio::spawn(worker.run(gate(commands, halt.clone(), 256))),
                    tokio::spawn(Tools::new(phone.clone())
                        .run(gate(jobs, halt, 32), self.events.clone())),
                ];
                let asked = self.ask_queue.take().expect("a session runs once");
                tasks.push(tokio::spawn(Apps::new(phone.clone()).run(asked, self.events.clone())));
                tasks.push(tokio::spawn(keep_awake(phone.clone())));
                tasks.push(tokio::spawn(sync_clipboard(clipboard, self.events.clone())));
                tasks.push(tokio::spawn(front::follow(phone.clone(), self.events.clone(), self.shared.front.clone())));
                tasks.push(tokio::spawn(language::follow(phone.clone(), tell, doubt)));
                tasks.push(tokio::spawn(lock::follow(phone.clone(), self.events.clone(), tell_lock)));
                tasks.push(tokio::spawn(lock::button(phone.clone(), self.events.clone(), self.shared.button.subscribe())));
                tasks.push(tokio::spawn(hurry(media.clone(), locked)));
                tokio::select! {
                    _ = stopped.wait_for(|stop| *stop) => {}
                    _ = ended.wait_for(|end| *end) => {}
                    _ = self.count(&media, &want_key) => {}
                }
                self.shared.live.store(false, Relaxed);
                // Lifts the finger and the keys, cancels a recording. A phone that is gone would only hold that up.
                stop.send_replace(true);
                for helper in helpers {
                    if *ended.borrow() {
                        helper.abort();
                    } else {
                        let _ = tokio::time::timeout(Duration::from_secs(4), helper).await;
                    }
                }
                None
            }
        };
        tasks.iter().for_each(|task| task.abort());
        if !*ended.borrow() {
            media.stop().await;
        }
        result
    }

    async fn first_picture(&self, media: &Arc<Media>, tasks: &mut Vec<tokio::task::JoinHandle<()>>)
        -> Result<(), Option<&'static str>> {
        let limit = tokio::time::Instant::now() + Duration::from_secs(80);
        media.find_display().await;
        while let Err(fail) = within(25.0, media.start()).await {
            log!("session", "no stream: {}", fail.short());
            if matches!(fail, Fail::Busy) {
                return Err(Some(OCCUPIED));
            }
            if tokio::time::Instant::now() > limit {
                return Err(Some(NO_VIDEO));
            }
            sleep(Duration::from_secs(1)).await;
        }
        tasks.extend(media.spawn());
        while media.pictures.load(Relaxed) == 0 {
            if tokio::time::Instant::now() > limit {
                return Err(Some(NO_VIDEO));
            }
            sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }

    /// Carries the numbers and the wishes of the player across.
    async fn count(&self, media: &Media, want_key: &AtomicBool) {
        loop {
            sleep(Duration::from_millis(100)).await;
            if want_key.swap(false, Relaxed) {
                media.want_key();
            }
        }
    }
}

/// The picture comes back sooner when the phone is unlocked.
async fn hurry(media: Arc<Media>, mut locked: watch::Receiver<Option<bool>>) {
    while locked.changed().await.is_ok() {
        if *locked.borrow_and_update() == Some(false) {
            media.hurry();
        }
    }
}

/// A queue that ends when the session ends.
fn gate<T: Send + 'static>(mut from: mpsc::Receiver<T>, mut halt: watch::Receiver<bool>, size: usize)
    -> mpsc::Receiver<T> {
    let (to, result) = mpsc::channel(size.min(4));
    tokio::spawn(async move {
        loop {
            let item = tokio::select! {
                biased;
                _ = halt.wait_for(|stop| *stop) => return,
                item = from.recv() => item,
            };
            let Some(item) = item else { return };
            if to.send(item).await.is_err() {
                return;
            }
        }
    });
    result
}

/// What is copied on the phone comes to Windows, for as long as the session lasts.
async fn sync_clipboard(clipboard: Arc<Clipboard>, events: Events) {
    let mut pause = 0;
    loop {
        let (tell, connected) = (events.clone(), AtomicBool::new(false));
        let result = clipboard.watch(move |clip| tell(Event::Clip(clip)), || connected.store(true, Relaxed)).await;
        if connected.load(Relaxed) {
            pause = 0;
        }
        if let Err(fail) = result {
            log!("clipboard", "{}", fail.short());
        }
        pause = (pause * 2).clamp(1, 15);
        sleep(Duration::from_secs(pause)).await;
    }
}
/// The name set on the phone, in one line.
async fn device_name(phone: &phone::Phone) -> Option<String> {
    let value = within(4.0, async {
        let mut client: LockdownClient = phone.client().await?;
        Ok(client.get_value(Some("DeviceName"), None).await?)
    }).await.ok()?;
    let name = value.as_string()?.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(name.chars().take(60).collect())
}
