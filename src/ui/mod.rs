//! The windows of the program, drawn with Direct2D.
pub mod app;
pub mod art;
pub mod drag;
pub mod edit;
pub mod menu;
pub mod motion;
pub mod paint;
pub mod reader;
pub mod receive;
pub mod screens;
pub mod search;
mod shrink;
pub mod surface;
pub mod tile;

use crate::net::hid::Button;

/// Everything that a click or a key can set off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    // the window
    Close,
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
    /// Wakes the phone and pushes its lock screen up. The code is for the user to type.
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
    /// Turns the picture by a quarter.
    Turn,
    Record,
    /// Pauses the recording or goes on with it.
    Pause,
    Folder,
    // the question on the screen
    Yes,
    No,
}
