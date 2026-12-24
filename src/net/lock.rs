//! Whether the phone is locked, as it tells itself.
use std::time::Duration;

use tokio::sync::{Notify, watch};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use super::core::{Service, dict, text};
use super::journal::{self, Journal};
use super::phone::Phone;
use super::session::{Event, Events};
use super::{Fail, Res, within};

const NOTICES: &str = "com.apple.mobile.notification_proxy.remote";
/// iOS keeps 1 here for as long as it is locked. It can be asked for since iOS 27.2.
const LOCKED: &str = "com.apple.springboard.lockstate";
/// iOS keeps 1 here for as long as its screen is lit. The other one tells a little later that it has gone dark.
const LIGHT: &str = "com.apple.iokit.hid.displayStatus";
const DARK: &str = "com.apple.springboard.hasBlankedScreen";
const INFO: &str = "com.apple.coredevice.deviceinfo";
/// A notice may get lost, so it is asked for now and then as well.
const AGAIN: Duration = Duration::from_secs(15);

fn request(command: &str, name: &str) -> idevice::xpc::XPCObject {
    dict([("Command", text(command)), ("Name", text(name))])
}

/// What an answer says; None when it is about something else.
fn answer(reply: &plist::Dictionary, name: &str) -> Option<Res<bool>> {
    let word = |key: &str| reply.get(key).and_then(|value| value.as_string());
    let number = |key: &str| reply.get(key).and_then(|v| v.as_signed_integer().or(v.as_unsigned_integer().map(|v| v as i64)));
    if word("Command") != Some("RelayNotificationState") || word("Name") != Some(name) {
        return None;
    }
    Some(match (number("Status").unwrap_or(0), number("State")) {
        (0, Some(state)) => Ok(state != 0),
        (status, _) => Err(Fail::Device(status, "no lock state".into())),
    })
}

async fn ask(service: &mut Service, name: &str) -> Res<bool> {
    within(4.0, async {
        service.tell(request("GetNotificationState", name)).await?;
        loop {
            if let Some(answer) = answer(&service.hear().await?, name) {
                return answer;
            }
        }
    }).await
}

/// Asks right now, over a connection of its own.
pub async fn now(phone: &Phone) -> Res<bool> {
    ask(&mut Service::open(phone, NOTICES).await?, LOCKED).await
}

/// Waits until the screen is lit. False when the phone has not told that in time.
pub async fn lit(phone: &Phone, limit: Duration) -> bool {
    let watch = async {
        let mut service = Service::open(phone, NOTICES).await?;
        while !ask(&mut service, LIGHT).await? {
            sleep(Duration::from_millis(15)).await;
        }
        Res::Ok(())
    };
    timeout(limit, watch).await.is_ok_and(|end| end.is_ok())
}

/// Follows the notices of iOS. Ends only with a failure; `told` once it has worked.
async fn by_notices(phone: &Phone, told: &mut bool, report: &(dyn Fn(bool) + Sync), light: &(dyn Fn(bool) + Sync)) -> Res<()> {
    let mut asked = Service::open(phone, NOTICES).await?;
    report(ask(&mut asked, LOCKED).await?);
    *told = true;
    let mut heard = Service::open(phone, NOTICES).await?;
    for name in [LOCKED, LIGHT, DARK] {
        heard.tell(request("ObserveNotification", name)).await?;
    }
    let bell = Notify::new();
    let listen = async {
        loop {
            heard.hear().await?;
            bell.notify_one();
        }
    };
    let follow = async {
        loop {
            report(ask(&mut asked, LOCKED).await?);
            // Without it only a click on the dark screen does nothing.
            match ask(&mut asked, LIGHT).await {
                Ok(lit) => light(lit),
                Err(Fail::Device(..)) => {}
                Err(fail) => return Err(fail),
            }
            let _ = timeout(AGAIN, bell.notified()).await;
        }
    };
    tokio::select! {
        end = listen => end,
        end = follow => end,
    }
}

/// An older iOS tells at least whether its lock screen can be seen.
async fn by_screen(phone: &Phone, report: &(dyn Fn(bool) + Sync)) -> Res<()> {
    let mut service = Service::open(phone, INFO).await?;
    service.watch("streamstandbystate").await?;
    loop {
        for news in service.news().await? {
            let seen = news.as_dictionary().and_then(|news| news.get("lockScreenVisible")).and_then(|seen| seen.as_boolean());
            if let Some(seen) = seen {
                report(seen);
            }
        }
    }
}

/// Tells every change for as long as the session lasts. None: it is not known at the moment.
pub async fn follow(phone: Phone, events: Events, tell: watch::Sender<Option<bool>>) {
    let set = |locked: Option<bool>| {
        if tell.send_if_modified(|now| std::mem::replace(now, locked) != locked) {
            crate::log!("lock", "{}", match locked {
                Some(true) => "locked",
                Some(false) => "unlocked",
                None => "not known",
            });
            events(Event::Locked(locked));
        }
    };
    let report = |locked: bool| set(Some(locked));
    let shown = std::sync::Mutex::new(None);
    let shine = |lit: Option<bool>| {
        let before = std::mem::replace(&mut *shown.lock().unwrap_or_else(|e| e.into_inner()), lit);
        if before != lit {
            events(Event::Lit(lit));
        }
    };
    let light = |lit: bool| shine(Some(lit));
    let (mut told, mut pause) = (false, 1);
    loop {
        let began = Instant::now();
        let mut end = by_notices(&phone, &mut told, &report, &light).await;
        if !told {
            log_end("notices", &end);
            end = by_screen(&phone, &report).await;
        }
        log_end(if told { "notices" } else { "screen" }, &end);
        set(None);
        shine(None);
        pause = if began.elapsed() > Duration::from_secs(60) { 2 } else { (pause * 2).min(60) };
        sleep(Duration::from_secs(pause)).await;
    }
}

/// Tells when somebody has lit the locked phone with its own side button or a tap, for as long as that is wanted. A
/// message lights it too, but means nothing.
pub async fn button(phone: Phone, events: Events, mut wanted: watch::Receiver<bool>) {
    while wanted.wait_for(|wanted| *wanted).await.is_ok() {
        let mut over = wanted.clone();
        let over = async move {
            let _ = over.wait_for(|wanted| !*wanted).await;
        };
        tokio::select! {
            end = presses(&phone, &events) => {
                log_end("button", &end);
                sleep(Duration::from_secs(2)).await;
            }
            _ = over => {}
        }
    }
}

/// The process that has the lock screen writes down every press and every change of the light.
async fn presses(phone: &Phone, events: &Events) -> Res<()> {
    let process = within(10.0, journal::process(phone, "SpringBoard")).await?;
    let mut journal = within(10.0, Journal::open(phone, process)).await?;
    let mut side = Side::default();
    loop {
        tokio::select! {
            begun = journal.wait() => {
                begun?;
                let line = journal.line().await?;
                if let Some(Ok(text)) = journal::message(&line).map(std::str::from_utf8) {
                    side.hear(text, Instant::now());
                    if let Some(why) = side.other.take() {
                        crate::log!("lock", "lit, but not by a press: {why}");
                    }
                }
            }
            _ = sleep_until(side.due.unwrap_or_else(Instant::now)), if side.due.is_some() => {
                side.due = None;
                if !side.held {
                    crate::log!("lock", "lit with {} the phone", if side.tapped { "a tap on" } else { "the side button of" });
                    events(Event::Pressed);
                }
            }
        }
    }
}

/// The side button and the display of the phone.
#[derive(Default)]
struct Side {
    held: bool,
    /// The last time it has lit the screen, as the phone numbers them.
    lit: Option<u64>,
    tapped: bool,
    /// When it is sure that it was a single press.
    due: Option<Instant>,
    /// What else has lit it, in the words of iOS.
    other: Option<String>,
}

/// Pressed twice it opens the Wallet, and held it calls Siri. After a tap the screen needs that long as well.
const SINGLE: Duration = Duration::from_millis(450);

/// What lights the screen.
#[derive(Debug, PartialEq)]
enum Cause<'a> {
    Button,
    Tap,
    Other(&'a str),
}

impl Side {
    fn hear(&mut self, text: &str, now: Instant) {
        if let Some((_, way)) = text.split_once("handlePhysicalButtonEvent: C/30 down:") {
            self.held = way.starts_with("YES");
            if self.held {
                self.due = None;
            }
        } else if let Some((number, cause)) = lit_by(text) && self.lit != Some(number) {
            self.lit = Some(number);
            match cause {
                Cause::Button => (self.tapped, self.due) = (false, Some(now + SINGLE)),
                Cause::Tap => (self.tapped, self.due) = (true, Some(now + SINGLE)),
                Cause::Other(why) => {
                    let plain = |c: char| if c.is_ascii_alphabetic() { c } else { ' ' };
                    self.other = Some(why.chars().take(40).map(plain).collect());
                }
            }
        }
    }
}

/// The number of the change and its cause, when the line says that the screen has been lit.
fn lit_by(text: &str) -> Option<(u64, Cause<'_>)> {
    let change = text.split_once("<BLSBacklightChangeEvent: ")?.1;
    let after = |name: &str| change.split_once(name).map(|(_, rest)| rest);
    if !after("; state: ")?.starts_with("Active") {
        return None;
    }
    // One word stands there without quotes. The line may have been cut off.
    let why = after("; explanation: ")?;
    let why = match why.strip_prefix('"') {
        Some(why) => why.split_once('"')?.0,
        None => why.split_once(';')?.0,
    };
    let tap = |word: &str| ["tap", "touch"].iter().any(|start| word.to_ascii_lowercase().starts_with(start));
    let cause = match why {
        "lock button" => Cause::Button,
        _ if why.split(|c: char| !c.is_ascii_alphabetic()).any(tap) => Cause::Tap,
        _ => Cause::Other(why),
    };
    Some((after("; id: ")?.split(';').next()?.parse().ok()?, cause))
}

fn log_end(way: &str, end: &Res<()>) {
    if let Err(fail) = end {
        crate::log!("lock", "{way}: {}", fail.short());
    }
}
