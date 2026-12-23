//! Finds the iPhone on the local network with the DNS-SD service of Windows. The service listens for the
//! answers itself, so the firewall has nothing to ask the user about.
use std::collections::HashMap;
use std::ffi::c_void;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use windows::Win32::Foundation::DNS_REQUEST_PENDING;
use windows::Win32::NetworkManagement::Dns::{
    DNS_RECORDW, DNS_SERVICE_BROWSE_REQUEST, DNS_SERVICE_BROWSE_REQUEST_0, DNS_SERVICE_CANCEL, DNS_SERVICE_INSTANCE,
    DNS_SERVICE_RESOLVE_REQUEST, DNS_TYPE_PTR, DnsFree, DnsFreeRecordList, DnsServiceBrowse, DnsServiceBrowseCancel,
    DnsServiceFreeInstance, DnsServiceResolve,
};
use windows::core::{PWSTR, w};

/// One device that offers a connection. The identifier changes with time; the tag tells whose it is.
#[derive(Debug, Clone)]
pub struct Found {
    pub identifier: String,
    pub tag: String,
    pub addresses: Vec<SocketAddr>,
}

struct Context {
    found: UnboundedSender<Found>,
    asked: Mutex<HashMap<String, Instant>>,
}

/// Keeps searching until it is dropped.
pub struct Search {
    pub found: UnboundedReceiver<Found>,
    cancel: *mut DNS_SERVICE_CANCEL,
}

// The pointer is only used to cancel the search.
unsafe impl Send for Search {}

impl Search {
    pub fn start() -> std::io::Result<Self> {
        let (sender, found) = unbounded_channel();
        // Windows may call back for a moment after the cancel, so this small context is never freed.
        let context: &'static Context = Box::leak(Box::new(Context { found: sender, asked: Mutex::default() }));
        let cancel = Box::into_raw(Box::new(DNS_SERVICE_CANCEL::default()));
        let request = DNS_SERVICE_BROWSE_REQUEST {
            Version: 1,
            InterfaceIndex: 0,
            QueryName: w!("_remotepairing._tcp.local"),
            Anonymous: DNS_SERVICE_BROWSE_REQUEST_0 { pBrowseCallback: Some(browsed) },
            pQueryContext: context as *const Context as *mut c_void,
        };
        let code = unsafe { DnsServiceBrowse(&request, cancel) };
        if code != DNS_REQUEST_PENDING {
            return Err(std::io::Error::from_raw_os_error(code));
        }
        Ok(Search { found, cancel })
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        unsafe { DnsServiceBrowseCancel(self.cancel) };
    }
}

unsafe extern "system" fn browsed(_status: u32, context: *const c_void, records: *const DNS_RECORDW) {
    let context = unsafe { &*(context as *const Context) };
    let mut next = records;
    while let Some(record) = unsafe { next.as_ref() } {
        if record.wType == DNS_TYPE_PTR.0
            && let Ok(name) = unsafe { record.Data.PTR.pNameHost.to_string() }
        {
            resolve(context, name);
        }
        next = record.pNext;
    }
    if !records.is_null() {
        unsafe { DnsFree(Some(records as *const c_void), DnsFreeRecordList) };
    }
}

fn resolve(context: &'static Context, name: String) {
    let mut asked = context.asked.lock().unwrap();
    if context.found.is_closed() || asked.get(&name).is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
        return;
    }
    let wide: &'static mut [u16] = Box::leak(name.encode_utf16().chain([0]).collect::<Vec<_>>().into_boxed_slice());
    asked.insert(name, Instant::now());
    drop(asked);
    let request = DNS_SERVICE_RESOLVE_REQUEST {
        Version: 1,
        InterfaceIndex: 0,
        QueryName: PWSTR(wide.as_mut_ptr()),
        pResolveCompletionCallback: Some(resolved),
        pQueryContext: context as *const Context as *mut c_void,
    };
    let cancel = Box::into_raw(Box::new(DNS_SERVICE_CANCEL::default()));
    unsafe { DnsServiceResolve(&request, cancel) };
}

unsafe extern "system" fn resolved(_status: u32, context: *const c_void, instance: *const DNS_SERVICE_INSTANCE) {
    let context = unsafe { &*(context as *const Context) };
    let Some(found) = (unsafe { instance.as_ref() }) else { return };
    let text = |p: *mut PWSTR, i: usize| unsafe {
        let value = *p.add(i);
        if value.is_null() { String::new() } else { value.to_string().unwrap_or_default() }
    };
    let mut result = Found { identifier: String::new(), tag: String::new(), addresses: Vec::new() };
    if !found.keys.is_null() && !found.values.is_null() {
        for i in 0..found.dwPropertyCount as usize {
            match text(found.keys, i).as_str() {
                "identifier" => result.identifier = text(found.values, i),
                "authTag" => result.tag = text(found.values, i),
                _ => {}
            }
        }
    }
    if let Some(ip) = unsafe { found.ip4Address.as_ref() } {
        result.addresses.push(SocketAddrV4::new(Ipv4Addr::from(ip.to_ne_bytes()), found.wPort).into());
    }
    if let Some(ip) = unsafe { found.ip6Address.as_ref() } {
        let ip = Ipv6Addr::from(unsafe { ip.IP6Byte });
        let scope = if ip.is_unicast_link_local() { found.dwInterfaceIndex } else { 0 };
        result.addresses.push(SocketAddrV6::new(ip, found.wPort, 0, scope).into());
    }
    unsafe { DnsServiceFreeInstance(instance) };
    if !result.addresses.is_empty() {
        let _ = context.found.send(result);
    }
}
