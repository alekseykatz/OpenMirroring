//! The menu and the small explanations, as windows of their own.
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SW_SHOWNOACTIVATE, ShowWindow, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Result, w};

use super::Act;
use super::art::{self, BLUE, theme};
use super::motion::Glide;
use super::paint::{Align, Kit, Painter, Rect, WHITE, rect};
use super::surface::Surface;
use crate::lang::tr;

#[derive(Default)]
pub struct Item {
    text: String,
    keys: String,
    act: Option<Act>,
    checked: bool,
    enabled: bool,
    inner: Vec<Item>,
}

impl Item {
    pub fn new(text: &str, act: Act) -> Item {
        Item { text: tr(text).into(), act: Some(act), enabled: true, ..Default::default() }
    }

    pub fn note(text: String) -> Item {
        Item { text, ..Default::default() }
    }

    pub fn line() -> Item {
        Item::default()
    }

    pub fn more(text: &str, inner: Vec<Item>) -> Item {
        Item { text: tr(text).into(), enabled: true, inner, ..Default::default() }
    }

    pub fn keys(mut self, keys: impl Into<String>) -> Item {
        self.keys = keys.into();
        self
    }

    pub fn checked(mut self, checked: bool) -> Item {
        self.checked = checked;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Item {
        self.enabled = enabled;
        self
    }
}

/// Room around the menu for its shadow.
const EDGE: f32 = 18.0;
const ROW: f32 = 28.0;
const GAP: f32 = 11.0;
const PAD: f32 = 5.0;
/// So long the mouse may stand on another row before the open part on the side gives way to it.
const REST: Duration = Duration::from_millis(300);

struct Level {
    hwnd: HWND,
    /// Only away while it is being drawn.
    surface: Option<Surface>,
    items: Vec<Item>,
    rows: Vec<Rect>,
    hover: Option<usize>,
    /// Where the blue is and how much of it there is.
    mark: Glide,
    lit: Glide,
    /// The upper left corner on the screen, in pixels.
    place: (i32, i32),
    size: (f32, f32),
}

pub struct Menu {
    levels: Vec<Level>,
    scale: f32,
    owner: HWND,
    area: RECT,
    /// It was drawn on the way, and not yet at rest.
    moved: bool,
    /// Where the mouse was last on the row that has opened the part on the side.
    left_at: (i32, i32),
    /// The row that the mouse only crosses on its way to that part, and since when it stands there.
    crossed: Option<(usize, usize, Instant)>,
}

pub(super) fn popup(owner: HWND, r: RECT, through: bool) -> Result<HWND> {
    let mut style = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    if through {
        style |= WS_EX_TRANSPARENT;
    }
    unsafe {
        CreateWindowExW(style, super::app::CLASS, w!(""), WS_POPUP, r.left, r.top, r.right - r.left, r.bottom - r.top,
            Some(owner), None, None, None)
    }
}

impl Level {
    /// The blue goes to the row under the mouse.
    fn point(&mut self, row: Option<usize>) {
        self.hover = row;
        match row.filter(|i| self.items[*i].enabled) {
            Some(row) => {
                let y = self.rows[row].y;
                if self.lit.value() < 0.05 { self.mark = Glide::at(y) } else { self.mark.go(y, 0.13) }
                self.lit.go(1.0, 0.1);
            }
            None => self.lit.go(0.0, 0.14),
        }
    }

    fn paint(&self, p: &Painter) {
        let t = theme();
        let body = rect(EDGE, EDGE, self.size.0 - 2.0 * EDGE, self.size.1 - 2.0 * EDGE);
        // The same thing as the island.
        let text = art::island(p, body, t.dark, true);
        let (mark, lit) = (self.mark.value(), self.lit.value());
        if lit > 0.0 {
            p.round(rect(EDGE + PAD, mark, body.w - 2.0 * PAD, ROW), 9.0, BLUE.alpha((255.0 * lit) as u8));
        }
        for (item, r) in self.items.iter().zip(&self.rows) {
            if item.text.is_empty() {
                p.block(rect(r.x + 8.0, r.y + 5.0, r.w - 16.0, 1.0), text.alpha(46));
                continue;
            }
            // How much of the blue is behind this row.
            let over = (1.0 - (mark - r.y).abs() / ROW).clamp(0.0, 1.0) * lit;
            let ink = if item.enabled { text } else { t.faint }.mix(WHITE, over);
            if item.checked {
                p.dot((r.x + 13.0, r.y + r.h / 2.0), 4.5, BLUE.mix(WHITE, over));
            }
            let inside = rect(r.x + 26.0, r.y, r.w - 26.0 - 18.0, r.h - 1.0);
            p.text(inside, &item.text, 13.0, 400, ink, Align::Left);
            if !item.keys.is_empty() {
                p.text(inside, &item.keys, 13.0, 400, t.muted.mix(WHITE, over), Align::Right);
            }
            if !item.inner.is_empty() {
                let (x, y) = (r.right() - 14.0, r.y + r.h / 2.0);
                p.line((x - 2.0, y - 4.0), (x + 2.0, y), ink, 1.3, true);
                p.line((x + 2.0, y), (x - 2.0, y + 4.0), ink, 1.3, true);
            }
        }
    }
}

impl Menu {
    /// At a place on the screen in pixels; with `right` its right edge is there.
    pub fn open(kit: &Kit, owner: HWND, scale: f32, area: RECT, at: (i32, i32), right: bool, items: Vec<Item>)
        -> Result<Menu> {
        let mut menu = Menu { levels: Vec::new(), scale, owner, area, moved: false, left_at: at, crossed: None };
        menu.add(kit, at, right, items)?;
        Ok(menu)
    }

    fn add(&mut self, kit: &Kit, (x, y): (i32, i32), right: bool, items: Vec<Item>) -> Result<()> {
        let wide = items.iter().map(|i| {
            let keys = if i.keys.is_empty() { 0.0 } else { kit.width(&i.keys, 13.0, 400) + 28.0 };
            kit.width(&i.text, 13.0, 400) + keys + if i.inner.is_empty() { 0.0 } else { 22.0 }
        }).fold(60.0, f32::max).ceil() + 26.0 + 18.0;
        let (mut rows, mut top) = (Vec::new(), EDGE + PAD);
        for item in &items {
            let high = if item.text.is_empty() { GAP } else { ROW };
            rows.push(rect(EDGE + PAD, top, wide, high));
            top += high;
        }
        let size = (wide + 2.0 * (EDGE + PAD), top + PAD + EDGE);
        let px = |v: f32| (v * self.scale).round() as i32;
        let (w, h) = (px(size.0), px(size.1));
        let edge = px(EDGE);
        let left = if right { x - w + edge } else { x - edge }.min(self.area.right - w + edge).max(self.area.left - edge);
        let upper = (y - edge).min(self.area.bottom - h + edge).max(self.area.top - edge);
        let place = RECT { left, top: upper, right: left + w, bottom: upper + h };
        let hwnd = popup(self.owner, place, false)?;
        let surface = match Surface::new(kit, hwnd) {
            Ok(surface) => surface,
            Err(error) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(error);
            }
        };
        let (mark, lit) = (Glide::at(0.0), Glide::at(0.0));
        self.levels.push(Level { hwnd, surface: Some(surface), items, rows, hover: None, mark, lit, place: (left, upper), size });
        self.draw(kit, false);
        if let Some(surface) = self.levels.last().and_then(|level| level.surface.as_ref()) {
            // Out of the place that was clicked.
            surface.appear(((x - left) as f32, (y - upper) as f32));
        }
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Ok(())
    }

    /// Draws the next picture of a movement. True while there is one.
    pub fn frame(&mut self, kit: &Kit, wait: bool) -> bool {
        if let Some((level, row, _)) = self.crossed.take_if(|(.., since)| since.elapsed() > REST)
            && level < self.levels.len()
        {
            self.point(kit, level, Some(row));
        }
        let moving = self.levels.iter().any(|level| level.mark.moving() || level.lit.moving());
        if moving || self.moved {
            self.draw(kit, wait && moving);
        }
        self.moved = moving;
        moving
    }

    /// Nothing can be done with it any more, and it goes away softly.
    pub fn leave(&self) {
        for level in &self.levels {
            if let Some(surface) = &level.surface {
                surface.leave((level.size.0 * self.scale / 2.0, level.size.1 * self.scale / 2.0));
            }
        }
    }

    fn draw(&mut self, kit: &Kit, wait: bool) {
        for level in &mut self.levels {
            if let Some(mut surface) = level.surface.take() {
                let _ = surface.draw(kit, self.scale, wait, |p| level.paint(p));
                level.surface = Some(surface);
            }
        }
    }

    pub fn owns(&self, hwnd: HWND) -> bool {
        self.levels.iter().any(|l| l.hwnd == hwnd)
    }

    pub fn capture(&self) -> HWND {
        self.levels[0].hwnd
    }

    fn at(&self, (x, y): (i32, i32)) -> Option<(usize, Option<usize>)> {
        self.levels.iter().enumerate().rev().find_map(|(n, level)| {
            let pos = ((x - level.place.0) as f32 / self.scale, (y - level.place.1) as f32 / self.scale);
            let body = rect(EDGE, EDGE, level.size.0 - 2.0 * EDGE, level.size.1 - 2.0 * EDGE);
            body.contains(pos).then(|| (n, level.rows.iter().position(|r| r.contains(pos))))
        })
    }

    /// The mouse is here, in pixels of the screen.
    pub fn hover(&mut self, kit: &Kit, at: (i32, i32)) {
        self.crossed = None;
        let Some((level, row)) = self.at(at) else { return };
        if self.levels[level].hover == row {
            self.left_at = at;
        } else if level + 1 < self.levels.len() {
            // Between the rows and the part on the side there is a small gap.
            let Some(row) = row else { return };
            if self.on_the_way(level + 1, at) {
                self.crossed = Some((level, row, Instant::now()));
                return;
            }
        }
        self.point(kit, level, row);
        self.left_at = at;
    }

    /// Whether the mouse goes from its row to this part: inside of the triangle between both.
    fn on_the_way(&self, level: usize, at: (i32, i32)) -> bool {
        let (part, px) = (&self.levels[level], |v: f32| v * self.scale);
        let side = part.place.0 as f32 + px(EDGE);
        let (top, bottom) = (part.place.1 as f32 + px(EDGE - 12.0), part.place.1 as f32 + px(part.size.1 - EDGE + 12.0));
        // A hand does not move in a straight line.
        let from = (self.left_at.0 as f32 - px(10.0), self.left_at.1 as f32);
        let way = (at.0 as f32 - from.0) / (side - from.0);
        let edge = |y: f32| from.1 + (y - from.1) * way;
        side > from.0 && (0.0..=1.0).contains(&way) && (edge(top)..=edge(bottom)).contains(&(at.1 as f32))
    }

    fn point(&mut self, kit: &Kit, level: usize, row: Option<usize>) {
        if self.levels[level].hover == row {
            return;
        }
        while self.levels.len() > level + 1 {
            self.drop_last();
        }
        self.levels[level].point(row);
        self.unfold(kit);
        self.draw(kit, false);
        self.moved = true;
    }

    /// Opens what belongs to the row under the mouse.
    fn unfold(&mut self, kit: &Kit) {
        let scale = self.scale;
        let Some(level) = self.levels.last_mut() else { return };
        let Some(row) = level.hover.filter(|i| !level.items[*i].inner.is_empty()) else { return };
        let r = level.rows[row];
        let place = (level.place.0 + ((r.right() + 2.0) * scale) as i32, level.place.1 + ((r.y - PAD) * scale) as i32);
        let items = level.items[row].inner.iter().map(|i| Item {
            text: i.text.clone(), keys: i.keys.clone(), act: i.act, checked: i.checked, enabled: i.enabled,
            inner: Vec::new(),
        }).collect();
        let _ = self.add(kit, place, false, items);
    }

    fn drop_last(&mut self) {
        if let Some(level) = self.levels.pop() {
            let _ = unsafe { DestroyWindow(level.hwnd) };
        }
    }

    /// A click. The first value tells whether the menu is done.
    pub fn click(&mut self, at: (i32, i32)) -> (bool, Option<Act>) {
        match self.at(at) {
            None => (true, None),
            Some((level, Some(row))) => {
                let item = &self.levels[level].items[row];
                let act = item.act.filter(|_| item.enabled);
                (act.is_some(), act)
            }
            _ => (false, None),
        }
    }

    /// A key while the menu is open.
    pub fn key(&mut self, kit: &Kit, key: u16) -> (bool, Option<Act>) {
        let last = self.levels.len() - 1;
        let level = &self.levels[last];
        let count = level.items.len();
        match key {
            0x1B => return (true, None),
            0x26 | 0x28 => {
                let step = if key == 0x28 { 1 } else { count - 1 };
                let mut row = level.hover.unwrap_or(if key == 0x28 { count - 1 } else { 0 });
                for _ in 0..count {
                    row = (row + step) % count;
                    if level.items[row].enabled {
                        break;
                    }
                }
                if self.levels[last].hover != Some(row) {
                    self.levels[last].point(Some(row));
                    self.draw(kit, false);
                    self.moved = true;
                }
            }
            0x27 | 0x0D | 0x20 => {
                if let Some(item) = level.hover.map(|i| &level.items[i]).filter(|i| i.enabled) {
                    if key != 0x27 && item.act.is_some() {
                        return (true, item.act);
                    }
                    self.unfold(kit);
                    if self.levels.len() > last + 1 {
                        self.levels[last + 1].point(Some(0));
                    }
                    self.draw(kit, false);
                    self.moved = true;
                }
            }
            0x25 if last > 0 => {
                self.drop_last();
                self.draw(kit, false);
            }
            _ => {}
        }
        (false, None)
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        while !self.levels.is_empty() {
            self.drop_last();
        }
    }
}

/// A short explanation next to the mouse.
pub struct Tip {
    surface: Surface,
}

impl Tip {
    pub fn show(kit: &Kit, owner: HWND, scale: f32, area: RECT, at: (i32, i32), text: &str) -> Result<Tip> {
        let size = (kit.width(text, 12.0, 400).ceil() + 18.0 + 12.0, 26.0 + 12.0);
        let (w, h) = ((size.0 * scale).round() as i32, (size.1 * scale).round() as i32);
        let left = (at.0 - w / 4).min(area.right - w).max(area.left);
        let below = at.1 + (18.0 * scale) as i32;
        let top = if below + h > area.bottom { at.1 - h - (4.0 * scale) as i32 } else { below };
        let hwnd = popup(owner, RECT { left, top, right: left + w, bottom: top + h }, true)?;
        let mut surface = match Surface::new(kit, hwnd) {
            Ok(surface) => surface,
            Err(error) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(error);
            }
        };
        let (back, line, ink) = art::plate(art::is_dark());
        surface.draw(kit, scale, false, |p| {
            let r = rect(6.0, 4.0, size.0 - 12.0, 26.0);
            p.shadow(r, 7.0, 6.0, 80, 2.0);
            p.round(r, 7.0, back);
            p.round_line(r.grown(-0.5), 7.0, line, 1.0);
            p.text(rect(r.x, r.y, r.w, r.h - 1.0), text, 12.0, 400, ink, Align::Centre);
        })?;
        surface.appear((w as f32 / 4.0, 0.0));
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Ok(Tip { surface })
    }

    pub fn owns(&self, hwnd: HWND) -> bool {
        self.surface.hwnd == hwnd
    }
}

impl Drop for Tip {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.surface.hwnd) };
    }
}
