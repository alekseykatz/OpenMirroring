//! The icon beside the clock, for as long as the window is closed and the phone stays connected.
use windows::Win32::Foundation::HWND;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetSystemMetrics, HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LoadIconW, LoadImageW, SM_CXSMICON,
    SM_CYSMICON,
};
use windows::core::PCWSTR;

pub struct Tray {
    window: HWND,
}

fn about(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() }
}

impl Tray {
    /// Windows tells the window with this message what the mouse does there. None when there is no taskbar.
    pub fn show(window: HWND, message: u32) -> Option<Tray> {
        let mut icon = about(window);
        (icon.uFlags, icon.uCallbackMessage) = (NIF_ICON | NIF_MESSAGE | NIF_TIP, message);
        for (to, from) in icon.szTip.iter_mut().zip("OpenMirroring".encode_utf16()) {
            *to = from;
        }
        unsafe {
            let instance = GetModuleHandleW(None).unwrap_or_default();
            // The one of the program, in the size for this place.
            let size = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
            let own = LoadImageW(Some(instance.into()), PCWSTR(1 as *const u16), IMAGE_ICON, size.0, size.1, LR_DEFAULTCOLOR)
                .ok().map(|own| HICON(own.0));
            icon.hIcon = own.or_else(|| LoadIconW(None, IDI_APPLICATION).ok()).unwrap_or_default();
            let there = Shell_NotifyIconW(NIM_ADD, &icon).as_bool();
            // Windows has made a copy.
            if let Some(own) = own {
                let _ = DestroyIcon(own);
            }
            there.then_some(Tray { window })
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &about(self.window)) };
    }
}
