//! The encrypted tunnel to the iPhone and its services.
use std::collections::HashMap;
use std::net::SocketAddr;
use std::os::windows::io::AsRawSocket;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use idevice::remote_pairing::{
    PeerDevice, RemotePairingClient, RpPairingFile, RpPairingSocket, connect_tls_psk_tunnel_native,
};
use idevice::rsd::RsdHandshake;
use idevice::tcp::adapter::Adapter;
use idevice::tcp::handle::{AdapterHandle, UdpSocketHandle};
use idevice::{ReadWrite, RsdService};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::sleep;
use windows::Win32::Networking::WinSock::{SOCKET, WSAIoctl};

use super::find::{Found, Search};
use super::pair::{NAME, Pair};
use super::{Fail, Res, within};

pub type Wire = Box<dyn ReadWrite>;
type Control = RemotePairingClient<RpPairingSocket<TcpStream>>;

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

/// Finds one of the paired phones and connects to it. Returns the place of its pair in the list as well.
///
/// When a connection ends, the phone changes its name on the network. For a quarter of a minute Windows then asks
/// for the old one and gets no answer, while the phone is still at the old address. So go there at once.
pub async fn connect(pairs: &[Pair]) -> Res<(Phone, usize)> {
    let doors = Doors { pairs, alone: Mutex::default(), refusal: Default::default() };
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
}

impl Doors<'_> {
    async fn knock(&self, index: usize, address: SocketAddr) -> Option<(Phone, usize)> {
        let stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(address)).await.ok()?.ok()?;
        let _alone = self.alone.lock().await;
        // Boxed: the handshake is large, and two of them would not fit on the stack.
        match within(12.0, Box::pin(open(stream, address, &self.pairs[index].file))).await {
            Ok(phone) => {
                self.pairs[index].remember(address);
                Some((phone, index))
            }
            Err(fail) => {
                crate::log!("net", "cannot connect: {}", fail.short());
                *self.refusal.lock().unwrap() = Some(fail);
                None
            }
        }
    }

    /// Where the phones were the last time.
    async fn known(&self) -> (Phone, usize) {
        for _ in 0..12 {
            for (index, pair) in self.pairs.iter().enumerate() {
                if let Some(address) = pair.address()
                    && let Some(phone) = self.knock(index, address).await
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
                    for address in &found.addresses {
                        if let Some(phone) = self.knock(index, *address).await {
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
        sleep(REFUSED).await;
        if self.refusal.lock().unwrap().is_none() {
            sleep(NOT_FOUND).await;
        }
        self.refusal.lock().unwrap().take().unwrap_or_else(|| Fail::Link(-996, "the phone was not found".into()))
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

async fn open(stream: TcpStream, address: SocketAddr, keys: &RpPairingFile) -> Res<Phone> {
    stream.set_nodelay(true)?;
    let mut control = RemotePairingClient::new(RpPairingSocket::new(stream), NAME);
    control.attempt_pair_verify().await?;
    control.validate_pairing(&mut keys.clone()).await?;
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
