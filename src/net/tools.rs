//! What the phone does besides touches: it turns its light down and up, records its screen, and stays awake.
//! It has its own task, so a long download never holds up the mouse.
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use idevice::core_device::{ButtonState, IndigoHidClient};
use idevice::diagnostics_relay::DiagnosticsRelayClient;
use idevice::xpc::XPCObject;
use tokio::sync::mpsc::Receiver;
use tokio::time::sleep;
use uuid::Uuid;

use super::core::{Service, dict, text};
use super::phone::{Phone, Wire};
use super::session::{Event, Events};
use super::{Fail, Res, within};

const CAPTURE: &str = "com.apple.coredevice.screencaptureservice";
/// The keys for the brightness that keyboards have.
const BRIGHTER: u64 = 0x6F;
const DARKER: u64 = 0x70;
/// iOS knows 16 steps of brightness.
const STEPS: u32 = 16;

#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    /// Turns the screen of the phone itself down. The picture here stays as it is.
    Dim,
    /// Turns it up again to this level, or half way when the level is not known.
    Undim(Option<i64>),
    RecordStart,
    /// Saves the recording in this folder.
    RecordStop(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Done,
    /// The level before the screen was turned down, when the phone tells it.
    Dimmed(Option<i64>),
    File(PathBuf),
}

pub struct Tools {
    phone: Phone,
    recording: Option<Uuid>,
    /// The screen is turned down; inside is the level before.
    dimmed: Option<Option<i64>>,
}

/// How bright the screen of the phone is now.
fn level(registry: &plist::Dictionary) -> Option<i64> {
    let brightness = registry.get("IODisplayParameters")?.as_dictionary()?.get("brightness")?.as_dictionary()?;
    let value = brightness.get("value")?;
    value.as_signed_integer().or(value.as_unsigned_integer().map(|v| v as i64))
}

/// The brightness of the phone's own screen.
struct Lamp {
    keys: IndigoHidClient<Wire>,
    registry: DiagnosticsRelayClient,
}

impl Lamp {
    async fn open(phone: &Phone) -> Res<Lamp> {
        Ok(Lamp { keys: phone.client().await?, registry: phone.client().await? })
    }

    async fn level(&mut self) -> Option<i64> {
        within(2.0, async {
            Ok(self.registry.ioregistry(None, Some("AppleARMBacklight"), None).await?)
        }).await.ok().flatten().as_ref().and_then(level)
    }

    /// The level once it has stopped changing: iOS turns the light up and down softly.
    async fn settled(&mut self) -> Option<i64> {
        let mut last = self.level().await?;
        for _ in 0..8 {
            sleep(Duration::from_millis(70)).await;
            let now = self.level().await?;
            if now == last {
                break;
            }
            last = now;
        }
        Some(last)
    }

    async fn press(&mut self, key: u64, times: u32) -> Res<()> {
        const CONSUMER: u64 = 0x0C;
        for _ in 0..times {
            self.keys.send_button(CONSUMER, key, ButtonState::Down).await?;
            sleep(Duration::from_millis(25)).await;
            self.keys.send_button(CONSUMER, key, ButtonState::Up).await?;
            sleep(Duration::from_millis(15)).await;
        }
        Ok(())
    }

    /// Back to the level before. In a hurry it does not wait for every step to settle. A locked phone does not react,
    /// which is an error.
    async fn restore(&mut self, before: Option<i64>, hurry: bool) -> Res<()> {
        let Some(before) = before else { return self.press(BRIGHTER, STEPS / 2).await };
        let (mut done, mut first) = (0, None);
        while done < STEPS {
            let now = if hurry { self.level().await } else { self.settled().await };
            let Some(now) = now else { return self.press(BRIGHTER, (STEPS / 2).saturating_sub(done)).await };
            first.get_or_insert(now);
            if now >= before - before / 30 {
                break;
            }
            let times = if now < before / 4 && !hurry { 2 } else { 1 };
            self.press(BRIGHTER, times).await?;
            done += times;
        }
        let now = self.level().await;
        crate::log!("dim", "back after {done} steps, level {before} before, {now:?} now");
        if done >= STEPS && now <= first { Err(Fail::Link(-979, "the phone did not react".into())) } else { Ok(()) }
    }
}

impl Tools {
    pub fn new(phone: Phone) -> Self {
        Tools { phone, recording: None, dimmed: None }
    }

    pub async fn run(mut self, mut jobs: Receiver<Job>, events: Events) {
        while let Some(job) = jobs.recv().await {
            let limit = if matches!(job, Job::RecordStop(_)) { 180.0 } else { 25.0 };
            let result = within(limit, self.carry_out(job.clone())).await;
            if let Err(fail) = &result {
                crate::log!("tools", "{}: {}", job.name(), fail.short());
            }
            events(Event::Tool(job, result.ok()));
        }
        // The phone would go on recording for two hours, and stay dark.
        let (recording, dimmed) = (self.recording.take(), self.dimmed.take());
        let cancel = async {
            if let Some(id) = recording {
                let _ = within(3.0, async {
                    let input = dict([("recordingID", XPCObject::Uuid(id))]);
                    self.capture().await?.call("screenrecording", input, Some("cancelscreenrecording")).await
                }).await;
            }
        };
        let light = async {
            if let Some(before) = dimmed {
                let done = within(3.5, async { Lamp::open(&self.phone).await?.restore(before, true).await }).await;
                if done.is_ok() {
                    events(Event::Tool(Job::Undim(before), Some(Outcome::Done)));
                }
            }
        };
        tokio::join!(cancel, light);
    }

    async fn capture(&self) -> Res<Service> {
        Service::open(&self.phone, CAPTURE).await
    }

    async fn carry_out(&mut self, job: Job) -> Res<Outcome> {
        Ok(match job {
            Job::Dim => {
                let mut lamp = Lamp::open(&self.phone).await?;
                let before = match self.dimmed {
                    Some(before) => before,
                    None => lamp.level().await,
                };
                self.dimmed = Some(before);
                lamp.press(DARKER, STEPS).await?;
                crate::log!("dim", "level {before:?} before, {:?} now", lamp.settled().await);
                Outcome::Dimmed(before)
            }
            Job::Undim(before) => {
                Lamp::open(&self.phone).await?.restore(before, false).await?;
                self.dimmed = None;
                Outcome::Done
            }
            Job::RecordStart => {
                self.start_recording().await?;
                Outcome::Done
            }
            Job::RecordStop(folder) => Outcome::File(self.save_recording(&folder).await?),
        })
    }

    async fn start_recording(&mut self) -> Res<()> {
        if self.recording.is_some() {
            return Ok(());
        }
        let input = dict([
            ("displayUniqueID", XPCObject::Null),
            ("codec", text("hevc")),
            ("maskPolicy", text("ignored")),
            ("wakeDisplay", XPCObject::Bool(true)),
        ]);
        let reply = self.capture().await?.call("screenrecording", input, Some("startscreenrecording")).await?;
        let id = reply.get("recordingID").and_then(|v| v.as_string()).and_then(|v| Uuid::parse_str(v).ok());
        self.recording = Some(id.ok_or_else(|| Fail::Link(-987, "no recording number".into()))?);
        Ok(())
    }

    async fn save_recording(&mut self, folder: &PathBuf) -> Res<PathBuf> {
        let id = self.recording.take().ok_or_else(|| Fail::Link(-986, "nothing is being recorded".into()))?;
        let mut service = self.capture().await?;
        let input = dict([("recordingID", XPCObject::Uuid(id))]);
        let reply = service.call("screenrecording", input, Some("stopscreenrecording")).await?;
        let size = length(&reply).ok_or_else(|| Fail::Link(-985, "no recording size".into()))?;
        std::fs::create_dir_all(folder)?;
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let name = format!("iPhone {:04}-{:02}-{:02} {:02}.{:02}.{:02} {:06x}.mp4", t.wYear, t.wMonth, t.wDay,
            t.wHour, t.wMinute, t.wSecond, rand::random::<u32>() & 0xFFFFFF);
        let target = folder.join(name);
        // A file that is not complete must not look like a recording.
        let part = target.with_extension("mp4.part");
        let mut file = std::fs::File::create_new(&part)?;
        let mut written = 0;
        service.file(size, |chunk| {
            written += chunk.len();
            file.write_all(chunk)
        }).await?;
        drop(file);
        if written != size {
            return Err(Fail::Link(-984, "the recording is not complete".into()));
        }
        std::fs::rename(&part, &target)?;
        Ok(target)
    }
}

fn length(reply: &plist::Dictionary) -> Option<usize> {
    let number = |v: &plist::Value| v.as_unsigned_integer().or(v.as_signed_integer().map(|v| v as u64));
    let transfer = reply.get("fileTransfer")?.as_dictionary()?;
    let size = transfer.get("expectedLength").and_then(number)
        .or_else(|| transfer.get("data")?.as_dictionary()?.get("s").and_then(number))?;
    (size > 0).then_some(size as usize)
}

impl Job {
    pub fn name(&self) -> &'static str {
        match self {
            Job::Dim => "dim",
            Job::Undim(_) => "undim",
            Job::RecordStart => "record",
            Job::RecordStop(_) => "record/stop",
        }
    }
}

/// Turns the phone up that an earlier connection has left turned down. Tries again until the phone reacts.
pub async fn light_up(phone: Phone, before: Option<i64>, events: Events) {
    for _ in 0..100 {
        let done = within(15.0, async { Lamp::open(&phone).await?.restore(before, false).await }).await;
        let Err(fail) = done else { return events(Event::Tool(Job::Undim(before), Some(Outcome::Done))) };
        crate::log!("dim", "still dark: {}", fail.short());
        sleep(Duration::from_secs(5)).await;
    }
}

/// Keeps the phone from falling asleep for as long as this task runs.
pub async fn keep_awake(phone: Phone) {
    loop {
        if let Err(fail) = within(15.0, stay_awake(&phone)).await {
            crate::log!("tools", "keep awake: {}", fail.short());
        }
        tokio::time::sleep(Duration::from_secs(120)).await;
    }
}

async fn stay_awake(phone: &Phone) -> Res<()> {
    let stream = phone.open("com.apple.mobile.assertion_agent.shim.remote").await?;
    let mut wire = idevice::Idevice::new(stream, super::pair::NAME);
    wire.rsd_checkin().await?;
    let mut request = plist::Dictionary::new();
    let mut add = |key: &str, value: plist::Value| request.insert(key.into(), value);
    add("CommandKey", "CommandCreateAssertion".into());
    add("AssertionTypeKey", "PreventUserIdleSystemSleep".into());
    add("AssertionNameKey", "OpenMirroring".into());
    add("AssertionTimeoutKey", 300.into());
    add("AssertionDetailKey", "Screen mirroring".into());
    let mut body = Vec::new();
    plist::Value::Dictionary(request).to_writer_xml(&mut body).map_err(|e| Fail::Link(-983, e.to_string()))?;
    let mut message = (body.len() as u32).to_be_bytes().to_vec();
    message.extend(body);
    wire.send_raw(&message).await?;
    let size = wire.read_raw(4).await?;
    let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize;
    if size > 65536 {
        return Err(Fail::Link(-982, "unexpected answer".into()));
    }
    wire.read_raw(size).await?;
    // The phone drops the wish when the connection closes, so keep it until the next one.
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(180)).await;
        drop(wire);
    });
    Ok(())
}
