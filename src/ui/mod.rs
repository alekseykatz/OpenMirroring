//! The windows of the program, drawn with Direct2D.
pub mod app;
pub mod art;
mod card;
mod cover;
mod desktop;
pub mod drag;
pub mod edit;
pub mod menu;
pub mod motion;
pub mod paint;
pub mod phones;
pub mod reader;
pub mod receive;
pub mod screens;
pub mod search;
mod shrink;
pub mod surface;
pub mod tile;
mod tray;

use crate::net::hid::Button;

/// Everything that a click or a key can set off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    // the window
    Close,
    /// Closes the window only: an icon beside the clock is left, and the phone stays connected.
    ToTray,
    FromTray,
    /// Whether the button that closes the window does that.
    UseTray,
    Minimize,
    Full,
    Pin,
    More,
    ZoomIn,
    ZoomOut,
    ZoomUsual,
    Frame,
    Sides,
    Language(&'static str),
    // the connection
    Connect,
    Reconnect,
    Disconnect,
    Pair,
    PairAgain,
    PairClose,
    ResetPair,
    // the phone
    Press(Button),
    /// Turns the screen of the phone itself down or up again.
    Dim,
    /// The open apps.
    Switcher,
    ControlCentre,
    Notices,
    /// One page back in the app.
    Back,
    /// Wakes the phone and pushes its lock screen up. The code is for the user to type, unless it is saved.
    Unlock,
    /// Shows or hides the keyboard on the screen of the phone.
    Keyboard,
    /// Opens and closes the search for apps.
    Search,
    /// Starts one of the apps found, by its place in the list.
    Launch(usize),
    // picture and sound
    Mute,
    Shot,
    /// Copies words from the screen, or all of them when it is asked for twice.
    Words,
    /// Reads the QR code that can be seen now.
    Scan,
    /// Opens or copies what it holds.
    OpenFound,
    CopyFound,
    CloseCard,
    /// Shows where the code of the phone is typed, saved and deleted.
    Passcode,
    /// Saves what was typed. Without that it turns the saved code on or off.
    SaveCode,
    ForgetCode,
    /// Whether the code is typed only after a press of the side button or a tap.
    OnlyPressed,
    /// The phone is locked together with Windows, or not any more.
    LockWith,
    /// Turns the picture by a quarter.
    Turn,
    Record,
    /// Pauses the recording or goes on with it.
    Pause,
    /// Opens the folder with the films, and the one with the files from the phone.
    Folder,
    Files,
    /// Asks whether there is a newer version.
    LookForUpdate,
    /// Downloads it and puts it in the place of this one.
    Update,
    /// Opens the page where it can be had.
    UpdatePage,
    /// Takes the program off the computer.
    Remove,
    // the question on the screen
    Yes,
    No,
}
