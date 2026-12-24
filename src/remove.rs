//! Takes the program off the computer when the user wants that: the program itself, its data, the shortcuts to it and
//! what Windows has noted about it. The films and files of the user stay.
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE, HANDLE_FLAG_INHERIT, HWND, SetHandleInformation};
use windows::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_DELETE, FILE_SHARE_READ};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile, STGM_READ,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegDeleteKeyValueW, RegEnumValueW, RegOpenKeyExW,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_QuickLaunch, IShellItem, IShellLinkW, IStartMenuPinnedList,
    SHCreateItemFromParsingName, ShellExecuteW, ShellLink, StartMenuPin,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW, SW_HIDE};
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, Result, w};

use crate::config::Config;
use crate::lang::{self, tr};
use crate::net::update;
use crate::paths;
use crate::ui::app::{TITLE, files_folder, known_folder, records_folder};

/// Tells a copy of the program what it has to remove.
pub const REMOVE: &str = "--remove";

/// The program under this name is known to the taskbar.
pub const NAME: PCWSTR = w!("OpenMirroring.App");

/// Where Windows notes the programs that were used.
const NOTES: [PCWSTR; 8] = [
    w!("Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache"),
    w!("Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Compatibility Assistant\\Store"),
    w!("Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers"),
    w!("Software\\Microsoft\\DirectX\\UserGpuPreferences"),
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FeatureUsage\\AppBadgeUpdated"),
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FeatureUsage\\AppLaunch"),
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FeatureUsage\\AppSwitched"),
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FeatureUsage\\ShowJumpView"),
];

/// What the firewall lets through or not.
const RULES: PCWSTR = w!("SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy\\FirewallRules");

/// A running program cannot delete itself. A copy of it among the temporary files does that as soon as this one has
/// ended, and Windows deletes the copy when nobody uses it any more.
pub fn start() {
    let Ok(program) = std::env::current_exe() else { return };
    if let Err(error) = copy(&program) {
        crate::log!("remove", "no copy: {}", error.kind());
        tell(&[program, paths::place()]);
    }
}

fn copy(program: &Path) -> std::io::Result<()> {
    let folder = std::env::temp_dir();
    let copy = folder.join(format!("OpenMirroring-{}.exe", std::process::id()));
    std::fs::copy(program, &copy)?;
    let hold = std::fs::OpenOptions::new().access_mode(DELETE.0).share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0).open(&copy)?;
    // The copy holds itself from now on.
    unsafe { SetHandleInformation(HANDLE(hold.as_raw_handle()), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }?;
    Command::new(&copy).arg(REMOVE).arg(program).current_dir(folder).spawn().map(drop)
}

/// The work of the copy.
pub fn finish(program: &Path) {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    lang::choose(Config::open(None).text("language"));
    // Never anything else than this very program.
    let own = std::env::current_exe().and_then(std::fs::read).ok();
    let left = if own.is_some() && own == std::fs::read(program).ok() {
        // These stay when there is anything in them.
        let folders = [records_folder(), files_folder()];
        let links = [(FOLDERID_Desktop, false), (FOLDERID_Programs, true), (FOLDERID_QuickLaunch, true)]
            .iter().flat_map(|(folder, deep)| links(&known_folder(folder), program, *deep)).collect::<Vec<_>>();
        links.iter().for_each(|link| drop(unpin(link)));
        let left = clean(program, &paths::place(), links, Duration::from_secs(20));
        folders.iter().for_each(|folder| drop(std::fs::remove_dir(folder)));
        forget(program);
        left
    } else {
        vec![program.into()]
    };
    if !left.is_empty() {
        tell(&left);
    }
    // The copy can only be deleted after it has ended, so somebody else holds it for two seconds more.
    let _ = Command::new(system("waitfor.exe")).args(["/t", "2", "OpenMirroring"]).creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn tell(left: &[PathBuf]) {
    let text = left.iter().fold(tr("Не всё удалось удалить. Удалите сами:").to_string(), |text, path| {
        format!("{text}\n{}", path.display())
    });
    unsafe { MessageBoxW(None, &HSTRING::from(text), TITLE, MB_OK | MB_ICONWARNING | MB_SETFOREGROUND) };
}

/// Deletes all of that, and returns what is still there. The program has to end first.
fn clean(program: &Path, data: &Path, links: Vec<PathBuf>, patience: Duration) -> Vec<PathBuf> {
    let end = Instant::now() + patience;
    let mut all = vec![program.to_path_buf()];
    all.extend(update::rests(program));
    all.push(data.into());
    all.extend(links);
    all.retain(|path| !gone(path, end));
    all
}

fn gone(path: &Path, end: Instant) -> bool {
    loop {
        let done = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
        if done.is_ok() || !path.exists() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn lower(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// The shortcuts to the program in a folder, however they are called.
fn links(folder: &Path, program: &Path, deep: bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if deep {
                found.extend(links(&path, program, deep));
            }
        } else if path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("lnk"))
            && leads_to(&path).is_ok_and(|to| lower(&to) == lower(program))
        {
            found.push(path);
        }
    }
    found
}

fn leads_to(link: &Path) -> Result<PathBuf> {
    let mut path = [0u16; 1024];
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.cast::<IPersistFile>()?.Load(&HSTRING::from(link), STGM_READ)?;
        shell.GetPath(&mut path, std::ptr::null_mut(), 0)?;
    }
    let length = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    Ok(String::from_utf16_lossy(&path[..length]).into())
}

/// Takes it from the taskbar and the start menu.
fn unpin(link: &Path) -> Result<()> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(link), None)?;
        let list: IStartMenuPinnedList = CoCreateInstance(&StartMenuPin, None, CLSCTX_INPROC_SERVER)?;
        list.RemoveFromList(&item)
    }
}

/// Removes the notes of Windows about the program.
fn forget(program: &Path) {
    let path = program.to_string_lossy();
    let names = [HSTRING::from(&*path), format!("{path}.FriendlyAppName").into(), format!("{path}.ApplicationCompany").into()];
    for key in NOTES {
        for name in names.iter().map(|name| PCWSTR(name.as_ptr())).chain([NAME]) {
            let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name) };
        }
    }
}

/// Whether the firewall has rules for the program. Windows makes them when it asks the user about it.
fn has_rules(program: &Path) -> bool {
    let wanted = format!("|app={}|", lower(program));
    let (mut name, mut rule) = (vec![0u16; 1 << 14], vec![0u16; 1 << 15]);
    let (mut key, mut number, mut found) = (HKEY::default(), 0, false);
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, RULES, None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return false;
        }
        while !found {
            let (mut length, mut size) = (name.len() as u32, rule.len() as u32 * 2);
            let done = RegEnumValueW(key, number, Some(PWSTR(name.as_mut_ptr())), &mut length, None, None,
                Some(rule.as_mut_ptr().cast()), Some(&mut size));
            if done == ERROR_SUCCESS {
                found = String::from_utf16_lossy(&rule[..size as usize / 2]).to_lowercase().contains(&wanted);
            } else if done != ERROR_MORE_DATA {
                break;
            }
            number += 1;
        }
        let _ = RegCloseKey(key);
    }
    found
}

/// Removes these rules. Windows asks the user whether it may, and everything else is removed in any case.
pub fn close_firewall(window: HWND) {
    let Some(program) = std::env::current_exe().ok().filter(|program| has_rules(program)) else { return };
    let options = HSTRING::from(format!("advfirewall firewall delete rule name=all program=\"{}\"", program.display()));
    unsafe { ShellExecuteW(Some(window), w!("runas"), &HSTRING::from(&*system("netsh.exe")), &options, PCWSTR::null(), SW_HIDE) };
}

/// A program of Windows itself.
fn system(file: &str) -> PathBuf {
    let mut folder = [0u16; 260];
    let length = unsafe { GetSystemDirectoryW(Some(&mut folder)) } as usize;
    PathBuf::from(String::from_utf16_lossy(&folder[..length.min(folder.len())])).join(file)
}
