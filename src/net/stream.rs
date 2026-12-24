//! The picture and the sound of the iPhone: starting the streams, receiving them, bringing them back.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use idevice::tcp::handle::UdpSocketHandle;
use idevice::xpc::XPCObject;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

use super::core::{Service, dict, text};
use super::phone::Phone;
use super::rtp::{self, Assembled, Assembler};
use super::{Fail, Res, within};

/// The picture stands still after a lost packet until a complete one comes. It is asked for this often.
const LOST: Duration = Duration::from_millis(300);
/// Without a single packet for so long, the phone is locked, in a call or gone.
const SILENCE: Duration = Duration::from_secs(5);
const RESTART_PAUSE: Duration = Duration::from_secs(15);
/// After the first restarts the attempts go on more often for as long as the phone answers.
const RETRY: Duration = Duration::from_secs(6);
const PROBE_PAUSE: Duration = Duration::from_secs(15);
const MOTION_BYTES: usize = 200_000;
/// Only complete pictures of this size tell how fast the phone sends.
const HEAVY: usize = 24_000;
/// Bytes in a millisecond, some 13 Mbit/s. Usually it is 40 to 90, and 8 when the tunnel has become slow.
const SLOW: usize = 1_625;
/// So many of them in a row, which in motion takes about as many seconds.
const ENOUGH: usize = 5;
const MOVE_PAUSE: Duration = Duration::from_secs(60);

/// True while a second tunnel is being opened. If the first one ends because of that, the next session does without.
static OPENING: AtomicBool = AtomicBool::new(false);

/// For the decoder.
#[derive(Debug)]
pub enum Feed {
    /// "hvcC", before the first picture and after every change.
    Description(Vec<u8>),
    /// With reset the decoder must forget the pictures before.
    Picture { key: bool, reset: bool, data: Vec<u8> },
    Display(Display),
}

/// The screen that is shown. The rotation is unknown for as long as the phone does not tell it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Display {
    pub id: i64,
    pub size: Option<(u32, u32)>,
    pub rotation: Option<i32>,
}

pub type Notify = Arc<dyn Fn(News) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum News {
    /// The phone has stopped sending (true) or sends again.
    Silent(bool),
    Busy,
    /// The stream is new: the connections for touches must be opened again.
    Restarted,
    Gone,
}

struct Line {
    target: Arc<Target>,
    tasks: Vec<JoinHandle<()>>,
    /// The phone ends the stream when this connection closes.
    _service: Service,
}

impl Drop for Line {
    fn drop(&mut self) {
        self.tasks.iter().for_each(JoinHandle::abort);
    }
}

struct Target {
    socket: UdpSocketHandle,
    port: u16,
    ours: u32,
    theirs: u32,
    highest: std::sync::atomic::AtomicU32,
    packets: AtomicU64,
}

impl Target {
    async fn send(&self, data: Vec<u8>) {
        if self.port != 0 {
            let _ = self.socket.send_to(self.port, data).await;
        }
    }
}

/// The stream that is shown, and a new one beside it that takes over with its first complete picture.
struct Lines<T> {
    now: Option<Arc<T>>,
    next: Option<Arc<T>>,
}

#[derive(Debug, PartialEq)]
enum Turn {
    Now,
    Next,
    Over,
}

impl<T> Lines<T> {
    fn turn(&self, of: &Arc<T>) -> Turn {
        let is = |line: &Option<Arc<T>>| line.as_ref().is_some_and(|line| Arc::ptr_eq(line, of));
        if is(&self.next) {
            Turn::Next
        } else if self.now.is_none() || is(&self.now) {
            // The first pictures may come before the stream is noted here.
            Turn::Now
        } else {
            Turn::Over
        }
    }

    fn take_over(&mut self) {
        self.now = self.next.take().or(self.now.take());
    }
}

/// How fast complete pictures come. After some minutes the phone may send a tunnel many times slower than the network
/// could, and that lasts until there is a new tunnel. Then every large picture comes late, and the sound behind it.
#[derive(Default)]
struct Speed {
    last: VecDeque<(Instant, usize, Duration)>,
    moved: Option<Instant>,
    helped: bool,
    in_vain: u32,
}

impl Speed {
    fn note(&mut self, now: Instant, bytes: usize, took: Duration) {
        if bytes >= HEAVY {
            self.last.push_back((now, bytes, took));
            if self.last.len() > ENOUGH {
                self.last.pop_front();
            }
            self.helped |= self.last.len() == ENOUGH && !self.slow(now);
        }
    }

    fn slow(&self, now: Instant) -> bool {
        let bytes: usize = self.last.iter().map(|(_, bytes, _)| bytes).sum();
        let took: Duration = self.last.iter().map(|(.., took)| *took).sum();
        self.last.len() == ENOUGH && now - self.last[0].0 < Duration::from_secs(15)
            && bytes < SLOW * took.as_millis() as usize
    }

    /// Whether to move to a new tunnel. A slow network does not get faster by that, so then the attempts become rare.
    fn due(&self, now: Instant) -> bool {
        self.slow(now) && self.moved.is_none_or(|at| now - at >= MOVE_PAUSE * (1 << self.in_vain.min(5)))
    }

    fn moving(&mut self, now: Instant) {
        self.in_vain = if self.helped || self.moved.is_none() { 0 } else { self.in_vain + 1 };
        (self.moved, self.helped) = (Some(now), false);
        self.last.clear();
    }
}

struct Watch {
    started: Option<Instant>,
    heard: Option<Instant>,
    refreshed: Instant,
    restarted: Option<Instant>,
    probed: Instant,
    restarts: u32,
    silent: bool,
    need_key: bool,
    reset: bool,
    description: Option<Vec<u8>>,
    window: VecDeque<(Instant, usize)>,
    moving_since: Option<Instant>,
    quiet_since: Option<Instant>,
    speed: Speed,
}

pub struct Media {
    phone: Phone,
    /// A tunnel for the picture alone, once the first one has become slow.
    own: Mutex<Option<Phone>>,
    /// A second tunnel has ended the first one before.
    alone: bool,
    session: Uuid,
    feed: SyncSender<Feed>,
    sound: Box<dyn Fn(&[u8]) + Send + Sync>,
    notify: Notify,
    watch: Mutex<Watch>,
    display: Mutex<(Display, Option<String>)>,
    video: tokio::sync::Mutex<Option<Line>>,
    audio: tokio::sync::Mutex<Option<Line>>,
    lines: Mutex<Lines<Target>>,
    sound_packets: Mutex<Option<Arc<Target>>>,
    pub pictures: AtomicU64,
}

impl Media {
    pub fn new(phone: Phone, feed: SyncSender<Feed>, sound: Box<dyn Fn(&[u8]) + Send + Sync>, notify: Notify)
        -> Arc<Self> {
        let now = Instant::now();
        Arc::new(Media {
            phone, own: Default::default(), alone: OPENING.load(Relaxed), session: Uuid::new_v4(), feed, sound, notify,
            watch: Mutex::new(Watch {
                started: None, heard: None, refreshed: now, restarted: None, probed: now, restarts: 0, silent: false,
                need_key: true, reset: false, description: None, window: VecDeque::new(), moving_since: None,
                quiet_since: None, speed: Speed::default(),
            }),
            display: Mutex::new((Display { id: 1, ..Default::default() }, None)),
            video: Default::default(), audio: Default::default(),
            lines: Mutex::new(Lines { now: None, next: None }), sound_packets: Default::default(), pictures: AtomicU64::new(0),
        })
    }

    async fn begin(&self, video: bool) -> Res<(Service, UdpSocketHandle, plist::Dictionary)> {
        let own = if video { self.own.lock().unwrap().clone() } else { None };
        let phone = own.as_ref().unwrap_or(&self.phone);
        let mut service = Service::open(phone, super::image::DISPLAY).await?;
        let socket = phone.udp().await?;
        let (ours, theirs) = phone.addresses();
        let int = |v: i64| dict([("int", XPCObject::Int64(v))]);
        let mut options = vec![
            ("AVCMediaStreamNegotiatorAccessNetworkType", int(1)),
            ("AVCMediaStreamNegotiatorTransportProtocolType", int(2)),
            ("avcMediaStreamOptionClientSessionID", dict([("uuid", XPCObject::Uuid(self.session))])),
        ];
        if video {
            let id = self.display.lock().unwrap().0.id;
            options.push(("CoreDeviceVideoDisplayMode", dict([("string", text("DisplayByID"))])));
            options.push(("VideoStreamForDisplayID", int(id)));
        }
        let options = XPCObject::Dictionary(options.into_iter().map(|(k, v)| (k.to_string(), v)).collect());
        let request = dict([
            ("clientSupportedFeatures", XPCObject::UInt64(140)),
            ("direction", text("output")),
            ("negotiatorOffer", XPCObject::Data(super::offer::build(video, rand::random()))),
            ("options", options),
            ("receiverIP", text(&ours)),
            ("receiverPort", XPCObject::UInt64(socket.local_port() as u64)),
            ("senderIP", text(&theirs)),
            ("timeout", XPCObject::UInt64(20)),
            ("type", text(if video { "video" } else { "audio" })),
        ]);
        let answer = service.call("startmediastream", request, Some("mediastreamstart")).await?;
        let config = answer.get("connection").and_then(|c| c.as_dictionary())
            .and_then(|c| c.get("streamConfig")).and_then(|c| c.as_dictionary()).cloned().unwrap_or_default();
        Ok((service, socket, config))
    }

    /// `beside`: the stream before goes on until the first complete picture of this one is here.
    async fn line(self: &Arc<Self>, video: bool, beside: bool) -> Res<Line> {
        let (service, socket, config) = self.begin(video).await?;
        let number = |key: &str| config.get(key)
            .and_then(|v| v.as_unsigned_integer().or(v.as_signed_integer().map(|v| v as u64))).unwrap_or(0);
        let target = Arc::new(Target {
            socket, port: number("SourcePort") as u16, ours: number("RemoteSSRC") as u32,
            theirs: number("LocalSSRC") as u32, highest: Default::default(), packets: Default::default(),
        });
        if beside {
            self.lines.lock().unwrap().next = Some(target.clone());
        }
        let (media, input, output) = (self.clone(), target.clone(), target.clone());
        let receive = tokio::spawn(async move {
            if video { media.receive_video(input).await } else { media.receive_audio(input).await }
        });
        // Without a report every second the phone ends the stream after a while.
        let answer = tokio::spawn(async move {
            loop {
                sleep(Duration::from_secs(1)).await;
                if !video || output.packets.load(Relaxed) > 0 {
                    output.send(rtp::report(output.ours, output.theirs, output.highest.load(Relaxed))).await;
                }
            }
        });
        Ok(Line { target, tasks: vec![receive, answer], _service: service })
    }

    /// The sound first, then the picture, as Apple's own program does.
    pub async fn start(self: &Arc<Self>) -> Res<()> {
        if let Err(fail) = self.start_sound().await {
            if matches!(fail, Fail::Busy) {
                return Err(fail);
            }
            log!("stream", "no sound: {}", fail.short());
        }
        self.start_video().await
    }

    pub async fn start_sound(self: &Arc<Self>) -> Res<()> {
        let mut line = self.audio.lock().await;
        *line = None;
        *self.sound_packets.lock().unwrap() = None;
        let new = self.line(false, false).await?;
        *self.sound_packets.lock().unwrap() = Some(new.target.clone());
        *line = Some(new);
        Ok(())
    }

    pub async fn start_video(self: &Arc<Self>) -> Res<()> {
        let mut line = self.video.lock().await;
        let again = line.take().is_some();
        *self.lines.lock().unwrap() = Lines { now: None, next: None };
        {
            let mut watch = self.watch.lock().unwrap();
            watch.need_key = true;
            watch.reset = again;
            watch.window.clear();
        }
        let new = self.line(true, false).await?;
        self.lines.lock().unwrap().now = Some(new.target.clone());
        *line = Some(new);
        let now = Instant::now();
        let mut watch = self.watch.lock().unwrap();
        watch.started = Some(now);
        watch.refreshed = now;
        drop(watch);
        if again {
            (self.notify)(News::Restarted);
        }
        Ok(())
    }

    /// Brings the full speed back: opens a new tunnel beside the slow one and lets the picture go over to it. The sound,
    /// the touches and files on their way stay where they are.
    async fn move_over(self: &Arc<Self>) -> Res<()> {
        let mut line = self.video.lock().await;
        self.watch.lock().unwrap().speed.moving(Instant::now());
        OPENING.store(true, Relaxed);
        let new = self.phone.again().await;
        if !self.phone.alive().await {
            return Err(Fail::Link(-993, "the second tunnel has ended the first".into()));
        }
        OPENING.store(false, Relaxed);
        let before = self.own.lock().unwrap().replace(new?);
        let result = within(8.0, async {
            let new = self.line(true, true).await?;
            while self.lines.lock().unwrap().turn(&new.target) != Turn::Now {
                sleep(Duration::from_millis(5)).await;
            }
            Ok(new)
        }).await;
        let (unused, result) = match result {
            Ok(new) => {
                *line = Some(new);
                (before, Ok(()))
            }
            Err(fail) => {
                self.lines.lock().unwrap().next = None;
                (std::mem::replace(&mut *self.own.lock().unwrap(), before), Err(fail))
            }
        };
        if let Some(unused) = unused {
            unused.close().await;
        }
        result
    }

    /// Tells the phone to end every stream. Otherwise its camera and microphone stay blocked.
    pub async fn stop(&self) {
        OPENING.store(false, Relaxed);
        let _ = within(2.0, async {
            *self.video.lock().await = None;
            *self.audio.lock().await = None;
            Ok(())
        }).await;
        let _ = within(6.0, async {
            let mut service = Service::open(&self.phone, super::image::DISPLAY).await?;
            service.call("stopmediastream", dict([("stopAll", XPCObject::Bool(true))]), Some("mediastreamstop")).await
        }).await;
        let own = self.own.lock().unwrap().take();
        if let Some(own) = own {
            own.close().await;
        }
    }

    async fn receive_audio(&self, target: Arc<Target>) {
        while let Ok(datagram) = target.socket.recv().await {
            if let Some(packet) = rtp::parse(&datagram.data) {
                target.packets.fetch_add(1, Relaxed);
                target.highest.store(rtp::extend(target.highest.load(Relaxed), packet.sequence), Relaxed);
                if !packet.payload.is_empty() {
                    (self.sound)(packet.payload);
                }
            }
        }
    }

    async fn receive_video(&self, target: Arc<Target>) {
        let mut parts = Assembler::default();
        let mut begun = None;
        while let Ok(datagram) = target.socket.recv().await {
            // The phone also sends its own report once a second, even when the screen does not change.
            let now = Instant::now();
            self.watch.lock().unwrap().heard = Some(now);
            let Some(packet) = rtp::parse(&datagram.data) else { continue };
            target.packets.fetch_add(1, Relaxed);
            target.highest.store(rtp::extend(target.highest.load(Relaxed), packet.sequence), Relaxed);
            let start = *begun.get_or_insert(now);
            if packet.marker {
                begun = None;
            }
            let turn = self.lines.lock().unwrap().turn(&target);
            let ask = match (parts.push(&packet), turn) {
                (Assembled::Nothing, _) | (_, Turn::Over) => false,
                (Assembled::Picture(picture), Turn::Next) if picture.key => {
                    self.lines.lock().unwrap().take_over();
                    !self.deliver(&parts, picture)
                }
                (_, Turn::Next) => true,
                (Assembled::Damaged, Turn::Now) => {
                    self.lost();
                    true
                }
                (Assembled::Picture(picture), Turn::Now) => {
                    if picture.key {
                        self.watch.lock().unwrap().speed.note(now, picture.data.len(), now - start);
                    }
                    !self.deliver(&parts, picture)
                }
            };
            if ask && self.may_ask(LOST) {
                target.send(rtp::picture_loss(target.ours, target.theirs)).await;
            }
        }
    }

    fn lost(&self) {
        let mut watch = self.watch.lock().unwrap();
        watch.need_key = true;
        watch.reset = true;
    }

    /// The decoder could not use a picture and waits for a complete one.
    pub fn want_key(&self) {
        self.lost();
    }

    /// The phone was unlocked: its picture is asked for at once, without the usual pause.
    pub fn hurry(&self) {
        let mut watch = self.watch.lock().unwrap();
        if watch.silent {
            (watch.restarts, watch.restarted) = (0, None);
        }
    }

    fn may_ask(&self, pause: Duration) -> bool {
        let mut watch = self.watch.lock().unwrap();
        let due = watch.refreshed.elapsed() >= pause;
        if due {
            watch.refreshed = Instant::now();
        }
        due
    }

    /// False when the decoder is too slow and pictures had to be thrown away.
    fn deliver(&self, parts: &Assembler, picture: rtp::Picture) -> bool {
        let mut watch = self.watch.lock().unwrap();
        let now = Instant::now();
        let mut queue = Vec::new();
        if picture.key {
            let description = parts.description().or_else(|| watch.description.clone());
            let Some(description) = description else { return true };
            if watch.description.as_ref() != Some(&description) {
                queue.push(Feed::Description(description.clone()));
                watch.description = Some(description);
            }
        } else {
            watch.window.push_back((now, picture.data.len()));
        }
        while watch.window.front().is_some_and(|(at, _)| now - *at > Duration::from_secs(1)) {
            watch.window.pop_front();
        }
        if watch.need_key && !picture.key {
            return true;
        }
        let reset = watch.need_key && watch.reset;
        queue.push(Feed::Picture { key: picture.key, reset, data: picture.data });
        for item in queue {
            if let Err(TrySendError::Full(_)) = self.feed.try_send(item) {
                watch.need_key = true;
                watch.reset = true;
                watch.description = None;
                return false;
            }
        }
        watch.need_key = false;
        watch.reset = false;
        self.pictures.fetch_add(1, Relaxed);
        true
    }

    async fn ask(&self) {
        let target = self.lines.lock().unwrap().now.clone();
        if let Some(target) = target {
            self.watch.lock().unwrap().refreshed = Instant::now();
            target.send(rtp::picture_loss(target.ours, target.theirs)).await;
        }
    }

    /// Complete pictures at the right moments. During motion the phone makes the picture smaller to stay within
    /// its bitrate; a complete one brings the full size back at once.
    async fn refresh(self: Arc<Self>) {
        loop {
            sleep(Duration::from_millis(100)).await;
            let due = {
                let mut watch = self.watch.lock().unwrap();
                let now = Instant::now();
                while watch.window.front().is_some_and(|(at, _)| now - *at > Duration::from_secs(1)) {
                    watch.window.pop_front();
                }
                let moving = watch.window.iter().map(|(_, size)| size).sum::<usize>() >= MOTION_BYTES;
                if moving {
                    watch.moving_since.get_or_insert(now);
                    watch.quiet_since = None;
                } else {
                    watch.moving_since = None;
                    watch.quiet_since.get_or_insert(now);
                }
                let pause = now - watch.refreshed;
                let second = Duration::from_secs(1);
                let waiting = watch.need_key && pause >= if watch.reset { LOST } else { 2 * second };
                let motion = watch.moving_since.is_some_and(|since| now - since >= second) && pause >= second;
                let settled = watch.quiet_since.is_some_and(|since|
                    now - since >= Duration::from_millis(1500) && watch.refreshed < since);
                let idle = !moving && pause >= Duration::from_secs(10);
                watch.started.is_some() && !watch.silent && (waiting || motion || settled || idle)
            };
            if due {
                self.ask().await;
            }
        }
    }

    /// Notices when the phone stops sending and restarts the stream, or ends the session when it is gone.
    async fn guard(self: Arc<Self>) {
        loop {
            sleep(Duration::from_millis(1250)).await;
            let Ok(line) = self.video.try_lock() else { continue };
            drop(line);
            let (changed, restart) = self.watch.lock().unwrap().check(Instant::now());
            if let Some(silent) = changed {
                log!("stream", "{}", if silent { "the phone stopped sending" } else { "the phone sends again" });
                (self.notify)(News::Silent(silent));
                if !silent {
                    self.ask().await;
                }
            }
            let mut failed = false;
            let due = {
                let watch = self.watch.lock().unwrap();
                !self.alone && !watch.silent && watch.speed.due(Instant::now())
            };
            if due {
                log!("stream", "{}", match self.move_over().await {
                    Ok(()) => "the phone had become slow: the picture has a new tunnel".into(),
                    Err(fail) => format!("the phone has become slow, no new tunnel: {}", fail.short()),
                });
            }
            if restart {
                let silent = self.watch.lock().unwrap().silent;
                match within(10.0, self.start_video()).await {
                    Ok(()) if silent => {
                        tokio::spawn(self.clone().revive_sound());
                    }
                    Ok(()) => {}
                    Err(fail) => {
                        failed = true;
                        log!("stream", "restart failed: {}", fail.short());
                        // Perhaps only the tunnel of the picture has ended.
                        *self.own.lock().unwrap() = None;
                        if matches!(fail, Fail::Busy) {
                            (self.notify)(News::Busy);
                        }
                    }
                }
            }
            let probe = {
                let mut watch = self.watch.lock().unwrap();
                let due = failed || watch.silent && watch.probed.elapsed() >= PROBE_PAUSE;
                if due {
                    watch.probed = Instant::now();
                }
                due
            };
            if probe && !self.phone.alive().await {
                log!("stream", "the phone is unreachable");
                (self.notify)(News::Gone);
                return;
            }
        }
    }

    /// A call may have ended the sound as well.
    async fn revive_sound(self: Arc<Self>) {
        for _ in 0..20 {
            if !self.watch.lock().unwrap().silent {
                let count = || self.sound_packets.lock().unwrap().as_ref().map(|t| t.packets.load(Relaxed));
                let before = count();
                sleep(Duration::from_secs(3)).await;
                if count() == before && !self.watch.lock().unwrap().silent {
                    let _ = within(10.0, self.start_sound()).await;
                }
                return;
            }
            sleep(Duration::from_millis(500)).await;
        }
    }

    fn apply(&self, info: &plist::Dictionary) -> (bool, Display) {
        let shown = choose(info);
        let mut current = self.display.lock().unwrap();
        let changed = (shown.0.id, &shown.1) != (current.0.id, &current.1);
        *current = shown;
        (changed, current.0)
    }

    pub async fn find_display(&self) {
        let info = within(8.0, async {
            Service::open(&self.phone, INFO).await?.call("getdisplayinfo", dict([]), None).await
        }).await;
        match info {
            Ok(info) => {
                let (_, display) = self.apply(&info);
                let _ = self.feed.try_send(Feed::Display(display));
            }
            Err(fail) => log!("stream", "no display info: {}", fail.short()),
        }
    }

    /// Follows the rotation and, on a folding phone, the screen in use.
    async fn follow_display(self: Arc<Self>) {
        loop {
            let result: Res<()> = async {
                let mut service = Service::open(&self.phone, INFO).await?;
                service.watch("displayinfoupdates").await?;
                loop {
                    for info in service.news().await? {
                        let Some(info) = info.as_dictionary() else { continue };
                        let (changed, display) = self.apply(info);
                        let _ = self.feed.try_send(Feed::Display(display));
                        if changed {
                            log!("stream", "another display is in use");
                            let _ = within(10.0, self.start_video()).await;
                        }
                    }
                }
            }.await;
            if let Err(fail) = result {
                log!("stream", "display updates ended: {}", fail.short());
            }
            sleep(Duration::from_secs(5)).await;
        }
    }

    pub fn spawn(self: &Arc<Self>) -> Vec<JoinHandle<()>> {
        vec![tokio::spawn(self.clone().refresh()), tokio::spawn(self.clone().guard()),
             tokio::spawn(self.clone().follow_display())]
    }
}

impl Watch {
    /// Whether the silence has begun or ended, and whether to restart the stream now.
    fn check(&mut self, now: Instant) -> (Option<bool>, bool) {
        let Some(started) = self.started else { return (None, false) };
        let last = self.heard.map_or(started, |heard| heard.max(started));
        let silent = now - last > SILENCE;
        let mut changed = None;
        if silent != self.silent && (silent || self.heard > self.started) {
            self.silent = silent;
            changed = Some(silent);
        }
        if !silent {
            if self.heard > self.restarted {
                self.restarts = 0;
            }
            return (changed, false);
        }
        let pause = if self.restarts < 3 { RESTART_PAUSE } else { RETRY };
        let last = if self.restarts < 3 { self.restarted } else { self.restarted.max(Some(started)) };
        let restart = last.is_none_or(|at| now - at >= pause);
        if restart {
            self.restarts += 1;
            self.restarted = Some(now);
        }
        (changed, restart)
    }
}

const INFO: &str = "com.apple.coredevice.deviceinfo";

/// The built-in display in use, else the main one.
fn choose(info: &plist::Dictionary) -> (Display, Option<String>) {
    let displays: Vec<&plist::Dictionary> = info.get("displays").and_then(|d| d.as_array())
        .map(|d| d.iter().filter_map(|d| d.as_dictionary()).collect()).unwrap_or_default();
    let flag = |d: &plist::Dictionary, key: &str| d.get(key).and_then(|v| v.as_boolean()).unwrap_or(false);
    let word = |d: &plist::Dictionary, key: &str| d.get(key).and_then(|v| v.as_string()).map(String::from);
    let built_in = || displays.iter().filter(|d| !flag(d, "external"));
    let lit = |d: &&&plist::Dictionary| word(d, "backlightState").is_some_and(|s| s != "off");
    let Some(display) = built_in().find(|d| flag(d, "active"))
        .or_else(|| built_in().find(lit))
        .or_else(|| displays.iter().find(|d| flag(d, "primary"))) else {
        return (Display { id: 1, ..Default::default() }, None);
    };
    let number = |v: &plist::Value| v.as_real().or(v.as_signed_integer().map(|v| v as f64));
    let size = display.get("currentMode").and_then(|m| m.as_dictionary()).and_then(|m| m.get("size"))
        .and_then(|s| s.as_array()).filter(|s| s.len() >= 2)
        .and_then(|s| Some((number(&s[0])?.round() as u32, number(&s[1])?.round() as u32)))
        .filter(|(w, h)| *w > 0 && *h > 0);
    let rotation = match word(display, "currentOrientation").as_deref() {
        Some("rot90") => 90,
        Some("rot180") => 180,
        Some("rot270") => 270,
        _ => 0,
    };
    let id = display.get("displayId").and_then(|v| v.as_signed_integer()).unwrap_or(1);
    let display_known = Display { id, size, rotation: size.map(|_| rotation) };
    (display_known, word(display, "uniqueId"))
}
