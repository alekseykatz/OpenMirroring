//! The common look: symbols, the island with its buttons, the edge for resizing, the colours of the theme.
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

use super::motion::Touch;
use super::paint::{Align, Colour, EXPONENT, Painter, Rect, WHITE, rect, rgb, rgba};

pub const BLUE: Colour = rgb(0x0A84FF);
pub const ALARM: Colour = rgb(0xEF474C);
pub const BODY: Colour = rgb(0x080809);
pub const BAR: f32 = 40.0;

/// Whether the programs of Windows are dark.
pub fn is_dark() -> bool {
    let (mut light, mut size) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut light as *mut u32 as *mut _), Some(&mut size));
    }
    light == 0
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Icon {
    Speaker,
    Mute,
    Shot,
    Pin,
    Pinned,
    More,
    Lock,
    Wifi,
    Warning,
    Check,
    Plus,
    Search,
    /// A QR code.
    Code,
}

/// Line symbols on a grid of 20 by 20.
pub fn icon(p: &Painter, name: Icon, r: Rect, c: Colour, weight: f32) {
    p.at(r.x, r.y, (r.w / 20.0, r.h / 20.0), || symbol(p, name, c, weight));
}

fn symbol(p: &Painter, name: Icon, c: Colour, weight: f32) {
    let line = |points: &[(f32, f32)]| {
        let mut path = p.kit.path();
        path.start(points[0].0, points[0].1);
        for (x, y) in &points[1..] {
            path.line(*x, *y);
        }
        p.stroke(&path.done(), c, weight);
    };
    let shape = |points: &[(f32, f32)], filled: bool| {
        let mut path = p.kit.path();
        path.start(points[0].0, points[0].1);
        for (x, y) in &points[1..] {
            path.line(*x, *y);
        }
        path.close();
        let path = path.done();
        if filled {
            p.fill(&path, c);
        }
        p.stroke(&path, c, weight);
    };
    let arc = |centre, radius, from, span| {
        let mut path = p.kit.path();
        path.arc(centre, radius, from, span);
        p.stroke(&path.done(), c, weight);
    };
    let block = |x, y, w, h, r| {
        p.round(rect(x, y, w, h), r, c);
        p.round_line(rect(x, y, w, h), r, c, weight);
    };
    match name {
        Icon::Speaker | Icon::Mute => {
            shape(&[(2.5, 8.0), (5.2, 8.0), (9.3, 4.4), (9.3, 15.6), (5.2, 12.0), (2.5, 12.0)], true);
            if name == Icon::Mute {
                line(&[(12.6, 7.6), (17.4, 12.4)]);
                line(&[(17.4, 7.6), (12.6, 12.4)]);
            } else {
                arc((10.2, 10.0), 3.2, -48.0, 96.0);
                arc((10.2, 10.0), 6.2, -48.0, 96.0);
            }
        }
        Icon::Shot => {
            for (x, y, sx, sy) in [(3.0, 3.0, 1.0, 1.0), (17.0, 3.0, -1.0, 1.0), (17.0, 17.0, -1.0, -1.0), (3.0, 17.0, 1.0, -1.0)] {
                line(&[(x, y + 4.0 * sy), (x, y), (x + 4.0 * sx, y)]);
            }
            p.ring((10.0, 10.0), 3.0, c, weight);
        }
        Icon::Pin | Icon::Pinned => {
            shape(&[(6.6, 3.0), (13.4, 3.0), (12.4, 4.6), (12.7, 8.6), (15.0, 11.6), (5.0, 11.6), (7.3, 8.6), (7.6, 4.6)],
                name == Icon::Pinned);
            line(&[(10.0, 11.6), (10.0, 17.4)]);
        }
        Icon::More => [4.2, 10.0, 15.8].iter().for_each(|x| p.dot((*x, 10.0), 1.5, c)),
        Icon::Lock => {
            block(4.0, 9.0, 12.0, 8.6, 2.2);
            let mut path = p.kit.path();
            path.start(6.4, 9.0).line(6.4, 6.4).curve((6.4, 1.6), (13.6, 1.6), (13.6, 6.4)).line(13.6, 9.0);
            p.stroke(&path.done(), c, weight);
        }
        Icon::Wifi => {
            arc((10.0, 15.0), 9.2, 48.0, 84.0);
            arc((10.0, 15.0), 5.8, 48.0, 84.0);
            p.dot((10.0, 14.4), 1.7, c);
        }
        Icon::Warning => {
            shape(&[(10.0, 2.8), (18.0, 16.8), (2.0, 16.8)], false);
            line(&[(10.0, 8.0), (10.0, 11.8)]);
            p.dot((10.0, 14.2), 1.0, c);
        }
        Icon::Check => line(&[(4.4, 10.6), (8.2, 14.4), (15.8, 6.0)]),
        Icon::Plus => {
            line(&[(4.0, 10.0), (16.0, 10.0)]);
            line(&[(10.0, 4.0), (10.0, 16.0)]);
        }
        Icon::Search => {
            p.ring((8.8, 8.8), 5.6, c, weight);
            line(&[(13.0, 13.0), (17.2, 17.2)]);
        }
        Icon::Code => {
            for (x, y) in [(3.0, 3.0), (11.6, 3.0), (3.0, 11.6)] {
                p.round_line(rect(x, y, 5.4, 5.4), 1.2, c, weight);
                p.round(rect(x + 1.9, y + 1.9, 1.6, 1.6), 0.3, c);
            }
            for (x, y) in [(11.4, 11.4), (15.6, 11.4), (13.5, 13.5), (11.4, 15.6), (15.6, 15.6)] {
                p.round(rect(x, y, 1.9, 1.9), 0.3, c);
            }
        }
    }
}

/// What everything that floats is made of, in one colour: its body, its border and its text.
pub fn plate(dark: bool) -> (Colour, Colour, Colour) {
    if dark { (rgb(0x2C2C2F), rgba(255, 255, 255, 36), rgb(0xF0F0F3)) } else { (rgb(0xF7F7F8), rgba(0, 0, 0, 34), rgb(0x262628)) }
}

/// The floating bar above a window, and the menu. Returns the colour of its text.
pub fn island(p: &Painter, r: Rect, dark: bool, shadow: bool) -> Colour {
    if shadow {
        p.shadow(r, 12.0, 14.0, 70, 3.0);
    }
    let shape = p.kit.squircle(r, 14.0);
    let (body, line, ink) = plate(dark);
    p.fill(&shape, body);
    p.stroke(&shape, line, 1.0);
    ink
}

fn veil(dark: bool, alpha: u8) -> Colour {
    let base = if dark { 255 } else { 0 };
    rgba(base, base, base, alpha)
}

/// A narrow button gets a smaller symbol.
pub fn tool_button(p: &Painter, r: Rect, name: Icon, c: Colour, dark: bool, touch: Touch) {
    let light = 28.0 * touch.over + 26.0 * touch.press;
    if light >= 1.0 {
        p.round(r, 6.5, veil(dark, light as u8));
    }
    let (x, y) = r.centre();
    let half = if r.w < 28.0 { 7.75 } else { 9.0 } * (1.0 - 0.14 * touch.press);
    icon(p, name, rect(x - half, y - half, 2.0 * half, 2.0 * half), c, 1.6);
}

/// How large the slider for the volume is.
pub const LEVEL: (f32, f32) = (196.0, 38.0);

/// The part of it on which the knob goes.
pub fn track(r: Rect) -> Rect {
    rect(r.x + 42.0, r.centre().1 - 2.5, r.w - 106.0, 5.0)
}

/// The slider for the volume, in percent.
pub fn level(p: &Painter, r: Rect, volume: u32, silent: bool) {
    let dark = is_dark();
    let (body, line, ink) = plate(dark);
    let round = r.h / 2.0;
    p.shadow(r, round, 12.0, 90, 3.0);
    p.round(r, round, body);
    p.round_line(r.grown(-0.5), round, line, 1.0);
    let y = r.centre().1;
    icon(p, if silent { Icon::Mute } else { Icon::Speaker }, rect(r.x + 13.0, y - 9.0, 18.0, 18.0), ink, 1.6);
    let track = track(r);
    p.round(track, track.h / 2.0, veil(dark, 46));
    let knob = track.x + track.w * volume as f32 / 100.0;
    if volume > 0 {
        let c = if silent { ink.alpha(120) } else { BLUE };
        p.round(rect(track.x, track.y, knob - track.x, track.h), track.h / 2.0, c);
    }
    p.shadow(rect(knob - 7.5, y - 7.5, 15.0, 15.0), 7.5, 4.0, 110, 1.0);
    p.dot((knob, y), 7.5, WHITE);
    p.text(rect(r.right() - 56.0, r.y, 42.0, r.h - 1.0), &format!("{volume} %"), 12.0, 600, ink, Align::Right);
}

/// Ends a recording: the white square on red.
pub fn stop_button(p: &Painter, r: Rect, touch: Touch) {
    let red = ALARM.mix(rgb(0xFF6A6E), touch.over).mix(rgb(0xC9343A), touch.press);
    p.dot(r.centre(), r.w / 2.0 * (1.0 + 0.05 * touch.over - 0.1 * touch.press), red);
    let (x, y) = r.centre();
    p.round(rect(x - 4.0, y - 4.0, 8.0, 8.0), 2.0, WHITE);
}

/// The colour of a recording that has a pause.
pub fn resting(dark: bool) -> Colour {
    if dark { rgb(0xFFB340) } else { rgb(0xB86E00) }
}

/// Beside the button that ends a recording: two bars, or a triangle to go on.
pub fn pause_button(p: &Painter, r: Rect, paused: bool, dark: bool, touch: Touch) {
    let c = if paused { resting(dark) } else { ALARM };
    p.dot(r.centre(), r.w / 2.0 * (1.0 + 0.05 * touch.over - 0.1 * touch.press),
        c.alpha((46.0 + 32.0 * touch.over + 34.0 * touch.press) as u8));
    let (x, y) = r.centre();
    if paused {
        let mut path = p.kit.path();
        path.start(x - 2.3, y - 3.6).line(x + 3.9, y).line(x - 2.3, y + 3.6).close();
        let shape = path.done();
        p.fill(&shape, c);
        // Makes the corners round.
        p.stroke(&shape, c, 1.6);
    } else {
        p.round(rect(x - 4.0, y - 4.2, 2.8, 8.4), 1.2, c);
        p.round(rect(x + 1.2, y - 4.2, 2.8, 8.4), 1.2, c);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Caption {
    Minimize,
    Full,
    Close,
}

/// A title bar button of Windows on the island. `other`: the symbol of the way back.
#[allow(clippy::too_many_arguments)]
pub fn caption_button(p: &Painter, bar: Rect, r: Rect, name: Caption, c: Colour, dark: bool, touch: Touch, other: bool,
                      scale: f32) {
    let mut c = c;
    if touch.over > 0.0 {
        let mut back = veil(dark, (24.0 * touch.over + 16.0 * touch.press) as u8);
        if name == Caption::Close {
            back = rgb(0xC42B1C).mix(rgb(0xA02416), touch.press).alpha((255.0 * touch.over) as u8);
            c = c.mix(WHITE, touch.over);
        }
        if let Some(shape) = p.kit.cut(&p.kit.squircle(bar, 14.0), r) {
            p.fill(&shape, back);
        }
    }
    // Thin marks of 10 by 10 on whole pixels, 8 by 8 on a narrow button.
    let h = if r.w < 34.0 { 4.0 } else { 5.0 };
    let whole = |v: f32| ((v * scale).floor() + 0.5) / scale;
    let (x, y) = (whole(r.centre().0), whole(r.centre().1));
    let thin = (scale.round().max(1.0)) / scale;
    match (name, other) {
        (Caption::Minimize, true) => {
            p.line((x - h, y - h / 2.0), (x, y + h / 2.0), c, 1.3, true);
            p.line((x, y + h / 2.0), (x + h, y - h / 2.0), c, 1.3, true);
        }
        (Caption::Minimize, false) => p.line((x - h, y), (x + h, y), c, thin, false),
        (Caption::Full, true) => {
            let i = h - 2.0;
            p.frame(rect(x - h, y - i, h + i, h + i), c, thin);
            for (a, b) in [((-i, -i), (-i, -h)), ((-i, -h), (h, -h)), ((h, -h), (h, i)), ((h, i), (i, i))] {
                p.line((x + a.0, y + a.1), (x + b.0, y + b.1), c, thin, true);
            }
        }
        (Caption::Full, false) => p.frame(rect(x - h, y - h, 2.0 * h, 2.0 * h), c, thin),
        (Caption::Close, _) => {
            for s in [1.0, -1.0] {
                p.line((x - h, y - h * s), (x + h, y + h * s), c, 1.1, false);
            }
        }
    }
}

/// The direction of the border of a rounded window at this place, for resizing.
pub fn edge(r: Rect, radius: f32, inside: f32, (px, py): (f32, f32)) -> Option<(i32, i32)> {
    let (cx, cy) = r.centre();
    let (x, y) = ((px - cx).abs() - r.w / 2.0, (py - cy).abs() - r.h / 2.0);
    let out = if radius > 0.0 && x > -radius && y > -radius {
        ((x + radius).powf(EXPONENT) + (y + radius).powf(EXPONENT)).powf(1.0 / EXPONENT) - radius
    } else {
        x.max(y)
    };
    if out <= -inside || out >= 9.0 {
        return None;
    }
    let corner = (radius * 0.6).max(16.0);
    let side = if x > -corner { if px > cx { 1 } else { -1 } } else { 0 };
    let level = if y > -corner { if py > cy { 1 } else { -1 } } else { 0 };
    Some(if side != 0 && level != 0 { (side, level) } else if x > y { (side, 0) } else { (0, level) })
}

/// The activity indicator of iOS: eight fading petals.
pub fn spinner(p: &Painter, (cx, cy): (f32, f32), radius: f32, phase: f32, ink: Colour) {
    for i in 0..8 {
        let share = 0.25 + 0.75 * (i as f32 / 8.0 - phase).rem_euclid(1.0).powf(1.5);
        let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
        p.line((cx + s * radius * 0.5, cy - c * radius * 0.5), (cx + s * radius, cy - c * radius),
            ink.alpha((share * 255.0) as u8), radius * 0.24, true);
    }
}

/// The sign of the program, in the pixels of its icon.
fn sign(p: &Painter, (x, y): (f32, f32), size: f32, colours: [Colour; 3]) {
    const GREY: &[(f32, f32)] = &[(3.0, 5.0), (27.0, 5.0), (27.0, 9.0), (7.0, 9.0), (7.0, 17.0), (15.0, 17.0), (15.0, 25.0),
        (7.0, 25.0), (7.0, 23.0), (11.0, 23.0), (11.0, 21.0), (3.0, 21.0)];
    const DARK: &[&[(f32, f32)]] = &[&[(7.0, 12.0), (15.0, 12.0), (15.0, 17.0), (7.0, 17.0)],
        &[(20.0, 17.0), (26.0, 17.0), (26.0, 23.0), (20.0, 23.0)]];
    // A frame, drawn in one line.
    const LIGHT: &[(f32, f32)] = &[(17.0, 11.0), (29.0, 11.0), (29.0, 27.0), (17.0, 27.0), (17.0, 14.0), (20.0, 14.0),
        (20.0, 23.0), (26.0, 23.0), (26.0, 14.0), (17.0, 14.0)];
    let k = size / 32.0;
    let draw = |points: &[(f32, f32)], colour: Colour| {
        let mut path = p.kit.path();
        path.start(x + points[0].0 * k, y + points[0].1 * k);
        for (px, py) in &points[1..] {
            path.line(x + px * k, y + py * k);
        }
        path.close();
        p.fill(&path.done(), colour);
    };
    DARK.iter().for_each(|points| draw(points, colours[1]));
    draw(GREY, colours[0]);
    draw(LIGHT, colours[2]);
}

/// The colours of everything on the screen of the phone, in the dark and in the light theme.
pub struct Skin {
    pub dark: bool,
    pub ground: Colour,
    pub ink: Colour,
    /// For the text that explains.
    pub soft: Colour,
    pub line: Colour,
    /// The inside of what has a border.
    pub cell: Colour,
    /// The sign of the program: its grey, its shaded and its bright part.
    sign: [Colour; 3],
}

pub fn skin() -> Skin {
    if is_dark() {
        Skin {
            dark: true, ground: rgb(0x141414), ink: WHITE, soft: rgba(255, 255, 255, 190), line: rgba(255, 255, 255, 38),
            cell: rgba(20, 20, 22, 105), sign: NIGHT,
        }
    } else {
        Skin {
            dark: false, ground: rgb(0xF3F3F5), ink: rgb(0x1B1B1D), soft: rgba(27, 27, 29, 178), line: rgba(0, 0, 0, 30),
            cell: rgba(255, 255, 255, 225), sign: [rgb(0x8E8E91), rgb(0xC4C4C8), rgb(0x1E1E20)],
        }
    }
}

const NIGHT: [Colour; 3] = [rgb(0x9F9F9F), rgb(0x4D4D4D), rgb(0xF3F3F3)];

/// What the cards and the buttons on these screens are made of.
pub fn glass(p: &Painter, r: Rect, radius: f32, s: &Skin) {
    let shape = p.kit.squircle(r, radius);
    p.fill(&shape, s.cell);
    if s.dark {
        p.fill(&shape, rgba(255, 255, 255, 26));
    }
    p.stroke(&shape, s.line, 1.0);
}

/// The symbols of the settings of iOS, and the program itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Badge {
    Wifi,
    Privacy,
    Developer,
    Own,
}

const WIFI: &str = "M1.4761 6.8457C1.67141 7.03125 1.94485 7.03125 2.13039 6.83594C4.53274 4.28711 7.6968 2.93945 11.2417 2.93945\
C14.8062 2.93945 17.9898 4.29688 20.3726 6.8457C20.5484 7.02148 20.812 7.01172 21.0073 6.82617L22.355 5.47852\
C22.5308 5.30273 22.521 5.08789 22.3843 4.92188C20.0894 2.08984 15.773 0.00976562 11.2417 0.00976562\
C6.72024 0.00976562 2.3843 2.08984 0.0991432 4.92188C-0.0375756 5.08789-0.0375756 5.30273 0.12844 5.47852Z\
M5.52883 10.9277C5.74367 11.1328 6.00735 11.1035 6.20266 10.8887C7.37453 9.58984 9.2886 8.64258 11.2417 8.65234\
C13.2144 8.64258 15.1284 9.61914 16.3198 10.918C16.4956 11.123 16.7398 11.1133 16.9546 10.918L18.4683 9.41406\
C18.6245 9.25781 18.6441 9.04297 18.4976 8.86719C17.023 7.06055 14.2886 5.70312 11.2417 5.70312\
C8.19485 5.70312 5.46047 7.06055 3.98586 8.86719C3.83938 9.04297 3.84914 9.23828 4.01516 9.41406Z\
M11.2417 16.2402C11.4566 16.2402 11.6421 16.1426 12.023 15.7715L14.4058 13.4863C14.5523 13.3398 14.5913 13.125 14.4546 12.9492\
C13.8198 12.1289 12.6187 11.416 11.2417 11.416C9.82571 11.416 8.62453 12.1582 7.98977 13.0078\
C7.89211 13.1641 7.93117 13.3398 8.08742 13.4863L10.4605 15.7715C10.8413 16.1328 11.0269 16.2402 11.2417 16.2402Z";
const HAND: &str = "M1.11328 14.0234C1.11328 18.3301 3.93555 20.8789 7.8125 20.8789C10.918 20.8789 12.8418 19.5801 14.1211 16.9727\
C14.873 15.5273 15.4492 13.7891 16.0645 11.7773C16.3184 10.957 16.6797 9.91211 16.6797 9.44336\
C16.6797 8.91602 16.2988 8.56445 15.7422 8.56445C15.127 8.56445 14.7656 8.95508 14.3066 9.88281L12.9492 12.7344\
C12.8125 13.0469 12.6562 13.1641 12.5 13.1641C12.2949 13.1641 12.1582 13.0469 12.1582 12.7051L12.1582 2.46094\
C12.1582 1.88477 11.6895 1.41602 11.1133 1.41602C10.5371 1.41602 10.0684 1.88477 10.0684 2.46094L10.0684 9.78516\
C9.80469 9.6875 9.51172 9.60938 9.19922 9.55078L9.19922 1.05469C9.19922 0.478516 8.73047 0 8.1543 0\
C7.57812 0 7.09961 0.478516 7.09961 1.05469L7.09961 9.44336C6.79688 9.46289 6.48438 9.51172 6.18164 9.56055L6.18164 1.88477\
C6.18164 1.30859 5.71289 0.839844 5.13672 0.839844C4.56055 0.839844 4.0918 1.30859 4.0918 1.88477L4.0918 10.2246\
C3.76953 10.3809 3.47656 10.5469 3.21289 10.7227L3.21289 4.92188C3.21289 4.3457 2.74414 3.87695 2.16797 3.87695\
C1.5918 3.87695 1.11328 4.3457 1.11328 4.92188Z";
const HAMMER: &str = "M20.108 11.2329C20.44 11.565 20.8306 11.5943 21.1627 11.2622L23.5552 8.87942\
C23.858 8.56692 23.8384 8.15676 23.5064 7.8345L22.9205 7.25833C22.6275 6.94583 22.4224 6.90676 22.1002 6.93606L21.1627 7.03372\
L20.5572 6.44778L20.8306 5.32473C20.9771 4.76809 20.7623 4.19192 20.1763 3.60598L18.233 1.68215\
C16.2603-0.25144 11.8072-0.134253 10.0201 1.85793C9.65875 2.25833 9.71734 2.66848 9.95172 2.93215\
C10.1275 3.13723 10.4498 3.25442 10.7134 3.12747C12.1295 2.4634 13.6627 2.23879 14.9517 2.81497L14.1509 4.86575\
C13.8873 5.54934 14.024 6.02786 14.4634 6.46731L16.2408 8.24465C16.563 8.55715 16.9048 8.65481 17.4224 8.54739L18.7017 8.29348\
L19.2974 8.89895L19.2095 9.81692C19.1705 10.1782 19.2095 10.3736 19.522 10.6763ZM0.566952 20.94L1.58258 21.9654\
C2.40289 22.7857 3.41851 22.7173 4.24859 21.77L15.4107 9.0259C15.3521 8.97708 15.3033 8.92825 15.2545 8.87942L13.692 7.31692\
C13.6431 7.25833 13.5845 7.19973 13.5259 7.1509L0.781796 18.2935C-0.185001 19.1236-0.25336 20.1294 0.566952 20.94Z";

/// A symbol in its square. The proportions are those of the settings of iOS.
pub fn badge(p: &Painter, r: Rect, name: Badge) {
    let shape = p.kit.squircle(r, r.w * 0.27);
    let (x, y) = r.centre();
    let (symbol, size, top, bottom) = match name {
        Badge::Wifi => (WIFI, (22.8448, 16.2402), 0x4DACFF, 0x0088FF),
        Badge::Privacy => (HAND, (17.793, 20.8789), 0x4DACFF, 0x0088FF),
        Badge::Developer => (HAMMER, (24.132, 22.5342), 0xB0B0B5, 0x8E8E93),
        Badge::Own => {
            p.fill(&shape, rgb(0x141414));
            p.stroke(&shape, rgba(255, 255, 255, 46), 0.8);
            let size = r.w * 0.84;
            return sign(p, (x - size / 2.0, y - size / 2.0), size, NIGHT);
        }
    };
    p.fade(&shape, r, &[(0.0, rgb(top)), (0.7, rgb(bottom)), (1.0, rgb(bottom))]);
    p.stroke(&shape, rgba(255, 255, 255, 40), 0.7);
    let k = r.w * 0.0299;
    p.at(x - size.0 * k / 2.0, y - size.1 * k / 2.0, (k, k), || p.fill(&p.kit.shape(symbol), WHITE));
}

/// The background of the screens without a picture: plain like the icon, with pixels that gather at the lower edge.
/// They come up from there with `share`, and `wave` lets a light run through them.
pub fn wallpaper(p: &Painter, r: Rect, s: &Skin, share: f32, wave: Option<f32>) {
    p.block(r, s.ground);
    let columns = (r.w / 24.0).round().max(8.0);
    let cell = r.w / columns;
    let rows = (r.h * 0.27 / cell).floor();
    for row in 0..rows as u32 {
        let near = 1.0 - row as f32 / rows;
        let here = (share * (rows + 3.0) - row as f32) / 3.0;
        if here <= 0.0 {
            break;
        }
        for column in 0..columns as u32 {
            // Looks random, but is the same every time.
            let mut chance = (column + 1).wrapping_mul(0x9E37_79B1) ^ (row + 1).wrapping_mul(0x85EB_CA77);
            chance = (chance ^ chance >> 15).wrapping_mul(0x2C1B_3C6D);
            chance ^= chance >> 13;
            if (chance % 100) as f32 >= 82.0 * near * near.sqrt() {
                continue;
            }
            let glow = wave.map_or(0.0, |phase| {
                (std::f32::consts::TAU * (phase - (column as f32 + row as f32 * 0.7) / columns)).cos().max(0.0).powi(3)
            });
            let light = near * (7.0 + (chance >> 8) as f32 % 17.0) + 3.0 + 22.0 * glow * near;
            let place = rect(r.x + column as f32 * cell, r.bottom() - (row + 1) as f32 * cell, cell, cell);
            p.block(place.grown(-1.0), s.ink.alpha((light * here.min(1.0)) as u8));
        }
    }
}

/// The sign above the text of these screens, when there is room for it.
pub fn emblem(p: &Painter, r: Rect, most: f32, s: &Skin) {
    // Whole points keep the pixels sharp.
    let size = ((r.h * 0.62).min(most) / 32.0).floor() * 32.0;
    if size >= 64.0 {
        let (x, y) = r.centre();
        // The drawing is a little lower and to the right of the middle of its square.
        sign(p, ((x - size / 2.0).round(), (y - size * 0.46).round()), size, s.sign);
    }
}

/// What is chosen on the screen stays bright.
pub fn choice(p: &Painter, screen: Rect, chosen: Option<Rect>) {
    let shade = rgba(0, 0, 0, 105);
    let Some(r) = chosen else { return p.block(screen, shade) };
    p.block(rect(screen.x, screen.y, screen.w, r.y - screen.y), shade);
    p.block(rect(screen.x, r.bottom(), screen.w, screen.bottom() - r.bottom()), shade);
    p.block(rect(screen.x, r.y, r.x - screen.x, r.h), shade);
    p.block(rect(r.right(), r.y, screen.right() - r.right(), r.h), shade);
    p.frame(r, BLUE, 1.5);
}

/// Over the screen while files are held above it.
pub fn welcome(p: &Painter, screen: Rect, radii: [f32; 4], text: &str, share: f32) {
    let s = skin();
    p.block(screen, s.ground.alpha(if s.dark { 170 } else { 200 }));
    let gap = 4.0 + 8.0 * share;
    p.stroke(&p.kit.rounded(screen.grown(-gap), radii.map(|radius| (radius - gap).max(10.0))), BLUE, 3.0);
    // As on the screens without a picture.
    let ((x, y), u) = (screen.centre(), screen.w.min(screen.h) / 390.0);
    p.sized((x, y - 62.0 * u), 0.5 + 0.5 * share, || {
        icon(p, Icon::Plus, rect(x - 22.0 * u, y - 84.0 * u, 44.0 * u, 44.0 * u), s.ink, 1.3);
    });
    p.lines(rect(screen.x + 34.0 * u, y - 20.0 * u, screen.w - 68.0 * u, 120.0 * u), text, 22.0 * u, 600, s.ink, Align::Centre, 3);
}

/// The message at the lower edge of the screen.
pub fn toast_rect(p_width: f32, screen: Rect) -> Rect {
    let room = screen.w - 28.0;
    let width = (p_width + 34.0).min(room);
    rect(screen.centre().0 - width / 2.0, screen.bottom() - 78.0, width, if width >= room - 1.0 { 48.0 } else { 34.0 })
}

pub fn toast(p: &Painter, r: Rect, text: &str) {
    let (body, line, ink) = plate(is_dark());
    p.shadow(r, 17.0, 10.0, 60, 2.0);
    p.round(r, 17.0, body.alpha(244));
    p.round_line(r, 17.0, line, 1.0);
    if r.h < 40.0 {
        p.text(rect(r.x + 10.0, r.y, r.w - 20.0, r.h - 1.0), text, 13.0, 600, ink, Align::Centre);
    } else {
        let height = p.kit.height(text, 13.0, 600, r.w - 24.0).min(r.h - 4.0);
        p.lines(rect(r.x + 12.0, r.y + (r.h - height) / 2.0, r.w - 24.0, r.h), text, 13.0, 600, ink, Align::Centre, 2);
    }
}

/// The colours of the menu in the dark and in the light theme.
pub struct Theme {
    pub dark: bool,
    pub faint: Colour,
    pub line: Colour,
    pub muted: Colour,
}

pub const ACCENT: Colour = rgb(0x0A7AFF);

pub fn theme() -> Theme {
    let dark = is_dark();
    let pick = |a: u32, b: u32| rgb(if dark { a } else { b });
    Theme {
        dark, faint: pick(0x77777E, 0xA9A9AF), line: pick(0x3A3A3F, 0xD9D9DE),
        muted: pick(0xA4A4AB, 0x6C6C72),
    }
}
