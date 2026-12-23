//! The search for apps over the screen of the phone: type a name, press Enter, and the app opens there.
use std::collections::HashMap;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use super::Act;
use super::art::{self, BLUE, Icon, icon};
use super::edit::Edit;
use super::motion::Glide;
use super::paint::{Align, Kit, Painter, Rect, WHITE, rect, rgba};
use crate::lang::tr;
use crate::net::apps::App;
use crate::shortcuts::Held;

const LINE: f32 = 46.0;
const ROW: f32 = 46.0;
const MOST: usize = 7;

/// The apps of the connected phone.
#[derive(Default)]
pub struct Shelf {
    /// None until the phone has answered.
    pub apps: Option<Vec<App>>,
    pub failed: bool,
    /// None: asked for, or the phone has no icon for it.
    pub icons: HashMap<String, Option<ID2D1Bitmap1>>,
}

#[derive(Clone)]
pub struct Search {
    edit: Edit,
    /// Places in the list of apps, the best first.
    found: Vec<usize>,
    picked: usize,
    first: usize,
    /// The number of rows, the blue row and the upper one, on their way to where they shall be.
    count: Glide,
    mark: Glide,
    top: Glide,
}

/// Small letters, and one form for a letter that people type in two ways.
fn plain(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

/// How well a name answers what was typed; less is better.
fn rank(name: &str, typed: &str) -> Option<u8> {
    let name = plain(name);
    let at = name.find(typed)?;
    Some(if at == 0 {
        0
    } else if name.split(|c: char| !c.is_alphanumeric()).any(|word| word.starts_with(typed)) {
        1
    } else {
        2
    })
}

pub fn find(apps: &[App], typed: &str) -> Vec<usize> {
    let typed = plain(typed.trim());
    if typed.is_empty() {
        return (0..apps.len()).collect();
    }
    let mut found: Vec<(u8, usize)> = apps.iter().enumerate().filter_map(|(i, app)| {
        let best = [rank(&app.name, &typed), rank(&app.other, &typed)].into_iter().flatten().min()?;
        Some((best, i))
    }).collect();
    found.sort();
    found.into_iter().map(|(_, i)| i).collect()
}

impl Search {
    pub fn new(shelf: &Shelf) -> Search {
        let rest = Glide::at(0.0);
        let mut search = Search { edit: Edit::new(15.0), found: Vec::new(), picked: 0, first: 0, count: rest, mark: rest, top: rest };
        search.update(shelf);
        search.count = Glide::at(search.count.goal());
        search
    }

    /// The text or the list has changed.
    pub fn update(&mut self, shelf: &Shelf) {
        self.found = find(shelf.apps.as_deref().unwrap_or(&[]), &self.edit.text());
        (self.picked, self.first) = (0, 0);
        self.count.go(self.found.len().clamp(1, MOST) as f32, 0.26);
        self.mark.go(0.0, 0.16);
        self.top = Glide::at(0.0);
    }

    fn rows(&self, screen: Rect) -> usize {
        let room = screen.h - self.top(screen) - LINE - 90.0;
        ((room / ROW) as usize).clamp(1, MOST)
    }

    fn top(&self, screen: Rect) -> f32 {
        // Below the clock and the camera of an upright phone.
        if screen.h > screen.w { (screen.h * 0.065).max(12.0) } else { 14.0 }
    }

    fn body(&self, screen: Rect) -> Rect {
        let wide = (screen.w - 20.0).min(420.0);
        let rows = self.found.len().min(self.rows(screen)).max(1);
        let high = LINE + ROW * rows as f32 + 6.0;
        rect(screen.centre().0 - wide / 2.0, screen.y + self.top(screen), wide, high)
    }

    fn row(&self, body: Rect, i: usize) -> Rect {
        rect(body.x + 6.0, body.y + LINE + i as f32 * ROW, body.w - 12.0, ROW - 2.0)
    }

    fn field(&self, body: Rect) -> Rect {
        rect(body.x + 44.0, body.y, body.w - 58.0, LINE)
    }

    fn shown(&self, screen: Rect) -> std::ops::Range<usize> {
        self.first..(self.first + self.rows(screen)).min(self.found.len())
    }

    /// The apps that are in sight, whose icons are needed.
    pub fn visible<'a>(&self, screen: Rect, shelf: &'a Shelf) -> Vec<&'a App> {
        let apps = shelf.apps.as_deref().unwrap_or(&[]);
        self.shown(screen).filter_map(|i| apps.get(self.found[i])).collect()
    }

    pub fn contains(&self, screen: Rect, pos: (f32, f32)) -> bool {
        self.body(screen).contains(pos)
    }

    pub fn at(&self, screen: Rect, pos: (f32, f32)) -> Option<Act> {
        let body = self.body(screen);
        self.shown(screen).enumerate().find(|(i, _)| self.row(body, *i).contains(pos)).map(|(_, n)| Act::Launch(self.found[n]))
    }

    /// The row under the mouse becomes the chosen one. True when something has changed.
    pub fn point(&mut self, screen: Rect, pos: (f32, f32)) -> bool {
        let Some(Act::Launch(app)) = self.at(screen, pos) else { return false };
        let picked = self.found.iter().position(|i| *i == app).unwrap_or(0);
        self.mark.go(picked as f32, 0.13);
        std::mem::replace(&mut self.picked, picked) != picked
    }

    fn step(&mut self, by: isize, screen: Rect) {
        let last = self.found.len().saturating_sub(1) as isize;
        self.picked = (self.picked as isize + by).clamp(0, last) as usize;
        let rows = self.rows(screen);
        self.first = self.first.clamp((self.picked + 1).saturating_sub(rows), self.picked);
        self.mark.go(self.picked as f32, 0.16);
        self.top.go(self.first as f32, 0.2);
    }

    pub fn wheel(&mut self, screen: Rect, notches: f32) {
        self.step(-notches.signum() as isize, screen);
    }

    pub fn press(&mut self, kit: &Kit, screen: Rect, pos: (f32, f32)) {
        let field = self.field(self.body(screen));
        if field.contains(pos) {
            self.edit.mouse(kit, rect(field.x - 9.0, field.y, field.w, field.h), pos);
        }
    }

    pub fn key(&mut self, shelf: &Shelf, screen: Rect, key: u16, held: Held, owner: HWND) -> Option<Act> {
        match key {
            0x1B => return Some(Act::Search),
            0x0D => return self.found.get(self.picked).map(|i| Act::Launch(*i)),
            0x26 => self.step(-1, screen),
            0x28 => self.step(1, screen),
            0x21 => self.step(-(self.rows(screen) as isize), screen),
            0x22 => self.step(self.rows(screen) as isize, screen),
            _ => {
                let before = self.edit.text();
                self.edit.key(key, held, owner);
                if self.edit.text() != before {
                    self.update(shelf);
                }
            }
        }
        None
    }

    pub fn letter(&mut self, shelf: &Shelf, letter: u16) {
        let before = self.edit.text();
        self.edit.letter(letter);
        if self.edit.text() != before {
            self.update(shelf);
        }
    }

    /// True while the list, the chosen row or the scrolling is on its way.
    pub fn moving(&self) -> bool {
        self.count.moving() || self.mark.moving() || self.top.moving()
    }

    /// Comes from its upper edge with `share`. The colours are those of the first screen.
    pub fn draw(&self, p: &Painter, screen: Rect, shelf: &Shelf, share: f32) {
        p.block(screen, rgba(0, 0, 0, (110.0 * share) as u8));
        let body = self.body(screen);
        p.within(None, share, || {
            p.sized((body.centre().0, body.y), 0.94 + 0.06 * share, || {
                p.at(0.0, (share - 1.0) * 10.0, (1.0, 1.0), || self.draw_body(p, screen, shelf));
            });
        });
    }

    fn draw_body(&self, p: &Painter, screen: Rect, shelf: &Shelf) {
        let s = art::skin();
        let rows = self.count.value().clamp(1.0, self.rows(screen) as f32);
        let mut body = self.body(screen);
        body.h = LINE + ROW * rows + 6.0;
        p.shadow(body, 16.0, 18.0, 110, 5.0);
        let shape = p.kit.squircle(body, 18.0);
        p.fill(&shape, s.ground);
        p.stroke(&shape, s.line, 1.0);
        let faint = s.ink.alpha(120);
        icon(p, Icon::Search, rect(body.x + 15.0, body.y + (LINE - 19.0) / 2.0, 19.0, 19.0), s.soft, 1.6);
        self.edit.draw(p, self.field(body), s.ink, faint, tr("Поиск приложений"));
        p.block(rect(body.x, body.y + LINE - 1.0, body.w, 0.8), s.line);
        let apps = shelf.apps.as_deref().unwrap_or(&[]);
        if self.found.is_empty() {
            let text = match (&shelf.apps, shelf.failed) {
                (Some(_), _) => "Ничего не найдено",
                (None, true) => "Не удалось получить список приложений",
                (None, false) => "Загружаю приложения…",
            };
            p.text(self.row(body, 0), tr(text), 13.0, 400, s.soft, Align::Centre);
            return;
        }
        let (top, mark) = (self.top.value(), self.mark.value());
        let place = |n: f32| {
            let row = self.row(body, 0);
            rect(row.x, row.y + (n - top) * ROW, row.w, row.h)
        };
        p.clipped(rect(body.x, body.y + LINE, body.w, ROW * rows + 1.0), || {
            p.fill(&p.kit.squircle(place(mark), 13.0), BLUE);
            let last = ((top + rows).ceil() as usize).min(self.found.len());
            for n in top as usize..last {
                let Some(app) = apps.get(self.found[n]) else { continue };
                let r = place(n as f32);
                // How much of the blue is behind this row.
                let picked = (1.0 - (mark - n as f32).abs()).clamp(0.0, 1.0);
                let ink = s.ink.mix(WHITE, picked);
                let square = rect(r.x + 8.0, r.y + (r.h - 30.0) / 2.0, 30.0, 30.0);
                match shelf.icons.get(&app.id) {
                    Some(Some(image)) => p.within(Some(&p.kit.squircle(square, 8.0)), 1.0, || p.bitmap(image, square, 1.0)),
                    _ => p.fill(&p.kit.squircle(square, 8.0), ink.alpha(34 + (26.0 * picked) as u8)),
                }
                let (left, mut right) = (square.right() + 11.0, r.right() - 12.0);
                if picked > 0.0 && body.w > 240.0 {
                    let open = tr("Открыть");
                    let wide = p.kit.width(open, 12.0, 700);
                    p.text(rect(right - wide - 1.0, r.y, wide + 2.0, r.h - 1.0), open, 12.0, 700,
                        WHITE.alpha((255.0 * picked) as u8), Align::Right);
                    if picked > 0.5 {
                        right -= wide + 10.0;
                    }
                }
                p.text(rect(left, r.y, right - left, r.h - 1.0), &app.name, 14.0, 600, ink, Align::Left);
            }
        });
    }
}
