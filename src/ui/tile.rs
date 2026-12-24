//! Finds the photo under the finger: in a gallery of square pictures with thin lines between them, or an open one.
use super::paint::{Rect, rect};
use crate::board::Pixels;

/// Differences that come from the compression of the video.
const CLOSE: i32 = 20;

fn light(p: &Pixels, x: usize, y: usize) -> i32 {
    let i = (y * p.width as usize + x) * 4;
    (p.data[i] as i32 * 29 + p.data[i + 1] as i32 * 150 + p.data[i + 2] as i32 * 77) >> 8
}

/// The usual brightness of these places and how many of them have it.
fn even(p: &Pixels, places: impl Iterator<Item = (usize, usize)>) -> (f32, i32) {
    let mut all: Vec<i32> = places.map(|(x, y)| light(p, x, y)).collect();
    if all.is_empty() {
        return (0.0, 0);
    }
    all.sort_unstable();
    let usual = all[all.len() / 2];
    (all.iter().filter(|l| (**l - usual).abs() <= CLOSE).count() as f32 / all.len() as f32, usual)
}

/// How many of these places lie on a line. The lines are only a few points wide and the video mixes them with the
/// photos beside them, so the darkest (or the lightest) of three neighbours counts.
fn lined(p: &Pixels, places: impl Iterator<Item = (usize, usize)>, across: (usize, usize), dark: bool) -> f32 {
    let (mut hit, mut all) = (0, 0);
    let (w, h) = (p.width as usize, p.height as usize);
    for (x, y) in places {
        let three = [(x.saturating_sub(across.0), y.saturating_sub(across.1)), (x, y), ((x + across.0).min(w - 1), (y + across.1).min(h - 1))]
            .map(|(x, y)| light(p, x, y));
        all += 1;
        hit += if dark { three.iter().any(|l| *l <= 48) } else { three.iter().any(|l| *l >= 212) } as i32;
    }
    hit as f32 / all.max(1) as f32
}

fn place(p: &Pixels, at: (f64, f64)) -> (usize, usize) {
    let whole = |v: f64, most: u32| ((v.clamp(0.0, 1.0) * most as f64) as usize).min(most as usize - 1);
    (whole(at.0, p.width), whole(at.1, p.height))
}

/// Why there is no photo. The later the step, the closer it was.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
enum Miss {
    /// The worst of the lines between the columns.
    Lines(f32),
    /// They are not lines but empty space.
    Wide(f32),
    /// The best of the lines between the rows.
    Rows(f32),
}

/// So much of a line has to be seen.
const SEEN: f32 = 0.85;

/// The photo of a gallery at this place, in pixels. The place is given in shares of the width and the height.
pub fn find(p: &Pixels, at: (f64, f64)) -> Result<Rect, String> {
    if p.width < 200 || p.height < 200 {
        return Err("too small".into());
    }
    let at = place(p, at);
    let mut misses = String::new();
    // The finest grid first: its lines include those of the coarser ones.
    for columns in (2..=9).rev() {
        let tries = [true, false].map(|dark| cell(p, at, columns, dark));
        if let Some(found) = tries.iter().find_map(|t| t.ok()) {
            return Ok(found);
        }
        let best = tries.into_iter().filter_map(Result::err).fold(Miss::Lines(0.0), |a, b| if b > a { b } else { a });
        misses += &match best {
            Miss::Lines(v) => format!("{columns}L{v:.2} "),
            Miss::Wide(v) => format!("{columns}W{v:.2} "),
            Miss::Rows(v) => format!("{columns}R{v:.2} "),
        };
    }
    Err(misses.trim_end().into())
}

fn cell(p: &Pixels, (x, y): (usize, usize), columns: usize, dark: bool) -> Result<Rect, Miss> {
    let (w, h) = (p.width as usize, p.height as usize);
    let side = w / columns;
    let reach = (w / 150).max(3);
    // The lines run through the whole gallery, but the bars of the app hide them in places. So look at several rows at
    // once: around the finger, above it and below it.
    let mut miss = Miss::Lines(0.0);
    let around = [(1.5, 1.5), (2.5, 0.2), (0.2, 2.5), (0.5, 0.5)].map(|(above, below): (f32, f32)| {
        y.saturating_sub((side as f32 * above) as usize)..(y + (side as f32 * below) as usize).min(h)
    });
    let found = around.into_iter().find_map(|rows| match lines(p, rows, columns, reach, dark) {
        Ok(found) => Some(found),
        Err(why) => {
            miss = if why > miss { why } else { miss };
            None
        }
    });
    let lines = found.ok_or(miss)?;

    // Every row of pixels: how much of it is empty.
    let first = y as i64 - 2 * side as i64 - 40;
    let empty: Vec<f32> = (first..=y as i64 + 2 * side as i64 + 40).map(|y| {
        if (0..h as i64).contains(&y) { lined(p, (0..w).step_by(4).map(|x| (x, y as usize)), (0, 1), dark) } else { 0.0 }
    }).collect();
    let at = |y: i64| empty.get((y - first) as usize).copied().unwrap_or(0.0);
    let near = |y: i64| (-3..=3).map(|d| (at(y + d), y + d)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default();
    // Between lines of text there is more room than between photos.
    let thin = |y: i64| {
        let run = |step: i64| (1..=2 * reach as i64).take_while(|d| at(y + d * step) >= SEEN).count();
        run(1) + run(-1) < 2 * reach
    };
    let side = side as i64;
    let mut best = (0.0, 0);
    for top in y as i64 - side + 1..=y as i64 {
        let edges = [-1, 0, 1, 2].map(|k| near(top + k * side)).map(|(e, y)| if e >= SEEN { (e, thin(y)) } else { (0.0, false) });
        let seen = edges.iter().filter(|(e, _)| *e > 0.0).count();
        if edges[1].0 + edges[2].0 == 0.0 || seen < 2 {
            continue;
        }
        let inside = &empty[(top + 8 - first) as usize..(top + side - 8 - first) as usize];
        let filled = inside.iter().filter(|e| **e < SEEN).count() as f32 / inside.len() as f32;
        // A row of dark pictures looks empty itself. Then the lines around it have to tell.
        if filled > 0.75 || seen >= 3 && edges.iter().filter(|(_, thin)| *thin).count() >= 2 {
            // Its own two edges count more than those of its neighbours.
            let sum = edges.iter().map(|(e, _)| e).sum::<f32>() + edges[1].0 + edges[2].0 + at(top) * 0.01
                + edges.iter().filter(|(_, thin)| *thin).count() as f32 * 0.5;
            if sum > best.0 {
                best = (sum, top);
            }
        }
    }
    if best.0 == 0.0 {
        return Err(Miss::Rows(empty.iter().copied().fold(0.0, f32::max)));
    }
    let column = (x * columns / w).min(columns - 1);
    let (left, right) = (if column == 0 { 0 } else { lines[column - 1] }, lines.get(column).copied().unwrap_or(w));
    let (above, below) = (best.1.max(0), (best.1 + side).min(h as i64));
    let gap = (reach / 2 + 1) as f32;
    Ok(rect(left as f32, above as f32, (right - left) as f32, (below - above) as f32).grown(-gap))
}

/// The lines between the columns, looked for in these rows.
fn lines(p: &Pixels, rows: std::ops::Range<usize>, columns: usize, reach: usize, dark: bool) -> Result<Vec<usize>, Miss> {
    let w = p.width as usize;
    let share = |x: usize| lined(p, rows.clone().step_by(4).map(move |y| (x, y)), (1, 0), dark);
    let mut lines = Vec::new();
    let mut worst = 1.0f32;
    for i in 1..columns {
        let near = w * i / columns;
        let all: Vec<_> = (near - reach..=near + reach).map(|x| (x, share(x))).collect();
        let most = all.iter().map(|(_, e)| *e).fold(0.0, f32::max);
        worst = worst.min(most);
        // The middle of the line.
        let line: Vec<_> = all.iter().filter(|(_, e)| *e >= most - 0.02).collect();
        lines.push(line[line.len() / 2].0);
    }
    if worst < SEEN {
        return Err(Miss::Lines(worst));
    }
    // Between icons or beside a text there is a wide empty space instead of a line. Some photos may be as dark as the
    // line itself, but not all of them.
    let beside = lines.iter().flat_map(|x| [x - 2 * reach, x + 2 * reach]).map(share).sum::<f32>() / (2 * lines.len()) as f32;
    if beside > 0.9 { Err(Miss::Wide(beside)) } else { Ok(lines) }
}
/// An open photo: what is between the empty bands above and below it.
pub fn open(p: &Pixels, at: (f64, f64)) -> Option<Rect> {
    let (w, h) = (p.width as usize, p.height as usize);
    let (_, y) = place(p, at);
    let plain = |c: i32| c <= 14 || c >= 241;
    let blank = |y: usize| {
        let (share, colour) = even(p, (0..w).step_by(4).map(|x| (x, y)));
        share >= 0.985 && plain(colour)
    };
    let band = (h / 90).max(6);
    let edge = |rows: Vec<usize>| {
        let mut run = 0;
        rows.into_iter().find(|y| {
            run = if blank(*y) { run + 1 } else { 0 };
            run == band
        })
    };
    let top = edge((0..y).rev().collect())? + band;
    let bottom = edge((y..h).collect())?.checked_sub(band)? + 1;
    // Less is a part of a list, not a photo.
    if bottom < top + h / 5 {
        return None;
    }
    let side = |x: &usize| {
        let (share, colour) = even(p, (top..bottom).step_by(4).map(|y| (*x, y)));
        share >= 0.985 && plain(colour)
    };
    let left = (0..w / 2).take_while(side).count();
    let right = w - (w / 2..w).rev().take_while(side).count();
    (right > left + w / 14).then(|| rect(left as f32, top as f32, (right - left) as f32, (bottom - top) as f32))
}

/// A single thing on plain ground, such as a file with its name: all that is close together at this place.
pub fn item(p: &Pixels, at: (f64, f64)) -> Option<Rect> {
    let (w, h) = (p.width as usize, p.height as usize);
    if w < 200 || h < 200 {
        return None;
    }
    let mut counts = [0usize; 32];
    for y in (h / 8..h * 7 / 8).step_by(8) {
        for x in (0..w).step_by(8) {
            counts[(light(p, x, y) >> 3) as usize] += 1;
        }
    }
    let ground = counts.iter().enumerate().max_by_key(|(_, c)| **c).map_or(0, |(i, _)| i as i32 * 8 + 4);
    let cell = (w / 100).max(3);
    let (columns, rows) = (w / cell, h / cell);
    let full: Vec<bool> = (0..rows * columns).map(|i| {
        let (left, top) = (i % columns * cell, i / columns * cell);
        (top..top + cell).step_by(2).any(|y| (left..left + cell).step_by(2).any(|x| (light(p, x, y) - ground).abs() > 26))
    }).collect();
    let (x, y) = place(p, at);
    let (x, y) = ((x / cell).min(columns - 1) as i64, (y / cell).min(rows - 1) as i64);
    let taken = |x: i64, y: i64| (0..columns as i64).contains(&x) && (0..rows as i64).contains(&y) && full[y as usize * columns + x as usize];
    let around = |across: i64, down: i64| (-down..=down).flat_map(move |dy| (-across..=across).map(move |dx| (dx, dy)));
    // The finger may be between the picture and the name.
    let start = around(4, 4).filter(|(dx, dy)| taken(x + dx, y + dy)).min_by_key(|(dx, dy)| dx * dx + dy * dy)?;
    let start = (x + start.0, y + start.1);
    let mut seen = vec![false; full.len()];
    seen[start.1 as usize * columns + start.0 as usize] = true;
    let (mut open, mut low, mut high) = (vec![start], start, start);
    while let Some((x, y)) = open.pop() {
        (low, high) = ((low.0.min(x), low.1.min(y)), (high.0.max(x), high.1.max(y)));
        // Between two things there is more room than inside of one.
        for (dx, dy) in around(3, 5) {
            let (x, y) = (x + dx, y + dy);
            if taken(x, y) && !std::mem::replace(&mut seen[y as usize * columns + x as usize], true) {
                open.push((x, y));
            }
        }
    }
    let (wide, high) = (((high.0 - low.0 + 1) as usize * cell), ((high.1 - low.1 + 1) as usize * cell));
    let fits = wide > w / 20 && high > w / 20 && wide < w * 6 / 10 && high < h * 2 / 5;
    fits.then(|| rect((low.0 as usize * cell) as f32, (low.1 as usize * cell) as f32, wide as f32, high as f32))
}

/// The blue ticks on what is selected: their middles, in shares of the width and the height. For a small picture.
pub fn ticks(p: &Pixels) -> Vec<(f64, f64)> {
    let (w, h) = (p.width as usize, p.height as usize);
    let colour = |i: usize| (p.data[i * 4 + 2], p.data[i * 4 + 1], p.data[i * 4]);
    let mut blue: Vec<bool> = (0..w * h).map(|i| {
        let (r, g, b) = colour(i);
        r < 70 && (90..=175).contains(&g) && b > 195
    }).collect();
    let size = w.min(h) as f32;
    let (mut ticks, mut open) = (Vec::new(), Vec::new());
    for first in 0..w * h {
        if !std::mem::take(&mut blue[first]) {
            continue;
        }
        open.push(first);
        let (mut count, mut low, mut high) = (0, (w, h), (0, 0));
        while let Some(i) = open.pop() {
            let (x, y) = (i % w, i / w);
            count += 1;
            (low, high) = ((low.0.min(x), low.1.min(y)), (high.0.max(x), high.1.max(y)));
            let beside = [(x > 0).then(|| i - 1), (x + 1 < w).then_some(i + 1), (y > 0).then(|| i - w), (y + 1 < h).then_some(i + w)];
            open.extend(beside.into_iter().flatten().filter(|next| std::mem::take(&mut blue[*next])));
        }
        let (wide, tall) = (high.0 + 1 - low.0, high.1 + 1 - low.1);
        let fits = |length: usize| (0.03..0.062).contains(&(length as f32 / size));
        if !fits(wide) || !fits(tall) || wide.abs_diff(tall) > 3 {
            continue;
        }
        // Round, with something white in it.
        let filled = count as f32 / (wide * tall) as f32;
        let white = (low.1..=high.1).flat_map(|y| (low.0..=high.0).map(move |x| y * w + x)).filter(|i| {
            let (r, g, b) = colour(*i);
            let (x, y) = ((i % w) as f32 - (low.0 + high.0) as f32 / 2.0, (i / w) as f32 - (low.1 + high.1) as f32 / 2.0);
            r.min(g).min(b) > 150 && x.hypot(y) < wide as f32 * 0.38
        }).count() as f32 / (wide * tall) as f32;
        if (0.5..0.8).contains(&filled) && white > 0.03 {
            ticks.push(((low.0 + high.0 + 1) as f64 / 2.0 / w as f64, (low.1 + high.1 + 1) as f64 / 2.0 / h as f64));
        }
    }
    ticks
}

/// This part of the picture.
pub fn part(p: &Pixels, r: Rect) -> Pixels {
    let limit = |v: f32, most: u32| (v.max(0.0) as u32).min(most) as usize;
    let (left, right) = (limit(r.x, p.width - 1), limit(r.right(), p.width));
    let (top, bottom) = (limit(r.y, p.height - 1), limit(r.bottom(), p.height));
    let (right, bottom) = (right.max(left + 1), bottom.max(top + 1));
    let row = |y: usize| (y * p.width as usize + left) * 4..(y * p.width as usize + right) * 4;
    let data = (top..bottom).flat_map(|y| p.data[row(y)].iter().copied()).collect();
    Pixels { width: (right - left) as u32, height: (bottom - top) as u32, data }
}
