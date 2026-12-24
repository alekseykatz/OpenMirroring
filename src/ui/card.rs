//! A card over the screen of the phone: what a QR code holds, and the code that unlocks the phone.
use super::Act;
use super::art::{self, ALARM, BLUE, Icon, icon};
use super::paint::{Align, Kit, Painter, Rect, WHITE, rect, rgba};
use super::screens::{Links, Look, button, rise};
use crate::code::Code;
use crate::lang::tr;
use crate::qr::Found;

#[derive(Clone)]
pub enum Card {
    Found(Found),
    /// `saved`: there is a code already, and `on`: it is being used. `wait`: only after a press of the side button or a tap.
    Passcode { typed: Code, saved: bool, on: bool, wait: bool },
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// The one that Enter presses.
    Main,
    Plain,
    /// Deletes something.
    Red,
}

type Button = (&'static str, Act, Kind);

/// What is on the card. The texts are translated already, or come from the code.
struct Parts {
    symbol: Icon,
    title: String,
    detail: String,
    field: bool,
    buttons: Vec<Button>,
}

/// The places of all of that, one below the other.
struct Places {
    u: f32,
    body: Rect,
    title: Rect,
    detail: Rect,
    field: Rect,
    switch: Rect,
    buttons: Vec<Rect>,
}

const PRESSED: &str = "Разблокировать только после нажатия кнопки или тапа";
/// The room for the switch beside that.
const SWITCH: f32 = 58.0;

const LINES: u32 = 8;

impl Card {
    /// What Enter does.
    pub fn main(&self) -> Option<Act> {
        self.parts().buttons.iter().find(|(.., kind)| *kind == Kind::Main).map(|(_, act, _)| *act)
    }

    /// The code, as it is typed. False for a letter that cannot be in it.
    pub fn letter(&mut self, letter: char) -> bool {
        match self {
            Card::Passcode { typed, .. } => typed.push(letter) || letter.is_ascii() || !letter.is_alphabetic(),
            Card::Found(_) => true,
        }
    }

    pub fn erase(&mut self) {
        if let Card::Passcode { typed, .. } = self {
            typed.pop();
        }
    }

    /// What is copied from it.
    pub fn text(&self) -> Option<&str> {
        match self {
            Card::Found(Found::Page { address, .. }) => Some(address),
            Card::Found(Found::Wifi { name, password }) => Some(if password.is_empty() { name } else { password }),
            Card::Found(Found::Text(text)) => Some(text),
            Card::Passcode { .. } => None,
        }
    }

    fn parts(&self) -> Parts {
        let close: Button = ("Закрыть", Act::CloseCard, Kind::Plain);
        let (symbol, title, detail, buttons) = match self {
            Card::Found(Found::Page { address, host }) => (Icon::Code, host.clone(), address.clone(), vec![
                ("Открыть", Act::OpenFound, Kind::Main), ("Скопировать", Act::CopyFound, Kind::Plain), close,
            ]),
            Card::Found(Found::Wifi { name, password }) => {
                let open = password.is_empty();
                let detail = if open { tr("Сеть Wi-Fi без пароля").into() } else { format!("{}: {password}", tr("Пароль Wi-Fi")) };
                (Icon::Wifi, name.clone(), detail, vec![
                    (if open { "Скопировать" } else { "Скопировать пароль" }, Act::CopyFound, Kind::Main), close,
                ])
            }
            Card::Found(Found::Text(text)) => (Icon::Code, tr("Текст из QR-кода").into(), text.clone(), vec![
                ("Скопировать", Act::CopyFound, Kind::Main), close,
            ]),
            Card::Passcode { typed, saved, on, .. } => {
                let main = match (typed.count() > 0, *saved, *on) {
                    (true, true, _) => "Сохранить",
                    (false, true, true) => "Выключить",
                    _ => "Включить",
                };
                let mut buttons = vec![(main, Act::SaveCode, Kind::Main)];
                if *saved {
                    buttons.push(("Забыть код", Act::ForgetCode, Kind::Red));
                }
                buttons.push(close);
                (Icon::Lock, tr("Автоввод код-пароля").into(),
                 tr("Когда iPhone заблокируется, программа сама его разблокирует. Код хранится только на этом компьютере и зашифрован.").into(),
                 buttons)
            }
        };
        Parts { symbol, title, detail, field: matches!(self, Card::Passcode { .. }), buttons }
    }

    /// As large as the texts on the other screens, or smaller when there is no room.
    fn places(parts: &Parts, kit: &Kit, screen: Rect) -> Places {
        let usual = (screen.w.min(screen.h) / 390.0).min(1.4);
        let mut places = Places::new(parts, kit, screen, usual);
        for share in [0.9, 0.8, 0.7, 0.6] {
            if places.body.h <= screen.h - 20.0 {
                break;
            }
            places = Places::new(parts, kit, screen, usual * share);
        }
        places
    }

    /// Draws it and tells where its buttons are. `caret`: whether it can be seen now, None when the keys go elsewhere.
    pub fn draw(&self, p: &Painter, screen: Rect, look: &Look, share: f32, caret: Option<bool>) -> Links {
        let s = &art::skin();
        let parts = self.parts();
        let Places { u, body, title, detail, field, switch, buttons } = Self::places(&parts, p.kit, screen);
        p.block(screen, rgba(0, 0, 0, if s.dark { 130 } else { 90 }));
        let mut links = Links::new();
        p.sized(body.centre(), 0.94 + 0.06 * share, || {
            p.shadow(body, 24.0 * u, 20.0, 110, 6.0);
            let shape = p.kit.squircle(body, 26.0 * u);
            p.fill(&shape, s.ground);
            p.stroke(&shape, s.line, 1.0);
            let (cx, top) = (body.centre().0, body.y + 20.0 * u);
            rise(p, look.entry.part(0), || icon(p, parts.symbol, rect(cx - 17.0 * u, top, 34.0 * u, 34.0 * u), s.ink, 1.4));
            rise(p, look.entry.part(1), || {
                p.lines(title, &parts.title, 20.0 * u, 600, s.ink, Align::Centre, 2);
                p.lines(detail, &parts.detail, 14.0 * u, 400, s.soft, Align::Centre, LINES);
            });
            if let Card::Passcode { typed, saved, wait, .. } = self {
                rise(p, look.entry.part(2), || {
                    let shape = p.kit.squircle(field, 14.0 * u);
                    p.fill(&shape, s.cell);
                    p.fill(&shape, s.ink.alpha(if s.dark { 22 } else { 8 }));
                    // Blue with a glow means that one can type.
                    if caret.is_some() {
                        p.stroke(&shape, BLUE.alpha(80), 5.0);
                    }
                    p.stroke(&shape, if caret.is_some() { BLUE } else { s.ink.alpha(60) }, 1.4);
                    let count = typed.count() as f32;
                    // Many digits stand closer together.
                    let step = (20.0 * u).min((field.w - 28.0 * u) / count.max(1.0));
                    let mut end = cx + count / 2.0 * step + 1.0;
                    if typed.count() == 0 {
                        let hint = tr(if *saved { "Новый код вместо прежнего" } else { "Введите код-пароль iPhone" });
                        p.text(rect(field.x + 8.0, field.y, field.w - 16.0, field.h - 1.0), hint, 14.0 * u, 400,
                            s.ink.alpha(140), Align::Centre);
                        end = cx - p.kit.width(hint, 14.0 * u, 400) / 2.0 - 5.0 * u;
                    }
                    if caret == Some(true) {
                        p.block(rect(end, field.centre().1 - 10.0 * u, 2.0, 20.0 * u), BLUE);
                    }
                    let size = (5.0 * u).min(step * 0.38);
                    for i in 0..typed.count() {
                        p.dot((cx + (i as f32 - (count - 1.0) / 2.0) * step, field.centre().1), size, s.ink);
                    }
                });
                rise(p, look.entry.part(3), || {
                    let (wide, middle) = (switch.w - SWITCH * u, switch.centre().1);
                    let high = p.kit.height(tr(PRESSED), 13.0 * u, 400, wide);
                    p.lines(rect(switch.x, middle - high / 2.0, wide, high), tr(PRESSED), 13.0 * u, 400, s.ink, Align::Left, 3);
                    let r = rect(switch.right() - 44.0 * u, middle - 13.0 * u, 44.0 * u, 26.0 * u);
                    p.round(r, r.h / 2.0, if *wait { BLUE } else { s.ink.alpha(70) });
                    let x = if *wait { r.right() - r.h / 2.0 } else { r.x + r.h / 2.0 };
                    p.dot((x, middle), r.h / 2.0 - 2.0 * u, WHITE);
                });
                links.push((switch, Act::OnlyPressed));
            }
            for (i, ((label, act, kind), place)) in parts.buttons.iter().zip(&buttons).enumerate() {
                let (ink, back) = match kind {
                    Kind::Main => (WHITE, Some(BLUE)),
                    Kind::Plain => (s.ink, None),
                    Kind::Red => (ALARM, None),
                };
                rise(p, look.entry.part(4 + i), || button(p, s, *place, label, 15.0 * u, ink, back, (look.touch)(*act)));
                links.push((*place, *act));
            }
        });
        links
    }
}

impl Places {
    fn new(parts: &Parts, kit: &Kit, screen: Rect, u: f32) -> Places {
        let wide = (330.0 * u).min(screen.w - 20.0);
        let (x, inner) = (screen.centre().0 - wide / 2.0 + 20.0 * u, wide - 40.0 * u);
        let height = |text: &str, size: f32, weight: i32, lines: u32| {
            kit.height(text, size, weight, inner).min(kit.height("A", size, weight, 100.0) * lines as f32)
        };
        let mut y = 64.0 * u;
        let mut next = |high: f32, gap: f32| {
            let place = rect(x, y, inner, high);
            y += high + gap;
            place
        };
        let title = next(height(&parts.title, 20.0 * u, 600, 2), 6.0 * u);
        let detail = next(height(&parts.detail, 14.0 * u, 400, LINES), 18.0 * u);
        let field = if parts.field { next(46.0 * u, 14.0 * u) } else { rect(0.0, 0.0, 0.0, 0.0) };
        let switch = kit.height(tr(PRESSED), 13.0 * u, 400, inner - SWITCH * u).max(28.0 * u);
        let switch = if parts.field { next(switch, 16.0 * u) } else { rect(0.0, 0.0, 0.0, 0.0) };
        let buttons: Vec<Rect> = parts.buttons.iter().map(|_| next(40.0 * u, 8.0 * u)).collect();
        let high = y + 10.0 * u;
        let top = screen.centre().1 - high / 2.0;
        let moved = |r: Rect| r.moved(0.0, top);
        Places {
            u, body: rect(screen.centre().0 - wide / 2.0, top, wide, high), title: moved(title), detail: moved(detail),
            field: moved(field), switch: moved(switch), buttons: buttons.into_iter().map(moved).collect(),
        }
    }
}
