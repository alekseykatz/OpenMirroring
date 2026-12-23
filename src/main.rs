//! Program start: options, log, a single copy, the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::path::PathBuf;

use openmirroring::config::Config;
use openmirroring::{lang, log, paths, ui::app};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, MB_ICONERROR, MB_OK, MessageBoxW, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, PCWSTR, w};

/// Brings the first copy to the front instead of starting a second one.
fn already_running() -> bool {
    unsafe {
        // Windows closes it together with the program.
        let first = CreateMutexW(None, false, w!("Local\\OpenMirroringWindow"));
        if first.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        if let Ok(window) = FindWindowW(PCWSTR::null(), app::TITLE) {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
    }
    true
}

fn main() {
    let mut options = std::env::args_os().skip(1);
    let mut settings = None;
    while let Some(option) = options.next() {
        if option == "--config" {
            settings = options.next().map(PathBuf::from);
        }
    }
    if settings.is_none() && already_running() {
        return;
    }
    log::open(&paths::data_dir().join("openmirroring.log"));
    std::panic::set_hook(Box::new(|error| {
        // Only the place: the text could tell something about the phone.
        let place = error.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        log::write("app", &format!("unexpected error at {place}"));
    }));
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(w!("OpenMirroring.App")) };
    let config = Config::open(settings);
    lang::choose(config.text("language"));
    if let Err(error) = app::run(config) {
        log::write("app", &format!("the window did not open: {:08x}", error.code().0));
        let text = HSTRING::from(lang::tr("Не удалось открыть окно. Обновите драйвер видеокарты"));
        unsafe { MessageBoxW(None, &text, app::TITLE, MB_OK | MB_ICONERROR) };
    }
}
