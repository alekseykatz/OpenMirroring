//! Everything that talks to the iPhone.
pub mod apps;
pub mod clipboard;
pub mod core;
pub mod find;
pub mod front;
pub mod give;
pub mod grab;
pub mod hid;
pub mod http;
pub mod image;
pub mod journal;
pub mod language;
pub mod lock;
pub mod names;
pub mod offer;
pub mod pair;
pub mod phone;
pub mod rtp;
pub mod session;
pub mod stream;
pub mod tools;
pub mod update;

use idevice::IdeviceError;

/// Why something did not work.
#[derive(Debug, Clone)]
pub enum Fail {
    /// The camera or the microphone of the phone is in use, for example during a call.
    Busy,
    /// The phone refused, with its own error number.
    Device(i64, String),
    /// The connection failed, with the error number of the library.
    Link(i32, String),
    /// The phone does not know the pair.
    Stranger,
    /// A sentence for the user.
    Text(&'static str),
}

pub type Res<T> = Result<T, Fail>;

impl Fail {
    /// For the log: without the text, which could name the phone or its address.
    pub fn short(&self) -> String {
        match self {
            Fail::Busy => "busy".into(),
            Fail::Device(code, _) => format!("the phone refused ({code})"),
            Fail::Link(code, _) => format!("connection error {code}"),
            Fail::Stranger => "the phone does not know this pair".into(),
            Fail::Text(text) => (*text).into(),
        }
    }
}

impl From<IdeviceError> for Fail {
    fn from(error: IdeviceError) -> Self {
        Fail::Link(error.code(), format!("{error}: {error:?}"))
    }
}

impl From<std::io::Error> for Fail {
    fn from(error: std::io::Error) -> Self {
        Fail::Link(-1000 - error.raw_os_error().unwrap_or(0), error.to_string())
    }
}

/// Runs a step with a time limit.
pub async fn within<T>(seconds: f64, step: impl Future<Output = Res<T>>) -> Res<T> {
    match tokio::time::timeout(std::time::Duration::from_secs_f64(seconds), step).await {
        Ok(result) => result,
        Err(_) => Err(Fail::Link(-999, "timed out".into())),
    }
}
