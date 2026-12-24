//! Decodes the screen of the iPhone on its own thread. The newest picture waits for the window in a texture.
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::core::Interface;

use super::ffmpeg::{self, Decoder, Held};
use super::graphics::Graphics;
use super::record::Tap;
use crate::net::stream::{Display, Feed};

/// One picture of the phone's screen.
#[derive(Clone)]
pub struct Picture {
    pub texture: Arc<ID3D11Texture2D>,
    /// The part of the texture with the picture, from its top left corner.
    pub crop: (u32, u32),
    /// Clockwise, 0 to 270: how to turn it upright.
    pub rotation: i32,
    /// The size of the screen as it is held now.
    pub size: (u32, u32),
    /// Black is 0 instead of 16.
    pub full_range: bool,
    pub matrix: i32,
    /// When the texture belongs to the decoder.
    pub loan: Option<Loan>,
}

/// A picture that is read where the decoder has put it.
#[derive(Clone)]
pub struct Loan {
    /// Its number among the pictures in the texture.
    pub slice: u32,
    /// The size of the picture with what fills it up to whole pairs. The texture may be larger.
    pub whole: (u32, u32),
    _held: Arc<(Held, Arc<()>)>,
}

impl Picture {
    /// The same picture in a texture of its own, for everything that cannot read the one of the decoder.
    pub fn settled(&self, graphics: &Graphics) -> Option<Picture> {
        let Some(loan) = &self.loan else { return Some(self.clone()) };
        let texture = create(graphics, loan.whole, DXGI_FORMAT_NV12, false)?;
        copy(graphics, &texture, &self.texture, loan.slice, loan.whole);
        Some(Picture { texture: Arc::new(texture), loan: None, ..self.clone() })
    }

    pub fn turn(&mut self, angle: i32) {
        self.rotation = (self.rotation + angle).rem_euclid(360);
        if angle % 180 != 0 {
            self.size = (self.size.1, self.size.0);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Checking,
    Card,
    /// The card could not do it.
    Reserve,
    Processor,
}

struct Shared {
    latest: Mutex<Option<Picture>>,
    mode: AtomicU8,
    failures: AtomicU32,
    card: AtomicBool,
    /// How far the user has turned the picture, for an app that lies on its side while the phone does not say so.
    turned: AtomicI32,
    /// Where the pictures go besides, while a film is made.
    tap: Mutex<Option<Tap>>,
    /// The window is minimized, so nobody needs the pictures.
    asleep: AtomicBool,
    /// Pictures may be lent.
    direct: AtomicBool,
}

pub struct Player {
    shared: Arc<Shared>,
    /// Set when a complete picture is needed; the connection takes it back.
    pub want_key: Arc<AtomicBool>,
}

impl Player {
    /// Decodes what comes through the channel until its other end is gone. The callback says that there is a new
    /// picture; it comes from another thread.
    pub fn start(graphics: Graphics, card: bool, ready: impl Fn() + Send + 'static) -> (Player, SyncSender<Feed>) {
        let (feed, input) = sync_channel(90);
        let shared = Arc::new(Shared {
            latest: Mutex::default(), mode: AtomicU8::new(0), failures: AtomicU32::new(0),
            card: AtomicBool::new(card), turned: AtomicI32::new(0), tap: Mutex::default(),
            asleep: AtomicBool::new(false), direct: AtomicBool::new(graphics.direct),
        });
        let want_key = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            graphics, shared: shared.clone(), want_key: want_key.clone(), ready: Box::new(ready), description: None,
            decoder: None, on_card: false, display: Display::default(), upright: 0, pool: Vec::new(), corner: None, whole: None,
            good: 0, stumbles: 0, packed: Vec::new(), missed: None, lends: false, lent: Arc::default(),
        };
        let _ = std::thread::Builder::new().name("video".into()).spawn(move || worker.run(input));
        (Player { shared, want_key }, feed)
    }

    pub fn tap(&self, tap: Option<Tap>) {
        *self.shared.tap.lock().unwrap() = tap;
    }

    /// While the window is minimized the pictures are only decoded, because each one builds upon those before. The
    /// newest one comes as soon as the window is back.
    pub fn sleep(&self, on: bool) {
        self.shared.asleep.store(on, Relaxed);
    }

    /// The window has found that a lent picture is not the same as its copy.
    pub fn stop_lending(&self) {
        self.shared.direct.store(false, Relaxed);
    }

    /// Turns every picture from now on by another quarter.
    pub fn turn(&self) {
        self.shared.turned.fetch_add(90, Relaxed);
    }

    /// The newest picture, once.
    pub fn take(&self) -> Option<Picture> {
        self.shared.latest.lock().unwrap().take()
    }

    pub fn mode(&self) -> Mode {
        [Mode::Checking, Mode::Card, Mode::Reserve, Mode::Processor][self.shared.mode.load(Relaxed) as usize % 4]
    }

    /// Nothing can be decoded for a long time.
    pub fn broken(&self) -> bool {
        self.shared.failures.load(Relaxed) > 12
    }
}

struct Worker {
    graphics: Graphics,
    shared: Arc<Shared>,
    want_key: Arc<AtomicBool>,
    ready: Box<dyn Fn() + Send>,
    description: Option<Vec<u8>>,
    decoder: Option<Decoder>,
    on_card: bool,
    display: Display,
    /// How the phone was held for the last picture.
    upright: i32,
    /// Textures that may be used again when the window is done with them.
    pool: Vec<Arc<ID3D11Texture2D>>,
    corner: Option<ID3D11Texture2D>,
    whole: Option<ID3D11Texture2D>,
    /// Pictures from the card since something went wrong the last time, and how often that was.
    good: u32,
    stumbles: u32,
    /// The memory for a picture from the processor.
    packed: Vec<u8>,
    /// The newest picture that nobody has seen.
    missed: Option<Held>,
    /// The pictures of this decoder can be read where they are, and as many of them are away as this has owners besides.
    lends: bool,
    lent: Arc<()>,
}

/// What came out of the decoder for one packet.
enum Shown {
    Nothing,
    Picture(Arc<ID3D11Texture2D>, u32, u32, (u32, u32), Option<Loan>),
    /// Decoded, but nobody looks.
    Unseen,
    Failed,
}

impl Worker {
    fn run(mut self, input: Receiver<Feed>) {
        loop {
            let item = if self.missed.is_none() { input.recv().map_err(|_| RecvTimeoutError::Disconnected) }
                else { input.recv_timeout(Duration::from_millis(30)) };
            // On a screen that stands still no other picture may come.
            if !self.shared.asleep.load(Relaxed)
                && let Some(Shown::Picture(texture, w, h, crop, loan)) = self.missed.take().and_then(|held| self.keep(held))
            {
                self.show(texture, w, h, crop, loan);
            }
            let item = match item {
                Ok(item) => item,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            match item {
                Feed::Description(description) => {
                    self.description = Some(description);
                    self.decoder = None;
                }
                Feed::Display(display) => self.display = display,
                Feed::Picture { key, reset, data } => {
                    if self.decoder.is_none() && !key {
                        self.want_key.store(true, Relaxed);
                        continue;
                    }
                    if reset && let Some(decoder) = &mut self.decoder {
                        decoder.reset();
                    }
                    if !self.picture(key, &data) {
                        self.decoder = None;
                        self.shared.failures.fetch_add(1, Relaxed);
                        self.want_key.store(true, Relaxed);
                    }
                }
            }
        }
    }

    fn set(&self, mode: Mode) {
        if self.shared.mode.swap(mode as u8, Relaxed) != mode as u8 && mode != Mode::Checking {
            crate::log!("video", "decoded by: {mode:?}");
        }
    }

    fn open(&mut self) -> bool {
        let Some(description) = &self.description else { return false };
        if self.shared.card.load(Relaxed) && self.graphics.video {
            self.set(Mode::Checking);
            self.on_card = true;
            self.lends = self.shared.direct.load(Relaxed);
            self.decoder = Decoder::hevc(description, Some((&self.graphics.device, self.lends))).ok();
            if self.decoder.is_some() {
                return true;
            }
            self.give_up_card();
        }
        (self.on_card, self.lends) = (false, false);
        if self.shared.mode.load(Relaxed) != Mode::Reserve as u8 {
            self.set(Mode::Processor);
        }
        self.decoder = Decoder::hevc(description, None).ok();
        self.decoder.is_some()
    }

    fn give_up_card(&self) {
        crate::log!("video", "the graphics card cannot decode, using the processor");
        self.shared.card.store(false, Relaxed);
        self.set(Mode::Reserve);
    }

    /// False when the decoder has to start anew with a complete picture.
    fn picture(&mut self, key: bool, data: &[u8]) -> bool {
        if self.decoder.is_none() && !self.open() {
            return false;
        }
        match self.decode(data) {
            shown @ (Shown::Picture(..) | Shown::Unseen) => {
                self.shared.failures.store(0, Relaxed);
                if self.on_card {
                    self.set(Mode::Card);
                    self.good += 1;
                }
                if let Shown::Picture(texture, w, h, crop, loan) = shown {
                    self.show(texture, w, h, crop, loan);
                }
                true
            }
            Shown::Nothing if !key => true,
            _ if self.on_card => {
                self.decoder = None;
                // A card that has worked so far lost a packet or got a screen of another size. It may go on: the
                // processor would need far more power for the same.
                if self.good == 0 && self.lends {
                    // Perhaps the driver only refuses to lend.
                    crate::log!("video", "the pictures are copied");
                    self.shared.direct.store(false, Relaxed);
                } else {
                    self.stumbles = if self.good > 600 { 1 } else { self.stumbles + 1 };
                    if std::mem::take(&mut self.good) == 0 && self.stumbles == 1 || self.stumbles > 4 {
                        self.give_up_card();
                    }
                }
                // A decoder can begin with this picture only if it is complete.
                key && self.open() && match self.decode(data) {
                    Shown::Picture(texture, w, h, crop, loan) => {
                        self.show(texture, w, h, crop, loan);
                        true
                    }
                    Shown::Unseen => true,
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn decode(&mut self, data: &[u8]) -> Shown {
        let Some(mut decoder) = self.decoder.take() else { return Shown::Failed };
        let (mut shown, mut failed) = (Shown::Nothing, false);
        let result = decoder.hold(data, |held| {
            // A film needs every picture.
            if self.shared.asleep.load(Relaxed) && self.shared.tap.lock().unwrap().is_none() {
                (self.missed, shown) = (Some(held), Shown::Unseen);
                return;
            }
            self.missed = None;
            match self.keep(held) {
                Some(picture) => shown = picture,
                None => failed = true,
            }
        });
        self.decoder = Some(decoder);
        if result.is_err() || failed { Shown::Failed } else { shown }
    }

    /// Lends the frame to the window, or copies it out of the decoder, which needs its own memory again.
    fn keep(&mut self, frame: Held) -> Option<Shown> {
        let (w, h) = (frame.width as u32, frame.height as u32);
        if !(64..=8192).contains(&w) || !(64..=8192).contains(&h) {
            return None;
        }
        let even = ((w + 1) & !1, (h + 1) & !1);
        let (vw, vh) = self.visible(w, h);
        if self.on_card {
            if frame.format != ffmpeg::D3D11 {
                return None;
            }
            let raw = frame.data[0] as *mut std::ffi::c_void;
            let source = unsafe { ID3D11Texture2D::from_raw_borrowed(&raw) }?;
            let mut about = D3D11_TEXTURE2D_DESC::default();
            unsafe { source.GetDesc(&mut about) };
            let slice = frame.data[1] as usize as u32;
            // The encoder of a film may hold many, so it gets copies.
            if self.lends && about.Format == DXGI_FORMAT_NV12 && about.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0
                && self.shared.direct.load(Relaxed) && Arc::strong_count(&self.lent) <= ffmpeg::LENT && self.shared.tap.lock().unwrap().is_none()
            {
                let source = Arc::new(source.clone());
                let crop = self.look_on_card(&source, slice, even, vw, vh);
                let loan = Loan { slice, whole: even, _held: Arc::new((frame, self.lent.clone())) };
                return Some(Shown::Picture(source, vw, vh, crop, Some(loan)));
            }
            let target = self.texture(even, about.Format)?;
            copy(&self.graphics, &target, source, slice, even);
            let crop = if about.Format == DXGI_FORMAT_NV12 { self.look_on_card(&target, 0, even, vw, vh) } else { (vw, vh) };
            return Some(Shown::Picture(target, vw, vh, crop, None));
        }
        if frame.format != ffmpeg::YUV420P && frame.format != ffmpeg::YUVJ420P {
            return None;
        }
        if frame.linesize[..3].iter().zip([w, w.div_ceil(2), w.div_ceil(2)]).any(|(have, need)| *have < need as i32) {
            return None;
        }
        let plane = |i: usize, rows: u32| unsafe {
            std::slice::from_raw_parts(frame.data[i], frame.linesize[i] as usize * rows as usize)
        };
        let (y, u, v) = (plane(0, h), plane(1, h.div_ceil(2)), plane(2, h.div_ceil(2)));
        let mut packed = std::mem::take(&mut self.packed);
        packed.resize((even.0 * even.1 * 3 / 2) as usize, 0);
        let wide = even.0 as usize;
        for (to, from) in packed.chunks_mut(wide).zip(y.chunks(frame.linesize[0] as usize)) {
            to[..w as usize].copy_from_slice(&from[..w as usize]);
        }
        let colours = &mut packed[wide * even.1 as usize..];
        for (to, (u, v)) in colours.chunks_mut(wide)
            .zip(u.chunks(frame.linesize[1] as usize).zip(v.chunks(frame.linesize[2] as usize))) {
            for (pair, (u, v)) in to.chunks_exact_mut(2).zip(u.iter().zip(v)) {
                pair.copy_from_slice(&[*u, *v]);
            }
        }
        let target = self.texture(even, DXGI_FORMAT_NV12)?;
        unsafe {
            self.graphics.context.UpdateSubresource(&*target, 0, None, packed.as_ptr() as *const _, even.0,
                packed.len() as u32);
        }
        self.packed = packed;
        Some(Shown::Picture(target, vw, vh, active_area(y, frame.linesize[0] as usize, vw, vh), None))
    }

    /// The size without the rows and columns that only fill up the last blocks.
    fn visible(&self, w: u32, h: u32) -> (u32, u32) {
        match self.display.size {
            Some((dw, dh)) if (w > h) == (dw > dh) && (0..64).contains(&(w as i64 - dw as i64))
                && (0..64).contains(&(h as i64 - dh as i64)) => (dw, dh),
            _ => (w, h),
        }
    }

    fn texture(&mut self, size: (u32, u32), format: DXGI_FORMAT) -> Option<Arc<ID3D11Texture2D>> {
        self.pool.retain(|texture| {
            let mut about = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut about) };
            (about.Width, about.Height, about.Format) == (size.0, size.1, format)
        });
        if let Some(free) = self.pool.iter().find(|texture| Arc::strong_count(texture) == 1) {
            return Some(free.clone());
        }
        let new = Arc::new(create(&self.graphics, size, format, false)?);
        if self.pool.len() < 5 {
            self.pool.push(new.clone());
        }
        Some(new)
    }

    /// Finds a picture that is smaller than its frame. One corner tells almost always that there is none, so the
    /// whole frame rarely has to leave the graphics card.
    fn look_on_card(&mut self, source: &ID3D11Texture2D, slice: u32, size: (u32, u32), w: u32, h: u32) -> (u32, u32) {
        if self.corner.is_none() {
            self.corner = create(&self.graphics, (2, 2), DXGI_FORMAT_NV12, true);
        }
        let Some(corner) = &self.corner else { return (w, h) };
        let (x, y) = ((w - 2) & !1, (h - 2) & !1);
        let area = D3D11_BOX { left: x, top: y, front: 0, right: x + 2, bottom: y + 2, back: 1 };
        unsafe { self.graphics.context.CopySubresourceRegion(corner, 0, 0, 0, 0, source, slice, Some(&area)) };
        if !self.read(corner, |luma, _| (121..=134).contains(&luma[0])).unwrap_or(false) {
            return (w, h);
        }
        let mut have = D3D11_TEXTURE2D_DESC::default();
        if let Some(whole) = &self.whole {
            unsafe { whole.GetDesc(&mut have) };
        }
        if (have.Width, have.Height) != size {
            self.whole = create(&self.graphics, size, DXGI_FORMAT_NV12, true);
        }
        let Some(whole) = &self.whole else { return (w, h) };
        copy(&self.graphics, whole, source, slice, size);
        self.read(whole, |luma, stride| active_area(luma, stride, w, h)).unwrap_or((w, h))
    }

    /// Reads the brightness of a texture. Waits without holding up the window, which draws with the same device.
    fn read<T>(&self, texture: &ID3D11Texture2D, look: impl Fn(&[u8], usize) -> T) -> Option<T> {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut about) };
        let limit = Instant::now() + Duration::from_millis(100);
        loop {
            let mut mapped = Default::default();
            let flags = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
            match unsafe { self.graphics.context.Map(texture, 0, D3D11_MAP_READ, flags, Some(&mut mapped)) } {
                Ok(()) => {
                    let stride = mapped.RowPitch as usize;
                    let luma = unsafe {
                        std::slice::from_raw_parts(mapped.pData as *const u8, stride * about.Height as usize)
                    };
                    let result = look(luma, stride);
                    unsafe { self.graphics.context.Unmap(texture, 0) };
                    return Some(result);
                }
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING && Instant::now() < limit => {
                    std::thread::sleep(Duration::from_micros(300));
                }
                Err(_) => return None,
            }
        }
    }

    fn show(&mut self, texture: Arc<ID3D11Texture2D>, w: u32, h: u32, crop: (u32, u32), loan: Option<Loan>) {
        let rotation = match self.display.rotation {
            // The stream itself may already be turned.
            Some(rotation) if self.display.size.is_none_or(|(dw, dh)| (w > h) == (dw > dh)) => rotation,
            _ => 0,
        };
        let (full_range, matrix) = self.decoder.as_ref().map_or((false, 2), Decoder::colour);
        let mut picture = Picture {
            texture, crop, rotation, size: if rotation % 180 == 0 { (w, h) } else { (h, w) }, full_range, matrix, loan,
        };
        if self.upright != rotation {
            // The phone tells it now by itself.
            self.upright = rotation;
            self.shared.turned.store(0, Relaxed);
        }
        picture.turn(self.shared.turned.load(Relaxed) % 360);
        // The film may have begun after the picture was lent.
        if let Some(tap) = &*self.shared.tap.lock().unwrap() && let Some(own) = picture.settled(&self.graphics) {
            tap.picture(&own);
        }
        *self.shared.latest.lock().unwrap() = Some(picture);
        (self.ready)();
    }
}

fn create(graphics: &Graphics, (width, height): (u32, u32), format: DXGI_FORMAT, readable: bool) -> Option<ID3D11Texture2D> {
    let mut about = D3D11_TEXTURE2D_DESC {
        Width: width, Height: height, MipLevels: 1, ArraySize: 1, Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if readable { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        // The second one is only for a film: the card reads such pictures only with it.
        BindFlags: if readable { 0 } else { (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32 },
        CPUAccessFlags: if readable { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        MiscFlags: 0,
    };
    let mut texture = None;
    if unsafe { graphics.device.CreateTexture2D(&about, None, Some(&mut texture)) }.is_err() && !readable {
        about.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
        unsafe { graphics.device.CreateTexture2D(&about, None, Some(&mut texture)) }.ok()?;
    }
    texture
}

/// One picture out of a texture that may hold several.
fn copy(graphics: &Graphics, to: &ID3D11Texture2D, from: &ID3D11Texture2D, slice: u32, (width, height): (u32, u32)) {
    let area = D3D11_BOX { left: 0, top: 0, front: 0, right: width, bottom: height, back: 1 };
    unsafe { graphics.context.CopySubresourceRegion(to, 0, 0, 0, 0, from, slice, Some(&area)) };
}

/// Some iPhones put a smaller picture in the top left corner on a grey background during motion.
fn active_area(luma: &[u8], stride: usize, w: u32, h: u32) -> (u32, u32) {
    let (wide, high) = (w as usize, h as usize);
    if wide < 128 || high < 128 || stride < wide || luma.len() < stride * high {
        return (w, h);
    }
    let grey = |v: u8| (121..=134).contains(&v);
    if !grey(luma[(high - 2) * stride + wide - 2]) {
        return (w, h);
    }
    let (dx, dy) = ((wide / 160).max(1), (high / 160).max(1));
    let (columns, rows) = (wide.div_ceil(dx), high.div_ceil(dy));
    let mut in_row = vec![0usize; rows];
    let mut in_column = vec![0usize; columns];
    for (y, count) in in_row.iter_mut().enumerate() {
        let line = &luma[y * dy * stride..][..wide];
        for (x, value) in line.iter().step_by(dx).enumerate() {
            if !grey(*value) {
                *count += 1;
                in_column[x] += 1;
            }
        }
    }
    let share = |counts: &[usize], length: usize| counts.iter().sum::<usize>() as f64 / (counts.len() * length) as f64;
    // Both margins must be grey, and both directions smaller by the same factor.
    if share(&in_column[columns - 5..], rows) > 0.01 || share(&in_row[rows - 5..], columns) > 0.01 {
        return (w, h);
    }
    let last = |counts: &[usize], length: usize| counts.iter().rposition(|c| *c as f64 > 0.12 * length as f64);
    let (Some(x), Some(y)) = (last(&in_column, rows), last(&in_row, columns)) else { return (w, h) };
    let (sx, sy) = ((x + 1) as f64 / columns as f64, (y + 1) as f64 / rows as f64);
    if sx.min(sy) > 0.22 && sx.max(sy) < 0.92 && (sx - sy).abs() < 0.035 {
        (((x + 1) * dx) as u32 & !1, ((y + 1) * dy) as u32 & !1)
    } else {
        (w, h)
    }
}
