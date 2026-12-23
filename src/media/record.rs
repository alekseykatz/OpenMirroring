//! Records the screen and the sound of the iPhone into an MP4 while they are shown, so that nothing has to be fetched
//! from the phone afterwards. Windows does the encoding, on the graphics card where it can.
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_POINTER, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709, DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR, Result, s, w};

use super::graphics::Graphics;
use super::video::Picture;
use crate::net::grab;

const RATE: i64 = 48_000;
/// Media Foundation counts in 100 ns.
const SECOND: i64 = 10_000_000;
/// Pictures that may wait for the encoder. Each of them holds memory of the graphics card.
const WAITING: usize = 8;
/// The largest long side to try, and whether the graphics card shall encode.
const TRIES: [(u32, bool); 6] = [(4096, true), (2304, true), (1920, true), (2304, false), (1920, false), (1280, false)];

enum Item {
    Picture(Picture, Instant),
    Sound(Vec<i16>, Instant),
    /// True for a pause, false to go on.
    Pause(bool, Instant),
    Stop,
}

/// Where the decoders put what they have.
#[derive(Clone)]
pub struct Tap {
    queue: Sender<Item>,
    waiting: Arc<AtomicUsize>,
}

impl Tap {
    pub fn picture(&self, picture: &Picture) {
        if self.waiting.load(Relaxed) < WAITING {
            self.waiting.fetch_add(1, Relaxed);
            let _ = self.queue.send(Item::Picture(picture.clone(), Instant::now()));
        }
    }

    /// Stereo at 48 kHz.
    pub fn sound(&self, samples: &[i16]) {
        if !samples.is_empty() {
            let _ = self.queue.send(Item::Sound(samples.to_vec(), Instant::now()));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Told {
    /// This computer cannot encode.
    Failed,
    Saved,
    Lost,
}

pub struct Recorder {
    tap: Tap,
    thread: JoinHandle<()>,
}

impl Recorder {
    /// Begins with this picture and goes on until `stop`. The callback comes once, from another thread.
    pub fn start(graphics: Graphics, first: Picture, folder: PathBuf, tell: impl Fn(Told) + Send + 'static) -> Option<Recorder> {
        let (queue, input) = channel();
        let tap = Tap { queue, waiting: Arc::default() };
        let (waiting, start) = (tap.waiting.clone(), Instant::now());
        let thread = std::thread::Builder::new().name("record".into())
            .spawn(move || tell(record(&graphics, first, &folder, &input, &waiting, start))).ok()?;
        Some(Recorder { tap, thread })
    }

    pub fn tap(&self) -> Tap {
        self.tap.clone()
    }

    /// What comes during a pause is not in the film.
    pub fn pause(&self, pause: bool) {
        let _ = self.tap.queue.send(Item::Pause(pause, Instant::now()));
    }

    /// The file is complete when the thread has ended.
    pub fn stop(self) -> JoinHandle<()> {
        let _ = self.tap.queue.send(Item::Stop);
        self.thread
    }
}

fn record(graphics: &Graphics, first: Picture, folder: &Path, input: &Receiver<Item>, waiting: &AtomicUsize, start: Instant)
    -> Told {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _ = std::fs::create_dir_all(folder);
    let file = grab::name(folder, "mp4");
    // A name that shows that the film is not complete yet.
    let part = file.with_extension("mp4.part");
    let mut film = None;
    for (limit, card) in TRIES {
        match Film::open(graphics, first.size, limit, card, &part, start) {
            Ok(open) => {
                film = Some(open);
                break;
            }
            Err(error) => crate::log!("record", "up to {limit}, card {card}: {:08x}", error.code().0),
        }
    }
    let Some(mut film) = film else {
        let _ = std::fs::remove_file(&part);
        return Told::Failed;
    };
    crate::log!("record", "{} x {} after {} ms", film.frames.size.0, film.frames.size.1, start.elapsed().as_millis());
    if let Err(error) = film.follow(first, input, waiting) {
        crate::log!("record", "broke off: {:08x}", error.code().0);
    }
    let (ending, some) = (Instant::now(), film.shown >= 0);
    let done = film.finish();
    crate::log!("record", "finished in {} ms: {:?}", ending.elapsed().as_millis(), done.as_ref().map_err(|e| e.code()));
    if some && done.is_ok() {
        // Another file may have taken the name meanwhile.
        let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if std::fs::rename(&part, grab::free(folder, &stem, "mp4")).is_ok() {
            return Told::Saved;
        }
    } else {
        let _ = std::fs::remove_file(&part);
    }
    Told::Lost
}

/// The functions of Media Foundation. Some editions of Windows come without it, and the program has to start there too.
struct Media {
    platform: HMODULE,
    files: HMODULE,
}

impl Media {
    fn start() -> Result<Media> {
        unsafe {
            let load = |name| LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32);
            let media = Media { platform: load(w!("mfplat.dll"))?, files: load(w!("mfreadwrite.dll"))? };
            type Start = unsafe extern "system" fn(u32, u32) -> HRESULT;
            let start: Start = std::mem::transmute(media.find(media.platform, s!("MFStartup"))?);
            start(MF_VERSION, MFSTARTUP_LITE).ok()?;
            Ok(media)
        }
    }

    fn find(&self, library: HMODULE, name: PCSTR) -> Result<unsafe extern "system" fn() -> isize> {
        unsafe { GetProcAddress(library, name) }.ok_or_else(|| E_NOINTERFACE.into())
    }

    /// Calls a function that only gives back an object.
    fn make<T: Interface>(&self, name: PCSTR) -> Result<T> {
        type Make = unsafe extern "system" fn(*mut *mut std::ffi::c_void) -> HRESULT;
        unsafe {
            let make: Make = std::mem::transmute(self.find(self.platform, name)?);
            let mut raw = std::ptr::null_mut();
            make(&mut raw).ok()?;
            if raw.is_null() { Err(E_POINTER.into()) } else { Ok(T::from_raw(raw)) }
        }
    }

    fn sized<T: Interface>(&self, name: PCSTR, size: u32) -> Result<T> {
        type Buffer = unsafe extern "system" fn(u32, *mut *mut std::ffi::c_void) -> HRESULT;
        unsafe {
            let make: Buffer = std::mem::transmute(self.find(self.platform, name)?);
            let mut raw = std::ptr::null_mut();
            make(size, &mut raw).ok()?;
            if raw.is_null() { Err(E_POINTER.into()) } else { Ok(T::from_raw(raw)) }
        }
    }

    fn options(&self) -> Result<IMFAttributes> {
        type Make = unsafe extern "system" fn(*mut *mut std::ffi::c_void, u32) -> HRESULT;
        unsafe {
            let make: Make = std::mem::transmute(self.find(self.platform, s!("MFCreateAttributes"))?);
            let mut raw = std::ptr::null_mut();
            make(&mut raw, 4).ok()?;
            if raw.is_null() { Err(E_POINTER.into()) } else { Ok(IMFAttributes::from_raw(raw)) }
        }
    }

    fn writer(&self, path: &Path, options: &IMFAttributes) -> Result<IMFSinkWriter> {
        type Make = unsafe extern "system" fn(PCWSTR, *mut std::ffi::c_void, *mut std::ffi::c_void,
            *mut *mut std::ffi::c_void) -> HRESULT;
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let make: Make = std::mem::transmute(self.find(self.files, s!("MFCreateSinkWriterFromURL"))?);
            let mut raw = std::ptr::null_mut();
            make(PCWSTR(path.as_ptr()), std::ptr::null_mut(), options.as_raw(), &mut raw).ok()?;
            if raw.is_null() { Err(E_POINTER.into()) } else { Ok(IMFSinkWriter::from_raw(raw)) }
        }
    }

    fn kind(&self, values: &[(GUID, Value)]) -> Result<IMFMediaType> {
        let kind: IMFMediaType = self.make(s!("MFCreateMediaType"))?;
        for (key, value) in values {
            unsafe {
                match value {
                    Value::Id(id) => kind.SetGUID(key, id)?,
                    Value::Number(number) => kind.SetUINT32(key, *number)?,
                    Value::Pair(a, b) => kind.SetUINT64(key, (*a as u64) << 32 | *b as u64)?,
                }
            }
        }
        Ok(kind)
    }

    /// A sample with this many bytes, filled by the closure.
    fn sample(&self, size: usize, time: i64, length: i64, fill: impl FnOnce(&mut [u8]) -> Result<()>) -> Result<IMFSample> {
        let buffer: IMFMediaBuffer = self.sized(s!("MFCreateMemoryBuffer"), size as u32)?;
        let sample: IMFSample = self.make(s!("MFCreateSample"))?;
        unsafe {
            let mut place = std::ptr::null_mut();
            buffer.Lock(&mut place, None, None)?;
            let filled = fill(std::slice::from_raw_parts_mut(place, size));
            buffer.Unlock()?;
            filled?;
            buffer.SetCurrentLength(size as u32)?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(length)?;
        }
        Ok(sample)
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        type Stop = unsafe extern "system" fn() -> HRESULT;
        if let Ok(stop) = self.find(self.platform, s!("MFShutdown")) {
            // The libraries stay loaded: their threads may still be ending.
            let _ = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Stop>(stop)() };
        }
    }
}

enum Value {
    Id(GUID),
    Number(u32),
    Pair(u32, u32),
}

struct Film {
    writer: IMFSinkWriter,
    video: u32,
    audio: u32,
    frames: Frames,
    start: Instant,
    /// The time of the last picture, -1 before the first one.
    shown: i64,
    /// How much sound is in the film, in samples.
    heard: i64,
    /// The last one to go.
    media: Media,
}

/// The size of the film for a screen of this size: even, and not larger than the encoder can do.
fn film_size((w, h): (u32, u32), limit: u32) -> (u32, u32) {
    let k = (limit as f64 / w.max(h) as f64).min(1.0);
    let even = |v: u32| ((v as f64 * k).round() as u32 & !1).max(64);
    (even(w), even(h))
}

impl Film {
    fn open(graphics: &Graphics, screen: (u32, u32), limit: u32, card: bool, path: &Path, start: Instant) -> Result<Film> {
        use Value::{Id, Number, Pair};
        if screen.0 == 0 || screen.1 == 0 {
            return Err(E_INVALIDARG.into());
        }
        let size @ (w, h) = film_size(screen, limit);
        let frames = Frames::new(graphics, size)?;
        let media = Media::start()?;
        let options = media.options()?;
        unsafe {
            options.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, card as u32)?;
            // Else it waits for the sound when the phone is quiet.
            options.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        }
        let writer = media.writer(path, &options)?;
        let look = || [
            (MF_MT_MAJOR_TYPE, Id(MFMediaType_Video)), (MF_MT_FRAME_SIZE, Pair(w, h)), (MF_MT_FRAME_RATE, Pair(60, 1)),
            (MF_MT_PIXEL_ASPECT_RATIO, Pair(1, 1)), (MF_MT_INTERLACE_MODE, Number(MFVideoInterlace_Progressive.0 as u32)),
            (MF_MT_YUV_MATRIX, Number(MFVideoTransferMatrix_BT709.0 as u32)),
            (MF_MT_VIDEO_PRIMARIES, Number(MFVideoPrimaries_BT709.0 as u32)),
            (MF_MT_TRANSFER_FUNCTION, Number(MFVideoTransFunc_709.0 as u32)),
            (MF_MT_VIDEO_NOMINAL_RANGE, Number(MFNominalRange_16_235.0 as u32)),
        ];
        let sound = || [
            (MF_MT_MAJOR_TYPE, Id(MFMediaType_Audio)), (MF_MT_AUDIO_SAMPLES_PER_SECOND, Number(RATE as u32)),
            (MF_MT_AUDIO_NUM_CHANNELS, Number(2)), (MF_MT_AUDIO_BITS_PER_SAMPLE, Number(16)),
        ];
        let film = media.kind(&look().into_iter().chain([
            (MF_MT_SUBTYPE, Id(MFVideoFormat_H264)), (MF_MT_AVG_BITRATE, Number((w * h * 4).clamp(4_000_000, 24_000_000))),
            (MF_MT_MPEG2_PROFILE, Number(eAVEncH264VProfile_High.0 as u32)), (MF_MT_MAX_KEYFRAME_SPACING, Number(120)),
        ]).collect::<Vec<_>>())?;
        let picture = media.kind(&look().into_iter().chain([
            (MF_MT_SUBTYPE, Id(MFVideoFormat_NV12)), (MF_MT_DEFAULT_STRIDE, Number(w)),
        ]).collect::<Vec<_>>())?;
        let aac = media.kind(&sound().into_iter().chain([
            (MF_MT_SUBTYPE, Id(MFAudioFormat_AAC)), (MF_MT_AUDIO_AVG_BYTES_PER_SECOND, Number(20_000)),
        ]).collect::<Vec<_>>())?;
        let pcm = media.kind(&sound().into_iter().chain([
            (MF_MT_SUBTYPE, Id(MFAudioFormat_PCM)), (MF_MT_AUDIO_BLOCK_ALIGNMENT, Number(4)),
            (MF_MT_AUDIO_AVG_BYTES_PER_SECOND, Number(RATE as u32 * 4)),
        ]).collect::<Vec<_>>())?;
        unsafe {
            let (video, audio) = (writer.AddStream(&film)?, writer.AddStream(&aac)?);
            writer.SetInputMediaType(video, &picture, None)?;
            writer.SetInputMediaType(audio, &pcm, None)?;
            writer.BeginWriting()?;
            Ok(Film { writer, video, audio, frames, start, shown: -1, heard: 0, media })
        }
    }

    fn time(&self, at: Instant) -> i64 {
        at.saturating_duration_since(self.start).as_nanos() as i64 / 100
    }

    fn follow(&mut self, first: Picture, input: &Receiver<Item>, waiting: &AtomicUsize) -> Result<()> {
        self.picture(&first, 0)?;
        let mut last = first;
        let mut paused: Option<Instant> = None;
        loop {
            let now = match input.recv_timeout(Duration::from_millis(250)) {
                Ok(Item::Picture(picture, at)) => {
                    waiting.fetch_sub(1, Relaxed);
                    if paused.is_none() {
                        self.picture(&picture, self.time(at))?;
                    }
                    last = picture;
                    self.time(at)
                }
                Ok(Item::Sound(samples, at)) => {
                    if paused.is_none() {
                        self.sound(&samples, self.time(at))?;
                    }
                    self.time(at)
                }
                Ok(Item::Pause(true, at)) => {
                    if paused.is_none() {
                        let now = self.time(at);
                        self.picture(&last, now)?;
                        self.silence(now)?;
                        paused = Some(at);
                    }
                    continue;
                }
                Ok(Item::Pause(false, at)) => {
                    if let Some(from) = paused.take() {
                        // The clock of the film stood still, and it goes on with what the screen shows now.
                        self.start += at.saturating_duration_since(from);
                        self.picture(&last, self.shown + SECOND / 60)?;
                    }
                    continue;
                }
                Ok(Item::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => self.time(Instant::now()),
            };
            if paused.is_some() {
                continue;
            }
            // The phone sends nothing while nothing moves, and it may be silent.
            if now - self.shown > SECOND / 2 {
                self.picture(&last, now)?;
            }
            self.silence(now - SECOND / 2)?;
        }
        let now = self.time(paused.unwrap_or_else(Instant::now));
        self.picture(&last, now)?;
        self.silence(now)
    }

    /// True when the encoder cannot keep up. Then pictures are left out instead of filling the memory.
    fn behind(&self) -> bool {
        let mut about = MF_SINK_WRITER_STATISTICS { cb: size_of::<MF_SINK_WRITER_STATISTICS>() as u32, ..Default::default() };
        unsafe { self.writer.GetStatistics(self.video, &mut about) }.is_ok()
            && about.qwNumSamplesReceived.saturating_sub(about.qwNumSamplesEncoded) > 40
    }

    fn picture(&mut self, picture: &Picture, time: i64) -> Result<()> {
        if time <= self.shown || self.behind() {
            return Ok(());
        }
        let (w, h) = self.frames.size;
        let sample = self.media.sample((w * h * 3 / 2) as usize, time, SECOND / 60, |to| self.frames.read(picture, to))?;
        unsafe { self.writer.WriteSample(self.video, &sample) }?;
        self.shown = time;
        Ok(())
    }

    /// Sound that has come at this time.
    fn sound(&mut self, samples: &[i16], time: i64) -> Result<()> {
        let (now, length) = (time * RATE / SECOND, samples.len() as i64 / 2);
        if self.heard > now + RATE / 4 {
            return Ok(());
        }
        if self.heard + length + RATE / 8 < now {
            self.silence(time - length * SECOND / RATE)?;
        }
        self.pcm(samples.len() * 2, |to| to.chunks_exact_mut(2).zip(samples).for_each(|(b, v)| b.copy_from_slice(&v.to_le_bytes())))
    }

    /// Fills up with silence until this time.
    fn silence(&mut self, time: i64) -> Result<()> {
        let until = time * RATE / SECOND;
        while self.heard < until {
            self.pcm((until - self.heard).min(RATE / 10) as usize * 4, |to| to.fill(0))?;
        }
        Ok(())
    }

    fn pcm(&mut self, size: usize, fill: impl FnOnce(&mut [u8])) -> Result<()> {
        let length = size as i64 / 4;
        let sample = self.media.sample(size, self.heard * SECOND / RATE, length * SECOND / RATE, |to| { fill(to); Ok(()) })?;
        unsafe { self.writer.WriteSample(self.audio, &sample) }?;
        self.heard += length;
        Ok(())
    }

    fn finish(self) -> Result<()> {
        unsafe { self.writer.Finalize() }
    }
}

/// Turns the pictures of the phone into those of the film: upright, in one size, black where nothing is.
struct Frames {
    graphics: Graphics,
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    size: (u32, u32),
    target: ID3D11Texture2D,
    copy: ID3D11Texture2D,
    /// For pictures of this size.
    tool: Option<((u32, u32), Tool)>,
}

struct Tool {
    list: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    view: ID3D11VideoProcessorOutputView,
}

fn texture(graphics: &Graphics, (w, h): (u32, u32), format: DXGI_FORMAT, readable: bool) -> Result<ID3D11Texture2D> {
    let about = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if readable { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        BindFlags: if readable { 0 } else { D3D11_BIND_RENDER_TARGET.0 as u32 },
        CPUAccessFlags: if readable { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 }, MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { graphics.device.CreateTexture2D(&about, None, Some(&mut texture)) }?;
    texture.ok_or_else(|| E_POINTER.into())
}

/// Where a screen of this shape belongs in the film.
fn place((w, h): (u32, u32), (fw, fh): (u32, u32)) -> RECT {
    let k = (fw as f64 / w as f64).min(fh as f64 / h as f64);
    let whole = |v: u32, most: u32| {
        let v = (v as f64 * k).round() as u32;
        // A thin black line from rounding would only be ugly.
        if v + 3 >= most { most } else { v & !1 }
    };
    let (pw, ph) = (whole(w, fw), whole(h, fh));
    let (x, y) = (((fw - pw) / 2 & !1) as i32, ((fh - ph) / 2 & !1) as i32);
    RECT { left: x, top: y, right: x + pw as i32, bottom: y + ph as i32 }
}

impl Frames {
    fn new(graphics: &Graphics, size: (u32, u32)) -> Result<Frames> {
        Ok(Frames {
            video: graphics.device.cast()?, context: graphics.context.cast()?, size,
            target: texture(graphics, size, DXGI_FORMAT_NV12, false)?, copy: texture(graphics, size, DXGI_FORMAT_NV12, true)?,
            graphics: graphics.clone(), tool: None,
        })
    }

    fn tool(&mut self, size: (u32, u32)) -> Result<&Tool> {
        if self.tool.as_ref().is_none_or(|(made, _)| *made != size) {
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let about = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, InputFrameRate: rate, InputWidth: size.0,
                InputHeight: size.1, OutputFrameRate: rate, OutputWidth: self.size.0, OutputHeight: self.size.1,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let tool = unsafe {
                let list = self.video.CreateVideoProcessorEnumerator(&about)?;
                let processor = self.video.CreateVideoProcessor(&list, 0)?;
                let about = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default()
                };
                let mut view = None;
                self.video.CreateVideoProcessorOutputView(&self.target, &list, &about, Some(&mut view))?;
                // Drivers take these numbers as they are, so it is the black of the film: 16, 128 and 128.
                let black = D3D11_VIDEO_COLOR { Anonymous: D3D11_VIDEO_COLOR_0 {
                    YCbCr: D3D11_VIDEO_COLOR_YCbCrA { Y: 16.0 / 255.0, Cb: 128.0 / 255.0, Cr: 128.0 / 255.0, A: 1.0 },
                } };
                self.context.VideoProcessorSetOutputBackgroundColor(&processor, true, &black);
                self.context.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
                self.context.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
                self.context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
                Tool { list, processor, view: view.ok_or(E_POINTER)? }
            };
            self.tool = Some((size, tool));
        }
        self.tool.as_ref().map(|(_, tool)| tool).ok_or_else(|| E_FAIL.into())
    }

    /// Writes the picture as NV12 without gaps between the rows.
    fn read(&mut self, picture: &Picture, to: &mut [u8]) -> Result<()> {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        unsafe { picture.texture.GetDesc(&mut about) };
        let (video, context, size) = (self.video.clone(), self.context.clone(), self.size);
        let Tool { list, processor, view } = self.tool((about.Width, about.Height))?;
        unsafe {
            let about = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0, ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default()
            };
            let mut input = None;
            video.CreateVideoProcessorInputView(&*picture.texture, list, &about, Some(&mut input))?;
            let from = RECT { left: 0, top: 0, right: picture.crop.0 as i32, bottom: picture.crop.1 as i32 };
            context.VideoProcessorSetStreamSourceRect(processor, 0, true, Some(&from));
            context.VideoProcessorSetStreamDestRect(processor, 0, true, Some(&place(picture.size, size)));
            context.VideoProcessorSetStreamColorSpace1(processor, 0, crate::ui::paint::colours(picture));
            let turn = picture.rotation.rem_euclid(360) / 90;
            context.VideoProcessorSetStreamRotation(processor, 0, turn != 0, D3D11_VIDEO_PROCESSOR_ROTATION(turn));
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(), pInputSurface: ManuallyDrop::new(input), ..Default::default()
            };
            let done = context.VideoProcessorBlt(processor, view, 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            done?;
            self.graphics.context.CopyResource(&self.copy, &self.target);
            self.graphics.context.Flush();
        }
        self.fetch(to)
    }

    /// Waits for the graphics card without holding up the window, which draws with the same device.
    fn fetch(&self, to: &mut [u8]) -> Result<()> {
        let (wide, rows) = (self.size.0 as usize, self.size.1 as usize * 3 / 2);
        let limit = Instant::now() + Duration::from_millis(1000);
        loop {
            let mut mapped = Default::default();
            let flags = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
            match unsafe { self.graphics.context.Map(&self.copy, 0, D3D11_MAP_READ, flags, Some(&mut mapped)) } {
                Ok(()) => {
                    let stride = mapped.RowPitch as usize;
                    let all = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, stride * (rows - 1) + wide) };
                    for (to, from) in to.chunks_exact_mut(wide).zip(all.chunks(stride)) {
                        to.copy_from_slice(&from[..wide]);
                    }
                    unsafe { self.graphics.context.Unmap(&self.copy, 0) };
                    return Ok(());
                }
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING && Instant::now() < limit => {
                    std::thread::sleep(Duration::from_micros(500));
                }
                Err(error) => return Err(error),
            }
        }
    }
}
