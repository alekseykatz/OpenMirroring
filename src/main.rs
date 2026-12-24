//! Program start: options, log, a single copy, the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::path::PathBuf;
use std::time::{Duration, Instant};

use openmirroring::config::Config;
use openmirroring::net::update;
use openmirroring::{lang, log, paths, remove, ui::app};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, MB_ICONERROR, MB_OK,
    MessageBoxW, PostMessageW, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, PCWSTR, w};

/// Brings the first copy to the front instead of starting a second one. After an update the first one is just ending,
/// so it is waited for.
fn already_running(updated: bool) -> bool {
    let end = Instant::now() + Duration::from_secs(if updated { 40 } else { 0 });
    unsafe {
        loop {
            // Windows closes it together with the program.
            let first = CreateMutexW(None, false, w!("Local\\OpenMirroringWindow"));
            if first.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS {
                return false;
            }
            if let Ok(first) = first {
                let _ = CloseHandle(first);
            }
            if Instant::now() >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if let Ok(window) = FindWindowW(PCWSTR::null(), app::TITLE) {
            if !IsWindowVisible(window).as_bool() {
                // It is in the tray, and comes back by itself.
                let mut process = 0;
                GetWindowThreadProcessId(window, Some(&mut process));
                let _ = AllowSetForegroundWindow(process);
                let _ = PostMessageW(Some(window), app::OPEN, WPARAM(0), LPARAM(0));
                return true;
            }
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
    let (mut settings, mut updated) = (None, false);
    while let Some(option) = options.next() {
        if option == "--config" {
            settings = options.next().map(PathBuf::from);
        } else if option == update::UPDATED {
            updated = true;
        } else if option == remove::REMOVE {
            return options.next().into_iter().for_each(|program| remove::finish(&PathBuf::from(program)));
        }
    }
    if settings.is_none() && already_running(updated) {
        return;
    }
    update::tidy();
    log::open(&paths::data_dir().join("openmirroring.log"));
    std::panic::set_hook(Box::new(|error| {
        // Only the place: the text could tell something about the phone.
        let place = error.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        log::write("app", &format!("unexpected error at {place}"));
    }));
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(remove::NAME) };
    let config = Config::open(settings);
    lang::choose(config.text("language"));
    if let Err(error) = app::run(config, updated) {
        log::write("app", &format!("the window did not open: {:08x}", error.code().0));
        let text = HSTRING::from(lang::tr("Не удалось открыть окно. Обновите драйвер видеокарты"));
        unsafe { MessageBoxW(None, &text, app::TITLE, MB_OK | MB_ICONERROR) };
    }
}
