<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/icon-white.png">
    <img src="docs/icon.png" width="112" alt="OpenMirroring icon">
  </picture>
</p>

<h1 align="center">OpenMirroring</h1>

<p align="center">
  <strong>Use your iPhone from your PC. No AirPlay.</strong><br>
  An open source alternative to Apple's iPhone Mirroring for Windows<br>
  Wi-Fi · Sound · Mouse and keyboard control · Shared clipboard · Files · Screen recording
</p>

<p align="center">
  <a href="https://github.com/alekseykatz/OpenMirroring/releases/latest"><img src="docs/download.svg" alt="Download OpenMirroring 1.1"></a>
</p>

<p align="center">
  <a href="https://github.com/alekseykatz/OpenMirroring/actions/workflows/ci.yml"><img src="https://github.com/alekseykatz/OpenMirroring/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/alekseykatz/OpenMirroring/releases/latest"><img src="https://img.shields.io/badge/version-1.1-0A7AFF" alt="Version 1.1"></a>
  <img src="https://img.shields.io/badge/Windows-x64-0078D4" alt="Windows x64">
  <img src="https://img.shields.io/badge/iOS-27%2B-5E5CE6" alt="iOS 27 or later">
  <img src="https://img.shields.io/badge/Rust-v1.100.1-B7410E" alt="Written in Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-3DA639" alt="GPL-3.0 license"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> · <a href="#features">Features</a> · <a href="#comparison">Comparison</a> · <a href="#keyboard-shortcuts">Shortcuts</a> · <a href="#troubleshooting">Help</a> · <a href="#build-from-source">Build</a>
</p>

<p align="center"><strong>English</strong> · <a href="README.ru.md">Русский</a></p>

![Start screen and pairing in the dark and the light theme](docs/screenshot.png)

OpenMirroring shows your iPhone screen in a Windows window and lets you control the phone with your mouse and keyboard. It does not use AirPlay, Bluetooth or a cable: the app connects over Wi-Fi through iOS Developer Mode. Nothing has to be installed on the phone. Picture and sound go straight from the iPhone to your computer, with no cloud in between.

## Download

**Windows 10 / 11 x64** · a single file with everything included

| Version | File | Size | Changes |
|---|:---:|:---:|:---:|
| **1.1** | **[Download EXE](https://github.com/alekseykatz/OpenMirroring/releases/latest/download/OpenMirroring.exe)** | 15 MB | [Release notes](https://github.com/alekseykatz/OpenMirroring/releases/latest) |

- **No installation.** Just run the file.
- **Uninstalling.** Delete the exe and the `%LOCALAPPDATA%\OpenMirroring` folder.
- **Checksum.** The SHA-256 of the file is in `SHA256SUMS.txt` next to it.

> [!NOTE]
> Windows may warn about an unknown publisher because the file has no paid code signature. iOS updates may temporarily break the app.

## Quick start

1. Connect the iPhone and the computer to the same Wi-Fi network.
2. On the iPhone, turn on **Settings → Privacy & Security → Developer Mode**.
3. Start OpenMirroring and press **Pair iPhone**.
4. On the iPhone, open **Settings → Developer → Paired Computers** (or **Paired Macs**), choose **OpenMirroring** and enter the code shown in the app window.

You only pair once; after that the iPhone connects by itself. If Windows Firewall asks, allow network access. The first connection may need the internet to download Apple's developer disk image.

### Requirements

| | |
|---|---|
| **Computer** | Windows 10 or 11, x64 |
| **Phone** | iPhone with iOS 27 or later and Developer Mode turned on |
| **Network** | A shared Wi-Fi network that you trust |

The app does not work on iOS 26 and earlier: an iPhone can stream its screen this way only starting with iOS 27.

## Features

- **Screen and sound.** An iPhone-shaped window that resizes by its edges, full screen, always on top. Video is decoded by the graphics card, or by the processor if the card is not suitable.
- **Mouse.** Tap and swipe with the left button, scroll with the wheel, zoom with <kbd>Ctrl</kbd> + wheel. The buttons on the frame work too: volume, lock, silent mode. The right button opens the menu.
- **Keyboard.** Type on the iPhone from your computer. The input language follows Windows.
- **App search.** Press <kbd>F4</kbd>, type a name, and the app opens on the iPhone.
- **Clipboard.** Text and pictures are copied both ways by themselves. What a password manager marks as private stays on the computer.
- **Files.** Drop files onto the window to paste them on the iPhone, up to 200 MB at once. Drag a photo or a file out of the window to save it on the computer.
- **Text from the screen.** Drag over any text, even in a picture, and it is copied.
- **Screenshots and recording.** Screenshots go to the clipboard. Recordings can be paused and are saved as MP4.
- **Dimmed iPhone.** The phone's own screen can go dark while you use it from the computer.
- **Appearance.** English and Russian, a light and a dark theme that follow Windows.

## Comparison

| | OpenMirroring | Apple iPhone Mirroring | Microsoft Phone Link |
|---|:---:|:---:|:---:|
| **Computer** | Windows 10 / 11 | Mac with macOS 15+ | Windows 10 / 11 |
| **See the iPhone screen and control it** | ✓ | ✓ | – |
| **Use the iPhone in your hand at the same time** | ✓ | – | ✓ |
| **iPhone notifications on the computer** | – | ✓ | ✓ |
| **Calls on the computer** | – | in other Mac apps | ✓ |
| **Works in the EU** | ✓ | – | ✓ |
| **Needed on the iPhone** | iOS 27+, Developer Mode, pairing once | iOS 18+, the same Apple Account, Bluetooth, locked and nearby | iOS 16+, Bluetooth |

## Keyboard shortcuts

| Action | Keys | Name in the settings |
|---|---|---|
| Home | <kbd>Esc</kbd> or <kbd>Ctrl</kbd> + <kbd>H</kbd> | `home` |
| Back in the app | <kbd>Alt</kbd> + <kbd>←</kbd> | `back` |
| Open apps | <kbd>Ctrl</kbd> + <kbd>2</kbd> | `switcher` |
| Control Center | <kbd>Ctrl</kbd> + <kbd>4</kbd> | `control` |
| Notifications | <kbd>Ctrl</kbd> + <kbd>5</kbd> | `notices` |
| Find an app | <kbd>F4</kbd> or <kbd>Ctrl</kbd> + <kbd>K</kbd> | `apps` |
| Siri | <kbd>Ctrl</kbd> + <kbd>S</kbd> | `siri` |
| Lock | <kbd>Ctrl</kbd> + <kbd>L</kbd> | `lock` |
| Wake and swipe up the lock screen (you enter the passcode) | <kbd>Ctrl</kbd> + <kbd>U</kbd> | `unlock` |
| Dim the iPhone's own screen | <kbd>Ctrl</kbd> + <kbd>D</kbd> | `dim` |
| iPhone volume up, down | <kbd>Ctrl</kbd> + <kbd>]</kbd>, <kbd>Ctrl</kbd> + <kbd>[</kbd> | `volume-up`, `volume-down` |
| iPhone silent mode | <kbd>Ctrl</kbd> + <kbd>\\</kbd> | `mute` |
| Sound on the computer on, off | <kbd>Ctrl</kbd> + <kbd>M</kbd> | `sound` |
| Copy from the iPhone | <kbd>Ctrl</kbd> + <kbd>C</kbd> | `copy` |
| Paste from the computer | <kbd>Ctrl</kbd> + <kbd>V</kbd> | `paste` |
| Only put it on the iPhone clipboard | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>V</kbd> | `push` |
| Copy text from the screen | <kbd>Alt</kbd> + <kbd>C</kbd> | `words` |
| Screenshot to clipboard | <kbd>Ctrl</kbd> + <kbd>P</kbd> | `shot` |
| Start or stop recording | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>R</kbd> | `record` |
| On-screen keyboard | <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>K</kbd> | `keyboard` |
| Turn the picture | <kbd>Alt</kbd> + <kbd>H</kbd> | `turn` |
| Full screen | <kbd>F11</kbd> or <kbd>Alt</kbd> + <kbd>Enter</kbd> | `full` |
| Window larger, smaller, usual size | <kbd>Ctrl</kbd> + <kbd>+</kbd>, <kbd>Ctrl</kbd> + <kbd>−</kbd>, <kbd>Ctrl</kbd> + <kbd>0</kbd> | `zoom-in`, `zoom-out`, `zoom` |
| Quit | <kbd>Ctrl</kbd> + <kbd>W</kbd> or <kbd>Ctrl</kbd> + <kbd>Q</kbd> | `quit` |

You can replace any of them. Close the app, open `%LOCALAPPDATA%\OpenMirroring\viewer.json` and add your keys to `keys`, for example:

```json
"keys": { "home": ["Ctrl+H"], "lock": ["Ctrl+Shift+L"] }
```

## Troubleshooting

| Problem | What to do |
|---|---|
| No picture | Unlock the iPhone. During a call, while the camera is open or sound is being recorded, iOS does not share the screen; the picture comes back by itself |
| The iPhone does not connect | Check that both devices are on the same network and Developer Mode is on |
| Pairing does not work | Choose “Reset pairing…” in the menu, delete the old entry in Paired Computers and pair again |
| It types in the wrong language | The iPhone takes the language from Windows. Add that language on the iPhone as well |
| No text recognition | Add the language you need in the Windows language settings |

## Data and privacy

Settings, the log and the pairing keys stay on your computer, in `%LOCALAPPDATA%\OpenMirroring`. Screen recordings are saved to Pictures → OpenMirroring. The app collects nothing and has no server of its own. It uses the internet only to prepare the iPhone when needed: it downloads Apple's developer disk image [from GitHub](https://github.com/doronz88/DeveloperDiskImage) and gets a signature for it from Apple.

> [!WARNING]
> Never send anyone the `phone` folder: it holds the key that gives access to your iPhone.

## Build from source

You need Windows x64, [Rust](https://rustup.rs) and the C++ build tools of Visual Studio with the Windows SDK.

```powershell
git clone https://github.com/alekseykatz/OpenMirroring.git
cd OpenMirroring
cargo build --release
```

The result is `target\release\OpenMirroring.exe`.

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/scheme-dark.svg">
    <img src="docs/scheme.svg" width="680" alt="iPhone in Developer Mode and OpenMirroring on Windows, connected over Wi-Fi">
  </picture>
</p>

<p align="center">No AirPlay · No cable · No app on the phone · No cloud</p>

| Files in `src` | What they do |
|---|---|
| `net` | Finding the iPhone, pairing, connection, clipboard, files, apps |
| `media` | Video, sound and recording |
| `ui` | Window, screens, menu and animations, drawn with Direct2D |
| `input.rs`, `shortcuts.rs` | Mouse, keyboard and shortcuts |
| `lang.rs` | Translations |

## Contributing

Report bugs and share ideas in [Issues](https://github.com/alekseykatz/OpenMirroring/issues). Include your Windows and iOS versions and the steps that lead to the problem. Remove personal data from the log before you send it.

## License

The code is licensed under [GPL-3.0](LICENSE). If you distribute a modified version, its code must also be open under the same license. The libraries in `ffmpeg` are [FFmpeg](https://ffmpeg.org) 9.0.2 under LGPL 2.1 or later.

Apple, iPhone and iOS are trademarks of Apple Inc. This project is not affiliated with or endorsed by Apple.
