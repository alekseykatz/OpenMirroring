//! The encrypted tunnel to the iPhone and its services.
use std::collections::HashMap;
use std::net::SocketAddr;
use std::os::windows::io::AsRawSocket;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use idevice::remote_pairing::{
    PeerDevice, RemotePairingClient, RpPairingFile, RpPairingSocket, RpPairingSocketProvider, connect_tls_psk_tunnel_native,
};
use idevice::rsd::RsdHandshake;
use idevice::tcp::adapter::Adapter;
use idevice::tcp::handle::{AdapterHandle, UdpSocketHandle};
use idevice::{IdeviceError, ReadWrite, RsdService};
use serde::Serialize;
use tokio::net::TcpStream;
use tokio::sync::{Mutex, Notify};
use tokio::time::sleep;
use windows::Win32::Networking::WinSock::{SOCKET, WSAIoctl};

use super::find::{Found, Search};
use super::pair::{NAME, Pair};
use super::{Fail, Res, within};

pub type Wire = Box<dyn ReadWrite>;
type Control = RemotePairingClient<Ear>;
type Socket = RpPairingSocket<TcpStream>;
type Later<'a, T> = Pin<Box<dyn Future<Output = Result<T, IdeviceError>> + Send + 'a>>;

/// The connection the library talks through. It hears the number of a refusal, which the library keeps to itself.
#[derive(Debug)]
struct Ear {
    socket: Socket,
    refused: Arc<AtomicU8>,
}

impl RpPairingSocketProvider for Ear {
    fn send_plain(&mut self, value: impl Serialize, number: usize) -> Later<'_, ()> {
        self.socket.send_plain(value, number)
    }

    fn send_encrypted(&mut self, data: Vec<u8>, number: usize) -> Later<'_, ()> {
        self.socket.send_encrypted(data, number)
    }

    fn recv_plain<'a>(&'a mut self) -> Later<'a, plist::Value> {
        Box::pin(async move {
            let message = self.socket.recv_plain().await?;
            if let Some(number) = refusal(&message) {
                self.refused.store(number, Relaxed);
            }
            Ok(message)
        })
    }

    fn serialize_bytes(bytes: &[u8]) -> plist::Value {
        Socket::serialize_bytes(bytes)
    }

    fn deserialize_bytes(value: plist::Value) -> Option<Vec<u8>> {
        Socket::deserialize_bytes(value)
    }
}

/// The number with which the phone refuses a pair: a list of kind, length and contents, where 7 is an error.
fn refusal(message: &plist::Value) -> Option<u8> {
    let data = ["event", "_0", "pairingData", "_0", "data"].iter().try_fold(message, |at, key| at.as_dictionary()?.get(key))?;
    let bytes = Socket::deserialize_bytes(data.clone())?;
    let mut rest = &bytes[..];
    while let [kind, size, more @ ..] = rest {
        let (contents, next) = more.split_at_checked(*size as usize)?;
        if *kind == 7 {
            return contents.first().copied();
        }
        rest = next;
    }
    None
}

#[derive(Default)]
struct Offered {
    ports: HashMap<String, u16>,
    properties: HashMap<String, plist::Value>,
}

/// Cheap to clone: every copy uses the same tunnel.
#[derive(Clone)]
pub struct Phone {
    adapter: AdapterHandle,
    rsd_port: u16,
    offered: Arc<RwLock<Offered>>,
    /// The tunnel lives only as long as the connection that opened it.
    _control: Arc<Mutex<Control>>,
    /// Where it was opened, and with which keys.
    door: Arc<(SocketAddr, RpPairingFile)>,
}

/// How long to go on when the phone was there but has refused, and how much longer when it was not even found.
const REFUSED: Duration = Duration::from_secs(15);
const NOT_FOUND: Duration = Duration::from_secs(25);
/// Before the phone is asked a second time whether it really does not know the pair.
const ONCE_MORE: Duration = Duration::from_millis(1500);
/// Somebody was there but hung up at once. An iPhone does that when the last pair was removed on it; it says nothing
/// else about it, and it is not announced on the network any more.
const HUNG_UP: i32 = -988;

/// Finds one of the paired phones and connects to it. Returns the place of its pair in the list as well.
///
/// When a connection ends, the phone changes its name on the network. For a quarter of a minute Windows then asks
/// for the old one and gets no answer, while the phone is still at the old address. So go there at once.
pub async fn connect(pairs: &[Pair]) -> Res<(Phone, usize)> {
    let doors = Doors::new(pairs);
    tokio::select! {
        phone = doors.known() => Ok(phone),
        phone = doors.searched() => Ok(phone),
        fail = doors.patience() => Err(fail),
    }
}

struct Doors<'a> {
    pairs: &'a [Pair],
    /// One attempt at a time, or there would be two tunnels.
    alone: Mutex<()>,
    refusal: std::sync::Mutex<Option<Fail>>,
    signs: std::sync::Mutex<Vec<Sign>>,
    /// Every pair is gone, there is nothing left to wait for.
    all_gone: Notify,
}

/// What speaks for it that the pair was removed on the phone.
#[derive(Default, Clone)]
struct Sign {
    /// Where the phone itself was found. Then whoever else is at its old address does not count.
    found: Vec<SocketAddr>,
    /// How often in a row the pair was not known, and how often the phone hung up.
    strange: u32,
    hung_up: u32,
}

impl Sign {
    fn note(&mut self, address: SocketAddr, fail: &Fail) {
        if !self.found.is_empty() && !self.found.contains(&address) {
            return;
        }
        match fail {
            Fail::Stranger => self.strange += 1,
            Fail::Link(HUNG_UP, _) => self.hung_up += 1,
            _ => (self.strange, self.hung_up) = (0, 0),
        }
    }

    /// Hanging up says less than an answer, so it has to go on for some eight seconds.
    fn gone(&self) -> bool {
        self.strange >= if self.found.is_empty() { 3 } else { 2 } || self.hung_up >= 5
    }
}

impl<'a> Doors<'a> {
    fn new(pairs: &'a [Pair]) -> Self {
        let signs = std::sync::Mutex::new(vec![Sign::default(); pairs.len()]);
        Doors { pairs, alone: Mutex::default(), refusal: Default::default(), signs, all_gone: Notify::new() }
    }

    async fn knock(&self, index: usize, address: SocketAddr) -> Res<(Phone, usize)> {
        let result = self.enter(index, address).await;
        if let Err(fail) = &result {
            let mut signs = self.signs.lock().unwrap();
            signs[index].note(address, fail);
            if signs.iter().all(Sign::gone) {
                self.all_gone.notify_one();
            }
        }
        result
    }

    async fn enter(&self, index: usize, address: SocketAddr) -> Res<(Phone, usize)> {
        let stream = within(3.0, async { Ok(TcpStream::connect(address).await?) }).await?;
        let _alone = self.alone.lock().await;
        // Boxed: the handshake is large, and two of them would not fit on the stack.
        match within(12.0, Box::pin(open(stream, address, &self.pairs[index].file))).await {
            Ok(phone) => {
                self.pairs[index].remember(address);
                Ok((phone, index))
            }
            Err(fail) => {
                crate::log!("net", "cannot connect: {}", fail.short());
                *self.refusal.lock().unwrap() = Some(fail.clone());
                Err(fail)
            }
        }
    }

    /// Goes to the phone itself, which was recognised on the network. If it does not know the pair, it is asked twice.
    async fn visit(&self, index: usize, address: SocketAddr) -> Option<(Phone, usize)> {
        match self.knock(index, address).await {
            Err(Fail::Stranger) => {
                sleep(ONCE_MORE).await;
                self.knock(index, address).await.ok()
            }
            result => result.ok(),
        }
    }

    /// Where the phones were the last time.
    async fn known(&self) -> (Phone, usize) {
        for _ in 0..12 {
            for (index, pair) in self.pairs.iter().enumerate() {
                if let Some(address) = pair.address()
                    && let Ok(phone) = self.knock(index, address).await
                {
                    return phone;
                }
            }
            sleep(Duration::from_secs(2)).await;
        }
        std::future::pending().await
    }

    async fn searched(&self) -> (Phone, usize) {
        loop {
            // Begins anew from time to time, because a question about an old name is never answered.
            let end = tokio::time::Instant::now() + Duration::from_secs(6);
            match Search::start() {
                Ok(mut search) => while let Ok(Some(found)) = tokio::time::timeout_at(end, search.found.recv()).await {
                    let Some(index) = self.pairs.iter().position(|p| belongs(&found, p)) else { continue };
                    {
                        let sign = &mut self.signs.lock().unwrap()[index];
                        if sign.found.is_empty() {
                            // Until now it was not certain who had answered.
                            (sign.strange, sign.hung_up) = (0, 0);
                        }
                        sign.found.clone_from(&found.addresses);
                    }
                    for address in &found.addresses {
                        if let Some(phone) = self.visit(index, *address).await {
                            return phone;
                        }
                    }
                },
                Err(error) => crate::log!("net", "no search: {}", Fail::from(error).short()),
            }
            tokio::time::sleep_until(end).await;
        }
    }

    async fn patience(&self) -> Fail {
        let wait = async {
            sleep(REFUSED).await;
            if self.refusal.lock().unwrap().is_none() {
                sleep(NOT_FOUND).await;
            }
        };
        tokio::select! {
            _ = wait => {}
            _ = self.all_gone.notified() => {}
        }
        if self.signs.lock().unwrap().iter().any(Sign::gone) {
            return Fail::Stranger;
        }
        match self.refusal.lock().unwrap().take() {
            None | Some(Fail::Stranger) => Fail::Link(-996, "the phone was not found".into()),
            Some(fail) => fail,
        }
    }
}

pub fn belongs(found: &Found, pair: &Pair) -> bool {
    PeerDevice::validate_auth_tag(&pair.irk, &found.identifier, &found.tag)
}

/// Windows confirms only every second packet, or a lone one after some 40 ms. The phone may wait for that with the next
/// part of a picture, so here every packet is confirmed at once. Without it everything works as before.
fn confirm_at_once(stream: &TcpStream) -> bool {
    const SIO_TCP_SET_ACK_FREQUENCY: u32 = 0x98000017;
    let (each, mut size) = (1u32, 0);
    unsafe {
        WSAIoctl(SOCKET(stream.as_raw_socket() as usize), SIO_TCP_SET_ACK_FREQUENCY, Some(&raw const each as *const _),
            size_of::<u32>() as u32, None, 0, &mut size, None, None) == 0
    }
}

/// Whether the other side ended the connection, which is something else than a network that does not work.
fn hung_up(error: &IdeviceError) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    matches!(error, IdeviceError::Socket(error) if matches!(error.kind(), BrokenPipe | ConnectionAborted | ConnectionReset | UnexpectedEof))
}

async fn open(stream: TcpStream, address: SocketAddr, keys: &RpPairingFile) -> Res<Phone> {
    stream.set_nodelay(true)?;
    let refused = Arc::new(AtomicU8::new(0));
    let mut control = RemotePairingClient::new(Ear { socket: Socket::new(stream), refused: refused.clone() }, NAME);
    let greeted = control.attempt_pair_verify().await;
    let checked = match greeted {
        Ok(_) => control.validate_pairing(&mut keys.clone()).await,
        Err(error) => Err(error),
    };
    if let Err(error) = checked {
        let number = refused.load(Relaxed);
        if number != 0 {
            crate::log!("net", "the pair was not accepted: {number}, error {}.{}", error.code(), error.sub_code());
        }
        return Err(match number {
            0 if hung_up(&error) => Fail::Link(HUNG_UP, "the phone hung up".into()),
            // Later, unavailable and busy.
            0 | 3 | 6 | 7 => error.into(),
            _ => Fail::Stranger,
        });
    }
    let port = control.create_tcp_listener().await?;
    let stream = TcpStream::connect(SocketAddr::new(address.ip(), port)).await;
    let stream = match (stream, address) {
        (Ok(stream), _) => stream,
        // A link-local address needs its network card as well.
        (Err(_), SocketAddr::V6(mut v6)) => {
            v6.set_port(port);
            TcpStream::connect(v6).await?
        }
        (Err(error), _) => return Err(error.into()),
    };
    stream.set_nodelay(true)?;
    if !confirm_at_once(&stream) {
        crate::log!("net", "packets are confirmed in the usual way");
    }
    let tunnel = connect_tls_psk_tunnel_native(stream, control.encryption_key()).await?;
    let bad = |_| Fail::Link(-995, "unexpected tunnel address".into());
    let ours = tunnel.info.client_address.parse().map_err(bad)?;
    let theirs = tunnel.info.server_address.parse().map_err(bad)?;
    let (mtu, rsd_port) = (tunnel.info.mtu as usize, tunnel.info.server_rsd_port);
    let mut adapter = Adapter::new(Box::new(tunnel.into_inner()), ours, theirs);
    adapter.set_mss(mtu.saturating_sub(60).max(500));
    let phone = Phone {
        adapter: adapter.to_async_handle(),
        rsd_port,
        offered: Arc::default(),
        _control: Arc::new(Mutex::new(control)),
        door: Arc::new((address, keys.clone())),
    };
    phone.refresh().await?;
    Ok(phone)
}

impl Phone {
    pub async fn handshake(&self) -> Res<RsdHandshake> {
        let stream = self.adapter.clone().connect(self.rsd_port).await?;
        Ok(RsdHandshake::new(stream).await?)
    }

    /// Opens one more tunnel to the same phone. This one stays as it is.
    pub fn again(&self) -> Pin<Box<dyn Future<Output = Res<Phone>> + Send>> {
        let door = self.door.clone();
        Box::pin(async move {
            let stream = within(3.0, async { Ok(TcpStream::connect(door.0).await?) }).await?;
            within(12.0, open(stream, door.0, &door.1)).await
        })
    }

    /// Asks which services there are. The developer image adds some.
    pub async fn refresh(&self) -> Res<()> {
        let list = self.handshake().await?;
        let ports = list.services.iter().map(|(name, s)| (name.clone(), s.port)).collect();
        *self.offered.write().unwrap() = Offered { ports, properties: list.properties };
        Ok(())
    }

    pub fn offers(&self, service: &str) -> bool {
        self.offered.read().unwrap().ports.contains_key(service)
    }

    pub fn property(&self, key: &str) -> Option<plist::Value> {
        self.offered.read().unwrap().properties.get(key).cloned()
    }

    /// The iOS version as (27, 1).
    pub fn version(&self) -> (u32, u32) {
        let text = self.property("OSVersion").and_then(|v| v.into_string()).unwrap_or_default();
        let mut parts = text.split('.').map(|p| p.parse().unwrap_or(0));
        (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
    }

    pub async fn open(&self, service: &str) -> Res<Wire> {
        let port = self.offered.read().unwrap().ports.get(service).copied();
        let port = port.ok_or_else(|| Fail::Link(-994, format!("no service {service}")))?;
        Ok(Box::new(self.adapter.clone().connect(port).await?))
    }

    /// Boxed, because the compiler cannot prove otherwise that the task may change its thread.
    pub fn client<T: RsdService + Send + 'static>(&self) -> Pin<Box<dyn Future<Output = Res<T>> + Send>> {
        let phone = self.clone();
        Box::pin(async move {
            let stream = phone.open(&T::rsd_service_name()).await?;
            Ok(T::from_stream(stream).await?)
        })
    }

    pub fn adapter(&self) -> AdapterHandle {
        self.adapter.clone()
    }

    pub async fn udp(&self) -> Res<UdpSocketHandle> {
        Ok(self.adapter.bind_udp(0).await?)
    }

    /// The address of this computer and of the phone inside the tunnel.
    pub fn addresses(&self) -> (String, String) {
        (self.adapter.host_ip().to_string(), self.adapter.peer_ip().to_string())
    }

    /// Whether the phone itself still answers.
    pub async fn alive(&self) -> bool {
        let mut adapter = self.adapter.clone();
        within(5.0, async { Ok(adapter.connect(self.rsd_port).await?) }).await.is_ok()
    }

    pub async fn close(&self) {
        let mut adapter = self.adapter.clone();
        let _ = within(1.0, async { Ok(adapter.close().await?) }).await;
    }
}
