//! Which language the keyboard of the phone has. The phone writes every change into its journal. Only the lines of the
//! keyboard process are asked for, and nothing but the short name of the language is taken from them.
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Notify, watch};
use windows::Win32::Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME};

use super::journal::{self, Journal};
use super::phone::Phone;
use super::{Res, within};

const PROCESS: &str = "kbd";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Heard {
    /// Whether the journal is being read.
    pub open: bool,
    /// Such as "ru".
    pub language: String,
    /// How often the phone has told a language.
    pub count: u32,
    /// How often the journal was opened, and how often its process was looked at again.
    pub opened: u32,
    pub checked: u32,
}

/// The short name of a language of Windows, such as "ru" for 0x419.
pub fn code(language: u16) -> String {
    let mut text = [0u16; 9];
    let length = unsafe { GetLocaleInfoW(language as u32, LOCALE_SISO639LANGNAME, Some(&mut text)) };
    String::from_utf16_lossy(&text[..(length.max(1) - 1) as usize]).to_lowercase()
}

/// Nothing was heard after a change of the language. The phone starts its keyboard process anew now and then, and the
/// journal of the old one stays silent. True when it is read from a new one now.
pub async fn anew(heard: &mut watch::Receiver<Heard>, doubt: &Notify) -> bool {
    let before = heard.borrow().clone();
    doubt.notify_one();
    let looked = heard.wait_for(|h| h.open && (h.checked, h.opened) != (before.checked, before.opened));
    let looked = tokio::time::timeout(Duration::from_millis(1200), looked).await.is_ok_and(|h| h.is_ok());
    looked && heard.borrow().opened != before.opened
}

/// Goes on for as long as the session lasts. With a doubt the process is looked at again at once.
pub async fn follow(phone: Phone, heard: watch::Sender<Heard>, doubt: Arc<Notify>) {
    let mut pause = 2;
    loop {
        let result = listen(&phone, &heard, &doubt).await;
        pause = if heard.borrow().open { 2 } else { (pause * 2).min(60) };
        heard.send_modify(|h| h.open = false);
        let Err(fail) = result else { continue };
        crate::log!("language", "{}", fail.short());
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(pause)) => {}
            _ = doubt.notified() => {}
        }
    }
}

/// Ends when the phone has started the process anew.
async fn listen(phone: &Phone, heard: &watch::Sender<Heard>, doubt: &Notify) -> Res<()> {
    let process = within(10.0, journal::process(phone, PROCESS)).await?;
    let mut journal = within(10.0, Journal::open(phone, process)).await?;
    // What was told by an earlier process may not be true any more.
    heard.send_modify(|h| (h.open, h.opened, h.language) = (true, h.opened.wrapping_add(1), String::new()));
    loop {
        // The phone may start the process anew, and then nothing would come any more.
        tokio::select! {
            begun = journal.wait() => begun?,
            _ = async { tokio::select! { _ = tokio::time::sleep(Duration::from_secs(30)) => {} _ = doubt.notified() => {} } } => {
                if within(10.0, journal::process(phone, PROCESS)).await? != process {
                    crate::log!("language", "the phone has started its keyboard process anew");
                    return Ok(());
                }
                heard.send_modify(|h| h.checked = h.checked.wrapping_add(1));
                continue;
            }
        };
        if let Some(language) = journal::message(&journal.line().await?).and_then(language) {
            heard.send_modify(|h| (h.language, h.count) = (language, h.count.wrapping_add(1)));
        }
    }
}

/// The language, when the line says that the keyboard now writes in it.
fn language(message: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(message).ok()?;
    let name = text.contains("inputManagerForInputMode").then(|| text.split_once("identifier = "))??.1;
    let end = name.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(name.len());
    (end > 0).then(|| name[..end].to_lowercase())
}
