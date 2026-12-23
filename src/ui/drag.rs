//! Drags files out of the window, onto the desktop, into a folder or into another program.
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
use windows::Win32::System::Ole::DROPEFFECT_COPY;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{BHID_DataObject, SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHParseDisplayName};
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, SW_SHOWNOACTIVATE, ShowWindow};
use windows::core::{HSTRING, Result};

use super::menu::popup;
use super::paint::{Kit, rect};
use super::surface::{Surface, place};

const EDGE: f32 = 14.0;

/// The photo at the mouse while its file is still on its way.
pub struct Ghost {
    surface: Surface,
    size: (i32, i32),
}

impl Ghost {
    pub fn show(kit: &Kit, owner: HWND, scale: f32, photo: &ID2D1Bitmap1, (w, h): (f32, f32), at: (i32, i32)) -> Result<Ghost> {
        let size = [w, h].map(|v| ((v + 2.0 * EDGE) * scale).round() as i32);
        let size = (size[0], size[1]);
        let hwnd = popup(owner, around(size, at), true)?;
        let surface = match Surface::new(kit, hwnd) {
            Ok(surface) => surface,
            Err(error) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(error);
            }
        };
        let r = rect(EDGE, EDGE, w, h);
        let mut ghost = Ghost { surface, size };
        ghost.surface.draw(kit, scale, false, |p| {
            p.shadow(r, 8.0, 12.0, 110, 2.0);
            p.within(Some(&kit.squircle(r, 8.0)), 0.92, || p.bitmap(photo, r, 1.0));
        })?;
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Ok(ghost)
    }

    pub fn follow(&self, at: (i32, i32)) {
        place(self.surface.hwnd, around(self.size, at));
    }
}

impl Drop for Ghost {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.surface.hwnd) };
    }
}

fn around((w, h): (i32, i32), at: (i32, i32)) -> RECT {
    let (left, top) = (at.0 - w / 2, at.1 - h / 2);
    RECT { left, top, right: left + w, bottom: top + h }
}

struct Places(Vec<*const ITEMIDLIST>);

impl Drop for Places {
    fn drop(&mut self) {
        self.0.iter().for_each(|place| unsafe { CoTaskMemFree(Some(*place as *const _)) });
    }
}

/// The files the way Explorer hands them over.
pub(super) fn data(files: &[PathBuf]) -> Result<IDataObject> {
    let mut places = Places(Vec::new());
    for file in files {
        let mut place = std::ptr::null_mut();
        unsafe { SHParseDisplayName(&HSTRING::from(file.as_path()), None, &mut place, 0, None) }?;
        places.0.push(place);
    }
    unsafe { SHCreateShellItemArrayFromIDLists(&places.0)?.BindToHandler(None, &BHID_DataObject) }
}

/// Returns when the user lets go. True when somebody has taken the files.
pub fn carry(window: HWND, files: &[PathBuf]) -> Result<bool> {
    let effect = unsafe { SHDoDragDrop(Some(window), &data(files)?, None, DROPEFFECT_COPY) }?;
    Ok(effect.0 != 0)
}
