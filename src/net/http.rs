//! Downloads a file over HTTPS with the means of Windows, or asks where an address leads.
use std::ffi::c_void;

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> windows::core::Result<Self> {
        if raw.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(Handle(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn failed(text: String) -> windows::core::Error {
    windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32), text)
}

/// A question that was answered, and the number of the answer. The first two only have to live as long.
struct Asked {
    request: Handle,
    _server: Handle,
    _session: Handle,
    status: u32,
}

fn ask(host: &str, path: &str, method: PCWSTR, follow: bool) -> windows::core::Result<Asked> {
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("OpenMirroring"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 15_000, 30_000, 30_000)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Handle::new(WinHttpOpenRequest(server.0, method, &HSTRING::from(path), PCWSTR::null(),
            PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        if !follow {
            WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()))?;
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void), &mut size, std::ptr::null_mut())?;
        Ok(Asked { request, _server: server, _session: session, status })
    }
}

/// Where an address leads, None when there is nothing. Nothing is downloaded.
pub fn leads_to(host: &str, path: &str) -> windows::core::Result<Option<String>> {
    let Asked { ref request, status, .. } = ask(host, path, w!("HEAD"), false)?;
    if status == 404 {
        return Ok(None);
    }
    if !(300..400).contains(&status) {
        return Err(failed(format!("HTTP {status}")));
    }
    let mut text = vec![0u16; 4096];
    let mut size = (text.len() * 2) as u32;
    unsafe {
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_LOCATION, PCWSTR::null(), Some(text.as_mut_ptr() as *mut c_void),
            &mut size, std::ptr::null_mut())?;
    }
    Ok(Some(String::from_utf16_lossy(&text[..size as usize / 2])))
}

/// Blocks until the file is here. The limit guards against an endless answer.
pub fn get(host: &str, path: &str, limit: usize) -> windows::core::Result<Vec<u8>> {
    get_with(host, path, limit, |_| {})
}

/// The same, and tells how many percent are here, when the server says how large the file is.
pub fn get_with(host: &str, path: &str, limit: usize, mut told: impl FnMut(u32)) -> windows::core::Result<Vec<u8>> {
    let Asked { ref request, status, .. } = ask(host, path, w!("GET"), true)?;
    if status != 200 {
        return Err(failed(format!("HTTP {status}")));
    }
    unsafe {
        let (mut whole, mut size, mut last) = (0u32, 4u32, 0);
        if WinHttpQueryHeaders(request.0, WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some(&mut whole as *mut u32 as *mut c_void), &mut size, std::ptr::null_mut()).is_err()
        {
            whole = 0;
        }
        let (mut data, mut buffer) = (Vec::new(), vec![0u8; 256 * 1024]);
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr() as *mut c_void, buffer.len() as u32, &mut read)?;
            if read == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&buffer[..read as usize]);
            if data.len() > limit {
                return Err(failed("the file is too large".into()));
            }
            let percent = (data.len() as u64 * 100).checked_div(whole as u64).unwrap_or(0).min(100) as u32;
            if percent > last {
                last = percent;
                told(percent);
            }
        }
    }
}
