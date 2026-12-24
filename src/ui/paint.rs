//! Shapes, text and pictures. Everything is measured in points of 1/96 inch; the target knows its scale.
use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_TYPE, DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P2020, DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
    DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P2020,
    DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::board::Pixels;
use crate::media::graphics::Graphics;
use crate::media::video::Picture;

/// The corners of Apple's rounded shapes.
pub const EXPONENT: f32 = 2.4;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn centre(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn grown(&self, by: f32) -> Rect {
        self.grown_xy(by, by)
    }

    pub fn grown_xy(&self, x: f32, y: f32) -> Rect {
        rect(self.x - x, self.y - y, self.w + 2.0 * x, self.h + 2.0 * y)
    }

    pub fn moved(&self, x: f32, y: f32) -> Rect {
        rect(self.x + x, self.y + y, self.w, self.h)
    }

    pub fn united(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        rect(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }

    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colour(pub u8, pub u8, pub u8, pub u8);

pub const fn rgb(value: u32) -> Colour {
    Colour((value >> 16) as u8, (value >> 8) as u8, value as u8, 255)
}

pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Colour {
    Colour(r, g, b, a)
}

pub const WHITE: Colour = rgb(0xFFFFFF);

impl Colour {
    pub fn alpha(self, a: u8) -> Colour {
        Colour(self.0, self.1, self.2, a)
    }

    /// So much of the way to another colour.
    pub fn mix(self, to: Colour, share: f32) -> Colour {
        let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * share.clamp(0.0, 1.0)).round() as u8;
        Colour(f(self.0, to.0), f(self.1, to.1), f(self.2, to.2), f(self.3, to.3))
    }

    fn d2d(self) -> D2D1_COLOR_F {
        let f = |v: u8| v as f32 / 255.0;
        D2D1_COLOR_F { r: f(self.0), g: f(self.1), b: f(self.2), a: f(self.3) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Centre,
    Right,
}

/// Everything that belongs to one graphics device, shared by all windows.
pub struct Kit {
    pub graphics: Graphics,
    pub dc: ID2D1DeviceContext2,
    factory: ID2D1Factory2,
    write: IDWriteFactory,
    round: ID2D1StrokeStyle,
    family: HSTRING,
    formats: RefCell<HashMap<(u32, i32), IDWriteTextFormat>>,
    shadows: RefCell<HashMap<(i32, i32, i32), ID2D1Bitmap1>>,
}

impl Kit {
    pub fn new(graphics: Graphics) -> Result<Kit> {
        unsafe {
            let factory: ID2D1Factory2 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = factory.CreateDevice(&graphics.device.cast::<IDXGIDevice>()?)?;
            let dc: ID2D1DeviceContext2 = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?.cast()?;
            // The windows are transparent, there is no room for coloured edges of letters.
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let round = factory.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES1 {
                startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 1.0, ..Default::default()
            }, None)?.cast()?;
            let mut fonts = None;
            write.GetSystemFontCollection(&mut fonts, false)?;
            let have = |name: PCWSTR| {
                let (mut index, mut found) = (0, Default::default());
                fonts.as_ref().is_some_and(|f| f.FindFamilyName(name, &mut index, &mut found).is_ok() && found.as_bool())
            };
            let family = if have(w!("Segoe UI Variable Display")) { "Segoe UI Variable Display" } else { "Segoe UI" };
            Ok(Kit {
                graphics, dc, factory, write, round, family: family.into(), formats: RefCell::default(),
                shadows: RefCell::default(),
            })
        }
    }

    fn format(&self, size: f32, weight: i32) -> IDWriteTextFormat {
        let key = ((size * 8.0).round() as u32, weight);
        self.formats.borrow_mut().entry(key).or_insert_with(|| unsafe {
            self.write.CreateTextFormat(&self.family, None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL, (key.0 as f32 / 8.0).max(1.0), w!("")).expect("a text format")
        }).clone()
    }

    /// A text of the given width, broken into lines or cut off with an ellipsis.
    pub fn layout(&self, text: &str, size: f32, weight: i32, width: f32, wrap: bool) -> IDWriteTextLayout {
        self.layout_wide(&text.encode_utf16().collect::<Vec<_>>(), size, weight, width, wrap)
    }

    pub fn layout_wide(&self, text: &[u16], size: f32, weight: i32, width: f32, wrap: bool) -> IDWriteTextLayout {
        unsafe {
            let format = self.format(size, weight);
            let layout = self.write.CreateTextLayout(text, &format, width.max(0.0), 1e6).expect("a text layout");
            let _ = layout.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_EMERGENCY_BREAK } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            if !wrap && let Ok(dots) = self.write.CreateEllipsisTrimmingSign(&format) {
                let how = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                let _ = layout.SetTrimming(&how, &dots);
            }
            layout
        }
    }

    pub fn width(&self, text: &str, size: f32, weight: i32) -> f32 {
        let mut about = DWRITE_TEXT_METRICS::default();
        let _ = unsafe { self.layout(text, size, weight, 1e6, false).GetMetrics(&mut about) };
        about.widthIncludingTrailingWhitespace
    }

    /// The height of a text in lines of the given width.
    pub fn height(&self, text: &str, size: f32, weight: i32, width: f32) -> f32 {
        let mut about = DWRITE_TEXT_METRICS::default();
        let _ = unsafe { self.layout(text, size, weight, width, true).GetMetrics(&mut about) };
        about.height
    }

    /// A picture in the memory of the graphics card. The rows are premultiplied BGRA.
    pub fn bitmap(&self, width: u32, height: u32, data: Option<&[u8]>, target: bool) -> Result<ID2D1Bitmap1> {
        let about = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0, dpiY: 96.0,
            bitmapOptions: if target { D2D1_BITMAP_OPTIONS_TARGET } else { D2D1_BITMAP_OPTIONS_NONE },
            ..Default::default()
        };
        let size = D2D_SIZE_U { width: width.max(1), height: height.max(1) };
        unsafe { self.dc.CreateBitmap(size, data.map(|d| d.as_ptr() as *const _), width * 4, &about) }
    }

    /// Draws into a new picture instead of a window. Not while a window is being drawn.
    pub fn offscreen(&self, width: u32, height: u32, scale: f32, draw: impl FnOnce(&Painter)) -> Result<ID2D1Bitmap1> {
        let bitmap = self.bitmap(width, height, None, true)?;
        unsafe {
            self.dc.SetTarget(&bitmap);
            self.dc.SetDpi(96.0 * scale, 96.0 * scale);
            self.dc.BeginDraw();
            self.dc.Clear(None);
            draw(&Painter::new(self));
            let result = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            result?;
        }
        Ok(bitmap)
    }

    /// Reads a picture back from the graphics card.
    pub fn pixels(&self, bitmap: &ID2D1Bitmap1) -> Result<Pixels> {
        unsafe {
            let D2D_SIZE_U { width, height } = bitmap.GetPixelSize();
            let about = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: bitmap.GetPixelFormat(), dpiX: 96.0, dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default()
            };
            let copy = self.dc.CreateBitmap(D2D_SIZE_U { width, height }, None, 0, &about)?;
            copy.CopyFromBitmap(None, bitmap, None)?;
            let mapped = copy.Map(D2D1_MAP_OPTIONS_READ)?;
            let row = width as usize * 4;
            let mut data = Vec::with_capacity(row * height as usize);
            for y in 0..height as usize {
                data.extend_from_slice(std::slice::from_raw_parts(mapped.bits.add(y * mapped.pitch as usize), row));
            }
            copy.Unmap()?;
            Ok(Pixels { width, height, data })
        }
    }

    fn shadow(&self, radius: i32, spread: i32, alpha: i32) -> Option<ID2D1Bitmap1> {
        let key = (radius, spread, alpha);
        if let Some(have) = self.shadows.borrow().get(&key) {
            return Some(have.clone());
        }
        let (size, data) = shade(radius as usize, spread as usize, alpha as f32);
        let bitmap = self.bitmap(size as u32, size as u32, Some(&data), false).ok()?;
        // While the window changes its size every picture needs another one.
        let mut shadows = self.shadows.borrow_mut();
        if shadows.len() > 40 {
            shadows.clear();
        }
        shadows.insert(key, bitmap.clone());
        Some(bitmap)
    }

    /// A strongly blurred copy of a picture of the phone.
    pub fn blurred(&self, picture: &Picture) -> Option<ID2D1Bitmap1> {
        let (w, h) = picture.size;
        let (sw, sh) = (48u32, (48 * h / w.max(1)).clamp(8, 200));
        let image = self.source(picture)?;
        let small = self.offscreen(sw, sh, 1.0, |p| p.picture(&image, picture, rect(0.0, 0.0, sw as f32, sh as f32))).ok()?;
        let mut pixels = self.pixels(&small).ok()?;
        for channel in 0..3 {
            let mut plane: Vec<f32> = pixels.data.iter().skip(channel).step_by(4).map(|v| *v as f32).collect();
            blur_rows(&mut plane, sw as usize, 2.2);
            for (to, from) in pixels.data.iter_mut().skip(channel).step_by(4).zip(plane) {
                *to = from as u8;
            }
        }
        self.bitmap(sw, sh, Some(&pixels.data), false).ok()
    }

    /// Makes a decoded picture ready for drawing.
    pub fn source(&self, picture: &Picture) -> Option<ID2D1ImageSource> {
        let picture = &picture.settled(&self.graphics)?;
        let surface: IDXGISurface = (*picture.texture).cast::<IDXGISurface>().ok()?;
        unsafe {
            self.dc.CreateImageSourceFromDxgi(&[Some(surface)], colours(picture),
                D2D1_IMAGE_SOURCE_FROM_DXGI_OPTIONS_NONE).ok()
        }
    }

    /// The picture in its own size, for a screenshot.
    pub fn screenshot(&self, picture: &Picture) -> Option<Pixels> {
        let (w, h) = picture.size;
        let image = self.source(picture)?;
        let whole = self.offscreen(w, h, 1.0, |p| p.picture(&image, picture, rect(0.0, 0.0, w as f32, h as f32))).ok()?;
        self.pixels(&whole).ok()
    }

    /// The same, but small and quick: enough to see what is marked there.
    pub fn glimpse(&self, picture: &Picture) -> Option<Pixels> {
        let k = 400.0 / picture.size.0.min(picture.size.1).max(1) as f32;
        let (w, h) = ((picture.size.0 as f32 * k).round(), (picture.size.1 as f32 * k).round());
        let image = self.source(picture)?;
        let whole = self.offscreen(w as u32, h as u32, 1.0, |p| p.picture(&image, picture, rect(0.0, 0.0, w, h))).ok()?;
        self.pixels(&whole).ok()
    }

    pub fn path(&self) -> Path {
        let geometry = unsafe { self.factory.CreatePathGeometry() }.expect("a path");
        let sink = unsafe { geometry.Open() }.expect("a new path");
        Path { geometry: geometry.into(), sink, open: false }
    }

    /// A shape out of the path of an SVG file, where every place is absolute.
    pub fn shape(&self, data: &str) -> ID2D1Geometry {
        let (mut path, mut rest) = (self.path(), data);
        let letter = |text: &str| text.find(|c: char| c.is_ascii_alphabetic());
        while let Some(at) = letter(rest) {
            let tail = &rest[at + 1..];
            let (part, next) = tail.split_at(letter(tail).unwrap_or(tail.len()));
            let part = part.replace('-', " -");
            let n: Vec<f32> = part.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            match (rest.as_bytes()[at], n.as_slice()) {
                (b'M', [x, y]) => _ = path.start(*x, *y),
                (b'L', [x, y]) => _ = path.line(*x, *y),
                (b'C', [a, b, c, d, x, y]) => _ = path.curve((*a, *b), (*c, *d), (*x, *y)),
                _ => _ = path.close(),
            }
            rest = next;
        }
        path.done()
    }

    /// A rounded rectangle with the soft corners used by Apple.
    pub fn squircle(&self, r: Rect, radius: f32) -> ID2D1Geometry {
        self.rounded(r, [radius; 4])
    }

    /// The same with a radius for each corner, from the upper left one on, clockwise.
    pub fn rounded(&self, r: Rect, radii: [f32; 4]) -> ID2D1Geometry {
        let [a, b, c, d] = radii.map(|radius| radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0));
        let mut path = self.path();
        if a + b + c + d <= 0.0 {
            path.start(r.x, r.y).line(r.right(), r.y).line(r.right(), r.bottom()).line(r.x, r.bottom()).close();
            return path.done();
        }
        const STEPS: usize = 16;
        let quarter: Vec<(f32, f32)> = (0..=STEPS).map(|i| {
            let a = std::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32;
            (a.cos().max(0.0).powf(2.0 / EXPONENT), a.sin().max(0.0).powf(2.0 / EXPONENT))
        }).collect();
        let corners = [(r.right() - c, r.bottom() - c, 1.0, 1.0, c), (r.x + d, r.bottom() - d, -1.0, 1.0, d),
                       (r.x + a, r.y + a, -1.0, -1.0, a), (r.right() - b, r.y + b, 1.0, -1.0, b)];
        for (n, (cx, cy, sx, sy, radius)) in corners.into_iter().enumerate() {
            for i in 0..=STEPS {
                let (x, y) = quarter[if n % 2 == 0 { i } else { STEPS - i }];
                let (x, y) = (cx + sx * x * radius, cy + sy * y * radius);
                if n == 0 && i == 0 {
                    path.start(x, y);
                } else {
                    path.line(x, y);
                }
            }
        }
        path.close();
        path.done()
    }

    /// The part of a shape inside a rectangle.
    pub fn cut(&self, shape: &ID2D1Geometry, to: Rect) -> Option<ID2D1Geometry> {
        unsafe {
            let area = self.factory.CreateRectangleGeometry(&to.d2d()).ok()?;
            let geometry = self.factory.CreatePathGeometry().ok()?;
            let sink = geometry.Open().ok()?;
            shape.CombineWithGeometry(&area, D2D1_COMBINE_MODE_INTERSECT, None, 0.1, &sink).ok()?;
            sink.Close().ok()?;
            Some(geometry.into())
        }
    }
}

/// The colours that a decoded picture is in.
pub fn colours(picture: &Picture) -> DXGI_COLOR_SPACE_TYPE {
    match (picture.matrix, picture.full_range) {
        (5 | 6, true) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
        (5 | 6, false) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
        (9 | 10, true) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P2020,
        (9 | 10, false) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P2020,
        (_, true) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
        (_, false) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    }
}

/// The shadow of a rounded square, as wide as it must be to keep its corners apart. Four times the same corner, so only
/// one of them is worked out.
fn shade(radius: usize, spread: usize, alpha: f32) -> (usize, Vec<u8>) {
    let core = 2 * (radius + spread) + 1;
    let size = core + 2 * spread;
    let half = size.div_ceil(2);
    let sigma = spread as f32 / 2.6;
    let reach = ((sigma * 3.0) as usize).max(1);
    let mut kernel: Vec<f32> = (0..=2 * reach).map(|i| (-(i as f32 - reach as f32).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    // The distance from the straight edge tells how much of the corner is left.
    let r = radius as f32;
    let corner: Vec<Option<f32>> = (0..half).map(|i| {
        let at = i as f32 + 0.5 - spread as f32;
        (at > 0.0).then(|| ((r - at) / r.max(1.0)).max(0.0).powf(EXPONENT))
    }).collect();
    // Beyond the outer edge there is nothing, beyond the middle the other half.
    let mirror = |i: isize| (i >= 0).then(|| (i as usize).min(size - 1 - i as usize));
    let add = |to: &mut [f32], from: &[f32], share: f32| to.iter_mut().zip(from).for_each(|(to, from)| *to += share * from);
    let mut across = vec![0f32; half * half];
    let mut line = vec![0f32; half + 2 * reach];
    for (y, to) in across.chunks_exact_mut(half).enumerate() {
        for (i, v) in line.iter_mut().enumerate() {
            let x = mirror(i as isize - reach as isize).and_then(|x| corner[x]);
            *v = if x.zip(corner[y]).is_some_and(|(x, y)| x + y <= 1.0) { alpha } else { 0.0 };
        }
        kernel.iter().enumerate().for_each(|(n, k)| add(to, &line[n..n + half], *k));
    }
    let mut quarter = vec![0f32; half * half];
    for (y, to) in quarter.chunks_exact_mut(half).enumerate() {
        for (n, k) in kernel.iter().enumerate() {
            if let Some(from) = mirror((y + n) as isize - reach as isize) {
                add(to, &across[from * half..(from + 1) * half], *k);
            }
        }
    }
    let mut data = vec![0u8; size * size * 4];
    for (i, pixel) in data.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % size, i / size);
        pixel[3] = quarter[y.min(size - 1 - y) * half + x.min(size - 1 - x)] as u8;
    }
    (size, data)
}

/// Gaussian blur in both directions; the edge goes on outside.
fn blur_rows(plane: &mut [f32], width: usize, sigma: f32) {
    let n = ((sigma * 3.0) as isize).max(1);
    let mut kernel: Vec<f32> = (-n..=n).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    let height = plane.len() / width;
    for (count, length, step, next) in [(height, width, 1, width), (width, height, width, 1)] {
        for line in 0..count {
            let start = line * next;
            let old: Vec<f32> = (0..length).map(|i| plane[start + i * step]).collect();
            for i in 0..length {
                plane[start + i * step] = kernel.iter().zip(-n..).map(|(k, d)| {
                    k * old[(i as isize + d).clamp(0, length as isize - 1) as usize]
                }).sum();
            }
        }
    }
}

/// A shape made of lines and curves.
pub struct Path {
    geometry: ID2D1Geometry,
    sink: ID2D1GeometrySink,
    open: bool,
}

const fn at(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

impl Path {
    pub fn start(&mut self, x: f32, y: f32) -> &mut Self {
        self.end();
        unsafe { self.sink.BeginFigure(at(x, y), D2D1_FIGURE_BEGIN_FILLED) };
        self.open = true;
        self
    }

    pub fn line(&mut self, x: f32, y: f32) -> &mut Self {
        unsafe { self.sink.AddLine(at(x, y)) };
        self
    }

    pub fn curve(&mut self, a: (f32, f32), b: (f32, f32), to: (f32, f32)) -> &mut Self {
        let part = D2D1_BEZIER_SEGMENT { point1: at(a.0, a.1), point2: at(b.0, b.1), point3: at(to.0, to.1) };
        unsafe { self.sink.AddBezier(&part) };
        self
    }

    /// A new line along a circle, in degrees against the clock from three o'clock.
    pub fn arc(&mut self, (cx, cy): (f32, f32), radius: f32, from: f32, span: f32) -> &mut Self {
        const STEPS: usize = 40;
        for i in 0..=STEPS {
            let a = (from + span * i as f32 / STEPS as f32).to_radians();
            let (x, y) = (cx + radius * a.cos(), cy - radius * a.sin());
            if i == 0 {
                self.start(x, y);
            } else {
                self.line(x, y);
            }
        }
        self
    }

    fn end(&mut self) {
        if std::mem::take(&mut self.open) {
            unsafe { self.sink.EndFigure(D2D1_FIGURE_END_OPEN) };
        }
    }

    pub fn close(&mut self) -> &mut Self {
        if std::mem::take(&mut self.open) {
            unsafe { self.sink.EndFigure(D2D1_FIGURE_END_CLOSED) };
        }
        self
    }

    pub fn done(mut self) -> ID2D1Geometry {
        self.end();
        let _ = unsafe { self.sink.Close() };
        self.geometry
    }
}

/// Draws into the current target.
pub struct Painter<'a> {
    pub kit: &'a Kit,
    dc: &'a ID2D1DeviceContext2,
    brush: ID2D1SolidColorBrush,
}

impl<'a> Painter<'a> {
    pub fn new(kit: &'a Kit) -> Self {
        let brush = unsafe { kit.dc.CreateSolidColorBrush(&WHITE.d2d(), None) }.expect("a brush");
        unsafe { kit.dc.SetTransform(&Matrix3x2::identity()) };
        Painter { kit, dc: &kit.dc, brush }
    }

    fn ink(&self, colour: Colour) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&colour.d2d()) };
        &self.brush
    }

    pub fn fill(&self, shape: &ID2D1Geometry, colour: Colour) {
        unsafe { self.dc.FillGeometry(shape, self.ink(colour), None) };
    }

    pub fn stroke(&self, shape: &ID2D1Geometry, colour: Colour, width: f32) {
        unsafe { self.dc.DrawGeometry(shape, self.ink(colour), width, &self.kit.round) };
    }

    pub fn block(&self, r: Rect, colour: Colour) {
        unsafe { self.dc.FillRectangle(&r.d2d(), self.ink(colour)) };
    }

    /// The outline of a rectangle, with sharp corners.
    pub fn frame(&self, r: Rect, colour: Colour, width: f32) {
        unsafe { self.dc.DrawRectangle(&r.d2d(), self.ink(colour), width, None) };
    }

    pub fn round(&self, r: Rect, radius: f32, colour: Colour) {
        let shape = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.dc.FillRoundedRectangle(&shape, self.ink(colour)) };
    }

    pub fn round_line(&self, r: Rect, radius: f32, colour: Colour, width: f32) {
        let shape = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.dc.DrawRoundedRectangle(&shape, self.ink(colour), width, None) };
    }

    pub fn dot(&self, (x, y): (f32, f32), radius: f32, colour: Colour) {
        self.oval((x, y), radius, radius, colour);
    }

    pub fn oval(&self, (x, y): (f32, f32), rx: f32, ry: f32, colour: Colour) {
        let shape = D2D1_ELLIPSE { point: at(x, y), radiusX: rx, radiusY: ry };
        unsafe { self.dc.FillEllipse(&shape, self.ink(colour)) };
    }

    pub fn ring(&self, (x, y): (f32, f32), radius: f32, colour: Colour, width: f32) {
        let shape = D2D1_ELLIPSE { point: at(x, y), radiusX: radius, radiusY: radius };
        unsafe { self.dc.DrawEllipse(&shape, self.ink(colour), width, None) };
    }

    pub fn line(&self, from: (f32, f32), to: (f32, f32), colour: Colour, width: f32, round: bool) {
        let style = round.then_some(&self.kit.round);
        unsafe { self.dc.DrawLine(at(from.0, from.1), at(to.0, to.1), self.ink(colour), width, style) };
    }

    /// Colours along the shorter side of a rounded rectangle.
    pub fn metal(&self, r: Rect, radius: f32, stops: &[(f32, Colour)]) {
        let end = if r.h > r.w { at(r.x, r.bottom()) } else { at(r.right(), r.y) };
        if let Ok(brush) = self.gradient(at(r.x, r.y), end, stops) {
            let shape = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            unsafe { self.dc.FillRoundedRectangle(&shape, &brush) };
        }
    }

    /// Fills a shape with colours from the upper to the lower edge of the rectangle.
    pub fn fade(&self, shape: &ID2D1Geometry, r: Rect, stops: &[(f32, Colour)]) {
        if let Ok(brush) = self.gradient(at(r.x, r.y), at(r.x, r.bottom()), stops) {
            unsafe { self.dc.FillGeometry(shape, &brush, None) };
        }
    }

    fn gradient(&self, from: Vector2, to: Vector2, stops: &[(f32, Colour)]) -> Result<ID2D1LinearGradientBrush> {
        let stops: Vec<_> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: c.d2d() }).collect();
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: from, endPoint: to };
        unsafe {
            let stops = self.dc.cast::<ID2D1RenderTarget>()?
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            self.dc.CreateLinearGradientBrush(&line, None, &stops)
        }
    }

    /// One line in the middle of the height, cut off with an ellipsis when it is too long.
    pub fn text(&self, r: Rect, text: &str, size: f32, weight: i32, colour: Colour, align: Align) {
        let layout = self.kit.layout(text, size, weight, r.w, false);
        unsafe {
            let _ = layout.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Centre => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = layout.SetMaxHeight(r.h);
            let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
        self.layout((r.x, r.y), &layout, colour);
    }

    /// As many lines as the text needs, at most `lines`. Returns the height.
    #[allow(clippy::too_many_arguments)]
    pub fn lines(&self, r: Rect, text: &str, size: f32, weight: i32, colour: Colour, align: Align, lines: u32) -> f32 {
        let layout = self.kit.layout(text, size, weight, r.w, true);
        unsafe {
            let _ = layout.SetTextAlignment(if align == Align::Centre { DWRITE_TEXT_ALIGNMENT_CENTER } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            let mut about = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut about);
            let mut height = about.height;
            if about.lineCount > lines {
                height = about.height / about.lineCount as f32 * lines as f32;
                let _ = layout.SetMaxHeight(height);
                if let Ok(dots) = self.kit.write.CreateEllipsisTrimmingSign(&self.kit.format(size, weight)) {
                    let how = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                    let _ = layout.SetTrimming(&how, &dots);
                }
            }
            self.layout((r.x, r.y), &layout, colour);
            height
        }
    }

    pub fn layout(&self, (x, y): (f32, f32), layout: &IDWriteTextLayout, colour: Colour) {
        unsafe { self.dc.DrawTextLayout(at(x, y), layout, self.ink(colour), D2D1_DRAW_TEXT_OPTIONS_CLIP) };
    }

    /// The shadow around a body that is drawn afterwards.
    pub fn shadow(&self, body: Rect, radius: f32, spread: f32, alpha: i32, dy: f32) {
        let (radius, spread) = (radius.round(), spread.round());
        let Some(tile) = self.kit.shadow(radius as i32, spread as i32, alpha) else { return };
        let edge = 2.0 * spread + radius;
        let r = body.grown(spread).moved(0.0, dy);
        let (ex, ey) = (edge.min(r.w / 2.0), edge.min(r.h / 2.0));
        let n = unsafe { tile.GetPixelSize() }.width as f32;
        let (xs, ys) = ([r.x, r.x + ex, r.right() - ex, r.right()], [r.y, r.y + ey, r.bottom() - ey, r.bottom()]);
        let (us, vs) = ([0.0, ex, n - ex, n], [0.0, ey, n - ey, n]);
        unsafe {
            // Neighbouring parts must meet without a seam.
            self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            for (i, j) in (0..9).map(|i| (i % 3, i / 3)).filter(|p| *p != (1, 1)) {
                let to = D2D_RECT_F { left: xs[i], top: ys[j], right: xs[i + 1], bottom: ys[j + 1] };
                let from = D2D_RECT_F { left: us[i], top: vs[j], right: us[i + 1], bottom: vs[j + 1] };
                self.dc.DrawBitmap(&tile, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, Some(&from), None);
            }
            self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
    }

    pub fn bitmap(&self, bitmap: &ID2D1Bitmap1, r: Rect, opacity: f32) {
        unsafe {
            self.dc.DrawBitmap(bitmap, Some(&r.d2d()), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None)
        };
    }

    /// The screen of the phone, turned upright and fitted into the rectangle.
    pub fn picture(&self, image: &ID2D1ImageSource, picture: &Picture, r: Rect) {
        let (cw, ch) = (picture.crop.0 as f32, picture.crop.1 as f32);
        let (dw, dh) = if picture.rotation % 180 == 0 { (r.w, r.h) } else { (r.h, r.w) };
        let (cx, cy) = r.centre();
        let move_by = |x: f32, y: f32| Matrix3x2::translation(x, y);
        let place = move_by(-cw / 2.0, -ch / 2.0) * Matrix3x2::scale(dw / cw, dh / ch)
            * Matrix3x2::rotation(picture.rotation as f32) * move_by(cx, cy);
        unsafe {
            let mut before = Matrix3x2::identity();
            self.dc.GetTransform(&mut before);
            self.dc.SetTransform(&(place * before));
            let from = D2D_RECT_F { left: 0.0, top: 0.0, right: cw, bottom: ch };
            self.dc.DrawImage(image, None, Some(&from), D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                D2D1_COMPOSITE_MODE_SOURCE_OVER);
            self.dc.SetTransform(&before);
        }
    }

    /// Draws everything of the closure within a shape and with an opacity.
    pub fn within(&self, shape: Option<&ID2D1Geometry>, opacity: f32, draw: impl FnOnce()) {
        let whole = D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 };
        let about = D2D1_LAYER_PARAMETERS1 {
            contentBounds: whole, geometricMask: std::mem::ManuallyDrop::new(shape.cloned()),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2::identity(), opacity,
            opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        unsafe {
            self.dc.PushLayer(&about, None);
            draw();
            self.dc.PopLayer();
            drop(std::mem::ManuallyDrop::into_inner(about.geometricMask));
        }
    }

    /// Draws the closure within a rectangle.
    pub fn clipped(&self, r: Rect, draw: impl FnOnce()) {
        unsafe {
            self.dc.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            draw();
            self.dc.PopAxisAlignedClip();
        }
    }

    /// Draws the closure larger or smaller around a point.
    pub fn sized(&self, (x, y): (f32, f32), k: f32, draw: impl FnOnce()) {
        if k == 1.0 { draw() } else { self.at(x * (1.0 - k), y * (1.0 - k), (k, k), draw) }
    }

    /// How a picture that is not turned gets into the rectangle: its size there and the way.
    fn turned(rotation: i32, r: Rect) -> (f32, f32, Matrix3x2) {
        let (w, h) = if rotation % 180 == 0 { (r.w, r.h) } else { (r.h, r.w) };
        let (cx, cy) = r.centre();
        // Exact quarters, so that every pixel stays one.
        let (sin, cos) = [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][(rotation.rem_euclid(360) / 90) as usize];
        let turn = Matrix3x2 { M11: cos, M12: sin, M21: -sin, M22: cos, M31: 0.0, M32: 0.0 };
        (w, h, Matrix3x2::translation(-w / 2.0, -h / 2.0) * turn * Matrix3x2::translation(cx, cy))
    }

    /// A picture in nearly the right size, while the window changes its shape.
    pub fn fitted(&self, image: &ID2D1Bitmap1, rotation: i32, r: Rect) {
        let (w, h, place) = Self::turned(rotation, r);
        unsafe {
            let mut before = Matrix3x2::identity();
            self.dc.GetTransform(&mut before);
            self.dc.SetTransform(&(place * before));
            self.bitmap(image, rect(0.0, 0.0, w, h), 1.0);
            self.dc.SetTransform(&before);
        }
    }

    /// Nothing is left in the rectangle, which lies on whole pixels.
    pub fn wipe(&self, r: Rect) {
        self.clipped(r, || unsafe { self.dc.Clear(None) });
    }

    /// A picture that has its size already, turned upright and cut to the shape.
    pub fn ready(&self, image: &ID2D1Bitmap1, rotation: i32, r: Rect, shape: Option<&ID2D1Geometry>) {
        let (w, h, place) = Self::turned(rotation, r);
        unsafe {
            if let Some(shape) = shape {
                let D2D_SIZE_U { width, height } = image.GetPixelSize();
                let place = Matrix3x2::scale(w / width as f32, h / height as f32) * place;
                let about = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                };
                let look = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: place };
                if let Ok(brush) = self.dc.CreateBitmapBrush(image, Some(&about), Some(&look)) {
                    self.dc.FillGeometry(shape, &brush, None);
                }
                return;
            }
            let mut before = Matrix3x2::identity();
            self.dc.GetTransform(&mut before);
            self.dc.SetTransform(&(place * before));
            let to = D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h };
            self.dc.DrawBitmap(image, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            self.dc.SetTransform(&before);
        }
    }

    /// Puts a part of the window back, which was drawn before in the same place, pixel by pixel.
    pub fn copy(&self, window: &ID2D1Bitmap1, r: Rect, scale: f32) {
        let from = D2D_RECT_F { left: r.x * scale, top: r.y * scale, right: r.right() * scale, bottom: r.bottom() * scale };
        unsafe {
            self.dc.DrawBitmap(window, Some(&r.d2d()), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&from), None);
        }
    }

    /// Draws the closure moved and scaled.
    pub fn at(&self, x: f32, y: f32, scale: (f32, f32), draw: impl FnOnce()) {
        unsafe {
            let mut before = Matrix3x2::identity();
            self.dc.GetTransform(&mut before);
            self.dc.SetTransform(&(Matrix3x2::scale(scale.0, scale.1) * Matrix3x2::translation(x, y) * before));
            draw();
            self.dc.SetTransform(&before);
        }
    }
}
