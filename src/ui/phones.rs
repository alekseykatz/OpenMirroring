//! What each iPhone looks like from the front, so that the window takes its shape. The measures are from Apple's
//! dimensional drawings, https://developer.apple.com/accessories/dimensional-drawings/, in millimetres.
use crate::net::hid::Button;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side {
    Left,
    Right,
    Top,
}

/// A key on the edge of the phone that is held upright.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub button: Button,
    pub side: Side,
    /// Its middle and half its length, as shares of the side of the screen that it is beside. iOS draws its own mark
    /// for a pressed key at the same place.
    pub middle: f32,
    pub half: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// The radii of the corners of the screen as shares of its short side, from the upper left one on, clockwise.
    pub corners: [f32; 4],
    pub keys: Vec<Key>,
    /// There is a home button below the screen.
    pub home: bool,
}

/// The upper key on the left, both volume keys and the side button: from the top of the phone to the middle of the
/// key, and half its length.
type Keys = [(f32, f32); 4];

const SE: Keys = [(20.37, 2.81), (34.56, 5.31), (47.17, 5.31), (34.64, 5.31)];
const P11_PRO: Keys = [(24.72, 2.86), (37.84, 5.88), (51.37, 5.88), (44.61, 8.77)];
// Apple has no drawings of iPhone 11 and 11 Pro Max online any more. Theirs are from its pictures of them, as they are
// measured in https://github.com/dungngminh/simutil. For the 11 Pro these differ from the drawing by less than 0.1 mm.
// The keys of the 11 Pro Max are as far from the top as those of the 11 Pro.
const P11: Keys = [(23.42, 2.73), (36.16, 5.65), (49.19, 5.65), (42.68, 8.57)];
const P12_MINI: Keys = [(23.37, 2.85), (36.68, 5.65), (50.68, 5.65), (43.68, 8.90)];
const P12: Keys = [(25.99, 2.85), (39.31, 5.65), (53.31, 5.65), (46.31, 8.90)];
const P12_MAX: Keys = [(33.34, 2.85), (46.65, 5.65), (60.65, 5.65), (53.65, 8.90)];
const P13_MINI: Keys = [(23.37, 2.85), (36.68, 5.82), (50.68, 5.82), (43.68, 9.07)];
const P13: Keys = [(32.22, 2.90), (45.53, 5.82), (59.53, 5.82), (52.53, 9.07)];
const P13_PRO: Keys = [(32.22, 2.90), (45.53, 5.80), (59.53, 5.80), (52.53, 9.05)];
const P14: Keys = [(31.98, 2.96), (45.43, 5.92), (59.63, 5.92), (52.53, 9.17)];
const P14_PRO: Keys = [(31.14, 2.96), (44.59, 5.90), (58.79, 5.90), (55.54, 9.15)];
const P15: Keys = [(32.83, 2.96), (46.27, 5.60), (60.47, 5.60), (53.37, 8.85)];
const P15_PLUS: Keys = [(31.94, 2.96), (45.39, 5.60), (59.59, 5.60), (52.49, 8.85)];
const P15_PRO: Keys = [(31.67, 3.02), (45.22, 5.60), (59.42, 5.60), (56.17, 8.85)];
const P16E: Keys = [(31.28, 3.77), (45.43, 5.92), (59.63, 5.92), (52.53, 9.17)];
const P16: Keys = [(34.08, 3.45), (48.23, 5.60), (62.43, 5.60), (55.33, 8.85)];
const AIR: Keys = [(34.08, 3.45), (48.23, 5.60), (62.43, 5.60), (55.33, 8.90)];
const P17_PRO: Keys = [(34.28, 3.45), (48.43, 5.60), (62.63, 5.60), (55.53, 8.85)];

/// `rim` is from the top of the phone to its screen, `long` the length of the screen. The radius that iOS gives the
/// corners and the width of the screen are in points.
fn phone(upper: Button, keys: Keys, (rim, long): (f32, f32), (radius, wide): (f32, f32)) -> Look {
    let key = |button, side, (middle, half): (f32, f32)| Key { button, side, middle: (middle - rim) / long, half: half / long };
    Look {
        corners: [radius / wide; 4],
        keys: vec![key(upper, Side::Left, keys[0]), key(Button::VolumeUp, Side::Left, keys[1]),
                   key(Button::VolumeDown, Side::Left, keys[2]), key(Button::Lock, Side::Right, keys[3])],
        home: false,
    }
}

/// iPhone Duo has another screen inside. Upright, its volume keys are on the left then and the side button on top.
fn duo(open: bool) -> Look {
    let key = |button, side, middle: f32, half: f32, rim: f32, long: f32| {
        Key { button, side, middle: (middle - rim) / long, half: half / long }
    };
    let (corners, keys) = if open {
        ([55.0 / 669.0; 4],
            vec![key(Button::VolumeUp, Side::Left, 26.37, 5.44, 3.45, 157.70), key(Button::VolumeDown, Side::Left, 39.75, 5.44, 3.45, 157.70),
                 key(Button::Lock, Side::Top, 42.87, 9.34, 3.45, 110.90)])
    } else {
        // The hinge is on the left, and the corners there are nearly square.
        let (hinge, free) = (8.0 / 466.0, 59.0 / 466.0);
        ([hinge, free, free, hinge],
            vec![key(Button::VolumeDown, Side::Top, 44.35, 5.44, 4.13, 77.17), key(Button::VolumeUp, Side::Top, 57.73, 5.44, 4.13, 77.17),
                 key(Button::Lock, Side::Right, 42.87, 9.34, 2.76, 112.28)])
    };
    Look { corners, keys, home: false }
}

/// The look of a model such as "iPhone18,1" with a screen of this shape. A phone that is newer than this list looks
/// like an iPhone 17 Pro.
pub fn find(model: &str, (w, h): (u32, u32)) -> Look {
    use Button::{Action, Ring};
    let shape = w.min(h) as f32 / w.max(h).max(1) as f32;
    match model.strip_prefix("iPhone").unwrap_or("") {
        "12,1" => phone(Ring, P11, (5.57, 139.70), (41.5, 414.0)),
        "12,3" => phone(Ring, P11_PRO, (4.52, 134.95), (39.0, 375.0)),
        "12,5" => phone(Ring, P11_PRO, (4.52, 148.90), (39.0, 414.0)),
        // Its screen has no round corners; so few points only look better.
        "12,8" | "14,6" => Look { home: true, ..phone(Ring, SE, (17.19, 104.05), (9.0, 375.0)) },
        "13,1" => phone(Ring, P12_MINI, (3.27, 124.96), (44.0, 375.0)),
        "13,2" | "13,3" => phone(Ring, P12, (3.47, 139.77), (47.33, 390.0)),
        "13,4" => phone(Ring, P12_MAX, (3.47, 153.90), (53.33, 428.0)),
        "14,4" => phone(Ring, P13_MINI, (3.27, 124.96), (44.0, 375.0)),
        "14,5" => phone(Ring, P13, (3.47, 139.77), (47.33, 390.0)),
        "14,2" => phone(Ring, P13_PRO, (3.47, 139.77), (47.33, 390.0)),
        "14,3" => phone(Ring, P13_PRO, (3.47, 153.90), (53.33, 428.0)),
        "14,7" => phone(Ring, P14, (3.47, 139.77), (47.33, 390.0)),
        "14,8" => phone(Ring, P14, (3.47, 153.90), (53.33, 428.0)),
        "15,2" => phone(Ring, P14_PRO, (3.19, 141.09), (55.0, 393.0)),
        "15,3" => phone(Ring, P14_PRO, (3.19, 154.34), (55.0, 430.0)),
        "15,4" => phone(Ring, P15, (3.27, 141.09), (55.0, 393.0)),
        "15,5" => phone(Ring, P15_PLUS, (3.27, 154.34), (55.0, 430.0)),
        "16,1" => phone(Action, P15_PRO, (2.76, 141.09), (55.0, 393.0)),
        "16,2" => phone(Action, P15_PRO, (2.76, 154.34), (55.0, 430.0)),
        "17,1" => phone(Action, P16, (2.44, 144.79), (62.0, 402.0)),
        "17,2" => phone(Action, P16, (2.36, 158.31), (62.0, 440.0)),
        "17,3" => phone(Action, P16, (3.27, 141.09), (55.0, 393.0)),
        "17,4" => phone(Action, P16, (3.27, 154.34), (55.0, 430.0)),
        "17,5" | "18,5" => phone(Action, P16E, (3.47, 139.77), (47.33, 390.0)),
        "18,3" => phone(Action, P16, (2.44, 144.79), (62.0, 402.0)),
        "18,4" => phone(Action, AIR, (2.58, 151.03), (62.0, 420.0)),
        "18,2" | "19,3" | "19,7" => phone(Action, P17_PRO, (2.56, 158.31), (62.0, 440.0)),
        // The outer screen has 1398 x 2034 pixels, the inner one 2007 x 2853.
        "19,4" => duo(shape > 0.695),
        // iPhone 17 Pro and 18 Pro, and whatever comes next.
        _ if shape < 0.55 => phone(Action, P17_PRO, (2.64, 144.73), (62.0, 402.0)),
        _ => phone(Action, P17_PRO, (2.64, 144.73), (10.0, 402.0)),
    }
}
