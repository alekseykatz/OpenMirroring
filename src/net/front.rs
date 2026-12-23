//! Which app of the phone is in front. Only used to know whether there is a field for messages on the screen.
use idevice::dvt::message::AuxValue;
use idevice::dvt::notifications::NotificationsClient;
use idevice::dvt::remote_server::RemoteServerClient;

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

/// Tells every app that comes to the front, for as long as the phone answers.
pub async fn follow(phone: Phone, events: Events) {
    for _ in 0..3 {
        if let Err(fail) = listen(&phone, &events).await {
            crate::log!("front", "{}", fail.short());
        }
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    }
}

async fn listen(phone: &Phone, events: &Events) -> Res<()> {
    let mut server: RemoteServerClient<Wire> = within(10.0, phone.client()).await?;
    let mut news = within(10.0, async { Ok(NotificationsClient::new(&mut server).await?) }).await?;
    within(10.0, async {
        let start = plist::Value::from("setApplicationStateNotificationsEnabled:");
        Ok(news.channel.call_method(Some(start), Some(vec![AuxValue::archived_value(true)]), false).await?)
    }).await?;
    let mut first = true;
    loop {
        let app = news.get_notification().await?;
        if app.state_description.to_lowercase().contains("foreground") {
            if std::mem::take(&mut first) {
                crate::log!("front", "the phone tells which app is open");
            }
            events(Event::Front(if app.app_name.is_empty() { app.exec_name } else { app.app_name }));
        }
    }
}
