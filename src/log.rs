//! A small log file. Never write the phone's name, codes, keys, addresses or clipboard here.
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

const LIMIT: u64 = 512 * 1024;
static FILE: Mutex<Option<File>> = Mutex::new(None);

pub fn open(path: &std::path::Path) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LIMIT) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    *FILE.lock().unwrap() = OpenOptions::new().create(true).append(true).open(path).ok();
}

pub fn write(area: &str, text: &str) {
    let t = unsafe { GetLocalTime() };
    let line = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} {area}: {text}\r\n",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    if let Some(file) = FILE.lock().unwrap().as_mut() {
        let _ = file.write_all(line.as_bytes());
    }
    #[cfg(debug_assertions)]
    eprint!("{line}");
}

#[macro_export]
macro_rules! log {
    ($area:expr, $($arg:tt)*) => { $crate::log::write($area, &format!($($arg)*)) };
}
