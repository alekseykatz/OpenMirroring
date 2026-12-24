//! Whether other windows hide this one completely. When in doubt it counts as visible.
use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWINDOWATTRIBUTE, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, RGN_ERROR};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GWL_EXSTYLE, GWL_STYLE, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowRect, IsIconic,
    IsWindowVisible, WS_CAPTION, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TRANSPARENT,
};

/// What of these places is not under the cover.
fn beside(places: Vec<RECT>, cover: RECT) -> Vec<RECT> {
    let mut rest = Vec::with_capacity(places.len() + 3);
    for r in places {
        let (left, right) = (cover.left.clamp(r.left, r.right), cover.right.clamp(r.left, r.right));
        let (top, bottom) = (cover.top.clamp(r.top, r.bottom), cover.bottom.clamp(r.top, r.bottom));
        if left >= right || top >= bottom {
            rest.push(r);
            continue;
        }
        let parts = [
            RECT { bottom: top, ..r }, RECT { top: bottom, ..r },
            RECT { left: r.left, right: left, top, bottom }, RECT { left: right, right: r.right, top, bottom },
        ];
        rest.extend(parts.into_iter().filter(|r| r.left < r.right && r.top < r.bottom));
    }
    rest
}

fn attribute<T: Default>(window: HWND, which: DWMWINDOWATTRIBUTE) -> Option<T> {
    let mut value = T::default();
    let size = size_of::<T>() as u32;
    unsafe { DwmGetWindowAttribute(window, which, &mut value as *mut T as *mut c_void, size) }.ok()?;
    Some(value)
}

/// The place where nothing can be seen through this window.
fn solid(window: HWND, front: HWND) -> Option<RECT> {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        let (style, more) = (GetWindowLongW(window, GWL_STYLE) as u32, GetWindowLongW(window, GWL_EXSTYLE) as u32);
        // Such windows may be transparent.
        if more & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP).0 != 0 {
            return None;
        }
        // Something without a frame may be drawn over everything by a game or a driver. In front it is a film or a game.
        if style & WS_CAPTION.0 != WS_CAPTION.0 && window != front {
            return None;
        }
        // On another desktop, or cut into some shape.
        if attribute::<u32>(window, DWMWA_CLOAKED) != Some(0) || GetWindowRgnBox(window, &mut RECT::default()) != RGN_ERROR {
            return None;
        }
    }
    attribute(window, DWMWA_EXTENDED_FRAME_BOUNDS)
}

pub fn hidden(window: HWND) -> bool {
    let mut whole = RECT::default();
    if unsafe { GetWindowRect(window, &mut whole) }.is_err() {
        return false;
    }
    let (mut rest, mut above, front) = (vec![whole], window, unsafe { GetForegroundWindow() });
    if front == window {
        return false;
    }
    // The order may change meanwhile, so there is an end in any case.
    for _ in 0..2000 {
        let Ok(next) = (unsafe { GetWindow(above, GW_HWNDPREV) }) else { return false };
        above = next;
        if let Some(cover) = solid(next, front) {
            rest = beside(rest, cover);
            if rest.is_empty() {
                return true;
            }
        }
    }
    false
}
