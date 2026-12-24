//! The pair of this computer and the iPhone: the saved keys and the creation of a new pair.
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use idevice::remote_pairing::{
    PAIRABLE_HOST_SERVICE_TYPE, PairableHost, PairableHostInfo, PeerDevice, RpPairingFile, RpPairingSocket,
};
use mdns_sd::{ServiceDaemon, ServiceInfo};
use plist::{Dictionary, Value};
use tokio::net::TcpListener;

use super::{Fail, Res};

/// What the iPhone shows as the name of this computer.
pub const NAME: &str = "OpenMirroring";
const TIMEOUT: Duration = Duration::from_secs(300);

pub struct Pair {
    pub file: RpPairingFile,
    /// Recognises the phone on the network, whatever it calls itself today.
    pub irk: Vec<u8>,
    pub name: String,
    path: PathBuf,
}

/// The port on which an iPhone usually waits for connections.
const USUAL_PORT: u16 = 49152;

fn address_file(pair: &Path) -> PathBuf {
    pair.with_extension("address")
}

impl Pair {
    /// Where the code of this phone is kept, when the user has saved it.
    pub fn code_file(&self) -> PathBuf {
        self.path.with_extension("code")
    }

    /// Where the phone was the last time.
    pub fn address(&self) -> Option<SocketAddr> {
        std::fs::read_to_string(address_file(&self.path)).ok()?.trim().parse().ok()
    }

    pub fn remember(&self, address: SocketAddr) {
        if self.address() != Some(address) {
            let _ = std::fs::write(address_file(&self.path), address.to_string());
        }
    }
}

pub fn load(path: &Path) -> Option<Pair> {
    let saved = Value::from_file(path).ok()?.into_dictionary()?;
    let text = |key: &str| saved.get(key).and_then(Value::as_string).unwrap_or("").to_string();
    let irk = saved.get("peer_alt_irk").and_then(Value::as_data).unwrap_or(&[]).to_vec();
    let mut keys = Dictionary::new();
    for key in ["public_key", "private_key"] {
        keys.insert(key.into(), saved.get(key)?.clone());
    }
    keys.insert("identifier".into(), Value::String(text("host_identifier")));
    keys.insert("alt_irk".into(), Value::Data(irk.clone()));
    let mut bytes = Vec::new();
    Value::Dictionary(keys).to_writer_xml(&mut bytes).ok()?;
    let file = RpPairingFile::from_bytes(&bytes).ok()?;
    (irk.len() == 16).then(|| Pair { file, irk, name: text("peer_name"), path: path.into() })
}

pub fn load_all() -> Vec<Pair> {
    crate::paths::pair_files().iter().filter_map(|path| load(path)).collect()
}

fn save(folder: &Path, file: &RpPairingFile, host: &PairableHostInfo, peer: &PeerDevice) -> Res<PathBuf> {
    let udid = &peer.remotepairing_udid;
    if udid.is_empty() || !udid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(Fail::Link(-998, "unexpected device identifier".into()));
    }
    let mut keys = Dictionary::new();
    let text = |value: &str| Value::String(value.to_string());
    keys.insert("public_key".into(), Value::Data(file.public_key_bytes()));
    keys.insert("private_key".into(), Value::Data(file.private_key_bytes()));
    keys.insert("remote_unlock_host_key".into(), text(""));
    keys.insert("host_identifier".into(), text(&file.identifier));
    keys.insert("host_alt_irk".into(), Value::Data(host.alt_irk.to_vec()));
    keys.insert("peer_alt_irk".into(), Value::Data(peer.alt_irk.clone()));
    keys.insert("peer_udid".into(), text(udid));
    keys.insert("peer_model".into(), text(&peer.model));
    keys.insert("peer_name".into(), text(&peer.name));
    let path = folder.join(format!("remote_{udid}.plist"));
    let temp = path.with_extension("tmp");
    Value::Dictionary(keys).to_file_xml(&temp).map_err(|e| Fail::Link(-998, e.to_string()))?;
    std::fs::rename(&temp, &path)?;
    Ok(path)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Waiting,
    Code(String),
    Done,
    Timeout,
    Failed,
}

/// Lets the iPhone find this computer and pair with it. Ends with Done, Timeout or Failed.
pub async fn create(report: impl Fn(Stage) + Send + Sync + 'static) {
    let report = Arc::new(report);
    report(Stage::Waiting);
    let stage = match tokio::time::timeout(TIMEOUT, serve(report.clone())).await {
        Err(_) => Stage::Timeout,
        Ok(Ok(())) => Stage::Done,
        Ok(Err(fail)) => {
            crate::log!("pair", "failed: {}", fail.short());
            Stage::Failed
        }
    };
    report(stage);
}

/// Withdraws the announcement when the pairing ends in any way.
struct Announcement(ServiceDaemon);

impl Drop for Announcement {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}

async fn serve(report: Arc<impl Fn(Stage) + Send + Sync + 'static>) -> Res<()> {
    let mdns = |e: mdns_sd::Error| Fail::Link(-997, e.to_string());
    let host = PairableHostInfo::generate(NAME, "Mac17,7");
    let mut file = RpPairingFile::generate(NAME);
    file.identifier = uuid::Uuid::new_v4().to_string().to_uppercase();
    let listener = TcpListener::bind("0.0.0.0:0").await?;
    let port = listener.local_addr()?.port();
    let records = host.mdns_txt_records(&file.identifier);
    let records: Vec<(&str, &str)> = records.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let service = ServiceInfo::new(PAIRABLE_HOST_SERVICE_TYPE, &file.identifier,
        &format!("{}.local.", file.identifier), "", port, &records[..]).map_err(mdns)?.enable_addr_auto();
    let daemon = Announcement(ServiceDaemon::new().map_err(mdns)?);
    daemon.0.set_service_name_len_max(30).map_err(mdns)?;
    daemon.0.register(service).map_err(mdns)?;
    loop {
        let (stream, phone) = listener.accept().await?;
        let _ = stream.set_nodelay(true);
        let shown = Arc::new(Mutex::new(false));
        let (tell, seen) = (report.clone(), shown.clone());
        let mut side = PairableHost::new(RpPairingSocket::new_device(stream), host.clone());
        let result = side.accept(&mut file, move |code| {
            *seen.lock().unwrap() = true;
            tell(Stage::Code(code));
            async {}
        }).await;
        match result {
            Ok(peer) => {
                let path = save(&crate::paths::phone_dir(), &file, &host, &peer)?;
                if let Some(pair) = load(&path) {
                    pair.remember(SocketAddr::new(phone.ip(), USUAL_PORT));
                }
                return Ok(());
            }
            // Before the code is on the screen the phone may only be looking around.
            Err(_) if !*shown.lock().unwrap() => continue,
            Err(error) => return Err(error.into()),
        }
    }
}
