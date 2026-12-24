//! Where files are put that the mouse has let go: icons on the desktop of Windows lie at this place, and not in the first
//! free one, and a window of Explorer tells which folder it shows.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CSIDL_DESKTOP, FOLDERVIEWMODE, FWF_AUTOARRANGE, FWF_SNAPTOGRID, IFolderView2, ILFindLastID, IPersistFolder2, IShellBrowser, IShellItem, IShellView, IShellWindows,
    SHCreateItemFromIDList, SIGDN_FILESYSPATH,
    SHCNE_CREATE, SHCNF_FLUSHNOWAIT, SHCNF_PATHW, SHChangeNotify, SHParseDisplayName, SID_STopLevelBrowser, SVGIO_ALLVIEW,
    SVSI_POSITIONITEM, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GA_ROOT, GetAncestor};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use super::app::monitor_of;

/// How long Windows may take until it shows a new file.
const PATIENCE: Duration = Duration::from_secs(4);

/// The name of a file as the shell uses it.
struct Id(*mut ITEMIDLIST);

impl Id {
    fn of(path: &Path) -> Result<Id> {
        let mut id = std::ptr::null_mut();
        unsafe { SHParseDisplayName(&HSTRING::from(path), None, &mut id, 0, None)? };
        Ok(Id(id))
    }

    /// Its part inside of the folder.
    fn last(&self) -> *const ITEMIDLIST {
        unsafe { ILFindLastID(self.0) }
    }
}

impl Drop for Id {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0 as *const _)) };
    }
}

struct Desktop {
    view: IFolderView2,
    /// The window whose coordinates are used for the icons.
    icons: HWND,
}

impl Desktop {
    fn open() -> Result<Desktop> {
        unsafe {
            let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
            let mut window = 0;
            let found = windows.FindWindowSW(&VARIANT::from(CSIDL_DESKTOP as i32), &VARIANT::default(), SWC_DESKTOP, &mut window,
                SWFO_NEEDDISPATCH)?;
            let browser: IShellBrowser = found.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
            let view: IShellView = browser.QueryActiveShellView()?;
            let icons = FindWindowExW(Some(view.GetWindow()?), None, w!("SysListView32"), PCWSTR::null())?;
            Ok(Desktop { view: view.cast()?, icons })
        }
    }

    fn place_of(&self, id: &Id) -> Option<(i32, i32)> {
        unsafe { self.view.GetItemPosition(id.last()) }.ok().map(|p| (p.x, p.y))
    }

    /// Where everything lies.
    fn taken(&self) -> Vec<(i32, i32)> {
        let count = unsafe { self.view.ItemCount(SVGIO_ALLVIEW) }.unwrap_or(0);
        (0..count).filter_map(|i| unsafe {
            let id = Id(self.view.Item(i).ok()?);
            self.view.GetItemPosition(id.0).ok().map(|p| (p.x, p.y))
        }).collect()
    }

    fn put(&self, id: &Id, (x, y): (i32, i32)) -> Result<()> {
        unsafe { self.view.SelectAndPositionItems(1, &id.last(), Some(&POINT { x, y }), SVSI_POSITIONITEM.0 as u32) }
    }
}

/// The folder that this window of Explorer shows. None for places that are no folders, such as the list of drives.
pub fn folder_of(window: HWND) -> Option<PathBuf> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        // Since Windows 11 there are several folders in one window; the first tab is the one in front.
        let tab = FindWindowExW(Some(window), None, w!("ShellTabWindowClass"), PCWSTR::null()).ok();
        let folder = (0..windows.Count().ok()?).find_map(|i| {
            let found = windows.Item(&VARIANT::from(i)).ok()?;
            let browser: IShellBrowser = found.cast::<IServiceProvider>().ok()?.QueryService(&SID_STopLevelBrowser).ok()?;
            let own = browser.GetWindow().ok()?;
            if tab.map_or(GetAncestor(own, GA_ROOT) != window, |tab| tab != own) {
                return None;
            }
            let view: IFolderView2 = browser.QueryActiveShellView().ok()?.cast().ok()?;
            let folder: IPersistFolder2 = view.GetFolder().ok()?;
            let id = Id(folder.GetCurFolder().ok()?);
            let item: IShellItem = SHCreateItemFromIDList(id.0).ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = name.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(name.0 as *const _));
            path
        });
        folder.filter(|folder| folder.is_dir())
    }
}

/// The place of the grid that is nearest to the wanted one. Another place of it is known.
fn in_grid(wanted: (i32, i32), known: (i32, i32), step: (i32, i32)) -> (i32, i32) {
    let near = |wanted: i32, known: i32, step: i32| known + ((wanted - known) as f32 / step as f32).round() as i32 * step;
    (near(wanted.0, known.0, step.0), near(wanted.1, known.1, step.1))
}

/// The free place that is nearest to the wanted one. All places are apart from each other by `step`.
fn nearest(wanted: (i32, i32), step: (i32, i32), area: RECT, taken: &[(i32, i32)]) -> (i32, i32) {
    let free = |(x, y): (i32, i32)| {
        x >= area.left && y >= area.top && x + step.0 <= area.right && y + step.1 <= area.bottom
            && !taken.iter().any(|t| (t.0 - x).abs() < step.0 * 3 / 4 && (t.1 - y).abs() < step.1 * 3 / 4)
    };
    let around = (-40..=40).flat_map(|i| (-40..=40).map(move |k| (i, k)));
    let places = around.map(|(i, k)| (wanted.0 + i * step.0, wanted.1 + k * step.1)).filter(|place| free(*place));
    // Below rather than beside.
    places.min_by_key(|p| {
        let (x, y) = ((p.0 - wanted.0) as i64, (p.1 - wanted.1) as i64);
        (x * x + y * y, y <= 0, x < 0)
    }).unwrap_or(wanted)
}

/// Puts the icons of these files, which are on the desktop already, to this place on the screen. Takes a while.
pub fn arrange(files: &[PathBuf], at: (i32, i32)) -> Result<()> {
    let desktop = Desktop::open()?;
    let flags = unsafe { desktop.view.GetCurrentFolderFlags() }?;
    if flags & FWF_AUTOARRANGE.0 as u32 != 0 {
        return Ok(());
    }
    let (mut mode, mut size, mut step) = (FOLDERVIEWMODE::default(), 48, POINT::default());
    unsafe {
        desktop.view.GetViewModeAndIconSize(&mut mode, &mut size)?;
        desktop.view.GetSpacing(&mut step)?;
    }
    let inside = |x: i32, y: i32| {
        let mut p = POINT { x, y };
        let _ = unsafe { ScreenToClient(desktop.icons, &mut p) };
        p
    };
    let area = monitor_of((at.0 as f32, at.1 as f32), true).map(|(_, area)| area).unwrap_or_default();
    let (corner, end, mouse) = (inside(area.left, area.top), inside(area.right, area.bottom), inside(at.0, at.1));
    let area = RECT { left: corner.x, top: corner.y, right: end.x, bottom: end.y };
    let until = Instant::now() + PATIENCE;
    for file in files {
        let name = HSTRING::from(file.as_path());
        unsafe { SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW | SHCNF_FLUSHNOWAIT, Some(name.as_ptr() as *const _), None) };
    }
    for file in files {
        // Windows may still be copying it.
        let (id, first) = loop {
            if let Some((id, place)) = Id::of(file).ok().and_then(|id| { let place = desktop.place_of(&id)?; Some((id, place)) }) {
                break (id, place);
            }
            if Instant::now() > until {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        let mut taken = desktop.taken();
        if let Some(own) = taken.iter().position(|place| *place == first) {
            taken.remove(own);
        }
        let (step, mut wanted) = ((step.x.max(1), step.y.max(1)), (mouse.x - size / 2, mouse.y - size / 2));
        if flags & FWF_SNAPTOGRID.0 as u32 != 0 {
            // Windows has put it into the grid already, only elsewhere.
            wanted = in_grid(wanted, first, step);
        }
        desktop.put(&id, nearest(wanted, step, area, &taken))?;
    }
    Ok(())
}
