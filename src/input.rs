//! Turns the mouse and the keyboard into touches and keys of the phone.
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::net::hid::{Button, Command, Place, Press, Queued};

pub const CTRL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;
pub const CMD: u8 = 8;

const STEP: Duration = Duration::from_millis(12);
const LIFT: Duration = Duration::from_millis(9);
/// Between a modifier and its key.
const AHEAD: Duration = Duration::from_millis(18);
const PRESSED: Duration = Duration::from_millis(60);
/// Two fingers next to each other: how far each is from their middle, as a share of the long side.
const NEAR: f64 = 0.045;
/// How much farther one notch of the wheel moves them apart.
const SPREAD: f64 = 1.3;

struct Touch {
    /// Where the mouse was, in the window.
    origin: (f32, f32),
    moved: bool,
    /// The last move, which may still be waiting to be sent.
    lead: Option<Place>,
    sent: (f64, f64),
    start: (f64, f64),
}

/// Two fingers on the screen.
struct Pinch {
    middle: (f64, f64),
    /// One is above the other, else they are side by side.
    tall: bool,
    /// How far each is from the middle, how far it shall be, and the farthest that is possible here.
    reach: f64,
    goal: f64,
    most: f64,
    last: Instant,
    /// When the phone will have got everything sent so far.
    ready: Instant,
}

#[derive(Default)]
pub struct Input {
    /// How the picture is turned on the screen, clockwise.
    pub rotation: i32,
    touch: Option<Touch>,
    pinch: Option<Pinch>,
    /// Shares of the width and the height.
    position: (f64, f64),
    cursor: (f32, f32),
    held: BTreeSet<u16>,
    /// The modifiers the phone knows of.
    modifiers: u8,
    language: Option<u16>,
    /// To be sent, in this order.
    pub out: Vec<Queued>,
}

impl Input {
    pub fn down(&self) -> bool {
        self.touch.is_some()
    }

    /// From a place in the picture to one on the phone.
    fn place(&self, (mut x, mut y): (f64, f64)) -> (u16, u16) {
        for _ in 0..self.rotation.rem_euclid(360) / 90 {
            (x, y) = (y, 1.0 - x);
        }
        let whole = |v: f64| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
        (whole(x), whole(y))
    }

    fn contact(&mut self, down: bool, place: (f64, f64), delay: Duration) {
        let (x, y) = self.place(place);
        self.out.push((Command::Touch { down, x, y }, delay));
    }

    /// The mouse is at this share of the screen, and at this place in the window.
    pub fn point(&mut self, position: (f64, f64), cursor: (f32, f32)) {
        self.position = position;
        self.cursor = cursor;
        let place = self.place(position);
        let Some(touch) = &mut self.touch else { return };
        if !touch.moved {
            // A tap with a trembling hand is still a tap.
            if (touch.origin.0 - cursor.0).abs().max((touch.origin.1 - cursor.1).abs()) < 3.0 {
                return;
            }
            touch.moved = true;
        }
        if position != touch.sent {
            touch.sent = position;
            // A move that still waits goes to the new place, so the finger never runs behind the mouse.
            if !touch.lead.as_ref().is_some_and(|lead| lead.set(place)) {
                let lead = Place::new(place);
                touch.lead = Some(lead.clone());
                self.out.push((Command::Move(lead), Duration::ZERO));
            }
        }
    }

    pub fn press(&mut self) {
        self.part();
        if self.touch.is_none() {
            self.touch = Some(Touch { origin: self.cursor, moved: false, lead: None, sent: self.position, start: self.position });
            self.contact(true, self.position, Duration::ZERO);
        }
    }

    pub fn release(&mut self) {
        let Some(touch) = self.touch.take() else { return };
        let mut end = touch.sent;
        if touch.moved && touch.sent != self.position {
            end = self.position;
            self.contact(true, end, Duration::ZERO);
        }
        self.contact(false, end, Duration::ZERO);
    }

    /// Leads the finger back to where it began before it is lifted, so that the phone does nothing.
    pub fn take_back(&mut self) {
        let Some(Touch { sent, start, .. }) = self.touch.take() else { return };
        for i in 1..=8 {
            let share = i as f64 / 8.0;
            self.contact(true, (sent.0 + (start.0 - sent.0) * share, sent.1 + (start.1 - sent.1) * share), STEP);
        }
        self.contact(true, start, PRESSED);
        self.contact(false, start, PRESSED);
    }

    /// Lifts a finger that has not moved, so that the phone takes it neither for a tap nor for a swipe to the side: a
    /// little way up or down and back only scrolls.
    pub fn let_go(&mut self) {
        let Some(Touch { start, .. }) = self.touch.take() else { return };
        let way = if start.1 < 0.5 { 0.04 } else { -0.04 };
        for share in [0.3, 0.6, 0.9, 1.0, 0.7, 0.4, 0.2, 0.0] {
            self.contact(true, (start.0, start.1 + way * share), STEP);
        }
        self.contact(false, start, PRESSED);
    }

    /// Where the finger was put down, and whether it is still there.
    pub fn start(&self) -> Option<((f64, f64), bool)> {
        self.touch.as_ref().map(|t| (t.start, !t.moved))
    }

    /// A finger that stays at this place until the phone shows its menu.
    pub fn hold(&mut self, place: (f64, f64)) {
        self.contact(true, place, Duration::ZERO);
        self.contact(false, place, Duration::from_millis(950));
    }

    /// The touches of one tap.
    pub fn tap(&self, place: (f64, f64)) -> Vec<Queued> {
        let (x, y) = self.place(place);
        let touch = |down| Command::Touch { down, x, y };
        vec![(touch(true), Duration::ZERO), (touch(false), PRESSED)]
    }

    /// The touches that open what is at this place, and those that close an open photo again.
    pub fn open_and_close(&mut self, place: (f64, f64)) -> (Vec<Queued>, Vec<Queued>) {
        let waiting = std::mem::take(&mut self.out);
        self.contact(true, place, Duration::ZERO);
        self.contact(false, place, PRESSED);
        let open = std::mem::take(&mut self.out);
        self.drag((0.5, 0.4), (0.5, 0.86), 10);
        (open, std::mem::replace(&mut self.out, waiting))
    }

    /// Two fingers around this place: positive notches of the wheel move them apart, negative ones together.
    pub fn pinch(&mut self, (x, y): (f64, f64), tall: bool, notches: f64) {
        if self.down() || notches == 0.0 {
            return;
        }
        // No room left in this direction: lift the fingers and begin anew.
        if self.pinch.as_ref().is_some_and(|p| p.goal == p.reach && if notches > 0.0 { p.reach >= p.most } else { p.reach <= NEAR }) {
            self.part();
        }
        let now = Instant::now();
        if self.pinch.is_none() {
            // Both stay clear of the edges, which belong to iOS.
            let (free, bound) = (|v: f64| v.clamp(0.04, 0.96), |v: f64| v.clamp(0.2, 0.8));
            let middle = if tall { (free(x), bound(y)) } else { (bound(x), free(y)) };
            let along = if tall { middle.1 } else { middle.0 };
            let most = (along.min(1.0 - along) - 0.07).min(0.24);
            let reach = if notches > 0.0 { NEAR } else { most };
            self.pinch = Some(Pinch { middle, tall, reach, goal: reach, most, last: now, ready: now });
            self.fingers(true, Duration::ZERO);
        }
        if let Some(p) = &mut self.pinch {
            p.goal = (p.goal * SPREAD.powf(notches)).clamp(NEAR, p.most);
            p.last = now;
        }
        self.spread();
    }

    fn fingers(&mut self, down: bool, delay: Duration) {
        let Some(p) = &self.pinch else { return };
        let ((x, y), r) = (p.middle, p.reach);
        let ends = if p.tall { [(x, y - r), (x, y + r)] } else { [(x - r, y), (x + r, y)] };
        let fingers = ends.map(|end| self.place(end));
        self.out.push((Command::Pinch { down, fingers }, delay));
    }

    /// Moves the two fingers to where they shall be, unless they are still on their way.
    fn spread(&mut self) {
        let now = Instant::now();
        let Some(p) = self.pinch.as_mut().filter(|p| p.goal != p.reach && now >= p.ready) else { return };
        let (from, goal) = (p.reach, p.goal);
        let steps = ((goal / from).ln().abs() / SPREAD.ln() * 5.0).ceil().clamp(1.0, 12.0) as i32;
        p.ready = now + STEP * steps as u32;
        for i in 1..=steps {
            if let Some(p) = &mut self.pinch {
                p.reach = if i == steps { goal } else { from * (goal / from).powf(i as f64 / steps as f64) };
            }
            self.fingers(true, STEP);
        }
    }

    /// Goes on with the two fingers, and lifts them when the wheel has been still for a moment. Called now and then.
    pub fn rest(&mut self) {
        self.spread();
        if self.pinch.as_ref().is_some_and(|p| p.last.elapsed().as_millis() > 160 && Instant::now() >= p.ready) {
            self.part();
        }
    }

    /// From the top edge down: at the right is the control centre, at the left what the apps have told.
    pub fn pull_down(&mut self, right: bool) {
        let x = if right { 0.9 } else { 0.2 };
        self.drag((x, 0.0), (x, 0.42), 12);
    }

    /// A phone with a home button has its control centre below the screen.
    pub fn pull_up(&mut self) {
        self.drag((0.5, 1.0), (0.5, 0.45), 12);
    }

    /// From the left edge, one page back.
    pub fn back(&mut self) {
        self.drag((0.004, 0.5), (0.6, 0.5), 10);
    }

    /// Home twice, which opens the list of open apps.
    pub fn switcher(&mut self) {
        for pause in [0, 150] {
            self.out.push((Command::Button(Button::Home, Press::Click), Duration::from_millis(pause)));
        }
    }

    /// Lights the screen when it is dark, and pushes the lock screen up.
    pub fn unlock(&mut self, dark: bool) {
        if dark {
            self.out.push((Command::Button(Button::Home, Press::Click), Duration::ZERO));
        }
        let from = self.out.len();
        self.drag((0.5, 0.995), (0.5, 0.35), 10);
        if let Some((_, pause)) = self.out[from..].iter_mut().find(|(c, _)| matches!(c, Command::Touch { .. })).filter(|_| dark) {
            *pause = Duration::from_millis(700);
        }
        // It has to begin slowly at the edge, or iOS only scrolls the messages.
        if let Some((_, pause)) = self.out[from..].iter_mut().filter(|(c, _)| matches!(c, Command::Touch { .. })).nth(1) {
            *pause = Duration::from_millis(40);
        }
    }

    /// The same with a home button: one press lights the screen, the next one unlocks.
    pub fn unlock_by_button(&mut self, dark: bool) {
        for pause in [0, 700].into_iter().take(1 + dark as usize) {
            self.out.push((Command::Button(Button::Home, Press::Click), Duration::from_millis(pause)));
        }
    }

    /// Lifts the two fingers.
    fn part(&mut self) {
        self.fingers(false, LIFT);
        self.pinch = None;
    }

    fn drag(&mut self, from: (f64, f64), to: (f64, f64), steps: u32) {
        if self.down() {
            return;
        }
        self.part();
        for i in 0..steps {
            let share = i as f64 / (steps - 1) as f64;
            let place = (from.0 + (to.0 - from.0) * share, from.1 + (to.1 - from.1) * share);
            self.contact(true, place, if i == 0 { Duration::ZERO } else { STEP });
        }
        self.contact(false, to, LIFT);
    }

    /// One turn of the wheel at this place. The way is short and the finger calm, because iOS lets a page run on at
    /// the speed the finger had; it is still quick enough to turn a page that goes screen by screen.
    pub fn swipe(&mut self, (x, y): (f64, f64), up: bool) {
        const DISTANCE: f64 = 0.16;
        let low = (y.clamp(0.22, 0.78) + DISTANCE / 2.0).clamp(0.08 + DISTANCE, 0.92);
        let (from, to) = if up { (low, low - DISTANCE) } else { (low - DISTANCE, low) };
        self.drag((x, from), (x, to), 14);
    }

    fn report(&mut self, delay: Duration) {
        let mut keys: Vec<u16> = (0..4).filter(|i| self.modifiers & 1 << i != 0).map(|i| 0xE0 + i).collect();
        keys.extend(&self.held);
        self.out.push((Command::Keys(keys), delay));
    }

    /// The modifiers are held only together with another key. They go ahead of it and are lifted after it: in one
    /// report iOS may take the letter first and read Cmd+C as a plain C.
    pub fn key(&mut self, usage: u16, down: bool, modifiers: u8) {
        if down {
            let changed = modifiers != self.modifiers;
            if changed {
                self.modifiers = modifiers;
                self.report(Duration::ZERO);
            }
            self.held.insert(usage);
            self.report(if changed { AHEAD } else { Duration::ZERO });
        } else if self.held.remove(&usage) {
            self.report(Duration::ZERO);
            if self.modifiers != 0 && self.held.is_empty() {
                self.modifiers = 0;
                self.report(AHEAD);
            }
        }
    }

    /// Presses a combination and lets it go.
    pub fn stroke(&mut self, usage: u16, modifiers: u8) {
        self.key(usage, true, modifiers);
        let from = self.out.len();
        self.key(usage, false, modifiers);
        if let Some((_, delay)) = self.out.get_mut(from) {
            *delay = PRESSED;
        }
    }

    /// The phone shall write in the language of Windows. Variants of one language count as the same.
    pub fn language(&mut self, language: u16) {
        let new = (language != 0).then_some(language & 0x3FF);
        if new.is_some() && new != self.language {
            self.language = new;
            self.held.clear();
            self.modifiers = 0;
            self.out.push((Command::Speak(language), Duration::ZERO));
        }
    }

    /// Lifts the finger and every key.
    pub fn up(&mut self) {
        self.release();
        self.part();
        if !self.held.is_empty() {
            self.held.clear();
            self.modifiers = 0;
            self.out.push((Command::Keys(Vec::new()), Duration::ZERO));
        }
    }

    /// For a new session.
    pub fn forget(&mut self) {
        *self = Input { rotation: self.rotation, ..Input::default() };
    }
}
