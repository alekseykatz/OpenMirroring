//! Downloads a file over HTTPS with the means of Windows.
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

/// Blocks until the file is here. The limit guards against an endless answer.
pub fn get(host: &str, path: &str, limit: usize) -> windows::core::Result<Vec<u8>> {
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("OpenMirroring"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 15_000, 30_000, 30_000)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Handle::new(WinHttpOpenRequest(server.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(),
            PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void), &mut size, std::ptr::null_mut())?;
        let failed = |text: String| windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32), text);
        if status != 200 {
            return Err(failed(format!("HTTP {status}")));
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
        }
    }
}
