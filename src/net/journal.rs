//! The journal of the phone. Only the lines of one process are asked for, and only the one line that somebody looks for
//! is used: nothing of it is kept.
use idevice::Idevice;
use plist::Value;

use super::phone::Phone;
use super::{Fail, Res};

const SERVICE: &str = "com.apple.os_trace_relay.shim.remote";
/// The fixed part at the beginning of every line, and where the lengths of the texts stand in it.
const HEAD: usize = 129;
const LENGTHS: usize = 107;

pub struct Journal(Idevice);

impl Journal {
    pub async fn open(phone: &Phone, process: i64) -> Res<Journal> {
        Ok(Journal(ask(phone, "StartActivity", process).await?.0))
    }

    /// Until the next line begins. Nothing is lost when that is given up.
    pub async fn wait(&mut self) -> Res<()> {
        match self.0.read_raw(1).await?.first() {
            Some(2) => Ok(()),
            _ => Err(Fail::Link(-980, "a strange line in the journal".into())),
        }
    }

    /// The rest of the line that has begun.
    pub async fn line(&mut self) -> Res<Vec<u8>> {
        let size = self.0.read_raw(4).await?;
        Ok(self.0.read_raw(u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize).await?)
    }
}

/// The number of a process.
pub async fn process(phone: &Phone, name: &str) -> Res<i64> {
    let (_, answer) = ask(phone, "PidList", -1).await?;
    let named = |about: &Value| about.as_dictionary().and_then(|a| a.get("ProcessName")?.as_string()) == Some(name);
    answer.as_dictionary().and_then(|a| a.get("Payload")?.as_dictionary())
        .and_then(|all| all.iter().find(|(_, about)| named(about))?.0.parse().ok())
        .ok_or_else(|| Fail::Link(-981, "no such process".into()))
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
pub fn message(entry: &[u8]) -> Option<&[u8]> {
    let length = |at: usize| Some(u16::from_le_bytes([*entry.get(at)?, *entry.get(at + 1)?]) as usize);
    let (library, text) = (length(LENGTHS)?, length(LENGTHS + 2)?);
    let rest = entry.get(HEAD..)?;
    let start = rest.iter().position(|byte| *byte == 0)? + 1 + library;
    rest.get(start..start + text)
}
