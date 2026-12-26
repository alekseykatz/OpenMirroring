//! What the phone shows while there is no live picture.
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use super::Act;
use super::art::{self, ALARM, BLUE, Badge, Icon, Skin, glass, icon};
use super::motion::{Entry, Touch};
use super::paint::{Align, Colour, Painter, Rect, WHITE, rect, rgb, rgba};
use crate::lang::tr;
use crate::net::pair::{NAME, Stage};
use crate::net::session::UNPAIRED;

pub type Links = Vec<(Rect, Act)>;

/// Which screen, with what is on it.
pub enum Screen<'a> {
    Waiting,
    /// `again`: the connection broke off and shall come back. `silent`: the phone has not answered for a while.
    Connecting { name: &'a str, phase: f32, again: bool, silent: bool },
    /// `since`: how long this stage has been there.
    Pairing { stage: &'a Stage, phase: f32, since: Entry },
    /// `code`: it is saved, so that the program can unlock the phone.
    Locked { back: Option<&'a ID2D1Bitmap1>, busy: bool, code: bool },
    Failed { detail: &'a str },
}

/// How far the screen has come, and what the mouse does there.
pub struct Look<'a> {
    pub entry: Entry,
    /// How much of the background is there.
    pub ground: f32,
    /// A light that runs through the background while something is waited for.
    pub wave: Option<f32>,
    pub touch: &'a dyn Fn(Act) -> Touch,
}

/// A symbol, two texts and two buttons below each other.
struct Message<'a> {
    back: Option<&'a ID2D1Bitmap1>,
    symbol: Option<Icon>,
    title: &'a str,
    detail: &'a str,
    first: Option<(&'a str, Act)>,
    second: Option<(&'a str, Act)>,
}

/// Draws the screen and tells where its links are.
pub fn draw(p: &Painter, r: Rect, screen: &Screen, look: &Look) -> Links {
    let plain = Message { back: None, symbol: None, title: "", detail: "", first: None, second: None };
    match screen {
        Screen::Waiting => message(p, r, look, Message {
            symbol: Some(Icon::Wifi), title: "iPhone по Wi-Fi",
            detail: "Разблокируйте iPhone и подключите его к той же сети, что и компьютер.",
            first: Some(("Подключить", Act::Connect)), second: Some(("Создать пару", Act::Pair)), ..plain
        }),
        Screen::Connecting { name, phase, again, silent } => {
            let links = message(p, r, look, if *silent {
                Message {
                    title: "iPhone не отвечает", detail: "Разблокируйте его и проверьте Wi-Fi. Программа и сама пробует дальше.",
                    first: Some(("Подключиться заново", Act::Reconnect)), second: Some(("Отменить", Act::Disconnect)), ..plain
                }
            } else if *again {
                Message { title: "Связь прервалась", detail: "Подключаюсь заново…", first: Some(("Отменить", Act::Disconnect)), ..plain }
            } else {
                Message { title: name, detail: "Подключение…", ..plain }
            });
            let u = r.w.min(r.h) / 390.0;
            rise(p, look.entry.part(0), || {
                art::spinner(p, (r.centre().0, r.centre().1 - 62.0 * u), 15.0 * u, *phase, art::skin().ink);
            });
            links
        }
        Screen::Pairing { stage, phase, since } => pairing(p, r, look, stage, *phase, *since),
        Screen::Locked { back, busy, code } => {
            let (title, detail) = if *busy {
                ("iPhone занят", "Идёт звонок, работает камера или запись звука. Изображение вернётся само.")
            } else {
                ("Нет изображения с iPhone", "Он заблокирован или занят звонком. Изображение вернётся само.")
            };
            let again = ("Подключиться заново", Act::Reconnect);
            let (first, second) = if *code { (("Разблокировать", Act::Unlock), Some(again)) } else { (again, None) };
            message(p, r, look, Message { back: *back, symbol: Some(Icon::Lock), title, detail, first: Some(first), second })
        }
        Screen::Failed { detail: UNPAIRED } => message(p, r, look, Message {
            symbol: Some(Icon::Warning), title: "Пара удалена", detail: UNPAIRED,
            first: Some(("Создать пару", Act::Pair)), second: Some(("Повторить", Act::Connect)), ..plain
        }),
        Screen::Failed { detail } => message(p, r, look, Message {
            symbol: Some(Icon::Warning), title: "Не удалось подключиться", detail,
            first: Some(("Повторить", Act::Connect)), second: Some(("Создать пару", Act::Pair)), ..plain
        }),
    }
}

/// Asks something, on a screen like all the others.
pub fn question(p: &Painter, r: Rect, title: &str, text: &str, yes: &str, look: &Look) -> Links {
    message(p, r, look, Message {
        back: None, symbol: Some(Icon::Warning), title, detail: text, first: Some((yes, Act::Yes)), second: Some(("Отмена", Act::No)),
    })
}

/// Comes up from a little below.
pub(super) fn rise(p: &Painter, share: f32, draw: impl FnOnce()) {
    if share >= 1.0 {
        draw();
    } else if share > 0.0 {
        p.within(None, share, || p.at(0.0, (1.0 - share) * 16.0, (1.0, 1.0), draw));
    }
}

/// One line, made smaller when it does not fit.
fn fitted(p: &Painter, r: Rect, text: &str, size: f32, weight: i32, colour: Colour, align: Align) {
    let wide = p.kit.width(text, size, weight);
    let size = if wide > r.w { size * (r.w / wide * 0.99).max(0.8) } else { size };
    p.text(r, text, size, weight, colour, align);
}

/// Gives way a little when it is pressed. `back` is the colour of the most important button, the others are of glass.
#[allow(clippy::too_many_arguments)]
pub(super) fn button(p: &Painter, s: &Skin, r: Rect, label: &str, size: f32, ink: Colour, back: Option<Colour>, touch: Touch) {
    p.sized(r.centre(), 1.0 - 0.05 * touch.press, || {
        let radius = r.h / 2.0;
        let shape = p.kit.squircle(r, radius);
        match back {
            Some(back) => p.fill(&shape, back.mix(WHITE, 0.14 * touch.over)),
            None => {
                glass(p, r, radius, s);
                p.fill(&shape, s.ink.alpha((24.0 * touch.over + 18.0 * touch.press) as u8));
            }
        }
        fitted(p, rect(r.x + 8.0, r.y, r.w - 16.0, r.h - 1.0), tr(label), size, 600, ink, Align::Centre);
    });
}

fn message(p: &Painter, r: Rect, look: &Look, m: Message) -> Links {
    let s = &art::skin();
    let u = r.w.min(r.h) / 390.0;
    let (cx, middle) = r.centre();
    let mut y = middle - 84.0 * u;
    match m.back {
        Some(back) => {
            p.bitmap(back, r, 1.0);
            p.block(r, if s.dark { rgba(0, 0, 0, 110) } else { rgba(250, 250, 252, 165) });
        }
        None => {
            art::wallpaper(p, r, s, look.ground, look.wave);
            rise(p, look.ground, || art::emblem(p, rect(r.x, r.y, r.w, y - r.y), 192.0 * u, s));
        }
    }
    if let Some(symbol) = m.symbol {
        rise(p, look.entry.part(0), || icon(p, symbol, rect(cx - 22.0 * u, y, 44.0 * u, 44.0 * u), s.ink, 1.3));
    }
    y += 64.0 * u;
    let side = (30.0 * u).max((r.w - 420.0 * u) / 2.0);
    let column = |y: f32| rect(r.x + side, y, r.w - 2.0 * side, 300.0 * u);
    let height = |text: &str, size: f32, weight: i32, lines: f32| {
        p.kit.height(text, size, weight, r.w - 2.0 * side).min(p.kit.height("A", size, weight, 100.0) * lines)
    };
    let (title, detail) = (tr(m.title), tr(m.detail));
    rise(p, look.entry.part(1), || {
        p.lines(column(y), title, 22.0 * u, 600, s.ink, Align::Centre, 2);
    });
    y += height(title, 22.0 * u, 600, 2.0) + 4.0 * u;
    rise(p, look.entry.part(2), || {
        p.lines(column(y), detail, 15.0 * u, 400, s.soft, Align::Centre, 5);
    });
    y += height(detail, 15.0 * u, 400, 5.0);
    // A long text pushes the buttons down.
    let buttons = (middle + 88.0 * u).max(y + 15.0 * u);
    let mut links = Links::new();
    if let Some((label, link)) = m.first {
        let wide = p.kit.width(tr(label), 15.0 * u, 600) + 36.0 * u;
        let place = rect(cx - wide / 2.0, buttons, wide, 36.0 * u);
        // What cannot be undone is red.
        let ink = if link == Act::Yes { ALARM } else { s.ink };
        rise(p, look.entry.part(3), || button(p, s, place, label, 15.0 * u, ink, None, (look.touch)(link)));
        links.push((place, link));
    }
    if let Some((label, link)) = m.second {
        let wide = p.kit.width(tr(label), 14.0 * u, 600) + 24.0 * u;
        let place = rect(cx - wide / 2.0, buttons + 44.0 * u, wide, 32.0 * u);
        let touch = (look.touch)(link);
        rise(p, look.entry.part(4), || {
            p.sized(place.centre(), 1.0 - 0.05 * touch.press, || {
                p.text(place, tr(label), 14.0 * u, 600, s.soft.mix(s.ink, touch.over), Align::Centre);
            });
        });
        links.push((place, link));
    }
    links
}

const ROWS: [(Badge, &str, &str); 4] = [
    (Badge::Wifi, "Одна сеть Wi-Fi", "Для iPhone и компьютера"),
    (Badge::Privacy, "Режим разработчика", "Конфиденциальность и безопасность"),
    (Badge::Developer, "Paired Computers", "Настройки → Разработчик (или Paired Macs)"),
    (Badge::Own, NAME, "Выберите в списке и введите код"),
];

/// The sentence below the code.
pub fn status(stage: &Stage) -> &'static str {
    match stage {
        Stage::Waiting => "Жду iPhone…",
        Stage::Code(_) => "Введите этот код на iPhone.",
        Stage::Done => "Пара создана. Подключаюсь.",
        Stage::Timeout => "iPhone не ответил за 5 минут. Проверьте шаги выше и нажмите «Заново».",
        Stage::Failed => "Пара не создана. Проверьте код и сеть Wi-Fi, затем нажмите «Заново». После нескольких ошибок iPhone просит немного подождать.",
    }
}

/// The steps as a list of the iOS settings, the code in six cells, what is going on, and the buttons.
fn pairing(p: &Painter, r: Rect, look: &Look, stage: &Stage, phase: f32, since: Entry) -> Links {
    let s = &art::skin();
    art::wallpaper(p, r, s, look.ground, look.wave);
    let u = (r.w / 390.0).min(r.h / 760.0);
    let (left, top) = (r.x + (r.w - 390.0 * u) / 2.0, r.y + (r.h - 640.0 * u) / 2.0);
    let entry = look.entry;
    let mut links = Links::new();
    // From here on the screen is 390 wide.
    p.at(left, top, (u, u), || {
        rise(p, entry.part(0), || {
            fitted(p, rect(20.0, 0.0, 350.0, 36.0), tr("Создать пару"), 27.0, 700, s.ink, Align::Centre);
            fitted(p, rect(20.0, 38.0, 350.0, 22.0), tr("Один раз, дальше iPhone подключается сам"), 14.0, 400, s.soft, Align::Centre);
        });
        let card = rect(20.0, 84.0, 350.0, 64.0 * ROWS.len() as f32);
        rise(p, entry.part(1), || glass(p, card, 24.0, s));
        for (i, (badge, title, detail)) in ROWS.iter().enumerate() {
            let y = card.y + i as f32 * 64.0;
            rise(p, entry.part(2 + i), || {
                if i > 0 {
                    p.block(rect(card.x + 62.0, y, card.w - 62.0, 0.8), s.line);
                }
                let place = rect(card.x + 16.0, y + 16.0, 32.0, 32.0);
                p.sized(place.centre(), entry.pop(2 + i).max(0.01), || art::badge(p, place, *badge));
                fitted(p, rect(card.x + 62.0, y + 11.0, card.w - 76.0, 22.0), tr(title), 15.0, 600, s.ink, Align::Left);
                fitted(p, rect(card.x + 62.0, y + 32.0, card.w - 76.0, 19.0), tr(detail), 12.5, 400, s.soft, Align::Left);
            });
        }
        let y = card.bottom() + 28.0;
        rise(p, entry.part(6), || {
            if *stage == Stage::Done {
                p.sized((195.0, y + 29.0), since.pop(0).max(0.01), || {
                    p.dot((195.0, y + 29.0), 29.0, rgb(0x30D158));
                    icon(p, Icon::Check, rect(180.0, y + 14.0, 30.0, 30.0), WHITE, 2.2);
                });
            } else {
                cells(p, s, y, stage, phase, since);
            }
            let share = since.part(2);
            p.within(None, share, || {
                p.lines(rect(30.0, y + 76.0, 330.0, 90.0), tr(status(stage)), 14.5, 500, s.ink.alpha(225), Align::Centre, 4);
            });
        });
        let mut buttons = Vec::new();
        if matches!(stage, Stage::Timeout | Stage::Failed) {
            buttons.push(("Заново", Act::PairAgain, true));
        }
        if *stage != Stage::Done {
            buttons.push(("Отмена", Act::PairClose, false));
        }
        let mut x = 195.0 - (152.0 * buttons.len() as f32 + 12.0 * (buttons.len() as f32 - 1.0)) / 2.0;
        for (label, link, main) in buttons {
            let place = rect(x, 562.0, 152.0, 44.0);
            let (ink, back) = if main { (WHITE, Some(BLUE)) } else { (s.ink, None) };
            rise(p, entry.part(7), || button(p, s, place, label, 15.0, ink, back, (look.touch)(link)));
            links.push((rect(left + place.x * u, top + place.y * u, place.w * u, place.h * u), link));
            x += 164.0;
        }
    });
    links
}

/// The six cells of the code. The digits spring into them one after the other.
fn cells(p: &Painter, s: &Skin, y: f32, stage: &Stage, phase: f32, since: Entry) {
    let code: Vec<char> = if let Stage::Code(code) = stage { code.chars().collect() } else { Vec::new() };
    for i in 0..6 {
        let cell = rect(33.0 + i as f32 * 52.0 + if i > 2 { 12.0 } else { 0.0 }, y, 44.0, 58.0);
        let digit = code.get(i);
        let glow = (std::f32::consts::TAU * (phase - i as f32 / 6.0)).cos().max(0.0);
        let light = match stage {
            _ if digit.is_some() => 58.0,
            Stage::Waiting => 22.0 + 46.0 * glow,
            _ => 14.0,
        };
        let shape = p.kit.squircle(cell, 13.0);
        p.fill(&shape, s.cell);
        p.fill(&shape, s.ink.alpha((light * if s.dark { 1.0 } else { 0.3 }) as u8));
        p.stroke(&shape, s.ink.alpha(if digit.is_some() { 90 } else { 44 }), 1.0);
        if let Some(digit) = digit {
            let share = since.pop(i);
            if share > 0.01 {
                p.sized(cell.centre(), 0.4 + 0.6 * share, || {
                    p.text(cell, &digit.to_string(), 31.0, 600, s.ink.alpha((share.min(1.0) * 255.0) as u8), Align::Centre);
                });
            }
        }
    }
}
