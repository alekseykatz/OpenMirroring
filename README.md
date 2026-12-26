<p align="center">
  <img src="docs/icon.png#gh-light-mode-only" width="128" height="128" alt="openmirroring">
  <img src="docs/icon-white.png#gh-dark-mode-only" width="128" height="128" alt="openmirroring">
</p>

<h1 align="center">OpenMirroring</h1>

<p align="center">
  control your iphone from windows. an open source alternative to apple's iphone mirroring, no airplay
</p>

<p align="center">
  <a href="../../releases/latest"><img src="docs/download-dark.svg" alt="download openmirroring 1.4.1"></a>
</p>

<p align="center">
  <a href="#install">install</a> · <a href="#comparison">comparison</a> · <a href="#shortcuts">shortcuts</a> · <a href="#help">help</a> · <a href="#build">build</a> · <a href="README.ru.md">русский</a>
</p>

<p align="center">
  <a href="../../actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/alekseykatz/OpenMirroring/ci.yml?branch=main&label=ci&logo=github&color=111111&labelColor=2b2b2e" alt="ci"></a>
  <a href="../../releases/latest"><img src="https://img.shields.io/github/v/release/alekseykatz/OpenMirroring?label=release&color=111111&labelColor=2b2b2e" alt="release"></a>
  <img src="https://img.shields.io/badge/ios-27%2B-111111?labelColor=2b2b2e" alt="ios 27 or later">
  <img src="https://img.shields.io/badge/rust-v1.100.1-111111?labelColor=2b2b2e" alt="rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-gpl--3.0-111111?labelColor=2b2b2e" alt="gpl-3.0"></a>
</p>

---

![connect, pair once, use it](docs/screenshot.png)

## features

### screen and sound

- a window in the shape of your iphone model, pull its edge to resize it
- full screen and always on top
- video is decoded by the graphics card, or by the processor if the card can't
- the iphone's own screen can go dark while you use it from the pc
- volume slider under the sound button, it leaves the windows volume alone
- the app can close to the tray: the iphone stays connected and the pc has almost nothing to do

### mouse and keyboard

- tap and swipe with the left button, scroll with the wheel, zoom with ctrl + wheel
- the buttons on the frame work too: volume, lock, silent mode or the action button
- type on the iphone from your pc, the language follows windows
- press f4, type a name and the app opens on the iphone

### lock

- passcode auto-entry: when the iphone locks, the app unlocks it. digits, latin letters and symbols work, and you can have it wait until you press a button or tap the screen
- the iphone can lock together with windows, and with auto-entry it unlocks together with it too
- a click on the black screen in the window wakes the iphone

### clipboard and files

- text and pictures are copied both ways by themselves
- copy videos, documents or several photos on the iphone and paste them on the pc with ctrl + v
- what a password manager marks as private stays on the pc
- drop files onto the window to paste them on the iphone, up to 200 mb at once
- drag photos, videos and files out of photos and files onto the desktop or into an open folder. select several there and all of them come along

### screenshots and recording

- screenshots go to the clipboard
- recordings can be paused and are saved as mp4
- drag over any text, even in a picture, and it is copied
- scan a qr code right from the iphone's screen: open the link, copy the text or the wi-fi password

### look

- light and dark theme, follows windows
- english and russian
- one exe with everything inside, nothing to install, new versions are put in with one click

the full list by version is in [releases](../../releases).

## comparison

| | openmirroring | apple iphone mirroring | microsoft phone link |
| --- | :---: | :---: | :---: |
| computer | windows 10 / 11 | mac with macos 15+ | windows 10 / 11 |
| see the iphone screen and control it | ✓ | ✓ | – |
| use the iphone in your hand at the same time | ✓ | – | ✓ |
| iphone notifications on the computer | you see them on the screen | ✓ | ✓ |
| calls on the computer | – | in other mac apps | ✓ |
| works in the eu | ✓ | – | ✓ |
| needed on the iphone | ios 27+, developer mode, pairing once | ios 18+, the same apple account, bluetooth, locked and nearby | ios 16+, bluetooth |

## privacy

| what | where |
| --- | --- |
| the iphone's screen and sound | go straight to your pc over wi-fi, no cloud |
| screen recordings | on your pc, in videos → openmirroring |
| settings, log, pairing keys and the files you copied last on the iphone | on your pc, in `%LOCALAPPDATA%\OpenMirroring` |
| the passcode, if you turn on auto-entry | in the same folder, encrypted by windows for your account |

the app collects nothing and has no server of its own. it needs the internet only for two things: to prepare the iphone it downloads apple's developer disk image [from github](https://github.com/doronz88/DeveloperDiskImage) and gets a signature for it from apple, and once a day it asks github whether there is a newer version. it tells nothing about you or your iphone there. to turn the daily check off, set "updates": false in `%LOCALAPPDATA%\OpenMirroring\viewer.json`.

never send anyone the `phone` folder: it holds the key to your iphone.

## install

you need windows 10 or 11 x64, an iphone with ios 27 or later and a wi-fi network you trust. it does not work on ios 26 and earlier.

1. download the `exe` from the [latest release](../../releases/latest), there is nothing to install
2. connect the iphone and the pc to the same wi-fi
3. on the iphone, turn on **Settings → Privacy & Security → Developer Mode**
4. start openmirroring and press **Pair iPhone**
5. on the iphone, open **Settings → Developer → Paired Computers** (or **Paired Macs**), choose **OpenMirroring** and enter the code from the window

you pair once, after that the iphone connects by itself. if windows firewall asks, allow network access.

windows may warn about an unknown publisher because the file has no paid signature. its sha-256 is in `SHA256SUMS.txt` next to it. to uninstall, choose "remove the app" in the right-click menu: it deletes itself, your pairing, settings and shortcuts, your recordings stay.

## shortcuts

| action | keys |
| --- | --- |
| home | <kbd>Esc</kbd> |
| find an app | <kbd>F4</kbd> |
| open apps | <kbd>Ctrl</kbd> + <kbd>2</kbd> |
| screenshot to the clipboard | <kbd>Ctrl</kbd> + <kbd>P</kbd> |
| start or stop recording | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>R</kbd> |
| full screen | <kbd>F11</kbd> |

<details>
<summary>all shortcuts and how to change them</summary>

| action | keys | name in the settings |
| --- | --- | --- |
| home | <kbd>Esc</kbd> or <kbd>Ctrl</kbd> + <kbd>H</kbd> | `home` |
| back in the app | <kbd>Alt</kbd> + <kbd>←</kbd> | `back` |
| open apps | <kbd>Ctrl</kbd> + <kbd>2</kbd> | `switcher` |
| control center | <kbd>Ctrl</kbd> + <kbd>4</kbd> | `control` |
| notifications | <kbd>Ctrl</kbd> + <kbd>5</kbd> | `notices` |
| find an app | <kbd>F4</kbd> or <kbd>Ctrl</kbd> + <kbd>K</kbd> | `apps` |
| siri | <kbd>Ctrl</kbd> + <kbd>S</kbd> | `siri` |
| lock | <kbd>Ctrl</kbd> + <kbd>L</kbd> | `lock` |
| wake and swipe up the lock screen (auto-entry types the passcode too) | <kbd>Ctrl</kbd> + <kbd>U</kbd> | `unlock` |
| dim the iphone's own screen | <kbd>Ctrl</kbd> + <kbd>D</kbd> | `dim` |
| iphone volume up, down | <kbd>Ctrl</kbd> + <kbd>]</kbd>, <kbd>Ctrl</kbd> + <kbd>[</kbd> | `volume-up`, `volume-down` |
| mute the iphone | <kbd>Ctrl</kbd> + <kbd>\\</kbd> | `mute` |
| sound on the computer on, off | <kbd>Ctrl</kbd> + <kbd>M</kbd> | `sound` |
| copy from the iphone | <kbd>Ctrl</kbd> + <kbd>C</kbd> | `copy` |
| paste from the computer | <kbd>Ctrl</kbd> + <kbd>V</kbd> | `paste` |
| only put it on the iphone clipboard | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>V</kbd> | `push` |
| copy text from the screen | <kbd>Alt</kbd> + <kbd>C</kbd> | `words` |
| scan a qr code | <kbd>Alt</kbd> + <kbd>Q</kbd> | `scan` |
| passcode auto-entry | <kbd>Alt</kbd> + <kbd>P</kbd> | `passcode` |
| screenshot to clipboard | <kbd>Ctrl</kbd> + <kbd>P</kbd> | `shot` |
| start or stop recording | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>R</kbd> | `record` |
| on-screen keyboard | <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>K</kbd> | `keyboard` |
| turn the picture | <kbd>Alt</kbd> + <kbd>H</kbd> | `turn` |
| full screen | <kbd>F11</kbd> or <kbd>Alt</kbd> + <kbd>Enter</kbd> | `full` |
| window larger, smaller, usual size | <kbd>Ctrl</kbd> + <kbd>+</kbd>, <kbd>Ctrl</kbd> + <kbd>−</kbd>, <kbd>Ctrl</kbd> + <kbd>0</kbd> | `zoom-in`, `zoom-out`, `zoom` |
| close the app | <kbd>Ctrl</kbd> + <kbd>W</kbd> or <kbd>Ctrl</kbd> + <kbd>Q</kbd> | `quit` |

close the app, open `%LOCALAPPDATA%\OpenMirroring\viewer.json` and add your keys to `keys`, for example:

```json
"keys": { "home": ["Ctrl+H"], "lock": ["Ctrl+Shift+L"] }
```

</details>

## help

| problem | what to do |
| --- | --- |
| no picture | unlock the iphone. during a call, while the camera is open or sound is being recorded, ios does not share the screen, the picture comes back by itself |
| the iphone does not connect | check that both are on the same network and developer mode is on |
| pairing does not work | choose "reset pairing" in the menu, delete the old entry in paired computers and pair again |
| it types in the wrong language | the iphone takes the language from windows, add that language on the iphone as well |
| text is not recognised | add the language you need in the windows language settings |

an ios update may break the app for a while.

## build

you need windows x64, [rust](https://rustup.rs) and the c++ build tools of visual studio with the windows sdk.

```powershell
git clone https://github.com/alekseykatz/OpenMirroring.git
cd OpenMirroring
cargo build --release
```

the result is `target\release\OpenMirroring.exe`.

## contact

bugs and ideas go to [issues](../../issues). name your windows and ios versions and the steps that lead to the problem, and take personal data out of the log first.

## license

[gpl-3.0](LICENSE). a modified version that you pass on has to be open under the same license. the libraries in `ffmpeg` are [ffmpeg](https://ffmpeg.org) 9.0.2 under lgpl 2.1 or later.

apple, iphone and ios are trademarks of apple inc. openmirroring is not affiliated with apple or endorsed by it.
