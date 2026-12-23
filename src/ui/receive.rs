//! Takes files that are dragged onto the window from Explorer or another program.
use std::cell::Cell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result, implement};

#[derive(Debug, PartialEq)]
pub enum Drag {
    /// Files are held over the window.
    Over,
    Away,
    /// At this place of the screen.
    Dropped(Vec<PathBuf>, (i32, i32)),
}

#[implement(IDropTarget)]
struct Target {
    /// Whether files are wanted now.
    may: Box<dyn Fn() -> bool>,
    tell: Box<dyn Fn(Drag)>,
    welcome: Cell<bool>,
}

fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn files(data: &IDataObject) -> Vec<PathBuf> {
    unsafe {
        let Ok(mut medium) = data.GetData(&format()) else { return Vec::new() };
        let list = HDROP(medium.u.hGlobal.0);
        let names = (0..DragQueryFileW(list, u32::MAX, None)).map(|i| {
            let mut name = vec![0u16; DragQueryFileW(list, i, None) as usize + 1];
            let length = DragQueryFileW(list, i, Some(&mut name)) as usize;
            PathBuf::from(OsString::from_wide(&name[..length]))
        }).collect();
        ReleaseStgMedium(&mut medium);
        names
    }
}

impl Target {
    /// Answers whether the files may be dropped here; the program that brings them shows that at the mouse.
    fn answer(&self, effect: *mut DROPEFFECT) {
        unsafe {
            let copy = self.welcome.get() && (*effect).0 & DROPEFFECT_COPY.0 != 0;
            *effect = if copy { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let known = data.as_ref().is_some_and(|data| unsafe { data.QueryGetData(&format()) }.is_ok());
        self.welcome.set(known && (self.may)());
        if self.welcome.get() {
            (self.tell)(Drag::Over);
        }
        self.answer(effect);
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.answer(effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        (self.tell)(Drag::Away);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.answer(effect);
        // The other program waits for this to return, so everything else happens later.
        (self.tell)(match data.as_ref() {
            Some(data) if self.welcome.get() => Drag::Dropped(files(data), (at.x, at.y)),
            _ => Drag::Away,
        });
        Ok(())
    }
}

pub fn listen(window: HWND, may: impl Fn() -> bool + 'static, tell: impl Fn(Drag) + 'static) -> Result<()> {
    let target: IDropTarget = Target { may: Box::new(may), tell: Box::new(tell), welcome: Cell::new(false) }.into();
    unsafe { RegisterDragDrop(window, &target) }
}

pub fn stop(window: HWND) {
    let _ = unsafe { RevokeDragDrop(window) };
}
