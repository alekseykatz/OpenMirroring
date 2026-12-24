//! Which app of the phone is in front. Only used to know whether there is a field for messages on the screen, or files.
use std::time::Duration;

use idevice::dvt::message::AuxValue;
use idevice::dvt::notifications::NotificationsClient;
use idevice::dvt::remote_server::RemoteServerClient;

use plist::Value;
use tokio::sync::Notify;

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

/// Tells every app that comes to the front, for as long as the phone answers.
pub async fn follow(phone: Phone, events: Events) {
    for _ in 0..3 {
        let bell = Notify::new();
        // Both end together: without the news nobody asks for the list.
        let result = tokio::select! {
            result = listen(&phone, &events, &bell) => result,
            result = look(&phone, &events, &bell) => result,
        };
        if let Err(fail) = result {
            crate::log!("front", "{}", fail.short());
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// What the list of processes says about the app in front.
#[derive(Debug, PartialEq)]
enum Seen {
    /// This phone does not mark it.
    Unmarked,
    Nothing,
    App(String),
}

fn seen(list: &Value) -> Seen {
    let all: Vec<_> = list.as_array().into_iter().flatten().filter_map(Value::as_dictionary).collect();
    let marked = |app: &&plist::Dictionary| app.get("foregroundRunning").and_then(Value::as_boolean);
    if !all.iter().any(|app| marked(app).is_some()) {
        return Seen::Unmarked;
    }
    let text = |app: &plist::Dictionary, key: &str| app.get(key).and_then(Value::as_string).unwrap_or_default().to_string();
    // The home screen is always there as well.
    let app = all.iter().find(|app| marked(app) == Some(true) && app.get("isApplication").and_then(Value::as_boolean) == Some(true)
        && text(app, "name") != "SpringBoard");
    // The last part of the way is the name of the program, the parts before are the same for all.
    app.map_or(Seen::Nothing, |app| {
        Seen::App(format!("{} {}", text(app, "name"), text(app, "realAppName").rsplit('/').next().unwrap_or_default()))
    })
}

/// Asks for the list of processes whenever an app has changed its state. Newer phones only say "Running" there, which
/// is also true for an app behind the others.
async fn look(phone: &Phone, events: &Events, bell: &Notify) -> Res<()> {
    let mut server: RemoteServerClient<Wire> = within(10.0, phone.client()).await?;
    let mut channel = within(10.0, async {
        Ok(server.make_channel("com.apple.instruments.server.services.deviceinfo").await?)
    }).await?;
    let (mut last, mut told) = (None, false);
    loop {
        bell.notified().await;
        // The app is still opening, and the one before it still closing.
        tokio::time::sleep(Duration::from_millis(350)).await;
        let list = within(10.0, async {
            channel.call_method(Some(Value::from("runningProcesses")), None, true).await?;
            Ok(channel.read_message().await?.data)
        }).await?;
        let now = list.as_ref().map_or(Seen::Unmarked, seen);
        if !std::mem::replace(&mut told, true) {
            crate::log!("front", "the list of processes marks the open app: {}", now != Seen::Unmarked);
        }
        let name = match now {
            // Nothing is better than a wrong app: the program would tap where no field is.
            Seen::Unmarked => return std::future::pending().await,
            Seen::Nothing => String::new(),
            Seen::App(name) => name,
        };
        if last.as_ref() != Some(&name) {
            last = Some(name.clone());
            events(Event::Front(name));
        }
    }
}

async fn listen(phone: &Phone, events: &Events, bell: &Notify) -> Res<()> {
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
        bell.notify_one();
        if app.state_description.to_lowercase().contains("foreground") {
            if std::mem::take(&mut first) {
                crate::log!("front", "the phone tells which app is open");
            }
            // The one may be in the language of the phone, the other one is always the same.
            events(Event::Front(format!("{} {}", app.app_name, app.exec_name)));
        }
    }
}
