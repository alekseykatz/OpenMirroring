//! Soft movements. A value goes to its goal by itself and is then at rest, so nothing is drawn in vain.
use std::cell::Cell;
use std::time::Instant;

const COME: f32 = 0.24;
const LEAVE: f32 = 0.15;

thread_local! {
    /// Windows has a switch for people who do not want movements.
    static STILL: Cell<bool> = const { Cell::new(false) };
}

pub fn allow(on: bool) {
    STILL.set(!on);
}

pub fn allowed() -> bool {
    !STILL.get()
}

pub fn now() -> Instant {
    Instant::now()
}

/// The seconds since then, or very many when nothing shall move.
pub fn since(then: Instant) -> f32 {
    if allowed() { now().saturating_duration_since(then).as_secs_f32() } else { 1e6 }
}

/// Fast at first and then slower and slower.
pub fn soft(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(4)
}

/// Gathers speed, and slows down for a long time: like something heavy on a spring that does not swing.
pub fn heavy(x: f32) -> f32 {
    const PULL: f32 = 8.0;
    let way = |x: f32| 1.0 - (1.0 + PULL * x) * (-PULL * x).exp();
    way(x.clamp(0.0, 1.0)) / way(1.0)
}

/// A little too far, and back.
pub fn spring(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.4 * x.powi(3) + 1.4 * x.powi(2)
}

#[derive(Debug, Clone, Copy)]
pub struct Glide {
    from: f32,
    to: f32,
    began: Instant,
    time: f32,
}

impl Glide {
    pub fn at(value: f32) -> Glide {
        Glide { from: value, to: value, began: now(), time: 0.0 }
    }

    /// Starts from where it is now.
    pub fn go(&mut self, to: f32, time: f32) {
        if to != self.to {
            *self = Glide { from: self.value(), to, began: now(), time };
        }
    }

    fn share(&self) -> f32 {
        if self.time > 0.0 { (since(self.began) / self.time).min(1.0) } else { 1.0 }
    }

    pub fn value(&self) -> f32 {
        let share = self.share();
        if share < 1.0 { self.from + (self.to - self.from) * soft(share) } else { self.to }
    }

    pub fn goal(&self) -> f32 {
        self.to
    }

    pub fn moving(&self) -> bool {
        self.from != self.to && self.share() < 1.0
    }
}

/// The parts of a screen come one after the other; this is the time since the first one.
#[derive(Debug, Clone, Copy)]
pub struct Entry(pub f32);

impl Entry {
    pub fn part(self, number: usize) -> f32 {
        soft((self.0 - number as f32 * 0.045) / 0.38)
    }

    /// The same for something small that springs into its place.
    pub fn pop(self, number: usize) -> f32 {
        spring((self.0 - number as f32 * 0.055) / 0.36)
    }

    pub fn over(self) -> bool {
        self.0 > 0.8
    }
}

/// Something that lies over the screen. What was there last is kept, so that it can also go away softly.
pub struct Layer<T> {
    last: Option<T>,
    share: Glide,
    began: Instant,
}

impl<T: Clone> Layer<T> {
    pub fn new() -> Self {
        Layer { last: None, share: Glide::at(0.0), began: now() }
    }

    /// True while it comes or goes.
    pub fn follow(&mut self, item: Option<&T>) -> bool {
        if let Some(item) = item {
            if self.share.goal() == 0.0 {
                self.began = now();
            }
            self.last = Some(item.clone());
            self.share.go(1.0, COME);
        } else {
            self.share.go(0.0, LEAVE);
            if !self.share.moving() {
                self.last = None;
            }
        }
        self.share.moving() || item.is_some() && !self.entry().over()
    }

    /// It comes once more, with something else.
    pub fn again(&mut self) {
        self.share = Glide::at(0.0);
    }

    pub fn shown(&self) -> Option<(&T, f32)> {
        self.last.as_ref().map(|item| (item, self.share.value()))
    }

    pub fn entry(&self) -> Entry {
        Entry(since(self.began))
    }
}

/// How the mouse stands to a button: 1 is right over it, and pressed all the way.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Touch {
    pub over: f32,
    pub press: f32,
}

/// The buttons that are lit, or were a moment ago.
pub struct Heat<K>(Vec<(K, Glide, Glide)>);

impl<K: Copy + PartialEq> Heat<K> {
    pub fn new() -> Self {
        Heat(Vec::new())
    }

    pub fn follow(&mut self, over: Option<K>, pressed: Option<K>) -> bool {
        for key in [over, pressed].into_iter().flatten() {
            if !self.0.iter().any(|(k, ..)| *k == key) {
                self.0.push((key, Glide::at(0.0), Glide::at(0.0)));
            }
        }
        for (key, light, depth) in &mut self.0 {
            light.go((over == Some(*key)) as u8 as f32, 0.16);
            // A short click shall be seen as well.
            let down = pressed == Some(*key);
            depth.go(down as u8 as f32, if down { 0.07 } else { 0.22 });
        }
        self.0.retain(|(_, light, depth)| [light, depth].iter().any(|g| g.goal() > 0.0 || g.moving()));
        self.0.iter().any(|(_, light, depth)| light.moving() || depth.moving())
    }

    pub fn of(&self, key: K) -> Touch {
        let found = self.0.iter().find(|(k, ..)| *k == key);
        found.map_or(Touch::default(), |(_, light, depth)| Touch { over: light.value(), press: depth.value() })
    }
}


