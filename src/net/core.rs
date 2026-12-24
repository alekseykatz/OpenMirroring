//! Commands of Apple's CoreDevice services.
use std::future::poll_fn;
use std::pin::pin;

use futures_core::Stream;
use idevice::RemoteXpcClient;
use idevice::xpc::{Dictionary, XPCObject};
use uuid::Uuid;

use super::phone::{Phone, Wire};
use super::{Fail, Res};

const VERSION: [u64; 2] = [629, 3];
const BUSY: i64 = 9022;

pub fn text(value: &str) -> XPCObject {
    XPCObject::String(value.into())
}

pub fn dict<const N: usize>(items: [(&str, XPCObject); N]) -> XPCObject {
    XPCObject::Dictionary(items.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
}

pub struct Service {
    wire: RemoteXpcClient<Wire>,
}

impl Service {
    pub async fn open(phone: &Phone, name: &str) -> Res<Self> {
        let mut wire = RemoteXpcClient::new(phone.open(name).await?).await?;
        wire.do_handshake().await?;
        Ok(Service { wire })
    }

    async fn send(&mut self, feature: &str, input: XPCObject, action: Option<&str>) -> Res<()> {
        let version = dict([
            ("components", XPCObject::Array(VERSION.map(XPCObject::UInt64).to_vec())),
            ("originalComponentsCount", XPCObject::Int64(VERSION.len() as i64)),
            ("stringValue", text("629.3")),
        ]);
        let mut request = Dictionary::new();
        let mut add = |key: &str, value: XPCObject| request.insert(key.to_string(), value);
        add("CoreDevice.CoreDeviceDDIProtocolVersion", XPCObject::Int64(2));
        add("CoreDevice.coreDeviceVersion", version);
        add("CoreDevice.deviceIdentifier", text(&Uuid::new_v4().to_string()));
        add("CoreDevice.input", input);
        add("CoreDevice.invocationIdentifier", text(&Uuid::new_v4().to_string()));
        add("CoreDevice.featureIdentifier", text(feature));
        add("CoreDevice.action", dict([]));
        if let Some(action) = action {
            add("CoreDevice.actionIdentifier", text(action));
        }
        Ok(self.wire.send_object(request, true).await?)
    }

    /// For a service that takes its requests as they are.
    pub async fn plain(&mut self, request: XPCObject) -> Res<plist::Value> {
        self.wire.send_object(request, true).await?;
        Ok(self.wire.recv().await?)
    }

    /// The same without waiting: what comes back is heard with `hear`.
    pub async fn tell(&mut self, request: XPCObject) -> Res<()> {
        Ok(self.wire.send_object(request, true).await?)
    }

    /// The next message, whichever way it comes.
    pub async fn hear(&mut self) -> Res<plist::Dictionary> {
        Ok(self.wire.recv_any().await?.into_dictionary().unwrap_or_default())
    }

    /// Runs a command and returns what the phone answers.
    pub async fn call(&mut self, feature: &str, input: XPCObject, action: Option<&str>) -> Res<plist::Dictionary> {
        Ok(self.ask(feature, input, action).await?.into_dictionary().unwrap_or_default())
    }

    /// The same for an answer that may be a list.
    pub async fn ask(&mut self, feature: &str, input: XPCObject, action: Option<&str>) -> Res<plist::Value> {
        self.send(&format!("com.apple.coredevice.feature.{feature}"), input,
            action.map(|a| format!("com.apple.coredevice.action.{a}")).as_deref()).await?;
        let mut reply = self.wire.recv_any().await?.into_dictionary().unwrap_or_default();
        reply.remove("CoreDevice.output").ok_or_else(|| refusal(&reply))
    }

    /// Subscribes to a feature that keeps sending news.
    pub async fn watch(&mut self, feature: &str) -> Res<()> {
        let proxy = dict([("sideChannel", XPCObject::Uuid(Uuid::new_v4()))]);
        let input = dict([("actualInput", dict([])), ("streamProxy", proxy)]);
        self.send(&format!("com.apple.coredevice.feature.{feature}"), input, None).await
    }

    /// The next news of the subscription.
    pub async fn news(&mut self) -> Res<Vec<plist::Value>> {
        let mut reply = self.wire.recv_any().await?.into_dictionary().unwrap_or_default();
        let status = reply.remove("CoreDevice.XPCMessageKey.sideChannelStatus").and_then(|s| s.into_dictionary());
        let elements = status.as_ref()
            .and_then(|s| s.get("pushing"))
            .and_then(|p| p.as_dictionary())
            .and_then(|p| p.get("elements"))
            .and_then(|e| e.as_array());
        elements.cloned().ok_or_else(|| refusal(&reply))
    }

    /// Receives the file that the last answer announced.
    pub async fn file(&mut self, size: usize, mut write: impl FnMut(&[u8]) -> std::io::Result<()>) -> Res<()> {
        let mut chunks = pin!(self.wire.iter_file_chunks(size, 0));
        while let Some(chunk) = poll_fn(|cx| chunks.as_mut().poll_next(cx)).await {
            write(&chunk?)?;
        }
        Ok(())
    }
}

fn refusal(reply: &plist::Dictionary) -> Fail {
    let error = reply.get("CoreDevice.error").and_then(|e| e.as_dictionary());
    let code = error.and_then(|e| e.get("code"))
        .and_then(|c| c.as_signed_integer().or(c.as_unsigned_integer().map(|v| v as i64)));
    match code {
        Some(BUSY) => Fail::Busy,
        _ => Fail::Device(code.unwrap_or(0), format!("{reply:?}")),
    }
}
