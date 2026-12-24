//! Which language the keyboard of the phone has. The phone writes every change into its journal. Only the lines of the
//! keyboard process are asked for, and nothing but the short name of the language is taken from them.
use std::sync::Arc;
use std::time::Duration;

use idevice::Idevice;
use plist::Value;
use tokio::sync::{Notify, watch};
use windows::Win32::Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME};

use super::phone::Phone;
use super::{Fail, Res, within};

const SERVICE: &str = "com.apple.os_trace_relay.shim.remote";
const PROCESS: &str = "kbd";
/// The fixed part at the beginning of every line, and where the lengths of the texts stand in it.
const HEAD: usize = 129;
const LENGTHS: usize = 107;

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
    let process = within(10.0, keyboard(phone)).await?;
    let (mut line, _) = within(10.0, ask(phone, "StartActivity", process)).await?;
    // What was told by an earlier process may not be true any more.
    heard.send_modify(|h| (h.open, h.opened, h.language) = (true, h.opened.wrapping_add(1), String::new()));
    loop {
        // The phone may start the process anew, and then nothing would come any more.
        let first = tokio::select! {
            first = line.read_raw(1) => first?,
            _ = async { tokio::select! { _ = tokio::time::sleep(Duration::from_secs(30)) => {} _ = doubt.notified() => {} } } => {
                if within(10.0, keyboard(phone)).await? != process {
                    crate::log!("language", "the phone has started its keyboard process anew");
                    return Ok(());
                }
                heard.send_modify(|h| h.checked = h.checked.wrapping_add(1));
                continue;
            }
        };
        if first.first() != Some(&2) {
            return Err(Fail::Link(-980, "a strange line in the journal".into()));
        }
        let size = line.read_raw(4).await?;
        let entry = line.read_raw(u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize).await?;
        if let Some(language) = message(&entry).and_then(language) {
            heard.send_modify(|h| (h.language, h.count) = (language, h.count.wrapping_add(1)));
        }
    }
}

/// The number of the keyboard process.
async fn keyboard(phone: &Phone) -> Res<i64> {
    let (_, answer) = ask(phone, "PidList", -1).await?;
    let named = |about: &Value| about.as_dictionary().and_then(|a| a.get("ProcessName")?.as_string()) == Some(PROCESS);
    answer.as_dictionary().and_then(|a| a.get("Payload")?.as_dictionary())
        .and_then(|all| all.iter().find(|(_, about)| named(about))?.0.parse().ok())
        .ok_or_else(|| Fail::Link(-981, "no keyboard process".into()))
}

/// Opens the journal and asks it for something.
async fn ask(phone: &Phone, request: &str, process: i64) -> Res<(Idevice, Value)> {
    let mut line = Idevice::new(phone.open(SERVICE).await?, "");
    line.rsd_checkin().await?;
    let question: plist::Dictionary = [
        ("Request", Value::from(request)), ("Pid", process.into()),
        ("MessageFilter", 65_535i64.into()), ("StreamFlags", 60i64.into()),
    ].into_iter().map(|(key, value)| (key.to_string(), value)).collect();
    let wrong = |e: plist::Error| Fail::Link(-982, e.to_string());
    let mut body = Vec::new();
    Value::from(question).to_writer_binary(&mut body).map_err(wrong)?;
    line.send_raw(&[&(body.len() as u32).to_be_bytes()[..], &body].concat()).await?;
    line.read_raw(1).await?;
    let size = line.read_raw(4).await?;
    let answer = line.read_raw(u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize).await?;
    Ok((line, Value::from_reader(std::io::Cursor::new(answer)).map_err(wrong)?))
}

/// The text of a line: after the fixed part come the names of the process and of the library.
fn message(entry: &[u8]) -> Option<&[u8]> {
    let length = |at: usize| Some(u16::from_le_bytes([*entry.get(at)?, *entry.get(at + 1)?]) as usize);
    let (library, text) = (length(LENGTHS)?, length(LENGTHS + 2)?);
    let rest = entry.get(HEAD..)?;
    let start = rest.iter().position(|byte| *byte == 0)? + 1 + library;
    rest.get(start..start + text)
}

/// The language, when the line says that the keyboard now writes in it.
fn language(message: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(message).ok()?;
    let name = text.contains("inputManagerForInputMode").then(|| text.split_once("identifier = "))??.1;
    let end = name.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(name.len());
    (end > 0).then(|| name[..end].to_lowercase())
}
