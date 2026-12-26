//! The window shaped like the phone, and everything the user does with it.
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1Geometry, ID2D1ImageSource};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
    MONITORINFO, MonitorFromPoint, RGN_OR, SetWindowRgn, ValidateRect,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, GetClipboardSequenceNumber};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, GetKeyboardState, ReleaseCapture, SetCapture, ToUnicodeEx,
};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Pictures, FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, HSTRING, PCWSTR, Result, w};

use super::Act;
use super::art::{self, ALARM, BAR, BLUE, BODY, Caption, Icon};
use super::card::Card;
use super::drag::{self, Ghost};
use super::menu::{Item, Menu, Tip};
use super::motion::{self, Entry, Heat, Layer, soft};
use super::paint::{Align, Colour, Kit, Painter, Rect, rect, rgb};
use super::phones::{self, Side};
use super::reader;
use super::receive::{self, Drag};
use super::screens::{self, Links, Look, Screen};
use super::search::{Search, Shelf};
use super::cover;
use super::desktop;
use super::shrink::Shrinker;
use super::surface::{self, Surface};
use super::tile;
use super::tray::Tray;
use crate::board::{self, Pixels};
use crate::code::{self, Code};
use crate::config::Config;
use crate::input::{self, Input};
use crate::lang::{self, tr};
use crate::media::audio::Sound;
use crate::media::graphics::Graphics;
use crate::media::record::{Recorder, Told};
use crate::media::video::{Picture, Player};
use crate::net::apps::Ask;
use crate::net::clipboard::Clip;
use crate::net::front;
use crate::net::grab;
use crate::net::hid::{Button, Command, Press as Way};
use crate::net::pair::{self, Stage};
use crate::net::session::{Event, NO_PAIR, Outputs, Session, UNPAIRED};
use crate::net::tools::{Job, Outcome};
use crate::net::update;
use crate::qr::{self, Found};
use crate::remove;
use crate::shortcuts::{self, Held};

pub const CLASS: PCWSTR = w!("OpenMirroringWindow");
pub const TITLE: PCWSTR = w!("OpenMirroring");

/// The black border around the picture.
const BEZEL: f32 = 7.0;
/// Transparent room for the island and the shadow.
const PAD: f32 = BAR + 22.0;
/// The smallest long side of the picture.
const MIN_LONG: f32 = 420.0;
/// The shape of the phone until a real picture arrives.
const PORTRAIT: (u32, u32) = (1206, 2622);
/// The radius of its corners as a share of the short side.
const ROUND: f32 = 62.0 / 402.0;
/// The buttons on the island are small, so that the name of the phone has room.
const TOOL_W: f32 = 24.0;
const CAPTION_W: f32 = 27.0;
const MORPH: f32 = 0.5;
const FADE: f32 = 0.22;
/// How long the background of the first screen grows.
const GROW: f32 = 0.7;

const NEWS: u32 = WM_APP + 1;
/// The mouse does something with the icon in the tray.
const TRAY: u32 = WM_APP + 2;
/// The program was started once more, so its window shall come out of the tray.
pub const OPEN: u32 = WM_APP + 3;
const TICK: usize = 1;
const SPIN: usize = 2;

const NO_FRAMES: &str = "Нет кадров HEVC. Проверьте, что iPhone разблокирован.";
const LOSE_RECORD: &str = "Идёт запись";
const ASK_FIELD: &str = "Нажмите на поле, куда вставить файл";
/// What goes to the phone by itself at most.
const MOST_IMAGE: usize = 25 << 20;
const MOST_TEXT: usize = 4 << 20;
/// How long a lost connection is tried again, in seconds.
const PATIENCE: u64 = 30 * 60;
/// After that the screen says that the phone does not answer, and offers to try at once.
const SILENT: Duration = Duration::from_secs(30);
/// The slider for the volume stays for so long without the mouse.
const LINGER: Duration = Duration::from_millis(300);
/// How long the phone stays locked before its code is typed.
const LOCKED_FOR: Duration = Duration::from_millis(700);
/// A second press of the lock button comes within this time, when the phone has not told yet that it is locked.
const AGAIN: Duration = Duration::from_secs(1);
/// Typing the code never takes longer.
const TYPING: Duration = Duration::from_secs(12);
/// So many times in a row a code may be wrong. The phone itself would allow a few more.
const WRONG: f64 = 2.0;
/// Less than this share of the screen changes all the time.
const CHANGED: f32 = 0.035;

/// What other threads tell the window. The number says which session or pairing it is about.
enum News {
    Picture(u32),
    Session(u32, Event),
    Pair(u32, Stage),
    Shot(Option<board::Image>),
    Copied(u32, Option<board::Image>),
    /// What is on the clipboard of Windows, by its number there. None when it is not for the phone.
    Board(u32, u32, Option<Clip>),
    Record(u32, Told),
    /// The newest version of this program, None when it could not be asked for. True when the user has asked.
    Update(bool, Option<String>),
    /// How much of the newer version is here, in percent, and where it is when it has taken the place of this one.
    Loaded(u32),
    Installed(Option<PathBuf>),
    /// Where the menu of the app has its "Copy".
    Entry(u32, Option<(f64, f64)>),
    /// The words on the screen, or what to say instead.
    Words(u32, std::result::Result<String, &'static str>),
    /// The QR code on the screen.
    Code(u32, Option<Found>),
    Drag(Drag),
}

#[derive(Clone)]
struct Post {
    window: isize,
    queue: Sender<News>,
}

impl Post {
    fn send(&self, news: News) {
        if self.queue.send(news).is_ok() {
            let _ = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), NEWS, WPARAM(0), LPARAM(0)) };
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Connecting,
    Pairing,
    Video,
    Locked,
    Failed,
}

/// The shape of the mouse cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    Arrow,
    Hand,
    Edge((i32, i32)),
    Cross,
    Hidden,
}

/// What was on the screen before, for the soft change.
enum Old {
    Picture(ID2D1ImageSource, Picture),
    /// Already as small as the window showed it, and how it is turned.
    Small(ID2D1Bitmap1, i32),
    Still(ID2D1Bitmap1),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    None,
    Act(Act),
    Side(Button),
    Touch,
    /// Something is being pulled out of the phone.
    Grab,
    /// Words are being chosen.
    Pick,
    /// The knob for the volume.
    Level,
    Drag { from: (i32, i32), was: (f32, f32), moving: bool },
    /// The opposite side stays at the anchor. Places in points of the whole screen.
    Resize { edge: (i32, i32), anchor: (f32, f32), offset: (f32, f32), size: (f32, f32) },
}

/// The connection broke off, and the program tries to get it back.
struct Retry {
    since: Instant,
    /// The next attempt; None while one is running.
    at: Option<Instant>,
}

/// Files are on the clipboard of the phone and have to get into the app on its screen.
struct Paste {
    step: Step,
    /// When to go on.
    at: Instant,
    /// How often Cmd+V was tried.
    tries: u32,
    /// The screen before Cmd+V.
    before: Option<Pixels>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// A field may have the cursor now.
    Ready,
    /// Cmd+V was sent.
    Sent,
    /// The user shall tap the field.
    Asked,
}

/// What is taken with the help of "Copy" on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    /// The file under the finger. It is held until its menu opens.
    File,
    /// All the files that are selected, by the menu of one of them. What Cmd+C may have copied is waited for already.
    Files,
    /// The same for photos. Only their Share button has a "Copy".
    Photos,
}

/// The Share button at the bottom of Photos.
const SHARE: (f64, f64) = (0.131, 0.928);

/// A file is held on the phone until its menu opens; "Copy" is there.
struct Hold {
    what: What,
    place: (f64, f64),
    /// The finger is on the screen. Before that the screen has to come to rest.
    down: bool,
    /// When to look for the menu; None while the words are being read.
    look: Option<Instant>,
    /// How often it was looked for, 0 when the menu is not needed so far.
    tries: u32,
    /// Since when it is held, or since when that is wanted.
    since: Instant,
    /// The screen without the menu.
    before: Option<Arc<Pixels>>,
    /// When the screen was looked at, and where "Copy" was the time before.
    looked: Option<Instant>,
    found: Option<(f64, f64)>,
}

/// The finger that was led back is off the screen by now, and nothing moves there any more when no picture has come for
/// so long. The last one is the longest time to wait for that.
const LIFTED: Duration = Duration::from_millis(320);
const QUIET: Duration = Duration::from_millis(100);
const RESTED: Duration = Duration::from_millis(700);
/// The menu opens while the finger still holds. It is looked for from here on.
const LOOK: Duration = Duration::from_millis(560);
/// Until now the screen may still be without a menu, and one that is there may still grow.
const OPENING: Duration = Duration::from_millis(1000);
/// By now the menu has stopped growing.
const SETTLED: Duration = Duration::from_millis(1400);
/// No menu will come any more.
const NO_MENU: Duration = Duration::from_millis(2900);
/// So much of the screen looks different at least when a menu is open.
const OPENED: f32 = 0.05;

const TAKING: &str = "Беру с iPhone…";
const PREPARING: &str = "iPhone готовит видео…";
const SENDING: &str = "Отправляю на iPhone…";
const LOADING: &str = "Скачиваю обновление…";
/// The caret can be seen for so long, and then not.
const BLINK: u128 = 530;
const SCANNING: &str = "Ищу QR-код…";

/// Between two pictures while nobody can see the window: the previews of Windows still show them.
const GLIMPSE: Duration = Duration::from_millis(500);

/// A sentence without the numbers at its end.
fn words_of(text: &str) -> &str {
    text.trim_end_matches(|c: char| c.is_ascii_digit() || c.is_whitespace() || c == '%')
}

/// Words are to be copied from the screen: the two corners that the mouse has given, in shares of the screen.
#[derive(Default, Clone)]
struct Pick {
    from: Option<(f32, f32)>,
    to: (f32, f32),
}

impl Pick {
    fn area(&self) -> Option<Rect> {
        let (a, b) = (self.from?, self.to);
        Some(rect(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs()))
    }
}

struct Pairing {
    stage: Stage,
    since: Instant,
    /// Dropped to stop it.
    _halt: tokio::sync::oneshot::Sender<()>,
}

#[derive(Clone)]
struct Question {
    title: &'static str,
    text: &'static str,
    yes: &'static str,
    then: Act,
}

#[derive(Clone)]
struct Toast {
    text: String,
    act: Option<Act>,
    until: Instant,
}

/// The lock of the phone, for unlocking it without the user.
#[derive(Default)]
struct Guard {
    /// As the phone tells it; None when it does not.
    locked: Option<bool>,
    /// Its screen is dark, as it tells itself.
    dark: bool,
    /// When the code is to be typed.
    at: Option<Instant>,
    /// It was typed already for this lock. A wrong code must not be typed again and again.
    tried: bool,
    /// When the user has locked the phone with this program.
    pressed: Option<Instant>,
    /// The side button of the phone has lit it already.
    lit: bool,
    /// The button was pressed once more, so the phone shall not stay locked.
    wanted: bool,
    /// The press of the side button in the window has not gone to the phone.
    kept: bool,
    /// Since when the code is being typed.
    typing: Option<Instant>,
    /// Windows is locked, and whether the phone was locked together with it.
    away: bool,
    together: bool,
}

/// Everything that moves by itself. It follows what the program does and never decides anything.
struct Show {
    /// Since when the screen and its background are there.
    entered: Instant,
    ground: Instant,
    search: Layer<Search>,
    question: Layer<Question>,
    card: Layer<Card>,
    toast: Layer<Toast>,
    pick: Layer<Pick>,
    over: Layer<()>,
    level: Layer<()>,
    buttons: Heat<Act>,
    sides: Heat<Button>,
    /// Menus that are still going away.
    menus: Vec<(Menu, Instant)>,
}

/// Where the mouse was let go before the files were here.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Released {
    /// At this place on the screen.
    Desktop((i32, i32)),
    /// Over a window of Explorer, which is being asked for its folder.
    Folder,
    Elsewhere,
    /// Back over the window: the user has changed their mind.
    Here,
}

enum Kind {
    Caption(Caption),
    Tool(Icon),
    /// Ends the recording.
    Stop,
    Pause,
}

pub struct App {
    main: HWND,
    kit: Kit,
    /// Only away while the window is being drawn.
    surface: Option<Surface>,
    lost: bool,
    post: Post,
    news: Receiver<News>,
    config: Config,

    state: State,
    number: u32,
    session: Option<Session>,
    ending: Vec<Session>,
    start_next: bool,
    player: Option<Player>,
    sound: Option<Arc<Sound>>,
    phone_name: String,
    failure: &'static str,
    busy: bool,
    connecting_since: Instant,
    pairing: Option<Pairing>,
    pair_number: u32,
    paired_at: Option<Instant>,

    picture: Option<Picture>,
    image: Option<ID2D1ImageSource>,
    source: (u32, u32),
    back: Option<ID2D1Bitmap1>,
    old: Option<Old>,
    links: RefCell<Links>,

    input: Input,
    turn: i32,
    swipe_until: Instant,
    /// The state of the Windows clipboard that was dealt with last, and whether the phone has the same.
    shared: u32,
    synced: bool,
    /// When to look at the clipboard of Windows.
    board_at: Option<Instant>,
    recording: Option<Instant>,
    /// Since when the recording has a pause.
    paused: Option<Instant>,
    saving: bool,
    /// Without it the phone itself records.
    recorder: Option<Recorder>,
    record_number: u32,
    /// Films that are being completed.
    finishing: Vec<std::thread::JoinHandle<()>>,
    retry: Option<Retry>,
    live_at: Instant,
    /// The app on the screen of the phone, when it tells. Empty for the home screen.
    front: Option<String>,
    paste: Option<Paste>,
    /// Where the files were dropped, in shares of the screen.
    dropped: Option<(f64, f64)>,
    hold: Option<Hold>,
    pick: Option<Pick>,
    clock: Option<String>,

    /// Pixels per point.
    scale: f32,
    /// The middle of the phone, in pixels of the screen.
    centre: (f32, f32),
    monitor: RECT,
    area: RECT,
    window: RECT,
    long: f32,
    from: (f32, f32),
    to: (f32, f32),
    morph: Option<Instant>,
    /// The movement begins with the first picture of it.
    starts: bool,
    /// The corners of the screen in the last picture that was drawn, and when the movement began.
    shown: [f32; 4],
    bent: [f32; 4],
    full: bool,
    region: Vec<RECT>,

    bar_from: f32,
    bar_goal: f32,
    bar_since: Instant,
    bar_until: Instant,
    hover: Option<Act>,
    /// The button on the screen itself under the mouse.
    link_hover: Option<Act>,
    /// How loud this program is, in percent. The slider is shown since the mouse was there, and so was it last at this time.
    volume: u32,
    level: Option<Instant>,
    /// The window is closed, and only this is left of it.
    tray: Option<Tray>,
    /// Windows sends it when there is a new taskbar.
    taskbar: u32,
    show: Show,
    side_hover: Option<Button>,
    side_down: Option<Button>,
    press: Press,
    /// Since when a finger is held beside the phone.
    outside: Option<Instant>,
    /// When the finger was put down, and the screen before the phone has lifted a photo.
    touched: Instant,
    /// Whether the phone was asked during this touch which app is open.
    wondered: bool,
    before: Option<Pixels>,
    /// The ticks on what is selected on the screen, and whether Cmd+C was not enough for selected files and photos.
    ticks: Vec<(f64, f64)>,
    by_menu: [bool; 2],
    /// Where the mouse went down on something selected. The finger does not follow it to the side.
    pinned: Option<(f32, f32)>,
    /// Where the finger was that is off the screen already, while the mouse carries what is selected.
    lifted: Option<(f64, f64)>,
    ghost: Option<Ghost>,
    /// Files are on their way; the inner value once the mouse was let go.
    grab: Option<Option<Released>>,
    /// The folder over which the mouse was let go, as soon as Explorer has told it.
    folder: Option<Receiver<PathBuf>>,
    /// Files that were copied on the phone are on their way. Inside is the number of the clipboard of Windows at that time.
    copying: Option<u32>,
    /// Files to be dragged out as soon as nothing else is being done.
    carry: Option<Vec<PathBuf>>,
    /// Files are held over the window.
    over: bool,
    /// Files are on their way to the phone.
    giving: bool,
    shape: Shape,
    cursor: ((i32, i32), Instant),
    toast: Option<Toast>,
    question: Option<Question>,
    /// What a QR code holds, or the code of the phone being typed.
    card: Option<Card>,
    /// Since when the caret in its field stands still, and whether it can be seen now.
    caret: (Instant, bool),
    guard: Guard,
    /// Where the code of the connected phone is kept.
    code_file: Option<PathBuf>,
    confirmed: Option<Act>,
    drop_record: bool,
    born: Instant,
    active: bool,
    dirty: bool,
    /// Only the picture of the phone is new.
    fresh: bool,
    /// The window has the size that it is meant to have.
    placed: bool,
    kept: Option<Kept>,
    shrinker: Shrinker,
    /// The card did not want to draw into the window without Direct2D.
    roundabout: Cell<bool>,
    /// The picture in the size of the window, not turned.
    small: Option<(ID2D1Bitmap1, (u32, u32))>,

    menu: Option<Menu>,
    menu_pressed: bool,
    tip: Option<(Tip, String)>,
    tip_shown_at: Option<(i32, i32)>,
    search: Option<Search>,
    shelf: Shelf,
    pub quit: bool,

    /// When the last picture came.
    shown_at: Instant,
    /// Other windows hide this one completely. When to look at that again, and when to draw a picture all the same.
    covered: bool,
    cover_at: Instant,
    glimpse: Instant,
    /// When to think of a newer version, and the one that was found but not told yet.
    update_at: Option<Instant>,
    /// The version the user was told of, whether it is being downloaded, and the program that is started after this one.
    offered: Option<String>,
    loading: bool,
    next: Option<PathBuf>,
    restart: bool,
    /// The user wants no program any more.
    remove: bool,
    newer: Option<String>,
}

/// What stays the same while only new pictures of the phone come, and where it belongs.
struct Kept {
    since: Instant,
    /// How often the whole window was drawn with it.
    drawn: u32,
    shape: Option<ID2D1Geometry>,
    /// The body with its shadow.
    under: Option<(ID2D1Bitmap1, Rect)>,
    /// The island is in it too, because it does not lie over the picture.
    island: bool,
    over: Option<(ID2D1Bitmap1, Rect)>,
}

/// It is drawn anew after this time even if nothing seems to have changed.
const KEPT: Duration = Duration::from_millis(500);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Messages that came while the program was busy with another one.
    static LATE: RefCell<Vec<(HWND, u32, WPARAM, LPARAM)>> = const { RefCell::new(Vec::new()) };
    /// Windows runs the messages itself while files are dragged, so nobody else draws.
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = APP.with(|app| match app.try_borrow_mut() {
        Ok(mut app) => app.as_mut().and_then(|app| app.message(hwnd, message, w, l)),
        Err(_) => {
            if matches!(message, WM_ACTIVATE | WM_CAPTURECHANGED | WM_DPICHANGED) {
                LATE.with(|late| late.borrow_mut().push((hwnd, message, w, l)));
            }
            None
        }
    });
    // Nothing is borrowed any more, so what had to wait can be done now.
    APP.with(|app| {
        if let Ok(mut app) = app.try_borrow_mut()
            && let Some(app) = app.as_mut()
        {
            loop {
                let late = LATE.with(|late| std::mem::take(&mut *late.borrow_mut()));
                if late.is_empty() {
                    break;
                }
                for (hwnd, message, w, l) in late {
                    app.message(hwnd, message, w, l);
                }
            }
            if DRAGGING.get() {
                app.frame();
            }
        }
    });
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, message, w, l) })
}

pub(super) fn monitor_of(point: (f32, f32), nearest: bool) -> Option<(RECT, RECT)> {
    let flags = if nearest { MONITOR_DEFAULTTONEAREST } else { MONITOR_DEFAULTTONULL };
    let mut about = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor: HMONITOR = MonitorFromPoint(POINT { x: point.0 as i32, y: point.1 as i32 }, flags);
        (!monitor.is_invalid() && GetMonitorInfoW(monitor, &mut about).as_bool()).then_some((about.rcMonitor, about.rcWork))
    }
}

fn middle(r: &RECT) -> (f32, f32) {
    ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0)
}

fn key_is_down(key: i32) -> bool {
    unsafe { GetKeyState(key) < 0 }
}

fn held() -> Held {
    Held { ctrl: key_is_down(0x11), alt: key_is_down(0x12), shift: key_is_down(0x10), win: key_is_down(0x5B) || key_is_down(0x5C) }
}

fn to_front(window: HWND) {
    let _ = unsafe { SetForegroundWindow(window) };
}

fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

pub(crate) fn known_folder(id: &GUID) -> PathBuf {
    let folder = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok().map(|path| {
        let text = unsafe { path.to_string() }.unwrap_or_default();
        unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(path.0 as *const _)) };
        PathBuf::from(text)
    });
    folder.filter(|p| p.is_absolute()).unwrap_or_else(crate::paths::data_dir)
}

/// Where the films go.
pub fn records_folder() -> PathBuf {
    known_folder(&FOLDERID_Videos).join("OpenMirroring")
}

/// Where files from the phone go when they were dropped at no other place.
pub fn files_folder() -> PathBuf {
    known_folder(&FOLDERID_Pictures).join("OpenMirroring")
}

fn is_film(file: &Path) -> bool {
    file.extension().is_some_and(|ending| ["mov", "mp4", "m4v"].iter().any(|film| ending.eq_ignore_ascii_case(film)))
}

/// Where files from the phone wait until they are dropped somewhere.
fn waiting_folder() -> PathBuf {
    crate::paths::data_dir().join("drag")
}

/// Moves files into a folder without replacing anything there. Returns where they are now, when all of them have arrived.
fn put_away(files: &[PathBuf], folder: &Path) -> Option<Vec<PathBuf>> {
    let _ = std::fs::create_dir_all(folder);
    let part = |name: Option<&std::ffi::OsStr>| name.unwrap_or_default().to_string_lossy().into_owned();
    // One that cannot be moved does not keep the others here.
    let moved: Vec<Option<PathBuf>> = files.iter().map(|file| {
        let target = grab::free(folder, &part(file.file_stem()), &part(file.extension()));
        let done = std::fs::rename(file, &target).is_ok()
            || std::fs::copy(file, &target).is_ok_and(|_| std::fs::remove_file(file).is_ok());
        done.then_some(target)
    }).collect();
    moved.into_iter().collect()
}

/// The files lie on the desktop where the mouse was let go.
fn put_on_desktop(files: &[PathBuf], at: (i32, i32)) -> bool {
    let Some(files) = put_away(files, &known_folder(&FOLDERID_Desktop)) else { return false };
    arrange(files, at);
    true
}

/// Windows has to show the files first, so this happens beside everything else.
fn arrange(files: Vec<PathBuf>, at: (i32, i32)) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if let Err(error) = desktop::arrange(&files, at) {
            log!("grab", "Windows has chosen the place on the desktop: {:08x}", error.code().0);
        }
    });
}

/// What is left of a picture without its corners: upper left, upper right, lower right, lower left. None when they are
/// too large for it.
fn beside(whole: RECT, corners: &[RECT; 4]) -> Option<Vec<RECT>> {
    let [a, b, c, d] = corners;
    let (upper, lower) = (a.bottom.max(b.bottom), c.top.min(d.top));
    if upper > lower || a.right > b.left || d.right > c.left {
        return None;
    }
    let part = |left, top, right, bottom| RECT { left, top, right, bottom };
    let mut rest = vec![
        part(a.right, whole.top, b.left, upper), part(whole.left, a.bottom, a.right, upper), part(b.left, b.bottom, whole.right, upper),
        part(whole.left, upper, whole.right, lower),
        part(d.right, lower, c.left, whole.bottom), part(whole.left, lower, d.right, d.top), part(c.left, lower, whole.right, c.top),
    ];
    rest.retain(|r| r.left < r.right && r.top < r.bottom);
    Some(rest)
}

/// The share of the screen that looks different, without the clock at the top.
fn differs(a: &Pixels, b: &Pixels) -> f32 {
    if (a.width, a.height) != (b.width, b.height) {
        return 1.0;
    }
    let (w, h) = (a.width as usize, a.height as usize);
    let (mut all, mut other) = (0, 0);
    for y in (h / 14..h).step_by((h / 120).max(1)) {
        for x in (0..w).step_by((w / 60).max(1)) {
            let i = (y * w + x) * 4;
            all += 1;
            other += (0..3).any(|c| a.data[i + c].abs_diff(b.data[i + c]) > 28) as u32;
        }
    }
    other as f32 / all.max(1) as f32
}

/// The window at this place, and what kind of window it is.
fn window_at(at: (i32, i32)) -> (HWND, String) {
    let window = unsafe { GetAncestor(WindowFromPoint(POINT { x: at.0, y: at.1 }), GA_ROOT) };
    let mut name = [0u16; 32];
    let length = unsafe { GetClassNameW(window, &mut name) };
    (window, String::from_utf16_lossy(&name[..length as usize]))
}

/// Whether the desktop itself is at this place, not a window.
fn on_desktop(at: (i32, i32)) -> bool {
    matches!(window_at(at).1.as_str(), "Progman" | "WorkerW")
}

/// Asks the window of Explorer at this place for its folder, None when there is another window. The answer takes a moment.
fn folder_under(at: (i32, i32)) -> Option<Receiver<PathBuf>> {
    let (window, kind) = window_at(at);
    if !matches!(kind.as_str(), "CabinetWClass" | "ExploreWClass") {
        return None;
    }
    let ((tell, answer), window) = (channel(), window.0 as usize);
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if let Some(folder) = desktop::folder_of(HWND(window as *mut _)) {
            let _ = tell.send(folder);
        }
    });
    Some(answer)
}

pub fn register() {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        // The icon is in the resources of the program; without it Windows shows its own.
        let icon = LoadIconW(Some(instance.into()), PCWSTR(1 as *const u16)).unwrap_or_default();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS, lpfnWndProc: Some(procedure),
            hInstance: instance.into(), hIcon: icon, lpszClassName: CLASS, ..Default::default()
        });
    }
}

/// Shows the window and stays here until it is closed. Says so when it was started by an update.
pub fn run(config: Config, updated: bool) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Dragging needs more than CoInitialize.
        let _ = OleInitialize(None);
    }
    register();
    let _ = std::fs::remove_dir_all(waiting_folder());
    let _ = std::fs::remove_dir_all(crate::net::clipboard::folder());
    motion::allow(surface::lively());
    let mut app = App::new(config)?;
    app.frame();
    if let Some(surface) = &app.surface {
        surface.appear(app.middle());
    }
    let (main, post) = (app.main, app.post.clone());
    APP.with(|slot| *slot.borrow_mut() = Some(app));
    // Not the files that come from this window itself.
    let may = || !DRAGGING.get() && APP.with(|slot| slot.try_borrow().is_ok_and(|app| app.as_ref().is_some_and(App::controls)));
    if let Err(error) = receive::listen(main, may, move |drag| post.send(News::Drag(drag))) {
        log!("drag", "no files from outside: {:08x}", error.code().0);
    }
    unsafe {
        let _ = ShowWindow(main, SW_SHOW);
        SetTimer(Some(main), TICK, 80, None);
        SetTimer(Some(main), SPIN, 40, None);
        // Everything copied in Windows is told from now on.
        let _ = AddClipboardFormatListener(main);
        // And when Windows is locked and unlocked.
        let _ = WTSRegisterSessionNotification(main, NOTIFY_FOR_THIS_SESSION);
    }
    APP.with(|slot| {
        if let Some(app) = slot.borrow_mut().as_mut() {
            app.apply_on_top();
            app.start();
            if updated {
                app.say_updated();
            }
            app.update_at = Some(Instant::now() + Duration::from_secs(8));
        }
    });
    let mut message = MSG::default();
    'all: loop {
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_QUIT {
                break 'all;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if APP.with(|slot| slot.borrow().as_ref().is_none_or(|app| app.quit)) {
                break 'all;
            }
        }
        let carry = APP.with(|slot| slot.borrow_mut().as_mut().and_then(|app| Some((app.main, app.carry.take()?))));
        if let Some((window, files)) = carry {
            DRAGGING.set(true);
            let _ = unsafe { ReleaseCapture() };
            // Where they will be, if they are let go on the desktop and nothing is called like that there.
            let folder = known_folder(&FOLDERID_Desktop);
            let there = files.iter().filter_map(|file| Some(folder.join(file.file_name()?))).filter(|file| !file.exists()).collect();
            // Comes back when the mouse is let go. Until then Windows calls the window by itself.
            let taken = drag::carry(window, &files);
            DRAGGING.set(false);
            let at = cursor();
            if taken.as_ref().is_ok_and(|taken| *taken) && on_desktop(at) {
                arrange(there, at);
            }
            log!("drag", "{}", taken.map_or_else(|e| format!("failed: {:08x}", e.code().0), |t| format!("taken: {t}")));
            APP.with(|slot| {
                if let Some(app) = slot.borrow_mut().as_mut() {
                    (app.press, app.dirty) = (Press::None, true);
                }
            });
        }
        let moving = APP.with(|slot| slot.borrow_mut().as_mut().is_some_and(App::frame));
        if !moving {
            let _ = unsafe { WaitMessage() };
        }
    }
    receive::stop(main);
    let _ = unsafe { WTSUnRegisterSessionNotification(main) };
    let (next, removed) = APP.with(|slot| slot.borrow_mut().take()).map_or((None, false), |mut app| {
        let (next, removed) = (app.next.take().filter(|_| app.restart), app.remove);
        if removed {
            remove::close_firewall(app.main);
        }
        app.close();
        (next, removed)
    });
    let _ = std::fs::remove_dir_all(waiting_folder());
    if removed {
        remove::start();
    } else if let Some(program) = next {
        update::start(&program);
    }
    Ok(())
}

impl App {
    fn new(config: Config) -> Result<App> {
        let instance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let saved = config.get("centre").as_array().filter(|c| c.len() == 2)
            .and_then(|c| Some((c[0].as_f64()? as f32, c[1].as_f64()? as f32)))
            .and_then(|point| monitor_of(point, false).map(|m| (point, m)));
        let (centre, (monitor, area)) = saved.unwrap_or_else(|| {
            let found = monitor_of((0.0, 0.0), true).unwrap_or_default();
            (middle(&found.1), found)
        });
        let main = unsafe {
            CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW, CLASS, TITLE,
                WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU, centre.0 as i32 - 200, centre.1 as i32 - 200, 400, 400, None, None,
                Some(instance.into()), None)
        }?;
        let kit = Kit::new(Graphics::new()?)?;
        let (sender, news) = channel();
        let now = Instant::now();
        let mut app = App {
            main, surface: None, lost: false, post: Post { window: main.0 as isize, queue: sender }, news,
            state: State::Waiting, number: 0, session: None, ending: Vec::new(), start_next: false, player: None,
            sound: None, phone_name: String::new(), failure: "", busy: false, connecting_since: now, pairing: None,
            pair_number: 0, paired_at: None, picture: None, image: None, source: PORTRAIT, back: None, old: None,
            volume: config.number("volume").clamp(0.0, 100.0) as u32, level: None, tray: None,
            taskbar: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            links: RefCell::default(), input: Input::default(), turn: 0,
            swipe_until: now, shared: 0, synced: false, board_at: None, recording: None, paused: None, saving: false, recorder: None,
            record_number: 0, finishing: Vec::new(), retry: None, live_at: now, front: None, paste: None,
            dropped: None, hold: None, pick: None, clock: None,
            scale: surface::scale(main), centre, monitor, area, window: RECT::default(), long: config.number("scale") as f32,
            from: (1.0, 1.0), to: (1.0, 1.0), morph: None, starts: false, shown: [ROUND; 4], bent: [ROUND; 4], full: false, region: Vec::new(), bar_from: 1.0, bar_goal: 1.0,
            bar_since: now, bar_until: now + Duration::from_secs(4), hover: None, link_hover: None, side_hover: None, side_down: None,
            show: Show {
                entered: motion::now(), ground: motion::now(), search: Layer::new(), question: Layer::new(), card: Layer::new(), toast: Layer::new(),
                pick: Layer::new(), over: Layer::new(), level: Layer::new(), buttons: Heat::new(), sides: Heat::new(), menus: Vec::new(),
            },
            ticks: Vec::new(), by_menu: [false; 2], pinned: None, lifted: None,
            press: Press::None, outside: None, grab: None, copying: None, carry: None, over: false, giving: false,
            touched: Instant::now(), wondered: false, before: None, ghost: None, shape: Shape::Arrow, cursor: (cursor(), now), toast: None, question: None, confirmed: None,
            card: None, caret: (now, true), guard: Guard::default(), code_file: None,
            drop_record: false, born: now, active: false, dirty: true, fresh: false, placed: true, kept: None, shrinker: Shrinker::default(), roundabout: Cell::new(false), small: None, menu: None, menu_pressed: false, tip: None,
            tip_shown_at: None, search: None, shelf: Shelf::default(), quit: false,
            shown_at: now, covered: false, cover_at: now, glimpse: now, update_at: None, newer: None, folder: None,
            offered: None, loading: false, next: None, restart: false, remove: false,
            kit, config,
        };
        if app.long < MIN_LONG {
            app.long = app.usual_long();
        }
        app.settle();
        app.sync();
        app.surface = Some(Surface::new(&app.kit, main)?);
        Ok(app)
    }

    /// Ends everything in order, so that the phone does not stay occupied.
    fn close(mut self) {
        if self.tray.take().is_none() {
            self.fade_out();
        }
        self.config.set("centre", vec![self.centre.0.round() as i64, self.centre.1.round() as i64]);
        self.end_session();
        self.pairing = None;
        self.wait_for_the_end(8, 20);
        self.read_news();
        let _ = unsafe { DestroyWindow(self.main) };
    }

    /// The window goes away softly.
    fn fade_out(&self) {
        if let Some(surface) = self.surface.as_ref().filter(|_| motion::allowed()) {
            surface.leave(self.middle());
            std::thread::sleep(Duration::from_secs_f32(surface::LEAVE));
        }
        let _ = unsafe { ShowWindow(self.main, SW_HIDE) };
    }

    /// Waits for the sessions, and longer for films, so many seconds at most.
    fn wait_for_the_end(&self, sessions: u64, films: u64) {
        let start = Instant::now();
        let busy = || {
            let passed = start.elapsed().as_secs();
            passed < sessions && self.ending.iter().any(|s| !s.finished()) || passed < films && self.finishing.iter().any(|t| !t.is_finished())
        };
        while busy() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // ------------------------------------------------------------------------------------------------ places

    /// The middle of the window in its own pixels.
    fn middle(&self) -> (f32, f32) {
        let w = &self.window;
        ((w.right - w.left) as f32 / 2.0, (w.bottom - w.top) as f32 / 2.0)
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn area_size(&self) -> (f32, f32) {
        ((self.area.right - self.area.left) as f32 / self.scale, (self.area.bottom - self.area.top) as f32 / self.scale)
    }

    fn usual_long(&self) -> f32 {
        (self.area_size().1 * 0.8).min(860.0)
    }

    /// The longest side that still fits on the screen in this shape.
    fn limit(&self, w: f32, h: f32) -> f32 {
        let (aw, ah) = self.area_size();
        ((aw - 2.0 * BEZEL - 8.0) / w).min((ah - 2.0 * BEZEL - 8.0) / h) * w.max(h)
    }

    fn wanted_size(&self) -> (f32, f32) {
        let (w, h) = if matches!(self.state, State::Video | State::Locked) { self.source } else { PORTRAIT };
        let (w, h) = (w as f32, h as f32);
        let k = self.long.min(self.limit(w, h)) / w.max(h);
        (w * k, h * k)
    }

    /// The size without any movement.
    fn settle(&mut self) {
        self.to = self.wanted_size();
        self.from = self.to;
        self.morph = None;
        self.dirty = true;
    }

    fn morph_share(&self) -> f32 {
        self.morph.map_or(1.0, |t| motion::heavy(motion::since(t) / MORPH))
    }

    fn size(&self) -> (f32, f32) {
        let v = self.morph_share();
        (self.from.0 + (self.to.0 - self.from.0) * v, self.from.1 + (self.to.1 - self.from.1) * v)
    }

    fn start_morph(&mut self) {
        self.from = self.size();
        self.to = self.wanted_size();
        self.bent = self.shown;
        (self.morph, self.starts) = (Some(motion::now()), true);
        self.dirty = true;
    }

    fn resizing(&self) -> bool {
        matches!(self.press, Press::Resize { .. })
    }

    /// Puts the window where it belongs now.
    fn sync(&mut self) {
        let window = if self.full || self.resizing() {
            // While the size changes the window covers the screen, so nothing flickers.
            self.monitor
        } else {
            let side = self.px((self.long + 2.0 * (BEZEL + PAD)).ceil());
            let (left, top) = ((self.centre.0 - side as f32 / 2.0).round() as i32, (self.centre.1 - side as f32 / 2.0).round() as i32);
            RECT { left, top, right: left + side, bottom: top + side }
        };
        if window != self.window {
            let size = |r: &RECT| (r.right - r.left, r.bottom - r.top);
            // Another size needs another picture first, see `frame`.
            self.placed &= size(&window) == size(&self.window) || self.surface.is_none();
            self.window = window;
            if self.placed {
                surface::place(self.main, window);
            }
        }        self.dirty = true;
    }

    /// The window has come to another screen, or the screen has changed.
    fn look_around(&mut self) {
        self.scale = surface::scale(self.main);
        if let Some((monitor, area)) = monitor_of(self.centre, true)
            && (monitor, area) != (self.monitor, self.area)
        {
            (self.monitor, self.area) = (monitor, area);
            self.settle();
        }
        self.sync();
    }

    /// From pixels of the screen to points of the window.
    fn local(&self, at: (i32, i32)) -> (f32, f32) {
        ((at.0 - self.window.left) as f32 / self.scale, (at.1 - self.window.top) as f32 / self.scale)
    }

    fn view(&self) -> Rect {
        let w = &self.window;
        rect(0.0, 0.0, (w.right - w.left) as f32 / self.scale, (w.bottom - w.top) as f32 / self.scale)
    }

    /// The picture of the phone, on whole pixels.
    fn screen_rect(&self) -> Rect {
        self.screen_of(self.size())
    }

    fn screen_of(&self, (mut w, mut h): (f32, f32)) -> Rect {
        let mut c = self.local((self.centre.0 as i32, self.centre.1 as i32));
        if self.full {
            let view = self.view();
            let k = (view.w / w).min(view.h / h);
            (w, h) = (w * k, h * k);
            c = view.centre();
        }
        let whole = |v: f32| (v * self.scale).round() / self.scale;
        rect(whole(c.0 - w / 2.0), whole(c.1 - h / 2.0), whole(w), whole(h))
    }

    fn body_rect(&self) -> Rect {
        self.screen_rect().grown(BEZEL)
    }

    fn bar_rect(&self) -> Rect {
        let view = self.view();
        if self.full {
            let w = (view.w - 20.0).min(460.0);
            return rect((view.w - w) / 2.0, 14.0, w, BAR);
        }
        self.bar_over(self.body_rect())
    }

    fn bar_over(&self, body: Rect) -> Rect {
        let view = self.view();
        let w = body.w.max(320.0).min(view.w - 4.0);
        // Near the upper edge of the screen the island slides over the phone.
        let top = (self.area.top - self.window.top) as f32 / self.scale + 4.0;
        rect(body.centre().0 - w / 2.0, (body.y - BAR - 8.0).max(top), w, BAR)
    }

    fn buttons(&self) -> Vec<(Rect, Act, Kind)> {
        let r = self.bar_rect();
        let mut x = r.right() - CAPTION_W * 3.0;
        let caption = |i: f32| rect(x + i * CAPTION_W, r.y, CAPTION_W, r.h);
        let mut out = vec![(caption(0.0), Act::Minimize, Kind::Caption(Caption::Minimize)),
                           (caption(1.0), Act::Full, Kind::Caption(Caption::Full)),
                           (caption(2.0), self.closing(), Kind::Caption(Caption::Close))];
        // Room for the line between them.
        x -= 7.0;
        let mut tools = vec![(Act::More, Icon::More),
                             (Act::Pin, if self.config.flag("on_top") { Icon::Pinned } else { Icon::Pin })];
        if self.state == State::Video {
            tools.push((Act::Shot, Icon::Shot));
        }
        if matches!(self.state, State::Video | State::Locked | State::Connecting) {
            tools.push((Act::Mute, if self.silent() { Icon::Mute } else { Icon::Speaker }));
        }
        if self.controls() && r.w > 380.0 {
            tools.push((Act::Search, Icon::Search));
        }
        for (act, icon) in tools {
            x -= TOOL_W;
            out.push((rect(x, r.centre().1 - 13.0, TOOL_W - 1.0, 26.0), act, Kind::Tool(icon)));
        }
        if self.recording.is_some() && !self.saving {
            out.push((rect(r.x + 11.0, r.centre().1 - 11.0, 22.0, 22.0), Act::Record, Kind::Stop));
            // Only with room for the time beside it.
            if self.can_pause() && x - r.x > 112.0 {
                out.push((rect(r.x + 38.0, r.centre().1 - 11.0, 22.0, 22.0), Act::Pause, Kind::Pause));
            }
        }
        out
    }

    /// The phone, as it looks with the picture that it sends.
    fn phone(&self) -> phones::Look {
        phones::find(self.config.text("model"), self.source)
    }

    /// How many quarters the phone is turned to the right.
    fn quarters(&self) -> usize {
        let angle = self.input.rotation.rem_euclid(360);
        // When the angle does not go with the shape, the picture of the upright phone is a wide one.
        let upright = if (self.source.0 > self.source.1) == (angle % 180 == 0) { 90 } else { 0 };
        ((angle + upright) / 90 % 4) as usize
    }

    /// The corners of the screen as shares of its short side, from the upper left one on, clockwise.
    fn shares(&self) -> [f32; 4] {
        let mut goal = self.phone().corners;
        if matches!(self.state, State::Video | State::Locked) {
            goal.rotate_right(self.quarters());
        } else {
            // The screens of the program itself are tall ones, with the same corners everywhere.
            let most = goal.into_iter().fold(0.0, f32::max);
            goal = [if most > 0.05 { most } else { ROUND }; 4];
        }
        let share = self.morph_share();
        if share < 1.0 { std::array::from_fn(|i| self.bent[i] + (goal[i] - self.bent[i]) * share) } else { goal }
    }

    /// The radii of the corners of the screen in this place.
    fn corners(&self, r: Rect) -> [f32; 4] {
        self.shares().map(|share| share * r.w.min(r.h))
    }

    /// The largest of them, on the outside of the body.
    fn body_radius(&self) -> f32 {
        self.corners(self.screen_rect()).into_iter().fold(0.0, f32::max) + BEZEL
    }

    fn sides(&self) -> Vec<(Button, Rect)> {
        let shown = self.config.flag("frame") && self.config.flag("sides");
        if self.full || !shown || !matches!(self.state, State::Video | State::Locked) {
            return Vec::new();
        }
        // Beside the screen, because the phone has its keys there and marks them there itself.
        let (r, quarters) = (self.screen_rect(), self.quarters());
        // Upright. While the window changes its shape it may still be a wide one here.
        let (w, h) = if quarters % 2 == 0 { (r.w, r.h) } else { (r.h, r.w) };
        let (cx, cy) = r.centre();
        // They stand out of the body, which covers their inner part.
        const THICK: f32 = 6.0;
        const OUT: f32 = BEZEL + 3.5;
        self.phone().keys.iter().map(|key| {
            let part = |long: f32| ((key.middle - key.half - 0.5) * long, (key.middle + key.half - 0.5) * long);
            let ((left, right), (top, bottom)) = match key.side {
                Side::Left => ((-w / 2.0 - OUT, -w / 2.0 - OUT + THICK), part(h)),
                Side::Right => ((w / 2.0 + OUT - THICK, w / 2.0 + OUT), part(h)),
                Side::Top => (part(w), (-h / 2.0 - OUT, -h / 2.0 - OUT + THICK)),
            };
            let (mut a, mut b) = ((left, top), (right, bottom));
            for _ in 0..quarters {
                (a, b) = ((-a.1, a.0), (-b.1, b.0));
            }
            let (x, y) = (a.0.min(b.0), a.1.min(b.1));
            (key.button, rect(cx + x, cy + y, (a.0 - b.0).abs(), (a.1 - b.1).abs()))
        }).collect()
    }

    fn side_at(&self, pos: (f32, f32)) -> Option<Button> {
        self.sides().into_iter().find(|(_, r)| r.grown(4.0).contains(pos)).map(|(button, _)| button)
    }

    fn button_at(&self, pos: (f32, f32)) -> Option<Act> {
        if self.bar() < 0.3 {
            return None;
        }
        self.buttons().into_iter().find(|(r, ..)| r.grown_xy(1.0, 5.0).contains(pos)).map(|(_, act, _)| act)
    }

    fn link_at(&self, pos: (f32, f32)) -> Option<Act> {
        self.links.borrow().iter().find(|(r, _)| r.contains(pos)).map(|(_, act)| *act)
    }

    /// On the island or on the slider below it.
    fn on_bar(&self, pos: (f32, f32)) -> bool {
        self.bar() > 0.3 && self.bar_rect().contains(pos) || self.on_level(pos)
    }

    /// The slider for the volume, below its button and over the upper end of the phone.
    fn level_rect(&self) -> Option<Rect> {
        let (button, ..) = self.buttons().into_iter().find(|(_, act, _)| *act == Act::Mute)?;
        let (bar, (w, h)) = (self.bar_rect(), art::LEVEL);
        let x = (button.centre().0 - w / 2.0).min(bar.right() - w).max(bar.x);
        Some(rect(x.round(), bar.bottom() + 6.0, w, h))
    }

    fn on_level(&self, pos: (f32, f32)) -> bool {
        self.level.is_some() && self.level_rect().is_some_and(|r| r.grown(8.0).contains(pos))
    }

    /// The border under the mouse. It follows the rounded outline of the phone.
    fn edge_at(&self, pos: (f32, f32)) -> Option<(i32, i32)> {
        if self.full || self.on_bar(pos) {
            return None;
        }
        let video = self.state == State::Video;
        if video && !self.config.flag("frame") {
            return art::edge(self.screen_rect(), 0.0, 4.0, pos);
        }
        // The picture itself belongs to the phone.
        art::edge(self.body_rect(), self.body_radius(), if video { BEZEL } else { BEZEL + 2.0 }, pos)
    }

    fn controls(&self) -> bool {
        self.state == State::Video && self.session.as_ref().is_some_and(Session::live)
    }

    /// The mouse is over the phone's screen and not over something of the window.
    fn touches(&self, pos: (f32, f32)) -> bool {
        self.controls() && self.question.is_none() && self.card.is_none() && self.search.is_none() && self.pick.is_none()
            && self.screen_rect().contains(pos)
            && self.edge_at(pos).is_none() && self.button_at(pos).is_none() && !self.on_bar(pos)
    }

    fn point(&mut self, pos: (f32, f32)) {
        let r = self.screen_rect();
        self.input.point((((pos.0 - r.x) / r.w) as f64, ((pos.1 - r.y) / r.h) as f64), pos);
    }

    // ----------------------------------------------------------------------------------------------- drawing

    fn bar(&self) -> f32 {
        self.bar_from + (self.bar_goal - self.bar_from) * soft(motion::since(self.bar_since) / FADE)
    }

    fn spinning(&self) -> bool {
        self.state == State::Connecting
            || self.state == State::Pairing && self.pairing.as_ref().is_some_and(|p| p.stage == Stage::Waiting)
    }

    fn phase(&self) -> f32 {
        let turn = if self.state == State::Connecting { 0.9 } else { 1.8 };
        (self.born.elapsed().as_secs_f64() / turn).fract() as f32
    }

    fn look<'a>(&self, entry: Entry, touch: &'a dyn Fn(Act) -> motion::Touch) -> Look<'a> {
        let wave = self.spinning() && motion::allowed();
        Look {
            entry, ground: soft(motion::since(self.show.ground) / GROW), touch,
            wave: wave.then(|| (self.born.elapsed().as_secs_f64() / 2.4).fract() as f32),
        }
    }

    /// Lets everything that moves follow what has happened. True while something is on its way.
    fn follow(&mut self) -> bool {
        let show = &mut self.show;
        if let (Some(new), Some((old, _))) = (&self.toast, show.toast.shown())
            && words_of(&new.text) != words_of(&old.text)
        {
            show.toast.again();
        }
        let over = self.hover.or(self.link_hover);
        let pressed = if let Press::Act(act) = self.press { Some(act).filter(|act| over == Some(*act)) } else { None };
        let entered = motion::since(show.entered);
        let moves = [
            show.search.follow(self.search.as_ref()),
            self.search.as_ref().is_some_and(Search::moving),
            show.question.follow(self.question.as_ref()),
            show.card.follow(self.card.as_ref()),
            show.toast.follow(self.toast.as_ref()),
            show.pick.follow(self.pick.as_ref()),
            show.over.follow(self.over.then_some(&())),
            show.level.follow(self.level.map(|_| &())),
            show.buttons.follow(over, pressed),
            show.sides.follow(self.side_hover, self.side_down),
            self.state != State::Video && !Entry(entered).over(),
            self.state != State::Video && motion::since(show.ground) < GROW,
            self.pairing.as_ref().is_some_and(|p| self.state == State::Pairing && !Entry(motion::since(p.since)).over()),
            // Later the timer is enough, for a phone that is away for long.
            self.state == State::Connecting && self.retry.is_none() && motion::allowed() && entered < 30.0,
        ];
        moves.contains(&true)
    }

    /// Draws what has changed. True when something still moves.
    fn frame(&mut self) -> bool {
        if self.lost {
            return false;
        }
        let mut moving = false;
        let away = self.away() || self.covered && Instant::now() < self.glimpse;
        if away {
            (self.dirty, self.fresh) = (false, false);
        }
        if let Some(player) = &self.player {
            // Whoever looks for something on the screen needs its pictures.
            player.sleep(away && self.state == State::Video && self.hold.is_none() && self.paste.is_none());
        }
        if self.dirty || self.fresh {
            if std::mem::take(&mut self.starts) {
                // Everything that takes time is ready before the first step.
                self.shrink(None);
                self.morph = self.morph.map(|_| motion::now());
            }
            moving = self.morph.is_some_and(|t| motion::since(t) < MORPH);
            if !moving {
                (self.morph, self.old, self.from) = (None, None, self.to);
            }
            if self.bar_from != self.bar_goal && motion::since(self.bar_since) < FADE {
                moving = true;
            } else {
                self.bar_from = self.bar_goal;
            }
            moving |= self.follow();
            if self.dirty || moving || self.state != State::Video {
                self.kept = None;
            } else if self.kept.as_ref().is_none_or(|kept| kept.since.elapsed() > KEPT) {
                self.kept = Some(self.keep());
            }
            let part = self.part().filter(|_| self.placed);
            let straight = part.and_then(|(part, rotation)| self.straight(part, rotation));
            self.shrink(straight.as_ref().map(|(corners, _)| corners.as_slice()));
            let outline = self.outline();
            if self.placed {
                self.widen(&outline);
            }
            if let Some(mut surface) = self.surface.take() {
                let small = self.small.as_ref().map(|(small, _)| small.clone());
                let result = if let Some(((part, rotation), small)) = part.zip(small) {
                    let mut shrinker = std::mem::take(&mut self.shrinker);
                    let done = straight.is_some_and(|(corners, rest)| {
                        let place = (part.left, part.top);
                        let draw = (!corners.is_empty()).then_some(|p: &Painter| self.paint_part(p, &small, rotation, true));
                        let done = surface.draw_straight(&self.kit, self.scale, part, draw,
                            |window| shrinker.straight(&self.kit, window, place, &rest));
                        if let Err(error) = &done {
                            log!("window", "pictures take the way through Direct2D: {:08x}", error.code().0);
                            self.roundabout.set(true);
                            shrinker.complete(&self.kit);
                        }
                        done.is_ok()
                    });
                    self.shrinker = shrinker;
                    if done { Ok(()) } else {
                        surface.draw_part(&self.kit, self.scale, false, Some(part), |p| self.paint_part(p, &small, rotation, false))
                    }
                } else if self.placed {
                    if let Some(kept) = &mut self.kept {
                        kept.drawn += 1;
                    }
                    surface.draw(&self.kit, self.scale, moving, |p| self.paint(p))
                } else {
                    self.placed = true;
                    let w = self.window;
                    let size = ((w.right - w.left).max(1) as u32, (w.bottom - w.top).max(1) as u32);
                    let next = surface.prepare(&self.kit, self.scale, size, |p| self.paint(p));
                    self.kept = None;
                    next.and_then(|next| surface.change(next, || {
                        surface::place(self.main, w);
                        self.cut(outline.clone());
                    }))
                };
                self.surface = Some(surface);
                self.check(result);
            }
            if self.morph.is_none() && self.region != outline {
                // The larger picture must be gone first.
                surface::shown();
                self.cut(outline);
            }
            self.shown = self.shares();
            (self.dirty, self.fresh) = (moving, false);
            self.glimpse = Instant::now() + GLIMPSE;
        }
        if let Some(menu) = &mut self.menu {
            moving |= menu.frame(&self.kit, !moving);
        }
        moving
    }

    fn check(&mut self, result: Result<()>) {
        if let Err(error) = result {
            let gone = unsafe { self.kit.graphics.device.GetDeviceRemovedReason() }.is_err();
            log!("window", "drawing failed: {:08x}, device gone: {gone}", error.code().0);
            self.lost |= gone;
        }
    }

    /// Makes the picture as small as the window shows it, once for every picture. When the most of it goes straight into
    /// the window, only these places.
    fn shrink(&mut self, only: Option<&[RECT]>) {
        let Some(picture) = self.picture.as_ref().filter(|_| self.state == State::Video) else {
            self.small = None;
            return;
        };
        // While the shape changes, in the size at the end of it.
        let r = self.screen_of(if self.morph.is_some() { self.to } else { self.size() });
        let mut size = ((r.w * self.scale).round() as u32, (r.h * self.scale).round() as u32);
        if picture.rotation % 180 != 0 {
            size = (size.1, size.0);
        }
        if self.small.as_ref().is_none_or(|(_, have)| *have != size) {
            self.small = self.shrinker.run(&self.kit, picture, size, only).map(|image| (image, size));
            if self.small.is_none() {
                self.image = self.kit.source(picture);
            }
            if self.shrinker.refused && let Some(player) = &self.player {
                player.stop_lending();
            }
        } else {
            self.shrinker.complete(&self.kit);
        }
    }

    /// Draws what does not change from one picture of the phone to the next.
    fn keep(&self) -> Kept {
        let (s, view, screen, bar) = (self.scale, self.view(), self.screen_rect(), self.bar_rect().grown(20.0));
        // Drawn in the same place as in the window, so that it comes out the same to the pixel.
        let still = |r: Rect, draw: &dyn Fn(&Painter)| {
            let (w, h) = ((view.w * s).round(), (view.h * s).round());
            let (x, y) = ((r.x * s).floor().max(0.0), (r.y * s).floor().max(0.0));
            let (right, bottom) = ((r.right() * s).ceil().min(w), (r.bottom() * s).ceil().min(h));
            let image = self.kit.offscreen(w as u32, h as u32, s, draw).ok()?;
            Some((image, rect(x / s, y / s, (right - x) / s, (bottom - y) / s)))
        };
        let framed = !self.full && self.config.flag("frame");
        let shown = self.bar() >= 1.0;
        let island = shown && framed && self.bar_rect().bottom() <= screen.y;
        let body = self.body_rect().grown(36.0);
        let under = framed.then(|| still(if island { body.united(&bar) } else { body }, &|p| {
            self.paint_body(p);
            if island {
                self.paint_bar(p);
            }
        })).flatten();
        Kept {
            since: Instant::now(), drawn: 0,
            shape: framed.then(|| self.kit.rounded(screen, self.corners(screen))),
            island: island && under.is_some(),
            over: if shown && !island { still(bar, &|p| self.paint_bar(p)) } else { None },
            under,
        }
    }

    /// The graphics card was gone, for example after its driver was updated.
    fn recover(&mut self) {
        let Ok(kit) = Graphics::new().and_then(Kit::new) else { return };
        let had_session = self.session.is_some();
        self.end_session();
        (self.menu, self.tip, self.old, self.back, self.ghost) = (None, None, None, None, None);
        self.show.menus.clear();
        self.show.search = Layer::new();
        self.drop_picture();
        self.shelf = Shelf::default();
        (self.surface, self.kept, self.small) = (None, None, None);
        if !std::mem::replace(&mut self.placed, true) {
            surface::place(self.main, self.window);
        }
        self.shrinker = Shrinker::default();
        self.kit = kit;
        self.surface = Surface::new(&self.kit, self.main).ok();
        self.lost = self.surface.is_none();
        self.dirty = true;
        if had_session {
            self.start();
        }
    }

    /// Clicks beside the phone go to what is behind the window. While it changes its shape, this is the room for all of
    /// the movement. Nothing means the whole window.
    fn outline(&self) -> Vec<RECT> {
        if self.full || self.resizing() {
            return Vec::new();
        }
        let framed = self.config.flag("frame") || self.state != State::Video;
        let bar = self.bar_goal > 0.0 || self.bar() > 0.01;
        let mut parts = Vec::new();
        for size in if self.morph.is_some() { vec![self.from, self.to] } else { vec![self.size()] } {
            let screen = self.screen_of(size);
            let body = screen.grown(BEZEL);
            parts.push(if framed { body.grown(26.0).moved(0.0, 7.0).united(&body.grown(9.0)) } else { screen.grown(9.0) });
            if bar {
                parts.push(self.bar_over(body).grown(17.0));
            }
        }
        if let Some(r) = self.level_rect().filter(|_| self.level.is_some() || self.show.level.shown().is_some()) {
            parts.push(r.grown(16.0));
        }
        if self.morph.is_some() {
            parts = parts.into_iter().reduce(|all, part| all.united(&part)).into_iter().collect();
        }
        let px = |v: f32| (v * self.scale).round() as i32;
        parts.into_iter().map(|r| RECT { left: px(r.x), top: px(r.y), right: px(r.right()), bottom: px(r.bottom()) }).collect()
    }

    /// Makes room for the next picture, while the one before is still shown in full.
    fn widen(&mut self, outline: &[RECT]) {
        let inside = |a: &RECT, b: &RECT| a.left >= b.left && a.top >= b.top && a.right <= b.right && a.bottom <= b.bottom;
        if self.region.is_empty() || !outline.is_empty() && outline.iter().all(|a| self.region.iter().any(|b| inside(a, b))) {
            return;
        }
        let both = if outline.is_empty() { Vec::new() } else { self.region.iter().chain(outline).copied().collect() };
        self.cut(both);
    }

    fn cut(&mut self, parts: Vec<RECT>) {
        if parts == self.region {
            return;
        }
        unsafe {
            let whole = parts.iter().map(|r| CreateRectRgn(r.left, r.top, r.right, r.bottom)).reduce(|all, part| {
                CombineRgn(Some(all), Some(all), Some(part), RGN_OR);
                let _ = DeleteObject(part.into());
                all
            });
            // The region belongs to Windows from now on.
            SetWindowRgn(self.main, whole, false);
        }
        self.region = parts;
    }

    /// Whether nothing lies over the picture of the phone.
    fn alone(&self) -> bool {
        let show = &self.show;
        self.state == State::Video && self.morph.is_none() && self.old.is_none() && show.search.shown().is_none()
            && show.pick.shown().is_none() && show.question.shown().is_none() && show.card.shown().is_none() && show.over.shown().is_none() && show.toast.shown().is_none()
    }

    /// The place of the screen in pixels and how its picture is turned, when nothing else in the window has changed.
    fn part(&self) -> Option<(RECT, i32)> {
        let kept = self.kept.as_ref().filter(|kept| kept.drawn >= 2 && kept.over.is_none())?;
        let bar = self.bar();
        // The slider lies over the picture too, but it is drawn after it.
        if !self.alone() || self.show.level.shown().is_some() || bar > 0.01 && bar < 1.0 || kept.shape.is_some() != kept.under.is_some() {
            return None;
        }
        Some((self.pixels(self.screen_rect()), self.picture.as_ref()?.rotation))
    }

    fn pixels(&self, r: Rect) -> RECT {
        let px = |v: f32| (v * self.scale).round() as i32;
        RECT { left: px(r.x), top: px(r.y), right: px(r.right()), bottom: px(r.bottom()) }
    }

    /// The squares around the round corners of the screen, where something of the body can be seen.
    fn corner_places(&self) -> [Rect; 4] {
        let (screen, s, corners) = (self.screen_rect(), self.scale, self.corners(self.screen_rect()));
        std::array::from_fn(|i| {
            let side = ((corners[i] * s).ceil() + 1.0) / s;
            rect(if matches!(i, 1 | 2) { screen.right() - side } else { screen.x }, if i > 1 { screen.bottom() - side } else { screen.y }, side, side)
        })
    }

    /// The places for Direct2D, inside of the picture, and those that the card can fill by itself, inside of the window.
    fn straight(&self, part: RECT, rotation: i32) -> Option<(Vec<RECT>, Vec<RECT>)> {
        if rotation != 0 || self.roundabout.get() {
            return None;
        }
        if self.kept.as_ref()?.under.is_none() {
            return Some((Vec::new(), vec![part]));
        }
        let corners = self.corner_places().map(|r| self.pixels(r));
        let rest = beside(part, &corners)?;
        let moved = |r: RECT| RECT { left: r.left - part.left, top: r.top - part.top, right: r.right - part.left, bottom: r.bottom - part.top };
        Some((corners.map(moved).to_vec(), rest))
    }

    /// Puts the next picture of the phone into the window, where everything else stays. Or only into the corners, when
    /// the rest of it takes the shorter way.
    fn paint_part(&self, p: &Painter, small: &ID2D1Bitmap1, rotation: i32, only_corners: bool) {
        let (screen, s) = (self.screen_rect(), self.scale);
        self.links.borrow_mut().clear();
        let Some((kept, (image, place))) = self.kept.as_ref().and_then(|kept| Some((kept, kept.under.as_ref()?))) else {
            return p.ready(small, rotation, screen, None);
        };
        for corner in self.corner_places() {
            p.wipe(corner);
            p.clipped(corner, || {
                p.copy(image, *place, s);
                if only_corners {
                    p.ready(small, rotation, screen, kept.shape.as_ref());
                }
            });
        }
        if !only_corners {
            p.ready(small, rotation, screen, kept.shape.as_ref());
        }
    }

    fn content(&self, p: &Painter, r: Rect) {
        let mut links = Links::new();
        let touch = |act| self.show.buttons.of(act);
        let look = self.look(Entry(motion::since(self.show.entered)), &touch);
        match self.state {
            State::Video => {
                if let Some(picture) = &self.picture {
                    match (&self.small, &self.image) {
                        (Some((small, _)), _) if self.morph.is_some() => p.fitted(small, picture.rotation, r),
                        (Some((small, _)), _) => p.ready(small, picture.rotation, r, None),
                        (None, Some(image)) => p.picture(image, picture, r),
                        _ => {}
                    }
                }
            }
            State::Waiting => links = screens::draw(p, r, &Screen::Waiting, &look),
            State::Connecting => {
                links = screens::draw(p, r, &Screen::Connecting {
                    name: &self.phone_name, phase: self.phase(), again: self.retry.is_some(),
                    silent: self.retry.as_ref().is_some_and(|retry| retry.since.elapsed() > SILENT),
                }, &look);
            }
            State::Pairing => {
                if let Some(pairing) = &self.pairing {
                    links = screens::draw(p, r, &Screen::Pairing {
                        stage: &pairing.stage, phase: self.phase(), since: Entry(motion::since(pairing.since)),
                    }, &look);
                }
            }
            State::Locked => links = screens::draw(p, r, &Screen::Locked {
                back: self.back.as_ref(), busy: self.busy, code: self.guard.locked == Some(true) && self.coded(),
            }, &look),
            State::Failed => links = screens::draw(p, r, &Screen::Failed { detail: self.failure }, &look),
        }
        *self.links.borrow_mut() = links;
    }

    fn paint(&self, p: &Painter) {
        let screen = self.screen_rect();
        let mut shape = None;
        if self.full {
            p.block(self.view(), rgb(0));
        } else if self.config.flag("frame") || self.state != State::Video {
            match self.kept.as_ref().and_then(|kept| kept.under.as_ref()) {
                Some((image, place)) => p.copy(image, *place, self.scale),
                None => self.paint_body(p),
            }
            shape = self.kept.as_ref().and_then(|kept| kept.shape.clone())
                .or_else(|| Some(p.kit.rounded(screen, self.corners(screen))));
        }
        let alone = self.small.as_ref().zip(self.picture.as_ref()).filter(|_| self.alone());
        if let Some(((small, _), picture)) = alone {
            // Nothing lies over the picture, so it can be cut to its shape at once.
            self.links.borrow_mut().clear();
            p.ready(small, picture.rotation, screen, shape.as_ref());
        } else {
            self.paint_screen(p, screen, shape.as_ref());
        }
        let bar = self.bar();
        if bar > 0.01 {
            if bar < 1.0 {
                p.within(None, bar, || p.at(0.0, (1.0 - bar) * if self.full { -12.0 } else { 8.0 }, (1.0, 1.0), || self.paint_bar(p)));
            } else {
                match &self.kept {
                    Some(Kept { over: Some((image, place)), .. }) => p.copy(image, *place, self.scale),
                    Some(Kept { island: true, .. }) => {}
                    _ => self.paint_bar(p),
                }
            }
        }
        if let Some((_, share)) = self.show.level.shown()
            && let Some(r) = self.level_rect()
        {
            // It drops out of the island.
            p.within(None, share, || p.at(0.0, (share - 1.0) * 10.0, (1.0, 1.0), || art::level(p, r, self.volume, self.silent())));
        }
    }

    /// The picture and everything that lies over it.
    fn paint_screen(&self, p: &Painter, screen: Rect, shape: Option<&ID2D1Geometry>) {
        p.within(shape, 1.0, || {
            let share = self.morph_share();
            match &self.old {
                Some(old) if share < 1.0 => {
                    match old {
                        Old::Picture(image, picture) => p.picture(image, picture, screen),
                        Old::Small(image, rotation) => p.fitted(image, *rotation, screen),
                        Old::Still(bitmap) => p.bitmap(bitmap, screen, 1.0),
                    }
                    // The picture of the phone comes a little nearer.
                    let size = if self.state == State::Video { 1.05 - 0.05 * share } else { 1.0 };
                    p.within(None, share, || p.sized(screen.centre(), size, || self.content(p, screen)));
                }
                _ => self.content(p, screen),
            }
            let show = &self.show;
            if let Some((search, share)) = show.search.shown() {
                search.draw(p, screen, &self.shelf, share);
            }
            if let Some((pick, share)) = show.pick.shown() {
                p.within(None, share, || art::choice(p, screen, pick.area().map(|a| {
                    rect(screen.x + a.x * screen.w, screen.y + a.y * screen.h, a.w * screen.w, a.h * screen.h)
                })));
            }
            if let Some((card, share)) = show.card.shown() {
                let touch = |act| show.buttons.of(act);
                let look = Look { ground: 1.0, ..self.look(show.card.entry(), &touch) };
                p.within(None, share, || {
                    let links = card.draw(p, screen, &look, share, self.active.then_some(self.caret.1));
                    if self.card.is_some() {
                        *self.links.borrow_mut() = links;
                    }
                });
            }
            if let Some((q, share)) = show.question.shown() {
                let touch = |act| show.buttons.of(act);
                let look = Look { ground: 1.0, ..self.look(show.question.entry(), &touch) };
                p.within(None, share, || {
                    let links = screens::question(p, screen, q.title, q.text, q.yes, &look);
                    if self.question.is_some() {
                        *self.links.borrow_mut() = links;
                    }
                });
            }
            if let Some((_, share)) = show.over.shown() {
                let text = tr("Отпустите, чтобы отправить на iPhone");
                p.within(None, share, || art::welcome(p, screen, self.corners(screen), text, share));
            }
            if let Some((toast, share)) = show.toast.shown() {
                let r = self.toast_rect(p.kit, &toast.text);
                p.within(None, share, || {
                    p.at(0.0, (1.0 - share) * 22.0, (1.0, 1.0), || {
                        p.sized(r.centre(), 0.9 + 0.1 * share, || art::toast(p, r, &toast.text));
                    });
                });
            }
        });
    }


    fn paint_body(&self, p: &Painter) {
        let (screen, body) = (self.screen_rect(), self.body_rect());
        p.shadow(body, self.body_radius(), 26.0, 130, 7.0);
        self.paint_sides(p, body);
        p.fill(&p.kit.rounded(body, self.corners(screen).map(|radius| radius + BEZEL)), BODY);
    }

    fn toast_rect(&self, kit: &Kit, text: &str) -> Rect {
        art::toast_rect(kit.width(text, 13.0, 600), self.screen_rect())
    }

    /// Slim keys of the same dark metal as the body, which covers their inner part.
    fn paint_sides(&self, p: &Painter, body: Rect) {
        let (cx, cy) = body.centre();
        for (button, mut r) in self.sides() {
            let tall = r.h > r.w;
            let touch = self.show.sides.of(button);
            let depth = 1.8 * touch.press;
            let (x, y) = (depth.copysign(cx - r.centre().0), depth.copysign(cy - r.centre().1));
            r = if tall { r.moved(x, 0.0) } else { r.moved(0.0, y) };
            let (centre, end) = ((46.0 + 28.0 * touch.over) as u8, (22.0 + 18.0 * touch.over) as u8);
            let grey = |v: u8| Colour(v, v, v + 2, 255);
            p.metal(r, 1.8, &[(0.0, grey(end)), (0.12, grey(centre)), (0.88, grey(centre)), (1.0, grey(end))]);
        }
    }

    fn paint_bar(&self, p: &Painter) {
        let (r, dark) = (self.bar_rect(), art::is_dark());
        let mut ink = art::island(p, r, dark, !self.full);
        let (mut left, mut right) = (r.x + 14.0, r.right());
        for (place, act, kind) in self.buttons() {
            let touch = self.show.buttons.of(act);
            match kind {
                Kind::Stop | Kind::Pause => {
                    left = left.max(place.right() + 8.0);
                    if act == Act::Record {
                        art::stop_button(p, place, touch);
                    } else {
                        art::pause_button(p, place, self.paused.is_some(), dark, touch);
                    }
                    continue;
                }
                Kind::Caption(name) => {
                    let other = name == Caption::Full && self.full;
                    art::caption_button(p, r, place, name, ink, dark, touch, other, self.scale);
                }
                Kind::Tool(icon) => {
                    let on = act == Act::Pin && self.config.flag("on_top") || act == Act::Search && self.search.is_some();
                    art::tool_button(p, place, icon, if on { BLUE } else { ink }, dark, touch);
                }
            }
            right = right.min(place.x);
        }
        p.block(rect(r.right() - 3.0 * CAPTION_W - 4.0, r.centre().1 - 8.0, 1.0, 16.0), ink.alpha(46));
        let name = self.config.text("phone");
        let idle = matches!(self.state, State::Waiting | State::Failed | State::Pairing);
        let mut title = if idle { "OpenMirroring" } else if name.is_empty() { "iPhone" } else { name }.to_string();
        let room = right - 5.0 - left;
        if self.saving {
            title = tr("Сохранение…").into();
            ink = ALARM;
        } else if let Some(clock) = &self.clock {
            title = format!("{} {clock}", tr(if self.paused.is_some() { "Пауза" } else { "Запись" }));
            if p.kit.width(&title, 13.0, 600) > room {
                title.clone_from(clock);
            }
            ink = if self.paused.is_some() { art::resting(dark) } else { ALARM };
        }
        p.text(rect(left, r.y, room, r.h - 1.0), &title, 13.0, 600, ink, Align::Left);
    }

    // ------------------------------------------------------------------------------------------------ states

    /// Keeps what is on the screen now for the soft change.
    fn snapshot(&mut self) {
        self.shrinker.complete(&self.kit);
        self.old = match (self.state, &self.picture) {
            (State::Video, Some(picture)) => match &self.small {
                Some((small, _)) => Some(Old::Small(small.clone(), picture.rotation)),
                None => self.kit.source(picture).map(|image| Old::Picture(image, picture.clone())),
            },
            (State::Video, _) => None,
            _ => {
                let (w, h) = self.size();
                let px = |v: f32| (v * self.scale).round().max(1.0) as u32;
                let still = self.kit.offscreen(px(w), px(h), self.scale, |p| self.content(p, rect(0.0, 0.0, w, h)));
                still.ok().map(Old::Still)
            }
        };
        self.shrinker.let_go();
    }

    fn go(&mut self, state: State) {
        self.snapshot();
        self.show.entered = motion::now();
        if matches!(self.state, State::Video | State::Locked) {
            self.show.ground = motion::now();
        }
        self.state = state;
        if state != State::Video {
            self.search = None;
            self.end_pick();
        }
        self.back = match (&self.picture, state) {
            (Some(picture), State::Locked) => self.kit.blurred(picture),
            _ => None,
        };
        self.keep_awake();
        self.start_morph();
    }

    fn keep_awake(&self) {
        // Not for hours beside a phone that is gone.
        let on = matches!(self.state, State::Video | State::Connecting | State::Pairing) && self.retry.is_none()
            && self.tray.is_none();
        let mut flags = ES_CONTINUOUS;
        if on {
            flags |= ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED;
        }
        unsafe { SetThreadExecutionState(flags) };
    }

    fn say(&mut self, text: &str) {
        self.say_with(text, None);
    }

    fn say_with(&mut self, text: &str, act: Option<Act>) {
        self.toast = Some(Toast { text: tr(text).into(), act, until: Instant::now() + Duration::from_millis(3500) });
        self.dirty = true;
    }

    fn drop_picture(&mut self) {
        (self.picture, self.image, self.small) = (None, None, None);
        self.dirty = true;
    }

    /// Connects, as soon as an earlier session is really over.
    fn start(&mut self) {
        if self.session.is_some() || self.start_next {
            return;
        }
        self.retry = None;
        // What was copied before this connection is not sent to the phone.
        (self.shared, self.synced) = (unsafe { GetClipboardSequenceNumber() }, false);
        self.begin();
    }

    fn begin(&mut self) {
        (self.pairing, self.paired_at) = (None, None);
        let name = self.config.text("phone");
        self.phone_name = if name.is_empty() { "iPhone" } else { name }.into();
        self.busy = false;
        self.connecting_since = Instant::now();
        if self.state != State::Connecting {
            self.go(State::Connecting);
        }
        self.drop_picture();
        if self.ending.is_empty() { self.open_session() } else { self.start_next = true }
    }

    fn open_session(&mut self) {
        self.number += 1;
        let number = self.number;
        let post = self.post.clone();
        let (player, feed) = Player::start(self.kit.graphics.clone(), self.config.flag("gpu"),
            move || post.send(News::Picture(number)));
        let sound = Sound::start(self.loudness());
        if self.tray.is_some() {
            sound.sleep(true);
        }
        let (play, post) = (sound.clone(), self.post.clone());
        // Turned down, and then the last connection broke off.
        let dimmed = self.config.get("dimmed").as_i64().map(|level| (level >= 0).then_some(level));
        let outputs = Outputs {
            feed, sound: Box::new(move |data| play.packet(data)), want_key: player.want_key.clone(),
        };
        self.session = Some(Session::start(dimmed, outputs, Arc::new(move |event| post.send(News::Session(number, event)))));
        (self.player, self.sound) = (Some(player), Some(sound));
    }

    fn end_session(&mut self) {
        self.number += 1;
        self.start_next = false;
        if let Some(session) = self.session.take() {
            session.stop();
            self.ending.push(session);
        }
        // The film is completed by itself, and then it says so.
        if let Some(recorder) = self.recorder.take() {
            self.finishing.push(recorder.stop());
        }
        self.record_number += 1;
        (self.player, self.sound, self.recording, self.saving, self.clock) = (None, None, None, false, None);
        self.search = None;
        self.end_pick();
        (self.hold, self.dropped) = (None, None);
        self.front = None;
        self.stop_copying();
        (self.guard.locked, self.guard.at, self.guard.typing, self.guard.dark) = (None, None, None, false);
        if std::mem::take(&mut self.giving) || self.paste.take().is_some() {
            self.toast = None;
        }
        self.over = false;
        self.shelf = Shelf::default();
        self.input.forget();
        self.side_down = None;
        (self.outside, self.grab, self.before, self.folder) = (None, None, None, None);
        self.drop_lifted();
        if matches!(self.press, Press::Touch | Press::Grab | Press::Side(_)) {
            self.press = Press::None;
        }
    }

    fn in_front(&self, kind: fn(&str) -> bool) -> bool {
        self.front.as_deref().is_some_and(kind)
    }

    /// Only Photos and Files have something to take. Elsewhere a finger may leave the screen as well, and it is a swipe.
    /// When the phone does not tell which app is open, it is tried.
    fn has_files(&self) -> bool {
        self.front.is_none() || self.in_front(front::is_photos) || self.in_front(front::is_files)
    }

    /// Photos may have been opened a moment ago. The answer is there before the finger leaves the screen.
    fn wonder(&mut self) {
        if !self.has_files() && !std::mem::replace(&mut self.wondered, true) && let Some(session) = &self.session {
            session.look_in_front();
        }
    }

    /// What is selected in Photos or Files comes along as a whole. A finger that moves sideways there would select or
    /// deselect everything on its way, so on something selected it stays where it is.
    fn look_for_ticks(&mut self, pos: (f32, f32)) {
        self.drop_lifted();
        self.ticks.clear();
        if !self.has_files() {
            return;
        }
        self.flush();
        let Some(picture) = &self.picture else { return };
        self.ticks = self.kit.glimpse(picture).map(|screen| tile::ticks(&screen)).unwrap_or_default();
        let Some((start, _)) = self.input.start().filter(|_| !self.ticks.is_empty()) else { return };
        let on_it = self.in_front(front::is_files) || self.kit.screenshot(picture).is_some_and(|screen| {
            let inside = |tile: Rect| self.ticks.iter()
                .any(|(x, y)| tile.contains(((x * screen.width as f64) as f32, (y * screen.height as f64) as f32)));
            tile::find(&screen, start).is_ok_and(inside)
        });
        self.pinned = on_it.then_some(pos);
    }

    /// From here on the mouse carries what is selected, without the finger.
    fn lift(&mut self) {
        let Some((start, _)) = self.input.start() else { return };
        let screen = self.before.take().or_else(|| self.kit.screenshot(self.picture.as_ref()?));
        self.input.let_go();
        self.flush();
        self.lifted = Some(start);
        self.ghost = screen.as_ref().and_then(|screen| self.ghost_at(screen, start));
        self.before = screen;
    }

    fn drop_lifted(&mut self) {
        (self.pinned, self.lifted, self.ghost) = (None, None, None);
    }

    /// The photo or the file at this place, at the mouse.
    fn ghost_at(&self, screen: &Pixels, start: (f64, f64)) -> Option<Ghost> {
        let thing = tile::item(screen, start).or_else(|| tile::find(screen, start).ok()).or_else(|| tile::open(screen, start))?;
        self.ghost_of(screen, thing)
    }

    /// The finger is held beside the phone: what is on its screen comes along to the computer.
    fn start_grab(&mut self) {
        self.outside = None;
        if self.grab.is_some() || !self.controls() {
            return;
        }
        let start = self.input.start().map(|(start, _)| start).or(self.lifted.take());
        let screen = self.before.take().or_else(|| self.kit.screenshot(self.picture.as_ref()?));
        let tile = start.zip(screen.as_ref()).and_then(|(start, screen)| {
            tile::find(screen, start).map_err(|why| log!("grab", "no gallery in {} x {}: {why}", screen.width, screen.height)).ok()
        });
        // A file in a folder is only copied by its menu, even if the folder looks like a gallery. Not every phone tells
        // which app is open, but a file stands alone with its name, and the photos of a gallery touch each other.
        let files = self.in_front(front::is_files);
        let thing = start.zip(screen.as_ref()).and_then(|(start, screen)| tile::item(screen, start));
        let several = !self.ticks.is_empty();
        let photo = tile.filter(|_| !several && !files && thing.is_none());
        self.input.take_back();
        self.flush();
        // In Photos everything worth taking can be copied. A film is prepared for some seconds, and until then the phone
        // may show something else, where no finger may be held.
        let photos = photo.is_some() || self.in_front(front::is_photos) || several && !files;
        self.stop_copying();
        let what = if !several { What::File } else if photos { What::Photos } else { What::Files };
        self.hold = start.filter(|_| !photos || several).map(|place| Hold {
            what, place: if what == What::Photos { SHARE } else { place }, down: false, look: None, tries: 0, since: Instant::now(), before: None, looked: None, found: None,
        });
        if !several && self.hold.is_some() && photo.is_none() && (thing.is_some() || files) {
            self.open_its_menu();
        } else {
            let (open, close) = start.filter(|_| photo.is_some()).map(|start| self.input.open_and_close(start)).unwrap_or_default();
            let wait = match what {
                What::File => (2500, if photos { 30 } else { 0 }),
                _ if self.by_menu[photos as usize] => (300, if photos { 60 } else { 12 }),
                What::Files => (1200, 12),
                // Selected films are prepared first.
                What::Photos => (5000, 60),
            };
            if several {
                log!("grab", "selected: {what:?}, {} ticks to be seen", self.ticks.len());
            }
            if let Some(session) = &self.session {
                session.send_after(Command::Grab { folder: waiting_folder(), open, close, wait }, Duration::from_millis(180));
            }
        }
        if self.ghost.is_none() {
            self.ghost = start.zip(screen).and_then(|(start, screen)| self.ghost_at(&screen, start));
        }
        (self.press, self.grab, self.shape) = (Press::Grab, Some(None), Shape::Arrow);
        self.set_cursor();
        if self.ghost.is_none() {
            self.say_until_files();
        }
    }

    /// The finger shall be held on the file until its menu is there.
    fn open_its_menu(&mut self) {
        if let Some(hold) = &mut self.hold {
            (hold.since, hold.down, hold.look, hold.tries) = (Instant::now(), false, None, hold.tries + 1);
        }
    }

    /// Cmd+C has copied nothing of what is selected so far, so it is done as with a finger.
    fn copy_by_hand(&mut self) {
        if self.hold.as_ref().is_some_and(|hold| hold.what == What::Files) {
            return self.open_its_menu();
        }
        // The buttons are as high as the words between them.
        let Some(screen) = self.picture.as_ref().and_then(|picture| self.kit.screenshot(picture)) else { return };
        let (post, number) = (self.post.clone(), self.number);
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            post.send(News::Entry(number, reader::find_again(&screen, Some(SHARE), &reader::SELECTED).unwrap_or_default()));
        });
    }

    /// Puts the finger down as soon as the screen rests, and then looks for the menu.
    fn go_on_holding(&mut self) {
        let now = Instant::now();
        let Some(hold) = self.hold.as_mut().filter(|hold| hold.tries > 0) else { return };
        if hold.down {
            if hold.look.is_some_and(|t| now >= t) {
                self.read_its_menu();
            }
            return;
        }
        let waited = now - hold.since;
        if waited < LIFTED || waited < RESTED && now.saturating_duration_since(self.shown_at) < QUIET {
            return;
        }
        hold.before = self.picture.as_ref().and_then(|picture| self.kit.screenshot(picture)).map(Arc::new);
        (hold.down, hold.since, hold.look) = (true, now, Some(now + LOOK));
        if hold.what == What::Photos {
            let tap = self.input.tap(hold.place);
            self.input.out.extend(tap);
        } else {
            self.input.hold(hold.place);
        }
        log!("grab", "{:?}: held after {} ms", hold.what, waited.as_millis());
        self.flush();
    }

    /// Reads the menu that should be open now.
    fn read_its_menu(&mut self) {
        let screen = self.picture.as_ref().and_then(|picture| self.kit.screenshot(picture));
        let (Some(hold), Some(screen)) = (&mut self.hold, screen) else { return };
        (hold.look, hold.looked) = (None, Some(Instant::now()));
        let (post, number, before) = (self.post.clone(), self.number, hold.found);
        let without = hold.before.clone().filter(|_| hold.since.elapsed() < OPENING);
        std::thread::spawn(move || {
            // As long as nothing has opened there is nothing to read, and a file may be called like the entry.
            if without.is_some_and(|without| differs(&without, &screen) < OPENED) {
                post.send(News::Entry(number, None));
                return;
            }
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let found = reader::find_again(&screen, before, &reader::COPY).unwrap_or_else(|error| {
                log!("grab", "cannot read the screen: {:08x}", error.code().0);
                None
            });
            post.send(News::Entry(number, found));
        });
    }

    fn on_entry(&mut self, found: Option<(f64, f64)>) {
        let Some(hold) = &mut self.hold else { return };
        if hold.tries == 0 {
            hold.place.1 = found.map(|(_, y)| y).filter(|y| *y > 0.8).unwrap_or(SHARE.1);
            return self.open_its_menu();
        }
        let waited = hold.since.elapsed();
        let what = hold.what;
        // While the menu grows, its "Copy" is elsewhere a moment later. No picture since then: nothing moves.
        let still = hold.looked.is_some_and(|looked| self.shown_at < looked);
        let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        match found {
            Some(place) if still && waited > OPENING || waited > SETTLED || hold.found.is_some_and(|before| same(before, place)) => {
                log!("grab", "copy in the menu after {} ms, look {}", waited.as_millis(), hold.tries);
                self.hold = None;
                let touches = self.input.tap(place);
                if what == What::File {
                    self.send(Command::GrabBy { folder: waiting_folder(), touches });
                } else {
                    self.by_menu[(what == What::Photos) as usize] = true;
                    self.input.out.extend(touches);
                    self.flush();
                }
            }
            _ if waited < if what == What::Photos { 2 * NO_MENU } else { NO_MENU } => {
                (hold.look, hold.found, hold.tries) = (Some(Instant::now()), found, hold.tries + 1);
                if found.is_some() {
                    // Only whether it has stopped growing is missing.
                    self.read_its_menu();
                }
            }
            _ => {
                log!("grab", "no copy in the menu, {} looks", hold.tries);
                let before = hold.before.take();
                self.hold = None;
                if what != What::File {
                    // Cmd+C may still bring something. A tap is only wanted when there is something to close.
                    let now = self.picture.as_ref().and_then(|picture| self.kit.screenshot(picture));
                    if before.zip(now).is_some_and(|(before, now)| differs(&before, &now) >= OPENED) {
                        let tap = self.input.tap(if what == What::Photos { (0.5, 0.06) } else { (0.02, 0.5) });
                        self.input.out.extend(tap);
                        self.flush();
                    }
                    return;
                }
                // A tap beside a menu closes it.
                for (command, delay) in self.input.tap((0.02, 0.5)) {
                    self.input.out.push((command, delay));
                }
                self.on_files(Vec::new());
            }
        }
    }

    fn say_until_files(&mut self) {
        self.say_long(TAKING);
    }

    /// How far the files are.
    fn say_share(&mut self, percent: u32) {
        let taking = self.copying.is_some() || self.grab.is_some_and(|to| to != Some(Released::Here));
        let text = if self.giving { SENDING } else if taking { TAKING } else { return };
        self.say_long(text);
        if let Some(toast) = &mut self.toast {
            toast.text = format!("{} {percent} %", toast.text);
        }
    }

    /// Whether something else hides the window, so that nobody could see its pictures.
    fn look_for_cover(&mut self) {
        let now = Instant::now();
        if now < self.cover_at {
            return;
        }
        let covered = self.state == State::Video && !self.away() && cover::hidden(self.main);
        // Nobody has to wait when it can be seen again.
        self.cover_at = now + if covered { Duration::ZERO } else { Duration::from_millis(400) };
        if covered != self.covered {
            (self.covered, self.dirty) = (covered, true);
        }
    }

    /// Asks for a newer version on a thread of its own.
    fn look_for_update(&mut self, asked: bool) {
        if asked {
            self.say_long("Проверяю обновления…");
        }
        let post = self.post.clone();
        std::thread::spawn(move || post.send(News::Update(asked, update::latest())));
    }

    fn on_update(&mut self, asked: bool, latest: Option<String>) {
        if asked {
            (self.toast, self.dirty) = (None, true);
        }
        match latest {
            Some(latest) => {
                self.config.set("asked", update::clock());
                if update::is_newer(&latest, &update::own()) {
                    self.newer = Some(latest);
                    self.tell_update();
                } else if asked {
                    self.say(&format!("{} {}", tr("Установлена последняя версия"), update::own()));
                }
            }
            None if asked => self.say("Не удалось проверить обновления"),
            None => {}
        }
    }

    /// Once, and only when nothing else is being said.
    fn tell_update(&mut self) {
        if self.tray.is_none() && self.toast.is_none() && self.question.is_none() && self.card.is_none() && self.press == Press::None && self.grab.is_none()
            && matches!(self.state, State::Waiting | State::Failed | State::Video)
            && let Some(version) = self.newer.take()
        {
            let text = format!("{} {}  ·  {}", tr("Вышла новая версия"), update::short(&version), tr("Обновить"));
            self.offered = Some(version);
            self.say_with(&text, Some(Act::Update));
            if let Some(toast) = &mut self.toast {
                toast.until += Duration::from_secs(9);
            }
        }
    }

    /// Downloads the version the user was told of. The picture goes on meanwhile.
    fn install_update(&mut self) {
        self.toast = None;
        if self.loading || self.next.is_some() {
            return;
        }
        let Some(version) = self.offered.clone() else { return };
        self.loading = true;
        self.say_long(LOADING);
        let post = self.post.clone();
        std::thread::spawn(move || {
            let program = update::install(&version, |percent| post.send(News::Loaded(percent)));
            post.send(News::Installed(program));
        });
    }

    /// Whether this sentence, without its percent, is the one being said.
    fn saying(&self, text: &str) -> bool {
        self.toast.as_ref().is_some_and(|toast| words_of(&toast.text) == tr(text))
    }

    fn on_loaded(&mut self, percent: u32) {
        // Something else that is being said is not cut off.
        if self.loading && (self.toast.is_none() || self.saying(LOADING)) {
            self.say_long(LOADING);
            if let Some(toast) = &mut self.toast {
                toast.text = format!("{} {percent} %", toast.text);
            }
        }
    }

    fn on_installed(&mut self, program: Option<PathBuf>) {
        self.loading = false;
        if self.saying(LOADING) {
            (self.toast, self.dirty) = (None, true);
        }
        if program.is_none() {
            self.say_with(&format!("{}  ·  {}", tr("Не удалось обновить"), tr("Открыть")), Some(Act::UpdatePage));
            if let Some(toast) = &mut self.toast {
                toast.until += Duration::from_secs(9);
            }
            return;
        }
        self.next = program;
        if !self.idle() {
            self.say("Обновление готово. Программа перезапустится, когда освободится");
        }
    }

    /// Whether the program may be started anew without taking anything from the user.
    fn idle(&self) -> bool {
        self.recorder.is_none() && !self.saving && self.finishing.iter().all(|film| film.is_finished()) && !self.giving
            && self.paste.is_none() && self.grab.is_none() && self.carry.is_none() && self.pick.is_none() && self.search.is_none()
            && self.question.is_none() && self.card.is_none() && self.menu.is_none() && self.press == Press::None
            && self.state != State::Pairing
    }

    fn say_updated(&mut self) {
        self.say(&format!("{} {}", tr("Обновлено до"), update::own()));
        if let Some(toast) = &mut self.toast {
            toast.until += Duration::from_secs(3);
        }
    }

    /// Stays until something else is said.
    fn say_long(&mut self, text: &str) {
        self.say(text);
        if let Some(toast) = &mut self.toast {
            toast.until += Duration::from_secs(240);
        }
    }

    /// Sends files to the phone; the app on its screen pastes them when they are there.
    fn give(&mut self, files: Vec<PathBuf>, at: (i32, i32)) {
        if !self.controls() {
            return;
        }
        if self.giving {
            self.say("Дождитесь окончания отправки");
            return;
        }
        let files: Vec<PathBuf> = files.into_iter().filter(|file| file.is_file()).collect();
        if files.is_empty() {
            self.say("Папки отправить нельзя, только файлы");
            return;
        }
        let (screen, pos) = (self.screen_rect(), self.local(at));
        self.dropped = screen.contains(pos).then_some((((pos.0 - screen.x) / screen.w) as f64, ((pos.1 - screen.y) / screen.h) as f64));
        (self.giving, self.search, self.paste) = (true, None, None);
        to_front(self.main);
        self.send(Command::Give(files));
        self.say_long(SENDING);
    }

    /// Where the field for a message should be, when there is one.
    fn field(&self) -> Option<(f64, f64)> {
        // Dropped right onto it.
        let dropped = self.dropped.filter(|(_, y)| (0.86..=0.97).contains(y));
        dropped.or_else(|| (self.in_front(front::is_chat) && self.source.1 > self.source.0).then_some((0.42, 0.935)))
    }

    /// The next step on the way of the files into the app: Cmd+V, and a look whether the screen has changed. If not,
    /// no field has the cursor. Then the program taps the field, and if that does not help either, the user does.
    fn go_on_pasting(&mut self) {
        let Some(mut paste) = self.paste.take() else { return };
        if !self.controls() {
            self.toast = None;
            return;
        }
        let now = Instant::now();
        if now < paste.at {
            self.paste = Some(paste);
            return;
        }
        let screen = self.picture.as_ref().and_then(|picture| self.kit.screenshot(picture));
        match paste.step {
            Step::Ready => {
                self.input.stroke(0x19, input::CMD);
                (paste.step, paste.at, paste.before) = (Step::Sent, now + Duration::from_millis(1300), screen);
                paste.tries += 1;
            }
            Step::Sent => {
                let share = paste.before.as_ref().zip(screen.as_ref()).map_or(1.0, |(a, b)| differs(a, b));
                log!("paste", "try {}: {:.1} % of the screen changed", paste.tries, share * 100.0);
                if share >= CHANGED {
                    self.say("Вставлено на iPhone");
                    return;
                }
                match self.field() {
                    Some(place) if paste.tries == 1 => {
                        let tap = self.input.tap(place);
                        self.input.out.extend(tap);
                        (paste.step, paste.at) = (Step::Ready, now + Duration::from_millis(800));
                    }
                    _ if paste.tries < 3 => {
                        self.say_long(ASK_FIELD);
                        (paste.step, paste.at, paste.tries) = (Step::Asked, now + Duration::from_secs(40), 2);
                    }
                    _ => {
                        self.say("Приложение не взяло файл из буфера. Удерживайте поле и выберите «Вставить»");
                        return;
                    }
                }
            }
            Step::Asked => {
                (self.toast, self.dirty) = (None, true);
                return;
            }
        }
        self.paste = Some(paste);
    }

    /// What turns the phone up again, None when it is not turned down.
    fn undim(&self) -> Option<Job> {
        self.config.get("dimmed").as_i64().map(|level| Job::Undim((level >= 0).then_some(level)))
    }

    /// This part of the screen at the mouse, as large as there, but not larger than a photo of a gallery.
    fn ghost_of(&self, screen: &Pixels, from: Rect) -> Option<Ghost> {
        let k = (self.screen_rect().w / screen.width as f32).min(170.0 / from.w.max(from.h));
        let part = tile::part(screen, from);
        let bitmap = self.kit.bitmap(part.width, part.height, Some(&part.data), false).ok()?;
        Ghost::show(&self.kit, self.main, self.scale, &bitmap, (from.w * k, from.h * k), cursor()).ok()
    }

    /// Moves the files to where the mouse was let go. False when Explorer shows no real folder or nothing may be put there.
    fn put_into_folder(&mut self, files: &[PathBuf]) -> bool {
        // It was asked long before the files came.
        let folder = self.folder.take().and_then(|answer| answer.recv_timeout(Duration::from_secs(1)).ok());
        folder.is_some_and(|folder| put_away(files, &folder).is_some())
    }

    fn on_files(&mut self, files: Vec<PathBuf>) {
        // Nothing was selected, and no photo is open.
        if files.is_empty() && self.grab.is_some() && self.hold.as_ref().is_some_and(|hold| hold.what == What::File && hold.tries == 0) {
            self.open_its_menu();
            return;
        }
        self.hold = None;
        let Some(released) = self.grab.take() else {
            files.iter().for_each(|file| drop(std::fs::remove_file(file)));
            return;
        };
        (self.toast, self.ghost, self.dirty) = (None, None, true);
        let held = unsafe { GetAsyncKeyState(0x01) < 0 || GetAsyncKeyState(0x02) < 0 };
        match released {
            Some(Released::Here) if files.is_empty() => {}
            _ if files.is_empty() => {
                if self.press == Press::Grab {
                    self.press = Press::None;
                }
                self.say("Нечего забрать. Откройте фото или тяните файл прямо из папки");
            }
            None if held => self.carry = Some(files),
            Some(Released::Here) => files.iter().for_each(|file| drop(std::fs::remove_file(file))),
            Some(Released::Desktop(at)) if put_on_desktop(&files, at) => {
                self.say("Сохранено на рабочий стол");
            }
            Some(Released::Folder) if self.put_into_folder(&files) => self.say("Сохранено в папку"),
            _ => {
                if self.press == Press::Grab {
                    self.press = Press::None;
                }
                let (folder, text, act) = if files.iter().all(|file| is_film(file)) {
                    (records_folder(), "Сохранено в «Видео»", Act::Folder)
                } else {
                    (files_folder(), "Сохранено в «Изображения»", Act::Files)
                };
                put_away(&files, &folder);
                self.say_with(text, Some(act));
            }
        }
    }

    /// The phone is gone. It is tried again by itself, first quickly and then now and then.
    fn lose(&mut self) {
        let now = Instant::now();
        let since = self.retry.take().map(|retry| retry.since);
        self.end_session();
        if self.state != State::Pairing {
            let passed = since.map_or(0, |t| now.duration_since(t).as_secs());
            let pause = match passed {
                // Just now everything was fine, unless it breaks off again and again.
                _ if since.is_none() => if now.duration_since(self.live_at).as_secs() < 20 { 5000 } else { 800 },
                0..120 => 3000,
                120..600 => 10_000,
                _ => 30_000,
            };
            if passed < PATIENCE {
                self.retry = Some(Retry { since: since.unwrap_or(now), at: Some(now + Duration::from_millis(pause)) });
                if self.state == State::Connecting { self.keep_awake() } else { self.go(State::Connecting) }
            } else {
                self.go(State::Waiting);
            }
        }
        self.drop_picture();
    }

    fn fail(&mut self, text: &'static str) {
        // Before the phone is back, every attempt fails.
        if self.retry.is_some() && text != NO_PAIR && text != UNPAIRED {
            return self.lose();
        }
        self.retry = None;
        self.end_session();
        if self.state != State::Pairing {
            self.failure = text;
            self.go(State::Failed);
        }
        self.drop_picture();
    }

    fn show_pair(&mut self) {
        if self.session.as_ref().is_some_and(Session::live) {
            self.say("iPhone уже подключён");
            return;
        }
        // An attempt to connect cannot succeed yet.
        self.retry = None;
        self.end_session();
        self.start_pairing();
        self.go(State::Pairing);
    }

    fn start_pairing(&mut self) {
        self.pair_number += 1;
        let (number, post) = (self.pair_number, self.post.clone());
        let (halt, halted) = tokio::sync::oneshot::channel::<()>();
        std::thread::spawn(move || {
            let tell = post.clone();
            match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime.block_on(async {
                    tokio::select! {
                        _ = pair::create(move |stage| tell.send(News::Pair(number, stage))) => {}
                        _ = halted => {}
                    }
                }),
                Err(_) => post.send(News::Pair(number, Stage::Failed)),
            }
        });
        self.pairing = Some(Pairing { stage: Stage::Waiting, since: motion::now(), _halt: halt });
        self.paired_at = None;
        self.dirty = true;
    }

    // -------------------------------------------------------------------------------------------------- news

    fn read_news(&mut self) {
        while let Ok(news) = self.news.try_recv() {
            // An ending session turns the phone up again, too.
            if matches!(news, News::Session(_, Event::Tool(Job::Undim(_), Some(_)))) {
                self.config.set("dimmed", serde_json::Value::Null);
            }
            match news {
                News::Drag(drag) => {
                    (self.over, self.dirty) = (drag == Drag::Over, true);
                    if let Drag::Dropped(files, at) = drag {
                        self.give(files, at);
                    }
                }
                News::Picture(number) if number == self.number => self.on_picture(),
                News::Session(number, event) if number == self.number => self.on_event(event),
                News::Pair(number, stage) if number == self.pair_number => {
                    if stage == Stage::Done {
                        self.paired_at = Some(Instant::now() + Duration::from_millis(1200));
                    }
                    if let Some(pairing) = &mut self.pairing {
                        (pairing.stage, pairing.since) = (stage, motion::now());
                    }
                    self.dirty = true;
                }
                News::Shot(Some(image)) if board::set_image(self.main, &image) => {
                    self.say("Скопировано в буфер обмена");
                }
                News::Copied(number, image) if number == self.number => {
                    if image.is_some_and(|image| board::set_image(self.main, &image)) {
                        self.copied();
                    } else {
                        self.say("Не удалось прочитать изображение");
                    }
                }
                News::Board(number, version, Some(clip)) if number == self.number => self.on_board(version, clip),
                News::Words(number, words) if number == self.number => match words {
                    Ok(words) if board::set_text(self.main, &words) => self.say("Текст скопирован"),
                    Ok(_) => self.say("Не удалось прочитать изображение"),
                    Err(text) => self.say(text),
                },
                News::Code(number, found) if number == self.number => self.on_code(found),
                News::Entry(number, found) if number == self.number => self.on_entry(found),
                News::Update(asked, latest) => self.on_update(asked, latest),
                News::Loaded(percent) => self.on_loaded(percent),
                News::Installed(program) => self.on_installed(program),
                News::Record(number, told) => self.on_record(number == self.record_number, told),
                _ => {}
            }
        }
    }

    fn on_picture(&mut self) {
        // While words are being chosen the picture stands still.
        if self.pick.is_some() {
            return;
        }
        let Some(new) = self.player.as_ref().and_then(Player::take) else { return };
        if !matches!(self.state, State::Connecting | State::Video | State::Locked) {
            return;
        }
        self.show(new);
    }

    fn show(&mut self, new: Picture) {
        self.dirty |= self.busy || self.input.rotation != new.rotation;
        self.busy = false;
        self.input.rotation = new.rotation;
        let first = self.state != State::Video;
        let ratio = |s: (u32, u32)| s.0 as f32 / s.1.max(1) as f32;
        if first || (ratio(new.size) - ratio(self.source)).abs() > 0.01 {
            self.snapshot();
            if first {
                self.bar_until = Instant::now() + Duration::from_millis(2500);
            }
            (self.state, self.source) = (State::Video, new.size);
            self.back = None;
            self.keep_awake();
            self.start_morph();
        }
        self.source = new.size;
        // The whole picture is only needed when the card cannot make it smaller.
        self.image = None;
        self.shown_at = Instant::now();
        self.picture = Some(new);
        self.small = None;
        self.fresh = true;
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Progress(text) => {
                if self.state == State::Connecting {
                    self.phone_name = text.into();
                    self.dirty = true;
                }
            }
            Event::Device(name, model) => {
                if !name.is_empty() {
                    self.config.set("phone", name);
                }
                if !model.is_empty() && model != self.config.text("model") {
                    self.config.set("model", model);
                    self.start_morph();
                }
                self.dirty = true;
            }
            Event::Phone(file) => {
                if self.code_file.as_ref() != Some(&file) {
                    (self.code_file, self.guard.tried) = (Some(file), false);
                }
            }
            Event::Locked(locked) => self.on_locked(locked),
            Event::Entered(opened) => self.on_entered(opened),
            Event::Lit(lit) => self.guard.dark = lit == Some(false),
            Event::Pressed => self.on_pressed(),
            Event::Live => {
                self.ask_apps();
                (self.retry, self.live_at) = (None, Instant::now());
                self.keep_awake();
            }
            Event::Suspended(silent) => {
                self.busy = false;
                if silent {
                    self.input.up();
                    self.side_release();
                    if self.state == State::Video {
                        self.go(State::Locked);
                    }
                }
            }
            Event::Busy => {
                self.busy = self.state == State::Locked;
                self.dirty = true;
            }
            Event::Notice(text) => self.say(text),
            Event::Clip(clip) => {
                self.copying = None;
                self.on_clip(clip);
            }
            Event::Copying(true) => {
                self.copying = Some(unsafe { GetClipboardSequenceNumber() });
                self.say_until_files();
            }
            Event::Copying(false) => self.stop_copying(),
            Event::Files(files) => self.on_copied_files(files),
            Event::Preparing(false) if self.grab.is_some() && self.hold.as_ref().is_some_and(|hold| hold.what != What::File) => {
                if self.hold.as_ref().is_some_and(|hold| hold.tries == 0) {
                    self.copy_by_hand();
                }
            }
            Event::Preparing(_) => {
                if self.copying.is_some() || self.grab.is_some_and(|to| to != Some(Released::Here)) {
                    self.say_long(PREPARING);
                }
            }
            Event::ClipFailed(by_itself) => {
                (self.shared, self.synced) = (u32::MAX, false);
                if !by_itself {
                    self.say("Ошибка буфера. Проверьте подключение и разблокируйте iPhone");
                }
            }
            Event::Front(app) => self.front = app,
            Event::Tool(job, outcome) => self.on_tool(job, outcome),
            Event::Apps(list) => {
                match list {
                    Some(list) => (self.shelf.apps, self.shelf.failed) = (Some(list), false),
                    None => self.shelf.failed = true,
                }
                if let Some(search) = &mut self.search {
                    search.update(&self.shelf);
                }
                self.want_icons();
                self.dirty = true;
            }
            Event::Icon(id, data) => {
                let icon = board::decode(&data).ok().and_then(|pixels| self.bitmap(pixels));
                self.shelf.icons.insert(id, icon);
                self.dirty |= self.search.is_some();
            }
            Event::Share(percent) => self.say_share(percent),
            Event::Grabbed(files) => self.on_files(files),
            Event::Given(problem) => {
                self.giving = false;
                // The phone has the files on its clipboard instead of what was copied here.
                self.synced = false;
                match problem {
                    Some(problem) => self.say(problem),
                    None => {
                        self.paste = Some(Paste { step: Step::Ready, at: Instant::now(), tries: 0, before: None });
                        self.go_on_pasting();
                    }
                }
            }
            Event::Opened(opened) => {
                if !opened {
                    self.say("Не удалось открыть приложение. Разблокируйте iPhone");
                }
            }
            Event::Ended(Some(reason)) => self.fail(reason),
            Event::Ended(None) => self.lose(),
        }
    }

    fn bitmap(&self, mut pixels: Pixels) -> Option<ID2D1Bitmap1> {
        for p in pixels.data.chunks_exact_mut(4) {
            let a = p[3] as u32;
            p[..3].iter_mut().for_each(|v| *v = (*v as u32 * a / 255) as u8);
        }
        self.kit.bitmap(pixels.width, pixels.height, Some(&pixels.data), false).ok()
    }

    fn on_tool(&mut self, job: Job, outcome: Option<Outcome>) {
        self.dirty = true;
        let Some(outcome) = outcome else {
            let name = match job {
                Job::Dim | Job::Undim(_) => "Яркость iPhone",
                Job::RecordStart => "Запись MP4",
                Job::RecordStop(_) => "Сохранение MP4",
            };
            if matches!(job, Job::RecordStop(_)) {
                (self.saving, self.recording, self.clock) = (false, None, None);
            }
            self.say(&format!("{} · {}", tr("Не выполнено"), tr(name)));
            return;
        };
        match (job, outcome) {
            (_, Outcome::Dimmed(before)) => {
                self.config.set("dimmed", before.unwrap_or(-1));
                self.say("Экран iPhone затемнён");
            }
            (Job::Undim(_), _) => self.say("Яркость iPhone возвращена"),
            (_, Outcome::File(_)) => {
                self.saved();
            }
            (Job::RecordStart, _) => {
                (self.recording, self.paused) = (Some(Instant::now()), None);
                self.say("Запись экрана началась");
            }
            _ => {}
        }
    }

    // --------------------------------------------------------------------------------------------- recording

    /// Where the pictures and the sound go besides the window.
    fn tap(&self) {
        let tap = self.recorder.as_ref().map(Recorder::tap);
        if let Some(player) = &self.player {
            player.tap(tap.clone());
        }
        if let Some(sound) = &self.sound {
            sound.tap(tap);
        }
    }

    fn record(&mut self) {
        if self.saving {
            return;
        }
        if self.recording.is_some() {
            self.saving = true;
            if let Some(recorder) = self.recorder.take() {
                self.tap();
                self.finishing.push(recorder.stop());
            } else {
                self.job(Job::RecordStop(records_folder()));
                self.say("Сохраняю MP4");
            }
            return;
        }
        // The film may hold it for long.
        let picture = self.picture.as_ref().filter(|_| self.controls()).and_then(|picture| picture.settled(&self.kit.graphics));
        let Some(picture) = picture else { return };
        self.record_number += 1;
        let (number, post) = (self.record_number, self.post.clone());
        self.recorder = Recorder::start(self.kit.graphics.clone(), picture, records_folder(),
            move |told| post.send(News::Record(number, told)));
        if self.recorder.is_none() {
            self.job(Job::RecordStart);
            return;
        }
        self.tap();
        (self.recording, self.paused) = (Some(Instant::now()), None);
        self.say("Запись экрана началась");
    }

    /// The phone itself records without a pause.
    fn can_pause(&self) -> bool {
        self.recorder.is_some()
    }

    fn pause(&mut self) {
        let Some(since) = self.recording.filter(|_| self.can_pause() && !self.saving) else { return };
        let now = Instant::now();
        match self.paused.take() {
            // The time of the pause does not count.
            Some(from) => self.recording = Some(since + now.duration_since(from)),
            None => self.paused = Some(now),
        }
        if let Some(recorder) = &self.recorder {
            recorder.pause(self.paused.is_some());
        }
        self.dirty = true;
    }

    /// `current`: it is about the recording that is shown, not about an earlier one.
    fn on_record(&mut self, current: bool, told: Told) {
        if current {
            self.recorder = None;
            self.tap();
        }
        match told {
            Told::Saved if current => self.saved(),
            // The session is over, but the film is there.
            Told::Saved => self.say_with("Запись MP4 сохранена", Some(Act::Folder)),
            Told::Failed if current && !self.saving => {
                // Then the phone has to do it.
                (self.recording, self.clock) = (None, None);
                self.job(Job::RecordStart);
            }
            _ => {
                if current {
                    (self.saving, self.recording, self.clock) = (false, None, None);
                }
                self.say("Не удалось сохранить запись");
            }
        }
    }

    fn saved(&mut self) {
        (self.saving, self.recording, self.clock) = (false, None, None);
        self.say_with("Запись MP4 сохранена", Some(Act::Folder));
    }

    // --------------------------------------------------------------------------------------------- clipboard

    /// Something was copied on the phone.
    fn on_clip(&mut self, clip: Clip) {
        if self.session.is_none() {
            return;
        }
        match clip {
            Clip::Text(text) => {
                if board::set_text(self.main, &text) {
                    self.copied();
                } else {
                    log!("clipboard", "Windows does not take the text");
                }
            }
            Clip::Image(data) => {
                let (post, number) = (self.post.clone(), self.number);
                std::thread::spawn(move || {
                    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                    post.send(News::Copied(number, board::decode(&data).and_then(|pixels| pixels.prepare()).ok()));
                });
            }
        }
    }

    /// Nobody waits for the copied files any more.
    fn stop_copying(&mut self) {
        if self.copying.take().is_some() && !self.giving {
            (self.toast, self.dirty) = (None, true);
        }
    }

    /// The files that were copied on the phone can be pasted into every program.
    fn on_copied_files(&mut self, files: Vec<PathBuf>) {
        let Some(before) = self.copying else { return };
        self.stop_copying();
        if before != unsafe { GetClipboardSequenceNumber() } {
            // What was copied in Windows meanwhile is newer.
            files.iter().for_each(|file| drop(std::fs::remove_file(file)));
        } else if !files.is_empty() && board::set_files(self.main, &files) {
            // Only now nobody needs the one before.
            for old in std::fs::read_dir(crate::net::clipboard::folder()).into_iter().flatten().flatten() {
                if !files.contains(&old.path()) {
                    let _ = std::fs::remove_file(old.path());
                }
            }
            self.copied();
        } else {
            self.say("Не удалось взять файлы с iPhone");
        }
    }

    fn copied(&mut self) {
        (self.shared, self.synced) = (unsafe { GetClipboardSequenceNumber() }, true);
        self.say("Скопировано с iPhone");
    }

    fn fetch_clip(&mut self) {
        if self.controls() {
            self.send(Command::Take);
        }
    }

    /// Something may have been copied in Windows. It is read on another thread, because the program it comes from may
    /// be slow to hand it over.
    fn look_at_board(&mut self) {
        let version = unsafe { GetClipboardSequenceNumber() };
        if version == self.shared {
            self.board_at = None;
            return;
        }
        // A file for the phone must not be replaced before it is pasted, and what is being taken must not either.
        if !self.controls() || self.giving || self.grab.is_some() || self.paste.is_some() {
            return;
        }
        (self.board_at, self.shared, self.synced) = (None, version, false);
        let (post, number) = (self.post.clone(), self.number);
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let nobody = HWND::default();
            let clip = if board::private(nobody) { None } else { board::read(nobody) };
            post.send(News::Board(number, version, clip));
        });
    }

    fn on_board(&mut self, version: u32, clip: Clip) {
        // Meanwhile there may be something newer, or it was pasted already.
        if self.shared != version || self.synced || !self.controls() {
            return;
        }
        let large = match &clip {
            Clip::Text(text) => text.len() > MOST_TEXT,
            Clip::Image(data) => data.len() > MOST_IMAGE,
        };
        if large {
            log!("clipboard", "too large to go to the phone by itself");
            return;
        }
        self.send(Command::Put(clip, true));
        self.synced = true;
    }

    /// Ctrl+V, or the same without pasting.
    fn push_board(&mut self, paste: bool) {
        if !self.controls() {
            return;
        }
        let version = unsafe { GetClipboardSequenceNumber() };
        if paste && self.synced && self.shared == version {
            // The phone has it already.
            self.input.stroke(0x19, input::CMD);
            return;
        }
        match board::read(self.main) {
            Some(clip) => {
                self.send(if paste { Command::Paste(clip) } else { Command::Put(clip, false) });
                (self.shared, self.synced) = (version, true);
            }
            None => self.say("Буфер Windows пуст"),
        }
    }
    // -------------------------------------------------------------------------------------- the phone itself

    fn send(&mut self, command: Command) {
        self.flush();
        if let Some(session) = &self.session {
            session.send(command);
        }
    }

    fn job(&self, job: Job) {
        if let Some(session) = &self.session {
            session.job(job);
        }
    }

    /// Hands touches and keys over to the connection.
    fn flush(&mut self) {
        for (command, delay) in self.input.out.drain(..) {
            if let Some(session) = &self.session {
                session.send_after(command, delay);
            }
        }
    }

    fn side_release(&mut self) {
        if let Some(button) = self.side_down.take() {
            if !std::mem::take(&mut self.guard.kept) {
                self.send(Command::Button(button, Way::Up));
            }
            self.dirty = true;
        }
    }

    fn check_layout(&mut self) {
        if self.session.as_ref().is_some_and(Session::live) {
            let language = unsafe { GetKeyboardLayout(0) }.0 as usize as u16;
            self.input.language(language);
        }
    }

    fn ask_apps(&self) {
        if let Some(session) = &self.session {
            session.ask(Ask::List);
        }
    }

    /// Asks for the icons that are in sight and not here yet.
    fn want_icons(&mut self) {
        let screen = self.screen_rect();
        let (Some(search), Some(session)) = (&self.search, &self.session) else { return };
        // The last one asked for comes first.
        for app in search.visible(screen, &self.shelf).into_iter().rev() {
            if !self.shelf.icons.contains_key(&app.id) {
                session.ask(Ask::Icon(app.id.clone()));
            }
        }
    }

    // ------------------------------------------------------------------------------------------------- mouse

    fn left_down(&mut self, at: (i32, i32), double: bool) {
        let pos = self.local(at);
        if self.on_level(pos) {
            self.press_level(pos);
            return;
        }
        let action = self.button_at(pos);
        if self.question.is_some() {
            self.press = self.link_at(pos).or(action.filter(|a| *a == Act::Minimize)).map_or(Press::None, Press::Act);
            return;
        }
        let screen = self.screen_rect();
        if self.card.is_some() && action.is_none()
            && (screen.contains(pos) && self.edge_at(pos).is_none() || self.side_at(pos).is_some())
        {
            self.press = self.link_at(pos).map_or(Press::None, Press::Act);
            return;
        }
        if action.is_none() && self.search.is_some() && screen.contains(pos) {
            let inside = self.search.as_ref().is_some_and(|s| s.contains(screen, pos));
            match self.search.as_ref().and_then(|s| s.at(screen, pos)) {
                Some(act) => self.press = Press::Act(act),
                None if inside => {
                    if let Some(search) = &mut self.search {
                        search.press(&self.kit, screen, pos);
                    }
                }
                None => self.act(Act::Search),
            }
            return;
        }
        if let Some(pick) = self.pick.as_mut().filter(|_| action.is_none() && screen.contains(pos)) {
            let at = ((pos.0 - screen.x) / screen.w, (pos.1 - screen.y) / screen.h);
            (pick.from, pick.to, self.press) = (Some(at), at, Press::Pick);
            return;
        }
        if let Some(side) = self.side_at(pos) {
            self.side_release();
            self.side_down = Some(side);
            self.press = Press::Side(side);
            self.guard.kept = side == Button::Lock && !self.lock_button();
            if !self.guard.kept {
                self.send(Command::Button(side, Way::Down));
            }
            return;
        }
        if double && self.state == State::Video && action.is_none() && !self.touches(pos) {
            self.act(Act::Full);
            return;
        }
        let edge = if action.is_some() { None } else { self.edge_at(pos) };
        let link = if edge.is_some() { None } else { self.link_at(pos) };
        let toast = self.toast.as_ref().filter(|t| self.toast_rect(&self.kit, &t.text).contains(pos)).and_then(|t| t.act);
        if let Some(act) = action.or(link).or(toast.filter(|_| edge.is_none())) {
            self.press = Press::Act(act);
        } else if let Some(edge) = edge {
            let global = |p: (f32, f32)| (p.0 + self.window.left as f32 / self.scale, p.1 + self.window.top as f32 / self.scale);
            let (body, (dx, dy)) = (self.body_rect(), (edge.0 as f32, edge.1 as f32));
            let c = global(body.centre());
            let anchor = (c.0 - dx * body.w / 2.0, c.1 - dy * body.h / 2.0);
            let held = (anchor.0 + dx * body.w, anchor.1 + dy * body.h);
            let mouse = (at.0 as f32 / self.scale, at.1 as f32 / self.scale);
            self.settle();
            self.press = Press::Resize { edge, anchor, offset: (mouse.0 - held.0, mouse.1 - held.1), size: self.size() };
            self.sync();
        } else if self.guard.dark && self.lights(pos) {
            self.light_up();
            self.press = Press::None;
        } else if self.touches(pos) {
            self.point(pos);
            self.input.press();
            self.press = Press::Touch;
            (self.touched, self.before, self.wondered) = (Instant::now(), None, false);
            self.look_for_ticks(pos);
        } else {
            self.press = Press::Drag { from: at, was: self.centre, moving: false };
        }
    }

    fn mouse_move(&mut self, at: (i32, i32)) {
        let pos = self.local(at);
        match self.press {
            Press::Resize { edge, anchor, offset, size: (w, h) } => {
                let (dx, dy) = (edge.0 as f32, edge.1 as f32);
                let d = (at.0 as f32 / self.scale - offset.0 - anchor.0, at.1 as f32 / self.scale - offset.1 - anchor.1);
                let v = (dx * w, dy * h);
                let k = ((d.0 - 2.0 * BEZEL * dx) * v.0 + (d.1 - 2.0 * BEZEL * dy) * v.1) / (v.0 * v.0 + v.1 * v.1);
                let limit = self.limit(w, h);
                let long = (w.max(h) * k).clamp(MIN_LONG.min(limit), limit);
                let k = long / w.max(h);
                let centre = (anchor.0 + dx * (w * k / 2.0 + BEZEL), anchor.1 + dy * (h * k / 2.0 + BEZEL));
                self.resize(long, Some((centre.0 * self.scale, centre.1 * self.scale)));
                self.shape = Shape::Edge(edge);
            }
            Press::Drag { from, was, moving } => {
                let (dx, dy) = (at.0 - from.0, at.1 - from.1);
                if !self.full && (moving || dx.abs() + dy.abs() > 5) {
                    self.press = Press::Drag { from, was, moving: true };
                    self.centre = (was.0 + dx as f32, was.1 + dy as f32);
                    self.sync();
                    self.look_around();
                }
            }
            Press::Touch => {
                if let Some(from) = self.pinned {
                    let (dx, dy) = ((pos.0 - from.0).abs(), (pos.1 - from.1).abs());
                    if dx.max(dy) >= 6.0 {
                        self.pinned = None;
                        if dx >= dy {
                            self.lift();
                        }
                    }
                }
                if self.pinned.is_none() {
                    self.point(pos);
                }
                if let Some(ghost) = &self.ghost {
                    ghost.follow(at);
                }
                // A quick swipe may end beside the phone, so it has to stay there for a moment.
                let away = !self.full && !self.body_rect().grown(20.0).contains(pos);
                if away {
                    self.wonder();
                }
                self.outside = if away { self.outside.or(Some(Instant::now())) } else { None };
            }
            Press::Grab => {
                if let Some(ghost) = &self.ghost {
                    ghost.follow(at);
                }
            }
            Press::Pick => {
                let r = self.screen_rect();
                if let Some(pick) = &mut self.pick {
                    pick.to = (((pos.0 - r.x) / r.w).clamp(0.0, 1.0), ((pos.1 - r.y) / r.h).clamp(0.0, 1.0));
                }
                self.dirty = true;
            }
            Press::Level => self.move_level(pos),
            Press::Side(_) => {}
            Press::Act(_) | Press::None => self.hover_at(pos),
        }
        self.set_cursor();
    }

    fn hover_at(&mut self, pos: (f32, f32)) {
        if self.touches(pos) {
            self.point(pos);
        }
        let screen = self.screen_rect();
        if let Some(search) = &mut self.search
            && search.point(screen, pos)
        {
            self.dirty = true;
        }
        let level = self.on_level(pos);
        let free = self.question.is_none() && self.search.is_none() && self.card.is_none() && !level;
        let side = if free { self.side_at(pos) } else { None };
        let hover = if side.is_some() { None } else { self.button_at(pos) };
        if (side, hover) != (self.side_hover, self.hover) {
            (self.side_hover, self.hover) = (side, hover);
            self.tip = None;
            self.dirty = true;
        }
        let open = (self.search.is_none() || self.question.is_some()) && !level;
        let link = if open && side.is_none() && hover.is_none() { self.link_at(pos) } else { None };
        if link != self.link_hover {
            (self.link_hover, self.dirty) = (link, true);
        }
        self.shape = if side.is_some() || level && hover.is_none() {
            Shape::Hand
        } else if hover.is_some() {
            Shape::Arrow
        } else if let Some(edge) = self.edge_at(pos).filter(|_| self.question.is_none()) {
            Shape::Edge(edge)
        } else if link.is_some() {
            Shape::Hand
        } else if self.pick.is_some() && self.question.is_none() && screen.contains(pos) {
            Shape::Cross
        } else {
            Shape::Arrow
        };
    }

    fn left_up(&mut self, at: (i32, i32)) {
        let pos = self.local(at);
        let press = std::mem::replace(&mut self.press, Press::None);
        match press {
            Press::Side(_) => self.side_release(),
            Press::Pick => {
                let area = self.pick.as_ref().and_then(Pick::area);
                let screen = self.screen_rect();
                match area.filter(|a| a.w * screen.w >= 8.0 && a.h * screen.h >= 8.0) {
                    Some(area) => self.read_words(area),
                    None => self.pick = self.pick.take().map(|_| Pick::default()),
                }
            }
            Press::Resize { .. } => {
                self.sync();
                self.look_around();
                self.config.set("scale", (self.long as f64 * 10.0).round() / 10.0);
            }
            Press::Level => self.config.set("volume", self.volume),
            Press::Touch => {
                self.point(pos);
                let tapped = self.input.start().is_some_and(|(_, still)| still);
                self.input.release();
                self.outside = None;
                self.drop_lifted();
                if let Some(paste) = self.paste.as_mut().filter(|paste| tapped && paste.step == Step::Asked) {
                    // The cursor is in the field in a moment.
                    (paste.step, paste.at) = (Step::Ready, Instant::now() + Duration::from_millis(700));
                }
            }
            Press::Grab => {
                self.ghost = None;
                if self.grab.is_some() {
                    let here = self.body_rect().contains(pos);
                    self.folder = if here { None } else { folder_under(at) };
                    self.grab = Some(Some(match () {
                        _ if here => Released::Here,
                        _ if on_desktop(at) => Released::Desktop(at),
                        _ if self.folder.is_some() => Released::Folder,
                        _ => Released::Elsewhere,
                    }));
                    if here {
                        self.toast = None;
                    } else {
                        self.say_until_files();
                    }
                }
            }
            Press::Act(act) => {
                let toast = self.toast.as_ref()
                    .is_some_and(|t| t.act == Some(act) && self.toast_rect(&self.kit, &t.text).contains(pos));
                let found = self.search.as_ref().and_then(|s| s.at(self.screen_rect(), pos));
                if [self.button_at(pos), self.link_at(pos), found].contains(&Some(act)) || toast {
                    self.act(act);
                }
            }
            _ => {}
        }
        self.dirty = true;
        self.hover_at(self.local(at));
    }

    fn right_down(&mut self, at: (i32, i32)) {
        self.input.release();
        self.side_release();
        self.press = Press::None;
        self.end_pick();
        if self.question.is_none() {
            self.search = None;
            self.open_menu(at, false);
        }
    }

    fn wheel(&mut self, at: (i32, i32), turn: i32) {
        let pos = self.local(at);
        let screen = self.screen_rect();
        if self.on_level(pos) || self.button_at(pos) == Some(Act::Mute) {
            // Five percent for a notch. Touchpads send small pieces.
            self.turn += turn;
            let steps = self.turn / 24;
            self.turn -= steps * 24;
            if steps != 0 {
                let muted = self.config.flag("muted") && steps < 0;
                self.set_volume(self.volume as i32 + steps);
                self.config.set("volume", self.volume);
                self.mute(muted);
            }
        } else if let Some(search) = &mut self.search {
            search.wheel(screen, turn as f32 / 120.0);
            self.want_icons();
            self.dirty = true;
        } else if held().ctrl && self.touches(pos) {
            let place = (((pos.0 - screen.x) / screen.w) as f64, ((pos.1 - screen.y) / screen.h) as f64);
            self.input.pinch(place, screen.h >= screen.w, turn as f64 / 120.0);
        } else if held().ctrl && !self.full {
            self.zoom(Some(1.05f32.powf(turn as f32 / 120.0)));
        } else if self.touches(pos) && Instant::now() >= self.swipe_until {
            // One notch is one swipe; notches that come during a swipe are dropped. Touchpads send small pieces.
            self.turn = if self.turn * turn < 0 { turn } else { self.turn + turn };
            if self.turn.abs() >= 120 {
                let place = (((pos.0 - screen.x) / screen.w) as f64, ((pos.1 - screen.y) / screen.h) as f64);
                self.input.swipe(place, self.turn < 0);
                self.turn = 0;
                self.swipe_until = Instant::now() + Duration::from_millis(350);
            }
        }
    }

    fn set_cursor(&self) {
        let name = match self.shape {
            Shape::Arrow => IDC_ARROW,
            Shape::Hand => IDC_HAND,
            Shape::Cross => IDC_CROSS,
            Shape::Edge((_, 0)) => IDC_SIZEWE,
            Shape::Edge((0, _)) => IDC_SIZENS,
            Shape::Edge((x, y)) if x == y => IDC_SIZENWSE,
            Shape::Edge(_) => IDC_SIZENESW,
            Shape::Hidden => {
                unsafe { SetCursor(None) };
                return;
            }
        };
        unsafe { SetCursor(LoadCursorW(None, name).ok()) };
    }

    // ---------------------------------------------------------------------------------------------- keyboard

    /// A key of the main window. False: Windows may have it.
    fn key_down(&mut self, key: u16, scan: u16, repeat: bool) -> bool {
        let held = held();
        if self.question.is_some() {
            if key == 0x1B {
                self.act(Act::No);
            }
            return true;
        }
        if let Some(card) = &mut self.card {
            let act = match key {
                0x1B => Some(Act::CloseCard),
                0x0D if !repeat => card.main(),
                0x43 if held.ctrl && card.text().is_some() => Some(Act::CopyFound),
                0x08 => {
                    card.erase();
                    None
                }
                _ => None,
            };
            (self.caret, self.dirty) = ((Instant::now(), true), true);
            if let Some(act) = act {
                self.act(act);
            }
            return true;
        }
        if self.search.is_some() {
            let own = shortcuts::combo(key, held).and_then(|k| shortcuts::action(&self.config, &k)) == Some("apps");
            let screen = self.screen_rect();
            let act = match &mut self.search {
                Some(_) if own => (!repeat).then_some(Act::Search),
                Some(search) => search.key(&self.shelf, screen, key, held, self.main),
                None => None,
            };
            if let Some(act) = act {
                self.act(act);
            }
            self.want_icons();
            self.dirty = true;
            return true;
        }
        if self.pick.is_some() {
            let own = shortcuts::combo(key, held).and_then(|k| shortcuts::action(&self.config, &k)) == Some("words");
            match key {
                0x1B => self.end_pick(),
                _ if (own || key == 0x0D) && !repeat => self.read_words(rect(0.0, 0.0, 1.0, 1.0)),
                _ => {}
            }
            return true;
        }
        if key == 0x1B && self.state == State::Pairing {
            self.act(Act::PairClose);
        } else if self.shortcut(key, held, repeat) {
        } else if key == 0x1B && self.full {
            self.act(Act::Full);
        } else if key == 0x4D && !(held.ctrl || held.alt || self.controls()) {
            self.act(Act::Mute);
        } else {
            return self.controls() && self.type_key(key, scan, held, true, repeat);
        }
        true
    }

    /// Passes a key on to the phone. Ctrl becomes Cmd, so Ctrl+C and Ctrl+V work as usual.
    fn type_key(&mut self, key: u16, scan: u16, held: Held, down: bool, repeat: bool) -> bool {
        let Some(usage) = shortcuts::usage(scan) else { return false };
        // The phone repeats held keys by itself.
        if repeat || usage == shortcuts::SPACE && held.win {
            return true;
        }
        let mut modifiers = 0;
        if held.ctrl {
            modifiers |= input::CMD;
        }
        if held.alt {
            modifiers |= input::ALT;
        }
        if if held.ctrl || held.alt { held.shift } else { capital(key, scan).unwrap_or(held.shift) } {
            modifiers |= input::SHIFT;
        }
        if down {
            // The phone would change its language, which comes from Windows.
            if held.ctrl && usage == shortcuts::SPACE {
                return true;
            }
            self.check_layout();
        }
        self.input.key(usage, down, modifiers);
        true
    }

    /// Does what a combination stands for. False lets the key go on to the phone.
    fn shortcut(&mut self, key: u16, held: Held, repeat: bool) -> bool {
        let Some(keys) = shortcuts::combo(key, held) else { return false };
        let Some(name) = shortcuts::action(&self.config, &keys) else { return false };
        let (controls, session) = (self.controls(), self.session.is_some());
        let act = match name {
            "copy" | "paste" | "push" | "dim" | "switcher" | "control" | "notices" | "back" | "keyboard"
            | "words" | "scan" | "turn" if !controls => return false,
            "record" if !controls && self.recording.is_none() => return false,
            "passcode" if crate::paths::pair_files().is_empty() => return false,
            "home" if keys == "Esc" && !controls => return false,
            "home" | "lock" | "siri" | "volume-up" | "volume-down" | "mute" | "shot" | "unlock" if !session => return false,
            // Typed on the phone as Cmd+C.
            "copy" if keys == "Ctrl+C" => return false,
            "zoom-in" => Act::ZoomIn,
            "zoom-out" => Act::ZoomOut,
            "zoom" => Act::ZoomUsual,
            _ if repeat => return true,
            "shot" => Act::Shot,
            "record" => Act::Record,
            "words" => Act::Words,
            "scan" => Act::Scan,
            "passcode" => Act::Passcode,
            "turn" => Act::Turn,
            "switcher" => Act::Switcher,
            "control" => Act::ControlCentre,
            "notices" => Act::Notices,
            "back" => Act::Back,
            "unlock" => Act::Unlock,
            "keyboard" => Act::Keyboard,
            "sound" => Act::Mute,
            "dim" => Act::Dim,
            "full" => Act::Full,
            "quit" => Act::Close,
            "apps" => Act::Search,
            "copy" => {
                self.input.stroke(0x06, input::CMD);
                return true;
            }
            "paste" | "push" => {
                self.push_board(name == "paste");
                return true;
            }
            "lock" => Act::Press(Button::Lock),
            "siri" => Act::Press(Button::Siri),
            "volume-up" => Act::Press(Button::VolumeUp),
            "volume-down" => Act::Press(Button::VolumeDown),
            // The switch of the phone, when it has one.
            "mute" => {
                let ring = self.phone().keys.iter().any(|key| key.button == Button::Ring);
                Act::Press(if ring { Button::Ring } else { Button::Mute })
            }
            _ => Act::Press(Button::Home),
        };
        self.act(act);
        true
    }

    // ----------------------------------------------------------------------------------------------- actions

    pub fn act(&mut self, act: Act) {
        self.dirty = true;
        match act {
            Act::Close => self.quit = self.record_guard(act),
            Act::ToTray => self.to_tray(),
            Act::FromTray => self.from_tray(),
            Act::UseTray => {
                let on = !self.config.flag("tray");
                self.config.set("tray", on);
                if on {
                    self.say("Крестик теперь убирает программу в трей");
                }
            }
            Act::Minimize => {
                let _ = unsafe { ShowWindow(self.main, SW_MINIMIZE) };
            }
            Act::Full => {
                self.full = !self.full;
                self.shape = Shape::Arrow;
                self.bar_until = Instant::now() + Duration::from_millis(1500);
                self.sync();
            }
            Act::Pin => {
                self.config.set("on_top", !self.config.flag("on_top"));
                self.apply_on_top();
            }
            Act::More => {
                if let Some((r, ..)) = self.buttons().into_iter().find(|(_, act, _)| *act == Act::More) {
                    let at = (self.window.left + self.px(r.right() + 6.0), self.window.top + self.px(r.bottom() + 4.0));
                    self.open_menu(at, true);
                }
            }
            Act::ZoomIn => self.zoom(Some(1.1)),
            Act::ZoomOut => self.zoom(Some(1.0 / 1.1)),
            Act::ZoomUsual => self.zoom(None),
            Act::Frame => self.config.set("frame", !self.config.flag("frame")),
            Act::Sides => {
                self.side_release();
                self.config.set("sides", !self.config.flag("sides"));
            }
            Act::Language(value) => {
                self.config.set("language", value);
                lang::choose(value);
            }
            Act::Connect => self.start(),
            Act::Reconnect => {
                self.end_session();
                if self.retry.is_some() {
                    // It goes on by itself after this attempt, too.
                    self.retry = Some(Retry { since: Instant::now(), at: None });
                    self.begin();
                } else {
                    self.start();
                }
            }
            Act::Disconnect => {
                if self.record_guard(act) {
                    self.retry = None;
                    self.end_session();
                    self.go(State::Waiting);
                    self.drop_picture();
                }
            }
            Act::Pair => self.show_pair(),
            Act::PairAgain => self.start_pairing(),
            Act::PairClose => {
                self.pair_number += 1;
                self.go(State::Waiting);
                self.pairing = None;
            }
            Act::ResetPair => self.reset_pair(),
            Act::Press(button) => {
                if button != Button::Lock || self.lock_button() {
                    self.send(Command::Button(button, Way::Click));
                }
            }
            Act::Dim => self.job(self.undim().unwrap_or(Job::Dim)),
            Act::Switcher => self.input.switcher(),
            Act::ControlCentre if self.phone().home => self.input.pull_up(),
            Act::ControlCentre => self.input.pull_down(true),
            Act::Notices => self.input.pull_down(false),
            Act::Back => self.input.back(),
            Act::Unlock if self.guard.locked == Some(true) && self.coded() => self.enter_code(),
            Act::Unlock if self.phone().home => self.input.unlock_by_button(self.state == State::Locked),
            Act::Unlock => self.input.unlock(self.state == State::Locked),
            Act::Keyboard => self.send(Command::Button(Button::Keyboard, Way::Click)),
            Act::Words => self.start_pick(),
            Act::Scan => self.scan(),
            Act::OpenFound => {
                // Only an address that begins with http, see `qr`: Windows gives it to the browser.
                if let Some(Card::Found(Found::Page { address, .. })) = self.card.take() {
                    let address = HSTRING::from(address);
                    unsafe { ShellExecuteW(None, w!("open"), &address, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
                }
            }
            Act::CopyFound => {
                let done = self.card.take().and_then(|card| Some(board::set_text(self.main, card.text()?))) == Some(true);
                self.say(if done { "Скопировано в буфер обмена" } else { "Не удалось скопировать" });
            }
            Act::CloseCard => self.card = None,
            Act::Passcode => self.show_passcode(),
            Act::SaveCode => self.save_code(),
            Act::ForgetCode => self.forget_code(),
            Act::OnlyPressed => {
                let wanted = !self.config.flag("only_pressed");
                self.config.set("only_pressed", wanted);
                if let Some(Card::Passcode { wait, .. }) = &mut self.card {
                    *wait = wanted;
                }
                self.guard.at = None;
                self.plan_unlock();
                self.await_button();
            }
            Act::LockWith => self.config.set("lock_with", !self.config.flag("lock_with")),
            Act::Turn => {
                if let Some(player) = &self.player {
                    player.turn();
                }
                if let Some(mut picture) = self.picture.clone().filter(|_| self.controls()) {
                    picture.turn(90);
                    self.show(picture);
                }
            }
            Act::Search => self.toggle_search(),
            Act::Launch(place) => {
                let id = self.shelf.apps.as_ref().and_then(|apps| apps.get(place)).map(|app| app.id.clone());
                if let (Some(id), Some(session)) = (id, &self.session) {
                    session.ask(Ask::Open(id));
                }
                self.search = None;
            }
            Act::Mute => {
                let muted = !self.silent();
                if !muted && self.volume == 0 {
                    // The slider was drawn all the way down.
                    self.volume = 50;
                    self.config.set("volume", self.volume);
                }
                self.mute(muted);
            }
            Act::Shot => self.screenshot(),
            Act::Record => self.record(),
            Act::Pause => self.pause(),
            Act::Folder | Act::Files => {
                let folder = if act == Act::Files { files_folder() } else { records_folder() };
                let _ = std::fs::create_dir_all(&folder);
                let _ = std::process::Command::new("explorer.exe").arg(folder).spawn();
            }
            Act::LookForUpdate => self.look_for_update(true),
            Act::Update => self.install_update(),
            Act::UpdatePage => {
                self.toast = None;
                unsafe { ShellExecuteW(None, w!("open"), update::PAGE, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
            }
            Act::Remove => self.remove(),
            Act::Yes => {
                if let Some(question) = self.question.take() {
                    if question.title == LOSE_RECORD {
                        self.drop_record = true;
                    } else {
                        self.confirmed = Some(question.then);
                    }
                    self.act(question.then);
                    // A second question may still need the first answer.
                    if self.question.is_none() {
                        (self.drop_record, self.confirmed) = (false, None);
                    }
                }
            }
            Act::No => (self.question, self.drop_record, self.confirmed) = (None, false, None),
        }
    }

    fn apply_on_top(&self) {
        let after = if self.config.flag("on_top") { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = unsafe { SetWindowPos(self.main, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }

    fn resize(&mut self, long: f32, centre: Option<(f32, f32)>) {
        if self.morph.is_some() {
            return;
        }
        let limit = self.limit(self.to.0, self.to.1);
        self.long = long.min(limit).max(MIN_LONG.min(limit));
        self.centre = centre.unwrap_or(self.centre);
        self.settle();
        self.sync();
    }

    fn zoom(&mut self, factor: Option<f32>) {
        if self.full {
            return;
        }
        let (w, h) = self.size();
        self.resize(factor.map_or(self.usual_long(), |f| w.max(h) * f), None);
        self.config.set("scale", (self.long as f64 * 10.0).round() / 10.0);
    }

    fn ask(&mut self, title: &'static str, text: &'static str, yes: &'static str, then: Act) {
        (self.search, self.card) = (None, None);
        self.end_pick();
        self.from_tray();
        self.question = Some(Question { title, text, yes, then });
        unsafe {
            if IsIconic(self.main).as_bool() {
                let _ = ShowWindow(self.main, SW_RESTORE);
            }
            to_front(self.main);
        }
    }

    /// False when a recording would be lost; then the user is asked first.
    fn record_guard(&mut self, then: Act) -> bool {
        // What this computer records is saved in any case.
        if self.recorder.is_some() || self.saving && !self.finishing.is_empty() {
            return true;
        }
        if self.saving {
            self.from_tray();
            self.say("Дождитесь сохранения MP4");
            return false;
        }
        if self.recording.is_some() && !self.drop_record {
            self.ask(LOSE_RECORD, "Завершить сеанс без сохранения записи?", "Завершить", then);
            return false;
        }
        true
    }

    fn reset_pair(&mut self) {
        if !self.record_guard(Act::ResetPair) {
            return;
        }
        if self.confirmed != Some(Act::ResetPair) {
            self.ask("Сбросить пару?", "Ключи и имя iPhone удалятся с компьютера, понадобится новая пара. Запись на iPhone удалите сами: Настройки → Разработчик → Paired Computers.",
                "Сбросить", Act::ResetPair);
            return;
        }
        self.retry = None;
        self.end_session();
        (self.pairing, self.pair_number) = (None, self.pair_number + 1);
        let done = crate::paths::forget_pair();
        (self.code_file, self.guard) = (None, Guard { away: self.guard.away, ..Guard::default() });
        self.config.set("unlock", false);
        self.config.set("unlock_failed", 0);
        self.config.set("phone", "");
        self.config.set("model", "");
        self.go(State::Waiting);
        self.drop_picture();
        self.say(if done { "Пара сброшена" } else { "Не удалось удалить файл пары" });
    }

    fn remove(&mut self) {
        if !self.record_guard(Act::Remove) {
            return;
        }
        if self.confirmed != Some(Act::Remove) {
            self.ask("Удалить программу?", "Программа, пара, настройки и ярлыки удалятся навсегда. Записи в папке «Видео» останутся. Пару на iPhone удалите сами: Настройки → Разработчик → Paired Computers.",
                "Удалить", Act::Remove);
            return;
        }
        (self.remove, self.quit) = (true, true);
    }

    fn screenshot(&mut self) {
        let Some(picture) = self.picture.as_ref().filter(|_| self.state == State::Video) else { return };
        let Some(pixels) = self.kit.screenshot(picture) else { return };
        let post = self.post.clone();
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            post.send(News::Shot(pixels.prepare().ok()));
        });
    }

    /// The picture stands still, and the mouse chooses the words to copy.
    fn start_pick(&mut self) {
        if self.question.is_some() || !self.controls() {
            return;
        }
        self.input.up();
        (self.search, self.pick) = (None, Some(Pick::default()));
        self.say_long("Обведите текст мышью. Enter — весь экран");
        to_front(self.main);
    }

    fn end_pick(&mut self) {
        if self.pick.take().is_some() {
            if self.press == Press::Pick {
                self.press = Press::None;
            }
            (self.toast, self.dirty) = (None, true);
            // What has come meanwhile.
            self.on_picture();
        }
    }

    /// Copies the words in this part of the screen, in shares of it.
    fn read_words(&mut self, area: Rect) {
        let screen = self.picture.as_ref().and_then(|picture| self.kit.screenshot(picture));
        self.end_pick();
        let Some(screen) = screen else { return };
        self.say_long("Читаю текст…");
        let (post, number) = (self.post.clone(), self.number);
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let words = match reader::text(&reader::part(&screen, area)) {
                Ok(Some(text)) if !text.trim().is_empty() => Ok(text),
                Ok(Some(_)) => Err("Текст не найден"),
                Ok(None) => Err("В Windows не установлено распознавание текста"),
                Err(error) => {
                    log!("words", "cannot read the screen: {:08x}", error.code().0);
                    Err("Не удалось прочитать изображение")
                }
            };
            post.send(News::Words(number, words));
        });
    }

    /// Looks for a QR code in the picture that can be seen now.
    fn scan(&mut self) {
        let picture = self.picture.as_ref().filter(|_| self.state == State::Video);
        let Some(screen) = picture.and_then(|picture| self.kit.screenshot(picture)) else { return };
        self.say_long(SCANNING);
        let (post, number) = (self.post.clone(), self.number);
        std::thread::spawn(move || post.send(News::Code(number, qr::read(&screen))));
    }

    fn on_code(&mut self, found: Option<Found>) {
        if self.saying(SCANNING) {
            (self.toast, self.dirty) = (None, true);
        }
        match found {
            Some(_) if self.question.is_some() => {}
            Some(found) => {
                self.input.up();
                (self.search, self.card, self.dirty) = (None, Some(Card::Found(found)), true);
            }
            None => self.say("QR-код не найден"),
        }
    }

    // ------------------------------------------------------------------------------------ the lock of the phone

    /// Where the code of the phone is kept, or would be. Without a connection the only pair tells it.
    fn code_file(&self) -> Option<PathBuf> {
        self.code_file.clone().or_else(|| match crate::paths::pair_files().as_slice() {
            [pair] => Some(pair.with_extension("code")),
            _ => None,
        })
    }

    /// Whether the program may type the code.
    fn coded(&self) -> bool {
        self.config.flag("unlock") && self.code_file().is_some_and(|file| file.exists())
    }

    fn show_passcode(&mut self) {
        let Some(file) = self.code_file() else { return self.say("Сначала подключите iPhone") };
        self.input.up();
        self.end_pick();
        self.search = None;
        self.card = Some(Card::Passcode {
            typed: Code::default(), saved: file.exists(), on: self.coded(), wait: self.config.flag("only_pressed"),
        });
        self.caret = (Instant::now(), true);
        to_front(self.main);
    }

    /// Saves what was typed. With nothing typed it turns the saved code on or off.
    fn save_code(&mut self) {
        let Some(Card::Passcode { typed, saved, on, .. }) = self.card.clone() else { return };
        if typed.count() == 0 && !saved {
            return self.say("Введите код-пароль iPhone");
        }
        if typed.count() > 0 {
            if !typed.complete() {
                return self.say("В коде не меньше 4 знаков");
            }
            if !self.code_file().is_some_and(|file| code::save(&file, &typed)) {
                return self.say("Не удалось сохранить код");
            }
        }
        let on = typed.count() > 0 || !on;
        self.card = None;
        self.config.set("unlock", on);
        self.config.set("unlock_failed", 0);
        self.guard.tried = false;
        self.say(match () {
            _ if !on => "Автоввод выключен",
            // Only while it is connected it could have told.
            _ if self.controls() && self.guard.locked.is_none() => "iPhone не сообщает о блокировке, автоввод не сработает",
            _ => "Автоввод включён",
        });
        self.guard.at = None;
        self.plan_unlock();
        self.await_button();
    }

    fn forget_code(&mut self) {
        self.card = None;
        self.config.set("unlock", false);
        self.guard.at = None;
        self.await_button();
        let done = self.code_file().is_none_or(|file| code::forget(&file));
        self.say(if done { "Код удалён" } else { "Не удалось удалить код" });
    }

    fn on_locked(&mut self, locked: Option<bool>) {
        let guard = &mut self.guard;
        (guard.locked, guard.at, guard.lit, self.dirty) = (locked, None, false, true);
        match locked {
            Some(true) => {
                guard.pressed = None;
                if std::mem::take(&mut guard.wanted) {
                    guard.at = Some(Instant::now() + LOCKED_FOR);
                } else {
                    self.plan_unlock();
                }
            }
            Some(false) => {
                (guard.tried, guard.pressed, guard.wanted) = (false, None, false);
                guard.together &= guard.away;
            }
            None => {}
        }
        self.await_button();
    }

    /// The first press locks the phone, and with the setting nothing happens until the next one leads back in. Typing the code
    /// lights the screen by itself: if the press went to the phone as well, both would get in each other's way. False when
    /// the phone must not get it.
    fn lock_button(&mut self) -> bool {
        let recent = |t: Option<Instant>, limit: Duration| t.is_some_and(|t| t.elapsed() < limit);
        if !self.coded() {
            return true;
        }
        if recent(self.guard.typing, TYPING) {
            return false;
        }
        if self.guard.locked == Some(true) {
            (self.guard.tried, self.guard.at) = (false, Some(Instant::now()));
            return false;
        }
        if recent(self.guard.pressed, AGAIN) {
            // The phone has not told yet that it is locked.
            self.guard.wanted = true;
            return false;
        }
        self.guard.pressed = Some(Instant::now());
        true
    }

    /// A click there lights the dark phone.
    fn lights(&self, pos: (f32, f32)) -> bool {
        matches!(self.state, State::Video | State::Locked) && self.session.as_ref().is_some_and(Session::live)
            && self.search.is_none() && self.pick.is_none() && self.screen_rect().contains(pos) && !self.on_bar(pos)
    }

    /// iOS takes no touch while its screen is dark. With the code saved the click also leads back in, like the button.
    fn light_up(&mut self) {
        if self.guard.locked != Some(true) || !self.coded() {
            self.send(Command::Button(Button::Home, Way::Click));
        } else if self.guard.typing.is_none_or(|t| t.elapsed() > TYPING) {
            (self.guard.tried, self.guard.at) = (false, Some(Instant::now()));
        }
    }

    /// The side button of the phone itself or a tap has lit it while it was locked.
    fn on_pressed(&mut self) {
        if self.guard.locked == Some(true) && self.guard.at.is_none() && self.coded() {
            (self.guard.tried, self.guard.at) = (false, Some(Instant::now()));
            self.guard.lit = true;
        }
    }

    /// Whether the phone has to tell when its side button is pressed.
    fn await_button(&self) {
        let wanted = self.guard.locked == Some(true) && (self.waits() || self.guard.tried) && self.coded();
        if let Some(session) = &self.session {
            session.await_button(wanted);
        }
    }

    /// Whether the phone stays dark until somebody presses a button or taps it. What was locked together with Windows
    /// opens together with it.
    fn waits(&self) -> bool {
        self.config.flag("only_pressed") && !self.guard.together
    }

    /// Once for every lock.
    fn plan_unlock(&mut self) {
        if self.guard.locked == Some(true) && !self.guard.tried && !self.waits() && self.coded() {
            self.guard.at = Some(Instant::now() + LOCKED_FOR);
        }
    }

    /// While nobody could see it, the phone stays locked: it is unlocked as soon as the window or Windows is back.
    fn watch_lock(&mut self, now: Instant) {
        if self.guard.at.is_some_and(|t| now >= t) && !self.guard.away && !self.busy
            && !matches!(self.card, Some(Card::Passcode { .. }))
            && (self.guard.together || !self.away())
            && self.session.as_ref().is_some_and(Session::live)
        {
            self.enter_code();
        }
    }

    fn enter_code(&mut self) {
        (self.guard.at, self.guard.tried) = (None, true);
        if self.guard.typing.is_some_and(|t| t.elapsed() < TYPING) {
            return;
        }
        match self.code_file().and_then(|file| code::load(&file)) {
            Some(code) => {
                let (home, lit) = (self.phone().home, std::mem::take(&mut self.guard.lit));
                self.guard.typing = Some(Instant::now());
                self.send(Command::Unlock { code, home, lit });
            }
            None => {
                self.config.set("unlock", false);
                self.say("Код не читается. Введите его заново");
            }
        }
    }

    fn on_entered(&mut self, opened: Option<bool>) {
        self.guard.typing = None;
        match opened {
            Some(true) => {
                self.config.set("unlock_failed", 0);
                // Windows was locked just while the code was being typed.
                if self.guard.away && self.config.flag("lock_with") {
                    self.guard.together = true;
                    self.send(Command::Button(Button::Lock, Way::Click));
                }
            }
            Some(false) => {
                let wrong = self.config.number("unlock_failed") + 1.0;
                self.config.set("unlock_failed", wrong);
                if wrong >= WRONG {
                    self.config.set("unlock", false);
                    self.say("Код не подошёл, автоввод выключен");
                } else {
                    self.say("iPhone не разблокировался. Проверьте код");
                }
            }
            None => self.say("Не удалось ввести код"),
        }
        self.await_button();
    }

    /// The phone follows, when the user wants that. If it is locked already, the key would only wake it.
    fn on_windows_lock(&mut self, locked: bool) {
        self.guard.away = locked;
        let open = self.guard.locked.map_or(self.state == State::Video, |locked| !locked);
        if locked && open && self.config.flag("lock_with") && self.session.as_ref().is_some_and(Session::live) {
            log!("lock", "together with Windows");
            self.guard.together = true;
            self.send(Command::Button(Button::Lock, Way::Click));
        }
    }

    fn toggle_search(&mut self) {
        self.end_pick();
        self.card = None;
        if self.search.take().is_some() {
            return;
        }
        if !self.controls() {
            self.say("Сначала подключите iPhone");
            return;
        }
        self.input.up();
        self.search = Some(Search::new(&self.shelf));
        // A new app may have been installed meanwhile.
        self.ask_apps();
        self.want_icons();
        to_front(self.main);
    }

    // ------------------------------------------------------------------------------------------------ volume

    fn silent(&self) -> bool {
        self.config.flag("muted") || self.volume == 0
    }

    /// What can be heard, in percent.
    fn loudness(&self) -> u32 {
        if self.config.flag("muted") { 0 } else { self.volume }
    }

    fn mute(&mut self, muted: bool) {
        self.config.set("muted", muted);
        if let Some(sound) = &self.sound {
            sound.set_volume(self.loudness());
        }
        self.dirty = true;
    }

    /// Whoever moves the slider wants to hear it.
    fn set_volume(&mut self, volume: i32) {
        self.volume = volume.clamp(0, 100) as u32;
        self.mute(false);
    }

    fn press_level(&mut self, pos: (f32, f32)) {
        let Some(track) = self.level_rect().map(art::track) else { return };
        if pos.0 < track.x - 9.0 {
            // The symbol does the same as the button.
            self.act(Act::Mute);
        } else {
            self.press = Press::Level;
            self.move_level(pos);
        }
    }

    fn move_level(&mut self, pos: (f32, f32)) {
        if let Some(track) = self.level_rect().map(art::track) {
            self.set_volume(((pos.0 - track.x) / track.w * 100.0).round() as i32);
        }
    }

    /// Shows the slider while the mouse is on its button or on itself, and a moment longer.
    fn watch_level(&mut self, pos: (f32, f32), mine: bool, now: Instant) {
        let free = self.question.is_none() && self.card.is_none() && self.search.is_none() && self.pick.is_none()
            && self.menu.is_none() && !self.over && self.tray.is_none() && self.level_rect().is_some();
        let there = mine && matches!(self.press, Press::None | Press::Act(Act::Mute))
            && (self.hover == Some(Act::Mute) || self.on_level(pos));
        let level = if !free {
            None
        } else if there || self.press == Press::Level {
            Some(now)
        } else {
            self.level.filter(|seen| now.saturating_duration_since(*seen) < LINGER)
        };
        self.dirty |= level.is_some() != self.level.is_some();
        self.level = level;
    }

    // -------------------------------------------------------------------------------------------------- tray

    /// What the button of the window that closes it does.
    fn closing(&self) -> Act {
        if self.config.flag("tray") { Act::ToTray } else { Act::Close }
    }

    /// Nobody can see the window: it is minimized or in the tray.
    fn away(&self) -> bool {
        self.tray.is_some() || unsafe { IsIconic(self.main) }.as_bool()
    }

    /// The window is closed, and the phone stays connected as with a minimized one, but without its sound.
    fn to_tray(&mut self) {
        if self.tray.is_some() {
            return;
        }
        self.tray = Tray::show(self.main, TRAY);
        if self.tray.is_none() {
            // Without the icon nobody would find it again.
            return self.act(Act::Minimize);
        }
        self.input.up();
        self.side_release();
        self.close_menu(None);
        (self.tip, self.level, self.search) = (None, None, None);
        self.fade_out();
        self.rest();
        log!("window", "in the tray");
    }

    fn from_tray(&mut self) {
        if self.tray.take().is_some() {
            self.come_back();
        }
    }

    fn come_back(&mut self) {
        (self.hover, self.side_hover, self.link_hover, self.dirty) = (None, None, None, true);
        self.rest();
        // What is on the phone now follows with the next picture.
        self.frame();
        if let Some(surface) = &self.surface {
            surface.appear(self.middle());
        }
        unsafe {
            let _ = ShowWindow(self.main, if IsIconic(self.main).as_bool() { SW_RESTORE } else { SW_SHOW });
        }
        to_front(self.main);
        log!("window", "back from the tray");
    }

    /// In the tray the program does as little as it can.
    fn rest(&self) {
        let hidden = self.tray.is_some();
        if let Some(sound) = &self.sound {
            sound.sleep(hidden);
        }
        unsafe {
            SetTimer(Some(self.main), TICK, if hidden { 250 } else { 80 }, None);
            if hidden {
                let _ = KillTimer(Some(self.main), SPIN);
            } else {
                SetTimer(Some(self.main), SPIN, 40, None);
            }
        }
        self.keep_awake();
    }

    /// The menu of the icon.
    fn tray_menu(&mut self, at: (i32, i32)) {
        // Otherwise it would stay open when the user clicks somewhere else.
        to_front(self.main);
        let keys = shortcuts::first(&self.config, "quit");
        self.show_menu(at, false, vec![
            Item::new("Открыть", Act::FromTray), Item::new("Закрыть программу", Act::Close).keys(keys),
        ]);
    }

    // -------------------------------------------------------------------------------------- menu and tips

    fn open_menu(&mut self, at: (i32, i32), right: bool) {
        (self.tip, self.card) = (None, None);
        let key = |name: &str| shortcuts::first(&self.config, name);
        let on = |name: &str| self.config.flag(name);
        let mut m = Vec::new();
        let live = self.session.as_ref().is_some_and(Session::live);
        if self.session.is_some() {
            if self.controls() {
                m.push(Item::new("Поиск приложений", Act::Search).keys(key("apps")));
                m.push(Item::new("Домой", Act::Press(Button::Home)).keys(key("home")));
                m.push(Item::new("Рамка", Act::Frame).checked(on("frame")));
                m.push(Item::new("Боковые кнопки", Act::Sides).checked(on("sides")).enabled(on("frame")));
                m.push(Item::new("Затемнить экран iPhone", Act::Dim).checked(self.undim().is_some()).keys(key("dim")));
                m.push(Item::line());
                let text = if self.recording.is_some() { "Остановить и сохранить запись" } else { "Записать экран" };
                m.push(Item::new(text, Act::Record).enabled(!self.saving).keys(key("record")));
                m.push(Item::new("Скопировать текст", Act::Words).keys(key("words")));
                m.push(Item::new("Сканировать QR-код", Act::Scan).keys(key("scan")));
            }
            m.push(Item::line());
        } else if self.retry.is_none() {
            m.push(Item::new("Подключить iPhone по Wi-Fi", Act::Connect).enabled(!self.start_next));
        }
        if !live {
            m.push(Item::new("Создать пару с iPhone", Act::Pair));
        }
        let paired = !crate::paths::pair_files().is_empty();
        m.push(Item::new("Сбросить пару", Act::ResetPair).enabled(paired));
        m.push(Item::new("Автоввод код-пароля", Act::Passcode).keys(key("passcode")).checked(self.coded()).enabled(paired));
        m.push(Item::new("Блокировать вместе с Windows", Act::LockWith).checked(on("lock_with")));
        m.push(Item::new("Закрывать в трей", Act::UseTray).checked(on("tray")));
        // The one in use is marked, also when it was taken from Windows.
        m.push(Item::more("Язык", [("ru", "Русский"), ("en", "English")].map(|(value, name)| {
            Item::new(name, Act::Language(value)).checked(lang::current() == value)
        }).into()));
        m.push(Item::line());
        if self.state == State::Video {
            m.push(Item::note(format!("HEVC  ·  {} × {}", self.source.0, self.source.1)));
        }
        m.push(Item::new("Папка с записями", Act::Folder));
        if self.session.is_some() || self.retry.is_some() {
            m.push(Item::new("Отключить iPhone", Act::Disconnect));
        }
        m.push(Item::line());
        m.push(Item::new("Проверить обновления", Act::LookForUpdate));
        m.push(Item::new("Удалить программу", Act::Remove));
        m.push(Item::new("Закрыть программу", Act::Close).keys(key("quit")));
        self.show_menu(at, right, m);
    }

    fn show_menu(&mut self, at: (i32, i32), right: bool, m: Vec<Item>) {
        let area = monitor_of((at.0 as f32, at.1 as f32), true).unwrap_or_default().1;
        self.menu = Menu::open(&self.kit, self.main, self.scale, area, at, right, m).ok();
        self.menu_pressed = false;
        if let Some(menu) = &self.menu {
            unsafe { SetCapture(menu.capture()) };
            self.shape = Shape::Arrow;
            self.set_cursor();
        }
    }

    fn close_menu(&mut self, act: Option<Act>) {
        if let Some(menu) = self.menu.take() {
            let _ = unsafe { ReleaseCapture() };
            if motion::allowed() {
                menu.leave();
                self.show.menus.push((menu, Instant::now()));
            }
        }
        if let Some(act) = act {
            self.act(act);
        }
    }

    fn menu_mouse(&mut self, message: u32, at: (i32, i32)) {
        let Some(menu) = &mut self.menu else { return };
        match message {
            WM_MOUSEMOVE => menu.hover(&self.kit, at),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN => {
                self.menu_pressed = true;
                // Beside the menu.
                if menu.click(at) == (true, None) {
                    self.close_menu(None);
                }
            }
            WM_LBUTTONUP if self.menu_pressed => {
                if let (true, act) = menu.click(at) {
                    self.close_menu(act);
                }
            }
            _ => {}
        }
    }

    /// The explanation for what is under the mouse.
    fn tip_text(&self) -> Option<String> {
        let (text, key) = match (self.side_hover, self.hover) {
            (Some(Button::Ring), _) => ("Беззвучный режим iPhone", ""),
            (Some(Button::Action), _) => ("Кнопка действия", ""),
            (Some(Button::VolumeUp), _) => ("Громче", ""),
            (Some(Button::VolumeDown), _) => ("Тише", ""),
            (Some(_), _) => ("Блокировка · удерживайте для Siri", ""),
            // The slider is there instead.
            (_, Some(Act::Mute)) if self.level.is_some() => return None,
            (_, Some(Act::Mute)) => (if self.silent() { "Включить звук" } else { "Выключить звук" }, "sound"),
            (_, Some(Act::Shot)) => ("Снимок в буфер обмена", "shot"),
            (_, Some(Act::Search)) => ("Поиск приложений", "apps"),
            (_, Some(Act::Pin)) => ("Поверх всех окон", ""),
            (_, Some(Act::More)) => ("Настройки", ""),
            (_, Some(Act::Record)) => ("Остановить и сохранить запись", ""),
            (_, Some(Act::Pause)) => (if self.paused.is_some() { "Продолжить запись" } else { "Приостановить запись" }, ""),
            (_, Some(Act::Minimize)) => ("Свернуть", ""),
            (_, Some(Act::Full)) => (if self.full { "Выйти из полного экрана" } else { "Во весь экран" }, "full"),
            (_, Some(Act::Close)) => ("Закрыть", ""),
            (_, Some(Act::ToTray)) => ("Закрыть в трей", ""),
            _ => return None,
        };
        let keys = if key.is_empty() { String::new() } else { shortcuts::first(&self.config, key) };
        Some(if keys.is_empty() { tr(text).into() } else { format!("{} ({keys})", tr(text)) })
    }

    // ------------------------------------------------------------------------------------------------- clock

    fn tick(&mut self) {
        let now = Instant::now();
        if self.lost {
            self.recover();
        }
        self.show.menus.retain(|(_, since)| since.elapsed().as_secs_f32() < surface::LEAVE);
        self.ending.retain(|session| !session.finished());
        self.finishing.retain(|film| !film.is_finished());
        if self.start_next && self.ending.is_empty() {
            self.start_next = false;
            self.open_session();
        }
        if self.paired_at.is_some_and(|t| now >= t) {
            self.start();
        }
        if let Some(retry) = self.retry.as_mut().filter(|retry| retry.at.is_some_and(|t| now >= t)) {
            retry.at = None;
            self.begin();
        }
        if self.board_at.is_some_and(|t| now >= t) {
            self.look_at_board();
        }
        self.go_on_pasting();
        self.watch_lock(now);
        if matches!(self.card, Some(Card::Passcode { .. })) && self.active {
            let on = now.duration_since(self.caret.0).as_millis() / BLINK % 2 == 0;
            self.dirty |= std::mem::replace(&mut self.caret.1, on) != on;
        }
        // The phone lifts a photo after half a second.
        if self.press == Press::Touch && self.before.is_none() && self.input.start().is_some_and(|(_, still)| still)
            && now.duration_since(self.touched).as_millis() > 220
        {
            self.wonder();
            if self.has_files() {
                self.before = self.picture.as_ref().and_then(|picture| self.kit.screenshot(picture));
            }
        }
        if self.press == Press::Touch && self.has_files() && self.outside.is_some_and(|t| self.lifted.is_some() || now.duration_since(t).as_millis() > 280) {
            self.start_grab();
        }
        self.input.rest();
        if self.player.as_ref().is_some_and(Player::broken) {
            self.fail(NO_FRAMES);
        }
        if self.state == State::Connecting && self.retry.is_none()
            && now.duration_since(self.connecting_since) > Duration::from_secs(20)
        {
            self.connecting_since = now;
            self.say("Разблокируйте iPhone и проверьте Wi-Fi");
        }
        let clock = self.recording.map(|t| {
            let s = self.paused.unwrap_or(now).saturating_duration_since(t).as_secs();
            if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
        });
        if clock != self.clock {
            self.clock = clock;
            self.dirty = true;
        }
        if self.active && self.controls() && self.search.is_none() {
            self.check_layout();
        }
        if self.toast.as_ref().is_some_and(|t| now >= t.until) {
            self.toast = None;
            self.dirty = true;
        }
        self.look_for_cover();
        if self.update_at.is_some_and(|t| now >= t) {
            // The program may stay open for days.
            self.update_at = Some(now + Duration::from_secs(3 * 3600));
            let since = (update::clock() - self.config.number("asked")).abs();
            if self.config.flag("updates") && since > 20.0 * 3600.0 {
                self.look_for_update(false);
            }
        }
        self.tell_update();
        if self.next.is_some() && !self.restart && self.idle() {
            (self.restart, self.quit) = (true, true);
        }
        if self.tray.is_none() {
            self.watch_cursor(cursor(), now);
        }
        self.flush();
    }

    /// Shows and hides the island and the explanations.
    fn watch_cursor(&mut self, at: (i32, i32), now: Instant) {
        if at != self.cursor.0 {
            self.cursor = (at, now);
        }
        let still = now.duration_since(self.cursor.1);
        let under = unsafe { GetAncestor(WindowFromPoint(POINT { x: at.0, y: at.1 }), GA_ROOT) };
        let mine = under == self.main;
        let pos = self.local(at);
        self.watch_level(pos, mine, now);
        let on_bar = self.bar_rect().contains(pos);
        let mut show = if self.full && self.controls() {
            // Keeps the island off the upper edge of the phone.
            pos.1 < 3.0 || self.bar_goal > 0.0 && on_bar
        } else if self.full {
            mine && still.as_secs_f32() < 2.5 || on_bar
        } else {
            self.body_rect().united(&self.bar_rect()).contains(pos) && (mine || self.bar_goal > 0.0)
        };
        let busy = !matches!(self.press, Press::None | Press::Touch) || self.menu.is_some() || self.search.is_some()
            || self.card.is_some() || self.level.is_some();
        show |= now < self.bar_until || busy || self.question.is_some()
            || matches!(self.state, State::Waiting | State::Failed | State::Pairing);
        if self.full && self.press == Press::None && mine {
            let shape = if show || self.controls() { Shape::Arrow } else { Shape::Hidden };
            if shape != self.shape && (shape == Shape::Hidden || self.shape == Shape::Hidden) {
                self.shape = shape;
                self.set_cursor();
            }
        }
        let goal = show as u8 as f32;
        if goal != self.bar_goal {
            self.bar_from = self.bar();
            (self.bar_goal, self.bar_since) = (goal, motion::now());
            self.dirty = true;
        }
        if !mine && self.press == Press::None && (self.hover.is_some() || self.side_hover.is_some() || self.link_hover.is_some()) {
            (self.hover, self.side_hover, self.link_hover) = (None, None, None);
            self.dirty = true;
        }
        let text = if self.press == Press::None && self.menu.is_none() { self.tip_text() } else { None };
        if self.tip.as_ref().is_some_and(|(_, shown)| Some(shown) != text.as_ref()) {
            self.tip = None;
        }
        if let Some(text) = text
            && self.tip.is_none()
            && still.as_millis() > 450
            && self.tip_shown_at != Some(at)
        {
            self.tip_shown_at = Some(at);
            let area = monitor_of((at.0 as f32, at.1 as f32), true).unwrap_or_default().1;
            self.tip = Tip::show(&self.kit, self.main, self.scale, area, at, &text).ok().map(|tip| (tip, text));
        }
    }

    // ---------------------------------------------------------------------------------------------- messages

    fn message(&mut self, hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        const DONE: Option<LRESULT> = Some(LRESULT(0));
        let result = match message {
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_PAINT => {
                let _ = unsafe { ValidateRect(Some(hwnd), None) };
                DONE
            }
            WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT => {
                self.set_cursor();
                Some(LRESULT(1))
            }
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE if hwnd == self.main => {
                motion::allow(surface::lively());
                self.look_around();
                None
            }
            WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_CLOSE | WM_KEYUP | WM_SYSKEYUP
            | WM_SYSCHAR => self.user_message(hwnd, message, w, l),
            WM_CAPTURECHANGED => {
                if self.menu.as_ref().is_some_and(|m| m.owns(hwnd)) {
                    self.close_menu(None);
                } else if hwnd == self.main && self.press == Press::Grab {
                    self.ghost = None;
                } else if hwnd == self.main && self.press == Press::Level {
                    self.press = Press::None;
                    self.config.set("volume", self.volume);
                } else if hwnd == self.main && matches!(self.press, Press::Touch | Press::Side(_)) {
                    self.input.release();
                    self.side_release();
                    self.drop_lifted();
                    self.press = Press::None;
                }
                DONE
            }
            WM_DPICHANGED if hwnd == self.main => {
                self.look_around();
                self.settle();
                self.sync();
                DONE
            }
            _ if hwnd != self.main => None,
            NEWS => {
                self.read_news();
                DONE
            }
            WM_TIMER => {
                if w.0 == TICK { self.tick() } else { self.dirty |= self.spinning() }
                self.go_on_holding();
                if self.covered {
                    self.look_for_cover();
                }
                DONE
            }
            TRAY => {
                match l.0 as u32 {
                    WM_LBUTTONUP => self.from_tray(),
                    WM_RBUTTONUP => self.tray_menu(cursor()),
                    _ => {}
                }
                DONE
            }
            OPEN => {
                self.from_tray();
                DONE
            }
            // Explorer was started anew and knows nothing of the icon.
            _ if message == self.taskbar && self.tray.is_some() => {
                // First the old one, which has the same number.
                drop(self.tray.take());
                self.tray = Tray::show(self.main, TRAY);
                if self.tray.is_none() {
                    self.come_back();
                }
                DONE
            }
            // Alt+F4 and the taskbar do the same as the button. Whoever sends WM_CLOSE itself wants the program to end.
            WM_SYSCOMMAND if w.0 as u32 & 0xFFF0 == SC_CLOSE => {
                self.act(self.closing());
                DONE
            }
            WM_WTSSESSION_CHANGE => {
                if matches!(w.0 as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) {
                    self.on_windows_lock(w.0 as u32 == WTS_SESSION_LOCK);
                }
                DONE
            }
            WM_ACTIVATE => {
                self.active = w.0 & 0xFFFF != 0;
                self.dirty = true;
                if self.active {
                    // It has just come to the front.
                    self.dirty |= std::mem::take(&mut self.covered);
                    self.board_at.get_or_insert_with(Instant::now);
                } else {
                    self.input.up();
                    self.side_release();
                    self.close_menu(None);
                    if matches!(self.press, Press::Touch | Press::Side(_) | Press::Pick | Press::Level) {
                        self.drop_lifted();
                        self.press = Press::None;
                    }
                }
                None
            }
            WM_CLIPBOARDUPDATE => {
                // Some programs fill it in several steps.
                self.board_at = Some(Instant::now() + Duration::from_millis(150));
                DONE
            }
            WM_SIZE => {
                self.dirty = true;
                None
            }
            WM_ENDSESSION if w.0 != 0 => {
                // Windows shuts down: leave the phone in order.
                self.end_session();
                self.wait_for_the_end(4, 4);
                DONE
            }
            _ => None,
        };
        self.flush();
        result
    }

    /// The mouse and the keyboard.
    fn user_message(&mut self, hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        const DONE: Option<LRESULT> = Some(LRESULT(0));
        // Where the mouse was then; the window may have moved since.
        let place = unsafe { GetMessagePos() };
        let at = (place as i16 as i32, (place >> 16) as i16 as i32);
        let mouse = (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&message);
        if self.menu.is_some() {
            if mouse {
                self.menu_mouse(message, at);
                return DONE;
            }
            if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                if let Some(menu) = &mut self.menu
                    && let (true, act) = menu.key(&self.kit, w.0 as u16)
                {
                    self.close_menu(act);
                }
                return DONE;
            }
        }
        if message == WM_MOUSEWHEEL {
            let turn = (w.0 >> 16) as i16 as i32;
            let under = unsafe { GetAncestor(WindowFromPoint(POINT { x: at.0, y: at.1 }), GA_ROOT) };
            if under == self.main {
                self.wheel(at, turn);
            }
            return DONE;
        }
        if hwnd != self.main {
            return None;
        }
        match message {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                (self.tip, self.dirty) = (None, true);
                unsafe { SetCapture(self.main) };
                self.left_down(at, message == WM_LBUTTONDBLCLK);
                if self.press == Press::None && self.menu.is_none() {
                    let _ = unsafe { ReleaseCapture() };
                }
            }
            WM_LBUTTONUP => {
                let _ = unsafe { ReleaseCapture() };
                self.left_up(at);
            }
            WM_RBUTTONDOWN => {
                (self.tip, self.dirty) = (None, true);
                self.right_down(at);
            }
            WM_MBUTTONDOWN => {
                let pos = self.local(at);
                if self.touches(pos) {
                    self.point(pos);
                    self.fetch_clip();
                }
            }
            WM_MOUSEMOVE => self.mouse_move(at),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let (key, bits) = (w.0 as u16, l.0 as u32);
                // Alt+F4 and Alt+Space belong to Windows.
                if key_is_down(0x12) && matches!(key, 0x73 | 0x20) {
                    return None;
                }
                self.key_down(key, scan_of(bits), bits & 1 << 30 != 0);
            }
            WM_KEYUP | WM_SYSKEYUP => {
                if self.controls() {
                    self.type_key(w.0 as u16, scan_of(l.0 as u32), held(), false, false);
                }
            }
            WM_CHAR => {
                if let Some(card) = self.card.as_mut().filter(|_| self.question.is_none()) {
                    let known = char::from_u32(w.0 as u32).is_none_or(|letter| card.letter(letter));
                    (self.caret, self.dirty) = ((Instant::now(), true), true);
                    if !known {
                        self.say("Буквы в коде латинские: переключите раскладку");
                    }
                } else if let Some(search) = &mut self.search {
                    search.letter(&self.shelf, w.0 as u16);
                    self.want_icons();
                    self.dirty = true;
                }
            }
            WM_SYSCHAR if w.0 == 0x20 => return None,
            WM_CLOSE => self.act(Act::Close),
            _ => {}
        }
        DONE
    }
}

fn scan_of(bits: u32) -> u16 {
    (bits >> 16 & 0xFF) as u16 | (bits >> 16 & 0x100) as u16
}

/// Whether a key gives a capital letter now, with Caps Lock and in the language of the keyboard. None: no letter.
fn capital(key: u16, scan: u16) -> Option<bool> {
    unsafe {
        let mut keys = [0u8; 256];
        GetKeyboardState(&mut keys).ok()?;
        let mut text = [0u16; 8];
        // 4: do not change the state of the keyboard.
        let count = ToUnicodeEx(key as u32, scan as u32, &keys, &mut text, 4, Some(GetKeyboardLayout(0)));
        let letter = char::from_u32(*text.first().filter(|_| count == 1)? as u32)?;
        letter.is_alphabetic().then(|| letter.is_uppercase())
    }
}
