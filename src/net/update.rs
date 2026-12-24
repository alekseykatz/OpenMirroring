//! Asks GitHub whether there is a newer version, and puts it in the place of this one when the user wants that.
//! Nothing about this computer or the phone is told there.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use windows::core::{PCWSTR, w};

/// Where the newest version can be had.
pub const PAGE: PCWSTR = w!("https://github.com/alekseykatz/OpenMirroring/releases/latest");
const HOST: &str = "github.com";
const RELEASES: &str = "/alekseykatz/OpenMirroring/releases";
const FILE: &str = "OpenMirroring.exe";
/// The sums of the files of a release.
const SUMS: &str = "SHA256SUMS.txt";
/// No program is as large as this.
const LIMIT: usize = 200 << 20;
/// What the files beside the program are called while it is replaced.
const FRESH: &str = ".fresh";
const REPLACED: &str = ".replaced";
/// Tells the new program that it was started by the old one.
pub const UPDATED: &str = "--updated";

/// The parts of a version such as "v1.10".
fn parts(version: &str) -> Option<[u32; 3]> {
    let mut parts = [0; 3];
    let version = version.trim().trim_start_matches(['v', 'V']);
    for (i, part) in version.split('.').enumerate() {
        *parts.get_mut(i)? = part.parse().ok()?;
    }
    Some(parts)
}

/// As it is written for people: "1.1" and not "1.1.0".
pub fn short(version: &str) -> String {
    let version = version.trim().trim_start_matches(['v', 'V']);
    if version.matches('.').count() == 2 { version.trim_end_matches(".0").into() } else { version.into() }
}

/// The version of this program.
pub fn own() -> String {
    short(env!("CARGO_PKG_VERSION"))
}

pub fn is_newer(version: &str, than: &str) -> bool {
    parts(version).zip(parts(than)).is_some_and(|(version, than)| version > than)
}

/// The version in the address of a file that belongs to a release.
fn told(address: &str) -> Option<&str> {
    let (_, rest) = address.split_once("/releases/download/")?;
    rest.split('/').next().filter(|tag| parts(tag).is_some())
}

/// The newest version as its release is called, None when it cannot be asked for. Blocks until the answer is here.
///
/// The address of the newest program leads to the one of its version. The other way, over the interface for programs,
/// is closed after 60 questions an hour, and many people may share one address on the network.
pub fn latest() -> Option<String> {
    let ask = |path: &str| {
        super::http::leads_to(HOST, path).inspect_err(|error| crate::log!("update", "no answer: {}", error.message())).ok()
    };
    let address = ask(&format!("{RELEASES}/latest/download/{FILE}"))??;
    let Some(version) = told(&address) else {
        crate::log!("update", "a strange answer");
        return None;
    };
    // While a release is being made, its program is not there yet.
    if is_newer(version, &own()) && ask(&format!("{RELEASES}/download/{version}/{FILE}"))?.is_none() {
        return Some(own());
    }
    Some(version.into())
}

/// The sum of a file in a list with lines such as "0f3a…  OpenMirroring.exe".
fn sum_of(list: &str, file: &str) -> Option<String> {
    list.trim_start_matches('\u{feff}').lines().find_map(|line| {
        let (sum, name) = line.trim().split_once(char::is_whitespace)?;
        let whole = sum.len() == 64 && sum.bytes().all(|c| c.is_ascii_hexdigit());
        (whole && name.trim().trim_start_matches('*') == file).then(|| sum.to_ascii_lowercase())
    })
}

/// Whether this is the program that the release promises.
fn genuine(data: &[u8], list: &str) -> bool {
    let sum: String = Sha256::digest(data).iter().map(|byte| format!("{byte:02x}")).collect();
    data.starts_with(b"MZ") && sum_of(list, FILE).is_some_and(|wanted| wanted == sum)
}

fn beside(program: &Path, ending: &str) -> PathBuf {
    let mut name = program.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

/// What an update may leave beside the program.
pub fn rests(program: &Path) -> [PathBuf; 2] {
    [FRESH, REPLACED].map(|ending| beside(program, ending))
}

/// Puts a new program in the place of one that may be running: Windows lets it be renamed, but not overwritten.
fn replace(program: &Path, data: &[u8]) -> std::io::Result<()> {
    let (fresh, replaced) = (beside(program, FRESH), beside(program, REPLACED));
    let written = std::fs::File::create(&fresh).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    let done = written.and_then(|_| {
        let _ = std::fs::remove_file(&replaced);
        std::fs::rename(program, &replaced)?;
        // The old one comes back when the new one cannot take its place.
        std::fs::rename(&fresh, program).inspect_err(|_| drop(std::fs::rename(&replaced, program)))
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&fresh);
    }
    done
}

/// Downloads the program of this release and puts it in the place of this one. Returns where it is, None when nothing
/// has changed. Blocks, and tells how many percent are here.
pub fn install(release: &str, told: impl FnMut(u32)) -> Option<PathBuf> {
    let path = |file: &str| format!("{RELEASES}/download/{release}/{file}");
    let failed = |why: &str| crate::log!("update", "not updated: {why}");
    let program = std::env::current_exe().inspect_err(|error| failed(&error.kind().to_string())).ok()?;
    let get = || {
        let list = super::http::get(HOST, &path(SUMS), 64 << 10)?;
        windows::core::Result::Ok((list, super::http::get_with(HOST, &path(FILE), LIMIT, told)?))
    };
    let (list, data) = get().inspect_err(|error| failed(&error.message())).ok()?;
    if !genuine(&data, &String::from_utf8_lossy(&list)) {
        failed("the sum is another one");
        return None;
    }
    replace(&program, &data).inspect_err(|error| failed(&error.kind().to_string())).ok()?;
    crate::log!("update", "{release} is in its place");
    Some(program)
}

/// Starts the new program. It waits until this one is gone.
pub fn start(program: &Path) {
    let same = std::env::args_os().skip(1).filter(|option| option != UPDATED);
    if let Err(error) = std::process::Command::new(program).args(same).arg(UPDATED).spawn() {
        crate::log!("update", "the new program did not start: {}", error.kind());
    }
}

/// Removes what an update has left beside the program. The old one may still be ending.
pub fn tidy() {
    if let Ok(program) = std::env::current_exe() {
        std::thread::spawn(move || tidy_beside(&program, Duration::from_secs(20)));
    }
}

fn tidy_beside(program: &Path, patience: Duration) {
    let end = std::time::Instant::now() + patience;
    for rest in rests(program) {
        while rest.exists() && std::fs::remove_file(&rest).is_err() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// Seconds since 1970.
pub fn clock() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |t| t.as_secs() as f64)
}
