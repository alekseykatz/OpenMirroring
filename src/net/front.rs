//! Which app of the phone is in front. Only used to know whether there is a field for messages on the screen, or photos
//! and files that can be taken.
use std::time::Duration;

use idevice::dvt::message::AuxValue;
use idevice::dvt::notifications::NotificationsClient;
use idevice::dvt::remote_server::{Channel, RemoteServerClient};

use plist::Value;
use tokio::sync::{Notify, mpsc};
use tokio::time::{Instant, sleep_until};

use super::phone::{Phone, Wire};
use super::session::{Event, Events};
use super::{Res, within};

/// Parts of the names of apps with a field for messages at the lower edge.
const CHATS: [&str; 14] = ["telegram", "swiftgram", "whatsapp", "mobilesms", "viber", "discord", "signal", "messenger",
    "vkclient", "vkmessenger", "slack", "skype", "wechat", "oneme"];

pub fn is_chat(app: &str) -> bool {
    let app = app.to_lowercase();
    CHATS.iter().any(|chat| app.contains(chat))
}

/// The app with the folders. A tap opens a file there, and an open one cannot be copied.
pub fn is_files(app: &str) -> bool {
    let app = app.to_lowercase();
    ["documentsapp", "files", "файлы"].iter().any(|name| app.contains(name))
}

/// The gallery of the phone. Its program is called the same in every language.
pub fn is_photos(app: &str) -> bool {
    app.to_lowercase().split(|c: char| c.is_whitespace() || c == '/').any(|name| ["mobileslideshow", "photos", "фото"].contains(&name))
}

/// Tells every app that comes to the front, for as long as the phone answers. `asked` makes it look at once.
pub async fn follow(phone: Phone, events: Events, asked: impl AsRef<Notify>) {
    for _ in 0..3 {
        let (tell, notices) = mpsc::channel(64);
        // Both end together: without the news nobody knows when to look.
        let result = tokio::select! {
            result = listen(&phone, &events, tell) => result,
            result = look(&phone, &events, notices, asked.as_ref()) => result,
        };
        if let Err(fail) = result {
            crate::log!("front", "{}", fail.short());
        }
        // Nobody knows it any more, and the last one may be closed by now.
        events(Event::Front(None));
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// A program has begun to run, or it has stopped or was put to sleep.
struct Notice {
    pid: u64,
    name: String,
    running: bool,
}

/// Marked as open whatever is on the screen, because they draw over every app: the home screen, the keyboard, the help
/// for those who see badly, and a banner for developers.
const ABOVE: [&str; 4] = ["SpringBoard", "InputUI", "AccessibilityUIServer", "HangHUD"];

/// What the phone says about one of its programs.
#[derive(Debug, Clone, PartialEq)]
struct Program {
    pid: u64,
    name: String,
    /// Whether it is on the screen. Not every phone tells it.
    open: Option<bool>,
    app: bool,
}

impl Program {
    fn read(about: &Value) -> Option<Program> {
        let about = about.as_dictionary()?;
        let text = |key: &str| about.get(key).and_then(Value::as_string).unwrap_or_default();
        // The last part of the way is the name of the program, the parts before are the same for all.
        let (name, way) = (text("name"), text("realAppName"));
        let last = way.rsplit('/').next().unwrap_or_default();
        Some(Program {
            pid: about.get("pid").and_then(Value::as_unsigned_integer).unwrap_or(0),
            name: format!("{name} {last}"),
            open: about.get("foregroundRunning").and_then(Value::as_boolean),
            app: about.get("isApplication").and_then(Value::as_boolean) == Some(true)
                && !ABOVE.iter().any(|above| *above == name || *above == last),
        })
    }

    fn in_front(&self) -> bool {
        self.app && self.open == Some(true)
    }
}

/// The app in front. While one closes and the next opens, both are marked: the one that began to run last counts.
fn first(list: &[Program], order: &[u64]) -> Option<Program> {
    let began = |app: &&Program| (order.iter().position(|pid| *pid == app.pid), is_photos(&app.name) || is_files(&app.name));
    list.iter().filter(|app| app.in_front()).max_by_key(began).cloned()
}

struct Asker<'a> {
    channel: Channel<'a, Wire>,
}

impl Asker<'_> {
    async fn ask(&mut self, what: &str, pid: Option<u64>) -> Res<Option<Value>> {
        within(10.0, async {
            let about = pid.map(|pid| vec![AuxValue::archived_value(Value::from(pid as i64))]);
            self.channel.call_method(Some(Value::from(what)), about, true).await?;
            Ok(self.channel.read_message().await?.data)
        }).await
    }

    /// All programs, some hundreds. That takes the phone most of a second.
    async fn all(&mut self) -> Res<Vec<Program>> {
        let list = self.ask("runningProcesses", None).await?;
        Ok(list.as_ref().and_then(Value::as_array).into_iter().flatten().filter_map(Program::read).collect())
    }

    /// A single one, which is answered at once.
    async fn one(&mut self, pid: u64) -> Res<Option<Program>> {
        Ok(self.ask("runningProcessWithPid:", Some(pid)).await?.as_ref().and_then(Program::read).filter(|app| app.in_front()))
    }
}

/// How long a program that has begun to run is asked for, because it may still be opening.
const YOUNG: Duration = Duration::from_millis(900);
const EVERY: Duration = Duration::from_millis(80);

/// Newer phones only say "Running" about an app, which is also true for one behind the others. So every one that begins
/// to run is asked for by itself, and all of them only when that does not help.
async fn look(phone: &Phone, events: &Events, mut notices: mpsc::Receiver<Notice>, asked: &Notify) -> Res<()> {
    let mut server: RemoteServerClient<Wire> = within(10.0, phone.client()).await?;
    let mut asker = Asker {
        channel: within(10.0, async {
            Ok(server.make_channel("com.apple.instruments.server.services.deviceinfo").await?)
        }).await?,
    };
    let start = Instant::now();
    let list = asker.all().await?;
    let marked = list.iter().filter(|app| app.open == Some(true)).count();
    let told = list.iter().any(|app| app.open.is_some());
    crate::log!("front", "the list of processes marks the open app: {told}, {marked} of {} in {} ms", list.len(), start.elapsed().as_millis());
    if !told {
        // Nothing is better than a wrong app: the program would tap where no field is.
        return std::future::pending().await;
    }
    // The programs in the order in which they began to run, and those with something to take.
    let (mut order, mut givers) = (Vec::<u64>::new(), Vec::<u64>::new());
    let gives = |name: &str| is_photos(name) || is_files(name);
    givers.extend(list.iter().filter(|app| gives(&app.name)).map(|app| app.pid));
    let mut front = first(&list, &order);
    let tell = |front: &Option<Program>| events(Event::Front(Some(front.as_ref().map(|app| app.name.clone()).unwrap_or_default())));
    tell(&front);
    // Those that may be opening, and until when to ask; when to look at all of them.
    let (mut young, mut whole) = (Vec::<(u64, Instant)>::new(), None::<Instant>);
    loop {
        let soon = Instant::now() + EVERY;
        let next = if young.is_empty() { whole } else { Some(whole.map_or(soon, |at| at.min(soon))) };
        let mut doubt = false;
        tokio::select! {
            biased;
            notice = notices.recv() => {
                let Some(notice) = notice else { return std::future::pending().await };
                order.retain(|pid| *pid != notice.pid);
                young.retain(|(pid, _)| *pid != notice.pid);
                if notice.running {
                    order.push(notice.pid);
                    young.push((notice.pid, Instant::now() + YOUNG));
                    if gives(&notice.name) && !givers.contains(&notice.pid) {
                        givers.push(notice.pid);
                    }
                }
                if order.len() > 60 {
                    order.remove(0);
                }
                if young.len() > 6 {
                    young.remove(0);
                }
                doubt = true;
            }
            _ = asked.notified() => {
                let until = Instant::now();
                young.extend(givers.iter().rev().take(4).map(|pid| (*pid, until)));
                doubt = true;
            }
            _ = async { sleep_until(next.unwrap()).await }, if next.is_some() => {}
        }
        let mut now = None;
        for (pid, _) in young.iter().rev() {
            now = asker.one(*pid).await?;
            if now.is_some() {
                break;
            }
        }
        let time = Instant::now();
        if now.is_none() {
            young.retain(|(_, until)| *until > time);
            if doubt {
                let still = match &front {
                    Some(app) => asker.one(app.pid).await?.is_some(),
                    None => false,
                };
                // The app was left. The next one is asked for by itself, or it was running already.
                whole = if still { None } else { Some(whole.unwrap_or(time + if front.is_some() { EVERY } else { YOUNG })) };
            }
            if whole.is_none_or(|at| at > time) {
                continue;
            }
            let left = front.is_some();
            let list = asker.all().await?;
            givers = list.iter().filter(|app| gives(&app.name)).map(|app| app.pid).collect();
            now = first(&list, &order);
            // Between two apps nothing may be open for a moment.
            whole = (now.is_none() && left).then(|| Instant::now() + YOUNG);
        } else {
            (young, whole) = (Vec::new(), None);
        }
        if now.as_ref().map(|app| app.pid) != front.as_ref().map(|app| app.pid) {
            front = now;
            tell(&front);
        }
    }
}

async fn listen(phone: &Phone, events: &Events, tell: mpsc::Sender<Notice>) -> Res<()> {
    let mut server: RemoteServerClient<Wire> = within(10.0, phone.client()).await?;
    let mut news = within(10.0, async { Ok(NotificationsClient::new(&mut server).await?) }).await?;
    within(10.0, async {
        let start = plist::Value::from("setApplicationStateNotificationsEnabled:");
        Ok(news.channel.call_method(Some(start), Some(vec![AuxValue::archived_value(true)]), false).await?)
    }).await?;
    let mut first = true;
    let mut states = Vec::new();
    loop {
        let app = news.get_notification().await?;
        // How this phone calls it, without the names of the apps.
        if states.len() < 4 && !states.contains(&app.state_description) {
            crate::log!("front", "the state of an app: {}", app.state_description);
            states.push(app.state_description.clone());
        }
        // One of the two may be in the language of the phone, or the whole way to the program.
        let name = format!("{} {}", app.app_name, app.exec_name);
        let state = app.state_description.to_lowercase();
        let _ = tell.try_send(Notice { pid: app.pid.into(), name: name.clone(), running: state.contains("running") });
        if state.contains("foreground") {
            if std::mem::take(&mut first) {
                crate::log!("front", "the phone tells which app is open");
            }
            events(Event::Front(Some(name)));
        }
    }
}
