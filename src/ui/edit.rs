//! The field for one line of text.
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectWrite::{DWRITE_HIT_TEST_METRICS, DWRITE_TEXT_METRICS, IDWriteTextLayout};

use super::art::ACCENT;
use super::paint::{Colour, Kit, Painter, Rect, rect};
use crate::board;
use crate::shortcuts::Held;

/// The text does not begin right at the edge.
const PAD: f32 = 9.0;
const LIMIT: usize = 1000;

#[derive(Clone)]
pub struct Edit {
    size: f32,
    text: Vec<u16>,
    caret: usize,
    /// The other end of the selection.
    anchor: usize,
    undo: Vec<(Vec<u16>, usize)>,
    /// Half of a letter that Windows sends in two parts.
    half: Option<u16>,
}

fn metrics(layout: &IDWriteTextLayout) -> DWRITE_TEXT_METRICS {
    let mut about = DWRITE_TEXT_METRICS::default();
    let _ = unsafe { layout.GetMetrics(&mut about) };
    about
}

impl Edit {
    pub fn new(size: f32) -> Edit {
        Edit { size, text: Vec::new(), caret: 0, anchor: 0, undo: Vec::new(), half: None }
    }

    pub fn text(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }

    fn layout(&self, kit: &Kit) -> IDWriteTextLayout {
        kit.layout_wide(&self.text, self.size, 400, 1e5, false)
    }

    fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn save(&mut self) {
        self.undo.push((self.text.clone(), self.caret));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
    }

    fn insert(&mut self, new: &[u16]) {
        let new: Vec<u16> = new.iter().copied().filter(|c| *c >= 32).take(200).collect();
        self.save();
        let (from, to) = self.selection();
        let room = LIMIT.saturating_sub(self.text.len() - (to - from));
        let new = &new[..new.len().min(room)];
        self.text.splice(from..to, new.iter().copied());
        self.caret = from + new.len();
        self.anchor = self.caret;
    }

    fn place(&self, layout: &IDWriteTextLayout, at: usize) -> f32 {
        let (mut x, mut y, mut about) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        let _ = unsafe { layout.HitTestTextPosition(at as u32, false, &mut x, &mut y, &mut about) };
        x
    }

    fn at(&self, layout: &IDWriteTextLayout, x: f32) -> usize {
        let (mut after, mut inside, mut about) = (Default::default(), Default::default(), DWRITE_HIT_TEST_METRICS::default());
        let _ = unsafe { layout.HitTestPoint(x, 1.0, &mut after, &mut inside, &mut about) };
        let step = if after.as_bool() { about.length } else { 0 };
        ((about.textPosition + step) as usize).min(self.text.len())
    }

    fn step(&self, forward: bool) -> usize {
        let mut at = self.caret;
        loop {
            at = if forward { (at + 1).min(self.text.len()) } else { at.saturating_sub(1) };
            // Never between the two halves of a letter.
            if !self.text.get(at).is_some_and(|c| (0xDC00..0xE000).contains(c)) || at == 0 {
                return at;
            }
        }
    }

    pub fn mouse(&mut self, kit: &Kit, r: Rect, pos: (f32, f32)) {
        self.caret = self.at(&self.layout(kit), pos.0 - r.x - PAD);
        self.anchor = self.caret;
    }

    /// False when the key means nothing here.
    pub fn key(&mut self, key: u16, held: Held, owner: HWND) -> bool {
        let (from, to) = self.selection();
        let mut move_to = None;
        match (key, held.ctrl) {
            (0x41, true) => (self.anchor, self.caret) = (0, self.text.len()),
            (0x43 | 0x58, true) | (0x2D, true) if from != to => {
                board::set_text(owner, &String::from_utf16_lossy(&self.text[from..to]));
                if key == 0x58 {
                    self.insert(&[]);
                }
            }
            (0x56, true) => {
                if let Some(text) = board::text(owner) {
                    self.insert(&text.encode_utf16().collect::<Vec<_>>());
                }
            }
            (0x5A, true) => {
                if let Some((text, caret)) = self.undo.pop() {
                    (self.text, self.caret, self.anchor) = (text, caret, caret);
                }
            }
            (0x08 | 0x2E, _) => {
                if from == to {
                    self.anchor = self.step(key == 0x2E);
                }
                if self.anchor != self.caret {
                    self.insert(&[]);
                }
            }
            (0x25 | 0x27, false) => {
                move_to = Some(match (from != to && !held.shift, key) {
                    (true, 0x25) => from,
                    (true, _) => to,
                    _ => self.step(key == 0x27),
                });
            }
            (0x25 | 0x27, true) => {
                let space = |c: u16| c == 32 || c == 10;
                let mut at = self.caret;
                if key == 0x27 {
                    at += self.text[at..].iter().take_while(|c| !space(**c)).count();
                    at += self.text[at..].iter().take_while(|c| space(**c)).count();
                } else {
                    at -= self.text[..at].iter().rev().take_while(|c| space(**c)).count();
                    at -= self.text[..at].iter().rev().take_while(|c| !space(**c)).count();
                }
                move_to = Some(at);
            }
            (0x24, _) => move_to = Some(0),
            (0x23, _) => move_to = Some(self.text.len()),
            _ => return false,
        }
        if let Some(at) = move_to {
            self.caret = at;
            if !held.shift {
                self.anchor = at;
            }
        }
        true
    }

    /// A letter from the keyboard.
    pub fn letter(&mut self, letter: u16) {
        if letter < 32 || letter == 127 {
            return;
        }
        match letter {
            0xD800..0xDC00 => self.half = Some(letter),
            0xDC00..0xE000 => {
                if let Some(first) = self.half.take() {
                    self.insert(&[first, letter]);
                }
            }
            _ => self.insert(&[letter]),
        }
    }

    /// Without a frame of its own.
    pub fn draw(&self, p: &Painter, r: Rect, ink: Colour, faint: Colour, hint: &str) {
        let layout = if self.text.is_empty() { p.kit.layout(hint, self.size, 400, r.w, false) } else { self.layout(p.kit) };
        let high = metrics(&layout).height;
        let y = r.y + (r.h - high) / 2.0;
        let caret = self.place(&layout, self.caret);
        // A long text moves to the left so that the caret stays in sight.
        let x = r.x - (caret - r.w + 4.0).max(0.0);
        p.clipped(r.grown_xy(1.0, 0.0), || {
            let (from, to) = self.selection();
            if from != to {
                let (a, b) = (self.place(&layout, from), self.place(&layout, to));
                p.block(rect(x + a, y, b - a, high), ACCENT.alpha(120));
            }
            // The hint stands a little beside the caret.
            let beside = if self.text.is_empty() { 2.0 } else { 0.0 };
            p.layout((x + beside, y), &layout, if self.text.is_empty() { faint } else { ink });
            p.block(rect((x + caret).round(), y + 1.0, 1.0, high - 2.0), ink);
        });
    }
}
