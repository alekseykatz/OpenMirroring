//! The few functions of FFmpeg that the program needs. The libraries are inside the program; at the first start
//! they are unpacked to the data folder. Their layout is fixed, because the program brings its own copy.
use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_SHADER_RESOURCE, ID3D11Device};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HSTRING, Interface, PCSTR};

mod packed {
    include!(concat!(env!("OUT_DIR"), "/ffmpeg.rs"));
}

pub const YUV420P: c_int = 0;
pub const YUVJ420P: c_int = 12;
pub const D3D11: c_int = 171;
const FLTP: c_int = 8;
const D3D11VA: c_int = 7;
const AGAIN: c_int = -11;
const FATAL: c_int = 8;

/// The beginning of AVFrame.
#[repr(C)]
pub struct Frame {
    pub data: [*mut u8; 8],
    pub linesize: [c_int; 8],
    extended_data: *mut *mut u8,
    pub width: c_int,
    pub height: c_int,
    pub samples: c_int,
    pub format: c_int,
}

/// The beginning of AVPacket.
#[repr(C)]
struct Packet {
    buffer: *mut c_void,
    pts: i64,
    dts: i64,
    data: *mut u8,
    size: c_int,
}

/// The beginning of AVCodecParameters.
#[repr(C)]
struct Parameters {
    kind: c_int,
    id: c_int,
    tag: u32,
    extradata: *mut u8,
    extradata_size: c_int,
}

#[repr(C)]
struct BufferRef {
    buffer: *mut c_void,
    data: *mut u8,
    size: usize,
}

// Places in AVCodecContext, next to the options "colorspace", "color_range" and "hwaccel_flags".
const COLOUR_SPACE: usize = 152;
const COLOUR_RANGE: usize = 156;
const HW_DEVICE: usize = 560;
// The place of the pointer to the D3D11 device in AVHWDeviceContext.
const HW_CONTEXT: usize = 16;
// The place of the additional uses of the pictures in AVD3D11VADeviceContext, after seven pointers.
const HW_USES: usize = 56;
/// So many pictures more than the decoder needs itself may be lent at the same time.
pub const LENT: usize = 5;

macro_rules! functions {
    ($($library:ident { $($name:ident($($arg:ty),*) $(-> $result:ty)?;)* })*) => {
        struct Api { $($($name: unsafe extern "C" fn($($arg),*) $(-> $result)?,)*)* }

        impl Api {
            unsafe fn find($($library: HMODULE),*) -> Option<Self> {
                unsafe {
                    Some(Api { $($($name: {
                        let name = concat!(stringify!($name), "\0");
                        std::mem::transmute::<unsafe extern "system" fn() -> isize,
                            unsafe extern "C" fn($($arg),*) $(-> $result)?>(
                            GetProcAddress($library, PCSTR(name.as_ptr()))?)
                    },)*)* })
                }
            }
        }
    };
}

functions! {
    avutil {
        av_log_set_level(c_int);
        av_mallocz(usize) -> *mut u8;
        av_opt_set(*mut c_void, *const c_char, *const c_char, c_int) -> c_int;
        av_frame_alloc() -> *mut Frame;
        av_frame_free(*mut *mut Frame);
        av_frame_move_ref(*mut Frame, *mut Frame);
        av_buffer_ref(*const BufferRef) -> *mut BufferRef;
        av_buffer_unref(*mut *mut BufferRef);
        av_hwdevice_ctx_alloc(c_int) -> *mut BufferRef;
        av_hwdevice_ctx_init(*mut BufferRef) -> c_int;
    }
    avcodec {
        avcodec_find_decoder_by_name(*const c_char) -> *const c_void;
        avcodec_alloc_context3(*const c_void) -> *mut c_void;
        avcodec_free_context(*mut *mut c_void);
        avcodec_open2(*mut c_void, *const c_void, *mut c_void) -> c_int;
        avcodec_send_packet(*mut c_void, *const Packet) -> c_int;
        avcodec_receive_frame(*mut c_void, *mut Frame) -> c_int;
        avcodec_flush_buffers(*mut c_void);
        avcodec_parameters_alloc() -> *mut Parameters;
        avcodec_parameters_free(*mut *mut Parameters);
        avcodec_parameters_from_context(*mut Parameters, *const c_void) -> c_int;
        avcodec_parameters_to_context(*mut c_void, *const Parameters) -> c_int;
        av_packet_alloc() -> *mut Packet;
        av_packet_free(*mut *mut Packet);
        av_new_packet(*mut Packet, c_int) -> c_int;
        av_packet_unref(*mut Packet);
    }
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| match load() {
        Ok(api) => api,
        Err(error) => {
            crate::log!("ffmpeg", "cannot be loaded: {error}");
            None
        }
    }).as_ref()
}

/// Whether the decoders are there. The first call unpacks them.
pub fn ready() -> bool {
    api().is_some()
}

fn sum(data: &[u8]) -> u32 {
    let mut sum = flate2::Crc::new();
    sum.update(data);
    sum.sum()
}

fn unpack(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(folder)?;
    packed::FILES.iter().map(|(name, expected, data)| {
        let path = folder.join(name);
        if std::fs::read(&path).is_ok_and(|old| sum(&old) == *expected) {
            return Ok(path);
        }
        let mut library = Vec::new();
        flate2::read::ZlibDecoder::new(*data).read_to_end(&mut library)?;
        let temp = folder.join(format!("{name}.{}", std::process::id()));
        std::fs::write(&temp, library)?;
        std::fs::rename(&temp, &path)?;
        Ok(path)
    }).collect()
}

fn load() -> std::io::Result<Option<Api>> {
    let files = unpack(&crate::paths::data_dir().join("ffmpeg"))?;
    let mut libraries = Vec::new();
    for path in files {
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        libraries.push(unsafe { LoadLibraryExW(&HSTRING::from(path.as_os_str()), None, flags) }?);
    }
    let api = unsafe { Api::find(libraries[0], libraries[2]) };
    if let Some(api) = &api {
        // A lost packet is not worth a message.
        unsafe { (api.av_log_set_level)(FATAL) };
    }
    Ok(api)
}

/// A decoded picture. The decoder does not use its memory again before this is gone.
pub struct Held {
    api: &'static Api,
    frame: *mut Frame,
}

// The counters in it are made for several threads, and nobody changes the picture.
unsafe impl Send for Held {}
unsafe impl Sync for Held {}

impl std::ops::Deref for Held {
    type Target = Frame;

    fn deref(&self) -> &Frame {
        unsafe { &*self.frame }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        unsafe { (self.api.av_frame_free)(&mut self.frame) };
    }
}

pub struct Decoder {
    api: &'static Api,
    context: *mut c_void,
    packet: *mut Packet,
    frame: *mut Frame,
}

// Used by one thread at a time.
unsafe impl Send for Decoder {}

impl Decoder {
    /// With a device the graphics card decodes, else the processor. The pictures of the card can be read where they
    /// are when it says so.
    pub fn hevc(description: &[u8], device: Option<(&ID3D11Device, bool)>) -> Result<Self, c_int> {
        let threads = if device.is_some() { c"1" } else { c"4" };
        // Enough for all that are lent, and one more that is on its way.
        let more = if device.is_some_and(|(_, lend)| lend) { c"6" } else { c"-1" };
        let options = [(c"flags", c"low_delay"), (c"threads", threads), (c"thread_type", c"slice"), (c"extra_hw_frames", more)];
        Self::new(c"hevc", &options, description, device)
    }

    /// AAC-ELD with 48 kHz in stereo, as the phone sends it.
    pub fn aac() -> Result<Self, c_int> {
        Self::new(c"aac", &[(c"ar", c"48000")], &[0xF8, 0xE6, 0x50, 0x00], None)
    }

    fn new(name: &CStr, options: &[(&CStr, &CStr)], description: &[u8], device: Option<(&ID3D11Device, bool)>)
        -> Result<Self, c_int> {
        let api = api().ok_or(-1)?;
        let check = |code: c_int| if code < 0 { Err(code) } else { Ok(()) };
        unsafe {
            let codec = (api.avcodec_find_decoder_by_name)(name.as_ptr());
            if codec.is_null() {
                return Err(-1);
            }
            // From here on Drop frees everything.
            let new = Decoder {
                api, context: (api.avcodec_alloc_context3)(codec), packet: (api.av_packet_alloc)(),
                frame: (api.av_frame_alloc)(),
            };
            if new.context.is_null() || new.packet.is_null() || new.frame.is_null() {
                return Err(-12);
            }
            for (key, value) in options {
                check((api.av_opt_set)(new.context, key.as_ptr(), value.as_ptr(), 0))?;
            }
            let mut parameters = (api.avcodec_parameters_alloc)();
            (api.avcodec_parameters_from_context)(parameters, new.context);
            // FFmpeg reads a little beyond the end and frees the memory itself.
            let memory = (api.av_mallocz)(description.len() + 64);
            std::ptr::copy_nonoverlapping(description.as_ptr(), memory, description.len());
            (*parameters).extradata = memory;
            (*parameters).extradata_size = description.len() as c_int;
            let code = (api.avcodec_parameters_to_context)(new.context, parameters);
            (api.avcodec_parameters_free)(&mut parameters);
            check(code)?;
            // The parameters reset what the options have set.
            for (key, value) in options {
                check((api.av_opt_set)(new.context, key.as_ptr(), value.as_ptr(), 0))?;
            }
            if let Some((device, lend)) = device {
                let mut shared = (api.av_hwdevice_ctx_alloc)(D3D11VA);
                if shared.is_null() {
                    return Err(-12);
                }
                let place = *((*shared).data.add(HW_CONTEXT) as *const *mut *mut c_void);
                // FFmpeg releases the device at the end.
                *place = device.clone().into_raw();
                if lend {
                    *(place as *mut u8).add(HW_USES).cast::<u32>() = D3D11_BIND_SHADER_RESOURCE.0 as u32;
                }
                let code = (api.av_hwdevice_ctx_init)(shared);
                if code >= 0 {
                    *(new.context.add(HW_DEVICE) as *mut *mut BufferRef) = (api.av_buffer_ref)(shared);
                }
                (api.av_buffer_unref)(&mut shared);
                check(code)?;
            }
            check((api.avcodec_open2)(new.context, codec, std::ptr::null_mut()))?;
            Ok(new)
        }
    }

    /// Decodes one packet and hands over what comes out of it.
    pub fn decode(&mut self, data: &[u8], mut each: impl FnMut(&Frame)) -> Result<(), c_int> {
        self.run(data, |frame| each(unsafe { &*frame }))
    }

    fn run(&mut self, data: &[u8], mut each: impl FnMut(*mut Frame)) -> Result<(), c_int> {
        let api = self.api;
        unsafe {
            let code = (api.av_new_packet)(self.packet, data.len() as c_int);
            if code < 0 {
                return Err(code);
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), (*self.packet).data, data.len());
            let code = (api.avcodec_send_packet)(self.context, self.packet);
            (api.av_packet_unref)(self.packet);
            if code < 0 {
                return Err(code);
            }
            loop {
                match (api.avcodec_receive_frame)(self.context, self.frame) {
                    AGAIN => return Ok(()),
                    code if code < 0 => return Err(code),
                    _ => each(self.frame),
                }
            }
        }
    }

    /// The same, and every picture stays for as long as it is held.
    pub fn hold(&mut self, data: &[u8], mut each: impl FnMut(Held)) -> Result<(), c_int> {
        let api = self.api;
        self.run(data, |frame| unsafe {
            let new = (api.av_frame_alloc)();
            if !new.is_null() {
                (api.av_frame_move_ref)(new, frame);
                each(Held { api, frame: new });
            }
        })
    }

    /// Forgets the pictures before.
    pub fn reset(&mut self) {
        unsafe { (self.api.avcodec_flush_buffers)(self.context) };
    }

    /// Whether black is 0 instead of 16, and the number of the colour matrix.
    pub fn colour(&self) -> (bool, c_int) {
        unsafe {
            let field = |place: usize| *(self.context.add(place) as *const c_int);
            (field(COLOUR_RANGE) == 2, field(COLOUR_SPACE))
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            (self.api.avcodec_free_context)(&mut self.context);
            (self.api.av_packet_free)(&mut self.packet);
            (self.api.av_frame_free)(&mut self.frame);
        }
    }
}

/// Stereo samples of 16 bits out of a decoded piece of sound.
pub fn samples(frame: &Frame, out: &mut Vec<i16>) {
    if frame.format != FLTP || frame.samples <= 0 || frame.data[0].is_null() {
        return;
    }
    let count = frame.samples as usize;
    // One channel stands for both.
    let second = if frame.data[1].is_null() { frame.data[0] } else { frame.data[1] };
    let (left, right) = unsafe {
        (std::slice::from_raw_parts(frame.data[0] as *const f32, count),
         std::slice::from_raw_parts(second as *const f32, count))
    };
    let convert = |v: f32| (v * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
    out.extend(left.iter().zip(right).flat_map(|(l, r)| [convert(*l), convert(*r)]));
}
