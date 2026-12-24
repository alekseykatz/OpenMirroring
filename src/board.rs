//! The clipboard of Windows, and the pictures in it.
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER, HBITMAP, HPALETTE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapEncoderNoCache, WICBitmapIgnoreAlpha, WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{PCWSTR, Result, w};

use crate::net::clipboard::Clip;

const TEXT: u32 = 13;
const BITMAP: u32 = 2;
const DIB: u32 = 8;
const FILES: u32 = 15;

struct Board;

impl Board {
    /// Another program may hold the clipboard for a moment.
    fn open(owner: HWND) -> Option<Board> {
        for _ in 0..20 {
            if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
                return Some(Board);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }

    fn bytes(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let place = GlobalLock(memory) as *const u8;
            if place.is_null() {
                return None;
            }
            let data = std::slice::from_raw_parts(place, GlobalSize(memory)).to_vec();
            let _ = GlobalUnlock(memory);
            Some(data)
        }
    }

    fn put(&self, format: u32, data: &[u8]) -> Result<()> {
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
            let place = GlobalLock(memory) as *mut u8;
            if place.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), place, data.len());
            let _ = GlobalUnlock(memory);
            // From here on the memory belongs to Windows.
            SetClipboardData(format, Some(HANDLE(memory.0)))?;
        }
        Ok(())
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn png() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

pub fn text(owner: HWND) -> Option<String> {
    let bytes = Board::open(owner)?.bytes(TEXT)?;
    let wide: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|c| *c != 0).collect();
    Some(String::from_utf16_lossy(&wide).replace("\r\n", "\n"))
}

/// The text of the clipboard, else its picture as PNG.
pub fn read(owner: HWND) -> Option<Clip> {
    if let Some(text) = text(owner).filter(|t| !t.is_empty()) {
        return Some(Clip::Text(text));
    }
    let board = Board::open(owner)?;
    if let Some(data) = board.bytes(png()).filter(|d| d.starts_with(b"\x89PNG")) {
        return Some(Clip::Image(data));
    }
    let bitmap = unsafe { GetClipboardData(BITMAP) }.ok()?;
    let encode = || -> Result<Vec<u8>> {
        let factory = factory()?;
        let source = unsafe {
            factory.CreateBitmapFromHBITMAP(HBITMAP(bitmap.0), HPALETTE::default(), WICBitmapIgnoreAlpha)
        }?;
        encode(&factory, &source.into())
    };
    encode().ok().map(Clip::Image)
}

/// Password managers mark what they copy, so that no program passes it on by itself.
pub fn private(owner: HWND) -> bool {
    let known = |name: PCWSTR| unsafe {
        let format = RegisterClipboardFormatW(name);
        IsClipboardFormatAvailable(format).is_ok().then_some(format)
    };
    if known(w!("ExcludeClipboardContentFromMonitorProcessing")).or(known(w!("Clipboard Viewer Ignore"))).is_some() {
        return true;
    }
    [known(w!("CanUploadToCloudClipboard")), known(w!("CanIncludeInClipboardHistory"))].into_iter().flatten().any(|f| {
        // A number; 0 forbids it.
        Board::open(owner).and_then(|board| board.bytes(f)).is_none_or(|data| data.iter().all(|b| *b == 0))
    })
}

pub fn set_text(owner: HWND, text: &str) -> bool {
    let wide: Vec<u8> = text.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain([0])
        .flat_map(u16::to_le_bytes).collect();
    let Some(board) = Board::open(owner) else { return false };
    unsafe { EmptyClipboard() }.is_ok() && board.put(TEXT, &wide).is_ok()
}

/// A list of files as Windows wants it: a head of 20 bytes that says where the names begin and that their letters have
/// two bytes, then the names, each with a zero behind it, and one more zero.
fn list(files: &[PathBuf]) -> Vec<u8> {
    let head = [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes);
    let names = files.iter().flat_map(|file| file.as_os_str().encode_wide().chain([0])).chain([0]);
    head.chain(names.flat_map(u16::to_le_bytes)).collect()
}

/// Files that Explorer and every messenger can paste. They stay where they are.
pub fn set_files(owner: HWND, files: &[PathBuf]) -> bool {
    let Some(board) = Board::open(owner) else { return false };
    let effect = unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) };
    let empty = unsafe { EmptyClipboard() }.is_ok();
    empty && board.put(FILES, &list(files)).is_ok() && board.put(effect, &1u32.to_le_bytes()).is_ok()
}

/// A picture ready for the clipboard, in the forms that programs understand.
pub struct Image {
    pub png: Vec<u8>,
    dib: Vec<u8>,
}

pub fn set_image(owner: HWND, image: &Image) -> bool {
    let Some(board) = Board::open(owner) else { return false };
    let empty = unsafe { EmptyClipboard() }.is_ok();
    empty && board.put(DIB, &image.dib).is_ok() && board.put(png(), &image.png).is_ok()
}

/// Rows of BGRA from the top. Transparent parts become white where a program knows no transparency.
#[derive(Clone)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Pixels {
    /// Takes a while: call it away from the window's thread.
    pub fn prepare(&self) -> Result<Image> {
        let stride = self.width as usize * 4;
        let factory = factory()?;
        let source = unsafe {
            factory.CreateBitmapFromMemory(self.width, self.height, &GUID_WICPixelFormat32bppBGRA, stride as u32,
                &self.data)
        }?;
        let png = encode(&factory, &source.into())?;
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: self.width as i32, biHeight: self.height as i32,
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, biSizeImage: self.data.len() as u32,
            ..Default::default()
        };
        let head = unsafe {
            std::slice::from_raw_parts(&header as *const _ as *const u8, size_of::<BITMAPINFOHEADER>())
        };
        let mut dib = Vec::with_capacity(head.len() + self.data.len());
        dib.extend_from_slice(head);
        for row in self.data.chunks_exact(stride).rev() {
            for p in row.chunks_exact(4) {
                let on_white = |v: u8| ((v as u32 * p[3] as u32 + 255 * (255 - p[3] as u32) + 127) / 255) as u8;
                dib.extend([on_white(p[0]), on_white(p[1]), on_white(p[2]), 255]);
            }
        }
        Ok(Image { png, dib })
    }
}

fn factory() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn encode(factory: &IWICImagingFactory, source: &IWICBitmapSource) -> Result<Vec<u8>> {
    unsafe {
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::from_thread)?;
        frame.Initialize(None)?;
        frame.WriteSource(source, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut size = 0;
        stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_END, Some(&mut size))?;
        let memory = GetHGlobalFromStream(&stream)?;
        let place = GlobalLock(memory) as *const u8;
        let data = std::slice::from_raw_parts(place, size as usize).to_vec();
        let _ = GlobalUnlock(memory);
        Ok(data)
    }
}

/// Opens a picture of any kind that Windows knows.
pub fn decode(data: &[u8]) -> Result<Pixels> {
    unsafe {
        let factory = factory()?;
        let stream = SHCreateMemStream(Some(data)).ok_or_else(windows::core::Error::from_thread)?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let bitmap = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &decoder.GetFrame(0)?)?;
        let (mut width, mut height) = (0, 0);
        bitmap.GetSize(&mut width, &mut height)?;
        // The picture comes from outside: refuse what would need too much memory.
        if width == 0 || height == 0 || width as u64 * height as u64 > 120_000_000 {
            return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG));
        }
        let mut data = vec![0; width as usize * height as usize * 4];
        bitmap.CopyPixels(std::ptr::null(), width * 4, &mut data)?;
        Ok(Pixels { width, height, data })
    }
}
