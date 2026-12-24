//! The code that unlocks the phone. When the user saves it, it is on the disk only as Windows has encrypted it for this
//! user. It never shows up in the log or in the settings.
use std::path::Path;

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

const LEAST: usize = 4;
/// iOS takes no more either.
const MOST: usize = 34;
/// The sign and the one above it, beginning with the key 0x2D of USB HID. The key 0x32 is not on this keyboard.
const SIGNS: [&[u8; 2]; 12] = [b"-_", b"=+", b"[{", b"]}", b"\\|", b"  ", b";:", b"'\"", b"`~", b",<", b".>", b"/?"];
/// Something else that this user has encrypted is not taken for a code.
const MARK: &[u8] = b"OpenMirroring code 1";

/// What an English keyboard has: iOS shows that one for the code. Wiped when it is not needed any more.
#[derive(Clone, PartialEq)]
pub struct Code {
    signs: [u8; MOST],
    count: usize,
}

impl Default for Code {
    fn default() -> Self {
        Code { signs: [0; MOST], count: 0 }
    }
}

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Code")
    }
}

fn wipe(bytes: &mut [u8]) {
    bytes.fill(0);
    // Otherwise the compiler could leave it out.
    std::hint::black_box(bytes);
}

impl Drop for Code {
    fn drop(&mut self) {
        wipe(&mut self.signs);
        self.count = 0;
    }
}

impl Code {
    /// False when it is not on that keyboard, or there are too many.
    pub fn push(&mut self, sign: char) -> bool {
        if !matches!(sign, ' '..='~') || self.count == MOST {
            return false;
        }
        self.signs[self.count] = sign as u8;
        self.count += 1;
        true
    }

    pub fn pop(&mut self) {
        if self.count > 0 {
            self.count -= 1;
            self.signs[self.count] = 0;
        }
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn complete(&self) -> bool {
        self.count >= LEAST
    }

    /// Whether the language of the keyboard matters for it.
    pub fn letters(&self) -> bool {
        !self.signs[..self.count].iter().all(u8::is_ascii_digit)
    }

    /// Whether Enter has to follow. Codes of four and six digits need none.
    pub fn enter(&self) -> bool {
        self.letters() || !matches!(self.count, 4 | 6)
    }

    /// The keys for it, as USB HID numbers them, each with whether Shift is held.
    pub fn keys(&self) -> Vec<(bool, u16)> {
        self.signs[..self.count].iter().map(|sign| match sign {
            b'1'..=b'9' => (false, 0x1E + (sign - b'1') as u16),
            b'0' => (false, 0x27),
            b'a'..=b'z' => (false, 0x04 + (sign - b'a') as u16),
            b'A'..=b'Z' => (true, 0x04 + (sign - b'A') as u16),
            b' ' => (false, 0x2C),
            sign => match b"!@#$%^&*()".iter().position(|above| above == sign) {
                Some(place) => (true, 0x1E + place as u16),
                None => {
                    let place = SIGNS.iter().position(|key| key.contains(sign)).unwrap_or(0);
                    (SIGNS[place][1] == *sign, 0x2D + place as u16)
                }
            },
        }).collect()
    }
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 }
}

/// Copies what Windows gives back, and wipes it there.
fn take(given: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if given.pbData.is_null() {
        return Vec::new();
    }
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(given.pbData, given.cbData as usize);
        let copy = bytes.to_vec();
        wipe(bytes);
        LocalFree(Some(HLOCAL(given.pbData as *mut _)));
        copy
    }
}

/// Only the same user on the same computer can open it again.
fn seal(code: &Code) -> Option<Vec<u8>> {
    // Always equally long, so that the file does not tell how many signs there are.
    let mut plain = [0u8; MOST + 1];
    plain[0] = code.count as u8;
    plain[1..].copy_from_slice(&code.signs);
    let mut sealed = CRYPT_INTEGER_BLOB::default();
    let done = unsafe {
        CryptProtectData(&blob(&plain), PCWSTR::null(), Some(&blob(MARK)), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut sealed)
    };
    wipe(&mut plain);
    done.ok()?;
    Some(take(sealed)).filter(|sealed| !sealed.is_empty())
}

fn open(sealed: &[u8]) -> Option<Code> {
    let mut opened = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptUnprotectData(&blob(sealed), None, Some(&blob(MARK)), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut opened) }.ok()?;
    let mut plain = take(opened);
    let mut code = Code::default();
    let count = plain.first().map_or(0, |count| *count as usize);
    // An earlier version had room for fewer.
    let whole = count < plain.len() && plain[1..=count].iter().all(|sign| code.push(*sign as char));
    wipe(&mut plain);
    (whole && code.complete()).then_some(code)
}

pub fn save(file: &Path, code: &Code) -> bool {
    let Some(sealed) = seal(code).filter(|_| code.complete()) else { return false };
    let temp = file.with_extension("code.tmp");
    let done = std::fs::write(&temp, sealed).and_then(|_| std::fs::rename(&temp, file));
    if let Err(error) = &done {
        crate::log!("code", "cannot be saved: {:?}", error.kind());
        let _ = std::fs::remove_file(&temp);
    }
    done.is_ok()
}

pub fn load(file: &Path) -> Option<Code> {
    open(&std::fs::read(file).ok()?)
}

/// True when nothing is left.
pub fn forget(file: &Path) -> bool {
    let _ = std::fs::remove_file(file);
    !file.exists()
}
